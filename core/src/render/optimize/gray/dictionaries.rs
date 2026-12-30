//! Dictionaries of resources, and the objects holding them, turned grey: their named spaces and the
//! items of their categories that hold colour (ISO 32000-2:2020, 7.8.3, 8.6.5.6).

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::sync::Arc;
use core::cell::OnceCell;

use crate::crypto::sha2::sha256;
use crate::document::Optimization;
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::render::colour::{Intent, Spaces};
use crate::render::data::{self, Category, Resolved};
use crate::render::interpret::mask;
use crate::render::job::Job;
use crate::render::optimize::gray::content::Recalled;
use crate::render::optimize::gray::shade::{Packing, Share};
use crate::render::optimize::gray::{
    At, COLOURED, DEFAULTS, GRAY, Gray, Kept, Lazy, Noted, Resources, defaults, depends, device,
    ending, grey, named, rank, real, shade, space,
};
use crate::render::optimize::resample::deflated;
use crate::render::optimize::{counted, readable};
use crate::store::Objects;
use crate::writer::{Rewrite, digest, since, unmade};
use crate::{ErrorCode, PdfError};

/// What a stream written apart adds beside its data, at most.
///
/// `4294967295 0 obj`, its dictionary of `Filter` and `Length`, `stream`, `endstream`, `endobj`,
/// the line ends about them, its cross-reference entry and a reference to it (7.3.8, 7.3.10,
/// 7.5.4).
const APART: usize = 112;

/// The categories whose items, given directly in a dictionary given directly, are greyed as first
/// drawn (7.8.3, 8.6.5.8, 8.7.2).
const PAINTED: [&[u8]; 3] = [b"ExtGState", b"Pattern", b"Shading"];

/// Where resources turn grey: in the object `old` that `run` writes.
#[derive(Clone, Copy)]
pub(super) struct Holder<'hold, 'run> {
    /// Where in the object what turns grey lies.
    pub at: At,
    /// How colour turns grey.
    pub gray: &'hold Gray,
    /// Of resources given directly in a Type 3 font given directly, where the font is listed and
    /// its name (9.6.4).
    pub listed: Option<((u32, bool), &'hold [u8])>,
    /// The object.
    pub old: u32,
    /// What is written.
    pub run: &'hold Rewrite<'run>,
    /// The object is a stream, which is never packed in an object stream (7.5.7).
    pub stream: bool,
}

impl<'hold> Holder<'hold, '_> {
    /// [`Gray::foresee`] of `resources` in `job`, as far as it goes: past a limit it ends.
    ///
    /// # Errors
    ///
    /// As [`Gray::foresee`] but for [`ErrorCode::LimitExceeded`]: [`ErrorCode::BudgetExceeded`]
    /// when memory runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
    /// [`ErrorCode::StaleHandle`] as progress is checked, [`ErrorCode::Malformed`] or
    /// [`ErrorCode::Unsupported`] for an image that cannot be read.
    fn foresee(&self, job: &Job<'_>, resources: &Resources) -> Result<(), PdfError> {
        match self
            .gray
            .foresee(self.run, (self.old, self.at), job, resources)
        {
            Err(error) if error.code() == ErrorCode::LimitExceeded => Ok(()),
            other => other,
        }
    }

    /// The resources `entries` these grey in `job`, as kept where drawn with, else from one copy,
    /// read once into `held` (7.8.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when
    /// memory runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
    /// [`ErrorCode::StaleHandle`] as progress is checked.
    fn held<'held>(
        &self,
        job: &Job<'_>,
        (entries, recalled): (&Dictionary, &Rc<Recalled>),
        held: &'held OnceCell<Resources>,
    ) -> Result<&'held Resources, PdfError> {
        if let Some(found) = held.get() {
            return Ok(found);
        }
        let made = match recalled.kept(job, (self.old, self.at))? {
            Some(scope) => Resources {
                fit: Rc::default(),
                object: scope.resources.shared(),
                own: Some(scope),
                recalled: Rc::clone(recalled),
            },
            None => Resources::copied(job, entries, recalled)?,
        };
        Ok(held.get_or_init(|| made))
    }

    /// What the resources `resources` in `job`, drawn with `intent`, keep of their named spaces.
    ///
    /// # Errors
    ///
    /// As [`Gray::keeps`]: [`ErrorCode::LimitExceeded`] past a limit or the work,
    /// [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] when the source fails,
    /// [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as progress is checked,
    /// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for an image that cannot be read.
    fn keeps(&self, job: &Job<'_>, given: (&Resources, Intent)) -> Result<Kept, PdfError> {
        self.gray.keeps(self.run, (self.old, self.at), job, given)
    }

    /// These for the item `name` of the category dictionary they grey, which lies deeper: where
    /// that dictionary is by reference, the place of a Type 3 font given directly by that name.
    fn listing(self, name: &'hold [u8]) -> Self {
        Self {
            at: At::Deeper,
            listed: matches!(self.at, At::Object).then_some(((self.old, true), name)),
            ..self
        }
    }

    /// Whether the category dictionary these grey lists `name` drawn: where the walk notes those
    /// drawn, of one by reference (7.8.3).
    fn lists(&self, name: &[u8]) -> bool {
        !matches!(self.at, At::Object)
            || self.gray.drawn_named(((self.old, true), None), None, name)
    }

    /// Where the walk notes what these draw by name; none where it cannot tell.
    fn noted(&self) -> Option<Noted<'hold>> {
        let font = self.listed.map(|(place, name)| (place, Some(name)));
        self.at
            .whole()
            .map(|whole| ((self.old, whole), None))
            .or(font)
    }

    /// The [`PAINTED`] items of the resources `entries` that these grey otherwise than first drawn:
    /// greyed as then, where first drawn with these as [`item`] greys them in `job` with `spaces`
    /// and them as `held` holds them, else each in a job of its own; none for one that stays
    /// (8.6.5.8, 8.7.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
    /// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when
    /// memory runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
    /// [`ErrorCode::StaleHandle`] as progress is checked.
    fn painted(
        &self,
        (job, spaces): (&Job<'_>, &mut Spaces),
        (entries, recalled): (&Dictionary, &Rc<Recalled>),
        held: &OnceCell<Resources>,
    ) -> Result<Vec<Turned>, PdfError> {
        let (gray, run) = (self.gray, self.run);
        let Some(whole) = self.at.whole() else {
            return Ok(Vec::new());
        };
        if gray.painters.is_empty() {
            return Ok(Vec::new());
        }
        let within = Self {
            at: At::Deeper,
            ..*self
        };
        let mut painted = Vec::new();
        for category in PAINTED {
            let found = entries.iter().find(|pair| pair.0 == category);
            let Some(&(_, Object::Dictionary(ref listed))) = found else {
                continue;
            };
            for pair in listed {
                let told = gray
                    .painters
                    .get(&(self.old, whole, category, pair.0.clone()));
                let Some(first) = told.and_then(Option::as_ref) else {
                    continue;
                };
                gray.tick(run.progress)?;
                let made = match *first {
                    // With them at hand, not read again.
                    (Some(ref source), intent) if source.holder() == Some((self.old, whole)) => {
                        let at_hand = self.held(job, (entries, recalled), held)?;
                        item(job, (&mut *spaces, at_hand, intent), &pair.1, within)?
                    }
                    ref other => {
                        let (resources, intent) = gray.scoping(run.objects, other)?;
                        let read = (run.objects, &gray.overlay, run.progress);
                        resources.within(read, |inner| {
                            gray.recalled.spaced(|kept| {
                                let drawn = (kept, &resources, intent);
                                recolour(inner, drawn, (&pair.1, Role::Own), within)
                            })
                        })?
                    }
                };
                painted.push((category, pair.0.clone(), made));
            }
        }
        Ok(painted)
    }

    /// What the space or `ColorSpace` dictionary `id` turns to where drawn as `context` digests,
    /// `made` where not yet known, its references of generation [`ADDED`](crate::writer::ADDED)
    /// past the source's nulled but where `vouched` for as only to those written: for an array or
    /// dictionary, or a name where no larger so, a reference to it, written once for those alike
    /// (7.3.10).
    ///
    /// # Errors
    ///
    /// Those of `made`, and [`ErrorCode::LimitExceeded`] past the policy's objects.
    fn shared<F>(
        &self,
        (id, context, vouched): (ObjectId, [u8; 32], bool),
        made: F,
    ) -> Result<Option<Object>, PdfError>
    where
        F: FnOnce() -> Result<Option<Object>, PdfError>,
    {
        let (gray, run) = (self.gray, self.run);
        let key = (id.number, context);
        if let Some(known) = gray.spaces.borrow().get(&key) {
            return Ok(known.clone());
        }
        let mut found = made()?;
        if let Some(turned) = found.as_mut().filter(|_| !vouched) {
            unmade(run, turned, run.past());
        }
        let alone = match found {
            Some(Object::Array(_) | Object::Dictionary(_)) => true,
            Some(ref turned @ Object::Name(_)) => gray.alone(run, id, turned),
            Some(_) | None => false,
        };
        let shared = match found {
            Some(ref turned) if alone => {
                let referred = gray
                    .made(run)
                    .and_then(|first| gray.written.refer(run, (first, vouched), turned));
                // Past the decoded limit, given directly.
                let Some(reference) = referred else {
                    return Ok(found);
                };
                Some(reference)
            }
            Some(_) | None => found,
        };
        counted(run.objects, gray.spaces.borrow().len())?;
        let _before: Option<Option<Object>> = gray.spaces.borrow_mut().insert(key, shared.clone());
        Ok(shared)
    }
}

/// What a dictionary is to colour: which of its entries turn grey; others, as of `SeparationInfo`
/// or private data, stay (14.5, 14.11.4).
#[derive(Clone, Copy)]
pub(super) enum Role {
    /// A transparency group's attributes: its space (11.6.6).
    Group,
    /// What holds resources or a group: a page or page tree node, a form, a tiling pattern or a
    /// Type 3 font (7.7.3.3, 7.7.3.4, 8.10, 9.6.4).
    Holder,
    /// Resources of a category, by name: each as its entries say (7.8.3).
    Listed,
    /// A soft mask: its backdrop (11.6.5.2).
    Mask,
    /// As its entries say: none of the others where they say none.
    Own,
    /// A shading pattern: its shading and graphics state (8.7.4.2).
    Pattern,
    /// Resources: their named spaces and the categories holding colour (7.8.3).
    Resources,
    /// A shading (8.7.4.3).
    Shading,
    /// Graphics state parameters: their soft mask (8.4.5).
    State,
}

impl Role {
    /// The role of the value of `key` in a dictionary of this role; none for one that stays.
    const fn within(self, key: &[u8]) -> Option<Self> {
        match (self, key) {
            (Self::Holder, b"Resources") => Some(Self::Resources),
            (Self::Holder, b"Group") => Some(Self::Group),
            (Self::Listed, _) => Some(Self::Own),
            (Self::Pattern, b"ExtGState") => Some(Self::State),
            (Self::Pattern, b"Shading") => Some(Self::Shading),
            (Self::Resources, b"ExtGState" | b"Font" | b"Pattern" | b"Shading") => {
                Some(Self::Listed)
            }
            (Self::State, b"SMask") => Some(Self::Mask),
            (_, _) => None,
        }
    }
}

/// A resource's category and name and what it turns to; none where it stays.
type Turned = (&'static [u8], Vec<u8>, Option<Object>);

/// `value` with its references of generation [`ADDED`](crate::writer::ADDED) past the source's
/// nulled, as `run` writes them (7.3.10).
pub(super) fn cleaned(run: &Rewrite<'_>, value: &Object) -> Object {
    let mut found = value.clone();
    unmade(run, &mut found, run.past());
    found
}

/// Whether `entries` or a dictionary they hold has a key that colour depends on: a colour space,
/// a shading or a backdrop.
pub(super) fn coloured(entries: &Dictionary) -> bool {
    entries.iter().any(|pair| {
        matches!(
            pair.0.as_slice(),
            b"BC" | b"CS" | b"ColorSpace" | b"ShadingType"
        ) || data::items(&pair.1).map_or_else(
            || data::pairs(&pair.1).is_some_and(coloured),
            |items| {
                items
                    .iter()
                    .any(|item| data::pairs(item).is_some_and(coloured))
            },
        )
    })
}

/// The role of the dictionary `entries`, read in `job`, as they say; none for one holding no
/// colour (8.4.5, 8.7.4.2, 8.7.4.3, 11.6.5.2, 11.6.6).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
/// [`ErrorCode::StaleHandle`] as progress is checked.
pub(super) fn inferred(job: &Job<'_>, entries: &Dictionary) -> Result<Option<Role>, PdfError> {
    let has = |keys: &[&[u8]]| entries.iter().any(|pair| keys.contains(&pair.0.as_slice()));
    let is = |key: &[u8], value: &[u8]| -> Result<bool, PdfError> {
        Ok(readable(named(job, entries, (key, value)))? == Some(true))
    };
    let kind = entries.iter().find(|pair| pair.0 == b"PatternType");
    let shading = match kind {
        Some(pair) => readable(data::resolve(job, &pair.1))?
            .is_some_and(|found| matches!(*found.value(), Object::Integer(2))),
        None => false,
    };
    Ok(if has(&[b"ShadingType"]) {
        Some(Role::Shading)
    } else if shading {
        Some(Role::Pattern)
    } else if is(b"S", b"Transparency")? {
        Some(Role::Group)
    } else if is(b"S", b"Luminosity")? || is(b"S", b"Alpha")? {
        Some(Role::Mask)
    } else if has(&[b"SMask"]) {
        Some(Role::State)
    } else if has(&[b"Group", b"Resources"]) {
        Some(Role::Holder)
    } else if has(&[b"ColorSpace", b"ExtGState", b"Font", b"Pattern", b"Shading"]) {
        Some(Role::Resources)
    } else {
        None
    })
}

/// `value`, given directly in a category dictionary, grey as [`recolour`] makes one of its own
/// role in `job` with `resources`, `spaces` and `intent` where `holder` holds it.
///
/// A shading or shading pattern as [`Gray::apart`] runs it (7.8.3, 8.7.4.2, 8.7.4.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
/// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
/// [`ErrorCode::StaleHandle`] as progress is checked.
fn item(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Resources, Intent),
    value: &Object,
    holder: Holder<'_, '_>,
) -> Result<Option<Object>, PdfError> {
    let shaded = matches!(*value, Object::Dictionary(ref entries) if entries
        .iter()
        .any(|pair| matches!(pair.0.as_slice(), b"PatternType" | b"ShadingType")));
    if !shaded {
        return recolour(job, (spaces, resources, intent), (value, Role::Own), holder);
    }
    let (gray, run) = (holder.gray, holder.run);
    // Progress told here, as each job has its own work.
    gray.tick(run.progress)?;
    gray.apart((run, job), resources, |inner, kept| {
        recolour(inner, (kept, resources, intent), (value, Role::Own), holder)
    })
}

/// The items of the `category` dictionary `value`, of resources `holder` holds, grey.
///
/// Each as `painted` holds it, else where drawn as [`item`] greys it with `resources`' default
/// spaces and `intent`; none where none changes (7.8.3, 8.6.5.8, 8.7.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
/// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
/// [`ErrorCode::StaleHandle`] as progress is checked.
fn listed_items(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Resources, Intent),
    (value, category, painted): (&Object, &[u8], &[Turned]),
    holder: Holder<'_, '_>,
) -> Result<Option<Object>, PdfError> {
    let Object::Dictionary(ref listed) = *value else {
        return Ok(None);
    };
    // Where the walk notes those drawn.
    let place = holder.noted();
    let within = Holder {
        at: At::Deeper,
        listed: None,
        ..holder
    };
    let mut changed = false;
    let mut made = Vec::new();
    // In the order listed, as painted holds them.
    let mut ordered = painted
        .iter()
        .filter(|known| known.0 == category)
        .peekable();
    // Those not painted share work.
    let share = Share::new(job, &holder.gray.sizes);
    for pair in listed {
        let told = ordered.next_if(|known| known.1 == pair.0);
        let found = if let Some(known) = told {
            known.2.clone()
        } else if place.is_none_or(|at| holder.gray.drawn_named(at, Some(category), &pair.0)) {
            let drawn = (&mut *spaces, resources, intent);
            // A Type 3 font given directly, its resources' names noted under its own.
            let font = place.filter(|at| at.1.is_none() && category == b"Font");
            let inner = Holder {
                listed: font.map(|at| (at.0, pair.0.as_slice())),
                ..within
            };
            share.taken(job, &pair.1, || item(job, drawn, &pair.1, inner))?
        } else {
            None
        };
        changed |= found.is_some();
        made.push(found.map_or_else(|| pair.clone(), |grey| (pair.0.clone(), grey)));
    }
    Ok(changed.then_some(Object::Dictionary(made)))
}

/// The backdrop of `entries`, drawn with `resources` and `intent`, as the renderer reads it;
/// none: black, or none for other than a luminosity mask with one (11.6.5.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
/// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
/// [`ErrorCode::StaleHandle`] as progress is checked.
pub(super) fn lit(
    job: &Job<'_>,
    (resources, intent): (&Resources, Intent),
    entries: &Dictionary,
) -> Result<Option<[u16; 3]>, PdfError> {
    if !named(job, entries, (b"S", b"Luminosity"))? || !entries.iter().any(|pair| pair.0 == b"BC") {
        return Ok(None);
    }
    let owner = Object::Dictionary(entries.clone());
    resources.run(job, |run| {
        run.state.intent = intent;
        let group = data::entry(run.job, &owner, b"G")?;
        mask::backdrop(run, &owner, &group)
    })
}

/// How `run` writes the lookup of a grey `Indexed` space, in a stream's dictionary where `stream`.
///
/// None, a string, where objects are packed in object streams, which deflate it with them, and it
/// may lie in one; else a stream where shorter, deflated where smaller and PDF 1.2 allows it
/// (7.4.4, 7.5.7).
pub(super) fn lookups(run: &Rewrite<'_>, stream: bool) -> Option<bool> {
    let objects = run.optimizations.contains(&Optimization::ObjectStreams) && since(run.version, 5);
    (stream || !objects).then(|| since(run.version, 2))
}

/// The `ColorSpace` entry `value` of `resources`, which `holder` holds, as their scope reads it.
///
/// Their named spaces grey, but those it says they keep; what it refers to turned grey once where
/// drawn alike; none for no dictionary (7.3.10, 7.8.3, 8.6.5.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
/// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
/// [`ErrorCode::StaleHandle`] as progress is checked.
fn named_spaces(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Resources, Intent),
    value: &Object,
    holder: Holder<'_, '_>,
) -> Result<Option<Object>, PdfError> {
    let found = resources
        .scope(job)
        .and_then(|scope| data::listed(job, &scope, Category::ColorSpace).cloned());
    let Some(read) = readable(found)? else {
        return Ok(None);
    };
    let Object::Dictionary(ref listed) = *read.value() else {
        return Ok(None);
    };
    // Where the walk notes the names drawn.
    let place = read
        .id()
        .map(|id| ((id.number, true), None))
        .or_else(|| holder.noted());
    // `DefaultGray` would stand for the grey written.
    let named = listed.iter().any(|pair| !GRAY.contains(&pair.0.as_slice()));
    let kept = if named {
        holder.keeps(job, (resources, intent))?
    } else {
        Kept::Nothing
    };
    let drawn = (spaces, resources, intent);
    // Given directly, in the object; else in the dictionary written once.
    let direct = holder.stream && !matches!(*value, Object::Reference(_));
    let streams = lookups(holder.run, direct);
    let Object::Reference(id) = *value else {
        return names(job, drawn, (listed, kept, streams), (holder, true, place));
    };
    let mark = match kept {
        Kept::Defaults => 'd',
        Kept::Named => 'n',
        Kept::Nothing => '-',
    };
    let context = sha256(format!("{} {mark}", rank(intent)).as_bytes());
    // Its entries refer to the spaces written once.
    holder.shared((id, context, true), || {
        names(job, drawn, (listed, kept, streams), (holder, true, place))
    })
}

/// The named spaces `listed` of `resources` grey, with their default spaces and `intent`, but
/// device spaces and those `kept` says they keep.
///
/// Where the walk notes them at `walked`, those not drawn stay too; `Indexed` lookups written as
/// `streams` tells; what they refer to turned grey once where drawn alike, where `holder` holds
/// them and `shares`; none where none changes (7.3.10, 8.6.4, 8.6.5.6, 8.7.3.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
/// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
/// [`ErrorCode::StaleHandle`] as progress is checked.
fn names(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Resources, Intent),
    (listed, kept, streams): (&Dictionary, Kept, Option<bool>),
    (holder, shares, walked): (Holder<'_, '_>, bool, Option<Noted<'_>>),
) -> Result<Option<Object>, PdfError> {
    // What they turn to fits beside all held.
    job.fits(data::sized(listed))?;
    // Where kept, pattern spaces still turn grey, told by their grey: given directly.
    let once = !matches!(kept, Kept::Named);
    // Their scope, and what the grey of those referred to depends on beside them, read once.
    let (read, mut beside) = (Lazy::new(resources), None);
    let mut changed = false;
    let mut made: Dictionary = Vec::new();
    // Work they share; where each grey alike lies in `made`, by the digest of the object their
    // references end at, else of their own; none for one that stays.
    let share = Share::new(job, &holder.gray.sizes);
    let mut seen = BTreeMap::<[u8; 32], Option<usize>>::new();
    for pair in listed {
        let key = pair.0.as_slice();
        if DEFAULTS.contains(&key) {
            if matches!(kept, Kept::Defaults | Kept::Named) && COLOURED.contains(&key) {
                made.push((pair.0.clone(), cleaned(holder.run, &pair.1)));
            } else {
                changed = true;
            }
            continue;
        }
        if walked.is_some_and(|at| !holder.gray.drawn_named(at, Some(b"ColorSpace"), key)) {
            made.push((pair.0.clone(), cleaned(holder.run, &pair.1)));
            continue;
        }
        let (sought, found) = share.taken(job, &pair.1, || {
            let end = match ending(job, &pair.1) {
                Err(error) if error.is_unended() => return Ok((None, None)),
                found => found?,
            };
            let sought = digest(&end.map_or_else(|| pair.1.clone(), Object::Reference));
            if let Some(&at) = seen.get(&sought) {
                let known = at
                    .and_then(|place| made.get(place))
                    .map(|found| found.1.clone());
                return Ok((None, known));
            }
            if device(job, &pair.1, end)? {
                return Ok((Some(sought), None));
            }
            let drawn = (&mut *spaces, &read, intent);
            let given = (&pair.1, end, streams);
            let found = shared_space(job, drawn, given, (holder, shares && once, &mut beside))?;
            Ok((Some(sought), found))
        })?;
        // Content selects a pattern space by name, its colour grey (8.7.3.3).
        let first = found
            .as_ref()
            .and_then(data::items)
            .and_then(|items| items.first());
        let patterned = first.and_then(data::name) == Some(b"Pattern".as_slice());
        let place = match found {
            Some(greyed) if patterned || !matches!(kept, Kept::Named) => {
                changed = true;
                made.push((pair.0.clone(), greyed));
                made.len().checked_sub(1)
            }
            Some(_) | None => {
                made.push((pair.0.clone(), cleaned(holder.run, &pair.1)));
                None
            }
        };
        if let Some(new) = sought {
            counted(job.objects, seen.len())?;
            let _before: Option<Option<usize>> = seen.insert(new, place);
        }
    }
    Ok(changed.then_some(Object::Dictionary(made)))
}

/// The places of the entries of `dictionary`, in the order of their keys.
pub(super) fn ordered(dictionary: &Object) -> Vec<usize> {
    let pairs = data::pairs(dictionary).map_or(&[][..], Vec::as_slice);
    let mut keys: Vec<usize> = (0..pairs.len()).collect();
    let key = |at: usize| pairs.get(at).map(|pair| pair.0.as_slice());
    keys.sort_by(|&one, &other| key(one).cmp(&key(other)));
    keys
}

/// `object`, a dictionary of `role`, with every colour space it holds there grey, and every
/// shading, with `resources`' default spaces and `intent`.
///
/// A luminosity mask whose backdrop the renderer refuses `None`, as it sets none then; default
/// spaces kept where `holder`, which holds it, says; none when it holds none (11.6.5.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
/// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
/// [`ErrorCode::StaleHandle`] as progress is checked.
pub(super) fn recolour(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Resources, Intent),
    (object, role): (&Object, Role),
    holder: Holder<'_, '_>,
) -> Result<Option<Object>, PdfError> {
    let Object::Dictionary(ref entries) = *object else {
        return Ok(None);
    };
    let found = if matches!(role, Role::Own) {
        let Some(known) = inferred(job, entries)? else {
            return Ok(None);
        };
        known
    } else {
        role
    };
    if matches!(found, Role::Shading) {
        if !entries.iter().any(|pair| pair.0 == b"ShadingType") {
            return Ok(None);
        }
        let (gray, run) = (holder.gray, holder.run);
        let drawn = (spaces, resources, intent);
        let (shared, together) = gray.sharing(entries);
        let given = (Packing::of(run), shared, &gray.checks);
        let mut made = shade::shading(job, drawn, entries, given)?;
        if let (Some(&mut (ref mut turned, alike)), Some(first)) = (made.as_mut(), gray.made(run)) {
            if (alike && shared) || together {
                gray.written.function(run, first, turned);
            }
            // Written now, counted, so that what holds it holds a reference.
            gray.written.shared(run, first, turned);
        }
        if let Some(turned) = made.as_ref().map(|pair| &pair.0) {
            gray.written.left(run, turned)?;
        }
        return Ok(made.map(|(turned, _alike)| Object::Dictionary(turned)));
    }
    let backdrop = if matches!(found, Role::Mask) {
        match lit(job, (resources, intent), entries) {
            Err(error) if error.code() == ErrorCode::Malformed => {
                return Ok(Some(Object::Name(b"None".to_vec())));
            }
            other => readable(other)?.flatten(),
        }
    } else {
        None
    };
    let drawn = (spaces, resources, intent);
    Ok(recoloured(job, drawn, (entries, backdrop), (found, holder))?.map(Object::Dictionary))
}

/// The dictionary `entries` of `role`, grey.
///
/// Grey are the space of a transparency group's `CS`, the named spaces of resources, a luminosity
/// mask's backdrop, read as `backdrop`, and what it holds of roles known, with the default spaces
/// of `resources`, or of `entries` where they are resources, and `intent`; default spaces kept
/// where `holder`, which holds them, says; none when nothing changes (8.6, 8.6.5.6, 11.6.5.2,
/// 11.6.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
/// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
/// [`ErrorCode::StaleHandle`] as progress is checked.
pub(super) fn recoloured(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Resources, Intent),
    (entries, backdrop): (&Dictionary, Option<[u16; 3]>),
    (role, holder): (Role, Holder<'_, '_>),
) -> Result<Option<Dictionary>, PdfError> {
    // Their named spaces, where they are resources.
    let naming = matches!(role, Role::Resources);
    // Resources no page draws with stay as they are.
    if naming && holder.at.whole().is_some() && !holder.gray.holders.contains(&holder.old) {
        return Ok(None);
    }
    let listing = entries
        .iter()
        .find(|pair| naming && pair.0 == b"ColorSpace");
    let listed = match listing {
        // Given directly, read where held.
        Some(&(_, ref value @ Object::Dictionary(_))) => defaults(job, value)?,
        Some(pair) => match readable(data::resolve(job, &pair.1))? {
            Some(found) => defaults(job, found.value())?,
            None => None,
        },
        None => None,
    };
    let own = listed.is_some();
    if listed == Some(true) && naming {
        holder.foresee(job, resources)?;
    }
    // The functions shadings they list share, counted before any turns grey.
    if matches!(role, Role::Listed) {
        holder.gray.listing(job.objects, entries)?;
    }
    for pair in entries
        .iter()
        .filter(|pair| naming && PAINTED.contains(&pair.0.as_slice()))
    {
        if let Object::Dictionary(ref items) = pair.1 {
            holder.gray.listing(job.objects, items)?;
        }
    }
    // Their scope read once for all they hold.
    let (recalled, held) = (&resources.recalled, OnceCell::new());
    let painted = if naming {
        holder.painted((job, &mut *spaces), (entries, recalled), &held)?
    } else {
        Vec::new()
    };
    let inner = if own {
        holder.held(job, (entries, recalled), &held)?
    } else {
        resources
    };
    let mut turned = Vec::new();
    // The entries of a category dictionary share work.
    let share = Share::new(job, &holder.gray.sizes);
    for (at, pair) in entries.iter().enumerate() {
        let drawn = (&mut *spaces, inner, intent);
        let made = match (role, pair.0.as_slice()) {
            (Role::Group, b"CS") => match ending(job, &pair.1) {
                Err(error) if error.is_unended() => None,
                end => {
                    let read = (&mut *spaces, &Lazy::new(inner), intent);
                    let given = (&pair.1, end?, lookups(holder.run, holder.stream));
                    shared_space(job, read, given, (holder, true, &mut None))?
                }
            },
            (Role::Mask, b"BC") => backdrop.map(|tone| Object::Array(vec![real(grey(tone))])),
            (Role::Resources, b"ColorSpace") if own => named_spaces(job, drawn, &pair.1, holder)?,
            (Role::Resources, key) if PAINTED.contains(&key) || key == b"Font" => {
                listed_items(job, drawn, (&pair.1, key, &painted), holder)?
            }
            (Role::Listed, key) if !holder.lists(key) => None,
            (Role::Listed, key) => share.taken(job, &pair.1, || {
                item(job, drawn, &pair.1, holder.listing(key))
            })?,
            (found, key) => match found.within(key) {
                Some(inside) => {
                    // What the object holds as its own resources.
                    let theirs = matches!((holder.at, found), (At::Object, Role::Holder))
                        && key == b"Resources";
                    let place = if theirs { At::Resources } else { At::Deeper };
                    let within = Holder {
                        at: place,
                        ..holder
                    };
                    recolour(job, drawn, (&pair.1, inside), within)?
                }
                None => None,
            },
        };
        if let Some(found) = made {
            turned.push((at, found));
        }
    }
    if turned.is_empty() {
        return Ok(None);
    }
    drop(held);
    // Copied once, but what turned grey.
    let mut grey = turned.into_iter().peekable();
    Ok(Some(
        entries
            .iter()
            .enumerate()
            .map(|(at, pair)| match grey.next_if(|found| found.0 == at) {
                Some((_, found)) => (pair.0.clone(), found),
                None => pair.clone(),
            })
            .collect(),
    ))
}

/// The colour space `value` grey, as [`space`] gives it, with `resources`' default spaces and
/// `intent`, an `Indexed` lookup written as `streams` tells, or as packed where written once.
///
/// Where `holder` holds it and `shared`, where it refers to one, turned grey once where drawn
/// alike, and where an `Indexed` one gives its base or lookup by reference, that grey part written
/// once for those alike, what else the grey depends on read into `beside` once (7.3.10).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
/// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
/// [`ErrorCode::StaleHandle`] as progress is checked.
fn shared_space(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Lazy<'_>, Intent),
    (value, end, streams): (&Object, Option<ObjectId>, Option<bool>),
    (found, shared, beside): (Holder<'_, '_>, bool, &mut Option<[u8; 32]>),
) -> Result<Option<Object>, PdfError> {
    // By the object its references end at, `end`, as [`Walk::tally`] counts them, read from there.
    let ended = end.map_or_else(|| value.clone(), Object::Reference);
    let Some(id) = end.filter(|_found| shared) else {
        let made = streamed(space(job, (spaces, resources, intent), &ended)?, streams);
        let mut turned = made.map(|grey| cleaned(found.run, &grey));
        if shared && end.is_none() {
            turned = turned.map(|space| found.gray.lookup_once(found.run, value, space));
        }
        return Ok(turned);
    };
    let context = match *beside {
        Some(known) => known,
        None => *beside.insert(depends(job, resources.scope(job)?, intent)?),
    };
    // Written once: packed where objects are.
    let packed = lookups(found.run, false);
    found.shared((id, context, true), || {
        let made = streamed(space(job, (spaces, resources, intent), &ended)?, packed);
        let Some(grey) = made else {
            return Ok(None);
        };
        let read = readable(data::resolved(job, ended.clone()))?;
        let given = read.as_ref().map_or(&Object::Null, Resolved::value);
        let turned = cleaned(found.run, &grey);
        Ok(Some(found.gray.lookup_once(found.run, given, turned)))
    })
}

/// The size of object `number` of `objects` and `overlay`, as [`data::size`] counts it, read once
/// into `sizes`.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out,
/// [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`]
/// as progress is checked.
pub(super) fn sized(
    (objects, overlay): (Objects<'_>, &Overlay),
    sizes: &mut BTreeMap<u32, u64>,
    number: u32,
) -> Result<u64, PdfError> {
    if let Some(&known) = sizes.get(&number) {
        return Ok(known);
    }
    let found = readable(overlay.generation(objects, number))?.flatten();
    let read = found.map_or(Ok(Object::Null), |generation| {
        overlay.resolve(objects, ObjectId { generation, number })
    });
    let bytes = readable(read)?.map_or(0, |object| data::size(&object));
    let _before: Option<u64> = sizes.insert(number, bytes);
    Ok(bytes)
}

/// `made`, a grey `Indexed` space, its lookup a stream where `streams` is given, deflated where
/// smaller and it is true, where that is shorter written than the string (7.3.4, 7.3.8, 8.6.6.3).
pub(super) fn streamed(made: Option<Object>, streams: Option<bool>) -> Option<Object> {
    let Some(flate) = streams else {
        return made;
    };
    let Some(Object::Array(mut items)) = made else {
        return made;
    };
    if let Some(slot) = items.get_mut(3)
        && let Object::String(ref table) = *slot
    {
        // As the writer writes it: literal, `\`, `(` and `)` escaped, else hexadecimal (7.3.4).
        let plain = table.iter().all(|byte| (0x20..=0x7E).contains(byte));
        let escaped = table
            .iter()
            .filter(|byte| matches!(**byte, b'\\' | b'(' | b')'))
            .count();
        let string = if plain {
            table.len().saturating_add(escaped)
        } else {
            table.len().saturating_mul(2)
        }
        .saturating_add(2);
        let packed = flate.then(|| deflated(table)).flatten();
        let entries = if packed.is_some() {
            vec![(b"Filter".to_vec(), Object::Name(b"FlateDecode".to_vec()))]
        } else {
            Vec::new()
        };
        let data = packed.unwrap_or_else(|| table.clone());
        if data.len().saturating_add(APART) < string {
            *slot = Object::Stream(entries, Box::new(Data::Bytes(Arc::from(data))));
        }
    }
    Some(Object::Array(items))
}
