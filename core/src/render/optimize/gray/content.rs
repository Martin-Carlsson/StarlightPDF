//! Content streams turned grey: each colour operator replaced by `g` or `G` of the grey of the
//! colour the renderer sets, the rest copied as it is but for what the renderer does not keep
//! (ISO 32000-2:2020, 7.8.2, 8.6.8).

mod rewrite;

use alloc::collections::BTreeMap;
use alloc::rc::{Rc, Weak};
use alloc::sync::Arc;
use core::cell::{Cell, OnceCell, RefCell, RefMut};
use core::{iter, mem};

use crate::PdfError;
use crate::crypto::sha2::sha256;
use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay};
use crate::progress::Progress;
use crate::render::colour::{self, Intent, Space, Spaces};
use crate::render::data::{self, Category, Resolved, Scope};
use crate::render::fixed::Fixed;
use crate::render::interpret::state::{Fill, Patterned, Selected, State, Tint};
use crate::render::interpret::{Run, paint};
use crate::render::job::Job;
use crate::render::lent::{Clear, Yield, Yielding};
use crate::render::optimize::counted;
use crate::render::optimize::gray::content::rewrite::{aside, colour};
pub(super) use crate::render::optimize::gray::content::rewrite::{
    change, digest, form, intent, opening, shared, shown, side,
};
use crate::render::optimize::gray::shade;
use crate::render::optimize::gray::{
    At, DEFAULTS, Noted, STATE, Source, chain_end, defaulted, head, rank, readable, resourced,
    scoped, word,
};
use crate::render::optimize::walk::{Begun, Inheritance, procedural, stated, work, working};
use crate::render::text::{self, Font};
use crate::store::{CACHES, Objects};
use crate::writer::size;

/// The colour operators (8.6.8).
const COLOURING: [&[u8]; 12] = [
    b"cs", b"CS", b"g", b"G", b"k", b"K", b"rg", b"RG", b"sc", b"SC", b"scn", b"SCN",
];

/// The bytes a part of what uses hold of their colours is charged beside its name and values: more
/// than the 64-bit size of each.
const PART: u64 = 96;

/// The bytes an entry of [`Recalled`] is charged beside what it holds: more than the 64-bit size of
/// its key and value in tree nodes partly full, or of resources it keeps.
const ENTRY: u64 = 192;

/// The most bytes [`Recalled`] keeps of entries, or of resources, beside one larger alone: 1 MiB.
const RECALLED: u64 = 0x10_0000;

/// The most bytes [`Recalled`] keeps of the greys of spaces, beside the decoded limit as the
/// caches are, past which it lets them all go.
const GREYS: u64 = 0x1_0000;

/// The bytes an id references end at and the place of what refers to it are charged: the 64-bit
/// size of each.
const ENDED: u64 = 16;

/// The entries of what tells parts past which those let go are dropped as more are noted.
const SWEPT: usize = 64;

/// Added to the place of an operation in turn for the font named again where it shows, apart from
/// what it names itself (9.3.1).
pub(super) const SHOWN: usize = 1 << (usize::BITS - 1);

/// What chose a colour space (8.6.5.6, 8.6.8).
#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
enum By {
    /// `g`, `rg` or `k` of these components, or `sc` in the initial space.
    Device(usize),
    /// `cs` of this name.
    Name(Vec<u8>),
}

/// What uses hold of a colour space selected: as [`Selected`], each colour told by what chose its
/// space.
#[derive(Clone)]
enum Choice {
    /// `DeviceGray`, as content begins.
    Initial,
    /// One that cannot be used, which paints nothing.
    Lost,
    /// `Pattern`, and the colour in the space below it.
    Pattern(Option<Rc<Part<Tinted>>>),
    /// A colour in a space.
    Space(Rc<Part<Tinted>>),
}

/// What uses hold of the colours of a graphics state, in place of [`Colours`]: each colour space
/// by what chose it in which resources, each pattern and Type 3 font by its object, read again
/// where drawn (7.8.3, 8.6.8, 9.6.4).
#[derive(Clone)]
pub(super) struct Chosen {
    /// What fills.
    fill: Painted,
    /// The space `sc` fills in.
    fill_space: Choice,
    /// The Type 3 font.
    font: Option<Rc<Part<Typed>>>,
    /// The rendering intent.
    intent: Intent,
    /// What strokes.
    stroke: Painted,
    /// The space `SC` strokes in.
    stroke_space: Choice,
}

/// What of a graphics state turning content grey reads: its colours, and its Type 3 font, whose
/// glyphs may paint in them (8.4.1, 8.6.8, 9.6.4).
#[derive(Clone)]
pub(super) struct Colours {
    /// What fills.
    fill: Fill,
    /// The space `sc` fills in.
    fill_space: Selected,
    /// The Type 3 font.
    font: Option<Rc<Font>>,
    /// The rendering intent.
    intent: Intent,
    /// What strokes.
    stroke: Fill,
    /// The space `SC` strokes in.
    stroke_space: Selected,
}

/// How a content stream is drawn: with these resources, from this state.
#[derive(Clone)]
pub(super) struct Context {
    /// The Type 3 font whose resources given directly it is drawn with, by number: its glyph's
    /// (9.6.4).
    pub font: Option<u32>,
    /// The rendering intent its resources turn their named spaces grey with, where they do.
    pub named: Option<Intent>,
    /// The JPEG quality asked of its inline images.
    pub quality: Option<u8>,
    /// What the save's rewrites read again.
    pub recalled: Rc<Recalled>,
    /// Of the operations it runs, by place in turn, the resources each names by another name, and
    /// their own.
    pub renames: Rc<[Renaming]>,
    /// Its resources, shared.
    pub resources: Rc<Object>,
    /// The state it begins with.
    pub start: Start,
}

/// A resource an operation names by another name (7.8.3).
pub(super) struct Renaming {
    /// The other name.
    pub name: Rc<[u8]>,
    /// The operation's place in turn, with [`SHOWN`] for a font named again where it shows.
    pub ordinal: usize,
    /// Its own name.
    pub own: Vec<u8>,
    /// The size a font named again where it shows is shown at (9.3.1).
    pub size: Fixed,
}

/// The Type 3 font a glyph's walk began in, as uses hold it, each walk its own (9.6.4).
pub(super) struct Face(Rc<Part<Typed>>);

/// What turning a page grey makes of one of its content streams (7.8.2).
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Fate {
    /// It lies within an operation replaced where that begins, in a stream before: nothing.
    Emptied,
    /// No operation replaced reaches it: itself.
    Kept,
    /// It is rewritten.
    Rewritten,
}

/// Where a pattern was chosen: with the resources of a source (7.8.3, 8.7.2).
#[derive(Clone)]
pub(super) enum Listing {
    /// Given by reference.
    Chosen(Source),
    /// Given directly by this name in the `Pattern` dictionary given directly in those resources,
    /// which have default spaces where true (8.6.5.6).
    Named(Vec<u8>, Source, bool),
    /// Given directly by this name in the `Pattern` dictionary referred to.
    Referred(ObjectId, Vec<u8>, Source),
}

/// Of the colours, patterns and Type 3 fonts content set, each while alive, what uses hold of it,
/// so that the same tells the same (8.6.8, 9.6.4).
#[derive(Default)]
pub(super) struct Origins {
    /// Type 3 fonts.
    fonts: Told<Font, Typed>,
    /// The colour noted last, which one alike shares.
    last: Option<Rc<Part<Tinted>>>,
    /// Of patterns, where the resources that chose each list it (7.8.3, 8.7.2).
    lists: Told<Patterned, Listing>,
    /// Patterns.
    patterns: Told<Patterned, Patterning>,
    /// What tells a font given directly that the operation run last set: the name `Tf` or `gs`
    /// gave, and where (8.4.5, 9.3.1).
    setting: Option<Typed>,
    /// Colours.
    tints: Told<Tint, Tinted>,
}

/// What uses hold of what fills or strokes: as [`Fill`], a pattern told by its object.
#[derive(Clone)]
enum Painted {
    /// Nothing.
    None,
    /// A pattern.
    Pattern(Rc<Part<Patterning>>),
    /// A colour.
    Solid([u16; 3]),
}

/// A part of what uses hold of their colours, counted as held once.
struct Part<T> {
    /// Counted as held.
    counted: Cell<bool>,
    /// It.
    value: T,
}

/// What uses hold of a pattern: the colour of an uncoloured one and its object, none for one given
/// directly, which content rewritten names by none (8.7.3.3).
struct Patterning {
    /// The colour of an uncoloured pattern.
    color: Option<[u16; 3]>,
    /// The pattern.
    pattern: Option<ObjectId>,
}

/// What chose a colour space, in the resources of a scope (7.8.3, 8.6.8).
struct Pick {
    /// What chose it.
    by: By,
    /// Where the resources are.
    scope: Source,
}

/// What a rewrite reads again of what uses hold: what [`Recalled`] keeps, else what it reads,
/// kept as its job's caches keep what they read, and the scopes of resources it reads (7.8.3,
/// 8.6.8, 9.6.4).
struct Recall<'job> {
    /// What [`Context::font`] holds.
    font: Option<u32>,
    /// What it keeps of what it read, which gives way where the job needs room, kept on as the
    /// job ends.
    kept: Yielding<Kept>,
    /// The source's objects.
    objects: Objects<'job>,
    /// The changes.
    overlay: &'job Overlay,
    /// What the rewrites before kept, read first.
    recalled: &'job Recalled,
    /// Resources read, by where they are, with what they read as they are used.
    scopes: RefCell<BTreeMap<Spot, (Source, Rc<Scope>)>>,
}

/// What the rewrites of a save read again of what uses hold, kept from one to the next as the
/// renderer's caches keep what they read, counted once as what the save's changes hold from the
/// end of the job that read it: a job counts only what it reads (7.8.3, 8.6.8, 9.6.4).
pub(super) struct Recalled {
    /// The bytes it counts as what the save's changes hold.
    counted: Cell<u64>,
    /// The greys of spaces by the digest of what they depend on, and the bytes they are charged.
    greys: RefCell<GreySpaces>,
    /// What is kept of what uses hold.
    kept: RefCell<Kept>,
    /// Resources read lately, the last last, and their scopes (7.8.3).
    recent: RefCell<Vec<Recent>>,
    /// The caches of colour spaces (8.6).
    spaces: Rc<Spaces>,
}

/// The greys of spaces by the digest of what they depend on, and the bytes they are charged.
type GreySpaces = (BTreeMap<[u8; 32], Option<Object>>, u64);

/// Resources [`Recalled`] keeps.
struct Recent {
    /// Their bytes.
    bytes: u64,
    /// They.
    resources: Rc<Object>,
    /// Their scope, once read.
    scope: Option<Scoped>,
    /// Where they are.
    source: Source,
}

/// The scope of resources [`Recalled`] keeps.
struct Scoped {
    /// The bytes it holds, as far as counted.
    bytes: u64,
    /// Its [`Scope::chained`] counted.
    chained: bool,
    /// Its parts counted: its categories, in [`Category`]'s order, then its resources.
    counted: [bool; 8],
    /// It.
    scope: Rc<Scope>,
}

/// What [`Recalled`] keeps, by what uses hold tell: at most [`RECALLED`] bytes beside one entry
/// larger alone.
#[derive(Default)]
struct Kept {
    /// The entry larger alone.
    large: Option<Box<Shelf>>,
    /// The others.
    small: Shelf,
}

/// Entries of [`Kept`], each holding what its key points to.
#[derive(Default)]
struct Shelf {
    /// The bytes they hold.
    bytes: u64,
    /// Type 3 fonts.
    fonts: BTreeMap<Typeface, Again<Rc<Part<Typed>>, Font>>,
    /// Spaces, by where and what chose them.
    spaces: BTreeMap<(Spot, By), Again<Source, Space>>,
}

/// Where resources are, as [`Kept`] and [`Recall`] tell them apart: in a Type 3 font by what
/// tells it, else by what the walk read them from.
#[derive(Eq, Ord, PartialEq, PartialOrd)]
enum Spot {
    /// In a Type 3 font.
    Font(Box<Typeface>),
    /// An object, by number and generation.
    Is(u32, u16),
    /// None.
    None,
    /// An object's own, by its number and generation.
    Own(u32, u16),
    /// Those of a page.
    Page(*const Inheritance),
}

/// What holds what a key of [`Kept`] points to, what a rewrite read again, none where it could
/// not, and the bytes it holds.
type Again<T, U> = (T, Option<Rc<U>>, u64);

/// Glyph procedures by number: whether each begins with `d1`, once read (9.6.4).
pub(super) type Glyphs = BTreeMap<u32, bool>;

/// A saved state's colours over those saved before, shared by the streams that begin under it
/// (8.4.2).
pub(super) struct Saved {
    /// Those saved before.
    below: Option<Rc<Self>>,
    /// Its colours.
    colours: Chosen,
    /// Counted as held.
    counted: Cell<bool>,
    /// The states saved, it the last.
    depth: usize,
}

/// The state a content stream begins with; for a page's, what those before it leave (7.8.2).
#[derive(Clone)]
pub(super) struct Start {
    /// The colours.
    pub colours: Chosen,
    /// How deeply it nests in what is drawn, as the renderer counts, which saves fewer states
    /// deeper (8.4.2).
    pub depth: u8,
    /// For a page's: what turning the page grey makes of it.
    pub fate: Fate,
    /// It is a form's, whose caller sets the colours it begins with (8.6.5.6, 8.10.1).
    pub form: bool,
    /// It is a Type 3 glyph's, which begins with `d0` or `d1` (9.6.4).
    pub glyph: bool,
    /// Colour may not be given there, as in an uncoloured pattern's cell (8.7.3.3).
    pub locked: bool,
    /// For a page's: where the renderer begins to read it.
    pub page: Option<Begun>,
    /// The saved states.
    pub saved: Option<Rc<Saved>>,
}

/// What uses hold of a colour: its values in the space a pick tells, or where the walk did not see
/// that chosen, it as it is.
enum Tinted {
    /// Values in the space it tells.
    Picked(Rc<Part<Pick>>, Vec<Fixed>),
    /// As it is.
    Whole(Rc<Tint>),
}

/// Of each of a kind alive, by where it is, weakly it and what uses hold of it.
type Told<T, U> = BTreeMap<*const T, (Weak<T>, Rc<Part<U>>)>;

/// A Type 3 font as [`Kept`] tells it: by its number, else by the name `Tf` or the `ExtGState`
/// that set it gave, where (8.4.5, 9.3.1, 9.6.4).
#[derive(Eq, Ord, PartialEq, PartialOrd)]
enum Typeface {
    /// By the name, there.
    Named(Vec<u8>, Spot),
    /// By its number.
    Number(u32),
    /// As the `ExtGState` of the name, there, sets it.
    Stated(Vec<u8>, Spot),
}

/// What uses hold of a Type 3 font: its number; for one given directly, the name `Tf` or the
/// `ExtGState` that set it gave, where (8.4.5, 9.3.1, 9.6.4).
#[derive(Clone)]
enum Typed {
    /// By the name, in these resources.
    Named(Vec<u8>, Source),
    /// By its number.
    Number(u32),
    /// As the `ExtGState` of the name, in these resources, sets it.
    Stated(Vec<u8>, Source),
}

impl By {
    /// The bytes it holds beside itself.
    fn bytes(&self) -> u64 {
        match *self {
            Self::Device(_) => 0,
            Self::Name(ref name) => size(name.len()),
        }
    }
}

impl Choice {
    /// Whether it is `other`: of the same colour, or the same where of none.
    fn alike(&self, other: &Self) -> bool {
        match *self {
            Self::Initial => matches!(*other, Self::Initial),
            Self::Lost => matches!(*other, Self::Lost),
            Self::Pattern(ref left) => {
                matches!(*other, Self::Pattern(ref right) if shared(left.as_ref(), right.as_ref()))
            }
            Self::Space(ref left) => {
                matches!(*other, Self::Space(ref right) if Rc::ptr_eq(left, right))
            }
        }
    }

    /// The bytes of its parts not yet counted as held: now counted.
    fn count(&self) -> u64 {
        let (Self::Pattern(Some(ref found)) | Self::Space(ref found)) = *self else {
            return 0;
        };
        match found.value {
            Tinted::Picked(ref pick, ref values) => {
                let tint = PART.saturating_add(size(values.len()).saturating_mul(8));
                found
                    .once(tint)
                    .saturating_add(pick.once(PART.saturating_add(pick.value.by.bytes())))
            }
            Tinted::Whole(_) => found.once(PART),
        }
    }

    /// Writes to `out` what tells it as [`Self::alike`] does.
    fn key(&self, out: &mut String) {
        let (kind, part) = match *self {
            Self::Initial => (0, 0),
            Self::Lost => (1, 0),
            Self::Pattern(ref found) => {
                (2, found.as_ref().map_or(0, |part| Rc::as_ptr(part).addr()))
            }
            Self::Space(ref found) => (3, Rc::as_ptr(found).addr()),
        };
        word(out, kind);
        word(out, size(part));
    }
}

impl Chosen {
    /// Whether they are `other`: of the same parts, or of the same values where of none.
    fn alike(&self, other: &Self) -> bool {
        let fonts = match (self.font.as_ref(), other.font.as_ref()) {
            (Some(one), Some(two)) => one.value.alike(&two.value),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        };
        fonts
            && rank(self.intent) == rank(other.intent)
            && self.fill.alike(&other.fill)
            && self.stroke.alike(&other.stroke)
            && self.fill_space.alike(&other.fill_space)
            && self.stroke_space.alike(&other.stroke_space)
    }

    /// The bytes of their parts not yet counted as held: now counted.
    pub(super) fn count(&self) -> u64 {
        let font = self.font.as_ref().map_or(0, |found| {
            let name = match found.value {
                Typed::Named(ref key, _) | Typed::Stated(ref key, _) => size(key.len()),
                Typed::Number(_) => 0,
            };
            found.once(PART.saturating_add(name))
        });
        [&self.fill, &self.stroke]
            .map(Painted::count)
            .into_iter()
            .chain([&self.fill_space, &self.stroke_space].map(Choice::count))
            .fold(font, u64::saturating_add)
    }

    /// As content begins, as [`State::new`] sets them (8.4.1).
    const fn initial() -> Self {
        Self {
            fill: Painted::Solid([0; 3]),
            fill_space: Choice::Initial,
            font: None,
            intent: Intent::Relative,
            stroke: Painted::Solid([0; 3]),
            stroke_space: Choice::Initial,
        }
    }

    /// Writes to `out` what tells them as [`Self::alike`] does.
    fn key(&self, out: &mut String) {
        match self.font.as_ref() {
            Some(found) => found.value.key(out),
            None => word(out, 0),
        }
        word(out, rank(self.intent));
        self.fill.key(out);
        self.stroke.key(out);
        self.fill_space.key(out);
        self.stroke_space.key(out);
    }
}

impl Colours {
    /// Those of `state`.
    pub(super) fn of(state: &State) -> Self {
        Self {
            fill: state.fill.clone(),
            fill_space: state.fill_space.clone(),
            font: state.text.font.clone(),
            intent: state.intent,
            stroke: state.stroke.clone(),
            stroke_space: state.stroke_space.clone(),
        }
    }

    /// Sets them in `state`.
    pub(super) fn onto(&self, state: &mut State) {
        state.fill.clone_from(&self.fill);
        state.fill_space.clone_from(&self.fill_space);
        state.text.font.clone_from(&self.font);
        state.intent = self.intent;
        state.stroke.clone_from(&self.stroke);
        state.stroke_space.clone_from(&self.stroke_space);
    }
}

impl Face {
    /// Whether it tells the font `other` does.
    pub(super) fn alike(&self, other: &Self) -> bool {
        self.0.value.alike(&other.0.value)
    }

    /// Writes to `out` what tells it as [`Self::alike`] does.
    pub(super) fn key(&self, out: &mut String) {
        self.0.value.key(out);
    }

    /// Where a font given directly by name is listed, read in `job`: the `Font` dictionary of the
    /// resources that set it, by number and true where referred to, else where those lie; and its
    /// name (7.8.3, 9.6.4).
    pub(super) fn listed(&self, job: &Job<'_>) -> Result<Option<Noted<'_>>, PdfError> {
        let Typed::Named(ref name, ref source) = self.0.value else {
            return Ok(None);
        };
        let given = resourced(job.objects, &job.overlay, source)?;
        let resources = job.overlay.direct(job.objects, given)?;
        let place = chain_end(job, data::stored(&resources, b"Font"))?
            .map_or_else(|| source.holder(), |id| Some((id.number, true)));
        Ok(place.map(|found| (found, Some(name.as_slice()))))
    }

    /// Its number; none for one given directly (9.6.4).
    pub(super) fn number(&self) -> Option<u32> {
        match self.0.value {
            Typed::Number(number) => Some(number),
            Typed::Named(..) | Typed::Stated(..) => None,
        }
    }

    /// The resources given directly in it, read in `objects` and `overlay`; null for none (9.6.4).
    pub(super) fn resources(
        &self,
        objects: Objects<'_>,
        overlay: &Overlay,
    ) -> Result<Object, PdfError> {
        let listed = |source: &Source, key: &[u8]| {
            let resources = overlay.direct(objects, resourced(objects, overlay, source)?)?;
            overlay.entry(objects, &resources, key)
        };
        let font = match self.0.value {
            Typed::Named(ref name, ref source) => {
                overlay.entry(objects, &listed(source, b"Font")?, name)?
            }
            Typed::Number(number) => {
                let Some(generation) = overlay.generation(objects, number)? else {
                    return Ok(Object::Null);
                };
                overlay.resolve(objects, ObjectId { generation, number })?
            }
            // As `gs` sets it (8.4.5).
            Typed::Stated(ref name, ref source) => {
                let state = overlay.entry(objects, &listed(source, b"ExtGState")?, name)?;
                let set = overlay.entry(objects, &state, b"Font")?;
                let first = data::items(&set).and_then(<[Object]>::first);
                overlay.direct(objects, first.cloned().unwrap_or(Object::Null))?
            }
        };
        overlay.entry(objects, &font, b"Resources")
    }

    /// Whether it is `other`: what uses hold of one font.
    pub(super) fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl Origins {
    /// What uses hold of `selected`.
    fn choice(&mut self, objects: Objects<'_>, selected: &Selected) -> Result<Choice, PdfError> {
        Ok(match *selected {
            Selected::Initial => Choice::Initial,
            Selected::Lost => Choice::Lost,
            Selected::Pattern(None) => Choice::Pattern(None),
            Selected::Pattern(Some(ref found)) => Choice::Pattern(Some(self.tint(objects, found)?)),
            Selected::Space(ref found) => Choice::Space(self.tint(objects, found)?),
        })
    }

    /// What uses hold of the colours of `state`, which `run` runs (8.6.8).
    pub(super) fn chosen(&mut self, run: &Run<'_, '_>, state: &State) -> Result<Chosen, PdfError> {
        let objects = run.job.objects;
        Ok(Chosen {
            fill: self.paint(objects, &state.fill)?,
            fill_space: self.choice(objects, &state.fill_space)?,
            font: self.font(objects, state.text.font.as_ref())?,
            intent: state.intent,
            stroke: self.paint(objects, &state.stroke)?,
            stroke_space: self.choice(objects, &state.stroke_space)?,
        })
    }

    /// [`colour`](fn@colour) of `name` and `operands` run on `run` with the resources of
    /// `source`, what chose the colour it sets noted (8.6.5.6, 8.6.8).
    pub(super) fn colour(
        &mut self,
        run: &mut Run<'_, '_>,
        (name, operands): (&[u8], &[Object]),
        source: &Source,
    ) -> Result<Option<Vec<u8>>, PdfError> {
        let objects = run.job.objects;
        let stroking = side(name).unwrap_or_default();
        let side = |state: &State| {
            if stroking {
                state.stroke_space.clone()
            } else {
                state.fill_space.clone()
            }
        };
        let before = self.choice(objects, &side(&run.state))?;
        let made = colour(run, name, operands);
        let chosen = operands.last().and_then(data::name);
        self.listing(run, stroking, (chosen, source))?;
        let after = side(&run.state);
        let (Selected::Pattern(Some(ref tint)) | Selected::Space(ref tint)) = after else {
            return made;
        };
        if self.tints.contains_key(&Rc::as_ptr(tint)) {
            return made;
        }
        let picked = |by: By| {
            Some(Part::new(Pick {
                by,
                scope: source.clone(),
            }))
        };
        let pick = match name {
            b"cs" | b"CS" => operands
                .first()
                .and_then(data::name)
                .and_then(|key| picked(By::Name(key.to_vec()))),
            b"g" | b"G" => picked(By::Device(1)),
            b"rg" | b"RG" => picked(By::Device(3)),
            b"k" | b"K" => picked(By::Device(4)),
            // In the space before, which is first `DeviceGray` (8.6.5.6).
            _ => match before {
                Choice::Initial => picked(By::Device(1)),
                Choice::Pattern(Some(ref found)) | Choice::Space(ref found) => match found.value {
                    Tinted::Picked(ref known, _) => Some(Rc::clone(known)),
                    Tinted::Whole(_) => None,
                },
                Choice::Lost | Choice::Pattern(None) => None,
            },
        };
        let light = match (pick, self.last.as_ref()) {
            (Some(found), Some(last)) if last.value.picks(&found.value, &tint.values) => {
                Rc::clone(last)
            }
            (Some(found), _) => Part::new(Tinted::Picked(found, tint.values.clone())),
            (None, _) => Part::new(Tinted::Whole(Rc::clone(tint))),
        };
        if matches!(light.value, Tinted::Picked(..)) {
            self.last = Some(Rc::clone(&light));
        }
        let _noted: Rc<Part<Tinted>> = told(objects, &mut self.tints, tint, || light)?;
        made
    }

    /// The Type 3 font `run` shows, whose glyph's walk begins, as uses hold it, apart from each
    /// other walk; none where it cannot be told (9.6.4).
    pub(super) fn face(&mut self, run: &Run<'_, '_>) -> Result<Option<Rc<Face>>, PdfError> {
        let found = self.font(run.job.objects, run.state.text.font.as_ref())?;
        Ok(found.map(|part| Rc::new(Face(part))))
    }

    /// What uses hold of `font` in `objects`; none for none, or for one given directly that cannot
    /// be told (9.6.4).
    fn font(
        &mut self,
        objects: Objects<'_>,
        font: Option<&Rc<Font>>,
    ) -> Result<Option<Rc<Part<Typed>>>, PdfError> {
        let Some(found) = font else {
            return Ok(None);
        };
        if let Some(entry) = self.fonts.get(&Rc::as_ptr(found)) {
            return Ok(Some(Rc::clone(&entry.1)));
        }
        let typed = match (found.number(), self.setting.as_ref()) {
            (Some(number), _) => Typed::Number(number),
            (None, Some(setting)) => setting.clone(),
            (None, None) => return Ok(None),
        };
        told(objects, &mut self.fonts, found, || Part::new(typed)).map(Some)
    }

    /// Where the pattern `found` was chosen (7.8.3, 8.7.2).
    pub(super) fn listed(&self, found: &Rc<Patterned>) -> Option<Listing> {
        self.lists
            .get(&Rc::as_ptr(found))
            .map(|entry| entry.1.value.clone())
    }

    /// Notes, of a pattern that the fill, or the stroke where `stroking`, is set to, where the
    /// resources `run` runs with, those of `source`, list it, by the name `key` (7.8.3).
    fn listing(
        &mut self,
        run: &Run<'_, '_>,
        stroking: bool,
        (key, source): (Option<&[u8]>, &Source),
    ) -> Result<(), PdfError> {
        let paint = if stroking {
            &run.state.stroke
        } else {
            &run.state.fill
        };
        let Fill::Pattern(ref found) = *paint else {
            return Ok(());
        };
        if self.lists.contains_key(&Rc::as_ptr(found)) {
            return Ok(());
        }
        let listing = if found.pattern.id().is_some() {
            Listing::Chosen(source.clone())
        } else {
            let listed = data::listed(run.job, &run.scope, Category::Pattern).map(Resolved::id);
            match (readable(listed)?, key, source.noted(run.job)?) {
                (Some(Some(id)), name, _) => {
                    Listing::Referred(id, name.unwrap_or_default().to_vec(), source.clone())
                }
                (Some(None), Some(name), Some(_)) => {
                    let defaults = readable(defaulted(run.job, &run.scope, &DEFAULTS))?;
                    Listing::Named(name.to_vec(), source.clone(), defaults != Some(false))
                }
                (Some(None) | None, _, _) => return Ok(()),
            }
        };
        let made = || Part::new(listing);
        let _told: Rc<Part<Listing>> = told(run.job.objects, &mut self.lists, found, made)?;
        Ok(())
    }

    /// What uses hold of `fill`.
    fn paint(&mut self, objects: Objects<'_>, fill: &Fill) -> Result<Painted, PdfError> {
        Ok(match *fill {
            Fill::None => Painted::None,
            Fill::Pattern(ref found) => {
                let made = || {
                    Part::new(Patterning {
                        color: found.color,
                        pattern: found.pattern.id(),
                    })
                };
                Painted::Pattern(told(objects, &mut self.patterns, found, made)?)
            }
            Fill::Solid(colour) => Painted::Solid(colour),
        })
    }

    /// Before the operator `name` of `operands` that `run` runs with the resources of `source`:
    /// notes the Type 3 font given directly that the operation before set, while what set it is
    /// known, then what that operator sets where it is `Tf` or `gs` (8.4.5, 9.3.1, 9.6.4).
    pub(super) fn settle(
        &mut self,
        run: &Run<'_, '_>,
        source: &Source,
        (name, operands): (&[u8], Option<&[Object]>),
    ) -> Result<(), PdfError> {
        let font = run.state.text.font.as_ref();
        if font.is_some_and(|found| found.number().is_none()) {
            let _told: Option<Rc<Part<Typed>>> = self.font(run.job.objects, font)?;
        }
        let key = operands.and_then(<[Object]>::first).and_then(data::name);
        self.setting = key.and_then(|found| match name {
            b"Tf" => Some(Typed::Named(found.to_vec(), source.clone())),
            b"gs" => Some(Typed::Stated(found.to_vec(), source.clone())),
            _ => None,
        });
        Ok(())
    }

    /// What uses hold of `tint`; of one not seen chosen, it.
    fn tint(
        &mut self,
        objects: Objects<'_>,
        tint: &Rc<Tint>,
    ) -> Result<Rc<Part<Tinted>>, PdfError> {
        told(objects, &mut self.tints, tint, || {
            Part::new(Tinted::Whole(Rc::clone(tint)))
        })
    }
}

impl Painted {
    /// Whether it paints as `other`, as content turning grey tells: a coloured pattern, any; an
    /// uncoloured one, the same in the same colour; or the same colour (8.7.3.3).
    fn alike(&self, other: &Self) -> bool {
        match *self {
            Self::None => matches!(*other, Self::None),
            Self::Pattern(ref left) => matches!(*other, Self::Pattern(ref right)
                if left.value.color == right.value.color
                    && (left.value.color.is_none() || left.value.pattern == right.value.pattern)),
            Self::Solid(left) => matches!(*other, Self::Solid(right) if left == right),
        }
    }

    /// The bytes of its part not yet counted as held: now counted.
    fn count(&self) -> u64 {
        match *self {
            Self::Pattern(ref found) => found.once(PART),
            Self::None | Self::Solid(_) => 0,
        }
    }

    /// Writes to `out` what tells it as [`Self::alike`] does.
    fn key(&self, out: &mut String) {
        match *self {
            Self::None => word(out, 0),
            Self::Pattern(ref found) => {
                word(out, 1);
                if let Some(color) = found.value.color {
                    for value in color {
                        word(out, u64::from(value));
                    }
                    word(
                        out,
                        found.value.pattern.map_or(0, |id| u64::from(id.number)),
                    );
                }
            }
            Self::Solid(values) => {
                word(out, 2);
                for value in values {
                    word(out, u64::from(value));
                }
            }
        }
    }

    /// What paints so, in `job`: a pattern given directly named by none (8.7.3.3).
    fn recalled(&self, job: &Job<'_>) -> Result<Fill, PdfError> {
        Ok(match *self {
            Self::None => Fill::None,
            Self::Pattern(ref found) => {
                let pattern = match found.value.pattern {
                    Some(id) => data::reference(id),
                    None => data::made(job, Object::Null, None)?,
                };
                Fill::Pattern(Rc::new(Patterned {
                    color: found.value.color,
                    parent: None,
                    pattern,
                }))
            }
            Self::Solid(colour) => Fill::Solid(colour),
        })
    }
}

impl Typed {
    /// Whether it tells the font `other` does.
    fn alike(&self, other: &Self) -> bool {
        match *self {
            Self::Named(ref name, ref source) => {
                matches!(*other, Self::Named(ref key, ref given) if key == name && given.alike(source))
            }
            Self::Number(number) => matches!(*other, Self::Number(given) if given == number),
            Self::Stated(ref name, ref source) => {
                matches!(*other, Self::Stated(ref key, ref given) if key == name && given.alike(source))
            }
        }
    }

    /// Writes to `out` what tells it as [`Self::alike`] does.
    fn key(&self, out: &mut String) {
        match *self {
            Self::Named(ref name, ref source) | Self::Stated(ref name, ref source) => {
                word(
                    out,
                    if matches!(*self, Self::Named(..)) {
                        1
                    } else {
                        3
                    },
                );
                word(out, head(&sha256(name)));
                source.key(out);
            }
            Self::Number(number) => {
                word(out, 2);
                word(out, u64::from(number));
            }
        }
    }
}

impl Tinted {
    /// Whether it is the colour `values` in the space `pick` tells.
    fn picks(&self, pick: &Pick, values: &[Fixed]) -> bool {
        matches!(*self, Self::Picked(ref known, ref given) if given.as_slice() == values
            && known.value.by == pick.by
            && known.value.scope.alike(&pick.scope))
    }
}

impl<T> Part<T> {
    /// `value`, not yet counted.
    fn new(value: T) -> Rc<Self> {
        Rc::new(Self {
            counted: Cell::new(false),
            value,
        })
    }

    /// `bytes` where not yet counted as held, else none: now counted.
    const fn once(&self, bytes: u64) -> u64 {
        if self.counted.replace(true) { 0 } else { bytes }
    }
}

impl<'job> Recall<'job> {
    /// `choice` read again on `run`; a colour whose space cannot be, lost.
    fn choice(&self, run: &mut Run<'_, '_>, choice: &Choice) -> Result<Selected, PdfError> {
        Ok(match *choice {
            Choice::Initial => Selected::Initial,
            Choice::Lost => Selected::Lost,
            Choice::Pattern(None) => Selected::Pattern(None),
            Choice::Pattern(Some(ref found)) => Selected::Pattern(self.tint(run, found)?),
            Choice::Space(ref found) => self
                .tint(run, found)?
                .map_or(Selected::Lost, Selected::Space),
        })
    }

    /// `chosen` read again on `run` (8.6.8, 9.6.4).
    fn colours(&self, run: &mut Run<'_, '_>, chosen: &Chosen) -> Result<Colours, PdfError> {
        let font = match chosen.font {
            Some(ref found) => self.font(run, found)?,
            None => None,
        };
        Ok(Colours {
            fill: chosen.fill.recalled(run.job)?,
            fill_space: self.choice(run, &chosen.fill_space)?,
            font,
            intent: chosen.intent,
            stroke: chosen.stroke.recalled(run.job)?,
            stroke_space: self.choice(run, &chosen.stroke_space)?,
        })
    }

    /// The Type 3 font `typed` tells, read again on `run`, as `Tf` sets it; none where it is gone
    /// (9.3.1, 9.6.4).
    fn font(
        &self,
        run: &mut Run<'_, '_>,
        typed: &Rc<Part<Typed>>,
    ) -> Result<Option<Rc<Font>>, PdfError> {
        // Its glyph drawn with its own resources shows it with them: nothing to set apart, as the
        // renderer sets nothing (9.6.4).
        if matches!(typed.value, Typed::Number(number) if self.font == Some(number)) {
            return Ok(None);
        }
        let key = typeface(&typed.value);
        let kept = self.found(|shelf| {
            shelf
                .fonts
                .get(&key)
                .map(|found| found.1.as_ref().map(Rc::clone))
        });
        if let Some(found) = kept {
            return Ok(found);
        }
        let scope = match typed.value {
            Typed::Named(_, ref source) | Typed::Stated(_, ref source) => {
                self.scope(run.job, source)?
            }
            Typed::Number(_) => Rc::clone(&run.scope),
        };
        let made = match typed.value {
            Typed::Named(ref name, _) => {
                let operands = [Object::Name(name.clone()), Object::Integer(0)];
                aside(run, scope, |inner| {
                    procedural(inner, &operands)?;
                    Ok(inner.state.text.font.take())
                })?
            }
            Typed::Number(number) => {
                let Some(generation) = self.overlay.generation(self.objects, number)? else {
                    return Ok(None);
                };
                let id = ObjectId { generation, number };
                let found = data::resolved(run.job, Object::Reference(id))?;
                aside(run, scope, |inner| {
                    text::set_font(inner, (&found, None), Fixed::default())?;
                    Ok(inner.state.text.font.take())
                })?
            }
            Typed::Stated(ref name, _) => aside(run, scope, |inner| {
                // As `gs` sets it (8.4.5).
                let job = inner.job;
                if let Some(found) = data::named(job, &inner.scope, Category::ExtGState, name)? {
                    stated(inner, found.id(), data::stored(found.value(), b"Font"))?;
                }
                Ok(inner.state.text.font.take())
            })?,
        };
        let held = made.as_ref().map(Rc::clone);
        let bytes = made
            .as_ref()
            .map_or(0, |found| found.bytes())
            .saturating_add(key.bytes());
        self.keep(bytes, |shelf, size| {
            let again = (Rc::clone(typed), held, size);
            let _before: Option<Again<Rc<Part<Typed>>, Font>> = shelf.fonts.insert(key, again);
        })?;
        Ok(made)
    }

    /// What `get` finds on the shelves kept before, else on its own.
    fn found<T, F>(&self, get: F) -> Option<T>
    where
        F: Fn(&Shelf) -> Option<T>,
    {
        let before = self.recalled.kept.try_borrow().ok();
        before
            .and_then(|kept| kept.find(&get))
            .or_else(|| self.kept.entries().find(get))
    }

    /// Keeps what `insert` adds, given the bytes of its entry, holding `bytes` beside it, as the
    /// renderer's caches keep what they read: an entry larger than [`RECALLED`] bytes alone in
    /// place of the one before, another in place of the others where they would pass them.
    fn keep<F>(&self, bytes: u64, insert: F) -> Result<(), PdfError>
    where
        F: FnOnce(&mut Shelf, u64),
    {
        let mut kept = self.kept.entries_mut();
        let size = bytes.saturating_add(ENTRY);
        let alone = size > RECALLED;
        if alone {
            kept.large = None;
        }
        if !alone && kept.small.bytes.saturating_add(size) > RECALLED {
            kept.small = Shelf::default();
        }
        let before = self
            .recalled
            .kept
            .try_borrow()
            .map_or(0, |found| found.count());
        counted(self.objects, kept.count().saturating_add(before))?;
        let Kept {
            ref mut large,
            ref mut small,
        } = *kept;
        let into = if alone {
            &mut **large.get_or_insert_default()
        } else {
            small
        };
        into.bytes = into.bytes.saturating_add(size);
        insert(into, size);
        Ok(())
    }

    /// What reads again in `job`, with `overlay`, what uses hold: what the save's rewrites kept in
    /// `recalled`, else read again and kept as the job's caches keep what they read; `font` as
    /// [`Context::font`] holds.
    fn new<'doc>(
        job: &Job<'doc>,
        overlay: &'job Overlay,
        (recalled, font): (&'job Recalled, Option<u32>),
    ) -> Self
    where
        'doc: 'job,
    {
        let mut kept = Yielding::default();
        kept.offer(job);
        Self {
            font,
            kept,
            objects: job.objects,
            overlay,
            recalled,
            scopes: RefCell::default(),
        }
    }

    /// The resources of `source`, read in `job`, held while it runs, as [`Recalled::scope`] keeps
    /// them.
    fn scope(&self, job: &Job<'_>, source: &Source) -> Result<Rc<Scope>, PdfError> {
        let key = spot(source);
        if let Some(found) = self.scopes.borrow().get(&key) {
            return Ok(Rc::clone(&found.1));
        }
        let resources = self
            .recalled
            .resources(self.objects, self.overlay, source)?;
        let made = self.recalled.scope(job, &resources)?;
        drop(resources);
        let mut scopes = self.scopes.borrow_mut();
        counted(self.objects, scopes.len())?;
        let _before: Option<(Source, Rc<Scope>)> =
            scopes.insert(key, (source.clone(), Rc::clone(&made)));
        Ok(made)
    }

    /// The space `pick` tells, read again on `run` as it was chosen; none where it cannot be
    /// (8.6.8).
    fn space(
        &self,
        run: &mut Run<'_, '_>,
        pick: &Rc<Part<Pick>>,
    ) -> Result<Option<Rc<Space>>, PdfError> {
        let key = (spot(&pick.value.scope), pick.value.by.clone());
        let kept = self.found(|shelf| {
            shelf
                .spaces
                .get(&key)
                .map(|found| found.1.as_ref().map(Rc::clone))
        });
        if let Some(found) = kept {
            return Ok(found);
        }
        let scope = self.scope(run.job, &pick.value.scope)?;
        let made = match pick.value.by {
            By::Device(components) => Some(colour::device(
                run.job,
                &mut run.caches.spaces,
                &scope,
                components,
            )?),
            By::Name(ref name) => {
                let operands = [Object::Name(name.clone())];
                aside(run, scope, |inner| {
                    paint::color(inner, b"cs", &operands)?;
                    Ok(match inner.state.fill_space {
                        Selected::Pattern(Some(ref tint)) | Selected::Space(ref tint) => {
                            Some(Rc::clone(&tint.space))
                        }
                        Selected::Initial | Selected::Lost | Selected::Pattern(None) => None,
                    })
                })?
            }
        };
        let held = made.as_ref().map(Rc::clone);
        // What the caches of colour spaces hold counts there.
        let bytes = made
            .as_ref()
            .map_or(0, |found| found.bytes(&run.caches.spaces))
            .saturating_add(key.0.bytes())
            .saturating_add(key.1.bytes());
        self.keep(bytes, |shelf, size| {
            let again = (pick.value.scope.clone(), held, size);
            let _before: Option<Again<Source, Space>> = shelf.spaces.insert(key, again);
        })?;
        Ok(made)
    }

    /// The colour `tinted` tells, read again on `run`: its values in its space read again; none
    /// where that cannot be.
    fn tint(
        &self,
        run: &mut Run<'_, '_>,
        tinted: &Rc<Part<Tinted>>,
    ) -> Result<Option<Rc<Tint>>, PdfError> {
        Ok(match tinted.value {
            Tinted::Picked(ref pick, ref values) => self.space(run, pick)?.map(|space| {
                Rc::new(Tint {
                    space,
                    values: values.clone(),
                })
            }),
            Tinted::Whole(ref tint) => Some(Rc::clone(tint)),
        })
    }
}

impl Clear for Kept {
    fn clear(&mut self) {
        *self = Self::default();
    }
}

impl Recalled {
    /// Keeps what it holds within the decoded limit and the caches beside what else the save's
    /// changes in `objects` hold, and `recent` within [`RECALLED`] bytes beside the last and, of
    /// those larger alone, the one read last: `recent` first, the latest first, then the caches of
    /// colour spaces, then what is kept of what uses hold; what a job uses stays. Counts it so.
    fn fit(&self, objects: Objects<'_>, recent: &mut Vec<Recent>) {
        let base = objects.holding().saturating_sub(self.counted.get());
        let room = objects
            .decoded_limit()
            .saturating_add(CACHES)
            .saturating_sub(base);
        let (mut total, mut older, mut large, mut last) = (0_u64, 0_u64, false, true);
        // The latest first, dropped in one pass.
        recent.reverse();
        recent.retain_mut(|found| {
            let used = found.used();
            let larger = found.bytes() > RECALLED;
            let alone = mem::take(&mut last) || larger;
            // One larger alone: the one read last, unless a job uses another.
            if larger && large && !used {
                return false;
            }
            let fits = |more: u64| {
                total.saturating_add(more) <= room
                    && (alone || older.saturating_add(more) <= RECALLED)
            };
            if !used && !fits(found.bytes()) {
                // Without its scope where that fits.
                if found.scope.is_none() || !fits(found.bytes.saturating_add(ENTRY)) {
                    return false;
                }
                found.scope = None;
            }
            large |= larger;
            let cost = found.bytes();
            total = total.saturating_add(cost);
            if !alone {
                older = older.saturating_add(cost);
            }
            true
        });
        recent.reverse();
        let mut kept = self.kept.try_borrow_mut().ok();
        let shelved =
            |held: &Option<RefMut<'_, Kept>>| held.as_ref().map_or(0, |found| found.bytes());
        if total
            .saturating_add(self.spaces.bytes())
            .saturating_add(shelved(&kept))
            > room
        {
            // What is kept of what uses hold first, as it holds what the caches do.
            if let Some(ref mut found) = kept {
                found.release();
            }
            self.spaces.release();
        }
        total = total
            .saturating_add(self.spaces.bytes())
            .saturating_add(shelved(&kept));
        drop(kept);
        self.counted.set(total);
        if let Some(bounds) = objects.bounds() {
            bounds.set_holding(base.saturating_add(total));
        }
    }

    /// The grey of a space, by `key`, the digest of what it depends on: kept, else as `made`
    /// gives it, kept within [`GREYS`] bytes (8.6).
    pub(super) fn greyed<F>(&self, key: [u8; 32], made: F) -> Result<Option<Object>, PdfError>
    where
        F: FnOnce() -> Result<Option<Object>, PdfError>,
    {
        if let Some(known) = self.greys.borrow().0.get(&key) {
            return Ok(known.clone());
        }
        let found = made()?;
        let bytes = found.as_ref().map_or(0, data::size).saturating_add(ENTRY);
        let mut greys = self.greys.borrow_mut();
        if greys.1.saturating_add(bytes) > GREYS {
            *greys = (BTreeMap::new(), 0);
        }
        if bytes <= GREYS {
            greys.1 = greys.1.saturating_add(bytes);
            let _before: Option<Option<Object>> = greys.0.insert(key, found.clone());
        }
        Ok(found)
    }

    /// The scope of the resources kept that object `old` holds `at` its place, given directly,
    /// its colour spaces read in `job` and counted as kept, not by `job` (7.8.3).
    pub(super) fn kept(
        &self,
        job: &Job<'_>,
        (old, at): (u32, At),
    ) -> Result<Option<Rc<Scope>>, PdfError> {
        let held = self.recent.try_borrow().ok().and_then(|recent| {
            recent
                .iter()
                .rev()
                .find(|found| found.source.held((old, at)))
                .map(|found| Rc::clone(&found.resources))
        });
        let Some(resources) = held.filter(|found| matches!(**found, Object::Dictionary(_))) else {
            return Ok(None);
        };
        let scope = self.scope(job, &resources)?;
        let _read: Option<&Resolved> = readable(data::listed(job, &scope, Category::ColorSpace))?;
        self.weigh(job);
        if let Ok(mut recent) = self.recent.try_borrow_mut() {
            self.fit(job.objects, &mut recent);
        }
        job.recount()?;
        Ok(Some(scope))
    }

    /// The resources of `source` in `objects` and `overlay`, read once while kept and shared,
    /// counted as what the save's changes hold (7.8.3).
    pub(super) fn resources(
        &self,
        objects: Objects<'_>,
        overlay: &Overlay,
        source: &Source,
    ) -> Result<Rc<Object>, PdfError> {
        if let Ok(mut recent) = self.recent.try_borrow_mut()
            && let Some(at) = recent.iter().rposition(|found| found.source.alike(source))
        {
            // Read last now.
            let found = recent.remove(at);
            let made = Rc::clone(&found.resources);
            recent.push(found);
            if at.saturating_add(1) < recent.len() {
                self.fit(objects, &mut recent);
            }
            return Ok(made);
        }
        let mut read = resourced(objects, overlay, source)?;
        // Holding no more than counted.
        data::compact(&mut read);
        let made = Rc::new(read);
        if let Ok(mut recent) = self.recent.try_borrow_mut() {
            recent.push(Recent {
                bytes: data::size(&made),
                resources: Rc::clone(&made),
                scope: None,
                source: source.clone(),
            });
            self.fit(objects, &mut recent);
        }
        Ok(made)
    }

    /// The scope of `resources` in `job`: for resources kept, the one kept, else read; for
    /// others, read anew (7.8.3).
    pub(super) fn scope(
        &self,
        job: &Job<'_>,
        resources: &Rc<Object>,
    ) -> Result<Rc<Scope>, PdfError> {
        let kept = |recent: &[Recent]| -> Option<usize> {
            recent
                .iter()
                .rposition(|found| Rc::ptr_eq(&found.resources, resources))
        };
        if let Ok(recent) = self.recent.try_borrow()
            && let Some(found) = kept(&recent).and_then(|at| recent.get(at))
            && let Some(ref known) = found.scope
        {
            return Ok(Rc::clone(&known.scope));
        }
        // Resources given directly read from those kept, which count them.
        let shared = !matches!(**resources, Object::Reference(_))
            && self
                .recent
                .try_borrow()
                .is_ok_and(|recent| kept(&recent).is_some());
        let made = if shared {
            Rc::new(Scope::new(data::sharing(Rc::clone(resources))))
        } else {
            Rc::new(scoped(job, resources)?)
        };
        if let Ok(mut recent) = self.recent.try_borrow_mut()
            && let Some(at) = kept(&recent)
            && let Some(found) = recent.get_mut(at)
        {
            // Counted as the job ends.
            let mut counted = [false; 8];
            if let Some(last) = counted.last_mut() {
                *last = shared;
            }
            found.scope = Some(Scoped {
                bytes: 0,
                chained: false,
                counted,
                scope: Rc::clone(&made),
            });
        }
        Ok(made)
    }

    /// What `task` gives with caches of colour spaces of its own, which read those kept first and
    /// that keep what it read as it ends (8.6).
    pub(super) fn spaced<T, F>(&self, task: F) -> Result<T, PdfError>
    where
        F: FnOnce(&mut Spaces) -> Result<T, PdfError>,
    {
        let mut spaces = Spaces::beside(&self.spaces);
        let made = task(&mut spaces);
        spaces.join();
        made
    }

    /// Counts what the scopes kept hold as `job` ends, which `job` no longer counts, and lets go
    /// of the fonts given directly that they read, which are read again.
    fn weigh(&self, job: &Job<'_>) {
        let Ok(mut recent) = self.recent.try_borrow_mut() else {
            return;
        };
        for found in recent.iter_mut() {
            let Some(ref mut kept) = found.scope else {
                continue;
            };
            if let Ok(mut fonts) = kept.scope.fonts.try_borrow_mut() {
                fonts.clear();
            }
            let scope = Rc::clone(&kept.scope);
            let parts = scope
                .categories
                .iter()
                .map(OnceCell::get)
                .chain(iter::once(Some(&scope.resources)));
            for (counted, part) in kept.counted.iter_mut().zip(parts) {
                // Each scope holding it counts it.
                if !*counted && let Some(read) = part {
                    if read.lent() {
                        job.lent.borrow_mut().hand_over(read.value());
                    }
                    *counted = true;
                    kept.bytes = kept.bytes.saturating_add(data::size(read.value()));
                }
            }
            if !kept.chained
                && let Some(ends) = scope.chained.get()
            {
                kept.chained = true;
                let bytes = size(ends.len()).saturating_mul(ENDED);
                kept.bytes = kept.bytes.saturating_add(bytes);
            }
        }
    }

    /// What `task` gives, run in a job of `objects` and `overlay` that reads through it, with a
    /// render's work, at most what the save's pool has left, taken from it as the job starts and
    /// what is left given back as it ends: what the job keeps counts as what the save's changes
    /// hold as it ends. `progress` may cancel.
    pub(super) fn within<T, F>(
        &self,
        (objects, overlay, progress): (Objects<'_>, &Arc<Overlay>, Option<&dyn Progress>),
        task: F,
    ) -> Result<T, PdfError>
    where
        F: FnOnce(&Job<'_>) -> Result<T, PdfError>,
    {
        let most = work(objects);
        let units = shade::pooled(objects).map_or(most, |left| left.min(most));
        shade::draw(objects, units);
        let made = working((objects, units), overlay, progress, |job| {
            let made = task(job);
            self.weigh(job);
            // A job sharing the work of the one around it gave its own back as it began sharing.
            if !job.sharing.get() {
                shade::give(objects, job.work.get().min(units));
            }
            made
        });
        if let Ok(mut recent) = self.recent.try_borrow_mut() {
            self.fit(objects, &mut recent);
        }
        made
    }
}

impl Default for Recalled {
    fn default() -> Self {
        Self {
            counted: Cell::new(0),
            greys: RefCell::default(),
            kept: RefCell::default(),
            recent: RefCell::default(),
            spaces: Rc::new(Spaces::keeping()),
        }
    }
}

impl Yield for Recalled {
    fn give_way(&self, job: &Job<'_>) {
        // What a job uses stays; what is kept of what uses hold first, as it holds what the
        // caches do.
        if let Ok(mut kept) = self.kept.try_borrow_mut() {
            kept.release();
        }
        self.spaces.release();
        if let Ok(mut recent) = self.recent.try_borrow_mut() {
            recent.retain_mut(|found| {
                if found
                    .scope
                    .as_ref()
                    .is_some_and(|known| Rc::strong_count(&known.scope) == 1)
                {
                    found.scope = None;
                }
                found.used()
            });
            self.fit(job.objects, &mut recent);
        }
    }
}

impl Recent {
    /// The bytes it holds, as far as counted.
    fn bytes(&self) -> u64 {
        let scoped = self.scope.as_ref().map_or(0, |found| found.bytes);
        self.bytes.saturating_add(ENTRY).saturating_add(scoped)
    }

    /// Whether a job uses it.
    fn used(&self) -> bool {
        // Its scope may share them.
        let shared = self
            .scope
            .as_ref()
            .is_some_and(|kept| kept.scope.resources.is(&self.resources));
        Rc::strong_count(&self.resources) > usize::from(shared).saturating_add(1)
            || self
                .scope
                .as_ref()
                .is_some_and(|kept| Rc::strong_count(&kept.scope) > 1)
    }
}

impl Kept {
    /// The bytes its entries hold.
    fn bytes(&self) -> u64 {
        let large = self.large.as_ref().map_or(0, |shelf| shelf.bytes);
        self.small.bytes.saturating_add(large)
    }

    /// Its entries.
    fn count(&self) -> usize {
        let large = self.large.as_deref().map_or(0, Shelf::count);
        self.small.count().saturating_add(large)
    }

    /// What `get` finds on its shelves.
    fn find<T, F>(&self, get: F) -> Option<T>
    where
        F: Fn(&Shelf) -> Option<T>,
    {
        get(&self.small).or_else(|| self.large.as_deref().and_then(get))
    }

    /// Lets go of the entries nothing else holds.
    fn release(&mut self) {
        self.small.release();
        if let Some(ref mut found) = self.large {
            found.release();
        }
    }

    /// Keeps what `other` keeps but it: a larger entry alone in place of the one before, the
    /// others in place of its own where they would pass [`RECALLED`] bytes; what is held elsewhere
    /// stays.
    fn take_in(&mut self, other: Self) {
        if let Some(found) = other.large {
            let larger = self.large.get_or_insert_default();
            larger.release();
            larger.take_in(*found);
        }
        if self.small.bytes.saturating_add(other.small.bytes) > RECALLED {
            self.small.release();
        }
        self.small.take_in(other.small);
    }
}

impl Shelf {
    /// Its entries.
    fn count(&self) -> usize {
        self.fonts.len().saturating_add(self.spaces.len())
    }

    /// Lets go of the entries nothing else holds.
    fn release(&mut self) {
        let mut freed = 0_u64;
        // Whether one of `bytes` that `holders` hold stays.
        let mut stays = |holders: Option<usize>, bytes: u64| {
            let held = holders.is_some_and(|count| count > 1);
            if !held {
                freed = freed.saturating_add(bytes);
            }
            held
        };
        self.fonts
            .retain(|_key, found| stays(found.1.as_ref().map(Rc::strong_count), found.2));
        self.spaces
            .retain(|_key, found| stays(found.1.as_ref().map(Rc::strong_count), found.2));
        self.bytes = self.bytes.saturating_sub(freed);
    }

    /// Keeps what `other` keeps but it.
    fn take_in(&mut self, other: Self) {
        for (key, found) in other.fonts {
            if !self.fonts.contains_key(&key) {
                self.bytes = self.bytes.saturating_add(found.2);
                let _none: Option<Again<Rc<Part<Typed>>, Font>> = self.fonts.insert(key, found);
            }
        }
        for (key, found) in other.spaces {
            if !self.spaces.contains_key(&key) {
                self.bytes = self.bytes.saturating_add(found.2);
                let _none: Option<Again<Source, Space>> = self.spaces.insert(key, found);
            }
        }
    }
}

impl Spot {
    /// The bytes it holds beside itself.
    fn bytes(&self) -> u64 {
        match *self {
            Self::Font(ref face) => PART.saturating_add(face.bytes()),
            Self::Is(..) | Self::None | Self::Own(..) | Self::Page(_) => 0,
        }
    }
}

impl Typeface {
    /// The bytes it holds beside itself.
    fn bytes(&self) -> u64 {
        match *self {
            Self::Named(ref name, ref spot) | Self::Stated(ref name, ref spot) => {
                size(name.len()).saturating_add(spot.bytes())
            }
            Self::Number(_) => 0,
        }
    }
}

impl Drop for Recall<'_> {
    fn drop(&mut self) {
        // Kept for the rewrites after.
        if let Ok(mut kept) = self.recalled.kept.try_borrow_mut() {
            kept.take_in(mem::take(&mut *self.kept.entries_mut()));
        }
    }
}

impl Drop for Saved {
    fn drop(&mut self) {
        // In turn, not nested: the stack is small on WebAssembly.
        let mut next = self.below.take();
        while let Some(found) = next {
            next = Rc::try_unwrap(found)
                .ok()
                .and_then(|mut owned| owned.below.take());
        }
    }
}

impl Saved {
    /// The bytes of the states saved of `top` not yet counted as held, and of their colours' parts:
    /// now counted.
    pub(super) fn count(top: Option<&Rc<Self>>) -> u64 {
        let (mut bytes, mut next) = (0_u64, top);
        while let Some(found) = next
            && !found.counted.replace(true)
        {
            bytes = bytes
                .saturating_add(STATE)
                .saturating_add(found.colours.count());
            next = found.below.as_ref();
        }
        bytes
    }

    /// The states saved in `top`.
    pub(super) fn depth(top: Option<&Rc<Self>>) -> usize {
        top.map_or(0, |found| found.depth)
    }

    /// The colours saved last on `top`, taken off.
    pub(super) fn pop(top: &mut Option<Rc<Self>>) -> Option<Chosen> {
        let found = top.take()?;
        top.clone_from(&found.below);
        Some(found.colours.clone())
    }

    /// Saves `colours` on `top`.
    pub(super) fn push(top: &mut Option<Rc<Self>>, colours: Chosen) {
        let depth = Self::depth(top.as_ref()).saturating_add(1);
        *top = Some(Rc::new(Self {
            below: top.take(),
            colours,
            counted: Cell::new(false),
            depth,
        }));
    }
}

impl Start {
    /// Whether content beginning in it, of no page, begins as in `other`, as far as told without
    /// reading it: in colours [`Chosen::alike`], under the same states saved (8.4.1, 8.4.2).
    pub(super) fn alike(&self, other: &Self) -> bool {
        self.page.is_none()
            && other.page.is_none()
            && shared(self.saved.as_ref(), other.saved.as_ref())
            && self.colours.alike(&other.colours)
            && (self.depth, self.fate, self.form, self.glyph, self.locked)
                == (
                    other.depth,
                    other.fate,
                    other.form,
                    other.glyph,
                    other.locked,
                )
    }

    /// As content begins (8.4.1).
    pub(super) const fn initial() -> Self {
        Self {
            colours: Chosen::initial(),
            depth: 0,
            fate: Fate::Rewritten,
            form: false,
            glyph: false,
            locked: false,
            page: None,
            saved: None,
        }
    }

    /// Writes to `out` what tells it as [`Self::alike`] does.
    pub(super) fn key(&self, out: &mut String) {
        let saved = self
            .saved
            .as_ref()
            .map_or(0, |found| Rc::as_ptr(found).addr());
        word(out, size(saved));
        let fate: u8 = match self.fate {
            Fate::Emptied => 0,
            Fate::Kept => 1,
            Fate::Rewritten => 2,
        };
        for value in [
            self.depth,
            fate,
            u8::from(self.form),
            u8::from(self.glyph),
            u8::from(self.locked),
        ] {
            word(out, u64::from(value));
        }
        self.colours.key(out);
    }
}

/// `source` as [`Kept`] tells it.
fn spot(source: &Source) -> Spot {
    match *source {
        Source::Font(ref face) => Spot::Font(Box::new(typeface(&face.0.value))),
        Source::Is(id) => Spot::Is(id.number, id.generation),
        Source::None => Spot::None,
        Source::Own(id) => Spot::Own(id.number, id.generation),
        Source::Page(_, ref inherited) => Spot::Page(Rc::as_ptr(inherited)),
    }
}

/// What `held` tells of `heavy`, else `made` of it, noted: past the policy's objects
/// [`crate::ErrorCode::LimitExceeded`]. Those let go are dropped as more are noted.
fn told<T, U, F>(
    objects: Objects<'_>,
    held: &mut Told<T, U>,
    heavy: &Rc<T>,
    made: F,
) -> Result<Rc<Part<U>>, PdfError>
where
    F: FnOnce() -> Rc<Part<U>>,
{
    let key = Rc::as_ptr(heavy);
    // Weakly held, none else is where it is.
    if let Some(found) = held.get(&key) {
        return Ok(Rc::clone(&found.1));
    }
    if held.len() >= SWEPT && held.len().is_power_of_two() {
        held.retain(|_key, entry| entry.0.strong_count() > 0);
    }
    counted(objects, held.len())?;
    let light = made();
    let _before: Option<(Weak<T>, Rc<Part<U>>)> =
        held.insert(key, (Rc::downgrade(heavy), Rc::clone(&light)));
    Ok(light)
}

/// `typed` as [`Kept`] tells it.
fn typeface(typed: &Typed) -> Typeface {
    match *typed {
        Typed::Named(ref name, ref source) => Typeface::Named(name.clone(), spot(source)),
        Typed::Number(number) => Typeface::Number(number),
        Typed::Stated(ref name, ref source) => Typeface::Stated(name.clone(), spot(source)),
    }
}
