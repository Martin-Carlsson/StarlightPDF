//! Colour pages draw turned grey as it is written: content, images, shadings and the spaces that
//! name them, each colour as the renderer shows it with the resources that draw it, weighed;
//! content drawn otherwise elsewhere is copied there (ISO 32000-2:2020, 8.6, 10.4.2.2).

mod annotation;
mod content;
mod mesh;
mod picture;
mod plan;
mod shade;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::{Rc, Weak};
use alloc::sync::Arc;
use core::cell::{Cell, OnceCell, RefCell};
use core::{mem, slice};

use crate::crypto::sha2::sha256;
use crate::document::Optimization;
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::progress::Progress;
use crate::pull::fill;
use crate::render::colour::{self, Intent, Space, Spaces};
use crate::render::data::{self, Category, Resolved, Scope};
use crate::render::fixed::{self, Fixed};
use crate::render::geometry::{Area, Matrix};
use crate::render::interpret::state::State;
use crate::render::interpret::{Caches, Run, mask};
use crate::render::job::Job;
use crate::render::lent::Yield;
use crate::render::optimize::gray::content::{Context, Face, Fate, Recalled, Renaming, Start};
use crate::render::optimize::gray::plan::Walk;
use crate::render::optimize::gray::shade::{Checks, Fit, Packing, Share, Sizes, Written, granted};
use crate::render::optimize::resample::deflated;
use crate::render::optimize::walk::{self, Begun, Inheritance};
use crate::render::optimize::{counted, kept, readable};
use crate::render::shading;
use crate::render::surface::Surface;
use crate::store::{Bounds, Objects, Store};
use crate::stream::as_stored;
use crate::writer::{
    ADDED, Body, CHUNK, OPERATION, Rewrite, digest, digits, report, since, size, unmade,
};
use crate::{ErrorCode, PdfError};

/// The device spaces of 1, 3 and 4 components, as bits (8.6.4).
const ALL: u8 = 7;

/// What a stream written apart adds beside its data, at most: `4294967295 0 obj`, its dictionary
/// of `Filter` and `Length`, `stream`, `endstream`, `endobj`, the line ends about them, its
/// cross-reference entry and a reference to it (7.3.8, 7.3.10, 7.5.4).
const APART: usize = 112;

/// The default colour spaces that may stand for what stays in colour (8.6.5.6).
const COLOURED: [&[u8]; 2] = [b"DefaultCMYK", b"DefaultRGB"];

/// The default colour spaces, which grey content no longer needs (8.6.5.6).
const DEFAULTS: [&[u8]; 3] = [b"DefaultCMYK", b"DefaultGray", b"DefaultRGB"];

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

/// The categories whose items, given directly in a dictionary given directly, are greyed as first
/// drawn (7.8.3, 8.6.5.8, 8.7.2).
const PAINTED: [&[u8]; 3] = [b"ExtGState", b"Pattern", b"Shading"];

/// The categories of resources by name whose items the walk notes drawn by name (7.8.3).
const LISTS: [&[u8]; 5] = [b"ColorSpace", b"ExtGState", b"Font", b"Pattern", b"Shading"];

/// The one default colour space that stands for `DeviceGray` (8.6.5.6).
pub(super) const GRAY: [&[u8]; 1] = [b"DefaultGray"];

/// What an object written once adds beside its number and text: ` 0 obj`, `endobj`, the white
/// space about them and its cross-reference entry (7.3.10, 7.5.4).
const ONCE: u64 = 35;

/// What a reference adds beside its number: ` 0 R` (7.3.10).
const REFERENCE: u64 = 4;

/// The most objects read to find those leading from a resource named again to what it draws.
const LEADS: u32 = 0x1000;

/// The bytes a saved state is charged: the 64-bit size.
const STATE: u64 = 104;

/// The digest of a use whose references never end, which draws nothing (7.3.10).
const UNENDED: [u8; 32] = [1; 32];

/// Job budgets per page in a Gray save's pool: as many as a render's reads.
const POOLED: u64 = 4;

/// Of each item drawn that a category dictionary given directly lists, by the object holding the
/// resources listing it, whether they are it, the category and its name; of one by reference, by
/// its number and true: for an item given directly, the resources that first draw it and the
/// rendering intent then, none where those listing it grey it so (8.6.5.8, 8.7.2).
type Painters = BTreeMap<(u32, bool, &'static [u8], Vec<u8>), Option<(Option<Source>, Intent)>>;

/// Of each object holding resources with default spaces, by number and whether they are it, the
/// images, shadings and shading patterns by reference they draw, and the `Shading` and `Pattern`
/// dictionaries by reference whose items given directly they draw, by number: it, and whether of
/// patterns (8.6.5.6).
type Draws = BTreeMap<(u32, bool, u32), (ObjectId, bool)>;

/// Where the walk notes resources drawn by name: as [`Gray::painters`] keys them, and the name of
/// the Type 3 font given directly whose resources they are, which their names follow (9.6.4).
type Noted<'name> = ((u32, bool), Option<&'name [u8]>);

/// A resource's category and name and what it turns to; none where it stays.
type Turned = (&'static [u8], Vec<u8>, Option<Object>);

/// Per object holding a reference to content drawn otherwise there than at its standing use, by
/// number: that content's number and the use.
type Copies = BTreeMap<u32, Vec<(u32, usize)>>;

/// The resources named again that each object, by number, holds the category dictionary of, by
/// the use naming them, as [`Gray::renames`] keys them.
type Additions = BTreeMap<u32, Vec<(u32, u32, usize)>>;

/// The copies of objects leading to resources named again, by number and what they lead to, by
/// number and use: where among the copies made.
type Relayed = BTreeMap<(u32, Rc<[(u32, usize)]>), u32>;

/// Where the resources that draw an object are, where they have default spaces, and the rendering
/// intent then (8.6.5.6, 8.6.5.8).
type Scoping = (Option<Source>, Intent);

/// As [`Gray::dotted`] keys it.
type Dotted = (u32, Option<bool>, &'static [u8], Vec<u8>);

/// As [`Context::renames`].
type Renamed = Rc<[Renaming]>;

/// What spaces turn to, by number and the digest of where drawn.
type Turns = BTreeMap<(u32, [u8; 32]), Option<Object>>;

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

/// A shading pattern that resources other than those that chose it paint first (8.7.2).
enum Picked {
    /// Given directly in the `Pattern` dictionary referred to.
    Listed(ObjectId),
    /// Given directly by this name in the `Pattern` dictionary given directly in the resources of
    /// the source, painted with the rendering intent.
    Named(Vec<u8>, Source, Intent),
    /// Given by reference.
    Object(ObjectId),
}

/// What a dictionary is to colour: which of its entries turn grey; others, as of `SeparationInfo`
/// or private data, stay (14.5, 14.11.4).
#[derive(Clone, Copy)]
enum Role {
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

/// What a shading's `Background` turns to (8.7.4.3).
pub(super) enum Behind {
    /// Nothing: it has none.
    Absent,
    /// This grey.
    Grey(Object),
    /// Nothing: the renderer refuses it, or it cannot be read, and the shading stays.
    Refused,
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

/// A copy made.
enum Copied {
    /// Of an object, holding references to copies of these, by number and use.
    Holder(Rc<[(u32, usize)]>),
    /// Of a content stream, image, shading or pattern, as drawn at this use.
    Use(usize),
}

/// How a content stream is drawn.
struct Drawn {
    /// Where the copy of its second use is among the copies made.
    first: u32,
    /// Its id.
    id: ObjectId,
    /// Each way: the first, then one for each other.
    uses: Vec<Use>,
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
    /// The digests of what content becomes at a use, by number and use, once known.
    digests: RefCell<BTreeMap<(u32, usize), [u8; 32]>>,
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
    /// The objects turning grey adds, numbered past the copies.
    written: Written,
}

/// Where resources turn grey: in the object `old` that `run` writes.
#[derive(Clone, Copy)]
struct Holder<'hold, 'run> {
    /// Where in the object what turns grey lies.
    at: At,
    /// How colour turns grey.
    gray: &'hold Gray,
    /// Of resources given directly in a Type 3 font given directly, where the font is listed and
    /// its name (9.6.4).
    listed: Option<((u32, bool), &'hold [u8])>,
    /// The object.
    old: u32,
    /// What is written.
    run: &'hold Rewrite<'run>,
    /// The object is a stream, which is never packed in an object stream (7.5.7).
    stream: bool,
}

/// Where resources are.
#[derive(Clone)]
enum Source {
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

/// Resources whose scope is read once, where first needed.
pub(super) struct Lazy<'res> {
    /// What the grey of a space depends on beside it, as [`depends`] digests it, by the rank of the
    /// intent, once read.
    context: Cell<Option<(u64, [u8; 32])>>,
    /// What keeps the greys of spaces for the save, where any does.
    recalled: Option<&'res Recalled>,
    /// The resources, where their scope is yet to be read; none where it is given.
    resources: Option<&'res Resources>,
    /// Their scope, once read.
    scope: OnceCell<Rc<Scope>>,
}

/// A shading's grey function, by the digest of what it depends on.
type Last = Option<([u8; 32], Fit)>;

/// Resources drawn with, shared, and what keeps their scope from one job to the next (7.8.3).
#[derive(Clone)]
struct Resources {
    /// The grey function of the shading read last with them, by the digest of what it depends on.
    fit: Rc<RefCell<Last>>,
    /// They.
    object: Rc<Object>,
    /// Their scope, where given.
    own: Option<Rc<Scope>>,
    /// What keeps their scope.
    recalled: Rc<Recalled>,
}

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

impl Gray {
    /// Puts in `object`, object `old` of `run`, each resource named again whose category dictionary
    /// it holds, by the name [`Self::renamed`] gives, as that it is named again for, leading to the
    /// copies drawn otherwise; whether any (7.8.3).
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
            if let Some(name) = self.renamed((run.objects, run.progress), rename)? {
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

    /// Notes in `found` each reference in `object` to a reference, by number, with the number its
    /// chain ends at (7.3.10).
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
    fn digest(
        &self,
        (objects, progress): (Objects<'_>, Option<&dyn Progress>),
        (number, index): (u32, usize),
    ) -> Result<[u8; 32], PdfError> {
        if let Some(known) = self.digests.borrow().get(&(number, index)) {
            return Ok(*known);
        }
        self.paced(progress)?;
        let digest = if let Some(drawn) = self.drawn.get(&number)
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
            )? {
            made
        } else {
            [0; 32]
        };
        let _before: Option<[u8; 32]> = self.digests.borrow_mut().insert((number, index), digest);
        Ok(digest)
    }

    /// Whether any shading drawn that the `Shading` dictionary `listed`, object `number` of `run`,
    /// gives directly, or where `patterned` a shading pattern's that the `Pattern` one does, stays
    /// as it is in colour and is painted, drawn as first drawn from that dictionary, told within
    /// `job` with `greying` as [`Self::colourful`] tells, each as [`Self::stays`] tells (8.6.5.6,
    /// 8.7.4.2).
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
                    Picked::Named(ref name, ref source, intent) => {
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
            categories: walked.categories,
            checks,
            colourful: RefCell::default(),
            copies,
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
            written: Written::beside(walked.held),
        })
    }

    /// No resources.
    fn none(&self) -> Resources {
        Resources::new(Object::Null, &self.recalled)
    }

    /// Object `old`, `object`, no stream, grey, or a copy it makes: the content stream copied,
    /// made grey where written; none: as it is.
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
    fn paced(&self, progress: Option<&dyn Progress>) -> Result<(), PdfError> {
        if self.rewritten.replace(true) {
            self.told(progress)?;
        }
        Ok(())
    }

    /// Whether a shading pattern other resources chose that `greying`, the resources and where
    /// they lie, paint first stays as it is in colour and is painted, told within `job` as
    /// [`Self::keeps`] tells (8.6.5.6, 8.7.2).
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
                Picked::Named(ref name, ref source, painted) => {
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
    fn placed(&self, run: &Rewrite<'_>, old: u32, object: &mut Object) -> Result<bool, PdfError> {
        let Some(listed) = self.copying(old) else {
            return Ok(false);
        };
        let past = run.past();
        let mut changed = false;
        let mut chains: Option<BTreeMap<u32, u32>> = None;
        for &(number, index) in listed {
            let Some(at) = self.copy_at((run.objects, run.progress), (number, index))? else {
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
                let copy = match targets.iter().find(|found| found.0 == end.number) {
                    Some(&found) => self.copy_at(read, found)?,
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
    fn resources(&self, objects: Objects<'_>, source: &Source) -> Result<Rc<Object>, PdfError> {
        self.recalled.resources(objects, &self.overlay, source)
    }

    /// The resources that first draw `olds`, for one first drawn with default spaces, else none,
    /// and the rendering intent then.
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
    fn tick(&self, progress: Option<&dyn Progress>) -> Result<(), PdfError> {
        if self.ticked.replace(true) {
            self.told(progress)?;
        }
        Ok(())
    }

    /// Tells `progress` of progress.
    fn told(&self, progress: Option<&dyn Progress>) -> Result<(), PdfError> {
        report(
            progress,
            0,
            u64::from(self.overlay.next().saturating_sub(1)),
        )
    }
}

impl<'hold> Holder<'hold, '_> {
    /// [`Gray::foresee`] of `resources` in `job`, as far as it goes: past a limit it ends.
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
    /// `made` where not yet known, its references of generation [`ADDED`] past the source's nulled
    /// but where `vouched` for as only to those written: for an array or dictionary, or a name where
    /// no larger so, a reference to it, written once for those alike (7.3.10).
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

impl<'res> Lazy<'res> {
    /// What the grey of a space with them depends on beside it, read in `job` where not yet with
    /// `intent`, as [`depends`] digests it.
    fn context(&self, job: &Job<'_>, intent: Intent) -> Result<[u8; 32], PdfError> {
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
    fn new(resources: &'res Resources) -> Self {
        Self {
            context: Cell::new(None),
            recalled: Some(&resources.recalled),
            resources: Some(resources),
            scope: OnceCell::new(),
        }
    }

    /// The resources of `scope`, given, the greys of spaces kept by `recalled` where given.
    fn read(scope: Rc<Scope>, recalled: Option<&'res Recalled>) -> Self {
        Self {
            context: Cell::new(None),
            recalled,
            resources: None,
            scope: OnceCell::from(scope),
        }
    }

    /// Their scope, read in `job` where not yet.
    fn scope(&self, job: &Job<'_>) -> Result<&Scope, PdfError> {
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

impl Resources {
    /// `entries`, copied once and counted in `job`, their scope read from that copy (7.8.3).
    fn copied(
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
    fn new(object: Object, recalled: &Rc<Recalled>) -> Self {
        Self {
            fit: Rc::default(),
            object: Rc::new(object),
            own: None,
            recalled: Rc::clone(recalled),
        }
    }

    /// What `work` makes on content with them in `job`, painting nothing, with the scope and caches
    /// of colour spaces kept.
    fn run<T, F>(&self, job: &Job<'_>, work: F) -> Result<T, PdfError>
    where
        F: FnOnce(&mut Run<'_, '_>) -> Result<T, PdfError>,
    {
        let scope = self.scope(job)?;
        self.recalled
            .spaced(|spaces| run_with(job, scope, spaces, work))
    }

    /// Their scope in `job`: their own, else as [`Recalled::scope`] keeps it.
    fn scope(&self, job: &Job<'_>) -> Result<Rc<Scope>, PdfError> {
        self.own.as_ref().map_or_else(
            || self.recalled.scope(job, &self.object),
            |found| Ok(Rc::clone(found)),
        )
    }

    /// What `task` gives, run in a job of `given`, as [`Recalled::within`] runs it.
    fn within<T, F>(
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

impl Source {
    /// Whether it is `other`: the same objects.
    fn alike(&self, other: &Self) -> bool {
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
    fn held(&self, (old, at): (u32, At)) -> bool {
        self.place()
            .is_some_and(|(number, whole)| number == old && at.whole() == Some(whole))
    }

    /// As [`Self::place`] tells, and for those given directly in a Type 3 font, the font (9.6.4).
    fn holder(&self) -> Option<(u32, bool)> {
        if let Self::Font(ref face) = *self {
            return face.number().map(|number| (number, false));
        }
        self.place()
    }

    /// Writes to `out` what tells them as [`Self::alike`] does.
    fn key(&self, out: &mut String) {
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
    fn noted(&self, job: &Job<'_>) -> Result<Option<Noted<'_>>, PdfError> {
        if let Self::Font(ref face) = *self
            && face.number().is_none()
        {
            return Ok(readable(face.listed(job))?.flatten());
        }
        Ok(self.holder().map(|place| (place, None)))
    }

    /// The object holding them and whether they are it, else its own `Resources`; none for those of
    /// a font given directly, or none (7.7.3.4, 7.8.3).
    fn place(&self) -> Option<(u32, bool)> {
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

/// Counts `bytes` more as `held`, within the decoded limit of `objects` beside `choices`.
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

/// The `Background` of the shading `owner` in `space`, grey with `intent`, as the renderer reads
/// it (8.7.4.3).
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

/// What tells the function `id` in `job` from others: the digest of it as stored, alike for
/// functions alike; none where it cannot be read (7.10.1).
fn identity(job: &Job<'_>, id: ObjectId) -> Result<Option<u64>, PdfError> {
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

/// The objects `value` in `objects` and `overlay` leads to, within three references, that lead to
/// what `targets` lists, by number, but streams, noted in `found`; whether it leads there.
fn leads(
    objects: Objects<'_>,
    overlay: &Overlay,
    (value, targets): (&Object, &[(u32, usize)]),
    found: &mut BTreeSet<u32>,
) -> Result<bool, PdfError> {
    let mut left = LEADS;
    lead(objects, overlay, (value, targets), (found, 3, &mut left))
}

/// [`leads`], within `depth` references and `left` read.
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

/// The size of object `number` of `objects` and `overlay`, as [`data::size`] counts it, read once
/// into `sizes`.
fn sized(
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

/// The places of the entries of `dictionary`, in the order of their keys.
fn ordered(dictionary: &Object) -> Vec<usize> {
    let pairs = data::pairs(dictionary).map_or(&[][..], Vec::as_slice);
    let mut keys: Vec<usize> = (0..pairs.len()).collect();
    let key = |at: usize| pairs.get(at).map(|pair| pair.0.as_slice());
    keys.sort_by(|&one, &other| key(one).cmp(&key(other)));
    keys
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

/// `id` as one number.
fn ids(id: ObjectId) -> usize {
    let joined = u64::from(id.number).wrapping_shl(16) | u64::from(id.generation);
    usize::try_from(joined).unwrap_or(usize::MAX)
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

/// `at`, a place, as 32 bits; [`u32::MAX`] past them.
fn narrow(at: usize) -> u32 {
    u32::try_from(at).unwrap_or(u32::MAX)
}

/// Writes `value` to `out`, then a space.
pub(super) fn word(out: &mut String, value: u64) {
    out.push_str(&value.to_string());
    out.push(' ');
}

/// The first 8 bytes of `digest` as a number, its top bit set.
pub(super) fn head(digest: &[u8; 32]) -> u64 {
    let found = digest.iter().take(8).fold(0_u64, |value, &byte| {
        value.wrapping_shl(8) | u64::from(byte)
    });
    found | 1_u64.wrapping_shl(63)
}

/// The digest of `data` of `objects` as stored, read in pieces, each digested after the digest
/// before.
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

/// A number for `intent`, 0 for the default.
pub(super) const fn rank(intent: Intent) -> u64 {
    match intent {
        Intent::Relative => 0,
        Intent::Absolute => 1,
        Intent::Perceptual => 2,
        Intent::Saturation => 3,
    }
}

/// The backdrop of `entries`, drawn with `resources` and `intent`, as the renderer reads it;
/// none: black, or none for other than a luminosity mask with one (11.6.5.2).
fn lit(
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

/// Whether `entries` or a dictionary they hold has a key that colour depends on: a colour space,
/// a shading or a backdrop.
fn coloured(entries: &Dictionary) -> bool {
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
fn inferred(job: &Job<'_>, entries: &Dictionary) -> Result<Option<Role>, PdfError> {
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

/// The grey `tone` as a number, to thousandths.
pub(super) fn decimal(tone: u16) -> String {
    match thousandths(tone) {
        0 => String::from("0"),
        1000.. => String::from("1"),
        part => {
            let text = format!("0.{part:03}");
            String::from(text.trim_end_matches('0'))
        }
    }
}

/// The device space `name` names, as [`ALL`] tells; all for another (8.6.4).
const fn family(name: Option<&[u8]>) -> u8 {
    match name {
        Some(b"DeviceGray") => 1,
        Some(b"DeviceRGB") => 2,
        Some(b"DeviceCMYK") => 4,
        _ => ALL,
    }
}

/// Whether the stream of `entries` of `objects` and `overlay` is a form or a tiling pattern,
/// content with its own resources (7.3.10, 8.7.3.1, 8.10).
fn drawn(read: (Objects<'_>, &Overlay), entries: &Dictionary) -> Result<bool, PdfError> {
    let form = data::name(&listed(read, entries, b"Subtype")?) == Some(b"Form");
    Ok(form || matches!(listed(read, entries, b"PatternType")?, Object::Integer(1)))
}

/// The key [`Gray::painters`] notes the resource `name` by: after the name of the Type 3 font given
/// directly holding it and a null byte, which no name holds, where `font` is given (7.3.5, 9.6.4).
fn font_named(font: Option<&[u8]>, name: &[u8]) -> Vec<u8> {
    font.map_or_else(|| name.to_vec(), |given| [given, b"\0", name].concat())
}

/// The grey of the opaque colour `colour`, weighed (10.4.2.2).
pub(super) fn grey(colour: [u16; 3]) -> u16 {
    let weighed = colour
        .iter()
        .zip([30_u32, 59, 11])
        .fold(50_u32, |sum, (part, weight)| {
            sum.saturating_add(u32::from(*part).saturating_mul(weight))
        });
    u16::try_from(weighed.checked_div(100).unwrap_or_default()).unwrap_or(u16::MAX)
}

/// Of the `ColorSpace` dictionary `value`, whether it names a default space but `DefaultGray`,
/// read in `job` as [`data::named`] reads it, one that cannot be read named; none for no
/// dictionary (7.3.10, 8.6.5.6).
fn defaults(job: &Job<'_>, value: &Object) -> Result<Option<bool>, PdfError> {
    let Object::Dictionary(ref listed) = *value else {
        return Ok(None);
    };
    for key in COLOURED {
        let Some(pair) = listed.iter().find(|pair| pair.0 == key) else {
            continue;
        };
        let null = if matches!(pair.1, Object::Reference(_)) {
            readable(data::space(job, &pair.1))?
                .is_some_and(|found| matches!(*found.value(), Object::Null))
        } else {
            matches!(pair.1, Object::Null)
        };
        if !null {
            return Ok(Some(true));
        }
    }
    Ok(Some(false))
}

/// Whether `scope` has one of the default colour spaces `keys` (8.6.5.6).
pub(super) fn defaulted(job: &Job<'_>, scope: &Scope, keys: &[&[u8]]) -> Result<bool, PdfError> {
    for key in keys {
        if data::named(job, scope, Category::ColorSpace, key)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `entries`, of an image or shading drawn with `resources` that stays as it is in `family`, where
/// that is `DeviceGray`, in the `DefaultGray` that stands for it there, as the renderer takes it,
/// which grey resources no longer hold; none where none stands (8.6.5.6).
fn standing(
    job: &Job<'_>,
    resources: &Resources,
    entries: &Dictionary,
    family: Option<&[u8]>,
) -> Result<Option<Dictionary>, PdfError> {
    if family != Some(b"DeviceGray".as_slice()) {
        return Ok(None);
    }
    let scope = resources.scope(job)?;
    let named = data::named(job, &scope, Category::ColorSpace, b"DefaultGray");
    let Some(found) = readable(named)?.flatten() else {
        return Ok(None);
    };
    // Of one component and not `Indexed`, read without defaults of its own.
    let bare = scoped(job, &Object::Null)?;
    let read = readable(colour::resolve(job, &mut Spaces::default(), &bare, &found))?;
    if !read.is_some_and(|space| space.components() == 1 && space.highest().is_none()) {
        return Ok(None);
    }
    let value = found
        .id()
        .map_or_else(|| found.value().clone(), Object::Reference);
    let mut made: Dictionary = entries
        .iter()
        .filter(|pair| pair.0 != b"ColorSpace")
        .cloned()
        .collect();
    made.push((b"ColorSpace".to_vec(), value));
    Ok(Some(made))
}

/// Whether `object`, a shading drawn with `resources` and `intent` in `job`, stays as it is in
/// colour that a default space other than `DefaultGray` may stand for, and is painted, its checks
/// taken from `checks` (8.6.5.6, 8.7.4.5).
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

/// The value of `key` of `entries` of `objects` and `overlay`, resolved; null when missing
/// (7.3.10).
pub(super) fn listed(
    (objects, overlay): (Objects<'_>, &Overlay),
    entries: &Dictionary,
    key: &[u8],
) -> Result<Object, PdfError> {
    let found = entries.iter().find(|pair| pair.0 == key);
    overlay.direct(objects, found.map_or(Object::Null, |pair| pair.1.clone()))
}

/// Whether `entries` has `key` the name `value`, resolved in `job` (7.3.10).
fn named(
    job: &Job<'_>,
    entries: &Dictionary,
    (key, value): (&[u8], &[u8]),
) -> Result<bool, PdfError> {
    let found = entries.iter().find(|pair| pair.0 == key);
    let read = data::resolve(job, found.map_or(&Object::Null, |pair| &pair.1))?;
    Ok(data::name(read.value()) == Some(value))
}

/// The `ColorSpace` entry `value` of `resources`, which `holder` holds, as their scope reads it:
/// their named spaces grey, but those it says they keep; what it refers to turned grey once where
/// drawn alike; none for no dictionary (7.3.10, 7.8.3, 8.6.5.6).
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
/// device spaces, those `kept` says they keep and, where the walk notes them at `walked`, those
/// not drawn, `Indexed` lookups written as `streams` tells; what they refer to turned grey once where
/// drawn alike, where `holder` holds them and `shares`; none where none changes (7.3.10, 8.6.4,
/// 8.6.5.6, 8.7.3.3).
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

/// The colour space `value` grey, as [`space`] gives it, with `resources`' default spaces and
/// `intent`, an `Indexed` lookup written as `streams` tells, or as packed where written once;
/// where `holder` holds it and `shared`, where it refers to one, turned grey once where drawn
/// alike, and where an `Indexed` one gives its base or lookup by reference, that grey part written
/// once for those alike, what else the grey depends on read into `beside` once (7.3.10).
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

/// `value` with its references of generation [`ADDED`] past the source's nulled, as `run` writes
/// them (7.3.10).
fn cleaned(run: &Rewrite<'_>, value: &Object) -> Object {
    let mut found = value.clone();
    unmade(run, &mut found, run.past());
    found
}

/// What the grey of a space with `scope` depends on beside it, digested: the default spaces and
/// `intent` (8.6.5.6, 8.6.5.8).
fn depends(job: &Job<'_>, scope: &Scope, intent: Intent) -> Result<[u8; 32], PdfError> {
    let mut text = rank(intent).to_string();
    for key in DEFAULTS {
        text.push(' ');
        match readable(data::named(job, scope, Category::ColorSpace, key))? {
            Some(Some(given)) => given
                .id()
                .map_or_else(|| given.value().clone(), Object::Reference)
                .syntax(&mut text),
            Some(None) => text.push('-'),
            None => text.push('!'),
        }
    }
    Ok(sha256(text.as_bytes()))
}

/// Whether `value` is a device space but `DeviceGray`, or refers to one, ending at `end` (8.6.4).
fn device(job: &Job<'_>, value: &Object, end: Option<ObjectId>) -> Result<bool, PdfError> {
    let named = |found: &Object| matches!(data::name(found), Some(b"DeviceCMYK" | b"DeviceRGB"));
    let Some(id) = end else {
        return Ok(named(value));
    };
    let read = readable(data::resolve(job, &Object::Reference(id)))?;
    Ok(read.is_some_and(|found| named(found.value())))
}

/// The id the references of `value` end at, found with work of its own beside `job`'s; none when
/// direct or where they never end (7.3.10).
pub(super) fn chain_end(job: &Job<'_>, value: &Object) -> Result<Option<ObjectId>, PdfError> {
    Ok(readable(ending(job, value))?.flatten())
}

/// The objects `value`, an entry of a dictionary whose references end at `end`, draws on: `end`,
/// then where each reference in it, or in what `end` is, ends (7.3.10).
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

/// About the bytes of content object `id` holds: its stream's data decoded too, as far as it can
/// be read (7.3.8).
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

/// [`chain_end`], but an error where they never end (7.3.10).
fn ending(job: &Job<'_>, value: &Object) -> Result<Option<ObjectId>, PdfError> {
    match granted(job, || job.overlay.end(job.objects, value)) {
        Err(error) if error.is_unended() => Err(error),
        found => Ok(readable(found)?.flatten()),
    }
}

/// The resources of `source` in `objects` and `overlay`; none where they cannot be read.
fn resourced(objects: Objects<'_>, overlay: &Overlay, source: &Source) -> Result<Object, PdfError> {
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

/// The unit value `tone` as a number, to thousandths.
pub(super) fn real(tone: u16) -> Object {
    match thousandths(tone) {
        0 => Object::Integer(0),
        1000.. => Object::Integer(1),
        _ => Object::Real(decimal(tone).parse().unwrap_or_default()),
    }
}

/// `object`, a dictionary of `role`, with every colour space it holds there grey, and every
/// shading, with `resources`' default spaces and `intent`, a luminosity mask whose backdrop the
/// renderer refuses `None`, as it sets none then, default spaces kept where `holder`, which holds
/// it, says; none when it holds none (11.6.5.2).
fn recolour(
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

/// The dictionary `entries` of `role` with the space of a transparency group's `CS` grey, the
/// named spaces of resources, a luminosity mask's backdrop, read as `backdrop`, and what it holds
/// of roles known, with the default spaces of `resources`, or of `entries` where they are
/// resources, and `intent`, default spaces kept where `holder`, which holds them, says; none when
/// nothing changes (8.6, 8.6.5.6, 11.6.5.2, 11.6.6).
fn recoloured(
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

/// The items of the `category` dictionary `value`, of resources `holder` holds, each grey as
/// `painted` holds it, else where drawn as [`item`] greys it with `resources`' default spaces and
/// `intent`; none where none changes (7.8.3, 8.6.5.8, 8.7.2).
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

/// `value`, given directly in a category dictionary, grey as [`recolour`] makes one of its own
/// role in `job` with `resources`, `spaces` and `intent` where `holder` holds it: a shading or
/// shading pattern as [`Gray::apart`] runs it (7.8.3, 8.7.4.2, 8.7.4.3).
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

/// What `read` tells of `key`, kept in `memo`, counted in `objects`, once known; read again where a
/// job within it runs short of room, what `job` keeps for reuse given way.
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

/// Runs `work` on content with `resources` in `job`, painting nothing.
pub(super) fn run_on<T, F>(job: &Job<'_>, resources: &Object, work: F) -> Result<T, PdfError>
where
    F: FnOnce(&mut Run<'_, '_>) -> Result<T, PdfError>,
{
    run_in(job, Rc::new(scoped(job, resources)?), work)
}

/// Runs `work` on content with the resources of `scope` in `job`, painting nothing.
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

/// Runs `work` on content with the resources of `scope` and the caches of colour spaces `spaces`
/// in `job`, painting nothing.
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
pub(super) fn scoped(job: &Job<'_>, resources: &Object) -> Result<Scope, PdfError> {
    Ok(Scope::new(data::resolve(job, resources)?))
}

/// The colour space `value` grey, with `resources`' default spaces and `intent`: `DeviceGray`,
/// or that as a pattern's or an `Indexed` space's base, or a `Separation` that paints nothing;
/// none for `DeviceGray` and what cannot be read (8.6.5.6, 8.6.6.3 to 8.6.6.5, 8.7.3.3).
pub(super) fn space(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Lazy<'_>, Intent),
    value: &Object,
) -> Result<Option<Object>, PdfError> {
    let Some(read) = readable(data::space(job, value))? else {
        return Ok(None);
    };
    let items = data::items(read.value()).unwrap_or_default();
    let indexed = items.first().and_then(data::name) == Some(b"Indexed".as_slice());
    // One referring to none is quick to turn grey again.
    let referring = items
        .iter()
        .any(|item| matches!(*item, Object::Reference(_)));
    let Some(recalled) = resources.recalled.filter(|_found| indexed && referring) else {
        return space_read(job, (spaces, resources, intent), &read);
    };
    // Alike where its syntax, default spaces and intent are: turned grey once a save.
    let mut text = digest(read.value()).to_vec();
    text.extend_from_slice(&resources.context(job, intent)?);
    recalled.greyed(sha256(&text), || {
        space_read(job, (spaces, resources, intent), &read)
    })
}

/// [`space`] of `read`.
fn space_read(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Lazy<'_>, Intent),
    read: &Resolved,
) -> Result<Option<Object>, PdfError> {
    let parts = data::items(read.value()).unwrap_or_else(|| slice::from_ref(read.value()));
    let Some(first) = parts.first() else {
        return Ok(None);
    };
    let family = data::resolve(job, first)?;
    let gray = || Object::Name(b"DeviceGray".to_vec());
    match data::name(family.value()) {
        Some(b"DeviceGray") | None => return Ok(None),
        Some(b"Pattern") => {
            let Some(base) = parts.get(1) else {
                return Ok(None);
            };
            if space(job, (&mut *spaces, resources, intent), base)?.is_none() {
                return Ok(None);
            }
            return Ok(Some(Object::Array(vec![
                Object::Name(b"Pattern".to_vec()),
                gray(),
            ])));
        }
        Some(_) => {}
    }
    let scope = resources.scope(job)?;
    let Some(found) = readable(colour::resolve(job, spaces, scope, read))? else {
        return Ok(None);
    };
    if data::name(family.value()) == Some(b"Indexed".as_slice()) {
        let Some(high) = found.highest() else {
            return Ok(None);
        };
        let mut table = Vec::new();
        for index in 0..=high {
            let tone = found.rgb(job, &[Fixed::from_i64(index)], intent)?;
            table.push(fixed::byte(grey(tone)));
        }
        // A higher index clamps to hival, so a trailing run of one grey ends at its start.
        let last = table.last().copied();
        let end = table
            .iter()
            .rposition(|&tone| Some(tone) != last)
            .map_or(0, |at| at.saturating_add(1));
        table.truncate(end.saturating_add(1));
        return Ok(Some(Object::Array(vec![
            Object::Name(b"Indexed".to_vec()),
            gray(),
            Object::Integer(i64::try_from(end).unwrap_or(high)),
            Object::String(table),
        ])));
    }
    if found.marks() {
        return Ok(Some(gray()));
    }
    // One less the tint: it paints nothing, as `None` (8.6.6.4).
    let tint = Object::Dictionary(vec![
        (b"FunctionType".to_vec(), Object::Integer(2)),
        (
            b"Domain".to_vec(),
            Object::Array(vec![Object::Integer(0), Object::Integer(1)]),
        ),
        (b"C0".to_vec(), Object::Array(vec![Object::Integer(1)])),
        (b"C1".to_vec(), Object::Array(vec![Object::Integer(0)])),
        (b"N".to_vec(), Object::Integer(1)),
    ]);
    Ok(Some(Object::Array(vec![
        Object::Name(b"Separation".to_vec()),
        Object::Name(b"None".to_vec()),
        gray(),
        tint,
    ])))
}

/// How `run` writes the lookup of a grey `Indexed` space, in a stream's dictionary where `stream`:
/// none, a string, where objects are packed in object streams, which deflate it with them, and it
/// may lie in one; else a stream where shorter, deflated where smaller and PDF 1.2 allows it
/// (7.4.4, 7.5.7).
pub(super) fn lookups(run: &Rewrite<'_>, stream: bool) -> Option<bool> {
    let objects = run.optimizations.contains(&Optimization::ObjectStreams) && since(run.version, 5);
    (stream || !objects).then(|| since(run.version, 2))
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
            *slot = Object::Stream(entries, Data::Bytes(Arc::from(data)));
        }
    }
    Some(Object::Array(items))
}

/// The colour `values` in `space` grey with `intent`, a number in an array; none where it cannot
/// be read.
pub(super) fn toned(
    job: &Job<'_>,
    (space, intent): (&Space, Intent),
    values: &[Fixed],
) -> Result<Option<Object>, PdfError> {
    let found = readable(space.rgb(job, values, intent))?;
    Ok(found.map(|tone| Object::Array(vec![real(grey(tone))])))
}

/// The unit value `tone` in thousandths, rounded to the nearest.
fn thousandths(tone: u16) -> u32 {
    u32::from(tone)
        .saturating_mul(1000)
        .saturating_add(0x7FFF)
        .checked_div(0xFFFF)
        .unwrap_or_default()
}
