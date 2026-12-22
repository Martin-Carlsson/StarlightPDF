//! Colour pages draw turned grey as it is written: content, images, shadings and the spaces that
//! name them, each colour as the renderer shows it with the resources that draw it, weighed.
//!
//! Content drawn otherwise elsewhere is copied there (ISO 32000-2:2020, 8.6, 10.4.2.2).

mod annotation;
mod budget;
mod content;
mod dictionaries;
mod fitting;
mod grids;
mod mesh;
mod picture;
mod plan;
mod scope;
mod shade;
mod spaces;
mod stored;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::{Rc, Weak};
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};
use core::mem;

use crate::crypto::sha2::sha256;
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::progress::Progress;
use crate::pull::fill;
use crate::render::colour::{Intent, Space, Spaces};
use crate::render::data::{self, Category, Resolved};
use crate::render::fixed::Fixed;
use crate::render::job::Job;
use crate::render::lent::Yield;
use crate::render::optimize::gray::content::{Context, Fate, Recalled, Renaming, Start};
use crate::render::optimize::gray::dictionaries::{
    Holder, Role, cleaned, coloured, inferred, lit, lookups, ordered, recolour, recoloured, sized,
    streamed,
};
use crate::render::optimize::gray::plan::Walk;
pub(super) use crate::render::optimize::gray::scope::run_on;
use crate::render::optimize::gray::scope::{
    Lazy, Resources, Source, identity, resourced, run_with, scoped,
};
use crate::render::optimize::gray::shade::{Checks, Packing, Sizes, Written, granted};
use crate::render::optimize::gray::spaces::{
    decimal, defaulted, defaults, depends, device, family, grey, real, space, standing, toned,
};
use crate::render::optimize::walk::{self, Begun};
use crate::render::optimize::{counted, kept, readable};
use crate::render::shading;
use crate::store::{Bounds, Objects, Store};
use crate::stream::as_stored;
use crate::writer::{ADDED, Body, CHUNK, OPERATION, Rewrite, digest, digits, report, size, unmade};
use crate::{ErrorCode, PdfError};

/// The device spaces of 1, 3 and 4 components, as bits (8.6.4).
const ALL: u8 = 7;

/// The default colour spaces that may stand for what stays in colour (8.6.5.6).
const COLOURED: [&[u8]; 2] = [b"DefaultCMYK", b"DefaultRGB"];

/// The default colour spaces, which grey content no longer needs (8.6.5.6).
const DEFAULTS: [&[u8]; 3] = [b"DefaultCMYK", b"DefaultGray", b"DefaultRGB"];

/// The most digests of uses worked out at once, each inside the one before.
///
/// Each takes some 3 KiB of stack, these less than nested content does; one deeper is worked out
/// first, from none, then those it waited for again.
const DIGESTS: usize = 16;

/// The one default colour space that stands for `DeviceGray` (8.6.5.6).
pub(super) const GRAY: [&[u8]; 1] = [b"DefaultGray"];

/// The most objects read to find those leading from a resource named again to what it draws.
const LEADS: u32 = 0x1000;

/// The categories of resources by name whose items the walk notes drawn by name (7.8.3).
const LISTS: [&[u8]; 5] = [b"ColorSpace", b"ExtGState", b"Font", b"Pattern", b"Shading"];

/// What an object written once adds beside its number and text: ` 0 obj`, `endobj`, the white
/// space about them and its cross-reference entry (7.3.10, 7.5.4).
const ONCE: u64 = 35;

/// Job budgets per page in a Gray save's pool: as many as a render's reads.
const POOLED: u64 = 4;

/// What a reference adds beside its number: ` 0 R` (7.3.10).
const REFERENCE: u64 = 4;

/// The keys that tell the role of a dictionary not known to list resources by name (7.8.3, 8.4.5,
/// 8.7.4.2, 8.7.4.3, 11.6.5.2, 11.6.6).
const ROLES: [&[u8]; 14] = [
    b"AcroForm",
    b"ColorSpace",
    b"DR",
    b"ExtGState",
    b"Font",
    b"Group",
    b"Pattern",
    b"PatternType",
    b"Resources",
    b"S",
    b"SMask",
    b"Shading",
    b"ShadingType",
    b"Type",
];

/// The bytes a saved state is charged: the 64-bit size.
const STATE: u64 = 104;

/// The digest of a use whose references never end, which draws nothing (7.3.10).
const UNENDED: [u8; 32] = [1; 32];

/// The resources named again that each object, by number, holds the category dictionary of, by
/// the use naming them, as [`Gray::renames`] keys them.
type Additions = BTreeMap<u32, Vec<(u32, u32, usize)>>;

/// Where dictionaries turning grey lie in the object holding them.
#[derive(Clone, Copy)]
enum At {
    /// Inside what the object holds, not its own `Resources`.
    Deeper,
    /// The object is them.
    Object,
    /// They are its own `Resources`.
    Resources,
}

impl At {
    /// Whether the dictionaries are the object, else its own `Resources`; none for deeper.
    const fn whole(self) -> Option<bool> {
        match self {
            Self::Deeper => None,
            Self::Object => Some(true),
            Self::Resources => Some(false),
        }
    }
}

/// Where a use begins, shared by uses alike.
struct Began {
    /// The page's content streams, for a page's (7.7.3.3).
    items: Option<Rc<[Object]>>,
    /// Where its resources are.
    source: Source,
    /// The state, of no page.
    start: Start,
}

impl Began {
    /// Whether it is `other`: of the same streams, with the same resources, from a state alike.
    fn alike(&self, other: &Self) -> bool {
        content::shared(self.items.as_ref(), other.items.as_ref())
            && self.source.alike(&other.source)
            && self.start.alike(&other.start)
    }

    /// A digest of it, alike where [`Self::alike`].
    fn key(&self) -> u64 {
        let mut text = String::new();
        let items = self
            .items
            .as_ref()
            .map_or(0, |found| Rc::as_ptr(found).cast::<Object>().addr());
        word(&mut text, size(items));
        self.source.key(&mut text);
        self.start.key(&mut text);
        head(&sha256(text.as_bytes()))
    }
}

/// What a shading's `Background` turns to (8.7.4.3).
pub(super) enum Behind {
    /// Nothing: it has none.
    Absent,
    /// This grey.
    Grey(Object),
    /// Nothing: the renderer refuses it, or it cannot be read, and the shading stays.
    Refused,
}

/// A copy made.
enum Copied {
    /// Of an object, holding references to copies of these, by number and use.
    Holder(Rc<[(u32, usize)]>),
    /// Of a content stream, image, shading or pattern, as drawn at this use.
    Use(usize),
}

/// Per object holding a reference to content drawn otherwise there than at its standing use, by
/// number: that content's number and the use.
type Copies = BTreeMap<u32, Vec<(u32, usize)>>;

/// As [`Gray::digests`] holds them.
type Digests = BTreeMap<(u32, usize), Option<[u8; 32]>>;

/// As [`Gray::dotted`] keys it.
type Dotted = (u32, Option<bool>, &'static [u8], Vec<u8>);

/// How a content stream is drawn.
struct Drawn {
    /// Where the copy of its second use is among the copies made.
    first: u32,
    /// Its id.
    id: ObjectId,
    /// Each way: the first, then one for each other.
    uses: Vec<Use>,
}

/// What resources with default spaces draw, by the object holding them, by number, and whether
/// they are it.
///
/// The images, shadings and shading patterns by reference they draw, and the `Shading` and
/// `Pattern` dictionaries by reference whose items given directly they draw, by number: it, and
/// whether of patterns (8.6.5.6).
type Draws = BTreeMap<(u32, bool, u32), (ObjectId, bool)>;

/// How colour turns grey.
pub(crate) struct Gray {
    /// The copies it may make, the writer's old numbers past the source's on: of each content
    /// stream, image, shading and pattern, by number, its uses after the first, then of the objects
    /// leading to them from resources named again.
    added: Vec<(u32, Copied)>,
    /// The resources named again that each object, by number, holds the category dictionary of.
    additions: Additions,
    /// Of images, shadings and patterns by number and use after the first, as [`Self::scopes`].
    again: BTreeMap<(u32, usize), Scoping>,
    /// Pages by number that draw as another, the one before, which they are drawn as (7.7.3.3).
    aliases: BTreeMap<u32, u32>,
    /// Per content stream and digest, the use whose copy stands for those it becomes alike at.
    alike: RefCell<BTreeMap<(u32, [u8; 32]), usize>>,
    /// Pages by number whose `Contents` refers to an array, which another page may share: that
    /// array (7.7.3.3).
    arrays: BTreeMap<u32, ObjectId>,
    /// The uses, by number and use, whose digests are being worked out, each inside the one before.
    asked: RefCell<Vec<(u32, usize)>>,
    /// The `ExtGState`, `Font`, `Pattern` and `Shading` dictionaries the resources walked refer to,
    /// by number: resources by name (7.8.3).
    categories: BTreeSet<u32>,
    /// The work left to check costly programs that may fail and convert meshes' colours, as
    /// [`Checks`] tells.
    checks: Checks,
    /// [`Self::colourful`] of each object by number, once known.
    colourful: RefCell<BTreeMap<u32, bool>>,
    /// Per object holding a reference to content drawn otherwise there than at its first use:
    /// that content's number and the use.
    copies: Copies,
    /// The use past [`DIGESTS`] whose digest was asked, until worked out first.
    deferred: Cell<Option<(u32, usize)>>,
    /// The digests of what content becomes at a use, by number and use, once known; none where
    /// working it out needs itself.
    digests: RefCell<Digests>,
    /// [`Self::direct`] of each `Shading` or `Pattern` dictionary by number, and whether of
    /// patterns, once known.
    direct: RefCell<BTreeMap<(u32, bool), bool>>,
    /// The other name of each resource named again, by its place and category and that name
    /// without the dots that keep it apart from the keys there, once known (7.8.3).
    dotted: RefCell<BTreeMap<Dotted, Rc<[u8]>>>,
    /// Content streams by number.
    drawn: BTreeMap<u32, Drawn>,
    /// What resources with default spaces draw.
    draws: Draws,
    /// How many shadings refer to each function by reference, by its key, and by that key in their
    /// space over their inputs: those the content walked draws, and as two those a category
    /// dictionary turning grey lists alike (7.10.1).
    functions: RefCell<BTreeMap<u64, u32>>,
    /// The objects holding resources walked, and the Type 3 fonts by reference, by number.
    holders: BTreeSet<u32>,
    /// The key of each function by reference the walk counted, by number: alike for functions
    /// alike (7.10.1).
    identical: BTreeMap<u32, u64>,
    /// Of each shading pattern by number and use, the shading by reference it paints at another
    /// use, by number and use (8.7.4.2).
    inner: BTreeMap<(u32, usize), (u32, usize)>,
    /// The ramp along a mesh's line checked last.
    lines: mesh::Checked,
    /// The images whose colours a soft mask's `Matte` is in, by number (11.6.5.3).
    matted: BTreeSet<u32>,
    /// Of images, shadings and patterns drawn otherwise than first, by number, where their copies
    /// are among the copies made.
    more: BTreeMap<u32, u32>,
    /// How often the resources walked name each object as a colour space, by its number (7.8.3).
    named: BTreeMap<u32, u32>,
    /// The changes.
    overlay: Arc<Overlay>,
    /// What each page's content, by the page's number, names again, once known.
    paged: RefCell<BTreeMap<u32, Renamed>>,
    /// Where items given directly in a category dictionary given directly are first drawn (8.6.5.8,
    /// 8.7.2).
    painters: Painters,
    /// What resources paint first that others chose, by the object holding them and whether they
    /// are it, else its own `Resources` (8.7.2).
    painting: BTreeMap<(u32, bool), Vec<Picked>>,
    /// The image first drawn with each soft mask, by the mask's number (11.6.5.3).
    parents: BTreeMap<u32, ObjectId>,
    /// The JPEG quality asked.
    quality: Option<u8>,
    /// What its rewrites read again.
    recalled: Rc<Recalled>,
    /// Of each image [`Self::matted`] holds, by number, whether its samples are coded again grey,
    /// once known as it or such a soft mask is written, whichever is first (11.6.5.3).
    recoded: RefCell<BTreeMap<u32, bool>>,
    /// The copies made of objects leading to resources named again, by number and what they draw
    /// otherwise: where among the copies made.
    relayed: Relayed,
    /// The resources named again, by the use naming them, its stream's number and index or the
    /// page's number and [`u32::MAX`], and the place of the operation in turn.
    renames: BTreeMap<(u32, u32, usize), Rename>,
    /// A use was turned grey.
    rewritten: Cell<bool>,
    /// Images, shadings and patterns by number: where the resources that first draw them are,
    /// where those have default spaces, else none (8.6.5.6), and the rendering intent then
    /// (8.6.5.8).
    scopes: BTreeMap<u32, (Option<Source>, Intent)>,
    /// The bytes of content of objects entries draw on, once counted.
    sizes: Sizes,
    /// What each space or `ColorSpace` dictionary a reference stands for turns to, by its number
    /// and the digest of where drawn, once known.
    spaces: RefCell<Turns>,
    /// The objects holding the resources of pages that draw an inline image across their content
    /// streams, which stays as it is (7.8.2, 8.9.7).
    spans: BTreeSet<u32>,
    /// The use each content stream drawn more than once is written as, by number, once known.
    standing: RefCell<BTreeMap<u32, usize>>,
    /// The document.
    store: Arc<Store>,
    /// Pages' thumbnails by number: images without `Subtype` (12.3.4).
    thumbs: BTreeSet<u32>,
    /// An image or shading turned grey, or an entry of resources was checked.
    ticked: Cell<bool>,
    /// The work left to convert meshes' own colours past [`Self::checks`], as [`Checks`] tells.
    tries: Checks,
    /// The uses whose digests wait for that of the use deferred, outermost first.
    waiting: RefCell<Vec<(u32, usize)>>,
    /// The objects turning grey adds, numbered past the copies.
    written: Written,
}

impl Gray {
    /// Puts in `object`, object `old` of `run`, each resource named again whose category dictionary
    /// it holds, by the name [`Self::renamed`] gives, as that it is named again for, leading to the
    /// copies drawn otherwise; whether any (7.8.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Cancelled`] by the progress callback, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit or where the copies held outgrow the decoded limit, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
    fn add(&self, run: &Rewrite<'_>, old: u32, object: &mut Object) -> Result<bool, PdfError> {
        let Some(keys) = self.additions.get(&old) else {
            return Ok(false);
        };
        // By the dictionary holding them, each read once (7.8.3).
        let mut named = Vec::new();
        for key in keys {
            let Some(rename) = self.renames.get(key) else {
                continue;
            };
            // One whose references do not end stays as drawn first (7.3.10).
            if let Some(name) =
                readable(self.renamed((run.objects, run.progress), rename))?.flatten()
            {
                named.push(((rename.place.1, rename.category), rename, name));
            }
        }
        named.sort_by(|one, other| one.0.cmp(&other.0));
        let mut changed = false;
        for group in named.chunk_by(|one, other| one.0 == other.0) {
            let Some(&((whole, category), _, _)) = group.first() else {
                continue;
            };
            let listed = match whole {
                None => Some(&mut *object),
                Some(true) => slot(object, category),
                Some(false) => slot(object, b"Resources").and_then(|found| slot(found, category)),
            };
            let Some(&mut Object::Dictionary(ref mut entries)) = listed else {
                continue;
            };
            let mut more: Vec<(Vec<u8>, Object)> = Vec::new();
            {
                let index: BTreeMap<&[u8], &Object> = entries
                    .iter()
                    .rev()
                    .map(|pair| (pair.0.as_slice(), &pair.1))
                    .collect();
                let mut made = BTreeSet::new();
                for &(_, rename, ref name) in group {
                    if index.contains_key(&**name) || !made.insert(Rc::clone(name)) {
                        continue;
                    }
                    let Some(&found) = index.get(rename.name.as_slice()) else {
                        continue;
                    };
                    // Each copy held in it until written.
                    self.written.made(run, data::size(found))?;
                    let mut value = found.clone();
                    let mut targets = rename.targets.clone();
                    targets.sort_unstable();
                    let _relayed: bool = self.relay(run, &mut value, &Rc::from(targets))?;
                    more.push((name.to_vec(), value));
                }
            }
            changed |= !more.is_empty();
            entries.append(&mut more);
        }
        Ok(changed)
    }

    /// The use whose copy stands for content stream `number`'s use `index` of `objects`: the
    /// first asked of those it becomes alike at; none where it becomes as at the use it is written
    /// as or cannot be read. `progress` may cancel.
    ///
    /// # Errors
    ///
    /// As [`Self::digest`]: [`ErrorCode::Cancelled`] by `progress`, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
    fn alike(
        &self,
        (objects, progress): (Objects<'_>, Option<&dyn Progress>),
        (number, index): (u32, usize),
    ) -> Result<Option<usize>, PdfError> {
        let read = (objects, progress);
        let digest = self.digest(read, (number, index))?;
        if digest == [0; 32]
            || digest == UNENDED
            || digest == self.digest(read, (number, self.standing_use(read, number)?))?
        {
            return Ok(None);
        }
        Ok(Some(
            *self
                .alike
                .borrow_mut()
                .entry((number, digest))
                .or_insert(index),
        ))
    }

    /// Whether the name `turned`, what the space `id` turns to, written once and referred to
    /// wherever the resources walked name `id`, is no larger than given in each (7.3.10).
    fn alone(&self, run: &Rewrite<'_>, id: ObjectId, turned: &Object) -> bool {
        let mut text = String::new();
        turned.syntax(&mut text);
        let given = size(text.len());
        let uses = u64::from(
            self.named
                .get(&id.number)
                .copied()
                .unwrap_or_default()
                .max(1),
        );
        // At most the number it is written with.
        let last = self.made(run).map_or(u64::MAX, |first| {
            u64::from(first).saturating_add(size(self.written.count()))
        });
        let number = digits(last);
        let once = number.saturating_add(given).saturating_add(ONCE);
        let referred = uses.saturating_mul(number.saturating_add(REFERENCE));
        once.saturating_add(referred) <= uses.saturating_mul(given)
    }

    /// What `task` gives in a job of its own with `resources` and its own work, as a shading's
    /// function may take a render's, but the work `job` shares where it does, with caches of colour
    /// spaces that read those kept first; `job`, around it, first reads what their scope keeps and
    /// counts again what it holds (7.10).
    ///
    /// # Errors
    ///
    /// `task`'s, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as [`Job::recount`], [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading the colour spaces.
    fn apart<T, F>(
        &self,
        (run, job): (&Rewrite<'_>, &Job<'_>),
        resources: &Resources,
        task: F,
    ) -> Result<T, PdfError>
    where
        F: FnOnce(&Job<'_>, &mut Spaces) -> Result<T, PdfError>,
    {
        if let Some(ref scope) = resources.own {
            let _read: Option<&Resolved> =
                readable(data::listed(job, scope, Category::ColorSpace))?;
        }
        job.recount()?;
        let shared = job.sharing.get().then(|| job.work.get());
        let left = Cell::new(None);
        let made = resources.within((run.objects, &self.overlay, run.progress), |inner| {
            if let Some(given) = shared {
                shade::give(run.objects, inner.work.get());
                inner.work.set(given);
                inner.sharing.set(true);
            }
            let made = self.recalled.spaced(|spaces| task(inner, spaces));
            left.set(Some(inner.work.get()));
            made
        });
        if let (Some(_), Some(found)) = (shared, left.get()) {
            job.work.set(found);
        }
        made
    }

    /// [`Self::digest`] of a use not yet known, worked out inside those [`Self::asked`] holds;
    /// past [`DIGESTS`] of them deferred, as [`Self::deferred`] tells, and nothing kept.
    ///
    /// # Errors
    ///
    /// As [`Self::digest`]; [`ErrorCode::LimitExceeded`] for references that do not end, too,
    /// where deferred.
    fn attempt(
        &self,
        read: (Objects<'_>, Option<&dyn Progress>),
        key: (u32, usize),
    ) -> Result<[u8; 32], PdfError> {
        let unended = || PdfError::unended(OPERATION);
        {
            let mut asked = self.asked.borrow_mut();
            if asked.contains(&key) || self.waiting.borrow().contains(&key) {
                return Err(unended());
            }
            if asked.len() >= DIGESTS {
                self.deferred.set(Some(key));
                return Err(unended());
            }
            asked.push(key);
        }
        let worked = self.worked(read, key);
        let _asked: Option<(u32, usize)> = self.asked.borrow_mut().pop();
        // Worked out again once the use deferred is known.
        if self.deferred.get().is_some() {
            return Err(unended());
        }
        let digest = match worked {
            Ok(found) => Some(found),
            Err(error) if error.is_unended() => None,
            Err(error) => return Err(error),
        };
        let _before: Option<Option<[u8; 32]>> = self.digests.borrow_mut().insert(key, digest);
        digest.ok_or_else(unended)
    }

    /// Notes in `found` each reference in `object` to a reference, by number, with the number its
    /// chain ends at (7.3.10).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the policy's objects or another limit, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] where `objects` report progress.
    fn chains(
        &self,
        objects: Objects<'_>,
        object: &Object,
        found: &mut BTreeMap<u32, u32>,
    ) -> Result<(), PdfError> {
        match *object {
            Object::Reference(id) => {
                if let Some(Some(end)) = readable(self.overlay.end(objects, object))?
                    && end != id
                {
                    counted(objects, found.len())?;
                    let _before: Option<u32> = found.insert(id.number, end.number);
                }
            }
            Object::Array(ref items) => {
                for item in items {
                    self.chains(objects, item, found)?;
                }
            }
            Object::Dictionary(ref entries) | Object::Stream(ref entries, _) => {
                for pair in entries {
                    self.chains(objects, &pair.1, found)?;
                }
            }
            Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::String(_) => {}
        }
        Ok(())
    }

    /// Stream `olds`, the one written then those merged into it, `entries` and `data`, grey; an
    /// image resized `to` where given; none: as it is.
    ///
    /// # Errors
    ///
    /// As [`Self::changed`]: [`ErrorCode::Malformed`] for a damaged object or, under strict, damaged content, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::BudgetExceeded`], [`ErrorCode::Io`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(crate) fn change<'run>(
        &self,
        run: &Rewrite<'run>,
        olds: &[u32],
        (entries, data): (&Dictionary, &Data),
        to: Option<[u32; 2]>,
    ) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
        self.written.free(run);
        let first = olds.first().copied().unwrap_or_default();
        match self.copied(run, first) {
            Some(&(number, Copied::Use(index))) if self.drawn.contains_key(&number) => {
                self.copy(run, (number, index), (entries, data)).map(Some)
            }
            Some(&(number, Copied::Use(index))) => {
                let again = self.again.get(&(number, index));
                self.changed(run, (&[number], again), (entries, data), to)
            }
            Some(&(_, Copied::Holder(_))) => Ok(None),
            None => self.changed(run, (olds, None), (entries, data), to),
        }
    }

    /// [`Self::change`] of a stream not copied, or of a copy of an image or shading drawn as
    /// `again` tells.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object or, under strict, damaged content, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::BudgetExceeded`], [`ErrorCode::Io`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn changed<'run>(
        &self,
        run: &Rewrite<'run>,
        (olds, again): (&[u32], Option<&Scoping>),
        (entries, data): (&Dictionary, &Data),
        to: Option<[u32; 2]>,
    ) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
        let objects = run.objects;
        let first = olds.first().copied().unwrap_or_default();
        let pictured = self.pictured(objects, olds, entries)?;
        let shaded = entries.iter().any(|pair| pair.0 == b"ShadingType");
        // An image, shading, form or pattern no page draws stays as it is.
        if !olds.iter().any(|&old| self.seen(old))
            && (pictured
                || shaded
                || readable(drawn((objects, &self.overlay), entries))? == Some(true))
        {
            return Ok(None);
        }
        if pictured {
            return self.picture(run, (olds, again), (entries, data), to);
        }
        let (resources, intent) = match again {
            Some(found) => self.scoping(objects, found)?,
            None => self.scope(objects, olds)?,
        };
        if shaded {
            self.tick(run.progress)?;
        }
        let (common, together) = if shaded {
            self.sharing(entries)
        } else {
            (false, false)
        };
        // Its function alike for each shading sharing the source's.
        let alike = Cell::new(false);
        let mut changed = if coloured(entries) {
            resources.within((objects, &self.overlay, run.progress), |job| {
                resources.recalled.spaced(|spaces| {
                    if shaded {
                        let drawn = (spaces, &resources, intent);
                        let given = (Packing::of(run), common, &self.checks);
                        let made = shade::shading(job, drawn, entries, given)?;
                        return Ok(made.map(|(found, same)| {
                            alike.set(same);
                            found
                        }));
                    }
                    let Some(role) = inferred(job, entries)? else {
                        return Ok(None);
                    };
                    let backdrop = readable(lit(job, (&resources, intent), entries))?.flatten();
                    let holder = Holder {
                        at: At::Object,
                        gray: self,
                        listed: None,
                        old: first,
                        run,
                        stream: true,
                    };
                    let drawn = (spaces, &resources, intent);
                    recoloured(job, drawn, (entries, backdrop), (role, holder))
                })
            })?
        } else {
            None
        };
        if let (Some(found), Some(from)) = (changed.as_mut(), self.made(run)) {
            if (alike.get() && common) || together {
                self.written.function(run, from, found);
            }
            self.written.shared(run, from, found);
        }
        if shaded && let Some(found) = changed.as_ref() {
            self.written.left(run, found)?;
        }
        if shaded {
            return changed.map_or_else(
                || {
                    let given = (&self.overlay, &self.lines, [&self.checks, &self.tries]);
                    mesh::change(run, given, (&resources, intent, entries), data)
                },
                |made| Ok(Some((made, Body::Kept(data.clone())))),
            );
        }
        let standing = self.standing_use((objects, run.progress), first)?;
        let made = match self.context((objects, run.progress), (first, standing))? {
            Some(context) => {
                self.paced(run.progress)?;
                content::change(run, &self.overlay, (entries, changed), data, context)?
            }
            None => changed.map(|found| (found, Body::Kept(data.clone()))),
        };
        if self.copying(first).is_none() && !self.additions.contains_key(&first) {
            return Ok(made);
        }
        // References to copies of what it draws otherwise than where first drawn.
        let mut held = Object::Dictionary(made.as_ref().map_or(entries, |found| &found.0).clone());
        let placed = self.placed(run, first, &mut held)?;
        if !(self.add(run, first, &mut held)? || placed) {
            return Ok(made);
        }
        let Object::Dictionary(found) = held else {
            return Ok(made);
        };
        Ok(Some((
            found,
            made.map_or_else(|| Body::Kept(data.clone()), |pair| pair.1),
        )))
    }

    /// Whether object `id` of `run` stays as it is in colour that a default space other than
    /// `DefaultGray` may stand for, and is painted: an image, a shading, or where `patterned` a
    /// shading pattern's, told within `job`, with `greying`, the resources turning grey and where
    /// they lie, where they draw it (8.6.5.6, 8.7.4.2).
    ///
    /// # Errors
    ///
    /// As [`Self::colours`]: [`ErrorCode::Cancelled`] by the progress callback, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects, [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for an image that cannot be read.
    fn colourful(
        &self,
        run: &Rewrite<'_>,
        job: &Job<'_>,
        (id, patterned): (ObjectId, bool),
        greying: (&Resources, (u32, At)),
    ) -> Result<bool, PdfError> {
        once((run.objects, job), &self.colourful, id.number, || {
            self.colours(run, job, (id, patterned), greying)
        })
    }

    /// [`Self::colourful`], read anew.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Cancelled`] by the progress callback, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects, [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for an image that cannot be read.
    fn colours(
        &self,
        run: &Rewrite<'_>,
        job: &Job<'_>,
        (id, patterned): (ObjectId, bool),
        greying: (&Resources, (u32, At)),
    ) -> Result<bool, PdfError> {
        let objects = run.objects;
        let read = readable(self.overlay.direct(objects, Object::Reference(id)))?;
        let found = read.unwrap_or(Object::Null);
        let (resources, intent) = self.drawing(objects, id.number, greying)?;
        let shading = data::stored(&found, b"Shading");
        let pattern = patterned
            && matches!(
                readable(self.overlay.entry(objects, &found, b"PatternType"))?,
                Some(Object::Integer(2))
            );
        let image = if let Object::Stream(ref entries, _) = found {
            self.pictured(objects, &[id.number], entries)?
        } else {
            false
        };
        let colourful = if let (true, &Object::Reference(inner)) = (pattern, shading) {
            self.colourful(run, job, (inner, false), greying)?
        } else if let Object::Stream(ref entries, ref data) = found
            && image
            && !pattern
        {
            // Of a soft mask, the matte alone turns grey (11.6.5.3).
            !self.parents.contains_key(&id.number)
                && picture::colourful(run, &self.overlay, (&resources, intent, entries), data)?
        } else {
            let given = if pattern { shading } else { &found };
            let stays = resources.within((objects, &self.overlay, run.progress), |inner| {
                self.recalled.spaced(|spaces| {
                    unshaded(inner, (spaces, &resources, intent), (given, &self.checks))
                })
            });
            readable(stays)? != Some(false)
        };
        Ok(colourful)
    }

    /// How content stream `number` of `objects` is drawn at its use `index`; none for one not
    /// walked. `progress` may cancel.
    ///
    /// # Errors
    ///
    /// As [`Self::renamed`]: [`ErrorCode::Cancelled`] by `progress`, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
    fn context(
        &self,
        (objects, progress): (Objects<'_>, Option<&dyn Progress>),
        (number, index): (u32, usize),
    ) -> Result<Option<Context>, PdfError> {
        let Some(used) = self
            .drawn
            .get(&number)
            .and_then(|found| found.uses.get(index))
        else {
            return Ok(None);
        };
        let source = &used.began.source;
        let holder = match *source {
            Source::Is(id) | Source::Own(id) => id.number,
            Source::Page(_, ref inherited) => inherited.holder,
            Source::Font(_) | Source::None => 0,
        };
        let font = match *source {
            Source::Font(ref face) => face.number(),
            Source::Is(_) | Source::None | Source::Own(_) | Source::Page(..) => None,
        };
        let mut start = used.began.start.clone();
        let widen = |at: u32| usize::try_from(at).unwrap_or(usize::MAX);
        if let (Some(lies), Some(items)) = (used.lies, used.began.items.as_ref()) {
            start.fate = lies.fate;
            start.page = Some(Begun {
                from: widen(lies.from),
                index: widen(lies.index),
                initial: lies.initial,
                items: Rc::clone(items),
                ops: widen(lies.ops),
                skip: lies.skip,
                through: lies.through.map(widen),
            });
        }
        // What it names again.
        let caller = if used.lies.is_some() {
            (used.holder, u32::MAX)
        } else {
            (number, narrow(index))
        };
        let read = (objects, progress);
        // A page's, once for all its streams.
        let known = self.paged.borrow().get(&caller.0).cloned();
        let renames = match known {
            Some(found) if used.lies.is_some() => found,
            Some(_) | None => {
                let mut listed = Vec::new();
                for (&(_, _, ordinal), rename) in self
                    .renames
                    .range((caller.0, caller.1, 0)..=(caller.0, caller.1, usize::MAX))
                {
                    if let Some(name) = self.renamed(read, rename)? {
                        listed.push(Renaming {
                            name,
                            ordinal,
                            own: rename.name.clone(),
                            size: rename.size,
                        });
                    }
                }
                let made = Renamed::from(listed);
                if used.lies.is_some() {
                    let _before: Option<Renamed> =
                        self.paged.borrow_mut().insert(caller.0, Rc::clone(&made));
                }
                made
            }
        };
        Ok(Some(Context {
            font,
            named: self.naming(holder),
            quality: self.quality,
            recalled: Rc::clone(&self.recalled),
            renames,
            resources: self.resources(objects, source)?,
            start,
        }))
    }

    /// The content stream and use a copy that is object `old` of `run` is of; none for another.
    fn copied(&self, run: &Rewrite<'_>, old: u32) -> Option<&(u32, Copied)> {
        let at = old.checked_sub(run.past())?;
        self.added.get(usize::try_from(at).ok()?)
    }

    /// Content stream `number`, `entries` and `data`, as drawn at its use `index`: its copy,
    /// referring to copies of what it draws otherwise.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object or, under strict, damaged content, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::BudgetExceeded`], [`ErrorCode::Io`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn copy<'run>(
        &self,
        run: &Rewrite<'run>,
        (number, index): (u32, usize),
        (entries, data): (&Dictionary, &Data),
    ) -> Result<(Dictionary, Body<'run>), PdfError> {
        let objects = run.objects;
        let mut changed = if coloured(entries) {
            let none = self.none();
            none.within((objects, &self.overlay, run.progress), |job| {
                let Some(role) = inferred(job, entries)? else {
                    return Ok(None);
                };
                let backdrop = readable(lit(job, (&none, Intent::default()), entries))?;
                let holder = Holder {
                    at: At::Object,
                    gray: self,
                    listed: None,
                    old: number,
                    run,
                    stream: true,
                };
                none.recalled.spaced(|spaces| {
                    let drawn = (spaces, &none, Intent::default());
                    recoloured(job, drawn, (entries, backdrop.flatten()), (role, holder))
                })
            })?
        } else {
            None
        };
        if let (Some(found), Some(first)) = (changed.as_mut(), self.made(run)) {
            self.written.shared(run, first, found);
        }
        let made = match self.context((objects, run.progress), (number, index))? {
            Some(context) => {
                self.paced(run.progress)?;
                content::change(run, &self.overlay, (entries, changed), data, context)?
            }
            None => changed.map(|found| (found, Body::Kept(data.clone()))),
        };
        let (dictionary, body) =
            made.unwrap_or_else(|| (entries.clone(), Body::Kept(data.clone())));
        let mut held = Object::Dictionary(dictionary);
        let _placed: bool = self.placed(run, number, &mut held)?;
        let _added: bool = self.add(run, number, &mut held)?;
        Ok(match held {
            Object::Dictionary(found) => (found, body),
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => (entries.clone(), body),
        })
    }

    /// Where among the copies made the copy stands for object `number` drawn at its use `index`,
    /// of `objects`; none for its standing one. `progress` may cancel.
    ///
    /// # Errors
    ///
    /// As [`Self::digest`]: [`ErrorCode::Cancelled`] by `progress`, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
    fn copy_at(
        &self,
        read: (Objects<'_>, Option<&dyn Progress>),
        (number, index): (u32, usize),
    ) -> Result<Option<u32>, PdfError> {
        if let Some(found) = self.drawn.get(&number) {
            let Some(chosen) = self.alike(read, (number, index))? else {
                return Ok(None);
            };
            return Ok(Some(
                found.first.saturating_add(narrow(chosen.saturating_sub(1))),
            ));
        }
        Ok(self
            .more
            .get(&number)
            .filter(|_| index > 0)
            .map(|first| first.saturating_add(narrow(index.saturating_sub(1)))))
    }

    /// Of each content stream object `old` refers to that is drawn otherwise there than at its
    /// first use, that and the use; for a page drawn as another, of that one (7.7.3.3).
    fn copying(&self, old: u32) -> Option<&[(u32, usize)]> {
        let holder = self.aliases.get(&old).copied().unwrap_or(old);
        self.copies.get(&holder).map(Vec::as_slice)
    }

    /// The digest of what content stream `number` of `objects` becomes at its use `index`; zeros
    /// where it cannot be read, [`UNENDED`] where references never end. `progress` may cancel.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] for references that do not end where working it out needs
    /// itself (7.3.10); else [`ErrorCode::Cancelled`] by `progress`, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
    fn digest(
        &self,
        read: (Objects<'_>, Option<&dyn Progress>),
        key: (u32, usize),
    ) -> Result<[u8; 32], PdfError> {
        let known = |at| self.digests.borrow().get(&at).copied();
        if let Some(found) = known(key) {
            return found.ok_or_else(|| PdfError::unended(OPERATION));
        }
        if !self.asked.borrow().is_empty() {
            return self.attempt(read, key);
        }
        // The outermost: each use deferred is worked out first, then those waiting for it.
        let mut current = key;
        loop {
            if let Some(found) = known(current) {
                let Some(next) = self.waiting.borrow_mut().pop() else {
                    return found.ok_or_else(|| PdfError::unended(OPERATION));
                };
                current = next;
                continue;
            }
            let tried = self.attempt(read, current);
            if let Some(deeper) = self.deferred.take() {
                self.waiting.borrow_mut().push(current);
                current = deeper;
                continue;
            }
            if known(current).is_none() {
                self.waiting.borrow_mut().clear();
                return tried;
            }
        }
    }

    /// Whether any shading drawn that the `Shading` dictionary `listed`, object `number` of `run`,
    /// gives directly, or where `patterned` a shading pattern's that the `Pattern` one does, stays
    /// as it is in colour and is painted, drawn as first drawn from that dictionary, told within
    /// `job` with `greying` as [`Self::colourful`] tells, each as [`Self::stays`] tells (8.6.5.6,
    /// 8.7.4.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Cancelled`] by the progress callback, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
    fn direct(
        &self,
        run: &Rewrite<'_>,
        job: &Job<'_>,
        (number, patterned): (u32, bool),
        listed: &Object,
        greying: (&Resources, (u32, At)),
    ) -> Result<bool, PdfError> {
        let objects = run.objects;
        once((objects, job), &self.direct, (number, patterned), || {
            let (resources, intent) = self.drawing(objects, number, greying)?;
            let category: &[u8] = if patterned { b"Pattern" } else { b"Shading" };
            for pair in data::pairs(listed).map_or(&[][..], Vec::as_slice) {
                if !self.drawn_named(((number, true), None), Some(category), &pair.0) {
                    continue;
                }
                let given = if patterned {
                    data::stored(&pair.1, b"Shading")
                } else {
                    &pair.1
                };
                if matches!(pair.1, Object::Reference(_)) || matches!(*given, Object::Reference(_))
                {
                    continue;
                }
                self.tick(run.progress)?;
                if self.stays((run, job), (&resources, intent), given)? {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    /// The resources that first draw object `number` of `objects` and the rendering intent then,
    /// as [`Self::scope`] gives them; where they are `greying`, those, read as they are, once.
    ///
    /// # Errors
    ///
    /// As [`Self::scope`]: [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`] or [`ErrorCode::LimitExceeded`] reading them, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] where `objects` report progress.
    fn drawing(
        &self,
        objects: Objects<'_>,
        number: u32,
        greying: (&Resources, (u32, At)),
    ) -> Result<(Resources, Intent), PdfError> {
        if let Some(&(Some(ref source), intent)) = self.scopes.get(&number)
            && source.held(greying.1)
        {
            return Ok((greying.0.clone(), intent));
        }
        self.scope(objects, &[number])
    }

    /// Whether content draws the resource `name` that a dictionary of `category`, any where none,
    /// lists, as [`Self::painters`] notes it where `noted` tells (7.8.3).
    fn drawn_named(&self, noted: Noted<'_>, category: Option<&[u8]>, name: &[u8]) -> bool {
        let ((number, whole), font) = noted;
        let key = font_named(font, name);
        LISTS
            .iter()
            .filter(|&&listed| category.is_none_or(|found| found == listed))
            .any(|&listed| {
                self.painters
                    .contains_key(&(number, whole, listed, key.clone()))
            })
    }

    /// What the resources at `place` draw, as [`Self::draws`] notes it.
    fn drew(&self, (old, whole): (u32, bool)) -> impl Iterator<Item = (ObjectId, bool)> + '_ {
        self.draws
            .range((old, whole, 0)..=(old, whole, u32::MAX))
            .map(|pair| *pair.1)
    }

    /// What greying the items object `old` holds depends on beside it, alike for those greyed
    /// alike: which are drawn, where and with what rendering intent each is first drawn, and the
    /// patterns chosen elsewhere it paints first; none where unknown (8.6.5.8, 8.7.2).
    fn firsts(&self, old: u32) -> Option<Vec<u64>> {
        // Where resources lie: none with default spaces, `old`'s own, or a place.
        let lie = |source: Option<&Source>, whole: bool| match source.map(Source::holder) {
            None => Some([0, 0]),
            Some(None) => None,
            Some(Some(place)) if place == (old, whole) => Some([1, 0]),
            Some(Some((number, at))) => Some([u64::from(at).saturating_add(2), u64::from(number)]),
        };
        let mut parts = Vec::new();
        let start = (old, false, &[][..], Vec::new());
        let painters = self
            .painters
            .range(start..)
            .take_while(|pair| pair.0.0 == old);
        for (&(_, whole, category, ref name), first) in painters {
            let named = head(&sha256(&[category, b"/".as_slice(), name].concat()));
            if let Some(&(ref source, intent)) = first.as_ref() {
                let [kind, at] = lie(source.as_ref(), whole)?;
                parts.extend([1, u64::from(whole), named, kind, at, rank(intent)]);
            } else {
                parts.extend([3, u64::from(whole), named]);
            }
        }
        for (&(_, whole), picked) in self.painting.range((old, false)..=(old, true)) {
            for each in picked {
                let [named, kind, at, intent] = match *each {
                    Picked::Listed(id) => [0, 4, u64::from(id.number), 0],
                    Picked::Named(ref named) => {
                        let (ref name, ref source, intent) = **named;
                        let [kind, at] = lie(Some(source), whole)?;
                        [head(&sha256(name)), kind, at, rank(intent)]
                    }
                    Picked::Object(id) => [0, 5, u64::from(id.number), 0],
                };
                parts.extend([2, u64::from(whole), named, kind, at, intent]);
            }
        }
        Some(parts)
    }

    /// Checks in `job`, before the resources that object `old` of `run` holds where `at` tells
    /// turn grey, what [`Self::keeps`] would check of what they draw that other resources draw
    /// first, `resources` unread, so that it never reads those beside them, as the render never
    /// holds two sets of resources at once (8.6.5.6).
    ///
    /// # Errors
    ///
    /// As [`Self::stays_drawn`]: [`ErrorCode::Cancelled`] by the progress callback, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects, [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for an image that cannot be read.
    fn foresee(
        &self,
        run: &Rewrite<'_>,
        (old, at): (u32, At),
        job: &Job<'_>,
        resources: &Resources,
    ) -> Result<(), PdfError> {
        let Some(whole) = at.whole().filter(|_whole| !self.spans.contains(&old)) else {
            return Ok(());
        };
        // As held by none, so none of these resources is read.
        let greying = (resources, (old, At::Deeper));
        for (id, patterned) in self.drew((old, whole)) {
            if !matches!(
                self.scopes.get(&id.number),
                Some(&(Some(ref source), _)) if !source.held((old, at))
            ) {
                continue;
            }
            self.tick(run.progress)?;
            if self.stays_drawn((run, job), (id, patterned), greying)? {
                return Ok(());
            }
        }
        Ok(())
    }

    /// The key of the function `number`: as the walk counted it, else by its number (7.10.1).
    fn function(&self, number: u32) -> u64 {
        self.identical
            .get(&number)
            .copied()
            .unwrap_or_else(|| u64::from(number))
    }

    /// What the resources `resources` in `job`, drawn with `intent` and held by object `old` of
    /// `run` where `at` tells, keep of their named spaces: on a page with an inline image across
    /// its content streams, each but `DefaultGray` and pattern spaces; where an image, a shading or
    /// a shading pattern they draw, or one others chose that they paint first, stays as it is in
    /// colour and is painted, or where what they draw is not known, their default spaces but
    /// `DefaultGray` (7.8.2, 8.6.5.6, 8.7.2, 8.7.3.3, 8.9.7).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Cancelled`] by the progress callback, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects, [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for an image that cannot be read.
    fn keeps(
        &self,
        run: &Rewrite<'_>,
        (old, at): (u32, At),
        job: &Job<'_>,
        (resources, intent): (&Resources, Intent),
    ) -> Result<Kept, PdfError> {
        if self.spans.contains(&old) {
            return Ok(Kept::Named);
        }
        let defaults = resources
            .scope(job)
            .and_then(|scope| defaulted(job, &scope, &COLOURED));
        if readable(defaults)? == Some(false) {
            return Ok(Kept::Nothing);
        }
        let Some(whole) = at.whole() else {
            return Ok(Kept::Defaults);
        };
        let greying = (resources, (old, at));
        for (id, patterned) in self.drew((old, whole)) {
            self.tick(run.progress)?;
            if self.stays_drawn((run, job), (id, patterned), greying)? {
                return Ok(Kept::Defaults);
            }
        }
        // Given directly in a dictionary given directly: drawn with these resources.
        let start = (old, whole, &[][..], Vec::new());
        let painters = self
            .painters
            .range(start..)
            .take_while(|pair| (pair.0.0, pair.0.1) == (old, whole));
        for (&(_, _, category, ref name), _) in painters {
            if !matches!(category, b"Pattern" | b"Shading") {
                continue;
            }
            let Some(listed) = readable(data::entry(job, &resources.object, category))? else {
                continue;
            };
            let item = data::stored(listed.value(), name);
            let given = if category == b"Pattern" {
                data::stored(item, b"Shading")
            } else {
                item
            };
            // One by reference is drawn by reference.
            if matches!(*given, Object::Reference(_)) {
                continue;
            }
            self.tick(run.progress)?;
            if self.stays((run, job), (resources, intent), given)? {
                return Ok(Kept::Defaults);
            }
        }
        if self.paints(run, greying, job)? {
            return Ok(Kept::Defaults);
        }
        Ok(Kept::Nothing)
    }

    /// Counts in [`Self::functions`] as shared each function, by its key, that two or more
    /// shadings the category dictionary `listed` gives directly refer to, of patterns too (7.10.1,
    /// 8.7.4.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the policy's objects.
    fn listing(&self, objects: Objects<'_>, listed: &Dictionary) -> Result<(), PdfError> {
        let mut seen = BTreeSet::new();
        for pair in listed {
            let inner = data::stored(&pair.1, b"Shading");
            let shading = if matches!(*inner, Object::Null) {
                &pair.1
            } else {
                inner
            };
            let Object::Reference(id) = *data::stored(shading, b"Function") else {
                continue;
            };
            let key = self.function(id.number);
            let entries = data::pairs(shading).map_or(&[][..], Vec::as_slice);
            for found in [key, spanned(key, entries)] {
                if seen.insert(found) {
                    continue;
                }
                let mut counts = self.functions.borrow_mut();
                if !counts.contains_key(&found) {
                    counted(objects, counts.len())?;
                }
                let uses = counts.entry(found).or_default();
                *uses = (*uses).max(2);
            }
        }
        Ok(())
    }

    /// `turned`, the `Indexed` space `value` grey, its base and lookup, where `value` gives them
    /// by reference, written by `run` once for those alike, referred to (7.3.10, 8.6.6.3).
    fn lookup_once(&self, run: &Rewrite<'_>, value: &Object, mut turned: Object) -> Object {
        let given = data::items(value).unwrap_or_default();
        if shared_parts(value)
            && let Object::Array(ref mut items) = turned
            && let Some(first) = self.made(run)
        {
            for at in [1, 3] {
                if let Some(&Object::Reference(_)) = given.get(at)
                    && let Some(slot) = items.get_mut(at)
                    && let Some(found) = self.written.refer(run, (first, false), slot)
                {
                    *slot = found;
                }
            }
        }
        turned
    }

    /// The number of the first object [`Self::written`] holds: past the copies.
    fn made(&self, run: &Rewrite<'_>) -> Option<u32> {
        run.past()
            .checked_add(u32::try_from(self.added.len()).ok()?)
    }

    /// The rendering intent the resources object `holder` holds turn their named spaces grey with;
    /// none where they keep them or none holds them (7.8.3, 8.6.5.8).
    fn naming(&self, holder: u32) -> Option<Intent> {
        (holder != 0 && !self.spans.contains(&holder)).then(|| {
            self.scopes
                .get(&holder)
                .map_or_else(Intent::default, |found| found.1)
        })
    }

    /// How the document of `store` and `overlay`, walked in `bounds`, turns grey, images coded as
    /// JPEG at `quality`; `progress` may cancel.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Cancelled`] by `progress`, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] reading the source, as [`walk::document`] and [`Walk::placing`].
    pub(crate) fn new(
        (store, bounds): (&Arc<Store>, &Bounds),
        overlay: &Arc<Overlay>,
        progress: Option<&dyn Progress>,
        quality: Option<u8>,
    ) -> Result<Self, PdfError> {
        let mut walked = Walk::default();
        walk::document((store, bounds), overlay, progress, &mut walked)?;
        let page = walk::work(store.objects(OPERATION).within(bounds)).saturating_mul(POOLED);
        bounds.pooled.set(Some(walked.pages.saturating_mul(page)));
        let recalled = Rc::<Recalled>::default();
        // What it keeps gives way to any job of the save short of room.
        let weak: Weak<Recalled> = Rc::downgrade(&recalled);
        let reused: Weak<dyn Yield> = weak;
        let checks = Checks::joined(bounds, reused);
        let mut copies = Copies::new();
        let mut added = Vec::new();
        for (&number, found) in &mut walked.drawn {
            found.first = narrow(added.len());
            for (index, used) in found.uses.iter().enumerate().skip(1) {
                added.push((number, Copied::Use(index)));
                // Where the object holding it draws it otherwise too, as first drawn.
                let alone = walked
                    .holding
                    .get(&(number, used.holder))
                    .is_none_or(|&known| known == narrow(index));
                if used.holder != 0 && alone {
                    copies.entry(used.holder).or_default().push((number, index));
                }
            }
        }
        let mut more = BTreeMap::new();
        for &(number, index) in walked.again.keys() {
            if index == 1 {
                let _before: Option<u32> = more.insert(number, narrow(added.len()));
            }
            added.push((number, Copied::Use(index)));
        }
        let objects = store.objects(OPERATION).within(bounds);
        let (additions, relayed) = walked.placing((objects, overlay), (&mut copies, &mut added))?;
        // The uses' states and lists stay to the save's end; the places go.
        bounds.set_holding(walked.held.saturating_add(bounds.ends_bytes()));
        Ok(Self {
            added,
            additions,
            again: walked.again,
            aliases: walked.aliases,
            alike: RefCell::default(),
            arrays: walked.arrays,
            asked: RefCell::default(),
            categories: walked.categories,
            checks,
            colourful: RefCell::default(),
            copies,
            deferred: Cell::new(None),
            digests: RefCell::default(),
            direct: RefCell::default(),
            dotted: RefCell::default(),
            drawn: walked.drawn,
            draws: walked.draws,
            functions: RefCell::new(walked.functions),
            holders: walked.tallied,
            identical: walked.identical,
            inner: walked.inner,
            lines: Cell::new(None),
            matted: walked.parents.values().map(|id| id.number).collect(),
            more,
            named: walked.named,
            overlay: Arc::clone(overlay),
            paged: RefCell::default(),
            painters: walked.painters,
            painting: walked.painting,
            parents: walked.parents,
            quality,
            recalled,
            recoded: RefCell::default(),
            relayed,
            renames: walked
                .renames
                .into_iter()
                .filter(|pair| !pair.1.targets.is_empty())
                .collect(),
            rewritten: Cell::new(false),
            scopes: walked.scopes,
            sizes: RefCell::default(),
            spaces: RefCell::default(),
            spans: walked.spans,
            standing: RefCell::default(),
            store: Arc::clone(store),
            thumbs: walked.thumbs,
            ticked: Cell::new(false),
            tries: Checks::default(),
            waiting: RefCell::default(),
            written: Written::beside(walked.held),
        })
    }

    /// No resources.
    fn none(&self) -> Resources {
        Resources::new(Object::Null, &self.recalled)
    }

    /// Object `old`, `object`, no stream, grey, or a copy it makes: the content stream copied,
    /// made grey where written; none: as it is.
    ///
    /// # Errors
    ///
    /// As [`Self::recoloured`]: [`ErrorCode::Cancelled`] by the progress callback, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
    pub(crate) fn object(
        &self,
        run: &Rewrite<'_>,
        old: u32,
        object: &Object,
    ) -> Result<Option<Object>, PdfError> {
        self.written.free(run);
        let objects = run.objects;
        if let Some(place) = self.made(run).and_then(|first| old.checked_sub(first)) {
            return Ok(self.written.get(place));
        }
        let Some(&(number, ref copy)) = self.copied(run, old) else {
            return self.recoloured(run, (old, None), object);
        };
        let Some(generation) = readable(self.overlay.generation(objects, number))?.flatten() else {
            return Ok(None);
        };
        let id = ObjectId { generation, number };
        let Some(mut read) = readable(self.overlay.resolve(objects, id))? else {
            return Ok(None);
        };
        unmade(run, &mut read, run.past());
        if matches!(read, Object::Stream(..)) {
            return Ok(matches!(*copy, Copied::Use(_)).then_some(read));
        }
        let made = match *copy {
            Copied::Holder(ref targets) => {
                let mut held = self.recoloured(run, (number, None), &read)?.unwrap_or(read);
                let _relayed: bool = self.relay(run, &mut held, targets)?;
                held
            }
            Copied::Use(index) => {
                let again = self.again.get(&(number, index));
                self.recoloured(run, (number, again.map(|found| (index, found))), &read)?
                    .unwrap_or(read)
            }
        };
        Ok(Some(made))
    }

    /// What turning object `old` grey depends on beside it, read in `bounds`, alike for objects
    /// turned alike: whether drawn; for content, what it becomes where first drawn; the resources that draw it
    /// and, but in a device space named, the rendering intent; for a soft mask, all of its image
    /// but its soft mask, which its matte follows; the copy each reference it holds turns to; what
    /// [`Self::firsts`] tells; for a category dictionary the walk read, whether its keys would tell
    /// another role (7.8.3, 8.6.5.8).
    pub(crate) fn owner(&self, bounds: &Bounds, old: u32) -> Option<u64> {
        let unique = 1_u64.wrapping_shl(62) | u64::from(old);
        // What names resources again, or paints a shading drawn otherwise, is its own.
        let Some(firsts) = self
            .firsts(old)
            .filter(|_| !self.additions.contains_key(&old) && !self.inner.contains_key(&(old, 0)))
        else {
            return Some(unique);
        };
        let objects = self.store.objects(OPERATION).within(bounds);
        let drawn = self.drawn.contains_key(&old).then(|| {
            let read = (objects, None);
            self.standing_use(read, old)
                .and_then(|at| self.digest(read, (old, at)))
                .map_or(unique, |found| head(&found))
        });
        let read = |number: u32| {
            let found = self.overlay.generation(objects, number)?;
            found.map_or(Ok(Object::Null), |generation| {
                self.overlay
                    .resolve(objects, ObjectId { generation, number })
            })
        };
        // In a device space named, without default spaces, grey whatever the intent (8.6.5.8).
        let device = |number: u32| {
            read(number)
                .and_then(|object| self.overlay.entry(objects, &object, b"ColorSpace"))
                .is_ok_and(|space| {
                    matches!(
                        data::name(&space),
                        Some(b"DeviceCMYK" | b"DeviceGray" | b"DeviceRGB")
                    )
                })
        };
        let scoped = |number: u32| {
            let &(ref source, intent) = self.scopes.get(&number)?;
            let at = match *source {
                Some(Source::Is(id) | Source::Own(id) | Source::Page(id, _)) => {
                    u64::from(id.number)
                }
                Some(Source::Font(_) | Source::None) => return Some(unique),
                None if rank(intent) == 0 || device(number) => return None,
                None => 0,
            };
            Some(1_u64.wrapping_shl(61) | rank(intent).wrapping_shl(32) | at)
        };
        let scope = scoped(old);
        // Its matte follows whether its image's samples are coded again, which all of the image
        // decides (11.6.5.3).
        let matte = self.parents.get(&old).map(|&id| {
            let Ok(Object::Stream(entries, data)) = self.overlay.resolve(objects, id) else {
                return unique;
            };
            let Ok(stored) = digested(objects, &data) else {
                return unique;
            };
            // Of entries in any order (7.3.7).
            let mut kept: Dictionary = entries
                .into_iter()
                .filter(|pair| !matches!(pair.0.as_slice(), b"Length" | b"SMask"))
                .collect();
            kept.sort_by(|one, other| one.0.cmp(&other.0));
            let mut text = scoped(id.number).unwrap_or_default().to_string();
            text.push(' ');
            Object::Dictionary(kept).syntax(&mut text);
            let mut bytes = text.into_bytes();
            bytes.extend_from_slice(&stored);
            head(&sha256(&bytes))
        });
        // Greyed by name, unlike one alike the walk did not read.
        let named = self.categories.contains(&old).then(|| {
            let Ok(object) = read(old) else {
                return Some(unique);
            };
            data::pairs(&object)
                .is_some_and(|entries| {
                    entries
                        .iter()
                        .any(|pair| ROLES.contains(&pair.0.as_slice()))
                })
                .then_some(1_u64.wrapping_shl(60))
        });
        let listed = self.copying(old).unwrap_or_default();
        let unseen = (!self.seen(old)).then_some(1_u64.wrapping_shl(59));
        let keys = [drawn, scope, matte, named.flatten(), unseen];
        if listed.is_empty() && firsts.is_empty() && keys.iter().flatten().count() < 2 {
            return keys.into_iter().flatten().next();
        }
        let mut parts = keys.map(Option::unwrap_or_default).to_vec();
        parts.push(size(firsts.len()));
        parts.extend(firsts);
        for &(number, index) in listed {
            let Ok(chosen) = self.copy_at((objects, None), (number, index)) else {
                return Some(unique);
            };
            let to = chosen.map_or(0, |found| u64::from(found).saturating_add(1));
            parts.extend([u64::from(number), to]);
        }
        let mut text = Vec::new();
        for part in parts {
            text.extend_from_slice(part.to_string().as_bytes());
            text.push(b' ');
        }
        Some(head(&sha256(&text)))
    }

    /// Tells `progress` of progress as a use turns grey, but the first: each reads its content
    /// anew.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Cancelled`] when `progress` stops, as [`Self::told`].
    fn paced(&self, progress: Option<&dyn Progress>) -> Result<(), PdfError> {
        if self.rewritten.replace(true) {
            self.told(progress)?;
        }
        Ok(())
    }

    /// Whether a shading pattern other resources chose that `greying`, the resources and where
    /// they lie, paint first stays as it is in colour and is painted, told within `job` as
    /// [`Self::keeps`] tells (8.6.5.6, 8.7.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Cancelled`] by the progress callback, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects, [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for an image that cannot be read.
    fn paints(
        &self,
        run: &Rewrite<'_>,
        greying: (&Resources, (u32, At)),
        job: &Job<'_>,
    ) -> Result<bool, PdfError> {
        let (resources, (old, at)) = greying;
        let Some(whole) = at.whole() else {
            return Ok(false);
        };
        for picked in self
            .painting
            .get(&(old, whole))
            .map_or(&[][..], Vec::as_slice)
        {
            self.tick(run.progress)?;
            let stays = match *picked {
                Picked::Listed(id) => {
                    let Some(read) = readable(data::resolve(job, &Object::Reference(id)))? else {
                        continue;
                    };
                    self.direct(run, job, (id.number, true), read.value(), greying)?
                }
                Picked::Named(ref named) => {
                    let (ref name, ref source, painted) = **named;
                    // Read where chosen, as the render holds those resources while it paints.
                    let read = self.resources(run.objects, source)?;
                    let chosen = if let Object::Reference(id) = *read {
                        let found = readable(data::resolve(job, &Object::Reference(id)))?;
                        found.map(|known| known.shared())
                    } else {
                        Some(read)
                    };
                    let listed = chosen.as_deref().map_or(&Object::Null, |found| {
                        data::stored(data::stored(found, b"Pattern"), name)
                    });
                    let given = data::stored(listed, b"Shading");
                    if let Object::Reference(id) = *given {
                        self.colourful(run, job, (id, false), greying)?
                    } else {
                        self.stays((run, job), (resources, painted), given)?
                    }
                }
                Picked::Object(id) => self.colourful(run, job, (id, true), greying)?,
            };
            if stays {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The image first drawn with the soft mask `number` of `objects`, the resources that draw it
    /// and the rendering intent then; none for no soft mask, or where it cannot be read (11.6.5.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`] or [`ErrorCode::LimitExceeded`] reading objects, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] where `objects` report progress.
    fn parent(
        &self,
        objects: Objects<'_>,
        number: u32,
    ) -> Result<Option<(Object, Resources, Intent)>, PdfError> {
        let Some(&id) = self.parents.get(&number) else {
            return Ok(None);
        };
        let Some(image) = readable(self.overlay.resolve(objects, id))? else {
            return Ok(None);
        };
        let (resources, intent) = self.scope(objects, &[id.number])?;
        Ok(Some((image, resources, intent)))
    }

    /// The image `entries` and `data`, of objects `olds`, of `run`, grey, resized `to` where
    /// given; none: as it is. Of a soft mask, the matte turns grey only where its image's samples
    /// do (11.6.5.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Cancelled`] by the progress callback, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] reading the source, [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for an image that cannot be read.
    fn picture<'run>(
        &self,
        run: &Rewrite<'run>,
        (olds, again): (&[u32], Option<&Scoping>),
        (entries, data): (&Dictionary, &Data),
        to: Option<[u32; 2]>,
    ) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
        let objects = run.objects;
        let first = olds.first().copied().unwrap_or_default();
        if let Some(&id) = self.parents.get(&first)
            && !self.recoded(run, id)?
        {
            return Ok(None);
        }
        self.tick(run.progress)?;
        let (resources, intent) = match again {
            Some(found) => self.scoping(objects, found)?,
            None => self.scope(objects, olds)?,
        };
        let asked = (&self.overlay, self.quality, to);
        let parent = self.parent(objects, first)?;
        let drawn = parent.as_ref().map(|found| (&found.0, &found.1, found.2));
        let made = picture::change(run, asked, (&resources, intent, entries), data, drawn)?;
        let coded = matches!(made, Some((_, Body::Made(..))));
        let matted = olds.iter().copied().filter(|old| self.matted.contains(old));
        for old in matted.filter(|_| again.is_none()) {
            counted(objects, self.recoded.borrow().len())?;
            let _before: Option<bool> = self.recoded.borrow_mut().insert(old, coded);
        }
        Ok(made)
    }

    /// Whether the stream `entries`, of objects `olds`, is an image: of that `Subtype`, or a
    /// thumbnail or soft mask, of any (8.9.5, 11.6.5.3, 12.3.4).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`] or [`ErrorCode::LimitExceeded`] reading its `Subtype`, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] where `objects` report progress.
    fn pictured(
        &self,
        objects: Objects<'_>,
        olds: &[u32],
        entries: &Dictionary,
    ) -> Result<bool, PdfError> {
        let read = (objects, &*self.overlay);
        let named = readable(listed(read, entries, b"Subtype"))?
            .is_some_and(|found| data::name(&found) == Some(b"Image"));
        let drawn = |old: &u32| self.thumbs.contains(old) || self.parents.contains_key(old);
        Ok(named || olds.iter().any(drawn))
    }

    /// Puts in `object`, object `old` of `run`, for each content it refers to that is drawn
    /// otherwise there than where first drawn, a reference to the copy drawn so; whether any.
    ///
    /// # Errors
    ///
    /// As [`Self::digest`]: [`ErrorCode::Cancelled`] by the progress callback, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
    fn placed(&self, run: &Rewrite<'_>, old: u32, object: &mut Object) -> Result<bool, PdfError> {
        let Some(listed) = self.copying(old) else {
            return Ok(false);
        };
        let past = run.past();
        let mut changed = false;
        let mut chains: Option<BTreeMap<u32, u32>> = None;
        for &(number, index) in listed {
            let read = (run.objects, run.progress);
            // One whose references do not end stays as drawn first (7.3.10).
            let Some(at) = readable(self.copy_at(read, (number, index)))?.flatten() else {
                continue;
            };
            // A list of its own (7.7.3.3).
            if !changed
                && let Some(&array) = self.arrays.get(&old)
                && let Some(items @ Object::Array(_)) =
                    readable(self.overlay.resolve(run.objects, array))?
            {
                object.set(b"Contents", Some(items));
            }
            let copy = ObjectId {
                generation: ADDED,
                number: past.saturating_add(at),
            };
            // Through references to references too, read before any is replaced (7.3.10).
            if chains.is_none() {
                let mut links = BTreeMap::new();
                self.chains(run.objects, object, &mut links)?;
                chains = Some(links);
            }
            let ends = chains.as_ref();
            let ended = |id: ObjectId| {
                id.number == number || ends.and_then(|links| links.get(&id.number)) == Some(&number)
            };
            let _replaced: bool = replace(object, &ended, &Object::Reference(copy));
            changed = true;
        }
        Ok(changed)
    }

    /// Whether the samples of image `id` of `run`, which a soft mask's matte is in, are coded
    /// again grey as it is written, worked out once (11.6.5.3).
    ///
    /// # Errors
    ///
    /// As [`Self::picture`]: [`ErrorCode::Cancelled`] by the progress callback, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] reading the source, [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for an image that cannot be read.
    fn recoded(&self, run: &Rewrite<'_>, id: ObjectId) -> Result<bool, PdfError> {
        if let Some(&known) = self.recoded.borrow().get(&id.number) {
            return Ok(known);
        }
        let objects = run.objects;
        // Of a soft mask itself, the matte alone turns grey.
        let found = readable(self.overlay.resolve(objects, id))?
            .filter(|_found| !self.parents.contains_key(&id.number));
        let Some(Object::Stream(entries, data)) = found else {
            return Ok(false);
        };
        if !self.pictured(objects, &[id.number], &entries)? {
            return Ok(false);
        }
        let made = self.picture(run, (&[id.number], None), (&entries, &data), None)?;
        Ok(matches!(made, Some((_, Body::Made(..)))))
    }

    /// [`Self::object`] of object `old`, `object`, no copy; or of a copy of a shading or pattern
    /// drawn at its use `again` tells, as it tells.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Cancelled`] by the progress callback, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
    fn recoloured(
        &self,
        run: &Rewrite<'_>,
        (old, again): (u32, Option<(usize, &Scoping)>),
        object: &Object,
    ) -> Result<Option<Object>, PdfError> {
        let objects = run.objects;
        let listed = matches!(*object, Object::Dictionary(ref entries) if coloured(entries));
        let shading = data::pairs(object)
            .is_some_and(|entries| entries.iter().any(|pair| pair.0 == b"ShadingType"));
        let mut grey = if listed {
            if shading {
                self.tick(run.progress)?;
            }
            let (resources, intent) = match again {
                Some((_, found)) => self.scoping(objects, found)?,
                None => self.scope(objects, &[old])?,
            };
            let greyed = resources.within((objects, &self.overlay, run.progress), |job| {
                let Object::Dictionary(ref entries) = *object else {
                    return Ok(None);
                };
                // Resources of a category given by reference: as the walk read them, else of no type
                // (7.8.3).
                let role = if self.categories.contains(&old) {
                    Role::Listed
                } else {
                    let typed = entries.iter().any(|pair| pair.0 == b"Type");
                    let found = inferred(job, entries)?;
                    let Some(known) = found.or_else(|| (!typed).then_some(Role::Listed)) else {
                        return Ok(None);
                    };
                    known
                };
                // A resource no page draws stays as it is.
                let walked = match role {
                    Role::Listed => self.categories.contains(&old),
                    Role::Mask | Role::Pattern | Role::Shading | Role::State => {
                        self.scopes.contains_key(&old)
                    }
                    Role::Group | Role::Holder | Role::Own | Role::Resources => true,
                };
                if !walked {
                    return Ok(None);
                }
                let holder = Holder {
                    at: At::Object,
                    gray: self,
                    listed: None,
                    old,
                    run,
                    stream: false,
                };
                self.recalled.spaced(|spaces| {
                    recolour(job, (spaces, &resources, intent), (object, role), holder)
                })
            });
            // One whose entries cannot be read stays as it is.
            readable(greyed)?.flatten()
        } else {
            None
        };
        let failed = Cell::new(None);
        let read = |id: ObjectId| {
            readable(self.overlay.resolve(objects, id)).unwrap_or_else(|error| {
                failed.set(Some(error));
                None
            })
        };
        let turned = annotation::greyed(grey.as_ref().unwrap_or(object), &read);
        if let Some(error) = failed.into_inner() {
            return Err(error);
        }
        if let Some(found) = turned {
            grey = Some(found);
        }
        if let (Some(found), Some(first)) = (grey.as_mut(), self.made(run)) {
            self.written.share(run, first, found);
        }
        let index = again.map_or(0, |found| found.0);
        let inner = self.inner.get(&(old, index));
        if self.copying(old).is_none() && !self.additions.contains_key(&old) && inner.is_none() {
            return Ok(grey);
        }
        let mut held = grey.clone().unwrap_or_else(|| object.clone());
        let placed = self.placed(run, old, &mut held)?;
        let added = self.add(run, old, &mut held)?;
        // Its shading as drawn there (8.7.4.2).
        let painted = match inner {
            Some(&target) => self.relay(run, &mut held, &Rc::from([target]))?,
            None => false,
        };
        Ok(if placed || added || painted {
            Some(held)
        } else {
            grey
        })
    }

    /// `made`, what the image `entries`, of objects `olds`, of `run` turns to, its `ColorSpace`,
    /// where `entries` refers to one and it is still `greyed`, an array, a reference to that,
    /// written once for those alike; where an `Indexed` one gives its base or lookup by reference,
    /// that grey part so (7.3.10, 8.6.6.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`] or [`ErrorCode::LimitExceeded`] reading objects.
    pub(crate) fn referred<'run>(
        &self,
        run: &Rewrite<'run>,
        (olds, entries, greyed): (&[u32], &Dictionary, Option<&Object>),
        mut made: (Dictionary, Body<'run>),
    ) -> Result<(Dictionary, Body<'run>), PdfError> {
        let Some(given) = entries.iter().find(|pair| pair.0 == b"ColorSpace") else {
            return Ok(made);
        };
        let referring = if let Object::Reference(id) = given.1 {
            Some(id)
        } else {
            None
        };
        if !(referring.is_some() || shared_parts(&given.1))
            || !self.pictured(run.objects, olds, entries)?
        {
            return Ok(made);
        }
        let Some(space) = greyed else {
            return Ok(made);
        };
        let Some(slot) = made
            .0
            .iter_mut()
            .find(|pair| pair.0 == b"ColorSpace" && digest(&pair.1) == digest(space))
        else {
            return Ok(made);
        };
        let Some(id) = referring else {
            slot.1 = self.lookup_once(run, &given.1, mem::replace(&mut slot.1, Object::Null));
            return Ok(made);
        };
        if let Some(first) = self.made(run)
            && matches!(*space, Object::Array(_))
        {
            let read = readable(self.overlay.resolve(run.objects, id))?;
            let source = read.unwrap_or(Object::Null);
            let turned = self.lookup_once(run, &source, cleaned(run, space));
            if let Some(reference) = self.written.refer(run, (first, true), &turned) {
                slot.1 = reference;
            }
        }
        Ok(made)
    }

    /// `object` with each reference in it to what `targets` lists, by number and use, the copy
    /// standing for it, and to an object leading to them its copy leading to those; whether any.
    ///
    /// # Errors
    ///
    /// As [`Self::digest`]: [`ErrorCode::Cancelled`] by the progress callback, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
    fn relay(
        &self,
        run: &Rewrite<'_>,
        object: &mut Object,
        targets: &Rc<[(u32, usize)]>,
    ) -> Result<bool, PdfError> {
        Ok(match *object {
            Object::Reference(_) => {
                let Some(Some(end)) = readable(self.overlay.end(run.objects, object))? else {
                    return Ok(false);
                };
                let read = (run.objects, run.progress);
                // One whose references do not end stays as drawn first (7.3.10).
                let copy = match targets.iter().find(|found| found.0 == end.number) {
                    Some(&found) => readable(self.copy_at(read, found))?.flatten(),
                    None => self.relayed.get(&(end.number, Rc::clone(targets))).copied(),
                };
                let Some(at) = copy else {
                    return Ok(false);
                };
                *object = Object::Reference(ObjectId {
                    generation: ADDED,
                    number: run.past().saturating_add(at),
                });
                true
            }
            Object::Array(ref mut items) => {
                let mut any = false;
                for item in items {
                    any |= self.relay(run, item, targets)?;
                }
                any
            }
            Object::Dictionary(ref mut entries) => {
                let mut any = false;
                for pair in entries {
                    any |= self.relay(run, &mut pair.1, targets)?;
                }
                any
            }
            Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Stream(..)
            | Object::String(_) => false,
        })
    }

    /// The name `rename` names its resource by again in `objects`: its own, a dot and where among
    /// the copies made what it draws otherwise stands, else their digest, with dots until no other
    /// in its category dictionary has it; none where each stands as drawn first. `progress` may
    /// cancel.
    ///
    /// # Errors
    ///
    /// As [`Self::digest`]: [`ErrorCode::Cancelled`] by `progress`, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
    fn renamed(
        &self,
        read: (Objects<'_>, Option<&dyn Progress>),
        rename: &Rename,
    ) -> Result<Option<Rc<[u8]>>, PdfError> {
        let mut copies = Vec::new();
        let mut targets = rename.targets.clone();
        targets.sort_unstable();
        for target in targets {
            copies.push(self.copy_at(read, target)?);
        }
        if copies.iter().all(Option::is_none) {
            return Ok(None);
        }
        let tag = if let [Some(at)] = *copies.as_slice() {
            at.to_string()
        } else {
            let mut text = String::new();
            for found in &copies {
                word(&mut text, found.map_or(u64::MAX, u64::from));
            }
            format!("{:x}", head(&sha256(text.as_bytes())))
        };
        let mut base = rename.name.clone();
        base.push(b'.');
        base.extend_from_slice(tag.as_bytes());
        let key = (rename.place.0, rename.place.1, rename.category, base);
        if let Some(known) = self.dotted.borrow().get(&key) {
            return Ok(Some(Rc::clone(known)));
        }
        // The fewest dots after it that no key there takes, in one pass.
        let taken = rename.taken.as_deref().unwrap_or_default();
        let from = taken.partition_point(|found| *found < key.3);
        let mut used = vec![false; taken.len().saturating_add(1)];
        for found in taken.get(from..).unwrap_or_default() {
            let Some(rest) = found.strip_prefix(key.3.as_slice()) else {
                break;
            };
            if rest.iter().all(|&byte| byte == b'.')
                && let Some(slot) = used.get_mut(rest.len())
            {
                *slot = true;
            }
        }
        let dots = used.iter().position(|&one| !one).unwrap_or_default();
        let mut name = key.3.clone();
        name.resize(name.len().saturating_add(dots), b'.');
        let made: Rc<[u8]> = Rc::from(name);
        let _before: Option<Rc<[u8]>> = self.dotted.borrow_mut().insert(key, Rc::clone(&made));
        Ok(Some(made))
    }

    /// The resources of `source`, shared; none where they cannot be read.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`] or [`ErrorCode::LimitExceeded`] reading them, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] where `objects` report progress.
    fn resources(&self, objects: Objects<'_>, source: &Source) -> Result<Rc<Object>, PdfError> {
        self.recalled.resources(objects, &self.overlay, source)
    }

    /// The resources that first draw `olds`, for one first drawn with default spaces, else none,
    /// and the rendering intent then.
    ///
    /// # Errors
    ///
    /// As [`Self::resources`]: [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`] or [`ErrorCode::LimitExceeded`] reading them, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] where `objects` report progress.
    fn scope(&self, objects: Objects<'_>, olds: &[u32]) -> Result<(Resources, Intent), PdfError> {
        olds.iter()
            .find_map(|old| self.scopes.get(old))
            .map_or_else(
                || Ok((self.none(), Intent::default())),
                |first| self.scoping(objects, first),
            )
    }

    /// The resources `first` tells of, where they have default spaces, else none, and the
    /// rendering intent it holds.
    ///
    /// # Errors
    ///
    /// As [`Self::resources`]: [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`] or [`ErrorCode::LimitExceeded`] reading them, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] where `objects` report progress.
    fn scoping(
        &self,
        objects: Objects<'_>,
        &(ref source, intent): &(Option<Source>, Intent),
    ) -> Result<(Resources, Intent), PdfError> {
        let Some(found) = source.as_ref() else {
            return Ok((self.none(), intent));
        };
        let resources = Resources {
            fit: Rc::default(),
            object: self.resources(objects, found)?,
            own: None,
            recalled: Rc::clone(&self.recalled),
        };
        Ok((resources, intent))
    }

    /// Whether the walk saw object `old` drawn, or holding resources drawn with: else, a resource
    /// no page draws, it stays as it is (7.8.3).
    fn seen(&self, old: u32) -> bool {
        self.drawn.contains_key(&old)
            || self.scopes.contains_key(&old)
            || self.parents.contains_key(&old)
            || self.thumbs.contains(&old)
            || self.categories.contains(&old)
            || self.holders.contains(&old)
    }

    /// Whether two or more shadings refer to a function alike the one the shading `entries`
    /// refers to, and whether two or more do so in its space over its inputs, as
    /// [`Self::functions`] counts those the content walked draws and those category dictionaries
    /// list (7.3.10).
    fn sharing(&self, entries: &Dictionary) -> (bool, bool) {
        let found = entries.iter().find(|pair| pair.0 == b"Function");
        let Some(&(_, Object::Reference(id))) = found else {
            return (false, false);
        };
        let key = self.function(id.number);
        let counts = self.functions.borrow();
        let shared = |counted: u64| counts.get(&counted).is_some_and(|&uses| uses > 1);
        (shared(key), shared(spanned(key, entries)))
    }

    /// Objects `olds` of `run`, each copy as the object it copies.
    pub(crate) fn sources(&self, run: &Rewrite<'_>, olds: &[u32]) -> Vec<u32> {
        olds.iter()
            .map(|&old| self.copied(run, old).map_or(old, |found| found.0))
            .collect()
    }

    /// The use content stream `number` of `objects` is written as: where references in its first
    /// never end, so that it draws nothing either way, the first that can be read; else its first.
    /// `progress` may cancel.
    ///
    /// # Errors
    ///
    /// As [`Self::digest`]: [`ErrorCode::Cancelled`] by `progress`, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
    fn standing_use(
        &self,
        read: (Objects<'_>, Option<&dyn Progress>),
        number: u32,
    ) -> Result<usize, PdfError> {
        let Some(found) = self.drawn.get(&number).filter(|found| found.uses.len() > 1) else {
            return Ok(0);
        };
        if let Some(&known) = self.standing.borrow().get(&number) {
            return Ok(known);
        }
        let mut standing = 0;
        if self.digest(read, (number, 0))? == UNENDED {
            for index in 1..found.uses.len() {
                if ![[0; 32], UNENDED].contains(&self.digest(read, (number, index))?) {
                    standing = index;
                    break;
                }
            }
        }
        let _new: Option<usize> = self.standing.borrow_mut().insert(number, standing);
        Ok(standing)
    }

    /// Whether the item `given` directly, drawn with `resources` and `intent`, stays as
    /// [`unshaded`] tells in `job`: a shading as [`Self::apart`] runs it (7.10, 8.7.4.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as [`Job::spend`], [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
    fn stays(
        &self,
        (run, job): (&Rewrite<'_>, &Job<'_>),
        (resources, intent): (&Resources, Intent),
        given: &Object,
    ) -> Result<bool, PdfError> {
        let shaded = data::pairs(given)
            .is_some_and(|entries| entries.iter().any(|pair| pair.0 == b"ShadingType"));
        if !shaded {
            let drawn = (&mut Spaces::default(), resources, intent);
            return Ok(readable(unshaded(job, drawn, (given, &self.checks)))? != Some(false));
        }
        self.apart((run, job), resources, |inner, spaces| {
            let found = unshaded(inner, (spaces, resources, intent), (given, &self.checks));
            Ok(readable(found)? != Some(false))
        })
    }

    /// Whether object `id` that resources `greying` draw stays as it is in colour and is painted, as
    /// [`Self::colourful`] tells, of patterns where `patterned`; for a dictionary listing those
    /// drawn given directly, as [`Self::direct`] tells (8.6.5.6, 8.7.4.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Cancelled`] by the progress callback, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects, [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for an image that cannot be read.
    fn stays_drawn(
        &self,
        (run, job): (&Rewrite<'_>, &Job<'_>),
        (id, patterned): (ObjectId, bool),
        greying: (&Resources, (u32, At)),
    ) -> Result<bool, PdfError> {
        if !self.categories.contains(&id.number) {
            return self.colourful(run, job, (id, patterned), greying);
        }
        let Some(read) = readable(data::resolve(job, &Object::Reference(id)))? else {
            return Ok(false);
        };
        self.direct(run, job, (id.number, patterned), read.value(), greying)
    }

    /// Tells `progress` of progress as an image or shading turns grey or an entry of resources is
    /// checked, but the first: each reads anew.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Cancelled`] when `progress` stops, as [`Self::told`].
    fn tick(&self, progress: Option<&dyn Progress>) -> Result<(), PdfError> {
        if self.ticked.replace(true) {
            self.told(progress)?;
        }
        Ok(())
    }

    /// Tells `progress` of progress.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Cancelled`] when `progress` stops.
    fn told(&self, progress: Option<&dyn Progress>) -> Result<(), PdfError> {
        report(
            progress,
            0,
            u64::from(self.overlay.next().saturating_sub(1)),
        )
    }

    /// [`Self::digest`] of a use not yet known.
    ///
    /// # Errors
    ///
    /// As [`Self::digest`].
    fn worked(
        &self,
        (objects, progress): (Objects<'_>, Option<&dyn Progress>),
        (number, index): (u32, usize),
    ) -> Result<[u8; 32], PdfError> {
        self.paced(progress)?;
        Ok(
            if let Some(drawn) = self.drawn.get(&number)
                && let Some(Object::Stream(entries, data)) =
                    readable(self.overlay.resolve(objects, drawn.id))?
                && let Some(context) = self.context((objects, progress), (number, index))?
                && let Some(made) = readable(
                    match content::digest(
                        (objects, progress),
                        &self.overlay,
                        (&entries, &data),
                        context,
                    ) {
                        Err(error) if error.is_unended() => Ok(UNENDED),
                        other => other,
                    },
                )?
            {
                made
            } else {
                [0; 32]
            },
        )
    }
}

/// What resources keep of their named colour spaces, which grey content no longer needs.
#[derive(Clone, Copy)]
enum Kept {
    /// Their default spaces but `DefaultGray`, for what stays in colour (8.6.5.6).
    Defaults,
    /// Each but `DefaultGray` and pattern spaces, which content selects by name, for an inline
    /// image across content streams (7.8.2, 8.7.3.3, 8.9.7).
    Named,
    /// None.
    Nothing,
}

/// Where one of a page's content streams lies, as [`Begun`] tells, and what turning the page grey
/// makes of it (7.8.2).
#[derive(Clone, Copy)]
struct Lies {
    /// What turning the page grey makes of it.
    fate: Fate,
    /// As [`Begun::from`].
    from: u32,
    /// As [`Begun::index`].
    index: u32,
    /// As [`Begun::initial`].
    initial: bool,
    /// As [`Begun::ops`].
    ops: u32,
    /// As [`Begun::skip`].
    skip: u64,
    /// As [`Begun::through`].
    through: Option<u32>,
}

/// Where the walk notes resources drawn by name: as [`Gray::painters`] keys them, and the name of
/// the Type 3 font given directly whose resources they are, which their names follow (9.6.4).
type Noted<'name> = ((u32, bool), Option<&'name [u8]>);

/// Of each item drawn that a category dictionary given directly lists, by the object holding the
/// resources listing it, whether they are it, the category and its name.
///
/// Of one by reference, by its number and true: for an item given directly, the resources that
/// first draw it and the rendering intent then, none where those listing it grey it so (8.6.5.8,
/// 8.7.2).
type Painters = BTreeMap<(u32, bool, &'static [u8], Vec<u8>), Option<(Option<Source>, Intent)>>;

/// A shading pattern that resources other than those that chose it paint first (8.7.2).
enum Picked {
    /// Given directly in the `Pattern` dictionary referred to.
    Listed(ObjectId),
    /// Given directly by this name in the `Pattern` dictionary given directly in the resources of
    /// the source, painted with the rendering intent; boxed, as the other variants are small.
    Named(Box<(Vec<u8>, Source, Intent)>),
    /// Given by reference.
    Object(ObjectId),
}

/// The copies of objects leading to resources named again, by number and what they lead to, by
/// number and use: where among the copies made.
type Relayed = BTreeMap<(u32, Rc<[(u32, usize)]>), u32>;

/// A resource named again where drawn otherwise than its standing use (7.8.3).
struct Rename {
    /// Its category.
    category: &'static [u8],
    /// Its name.
    name: Vec<u8>,
    /// Where its category dictionary lies: the object it is, or the object whose resources hold it,
    /// whether they are it.
    place: (u32, Option<bool>),
    /// The size a font named again where it shows is shown at (9.3.1).
    size: Fixed,
    /// The keys of its category dictionary, in order; none until placed.
    taken: Option<Rc<[Vec<u8>]>>,
    /// What it draws otherwise, by number and use.
    targets: Vec<(u32, usize)>,
}

/// As [`Context::renames`].
type Renamed = Rc<[Renaming]>;

/// Where the resources that draw an object are, where they have default spaces, and the rendering
/// intent then (8.6.5.6, 8.6.5.8).
type Scoping = (Option<Source>, Intent);

/// What spaces turn to, by number and the digest of where drawn.
type Turns = BTreeMap<(u32, [u8; 32]), Option<Object>>;

/// One way a content stream is drawn.
struct Use {
    /// Where it begins.
    began: Rc<Began>,
    /// The object whose reference to it a copy takes where it is drawn otherwise than its standing
    /// use; 0: none, a resource named again instead.
    holder: u32,
    /// For a page's, where it lies.
    lies: Option<Lies>,
}

/// The `Background` of the shading `owner` in `space`, grey with `intent`, as the renderer reads
/// it (8.7.4.3).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as [`Job::spend`], [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
pub(super) fn background(
    job: &Job<'_>,
    (space, intent): (&Space, Intent),
    owner: &Object,
) -> Result<Behind, PdfError> {
    let Some(given) = readable(shading::background_values(job, owner, space))? else {
        return Ok(Behind::Refused);
    };
    let Some(values) = given else {
        return Ok(Behind::Absent);
    };
    Ok(toned(job, (space, intent), &values)?.map_or(Behind::Refused, Behind::Grey))
}

/// The id the references of `value` end at, found with work of its own beside `job`'s; none when
/// direct or where they never end (7.3.10).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as [`Job::spend`], [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
pub(super) fn chain_end(job: &Job<'_>, value: &Object) -> Result<Option<ObjectId>, PdfError> {
    Ok(readable(ending(job, value))?.flatten())
}

/// About the bytes of content object `id` holds: its stream's data decoded too, as far as it can
/// be read (7.3.8).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as [`Job::spend`], [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading it.
pub(super) fn content_bytes(job: &Job<'_>, id: ObjectId) -> Result<u64, PdfError> {
    let Some(read) = readable(data::resolve(job, &Object::Reference(id)))? else {
        return Ok(0);
    };
    let mut bytes = data::size(read.value());
    if matches!(*read.value(), Object::Stream(..))
        && let Some(mut opened) = readable(data::coded(job, &read))?
    {
        let mut scratch = [0_u8; 4096];
        while let Some(count) = readable(opened.data.pull(&mut scratch))?.filter(|count| *count > 0)
        {
            let before = bytes;
            bytes = bytes.saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
            // Progress each MiB.
            if before >> 20_u32 != bytes >> 20_u32 {
                job.pace.report()?;
            }
        }
    }
    Ok(bytes)
}

/// The digest of `data` of `objects` as stored, read in pieces, each digested after the digest
/// before.
///
/// # Errors
///
/// [`ErrorCode::Io`], [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`], [`ErrorCode::BudgetExceeded`] or [`ErrorCode::LimitExceeded`] reading the stored data, [`ErrorCode::Malformed`] where it is no stream, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] where `objects` report progress.
fn digested(objects: Objects<'_>, data: &Data) -> Result<[u8; 32], PdfError> {
    let mut stored = as_stored(objects, data)?;
    let mut buffer = vec![0; CHUNK.saturating_add(32)];
    let mut state = [0; 32];
    loop {
        let (before, rest) = buffer.split_at_mut(32);
        before.copy_from_slice(&state);
        let filled = fill(&mut *stored, rest)?;
        if filled == 0 {
            return Ok(state);
        }
        state = sha256(buffer.get(..filled.saturating_add(32)).unwrap_or_default());
    }
}

/// How many of `keys`, in order, begin with `name` and a dot.
fn dotted(keys: &[Vec<u8>], name: &[u8]) -> usize {
    let mut prefix = name.to_vec();
    prefix.push(b'.');
    let from = keys.partition_point(|found| *found < prefix);
    // Past those: the dot's successor.
    if let Some(end) = prefix.last_mut() {
        *end = b'/';
    }
    keys.partition_point(|found| *found < prefix)
        .saturating_sub(from)
}

/// Whether the stream of `entries` of `objects` and `overlay` is a form or a tiling pattern,
/// content with its own resources (7.3.10, 8.7.3.1, 8.10).
///
/// # Errors
///
/// As [`listed`]: [`ErrorCode::Io`], [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`] or [`ErrorCode::BudgetExceeded`] reading an entry, [`ErrorCode::LimitExceeded`] past a limit or for references that never end, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] where `read` reports progress.
fn drawn(read: (Objects<'_>, &Overlay), entries: &Dictionary) -> Result<bool, PdfError> {
    let form = data::name(&listed(read, entries, b"Subtype")?) == Some(b"Form");
    Ok(form || matches!(listed(read, entries, b"PatternType")?, Object::Integer(1)))
}

/// The objects `value`, an entry of a dictionary whose references end at `end`, draws on: `end`,
/// then where each reference in it, or in what `end` is, ends (7.3.10).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past the policy's objects, another limit or once work runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as [`Job::spend`], [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
pub(super) fn drawn_on(
    job: &Job<'_>,
    value: &Object,
    end: Option<ObjectId>,
) -> Result<Vec<ObjectId>, PdfError> {
    let read = match end {
        Some(id) => readable(data::resolve(job, &Object::Reference(id)))?,
        None => None,
    };
    let mut held = Vec::new();
    references(read.as_ref().map_or(value, Resolved::value), &mut held);
    let mut found: Vec<ObjectId> = end.into_iter().collect();
    for id in held {
        if let Some(ended) = chain_end(job, &Object::Reference(id))? {
            counted(job.objects, found.len())?;
            found.push(ended);
        }
    }
    Ok(found)
}

/// [`chain_end`], but an error where they never end (7.3.10).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] where they never end, past a limit or once work runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as [`Job::spend`], [`ErrorCode::Io`] or [`ErrorCode::BudgetExceeded`] reading objects.
fn ending(job: &Job<'_>, value: &Object) -> Result<Option<ObjectId>, PdfError> {
    match granted(job, || job.overlay.end(job.objects, value)) {
        Err(error) if error.is_unended() => Err(error),
        found => Ok(readable(found)?.flatten()),
    }
}

/// The key [`Gray::painters`] notes the resource `name` by: after the name of the Type 3 font given
/// directly holding it and a null byte, which no name holds, where `font` is given (7.3.5, 9.6.4).
fn font_named(font: Option<&[u8]>, name: &[u8]) -> Vec<u8> {
    font.map_or_else(|| name.to_vec(), |given| [given, b"\0", name].concat())
}

/// The first 8 bytes of `digest` as a number, its top bit set.
pub(super) fn head(digest: &[u8; 32]) -> u64 {
    let found = digest.iter().take(8).fold(0_u64, |value, &byte| {
        value.wrapping_shl(8) | u64::from(byte)
    });
    found | 1_u64.wrapping_shl(63)
}

/// Counts `bytes` more as `held`, within the decoded limit of `objects` beside `choices`.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past that limit.
fn held(
    objects: Objects<'_>,
    (held, choices): (&mut u64, u64),
    bytes: u64,
) -> Result<(), PdfError> {
    *held = held.saturating_add(bytes);
    if held.saturating_add(choices) > objects.decoded_limit() {
        return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
    }
    Ok(())
}

/// The category of resources `key` names (7.8.3).
const fn kind(key: &[u8]) -> Category {
    match key {
        b"ExtGState" => Category::ExtGState,
        b"Font" => Category::Font,
        b"Pattern" => Category::Pattern,
        b"Shading" => Category::Shading,
        _ => Category::XObject,
    }
}

/// [`leads`], within `depth` references and `left` read.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past the policy's objects or another limit, or for references that never end, [`ErrorCode::Io`], [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`] or [`ErrorCode::BudgetExceeded`] reading objects, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] where `objects` report progress.
fn lead(
    objects: Objects<'_>,
    overlay: &Overlay,
    (value, targets): (&Object, &[(u32, usize)]),
    (found, depth, left): (&mut BTreeSet<u32>, u8, &mut u32),
) -> Result<bool, PdfError> {
    match *value {
        Object::Reference(_) => {
            let Some(end) = overlay.end(objects, value)? else {
                return Ok(false);
            };
            if targets.iter().any(|target| target.0 == end.number) || found.contains(&end.number) {
                return Ok(true);
            }
            let (Some(deeper), Some(rest)) = (depth.checked_sub(1), left.checked_sub(1)) else {
                return Ok(false);
            };
            *left = rest;
            let read = overlay.resolve(objects, end)?;
            if matches!(read, Object::Stream(..))
                || !lead(objects, overlay, (&read, targets), (found, deeper, left))?
            {
                return Ok(false);
            }
            counted(objects, found.len())?;
            let _new: bool = found.insert(end.number);
            Ok(true)
        }
        Object::Array(ref items) => {
            let mut any = false;
            for item in items {
                any |= lead(
                    objects,
                    overlay,
                    (item, targets),
                    (&mut *found, depth, left),
                )?;
            }
            Ok(any)
        }
        Object::Dictionary(ref entries) => {
            let mut any = false;
            for pair in entries {
                any |= lead(
                    objects,
                    overlay,
                    (&pair.1, targets),
                    (&mut *found, depth, left),
                )?;
            }
            Ok(any)
        }
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Stream(..)
        | Object::String(_) => Ok(false),
    }
}

/// The objects `value` in `objects` and `overlay` leads to, within three references, that lead to
/// what `targets` lists, by number, but streams, noted in `found`; whether it leads there.
///
/// # Errors
///
/// As [`lead`]: [`ErrorCode::LimitExceeded`] past the policy's objects or another limit, or for references that never end, [`ErrorCode::Io`], [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`] or [`ErrorCode::BudgetExceeded`] reading objects, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] where `objects` report progress.
fn leads(
    objects: Objects<'_>,
    overlay: &Overlay,
    (value, targets): (&Object, &[(u32, usize)]),
    found: &mut BTreeSet<u32>,
) -> Result<bool, PdfError> {
    let mut left = LEADS;
    lead(objects, overlay, (value, targets), (found, 3, &mut left))
}

/// The value of `key` of `entries` of `objects` and `overlay`, resolved; null when missing
/// (7.3.10).
///
/// # Errors
///
/// [`ErrorCode::Io`], [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`] or [`ErrorCode::BudgetExceeded`] reading it, [`ErrorCode::LimitExceeded`] past a limit or for references that never end, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] where `objects` report progress.
pub(super) fn listed(
    (objects, overlay): (Objects<'_>, &Overlay),
    entries: &Dictionary,
    key: &[u8],
) -> Result<Object, PdfError> {
    let found = entries.iter().find(|pair| pair.0 == key);
    overlay.direct(objects, found.map_or(Object::Null, |pair| pair.1.clone()))
}

/// Whether `entries` has `key` the name `value`, resolved in `job` (7.3.10).
///
/// # Errors
///
/// As [`data::resolve`]: [`ErrorCode::Io`], [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`] or [`ErrorCode::BudgetExceeded`] reading the value, [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as [`Job::spend`].
fn named(
    job: &Job<'_>,
    entries: &Dictionary,
    (key, value): (&[u8], &[u8]),
) -> Result<bool, PdfError> {
    let found = entries.iter().find(|pair| pair.0 == key);
    let read = data::resolve(job, found.map_or(&Object::Null, |pair| &pair.1))?;
    Ok(data::name(read.value()) == Some(value))
}

/// `at`, a place, as 32 bits; [`u32::MAX`] past them.
fn narrow(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

/// What `read` tells of `key`, kept in `memo`, counted in `objects`, once known; read again where a
/// job within it runs short of room, what `job` keeps for reuse given way.
///
/// # Errors
///
/// `read`'s, [`ErrorCode::LimitExceeded`] past the policy's objects or once work runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as [`Job::give_way`].
fn once<K, F>(
    (objects, job): (Objects<'_>, &Job<'_>),
    memo: &RefCell<BTreeMap<K, bool>>,
    key: K,
    read: F,
) -> Result<bool, PdfError>
where
    K: Copy + Ord,
    F: Fn() -> Result<bool, PdfError>,
{
    if let Some(&known) = memo.borrow().get(&key) {
        return Ok(known);
    }
    let found = match read() {
        Err(error) if error.code() == ErrorCode::LimitExceeded => {
            job.give_way()?;
            read()?
        }
        other => other?,
    };
    counted(objects, memo.borrow().len())?;
    let _before: Option<bool> = memo.borrow_mut().insert(key, found);
    Ok(found)
}

/// A number for `intent`, 0 for the default.
pub(super) const fn rank(intent: Intent) -> u64 {
    match intent {
        Intent::Relative => 0,
        Intent::Absolute => 1,
        Intent::Perceptual => 2,
        Intent::Saturation => 3,
    }
}

/// Appends to `found` each reference `value` holds, itself where it is one.
fn references(value: &Object, found: &mut Vec<ObjectId>) {
    match *value {
        Object::Reference(id) => found.push(id),
        Object::Array(ref items) => {
            for item in items {
                references(item, found);
            }
        }
        Object::Dictionary(ref entries) | Object::Stream(ref entries, _) => {
            for pair in entries {
                references(&pair.1, found);
            }
        }
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::String(_) => {}
    }
}

/// `object` with each reference in it that `stands` `copy`; whether any.
fn replace(object: &mut Object, stands: &impl Fn(ObjectId) -> bool, copy: &Object) -> bool {
    match *object {
        Object::Reference(id) if stands(id) => {
            *object = copy.clone();
            true
        }
        Object::Array(ref mut items) => {
            let mut any = false;
            for item in items {
                any |= replace(item, stands, copy);
            }
            any
        }
        Object::Dictionary(ref mut entries) | Object::Stream(ref mut entries, _) => {
            let mut any = false;
            for pair in entries {
                any |= replace(&mut pair.1, stands, copy);
            }
            any
        }
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::String(_) => false,
    }
}

/// Whether `value` is an `Indexed` space given directly whose base or lookup is by reference,
/// which others may share (7.3.10, 8.6.6.3).
pub(super) fn shared_parts(value: &Object) -> bool {
    let items = data::items(value).unwrap_or_default();
    items.first().and_then(data::name) == Some(b"Indexed".as_slice())
        && [1, 3]
            .iter()
            .any(|&at| matches!(items.get(at), Some(&Object::Reference(_))))
}

/// The value of `key` in the dictionary or stream `object`, to change.
fn slot<'held>(object: &'held mut Object, key: &[u8]) -> Option<&'held mut Object> {
    let (Object::Dictionary(ref mut entries) | Object::Stream(ref mut entries, _)) = *object else {
        return None;
    };
    entries
        .iter_mut()
        .find(|pair| pair.0 == key)
        .map(|pair| &mut pair.1)
}

/// `key`, a function's, with the `ColorSpace`, `Domain` and `Decode` of the shading `entries`:
/// alike for shadings taking that function in the same space over the same inputs (8.7.4.5).
fn spanned(key: u64, entries: &[(Vec<u8>, Object)]) -> u64 {
    let mut text = key.to_string();
    for pair in entries
        .iter()
        .filter(|pair| matches!(pair.0.as_slice(), b"ColorSpace" | b"Domain" | b"Decode"))
    {
        Object::Name(pair.0.clone()).syntax(&mut text);
        pair.1.syntax(&mut text);
    }
    head(&sha256(text.as_bytes()))
}

/// Whether `object`, a shading drawn with `resources` and `intent` in `job`, stays as it is in
/// colour that a default space other than `DefaultGray` may stand for, and is painted (8.6.5.6,
/// 8.7.4.5).
///
/// Its checks are taken from `checks`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read, [`ErrorCode::Io`] reading the source, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as [`Job::spend`], [`ErrorCode::LimitExceeded`] past a limit or once work runs out, [`ErrorCode::BudgetExceeded`] when memory runs out.
fn unshaded(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Resources, Intent),
    (object, checks): (&Object, &Checks),
) -> Result<bool, PdfError> {
    let Some(entries) = data::pairs(object) else {
        return Ok(false);
    };
    let family = data::entry(job, object, b"ColorSpace")?;
    if !entries.iter().any(|pair| pair.0 == b"ShadingType")
        || data::name(family.value()) == Some(b"DeviceGray".as_slice())
    {
        return Ok(false);
    }
    // A mesh without a function is turned grey as its vertices are; one that cannot be read is
    // not painted.
    let Some(function) = kept(data::entry(job, object, b"Function"))? else {
        return Ok(false);
    };
    let stays = if matches!(*function.value(), Object::Null) {
        mesh::stays(job, (&mut *spaces, resources, intent), object)?
    } else {
        shade::stays(job, (&mut *spaces, resources, intent), (entries, checks))?
    };
    Ok(stays && readable(shade::paints(job, (spaces, resources, checks), object))? == Some(true))
}

/// Writes `value` to `out`, then a space.
pub(super) fn word(out: &mut String, value: u64) {
    out.push_str(&value.to_string());
    out.push(' ');
}
