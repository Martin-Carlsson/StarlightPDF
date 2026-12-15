//! Where resources are, and their scope read once and kept from one job to the next (ISO
//! 32000-2:2020, 7.7.3.4, 7.8.3, 9.6.4).

use alloc::rc::Rc;
use alloc::sync::Arc;
use core::cell::{Cell, OnceCell, RefCell};
use core::mem;

use crate::PdfError;
use crate::crypto::sha2::sha256;
use crate::objects::ObjectId;
use crate::overlay::{Dictionary, Object, Overlay};
use crate::progress::Progress;
use crate::render::colour::{Intent, Spaces};
use crate::render::data::{self, Scope};
use crate::render::geometry::{Area, Matrix};
use crate::render::interpret::state::State;
use crate::render::interpret::{Caches, Run};
use crate::render::job::Job;
use crate::render::optimize::gray::content::{Face, Recalled};
use crate::render::optimize::gray::shade::Fit;
use crate::render::optimize::gray::spaces::depends;
use crate::render::optimize::gray::{At, Noted, digested, head, rank, word};
use crate::render::optimize::walk::{self, Inheritance};
use crate::render::optimize::{kept, readable};
use crate::render::surface::Surface;
use crate::store::Objects;
use crate::writer::size;

/// A shading's grey function, by the digest of what it depends on.
type Last = Option<([u8; 32], Fit)>;

/// Resources whose scope is read once, where first needed.
pub(super) struct Lazy<'res> {
    /// What the grey of a space depends on beside it, as [`depends`] digests it, by the rank of the
    /// intent, once read.
    pub context: Cell<Option<(u64, [u8; 32])>>,
    /// What keeps the greys of spaces for the save, where any does.
    pub recalled: Option<&'res Recalled>,
    /// The resources, where their scope is yet to be read; none where it is given.
    pub resources: Option<&'res Resources>,
    /// Their scope, once read.
    pub scope: OnceCell<Rc<Scope>>,
}

impl<'res> Lazy<'res> {
    /// What the grey of a space with them depends on beside it, read in `job` where not yet with
    /// `intent`, as [`depends`] digests it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for what cannot be read,
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
    pub(super) fn context(&self, job: &Job<'_>, intent: Intent) -> Result<[u8; 32], PdfError> {
        let ranked = rank(intent);
        if let Some((known, found)) = self.context.get()
            && known == ranked
        {
            return Ok(found);
        }
        let found = depends(job, self.scope(job)?, intent)?;
        self.context.set(Some((ranked, found)));
        Ok(found)
    }

    /// `resources`, their scope not yet read.
    pub(super) fn new(resources: &'res Resources) -> Self {
        Self {
            context: Cell::new(None),
            recalled: Some(&resources.recalled),
            resources: Some(resources),
            scope: OnceCell::new(),
        }
    }

    /// The resources of `scope`, given, the greys of spaces kept by `recalled` where given.
    pub(super) fn read(scope: Rc<Scope>, recalled: Option<&'res Recalled>) -> Self {
        Self {
            context: Cell::new(None),
            recalled,
            resources: None,
            scope: OnceCell::from(scope),
        }
    }

    /// Their scope, read in `job` where not yet.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for what cannot be read,
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
    pub(super) fn scope(&self, job: &Job<'_>) -> Result<&Scope, PdfError> {
        if let Some(found) = self.scope.get() {
            return Ok(found);
        }
        let made = match self.resources {
            Some(found) => found.scope(job)?,
            None => Rc::new(scoped(job, &Object::Null)?),
        };
        Ok(self.scope.get_or_init(|| made))
    }
}

/// Resources drawn with, shared, and what keeps their scope from one job to the next (7.8.3).
#[derive(Clone)]
pub(super) struct Resources {
    /// The grey function of the shading read last with them, by the digest of what it depends on.
    pub fit: Rc<RefCell<Last>>,
    /// They.
    pub object: Rc<Object>,
    /// Their scope, where given.
    pub own: Option<Rc<Scope>>,
    /// What keeps their scope.
    pub recalled: Rc<Recalled>,
}

impl Resources {
    /// `entries`, copied once and counted in `job`, their scope read from that copy (7.8.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past the decoded limit or the
    /// work, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
    pub(super) fn copied(
        job: &Job<'_>,
        entries: &Dictionary,
        recalled: &Rc<Recalled>,
    ) -> Result<Self, PdfError> {
        let read = data::copy(job, entries)?;
        Ok(Self {
            fit: Rc::default(),
            object: read.shared(),
            own: Some(Rc::new(Scope::new(read))),
            recalled: Rc::clone(recalled),
        })
    }

    /// `object`, which none keeps the scope of.
    pub(super) fn new(object: Object, recalled: &Rc<Recalled>) -> Self {
        Self {
            fit: Rc::default(),
            object: Rc::new(object),
            own: None,
            recalled: Rc::clone(recalled),
        }
    }

    /// What `work` makes on content with them in `job`, painting nothing, with the scope and caches
    /// of colour spaces kept.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for what cannot be read,
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked; and those
    /// of `work`.
    pub(super) fn run<T, F>(&self, job: &Job<'_>, work: F) -> Result<T, PdfError>
    where
        F: FnOnce(&mut Run<'_, '_>) -> Result<T, PdfError>,
    {
        let scope = self.scope(job)?;
        self.recalled
            .spaced(|spaces| run_with(job, scope, spaces, work))
    }

    /// Their scope in `job`: their own, else as [`Recalled::scope`] keeps it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for what cannot be read,
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
    pub(super) fn scope(&self, job: &Job<'_>) -> Result<Rc<Scope>, PdfError> {
        self.own.as_ref().map_or_else(
            || self.recalled.scope(job, &self.object),
            |found| Ok(Rc::clone(found)),
        )
    }

    /// What `task` gives, run in a job of `given`, as [`Recalled::within`] runs it.
    ///
    /// # Errors
    ///
    /// Those of `task`.
    pub(super) fn within<T, F>(
        &self,
        given: (Objects<'_>, &Arc<Overlay>, Option<&dyn Progress>),
        task: F,
    ) -> Result<T, PdfError>
    where
        F: FnOnce(&Job<'_>) -> Result<T, PdfError>,
    {
        self.recalled.within(given, task)
    }
}

/// Where resources are.
#[derive(Clone)]
pub(super) enum Source {
    /// Those given directly in the Type 3 font a glyph's walk began in (9.6.4).
    Font(Rc<Face>),
    /// The object is them.
    Is(ObjectId),
    /// None.
    None,
    /// The object's own `Resources`.
    Own(ObjectId),
    /// Those the page inherits, as its walk read them (7.7.3.4).
    Page(ObjectId, Rc<Inheritance>),
}

impl Source {
    /// Whether it is `other`: the same objects.
    pub(super) fn alike(&self, other: &Self) -> bool {
        match *self {
            Self::Font(ref one) => matches!(*other, Self::Font(ref two) if one.alike(two)),
            Self::Is(one) => matches!(*other, Self::Is(two) if one == two),
            Self::None => matches!(*other, Self::None),
            Self::Own(one) => matches!(*other, Self::Own(two) if one == two),
            Self::Page(_, ref one) => {
                matches!(*other, Self::Page(_, ref two) if Rc::ptr_eq(one, two))
            }
        }
    }

    /// Whether they are those object `old` holds `at` its place: the object, where it is them,
    /// else its own `Resources` (7.7.3.4, 7.8.3).
    pub(super) fn held(&self, (old, at): (u32, At)) -> bool {
        self.place()
            .is_some_and(|(number, whole)| number == old && at.whole() == Some(whole))
    }

    /// As [`Self::place`] tells, and for those given directly in a Type 3 font, the font (9.6.4).
    pub(super) fn holder(&self) -> Option<(u32, bool)> {
        if let Self::Font(ref face) = *self {
            return face.number().map(|number| (number, false));
        }
        self.place()
    }

    /// Writes to `out` what tells them as [`Self::alike`] does.
    pub(super) fn key(&self, out: &mut String) {
        let (kind, part) = match *self {
            Self::Font(ref face) => {
                word(out, 0);
                face.key(out);
                return;
            }
            Self::Is(id) => (1, ids(id)),
            Self::None => (2, 0),
            Self::Own(id) => (3, ids(id)),
            Self::Page(_, ref inherited) => (4, Rc::as_ptr(inherited).addr()),
        };
        word(out, kind);
        word(out, size(part));
    }

    /// Where the walk notes what is drawn from them by name, read in `job`: as [`Self::holder`]
    /// tells; of those given directly in a Type 3 font given directly, where the font is listed, and
    /// its name (9.6.4).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
    pub(super) fn noted(&self, job: &Job<'_>) -> Result<Option<Noted<'_>>, PdfError> {
        if let Self::Font(ref face) = *self
            && face.number().is_none()
        {
            return Ok(readable(face.listed(job))?.flatten());
        }
        Ok(self.holder().map(|place| (place, None)))
    }

    /// The object holding them and whether they are it, else its own `Resources`; none for those of
    /// a font given directly, or none (7.7.3.4, 7.8.3).
    pub(super) fn place(&self) -> Option<(u32, bool)> {
        Some(match *self {
            Self::Is(id) => (id.number, true),
            Self::Own(id) => (id.number, false),
            Self::Page(_, ref inherited) => inherited
                .referred
                .map_or((inherited.holder, false), |id| (id.number, true)),
            Self::Font(_) | Self::None => return None,
        })
    }
}

/// What tells the function `id` in `job` from others: the digest of it as stored, alike for
/// functions alike; none where it cannot be read (7.10.1).
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
pub(super) fn identity(job: &Job<'_>, id: ObjectId) -> Result<Option<u64>, PdfError> {
    let Some(found) = kept(data::resolve(job, &Object::Reference(id)))? else {
        return Ok(None);
    };
    let mut text = String::new();
    found.value().syntax(&mut text);
    let mut bytes = text.into_bytes();
    if let Object::Stream(_, ref stored) = *found.value() {
        let Some(digest) = kept(digested(job.objects, stored))? else {
            return Ok(None);
        };
        bytes.extend_from_slice(&digest);
    }
    Ok(Some(head(&sha256(&bytes))))
}

/// `id` as one number.
fn ids(id: ObjectId) -> usize {
    let joined = u64::from(id.number).wrapping_shl(16) | u64::from(id.generation);
    usize::try_from(joined).unwrap_or(usize::MAX)
}

/// The resources of `source` in `objects` and `overlay`; none where they cannot be read.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
pub(super) fn resourced(
    objects: Objects<'_>,
    overlay: &Overlay,
    source: &Source,
) -> Result<Object, PdfError> {
    let found = match *source {
        Source::Font(ref face) => face.resources(objects, overlay),
        Source::Is(id) => Ok(Object::Reference(id)),
        Source::None => Ok(Object::Null),
        Source::Own(id) => overlay
            .resolve(objects, id)
            .and_then(|owner| overlay.entry(objects, &owner, b"Resources")),
        Source::Page(id, ref inherited) if inherited.own => walk::own(objects, overlay, id),
        Source::Page(_, ref inherited) => Ok(inherited.resources.clone()),
    };
    Ok(readable(found)?.unwrap_or(Object::Null))
}

/// Runs `work` on content with the resources of `scope` in `job`, painting nothing.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, and those
/// of `work`.
pub(super) fn run_in<T, F>(job: &Job<'_>, scope: Rc<Scope>, work: F) -> Result<T, PdfError>
where
    F: FnOnce(&mut Run<'_, '_>) -> Result<T, PdfError>,
{
    let mut caches = Caches::default();
    let mut surface = Surface::new(job, Area::default(), None)?;
    let mut run = Run {
        active: Vec::new(),
        caches: &mut caches,
        depth: 0,
        hidden: 0,
        job,
        locked_color: false,
        scope,
        state: State::new(Matrix::identity(), Area::default()),
        surface: &mut surface,
    };
    work(&mut run)
}

/// Runs `work` on content with `resources` in `job`, painting nothing.
///
/// # Errors
///
/// As [`scoped`] reads `resources`, [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for what cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked; and those of
/// `work`.
pub(in crate::render::optimize) fn run_on<T, F>(
    job: &Job<'_>,
    resources: &Object,
    work: F,
) -> Result<T, PdfError>
where
    F: FnOnce(&mut Run<'_, '_>) -> Result<T, PdfError>,
{
    run_in(job, Rc::new(scoped(job, resources)?), work)
}

/// Runs `work` on content with the resources of `scope` and the caches of colour spaces `spaces`
/// in `job`, painting nothing.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, and those
/// of `work`.
pub(super) fn run_with<T, F>(
    job: &Job<'_>,
    scope: Rc<Scope>,
    spaces: &mut Spaces,
    work: F,
) -> Result<T, PdfError>
where
    F: FnOnce(&mut Run<'_, '_>) -> Result<T, PdfError>,
{
    run_in(job, scope, |run| {
        mem::swap(&mut run.caches.spaces, spaces);
        let made = work(run);
        mem::swap(&mut run.caches.spaces, spaces);
        made
    })
}

/// The scope of `resources`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for what cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
pub(super) fn scoped(job: &Job<'_>, resources: &Object) -> Result<Scope, PdfError> {
    Ok(Scope::new(data::resolve(job, resources)?))
}
