//! Content streams turned grey: each colour operator replaced by `g` or `G` of the grey of the
//! colour the renderer sets, the rest copied as it is but for what the renderer does not keep
//! (ISO 32000-2:2020, 7.8.2, 8.6.8).

use alloc::collections::BTreeMap;
use alloc::rc::{Rc, Weak};
use alloc::sync::Arc;
use core::cell::{Cell, OnceCell, RefCell, RefMut};
use core::ops::ControlFlow;
use core::{iter, mem};

use crate::PdfError;
use crate::crypto::sha2::sha256;
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::progress::Progress;
use crate::pull::Pull;
use crate::render::allocate;
use crate::render::colour::{self, Intent, Space, Spaces};
use crate::render::data::{self, Category, Resolved, Scope};
use crate::render::fixed::Fixed;
use crate::render::geometry::{Area, Matrix};
use crate::render::interpret::content::{self, Ending, Joined, Operations, Track};
use crate::render::interpret::state::{self, Fill, Patterned, Selected, State, Tint};
use crate::render::interpret::{self, Run, name_operand, paint, takes};
use crate::render::job::{self, Job};
use crate::render::lent::{Clear, Yield, Yielding};
use crate::render::optimize::counted;
use crate::render::optimize::gray::picture::{self, Inline};
use crate::render::optimize::gray::shade;
use crate::render::optimize::gray::{
    At, DEFAULTS, Noted, STATE, Source, chain_end, decimal, defaulted, grey, head, rank, readable,
    resourced, run_with, scoped, word,
};
use crate::render::optimize::resample::{Coding, Packed, SPOOL};
use crate::render::optimize::walk::{
    Begun, GLYPH_WORK, Inheritance, LONGEST, begins, procedural, stated, work, working,
};
use crate::render::text::{self, Font};
use crate::store::{CACHES, Objects};
use crate::stream::{self, as_stored, staged};
use crate::syntax::{is_regular, is_white_space, write_name};
use crate::writer::{Body, CHUNK, Make, Rewrite, external, since, size};

/// The bytes read and not let go past which the oldest are, given or not: an operation of
/// [`LONGEST`] bytes and what the reader reads ahead of it.
const HELD: usize = 0x1_0400;

/// The bytes of the window kept before what was given is let go.
const KEPT: usize = 0x1_0000;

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

/// What sets the colours a content stream begins with that is still to come (8.6.5.6).
#[derive(Clone, Copy, Eq, PartialEq)]
enum Opening {
    /// Its caller, which they are converted as before its first operation, unwritten.
    Caller,
    /// Nothing.
    Done,
    /// What is written before its first operation but `d0` or `d1`.
    Written,
}

/// What turning a content stream grey gives.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Outcome {
    /// None of its data decodes: it stays as stored.
    Broken,
    /// Other content.
    Changed,
    /// The same content.
    Same,
}

/// Of the colours, the fill's then the stroke's, those the stream set itself as they are, and
/// those of the states it saved, the last last; those it begins with are its caller's (8.4.2).
#[derive(Default)]
struct Own {
    /// The greys an intent changes are written only before what paints with them, as in a page's
    /// only stream, which no other continues (7.8.2, 8.6.5.8).
    lazy: bool,
    /// Now.
    now: [bool; 2],
    /// Of the states saved.
    saved: Vec<[bool; 2]>,
    /// Those last written, where an intent since changed their grey.
    written: Option<[Fill; 2]>,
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

/// How inline images may be coded: deflated, the JPEG quality asked, and the rendering intent the
/// resources turn their named spaces grey with, where they do.
type Codings = (bool, Option<u8>, Option<Intent>);

/// Where what is written goes.
type Out<'out> = &'out mut dyn FnMut(&[u8]) -> Result<(), PdfError>;

/// Glyph procedures by number: whether each begins with `d1`, once read (9.6.4).
pub(super) type Glyphs = BTreeMap<u32, bool>;

/// What replaces an operation.
enum Replaced {
    /// It, between these.
    Around(Vec<u8>, Vec<u8>),
    /// An inline image grey.
    Image(Box<Inline>),
    /// This content.
    Text(Vec<u8>),
}

/// A content stream turned grey, the same bytes each time.
pub(super) struct Recoloured<'run> {
    /// How its data is coded.
    coding: Coding,
    /// How it is drawn.
    context: Context,
    /// The data as stored.
    data: Data,
    /// Inline images may be deflated (7.4.4).
    deflates: bool,
    /// The filters undone.
    filters: Vec<(Vec<u8>, Object)>,
    /// The source's objects.
    objects: Objects<'run>,
    /// The changes.
    overlay: Arc<Overlay>,
    /// Told of progress, and may cancel.
    progress: Option<&'run dyn Progress>,
}

/// A content stream rewritten grey: what lasts as long as it.
struct Rewriting<'rewrite, 'job, 'out> {
    /// How its inline images may be coded.
    codings: Codings,
    /// Where the operation read last begins.
    from: u64,
    /// It is a Type 3 glyph's, which begins with `d0` or `d1` (9.6.4).
    glyph: bool,
    /// What was read of Type 3 glyphs.
    glyphs: Glyphs,
    /// Where it goes.
    greys: &'rewrite Greys<'out>,
    /// What sets the colours it begins with that is still to come.
    opening: Opening,
    /// The operation read sets the colours content begins with before it.
    opens: bool,
    /// The place among the operations of the one read next.
    ordinal: usize,
    /// What that gives.
    outcome: Outcome,
    /// The colours its own operations set.
    own: Own,
    /// It is a page's, which an operation passed over changes where it lies in it.
    page: bool,
    /// How the resources are named again.
    renames: &'rewrite [Renaming],
    /// The saved states.
    saved: &'rewrite mut Stack<'job>,
    /// Where the stream's data begins and ends and the next begins.
    span: &'rewrite dyn Fn() -> [u64; 3],
    /// What was read.
    window: &'rewrite RefCell<Window>,
}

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

/// What is written, a grey set held back with the white space after it until what follows tells
/// whether it is set again at once, and so dropped (8.6.8).
struct Greys<'out> {
    /// The grey held, stroking where so, and one white-space byte after it where any.
    held: RefCell<Option<(bool, Vec<u8>)>>,
    /// What is written next sets a grey, stroking where so.
    next: Cell<Option<bool>>,
    /// Where it goes.
    out: RefCell<Out<'out>>,
}

/// A [`Tee`] shared, so that its data can be read on past the operations.
struct Shared<'run, 'doc, 'data>(Rc<RefCell<Tee<'run, 'doc, 'data>>>);

/// The states a rewrite saved, over those saved before it, which uses hold (8.4.2).
struct Stack<'job> {
    /// Those it saved, the last last.
    own: Vec<Colours>,
    /// What reads again those before.
    recall: Recall<'job>,
    /// Those before.
    under: Option<Rc<Saved>>,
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

/// A stream's data read on, kept from where it was last given.
struct Tee<'run, 'doc, 'data> {
    /// The data.
    data: Box<dyn Pull + 'data>,
    /// Counts what is held whole.
    job: &'run Job<'doc>,
    /// What was read.
    window: Rc<RefCell<Window>>,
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

/// Bytes read and not yet given or let go.
#[derive(Default)]
struct Window {
    /// The bytes.
    bytes: Vec<u8>,
    /// The offset of the first byte neither given nor passed; where before `start`, those
    /// between were let go unread.
    given: u64,
    /// The last byte given is a regular character, which one written next would join (7.2.3).
    joined: bool,
    /// Counts the room of `bytes` held whole, till it shrinks again.
    lent: Option<Rc<()>>,
    /// The offset of the first of `bytes`.
    start: u64,
    /// Every byte read is held: an inline image's.
    whole: bool,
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

impl Own {
    /// The grey, as written, of the colour `state` strokes with where `stroking`, else fills
    /// with; none for no colour (8.6.8).
    fn painted(&self, state: &State, stroking: bool) -> Option<String> {
        let [fill, stroke] = match self.written {
            Some([ref fill, ref stroke]) => [fill, stroke],
            None => [&state.fill, &state.stroke],
        };
        solid(if stroking { stroke } else { fill })
    }

    /// A colour operator of `state` set the stroke's colour where `stroking`, else the fill's.
    fn set(&mut self, state: &State, stroking: bool) {
        let now = if stroking { &state.stroke } else { &state.fill };
        if let Some(slot) = self
            .written
            .as_mut()
            .and_then(|written| written.get_mut(usize::from(stroking)))
        {
            slot.clone_from(now);
        }
    }

    /// What sets the colours of `run` whose grey differs from that written; none where none
    /// (8.6.8).
    fn unwritten(&mut self, run: &Run<'_, '_>) -> Result<Option<Vec<u8>>, PdfError> {
        self.written
            .take()
            .map_or(Ok(None), |written| regreyed(run, &written))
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

impl Stack<'_> {
    /// The states saved.
    fn depth(&self) -> usize {
        self.own
            .len()
            .saturating_add(Saved::depth(self.under.as_ref()))
    }

    /// The colours saved last, taken off, read again on `run` where saved before the rewrite.
    fn pop(&mut self, run: &mut Run<'_, '_>) -> Result<Option<Colours>, PdfError> {
        if let Some(found) = self.own.pop() {
            return Ok(Some(found));
        }
        match Saved::pop(&mut self.under) {
            Some(chosen) => self.recall.colours(run, &chosen).map(Some),
            None => Ok(None),
        }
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

impl Make for Recoloured<'_> {
    fn write(&self, out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>) -> Result<(), PdfError> {
        if self.coding == Coding::Plain {
            return self.emit(out).map(|_outcome| ());
        }
        let mut packed = Packed::thorough(self.coding, out);
        let _outcome: Outcome = self.emit(&mut |bytes| packed.write(bytes))?;
        packed.finish()
    }
}

impl content::Walker for Rewriting<'_, '_, '_> {
    fn operation(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut Operations<'_>,
        (name, operands): (&[u8], &[Object]),
    ) -> Result<ControlFlow<()>, PdfError> {
        // After `d1`, which takes a glyph's colours away, its caller sets them (9.6.4).
        if self.glyph && name == b"d1" && operands.len() >= 6 {
            run.locked_color = true;
        }
        let ordinal = self.ordinal;
        let given = (
            name,
            operands,
            self.from,
            [ordinal, ordinal | SHOWN].map(|at| renamed(self.renames, at)),
        );
        self.ordinal = ordinal.saturating_add(1);
        let greys = self.greys;
        let reading = (&mut *operations, self.window, greys);
        let state = (
            &mut *self.saved,
            &mut self.glyphs,
            &mut self.own,
            self.codings,
            mem::take(&mut self.opens),
        );
        let mut put = |bytes: &[u8]| greys.put(bytes);
        if operate(run, state, reading, given, self.span, &mut put)? {
            self.outcome = Outcome::Changed;
        }
        let [_, ended, _] = (self.span)();
        Ok(if operations.input().position() >= ended {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    }

    fn read(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut Operations<'_>,
        read: content::Read,
    ) -> Result<ControlFlow<()>, PdfError> {
        let job = run.job;
        let Some(next) = job.tolerate(read, "7.8.2", content::UNREAD)? else {
            let [start, end, _] = (self.span)();
            let (at, to) = (operations.begun(), operations.input().position());
            let greys = self.greys;
            self.window
                .borrow_mut()
                .pass((at, to), [start, end], &mut |bytes| greys.put(bytes))?;
            // Left out where it lies in the page's stream.
            if self.page && at < end && start < to {
                self.outcome = Outcome::Changed;
            }
            return Ok(if to >= end {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            });
        };
        let Some(name) = next else {
            return Ok(ControlFlow::Break(()));
        };
        if self.opening == Opening::Caller {
            self.opening = Opening::Done;
            let _set: Option<Option<Vec<u8>>> =
                job.tolerate(opening(run), "8.6.5.6", content::UNRUN)?;
        }
        self.from = begins(operations, name.bytes());
        let [_, ending, _] = (self.span)();
        if self.from >= ending {
            return Ok(ControlFlow::Break(()));
        }
        // A glyph's colours are set after `d0` or `d1` (9.6.4).
        let metrics = self.glyph && matches!(name.bytes(), b"d0" | b"d1");
        self.opens = !metrics && self.opening == Opening::Written;
        if self.opens {
            self.opening = Opening::Done;
        }
        Ok(ControlFlow::Continue(()))
    }
}

impl Recoloured<'_> {
    /// Writes it to `out`; what that gives.
    fn emit(
        &self,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<Outcome, PdfError> {
        let start = &self.context.start;
        if start.page.is_some() && start.fate != Fate::Rewritten {
            return Ok(if start.fate == Fate::Kept {
                Outcome::Same
            } else {
                Outcome::Changed
            });
        }
        let recalled = &self.context.recalled;
        let given = (self.objects, &self.overlay, self.progress);
        recalled.within(given, |job| {
            let scope = recalled.scope(job, &self.context.resources)?;
            recalled.spaced(|spaces| {
                run_with(job, scope, spaces, |run| {
                    let mut saved = Stack {
                        own: Vec::new(),
                        recall: Recall::new(
                            job,
                            &self.overlay,
                            (&self.context.recalled, self.context.font),
                        ),
                        under: start.saved.clone(),
                    };
                    saved
                        .recall
                        .colours(run, &start.colours)?
                        .onto(&mut run.state);
                    (run.depth, run.locked_color) = (start.depth, start.locked);
                    let codings = (self.deflates, self.context.quality, self.context.named);
                    let renames = &*self.context.renames;
                    if let Some(begun) = start.page.as_ref() {
                        return joined(run, (&mut saved, begun), out, (codings, renames));
                    }
                    let Some(opened) = readable(self.open(job))? else {
                        return Ok(Outcome::Broken);
                    };
                    rewrite(
                        run,
                        (&mut saved, start.form, start.glyph),
                        opened,
                        out,
                        (codings, renames),
                    )
                })
            })
        })
    }

    /// Its data, decoded.
    fn open<'job>(&self, job: &Job<'job>) -> Result<Box<dyn Pull + 'job>, PdfError> {
        let objects = job.objects;
        let stored = as_stored(objects, &self.data)?;
        Ok(staged(objects, &job.overlay, stored, self.filters.clone())?.0)
    }
}

impl Pull for Shared<'_, '_, '_> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        self.0.borrow_mut().pull(buf)
    }
}

impl Pull for Tee<'_, '_, '_> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let count = self.data.pull(buf)?;
        self.window
            .borrow_mut()
            .take(self.job, buf.get(..count).unwrap_or_default())?;
        Ok(count)
    }
}

impl<'out> Greys<'out> {
    /// Writes what is held.
    fn flush(&self) -> Result<(), PdfError> {
        match self.held.borrow_mut().take() {
            Some((_, kept)) => (*self.out.borrow_mut())(&kept),
            None => Ok(()),
        }
    }

    /// Writing to `out`.
    fn new(out: Out<'out>) -> Self {
        Self {
            held: RefCell::new(None),
            next: Cell::new(None),
            out: RefCell::new(out),
        }
    }

    /// Writes `bytes`, a grey set where [`Self::next`] tells.
    fn put(&self, bytes: &[u8]) -> Result<(), PdfError> {
        let grey = self.next.take();
        let mut held = self.held.borrow_mut();
        if grey.is_none()
            && bytes.iter().copied().all(is_white_space)
            && let Some(&mut (_, ref mut kept)) = held.as_mut()
        {
            // One parts it as well as more (7.2.3).
            if !kept.last().copied().is_some_and(is_white_space) {
                kept.extend(bytes.first());
            }
            return Ok(());
        }
        let mut out = self.out.borrow_mut();
        match held.take() {
            Some((stroking, _)) if grey == Some(stroking) => {}
            Some((_, kept)) => (*out)(&kept)?,
            None => {}
        }
        match grey {
            Some(stroking) => *held = Some((stroking, bytes.to_vec())),
            None => (*out)(bytes)?,
        }
        Ok(())
    }
}

impl Window {
    /// Whether no byte was read.
    const fn empty(&self) -> bool {
        self.start == 0 && self.bytes.is_empty()
    }

    /// Gives the bytes not given up to offset `to` that lie in `span` to `out`, or where some
    /// before them were let go unread a line end for them, and lets them go.
    fn give(
        &mut self,
        to: u64,
        span: [u64; 2],
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        let [first, end] = span;
        let (low, high) = (self.given.max(first), to.min(end).min(self.read()));
        if low < high {
            if self.given < self.start {
                // White space and comments, the renderer passes over (7.2.3, 7.2.4).
                out(b"\n")?;
                self.joined = false;
            } else {
                let bytes = self
                    .bytes
                    .get(self.place(low)..self.place(high))
                    .unwrap_or_default();
                out(bytes)?;
                self.joined = bytes.last().copied().is_some_and(is_regular);
            }
        }
        self.skip(to);
        Ok(())
    }

    /// Writes white space to `out` where what is written next would join the last byte given
    /// (7.2.3).
    fn part(&mut self, out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>) -> Result<(), PdfError> {
        if mem::take(&mut self.joined) {
            out(b" ")?;
        }
        Ok(())
    }

    /// Leaves out the operation from offset `at` up to `to`, which the renderer passes over as
    /// malformed, giving what is before it in `span` (7.8.2).
    fn pass(
        &mut self,
        (at, to): (u64, u64),
        span: [u64; 2],
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        self.give(at, span, out)?;
        // What follows its operator is no regular character, which joins nothing.
        self.skip(to);
        Ok(())
    }

    /// Where in `bytes` offset `at` is.
    fn place(&self, at: u64) -> usize {
        usize::try_from(at.saturating_sub(self.start))
            .unwrap_or(usize::MAX)
            .min(self.bytes.len())
    }

    /// The offset after the last byte read.
    fn read(&self) -> u64 {
        self.start.saturating_add(size(self.bytes.len()))
    }

    /// Writes with `write` to `out` what replaces an operation; what is written next joins it
    /// where it ends in a regular character (7.2.3).
    fn replace<F>(
        &mut self,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
        write: F,
    ) -> Result<(), PdfError>
    where
        F: FnOnce(&mut dyn FnMut(&[u8]) -> Result<(), PdfError>) -> Result<(), PdfError>,
    {
        let mut last = None;
        let written = write(&mut |bytes: &[u8]| {
            if let Some(&byte) = bytes.last() {
                last = Some(byte);
            }
            out(bytes)
        });
        if let Some(byte) = last {
            self.joined = is_regular(byte);
        }
        written
    }

    /// Lets the bytes up to offset `to` go, not given.
    fn skip(&mut self, to: u64) {
        self.given = self.given.max(to.min(self.read()));
        let end = self.place(self.given);
        if end >= KEPT {
            drop(self.bytes.drain(..end));
            self.start = self.start.saturating_add(size(end));
        }
    }

    /// Takes in `fresh`, held whole and counted in `job` while [`Self::whole`], else the oldest
    /// let go past [`HELD`] bytes.
    fn take(&mut self, job: &Job<'_>, fresh: &[u8]) -> Result<(), PdfError> {
        let length = self.bytes.len().saturating_add(fresh.len());
        if self.whole {
            job.reserve(size(length))?;
            let room = self.bytes.capacity();
            if length > room {
                // Counted, beside as much again the image's reader holds of it.
                let most = usize::try_from(job.objects.decoded_limit()).unwrap_or(usize::MAX);
                let grown = room.saturating_add(room >> 1).min(most).max(length);
                job.fits(size(grown).saturating_mul(2))?;
                let token = Rc::new(());
                job.lend(&token, size(grown))?;
                let extra = grown.saturating_sub(self.bytes.len());
                allocate::reserve(&mut self.bytes, extra, job.objects.operation())?;
                self.lent = Some(token);
            }
        }
        self.bytes.extend_from_slice(fresh);
        if !self.whole {
            if length > HELD.saturating_mul(2) {
                let cut = length.saturating_sub(HELD);
                drop(self.bytes.drain(..cut));
                self.start = self.start.saturating_add(size(cut));
            }
            if self.lent.take().is_some() {
                self.bytes.shrink_to(HELD.saturating_mul(2));
            }
        }
        Ok(())
    }
}

/// Writes the operation `name` of `operands` to `out` anew, as the renderer keeps it: no
/// comment, and of its operands those it keeps (7.2.4, 7.8.2).
fn anew(
    operands: &[Object],
    name: &[u8],
    out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
) -> Result<(), PdfError> {
    let mut text = String::new();
    for operand in operands {
        operand.syntax(&mut text);
        text.push(' ');
    }
    if !text.is_empty() {
        out(text.as_bytes())?;
    }
    out(name)
}

/// What replaces the colour operator `name` the stream runs, as `replaced`, stroking where
/// `stroking`, the grey it painted with `before`: nothing for a grey written that the stream set
/// and still paints with, which `own` tells and is told of (8.4.2, 8.6.8).
fn again(
    run: &Run<'_, '_>,
    (own, stroking): (&mut Own, bool),
    (name, before): (&[u8], Option<String>),
    replaced: Option<Replaced>,
) -> Option<Replaced> {
    let written = matches!(replaced, Some(Replaced::Text(ref text)) if !text.is_empty());
    // As it is, it sets the grey.
    let kept = replaced.is_none() && !run.locked_color && matches!(name, b"g" | b"G");
    let Some(slot) = own.now.get_mut(usize::from(stroking)) else {
        return replaced;
    };
    let set = mem::replace(slot, *slot || written || kept);
    let now = if stroking {
        &run.state.stroke
    } else {
        &run.state.fill
    };
    if set && written && before.is_some() && before == solid(now) {
        return Some(Replaced::Text(Vec::new()));
    }
    replaced
}

/// What `work` makes on `run` from a state anew, with the resources of `scope` and colour not
/// locked; `run` is as before after (8.4.1).
fn aside<T, F>(run: &mut Run<'_, '_>, scope: Rc<Scope>, work: F) -> Result<T, PdfError>
where
    F: FnOnce(&mut Run<'_, '_>) -> Result<T, PdfError>,
{
    let fresh = State::new(Matrix::identity(), Area::default());
    let state = mem::replace(&mut run.state, fresh);
    let caller = mem::replace(&mut run.scope, scope);
    let locked = mem::replace(&mut run.locked_color, false);
    let made = work(run);
    (run.state, run.scope, run.locked_color) = (state, caller, locked);
    made
}

/// Whether `one` and `other` are the same object, or both none.
pub(super) fn shared<T>(one: Option<&Rc<T>>, other: Option<&Rc<T>>) -> bool
where
    T: ?Sized,
{
    match (one, other) {
        (Some(left), Some(right)) => Rc::ptr_eq(left, right),
        (None, None) => true,
        (Some(_), None) | (None, Some(_)) => false,
    }
}

/// The content stream `entries` and `data` of `run` and `overlay` drawn in `context`, grey,
/// `changed` its entries grey; none where neither changes. Deflated where smaller, from PDF 1.2,
/// else coded with LZW where smaller (7.4.4).
pub(super) fn change<'run>(
    run: &Rewrite<'run>,
    overlay: &Arc<Overlay>,
    (entries, changed): (&Dictionary, Option<Dictionary>),
    data: &Data,
    context: Context,
) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
    let keep = |found: Option<Dictionary>| Ok(found.map(|made| (made, Body::Kept(data.clone()))));
    // FlateDecode is PDF 1.2 (7.4.4).
    let allowed = since(run.version, 2);
    let given = (run.objects, run.progress, allowed);
    let Some(mut made) = made(given, overlay, (entries, data), context)? else {
        return keep(changed);
    };
    let coding = if allowed { Coding::Flate } else { Coding::Lzw };
    let objects = run.objects;
    let room = usize::try_from(objects.decoded_limit()).map_or(SPOOL, |limit| limit.min(SPOOL));
    let (mut plain, mut coded) = (0_u64, 0_u64);
    // Both held while they fit `room` together, the plain let go first.
    let bare = RefCell::new(Some(Vec::new()));
    let held = RefCell::new(Some(Vec::new()));
    let filled = |found: &RefCell<Option<Vec<u8>>>| found.borrow().as_ref().map_or(0, Vec::len);
    let fits = |more: usize| more <= room && objects.fits_room(size(more)).is_ok();
    let mut counted = |bytes: &[u8]| {
        coded = coded.saturating_add(size(bytes.len()));
        let more = filled(&held).saturating_add(bytes.len());
        if !fits(more.saturating_add(filled(&bare))) {
            *bare.borrow_mut() = None;
        }
        let mut kept = held.borrow_mut();
        *kept = kept.take().filter(|_| fits(more)).map(|mut found| {
            found.extend_from_slice(bytes);
            found
        });
        Ok(())
    };
    let mut packed = Packed::thorough(coding, &mut counted);
    let measured = made.emit(&mut |bytes| {
        plain = plain.saturating_add(size(bytes.len()));
        let more = filled(&bare).saturating_add(bytes.len());
        let mut kept = bare.borrow_mut();
        *kept = kept
            .take()
            .filter(|_| fits(more.saturating_add(filled(&held))))
            .map(|mut found| {
                found.extend_from_slice(bytes);
                found
            });
        drop(kept);
        packed.write(bytes)
    });
    if readable(measured)?.is_none_or(|outcome| outcome != Outcome::Changed) {
        return keep(changed);
    }
    packed.finish()?;
    drop(packed);
    if coded.saturating_add(coding.beside(0, (1, 8))) < plain {
        made.coding = coding;
    }
    let own = changed.unwrap_or_else(|| entries.clone());
    let mut written: Dictionary = own
        .into_iter()
        .filter(|pair| !matches!(pair.0.as_slice(), b"DL" | b"DecodeParms" | b"Filter"))
        .collect();
    if let Some(name) = made.coding.filter() {
        written.push((b"Filter".to_vec(), Object::Name(name.to_vec())));
    }
    let (kept, length) = if made.coding == Coding::Plain {
        (bare.into_inner(), plain)
    } else {
        (held.into_inner(), coded)
    };
    let body = kept.map_or_else(
        || Body::Made(length, Box::new(made)),
        |bytes| Body::Kept(Data::Bytes(Arc::from(bytes))),
    );
    Ok(Some((written, body)))
}

/// The digest of what the content stream `entries` and `data` of `objects` and `overlay`
/// drawn in `context` becomes grey: of its data as stored where it stays; failing where
/// references it meets never end (7.3.10). `progress` may cancel.
pub(super) fn digest(
    (objects, progress): (Objects<'_>, Option<&dyn Progress>),
    overlay: &Arc<Overlay>,
    (entries, data): (&Dictionary, &Data),
    context: Context,
) -> Result<[u8; 32], PdfError> {
    // Inline images plain, alike where deflated ones are.
    let Some(made) = made(
        (objects, progress, false),
        overlay,
        (entries, data),
        context,
    )?
    else {
        return Ok([0; 32]);
    };
    // Each block's digest chained, so that little is held.
    let (mut chained, mut block) = ([0_u8; 32], Vec::new());
    let fold = |gathered: &mut Vec<u8>, state: &mut [u8; 32]| {
        let mut joined = state.to_vec();
        joined.extend_from_slice(&sha256(gathered));
        *state = sha256(&joined);
        gathered.clear();
    };
    let emitted = made.emit(&mut |bytes| {
        block.extend_from_slice(bytes);
        if block.len() >= CHUNK {
            fold(&mut block, &mut chained);
        }
        Ok(())
    });
    let outcome = match emitted {
        Err(error) if error.is_unended() => return Err(error),
        other => readable(other)?,
    };
    match outcome {
        None | Some(Outcome::Broken) => return Ok([0; 32]),
        // Alike wherever it stays.
        Some(Outcome::Same) => return Ok([0xFF; 32]),
        Some(Outcome::Changed) => {}
    }
    fold(&mut block, &mut chained);
    Ok(chained)
}

/// The content stream `entries` and `data` of `objects` and `overlay` drawn in `context`, to
/// be turned grey, its inline images deflated where `deflates`; none where its data is external
/// or its filters cannot be read, and so stays (7.3.8.2). `progress` may cancel.
fn made<'run>(
    (objects, progress, deflates): (Objects<'run>, Option<&'run dyn Progress>, bool),
    overlay: &Arc<Overlay>,
    (entries, data): (&Dictionary, &Data),
    context: Context,
) -> Result<Option<Recoloured<'run>>, PdfError> {
    if external(objects, overlay, entries)? {
        return Ok(None);
    }
    let Some(filters) = readable(stream::filters(objects, overlay, entries))? else {
        return Ok(None);
    };
    Ok(Some(Recoloured {
        coding: Coding::Plain,
        context,
        data: data.clone(),
        deflates,
        filters,
        objects,
        overlay: Arc::clone(overlay),
        progress,
    }))
}

/// A colour operator `name` of `operands` run; what replaces it: `g` or `G` of the grey of the
/// colour set, for an uncoloured pattern its grey and name, or in a space that paints nothing,
/// which turns one of one component, one operand; nothing for `sc`, `SC`, `scn` or `SCN`
/// that the renderer refuses, whose operands a grey space might take; none where it stays
/// (8.6.6.4, 8.6.8, 8.7.3.3).
pub(super) fn colour(
    run: &mut Run<'_, '_>,
    name: &[u8],
    operands: &[Object],
) -> Result<Option<Vec<u8>>, PdfError> {
    // Ignored where colour may not be given (8.7.3.3, 9.6.4).
    if run.locked_color {
        return Ok(None);
    }
    let set = paint::color(run, name, operands);
    if matches!(name, b"sc" | b"SC" | b"scn" | b"SCN") {
        let message = "an operator or its objects are malformed";
        if run.job.tolerate(set, "8.6.8", message)?.is_none() {
            return Ok(Some(Vec::new()));
        }
    } else {
        set?;
    }
    // `g` stays unless a default space maps it (8.6.5.6).
    if matches!(name, b"g" | b"G")
        && data::named(run.job, &run.scope, Category::ColorSpace, b"DefaultGray")?.is_none()
    {
        return Ok(None);
    }
    let stroking = side(name).unwrap_or_default();
    let state: &State = &run.state;
    let (fill, selected) = if stroking {
        (&state.stroke, &state.stroke_space)
    } else {
        (&state.fill, &state.fill_space)
    };
    let setting = if stroking { "G" } else { "g" };
    if matches!(*selected, Selected::Pattern(_)) && matches!(name, b"cs" | b"CS") {
        return Ok(None);
    }
    Ok(match *fill {
        Fill::Solid(found) => Some(format!("{} {setting}", decimal(grey(found))).into_bytes()),
        Fill::Pattern(ref found) => {
            let key = operands.last().and_then(data::name);
            match (found.color, key, operands.len() > 1) {
                (Some(tint), Some(pattern), true) => {
                    let mut text = decimal(grey(tint));
                    text.push(' ');
                    write_name(&mut text, pattern);
                    text.push(' ');
                    text.push_str(if stroking { "SCN" } else { "scn" });
                    Some(text.into_bytes())
                }
                _ => None,
            }
        }
        Fill::None
            if matches!(*selected, Selected::Space(_))
                && matches!(name, b"sc" | b"SC" | b"scn" | b"SCN") =>
        {
            let mut text = b"0 ".to_vec();
            text.extend_from_slice(name);
            Some(text)
        }
        Fill::None => None,
    })
}

/// `Do` of `operands`, written with `written`, a state saved where `room`: for a form whose
/// resources give the colours still initial another grey, what sets that grey for it alone: `q`,
/// the `g` or `G` of each, the operation and `Q`; none where none does (8.6.5.6, 8.10.1).
pub(super) fn form(
    run: &mut Run<'_, '_>,
    (operands, written): (&[Object], &[Object]),
    room: bool,
) -> Result<Option<Vec<u8>>, PdfError> {
    let job = run.job;
    let initial = [&run.state.fill_space, &run.state.stroke_space]
        .map(|space| matches!(*space, Selected::Initial));
    if !room || initial == [false; 2] {
        return Ok(None);
    }
    let key = name_operand(job, operands, 0)?;
    let Some(found) = data::named(job, &run.scope, Category::XObject, key)? else {
        return Ok(None);
    };
    let kind = data::entry(job, found.value(), b"Subtype")?;
    let resources = data::entry(job, found.value(), b"Resources")?;
    if data::name(kind.value()) != Some(b"Form".as_slice())
        || matches!(*resources.value(), Object::Null)
        || resources.same(&run.scope.resources)
    {
        return Ok(None);
    }
    // Converted as the form begins, which changes only those initial.
    let caller = (run.state.clone(), Rc::clone(&run.scope));
    run.scope = Rc::new(Scope::new(resources));
    let set = opening(run);
    (run.state, run.scope) = caller;
    let Some(text) = set? else {
        return Ok(None);
    };
    let mut made = b"q\n".to_vec();
    made.extend_from_slice(&text);
    anew(written, b"Do", &mut |bytes| {
        made.extend_from_slice(bytes);
        Ok(())
    })?;
    made.extend_from_slice(b"\nQ");
    Ok(Some(made))
}

/// `gs` or `ri` of `operands` run as far as colour needs: the rendering intent it sets, which
/// converts the colours again (8.4.5, 8.6.5.8); what follows it: the `g`, `G`, `scn` or `SCN`
/// of each colour whose grey that changes, none where none; and the colours before.
pub(super) fn intent(
    run: &mut Run<'_, '_>,
    name: &[u8],
    operands: &[Object],
) -> Result<(Option<Vec<u8>>, [Fill; 2]), PdfError> {
    regreying(run, |set| {
        if name != b"gs" {
            return state::operator(set, &mut Vec::new(), name, operands);
        }
        let job = set.job;
        let key = name_operand(job, operands, 0)?;
        if let Some(found) = data::named(job, &set.scope, Category::ExtGState, key)? {
            // As the walk sets it.
            let font = stated(set, found.id(), data::stored(found.value(), b"Font"));
            let message = "a graphics state parameter is malformed";
            let _set: Option<()> = job.tolerate(font, "8.4.5", message)?;
            state::parameter(set, found.id(), b"RI", data::stored(found.value(), b"RI"))?;
        }
        Ok(())
    })
}

/// Runs a page's content from and up to where `begun` tells on `run`, its saved states in
/// `saved`, giving the stream `begun` places grey to `out`, its inline images coded as `codings`
/// allow, the resources named again as `renames` tells; what that gives. The content is read as
/// the renderer reads it, the stream's part of each operation copied, or the replacement where it
/// begins; where the content stops, the rest stays, so that it stops there again (7.8.2).
fn joined(
    run: &mut Run<'_, '_>,
    (saved, begun): (&mut Stack<'_>, &Begun),
    out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    (codings, renames): (Codings, &[Renaming]),
) -> Result<Outcome, PdfError> {
    let job = run.job;
    let track = RefCell::new(Track::default());
    let count = begun.items.len();
    let reach = begun.through.map_or(count, |last| {
        last.max(begun.index).saturating_add(1).min(count)
    });
    let items = begun.items.get(begun.from..reach).unwrap_or_default();
    let parts = Box::new(Joined::tracked(job, (items, begun.skip), &track));
    let place = begun.index.saturating_sub(begun.from);
    let span = || {
        let read = track.borrow();
        let [start, end] = read.span(place);
        let [next, _] = read.span(place.saturating_add(1));
        [start, end, next]
    };
    let window = Rc::new(RefCell::new(Window::default()));
    let tee = Rc::new(RefCell::new(Tee {
        data: Box::new(Ending::new(job, parts)),
        job,
        window: Rc::clone(&window),
    }));
    // Boxed: the stack is small on WebAssembly.
    let mut operations = Box::new(Operations::new(Box::new(Shared(Rc::clone(&tee)))));
    let own = Own {
        lazy: begun.items.len() == 1,
        ..Own::default()
    };
    let greys = Greys::new(out);
    let mut rewriting = Rewriting {
        codings,
        from: 0,
        glyph: false,
        glyphs: Glyphs::new(),
        greys: &greys,
        opening: if begun.initial {
            Opening::Written
        } else {
            Opening::Done
        },
        opens: false,
        ordinal: begun.ops,
        outcome: Outcome::Same,
        own,
        page: true,
        renames,
        saved,
        span: &span,
        window: &window,
    };
    content::drive(run, &mut operations, &mut rewriting)?;
    let [start, end, _] = span();
    window
        .borrow_mut()
        .give(u64::MAX, [start, end], &mut |bytes| greys.put(bytes))?;
    greys.flush()?;
    Ok(rewriting.outcome)
}

/// The name the resources of `run` give `pattern` by: the first referring to it directly, else the
/// first whose references end at it; none where none does (7.3.10, 7.8.3).
fn keyed(run: &Run<'_, '_>, pattern: &Resolved) -> Result<Option<Vec<u8>>, PdfError> {
    let Some(id) = pattern.id() else {
        return Ok(None);
    };
    let job = run.job;
    let listed = data::listed(job, &run.scope, Category::Pattern)?;
    let pairs = data::pairs(listed.value()).map_or(&[][..], Vec::as_slice);
    let ends = if let Some(known) = run.scope.chained.get() {
        known
    } else {
        let found = ends(job, pairs)?;
        run.scope.chained.get_or_init(|| found)
    };
    let key = |end: ObjectId| (end.number, end.generation);
    let at = ends.partition_point(|entry| key(entry.0) < key(id));
    Ok(ends
        .get(at)
        .filter(|entry| entry.0 == id)
        .and_then(|entry| pairs.get(entry.1))
        .map(|pair| pair.0.clone()))
}

/// [`Scope::chained`] of `pairs`.
fn ends(job: &Job<'_>, pairs: &[(Vec<u8>, Object)]) -> Result<Vec<(ObjectId, usize)>, PdfError> {
    job.fits(size(pairs.len()).saturating_mul(ENDED))?;
    let mut found = Vec::with_capacity(pairs.len());
    for (at, pair) in pairs.iter().enumerate() {
        if let Some(end) = chain_end(job, &pair.1)? {
            found.push((end, at));
        }
    }
    // Held as counted.
    found.shrink_to_fit();
    let direct = |&(end, at): &(ObjectId, usize)| {
        let first = pairs.get(at).map(|pair| &pair.1);
        matches!(first, Some(&Object::Reference(given)) if given == end)
    };
    found.sort_unstable_by_key(|entry| {
        let (end, at) = *entry;
        (end.number, end.generation, !direct(entry), at)
    });
    Ok(found)
}

/// Content begins: its colours converted again, as the renderer converts them there, which a
/// default space may change (8.6.5.6); the `g` or `G` of each whose grey that changes, none
/// where none.
pub(super) fn opening(run: &mut Run<'_, '_>) -> Result<Option<Vec<u8>>, PdfError> {
    regreying(run, paint::retint).map(|(text, _before)| text)
}

/// Runs the operation `name` of `operands`, begun at offset `from`, read by `operations`,
/// giving it grey to `out` from `window` as far as it lies in the stream `span` gives where
/// its data begins and ends and the next begins, the resource it names by `renamed` where given,
/// its inline images coded as `codings` allow, the colours content begins with set before it
/// where `first`, what was read of Type 3 glyphs in `glyphs`; whether that changes it. One longer
/// than [`LONGEST`] is written anew (7.8.2).
fn operate(
    run: &mut Run<'_, '_>,
    (saved, glyphs, own, codings, first): (&mut Stack<'_>, &mut Glyphs, &mut Own, Codings, bool),
    (operations, window, greys): (&mut Operations<'_>, &RefCell<Window>, &Greys<'_>),
    (name, operands, from, renamed): (&[u8], &[Object], u64, [Option<&Renaming>; 2]),
    span: &dyn Fn() -> [u64; 3],
    out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
) -> Result<bool, PdfError> {
    let job = run.job;
    let message = content::UNRUN;
    let mut set = if first {
        job.tolerate(opening(run), "8.6.5.6", message)?.flatten()
    } else {
        None
    };
    let unwritten = if uses(name) {
        own.unwritten(run)
    } else {
        Ok(None)
    };
    if let Some(text) = job.tolerate(unwritten, "8.6.5.8", message)?.flatten() {
        set.get_or_insert_default().extend_from_slice(&text);
    }
    let inline = name == b"BI";
    // It may stay as it is.
    window.borrow_mut().whole = inline;
    let stroking = side(name);
    let painted = stroking.and_then(|found| own.painted(&run.state, found));
    let [listed, shown] = renamed;
    let written = listed.map(|found| named_again(name, operands, &found.name));
    let stepped = step(
        run,
        (saved, glyphs, own, codings),
        operations,
        (name, operands, written.as_deref()),
    );
    // As the renderer takes it: one short of operands it passes over (7.8.2).
    let ran = stepped.is_ok() && takes(name, operands).is_some();
    let tolerated = job.tolerate(stepped, "7.8.2", message)?.flatten();
    let after = operations.input().position();
    let [start, end, next] = span();
    let mut held = window.borrow_mut();
    held.whole = false;
    let mine = (start..end).contains(&from);
    let painting = match stroking {
        Some(found) if mine && ran => again(run, (own, found), (name, painted), tolerated),
        Some(_) | None => tolerated,
    };
    let named = named(painting, (name, written.as_deref().filter(|_| ran)))?;
    let replaced = refont(named, shown.filter(|_| ran));
    held.give(from, [start, end], out)?;
    if mine && let Some(text) = set.as_ref() {
        held.part(out)?;
        held.replace(out, |put| put(text))?;
    }
    // An inline image across streams stays as it is.
    let within = start <= from && after <= next;
    let made = replaced.filter(|found| within || !matches!(*found, Replaced::Image(_)));
    let short = after.saturating_sub(from) <= LONGEST;
    if made.is_none() && (inline || short) {
        // A grey it sets, copied.
        let sets = mine && ran && after <= end && !run.locked_color;
        let grey = sets && name.eq_ignore_ascii_case(b"g");
        greys.next.set(grey.then_some(name == b"G"));
        held.give(after, [start, end], out)?;
        greys.next.set(None);
        return Ok(mine && set.is_some());
    }
    if let Some(Replaced::Around(before, behind)) = made {
        if mine {
            held.part(out)?;
            held.replace(out, |put| put(&before))?;
        }
        if within && short {
            held.give(after, [start, end], out)?;
        } else {
            if mine {
                held.part(out)?;
                held.replace(out, |put| anew(operands, name, put))?;
            }
            held.skip(after);
        }
        if mine {
            held.replace(out, |put| put(&behind))?;
        }
        return Ok(from < end && start < after);
    }
    // Written anew, it changes the stream only where it crosses an end.
    let crossing = made.is_some() || from < start || after > end;
    let changes = (mine && set.is_some()) || (from < end && start < after && crossing);
    if mine {
        // Nothing written needs no white space before it.
        if !matches!(made, Some(Replaced::Text(ref text)) if text.is_empty()) {
            held.part(out)?;
        }
        match made {
            Some(Replaced::Image(image)) => held.replace(out, |put| image.write(run, put))?,
            Some(Replaced::Text(text)) => {
                let last = text.last().copied();
                let sets = COLOURING.contains(&name) && matches!(last, Some(b'g' | b'G'));
                greys.next.set(sets.then_some(last == Some(b'G')));
                held.replace(out, |put| put(&text))?;
                greys.next.set(None);
            }
            Some(Replaced::Around(..)) | None => {
                held.replace(out, |put| anew(operands, name, put))?;
            }
        }
    }
    held.skip(after);
    Ok(changes)
}

/// What `work` on `run` changes of its colours' greys, as [`regreyed`] tells, and the colours
/// before.
fn regreying<F>(run: &mut Run<'_, '_>, work: F) -> Result<(Option<Vec<u8>>, [Fill; 2]), PdfError>
where
    F: FnOnce(&mut Run<'_, '_>) -> Result<(), PdfError>,
{
    let before = [run.state.fill.clone(), run.state.stroke.clone()];
    work(run)?;
    Ok((regreyed(run, &before)?, before))
}

/// What sets the colours of `run` that paint another grey than `before`, the fill's and the
/// stroke's: `g` or `G`, for an uncoloured pattern its grey and name and `scn` or `SCN`; none
/// where none does (8.6.8, 8.7.3.3).
fn regreyed(run: &Run<'_, '_>, before: &[Fill; 2]) -> Result<Option<Vec<u8>>, PdfError> {
    let state = &run.state;
    let mut text = String::new();
    let current = [(&state.fill, false), (&state.stroke, true)];
    for (earlier, (now, stroking)) in before.iter().zip(current) {
        let tone = toned(now).map(decimal);
        if tone == toned(earlier).map(decimal) {
            continue;
        }
        let Some(found) = tone else {
            continue;
        };
        let setting = match *now {
            Fill::Pattern(ref paint) => {
                let Some(key) = keyed(run, &paint.pattern)? else {
                    continue;
                };
                let mut named = String::new();
                write_name(&mut named, &key);
                format!("{named} {}", if stroking { "SCN" } else { "scn" })
            }
            Fill::None | Fill::Solid(_) => String::from(if stroking { "G" } else { "g" }),
        };
        text.push_str(&found);
        text.push(' ');
        text.push_str(&setting);
        text.push('\n');
    }
    Ok((!text.is_empty()).then(|| text.into_bytes()))
}

/// Runs the content `data` on `run`, its saved states in `saved`, a form's where `form`, a
/// glyph's where `glyph`, giving it grey to `out`, its inline images coded as `codings` allow, the
/// resources named again as `renames` tells, without the operations the renderer passes over as
/// malformed; what that gives. Data that stops decoding ends there, as the renderer ends it
/// (7.8.2).
fn rewrite(
    run: &mut Run<'_, '_>,
    (saved, form, glyph): (&mut Stack<'_>, bool, bool),
    data: Box<dyn Pull + '_>,
    out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    (codings, renames): (Codings, &[Renaming]),
) -> Result<Outcome, PdfError> {
    let job = run.job;
    let earlier = job.damaged.replace(false);
    let window = Rc::new(RefCell::new(Window::default()));
    let tee = Tee {
        data: Box::new(Ending::new(job, data)),
        job,
        window: Rc::clone(&window),
    };
    // Boxed: the stack is small on WebAssembly.
    let mut operations = Box::new(Operations::new(Box::new(tee)));
    let whole = || [0, u64::MAX, u64::MAX];
    let greys = Greys::new(out);
    // A form's caller sets the colours it begins with, which are converted here unwritten.
    let mut rewriting = Rewriting {
        codings,
        from: 0,
        glyph,
        glyphs: Glyphs::new(),
        greys: &greys,
        opening: if form {
            Opening::Caller
        } else {
            Opening::Written
        },
        opens: false,
        ordinal: 0,
        outcome: Outcome::Same,
        own: Own::default(),
        page: false,
        renames,
        saved,
        span: &whole,
        window: &window,
    };
    content::drive(run, &mut operations, &mut rewriting)?;
    greys.flush()?;
    let mut held = window.borrow_mut();
    if job.damaged.replace(earlier) && held.empty() {
        return Ok(Outcome::Broken);
    }
    held.give(u64::MAX, [0, u64::MAX], &mut |bytes| greys.put(bytes))?;
    Ok(rewriting.outcome)
}

/// Runs the operator `name` as far as colour needs, the colours saved in `saved`, what was read
/// of Type 3 glyphs in `glyphs`, inline images coded as `codings` allow; what replaces it, written
/// with `written` for `operands` where given, none where it stays.
fn step(
    run: &mut Run<'_, '_>,
    (saved, glyphs, own, codings): (&mut Stack<'_>, &mut Glyphs, &mut Own, Codings),
    operations: &mut Operations<'_>,
    (name, operands, written): (&[u8], &[Object], Option<&[Object]>),
) -> Result<Option<Replaced>, PdfError> {
    let Some(given) = takes(name, operands) else {
        return Ok(None);
    };
    let from = operands.len().saturating_sub(given.len());
    let output = written.map_or(given, |found| found.get(from..).unwrap_or_default());
    match name {
        b"q" => {
            // As the renderer caps them (8.4.2).
            if saved.depth() >= job::SAVED >> run.depth.min(6) {
                return Err(run.job.capped());
            }
            saved.own.push(Colours::of(&run.state));
            own.saved.push(own.now);
            Ok(None)
        }
        b"Q" => {
            match saved.pop(run)? {
                Some(colours) => {
                    colours.onto(&mut run.state);
                    own.now = own.saved.pop().unwrap_or_default();
                    // Saved as written.
                    own.written = None;
                }
                None => run.job.warn("8.4.2", "Q without q")?,
            }
            Ok(None)
        }
        b"gs" | b"ri" => {
            let (set, before) = intent(run, name, given)?;
            let Some(after) = set else {
                return Ok(None);
            };
            if own.lazy {
                // What is written stays.
                if own.written.is_none() {
                    own.written = Some(before);
                }
                return Ok(None);
            }
            let mut text = Vec::new();
            anew(output, name, &mut |bytes| {
                text.extend_from_slice(bytes);
                Ok(())
            })?;
            text.push(b'\n');
            text.extend_from_slice(&after);
            Ok(Some(Replaced::Text(text)))
        }
        _ if let Some(stroking) = side(name) => {
            let made = colour(run, name, given)?.map(|text| {
                // A pattern named again.
                let key = |found: &[Object]| found.last().and_then(data::name).map(<[u8]>::to_vec);
                match (key(given), key(output)) {
                    (Some(old), Some(new)) if old != new => repatterned(text, (&old, &new), name),
                    _ => text,
                }
            });
            // Not where dropped.
            if made.as_ref().is_none_or(|text| !text.is_empty()) {
                own.set(&run.state, stroking);
            }
            Ok(made.map(Replaced::Text))
        }
        b"Do" => {
            let room = saved.depth() < job::SAVED >> run.depth.min(6);
            Ok(form(run, (given, output), room)?.map(Replaced::Text))
        }
        b"BI" => Ok(picture::inline(run, operations, codings)?
            .map(|found| Replaced::Image(Box::new(found)))),
        b"Tf" => {
            procedural(run, given)?;
            Ok(None)
        }
        b"'" | b"\"" | b"Tj" | b"TJ" => Ok(shown(run, glyphs, name, given)?
            .map(|[before, behind]| Replaced::Around(before, behind))),
        _ => Ok(None),
    }
}

/// `name` of `operands` showing a `d1` glyph of a Type 3 font with resources of its own (9.6.4):
/// what sets its greys before it and `run`'s after, none where alike; `glyphs` holds those read.
pub(super) fn shown(
    run: &mut Run<'_, '_>,
    glyphs: &mut Glyphs,
    name: &[u8],
    operands: &[Object],
) -> Result<Option<[Vec<u8>; 2]>, PdfError> {
    let job = run.job;
    let Some(font) = run.state.text.font.as_ref().map(Rc::clone) else {
        return Ok(None);
    };
    let Some(procedures) = font.procedures() else {
        return Ok(None);
    };
    let Some(resources) = procedures
        .resources()
        .filter(|found| !found.same(&run.scope.resources))
        .cloned()
    else {
        return Ok(None);
    };
    // Converted as a glyph begins: only the colours still initial change (8.6.5.6).
    let before = [run.state.fill.clone(), run.state.stroke.clone()];
    let scope = mem::replace(&mut run.scope, Rc::new(Scope::new(resources)));
    let retinted = paint::retint(run);
    run.scope = scope;
    let set = retinted.and_then(|()| regreyed(run, &before));
    let [fill, stroke] = before;
    let after = [
        mem::replace(&mut run.state.fill, fill),
        mem::replace(&mut run.state.stroke, stroke),
    ];
    let Some(setting) = set? else {
        return Ok(None);
    };
    let strings: Vec<&[u8]> = if name == b"TJ" {
        operands
            .first()
            .and_then(data::items)
            .unwrap_or_default()
            .iter()
            .filter_map(data::text)
            .collect()
    } else {
        operands.last().and_then(data::text).into_iter().collect()
    };
    for bytes in strings {
        let mut rest = bytes;
        while !rest.is_empty() {
            job.spend(GLYPH_WORK)?;
            let Some(code) = font.next(job, rest)? else {
                break;
            };
            rest = rest.get(code.length.max(1)..).unwrap_or_default();
            if let Some(id) = procedures.stream(code.selector)
                && taken(run, glyphs, id)?
            {
                // On lines of their own, apart from what is around them.
                let mut ahead = b"\n".to_vec();
                ahead.extend_from_slice(&setting);
                let mut back = b"\n".to_vec();
                back.extend_from_slice(&regreyed(run, &after)?.unwrap_or_default());
                return Ok(Some([ahead, back]));
            }
        }
    }
    Ok(None)
}

/// Whether the glyph procedure `id` begins with `d1`, taking the colours away, as `glyphs`
/// holds once read; one that cannot be read does not (9.6.4).
fn taken(run: &mut Run<'_, '_>, glyphs: &mut Glyphs, id: ObjectId) -> Result<bool, PdfError> {
    if let Some(&known) = glyphs.get(&id.number) {
        return Ok(known);
    }
    let job = run.job;
    let read = data::resolved(job, Object::Reference(id)).and_then(|found| {
        if !matches!(*found.value(), Object::Stream(..)) {
            return Ok(false);
        }
        let opened = data::open(job, &mut run.caches.streams, &found)?;
        let mut operations = Box::new(Operations::new(Box::new(Ending::new(job, opened))));
        let first = operations.next(job, &mut Vec::new())?;
        Ok(first.is_some_and(|name| name.bytes() == b"d1"))
    });
    let begins = readable(read)?.unwrap_or(false);
    counted(job.objects, glyphs.len())?;
    let _before: Option<bool> = glyphs.insert(id.number, begins);
    Ok(begins)
}

/// `replaced`, what replaces the operation `name`; where none, it written with `written`, where
/// given, as it names a resource again.
fn named(
    replaced: Option<Replaced>,
    (name, written): (&[u8], Option<&[Object]>),
) -> Result<Option<Replaced>, PdfError> {
    let (None, Some(again)) = (replaced.as_ref(), written) else {
        return Ok(replaced);
    };
    let mut text = Vec::new();
    anew(again, name, &mut |bytes| {
        text.extend_from_slice(bytes);
        Ok(())
    })?;
    Ok(Some(Replaced::Text(text)))
}

/// The resource name `renames` gives the operation `ordinal` in turn; none where it keeps its own.
fn renamed(renames: &[Renaming], ordinal: usize) -> Option<&Renaming> {
    let at = renames
        .binary_search_by_key(&ordinal, |entry| entry.ordinal)
        .ok()?;
    renames.get(at)
}

/// `replaced` between setting the font `shown` names again and its own, at the size it shows at
/// (9.3.1, 9.6.4).
fn refont(replaced: Option<Replaced>, shown: Option<&Renaming>) -> Option<Replaced> {
    let Some(found) = shown else {
        return replaced;
    };
    let size = number(found.size);
    let set = |font: &[u8]| {
        let mut text = String::from("\n");
        write_name(&mut text, font);
        text.push(' ');
        text.push_str(&size);
        text.push_str(" Tf\n");
        text.into_bytes()
    };
    let (mut before, mut behind) = (set(&found.name), set(&found.own));
    match replaced {
        Some(Replaced::Around(ahead, back)) => {
            before.extend_from_slice(&ahead);
            let mut after = back;
            after.append(&mut behind);
            Some(Replaced::Around(before, after))
        }
        Some(Replaced::Text(text)) => {
            before.extend_from_slice(&text);
            before.append(&mut behind);
            Some(Replaced::Text(before))
        }
        None => Some(Replaced::Around(before, behind)),
        other @ Some(Replaced::Image(_)) => other,
    }
}

/// `value` written as a number that reads back as it (7.3.3).
fn number(value: Fixed) -> String {
    // Ten places tell apart values 2 to the -32 apart.
    const PLACES: u128 = 10_000_000_000;
    let bits = value.bits();
    let scaled = u128::from(bits.unsigned_abs())
        .saturating_mul(PLACES)
        .saturating_add(0x8000_0000)
        >> 32_u32;
    let whole = scaled.checked_div(PLACES).unwrap_or_default();
    let part = scaled.checked_rem(PLACES).unwrap_or_default();
    let sign = if bits < 0 { "-" } else { "" };
    let text = format!("{sign}{whole}.{part:010}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// `operands` of `name` with the resource they name named `key`: the last of `scn` and `SCN`, else
/// the first taken (7.8.3, 8.6.8).
fn named_again(name: &[u8], operands: &[Object], key: &[u8]) -> Vec<Object> {
    let mut made = operands.to_vec();
    let at = if matches!(name, b"scn" | b"SCN") {
        made.len().checked_sub(1)
    } else {
        interpret::arity(name).and_then(|count| made.len().checked_sub(count))
    };
    if let Some(slot) = at.and_then(|found| made.get_mut(found))
        && matches!(*slot, Object::Name(_))
    {
        *slot = Object::Name(key.to_vec());
    }
    made
}

/// `text`, which sets the pattern `old` by the colour operator `name`, setting `new` (8.6.8).
fn repatterned(text: Vec<u8>, (old, new): (&[u8], &[u8]), name: &[u8]) -> Vec<u8> {
    let ending = |key: &[u8]| {
        let mut found = String::new();
        write_name(&mut found, key);
        let mut bytes = found.into_bytes();
        bytes.push(b' ');
        bytes.extend_from_slice(name);
        bytes
    };
    let given = ending(old);
    let Some(kept) = text.strip_suffix(given.as_slice()) else {
        return text;
    };
    let mut made = kept.to_vec();
    made.extend_from_slice(&ending(new));
    made
}

/// Whether the colour operator `name` strokes; none for another operator (8.6.8).
pub(super) fn side(name: &[u8]) -> Option<bool> {
    COLOURING
        .contains(&name)
        .then(|| name.first().is_some_and(u8::is_ascii_uppercase))
}

/// Whether the colours must be set before the operator `name`, which may paint with them: a path
/// before it begins, as colour may not be set within it; `q`, which saves them (8.2, 8.4.2,
/// 8.9.6.2, 8.10.1, 9.3.6).
const fn uses(name: &[u8]) -> bool {
    matches!(
        name,
        b"m" | b"re" | b"BI" | b"Do" | b"Tj" | b"TJ" | b"'" | b"\"" | b"q"
    )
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

/// The grey, as written, of `paint` where a colour; none else (8.6.8).
fn solid(paint: &Fill) -> Option<String> {
    match *paint {
        Fill::Solid(found) => Some(decimal(grey(found))),
        Fill::None | Fill::Pattern(_) => None,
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

/// The grey `fill` paints: for an uncoloured pattern its colour's; none for a coloured one, or
/// none.
fn toned(fill: &Fill) -> Option<u16> {
    match *fill {
        Fill::Pattern(ref paint) => paint.color.map(grey),
        Fill::Solid(found) => Some(grey(found)),
        Fill::None => None,
    }
}

/// `typed` as [`Kept`] tells it.
fn typeface(typed: &Typed) -> Typeface {
    match *typed {
        Typed::Named(ref name, ref source) => Typeface::Named(name.clone(), spot(source)),
        Typed::Number(number) => Typeface::Number(number),
        Typed::Stated(ref name, ref source) => Typeface::Stated(name.clone(), spot(source)),
    }
}
