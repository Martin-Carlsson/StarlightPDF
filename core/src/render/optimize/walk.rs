//! All content walked as the renderer reads it, painting nothing.
//!
//! Each page's content streams and its annotations' appearances, and the forms, tiling patterns,
//! soft masks' groups and Type 3 glyphs they draw (ISO 32000-2:2020, 7.8.2, 8.7.3.1, 8.10, 9.6.4,
//! 11.6.5.2, 12.5.5).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::{Rc, Weak};
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};
use core::ops::ControlFlow;
use core::{iter, mem, ptr};

use crate::crypto::sha2::sha256;
use crate::limits::mapped;
use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay, Reading};
use crate::page::display;
use crate::part::Leaves;
use crate::progress::Progress;
use crate::pull::Pull;
use crate::render::data::{self, Category, Resolved, Scope};
use crate::render::geometry::{Area, Matrix};
use crate::render::interpret::annotations::placement;
use crate::render::interpret::content::{self, Joined, Operations, Track};
use crate::render::interpret::state::{Fill, Patterned, Selected, State};
use crate::render::interpret::{self, Caches, Run, inline, name_operand, state, takes};
use crate::render::job::{self, Job, Pace, WORK_STEP};
use crate::render::lent;
use crate::render::optimize::{counted, doubtful};
use crate::render::plane::Planes;
use crate::render::surface::Surface;
use crate::render::text::font::Code;
use crate::render::text::{self, Block, Font};
use crate::render::{DEEP, tiling};
use crate::rendering::RenderUsage;
use crate::store::{Bounds, Held, Objects, Store, allowed, work_limit};
use crate::syntax::Value;
use crate::writer::OPERATION;
use crate::{ErrorCode, PdfError};

/// Work of a glyph.
pub(super) const GLYPH_WORK: u64 = 256;

/// The bit that sets a key of resources given directly past those of objects and fonts.
const HELD: u64 = 0x2_0000_0000;

/// The bytes of the longest operation a rewrite copies as it is; a longer one it writes as the
/// renderer keeps it (7.8.2).
pub(super) const LONGEST: u64 = 0x1_0000;

/// The bytes a memo is charged per way content is drawn, more than the about 25 its 16-byte digest
/// takes in tree nodes partly full.
const MEMO_ENTRY: u64 = 32;

/// The entries of a page tree node the resources of its pages are inherited through (7.7.3.4).
const NODE: [&[u8]; 2] = [b"Parent", b"Resources"];

/// The entries of a page the walks read (7.7.3.3, 7.7.3.4, 12.3.4).
const PAGE: [&[u8]; 6] = [
    b"Annots",
    b"Contents",
    b"Parent",
    b"Resources",
    b"Thumb",
    b"UserUnit",
];

/// Where the renderer begins to read one of a page's content streams: at the start of the
/// operation it is in, so many bytes into the stream that holds that, of those the page lists
/// (7.8.2).
#[derive(Clone)]
pub(super) struct Begun {
    /// The place of the stream the operation begins in.
    pub from: usize,
    /// The place of the stream.
    pub index: usize,
    /// It is read from where the page's first operation begins or before, where the colours
    /// content begins with are set (8.6.5.6).
    pub initial: bool,
    /// The streams the page lists.
    pub items: Rc<[Object]>,
    /// The page's operations before the one it begins at.
    pub ops: usize,
    /// The bytes of the stream the operation begins in before it.
    pub skip: u64,
    /// The last stream the operations read for it reach; all where unknown.
    pub through: Option<usize>,
}

/// What lasts as long as a stream, or a page's streams.
struct Frame {
    /// It is a Type 3 glyph's own stream, where `d1` takes the colours away (9.6.4).
    glyph: bool,
    /// The saved states.
    saved: Vec<State>,
    /// The text object.
    text: Option<Block>,
}

impl Frame {
    /// The frame of the stream `number`, 0 for page content, that `run` begins, a glyph's where
    /// `glyph`, whose state is made the one it began with, which the patterns it selects keep
    /// (8.7.3.1).
    fn new(run: &mut Run<'_, '_>, glyph: bool, number: u32) -> Box<Self> {
        run.state.begin(run.active.len(), u64::from(number));
        Box::new(Self {
            glyph,
            saved: Vec::new(),
            text: None,
        })
    }
}

/// A pattern or a font as memo keys tell it apart: 0 for none, its number, or for one given
/// directly, past `u32::MAX`, the place of its dictionary's digest among those met.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Given(u64);

impl Given {
    /// None.
    const NONE: Self = Self(0);
}

/// The resources a page inherits, as the renderer reads them (7.7.3.4).
pub(super) struct Inheritance {
    /// The number of the object holding their entries.
    pub holder: u32,
    /// They are the page's own.
    pub own: bool,
    /// What the `Resources` entry giving them refers to; none where they are given directly.
    pub referred: Option<ObjectId>,
    /// The resources.
    pub resources: Object,
}

impl Inheritance {
    /// None.
    const fn none() -> Self {
        Self {
            holder: 0,
            own: false,
            referred: None,
            resources: Object::Null,
        }
    }
}

/// The font and the patterns content begins in, as [`Keys::inherited`] tells them.
pub(super) type Inherited = (Given, Patterns);

/// Patterns and fonts given directly that content set, each as memo keys tell it; those let go
/// stay until there is no room.
#[derive(Default)]
pub(super) struct Keys {
    /// The digests of the dictionaries of those given directly, each with its place.
    digests: BTreeMap<u128, u32>,
    /// The fonts.
    fonts: Vec<(Weak<Font>, Given)>,
    /// What `digests` holds, taken from the memory budget, where given.
    held: Option<Held>,
    /// Of the fonts content set by a name, the resources and a digest of the name, which stand for
    /// one font (7.8.3).
    names: Vec<(Weak<Scope>, u128, Given)>,
    /// The patterns.
    patterns: Vec<(Weak<Patterned>, Given)>,
}

impl Keys {
    /// `value`, given directly, as memo keys tell it: by a digest of it in PDF syntax, its work
    /// taken (7.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the policy's objects or once the work runs out, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn direct(&mut self, job: &Job<'_>, value: &Object) -> Result<Given, PdfError> {
        let mut text = String::new();
        value.syntax(&mut text);
        job.spend(u64::try_from(text.len()).unwrap_or(u64::MAX))?;
        let found = digest(text.as_bytes());
        let next = u32::try_from(self.digests.len()).unwrap_or(u32::MAX);
        if !self.digests.contains_key(&found) {
            counted(job.objects, self.digests.len())?;
            if let Some(held) = self.held.as_mut() {
                held.take(mapped::<u128, u32>(1), OPERATION)?;
            }
        }
        let place = *self.digests.entry(found).or_insert(next);
        Ok(Given(u64::from(place) | 1_u64.wrapping_shl(32)))
    }

    /// `font` as memo keys tell it; none for one given directly not told of.
    pub(super) fn font(&self, font: Option<&Rc<Font>>) -> Option<Given> {
        let Some(found) = font else {
            return Some(Given::NONE);
        };
        if let Some(number) = found.number() {
            return Some(Given(u64::from(number)));
        }
        self.fonts
            .iter()
            .find(|entry| ptr::eq(entry.0.as_ptr(), Rc::as_ptr(found)))
            .map(|entry| entry.1)
    }

    /// The font and the patterns content beginning in `state` begins in; none where a font cannot
    /// be told (8.7.2, 9.6.4).
    ///
    /// # Errors
    ///
    /// As [`Keys::direct`]: [`ErrorCode::LimitExceeded`] past the policy's objects or once the work runs out, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn inherited(&mut self, job: &Job<'_>, state: &State) -> Result<Option<Inherited>, PdfError> {
        let Some(font) = self.font(state.text.font.as_ref()) else {
            return Ok(None);
        };
        let mut patterns = [(Given::NONE, 0, Given::NONE); 2];
        for (slot, paint) in patterns.iter_mut().zip([&state.fill, &state.stroke]) {
            let Fill::Pattern(ref chosen) = *paint else {
                continue;
            };
            let pattern = match chosen.pattern.id() {
                Some(id) => Given(u64::from(id.number)),
                None => self.pattern(job, chosen)?,
            };
            let (stream, begun) =
                chosen
                    .parent
                    .as_deref()
                    .map_or((0, Some(Given::NONE)), |parent| {
                        let number = u32::try_from(parent.serial).unwrap_or(u32::MAX);
                        (number, self.font(parent.text.font.as_ref()))
                    });
            let Some(opening) = begun else {
                return Ok(None);
            };
            *slot = (pattern, stream, opening);
        }
        Ok(Some((font, patterns)))
    }

    /// Notes `font`, which content set by `name` in `scope`, given directly as `read` reads it: as
    /// the one that name set there before, else by its dictionary (9.3.1).
    ///
    /// # Errors
    ///
    /// Those of `read`, and as [`Keys::direct`]: [`ErrorCode::LimitExceeded`] past the policy's objects or once the work runs out, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn named<F>(
        &mut self,
        job: &Job<'_>,
        font: &Rc<Font>,
        (scope, name): (&Rc<Scope>, &[u8]),
        read: F,
    ) -> Result<(), PdfError>
    where
        F: FnOnce() -> Result<Option<Resolved>, PdfError>,
    {
        job.spend(u64::try_from(name.len()).unwrap_or(u64::MAX))?;
        let key = digest(name);
        let known = self
            .names
            .iter()
            .find(|entry| ptr::eq(entry.0.as_ptr(), Rc::as_ptr(scope)) && entry.1 == key)
            .map(|entry| entry.2);
        let made = if let Some(found) = known {
            found
        } else {
            let Some(found) = read()? else {
                return Ok(());
            };
            let made = self.direct(job, found.value())?;
            if self.names.len() == self.names.capacity() {
                self.names.retain(|entry| entry.0.strong_count() > 0);
            }
            counted(job.objects, self.names.len())?;
            self.names.push((Rc::downgrade(scope), key, made));
            made
        };
        keep(job, &mut self.fonts, font, made)
    }

    /// None, their digests charged to `held`.
    pub(super) fn new(held: Held) -> Self {
        Self {
            held: Some(held),
            ..Self::default()
        }
    }

    /// Notes `font`, which content set, given directly as `dictionary`.
    ///
    /// # Errors
    ///
    /// As [`Keys::direct`]: [`ErrorCode::LimitExceeded`] past the policy's objects or once the work runs out, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn note(
        &mut self,
        job: &Job<'_>,
        font: &Rc<Font>,
        dictionary: &Object,
    ) -> Result<(), PdfError> {
        if self.font(Some(font)).is_some() {
            return Ok(());
        }
        let made = self.direct(job, dictionary)?;
        keep(job, &mut self.fonts, font, made)
    }

    /// `chosen`'s pattern, given directly, as memo keys tell it.
    ///
    /// # Errors
    ///
    /// As [`Keys::direct`]: [`ErrorCode::LimitExceeded`] past the policy's objects or once the work runs out, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn pattern(&mut self, job: &Job<'_>, chosen: &Rc<Patterned>) -> Result<Given, PdfError> {
        if let Some(entry) = self
            .patterns
            .iter()
            .find(|entry| ptr::eq(entry.0.as_ptr(), Rc::as_ptr(chosen)))
        {
            return Ok(entry.1);
        }
        let made = self.direct(job, chosen.pattern.value())?;
        keep(job, &mut self.patterns, chosen, made)?;
        Ok(made)
    }
}

/// A page's content streams as its walk reads them.
struct Listed<'page> {
    /// Where the page's first operation run begins (7.8.2).
    first: Option<u64>,
    /// Where the operation looked up last begins, and the place of the stream that holds it.
    found: Option<(u64, usize)>,
    /// The streams.
    items: &'page Rc<[Object]>,
    /// How many were told.
    told: usize,
    /// Where each lies.
    track: &'page RefCell<Track>,
}

impl Listed<'_> {
    /// The place of the stream told whose data holds the offset `at`.
    fn holding(&mut self, at: u64) -> usize {
        if let Some((offset, place)) = self.found
            && offset == at
        {
            return place;
        }
        let track = self.track.borrow();
        let told = track.spans.get(..self.told).unwrap_or_default();
        let place = told
            .iter()
            .rposition(|span| span.first().is_some_and(|start| *start <= at))
            .unwrap_or_default();
        self.found = Some((at, place));
        place
    }

    /// The streams the operation from `begun` to `after` lies in, `long` or not.
    fn spanned(&mut self, (begun, after): (u64, u64), (long, ran): (bool, bool)) -> Spanned {
        let first = self.holding(begun);
        let last = self.told.saturating_sub(1).max(first);
        let track = self.track.borrow();
        let end = track.spans.get(last).and_then(|span| span.get(1));
        Spanned {
            first,
            last,
            long,
            ran,
            rest: end.is_none_or(|found| *found > after),
        }
    }

    /// Tells `visit` of each stream not told that the content read reaches before `reached`,
    /// the operation from `begun` in progress there, run where `runs`, `ops` before it, under
    /// the saved states `saved` (7.8.2).
    ///
    /// # Errors
    ///
    /// Those of `visit`'s [`Visit::contents`], and of reading a stream but [`ErrorCode::Malformed`], which passes it over: [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
    fn tell<V>(
        &mut self,
        run: &Run<'_, '_>,
        visit: &mut V,
        saved: &[State],
        (begun, reached, ops, runs): (u64, u64, usize, bool),
    ) -> Result<(), PdfError>
    where
        V: Visit,
    {
        let (job, track) = (run.job, self.track);
        let first = |place: usize| {
            let spans = &track.borrow().spans;
            spans.get(place)?.first().copied()
        };
        // Those up to the first operation run begin with the colours content begins with.
        let opening = if runs {
            *self.first.get_or_insert(begun)
        } else {
            self.first.unwrap_or(u64::MAX)
        };
        loop {
            let Some(start) = first(self.told).filter(|found| *found < reached) else {
                return Ok(());
            };
            let index = self.told;
            let (from, at) = if begun < start {
                (self.holding(begun), begun)
            } else {
                (index, start)
            };
            self.told = index.saturating_add(1);
            let skip = at.saturating_sub(first(from).unwrap_or_default());
            let Some(item) = self.items.get(index) else {
                continue;
            };
            let stream = match data::resolved(job, item.clone()) {
                Err(error) if error.code() == ErrorCode::Malformed => continue,
                other => other?,
            };
            if !matches!(*stream.value(), Object::Stream(..)) {
                continue;
            }
            let told = Begun {
                from,
                index,
                initial: at <= opening,
                items: Rc::clone(self.items),
                ops,
                skip,
                through: None,
            };
            visit.contents(run, &stream, (saved, &told))?;
        }
    }
}

/// The ways content was drawn that a walk took, each by a digest of what alone what it draws
/// depends on, charged against the decoded limit and, where given a hold, to the memory budget.
#[derive(Default)]
pub(super) struct Memo(BTreeSet<u128>, Option<Held>);

impl Memo {
    /// Whether content stream `stream` beginning in `inherited`, as `rest` further tells it, is
    /// new, noting it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the policy's objects or, at [`MEMO_ENTRY`] bytes each, the decoded limit, then [`ErrorCode::BudgetExceeded`] past the memory budget.
    pub(super) fn insert<I>(
        &mut self,
        objects: Objects<'_>,
        (stream, (font, patterns)): (u32, Inherited),
        rest: I,
    ) -> Result<bool, PdfError>
    where
        I: IntoIterator<Item = u64>,
    {
        let opening = patterns
            .into_iter()
            .flat_map(|(pattern, by, begun)| [pattern.0, u64::from(by), begun.0]);
        let bytes: Vec<u8> = [u64::from(stream), font.0]
            .into_iter()
            .chain(opening)
            .chain(rest)
            .flat_map(|word| {
                [56_u32, 48, 40, 32, 24, 16, 8, 0]
                    .map(|shift| u8::try_from(word.wrapping_shr(shift) & 0xFF).unwrap_or_default())
            })
            .collect();
        let found = digest(&bytes);
        if self.0.contains(&found) {
            return Ok(false);
        }
        counted(objects, self.0.len())?;
        let held = u64::try_from(self.0.len())
            .unwrap_or(u64::MAX)
            .saturating_add(1)
            .saturating_mul(MEMO_ENTRY);
        if held > objects.decoded_limit() {
            return Err(PdfError::new(ErrorCode::LimitExceeded, OPERATION));
        }
        if let Some(charged) = self.1.as_mut() {
            charged.take(mapped::<u128, ()>(1), OPERATION)?;
        }
        Ok(self.0.insert(found))
    }

    /// None, its entries charged to `held`.
    pub(super) const fn new(held: Held) -> Self {
        Self(BTreeSet::new(), Some(held))
    }
}

/// The page tree nodes a walk descended through to the page walked, the root's first.
///
/// Each with what its pages inherit, the levels from it up to the node that gives that or has no
/// parent, and the bytes it is charged against the decoded limit (7.7.3.4).
#[derive(Default)]
struct Nodes(Vec<(u32, Rc<Inheritance>, u32, u64)>);

impl Nodes {
    /// Notes that the nodes `read`, the nearest first, the last a kid of the node at `at` where
    /// given, else of none kept, give what their pages inherit, `inherited`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the policy's objects or, at [`MEMO_ENTRY`] bytes each and what it holds once, the decoded limit.
    fn descend(
        &mut self,
        objects: Objects<'_>,
        (at, read): (Option<usize>, &[u32]),
        inherited: &Rc<Inheritance>,
    ) -> Result<(), PdfError> {
        if at.is_none() && read.is_empty() {
            return Ok(());
        }
        let mut levels = at
            .and_then(|found| self.0.get(found))
            .map_or(0, |entry| entry.2.saturating_add(1));
        self.0
            .truncate(at.map_or(0, |found| found.saturating_add(1)));
        // The node read that holds them, or the root, is charged for them.
        let mut held = if at.is_none() {
            data::size(&inherited.resources)
        } else {
            0
        };
        for &number in read.iter().rev() {
            counted(objects, self.0.len())?;
            let charge = MEMO_ENTRY.saturating_add(mem::take(&mut held));
            self.0.push((number, Rc::clone(inherited), levels, charge));
            levels = levels.saturating_add(1);
        }
        let total = self
            .0
            .iter()
            .fold(0_u64, |sum, entry| sum.saturating_add(entry.3));
        if total > objects.decoded_limit() {
            return Err(PdfError::new(ErrorCode::LimitExceeded, OPERATION));
        }
        Ok(())
    }

    /// The place of node `number` among those kept.
    fn find(&self, number: u32) -> Option<usize> {
        self.0.iter().rposition(|entry| entry.0 == number)
    }
}

/// The fill's and the stroke's pattern, each with the stream that selected it by number, 0 for
/// page content, and the font that stream began in (8.7.2, 9.6.4).
pub(super) type Patterns = [(Given, u32, Given); 2];

/// A save's work, room and what enclosing jobs hold, as they were before a walk or job, given
/// back once it ends: the room less what the save's changes came to hold meanwhile.
struct Restored<'run> {
    /// What holds them.
    bounds: &'run Bounds,
    /// What enclosing jobs held.
    enclosing: u64,
    /// What the save's changes held.
    holding: u64,
    /// The room.
    room: Option<u64>,
    /// The work.
    work: u64,
}

impl<'run> Restored<'run> {
    /// The work, room, holdings and enclosing bytes of `bounds` now.
    const fn new(bounds: &'run Bounds) -> Self {
        Self {
            bounds,
            enclosing: bounds.enclosing.get(),
            holding: bounds.holding.get(),
            room: bounds.room.get(),
            work: bounds.work.get(),
        }
    }
}

impl Drop for Restored<'_> {
    fn drop(&mut self) {
        self.bounds.work.set(self.work);
        self.bounds.enclosing.set(self.enclosing);
        let holding = self.bounds.holding.get();
        let room = self
            .room
            .map(|free| free.saturating_add(self.holding).saturating_sub(holding));
        self.bounds.room.set(room);
    }
}

/// The resources of the content walked, as keys.
///
/// Those given by reference by their number; those given directly, past them, by the number of the
/// page or stream that holds them, or for a Type 3 glyph's by its font as memo keys tell it (7.8.3,
/// 9.6.4).
#[derive(Default)]
pub(super) struct Scopes(Vec<Option<Given>>);

impl Scopes {
    /// Whether the stream `id`, reached `via` with `resources`, null being its caller's, and
    /// beginning in `inherited`, is walked: where `walked` takes it as the key of its resources
    /// and `rest` further tell it, which is entered.
    ///
    /// # Errors
    ///
    /// As [`Memo::insert`]: [`ErrorCode::LimitExceeded`] past the policy's objects or, at [`MEMO_ENTRY`] bytes each, the decoded limit, then [`ErrorCode::BudgetExceeded`] past the memory budget.
    pub(super) fn enter<I>(
        &mut self,
        objects: Objects<'_>,
        (id, resources, via): (ObjectId, &Resolved, Via),
        inherited: Option<Inherited>,
        (walked, rest): (&mut Memo, I),
    ) -> Result<bool, PdfError>
    where
        I: IntoIterator<Item = u64>,
    {
        let scope = if matches!(*resources.value(), Object::Null) {
            self.0.last().copied().flatten()
        } else {
            let held = |Given(bits): Given| Given(bits | HELD);
            match (resources.id(), via) {
                (Some(found), _) => Some(Given(u64::from(found.number))),
                (None, Via::Glyph) => inherited.map(|begun| held(begun.0)),
                (None, Via::Appearance(_) | Via::Field(_) | Via::Mask | Via::Resource(_)) => {
                    Some(held(Given(u64::from(id.number))))
                }
            }
        };
        // Content of resources without a key, or begun in a font given directly it was not told
        // of, is walked each time.
        let fresh = match (scope, inherited) {
            (Some(key), Some(begun)) => {
                walked.insert(objects, (id.number, begun), iter::once(key.0).chain(rest))?
            }
            (None, _) | (_, None) => true,
        };
        if fresh {
            self.0.push(scope);
        }
        Ok(fresh)
    }

    /// The stream entered last is left.
    pub(super) fn leave(&mut self) {
        let _left: Option<Option<Given>> = self.0.pop();
    }

    /// The page `id` is walked.
    pub(super) fn page(&mut self, id: ObjectId) {
        self.0.clear();
        self.0.push(Some(Given(u64::from(id.number) | HELD)));
    }
}

/// The page's content streams an operation of its content lies in, by place (7.8.2).
#[derive(Clone, Copy)]
pub(super) struct Spanned {
    /// The one it begins in.
    pub first: usize,
    /// The one it ends in.
    pub last: usize,
    /// It is longer than [`LONGEST`], and no inline image.
    pub long: bool,
    /// It ran: it is not malformed (7.8.2).
    pub ran: bool,
    /// That one's data goes on after it.
    pub rest: bool,
}

/// How a stream walked is reached.
#[derive(Clone, Copy)]
pub(super) enum Via {
    /// As an annotation's appearance, no widget's, of the annotation by number, 0 where given
    /// directly (12.5.5).
    Appearance(u32),
    /// As a widget's appearance, a form field's, of the widget by number, 0 where given directly
    /// (12.7.4.3).
    Field(u32),
    /// As a Type 3 glyph (9.6.4).
    Glyph,
    /// As a soft mask's group (11.6.5.2).
    Mask,
    /// As a resource of this category (7.8.3).
    Resource(Category),
}

impl Via {
    /// How much deeper what is reached so nests, as the renderer counts.
    pub(super) const fn cost(self) -> u8 {
        match self {
            Self::Glyph | Self::Mask | Self::Resource(Category::Pattern) => 2,
            Self::Appearance(_) | Self::Field(_) | Self::Resource(_) => 1,
        }
    }
}

/// What a walk does with what it meets.
pub(super) trait Visit {
    /// The visit sets the colours; else the walk tells only patterns apart.
    const COLOURS: bool = false;

    /// Fonts other than Type 3 are read, their glyphs told.
    const GLYPHS: bool;

    /// A limit passed fails the walk, not doubt.
    const LIMITED: bool = false;

    /// The stream entered begins, its resources in scope, before its state is made the one it
    /// began with.
    ///
    /// # Errors
    ///
    /// The implementation's: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
    fn begin(&mut self, run: &mut Run<'_, '_>) -> Result<(), PdfError>;

    /// The page's content stream `stream` is read on from where `begun` tells, under the saved
    /// states `saved` (7.8.2).
    ///
    /// # Errors
    ///
    /// The implementation's: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
    fn contents(
        &mut self,
        run: &Run<'_, '_>,
        stream: &Resolved,
        left: (&[State], &Begun),
    ) -> Result<(), PdfError>;

    /// Content that cannot be read is met.
    fn doubt(&mut self);

    /// Whether `stream`, reached `via`, is walked under `matrix` with `resources`, null being
    /// its caller's, beginning in the font and patterns `inherited`, none where they cannot be
    /// told; one walked is left.
    ///
    /// # Errors
    ///
    /// The implementation's: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
    fn enter(
        &mut self,
        run: &Run<'_, '_>,
        streams: (&Resolved, &Resolved),
        placed: (Matrix, Option<Inherited>),
        via: Via,
    ) -> Result<bool, PdfError>;

    /// The image `found`, a stencil mask where `stencil`, is drawn under the current matrix.
    ///
    /// # Errors
    ///
    /// The implementation's: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
    fn image(&mut self, run: &Run<'_, '_>, found: &Resolved, stencil: bool)
    -> Result<(), PdfError>;

    /// An inline image is in the colour space resource `name` (8.9.7).
    ///
    /// # Errors
    ///
    /// The implementation's: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
    fn inline(&mut self, run: &Run<'_, '_>, name: &[u8]) -> Result<(), PdfError>;

    /// The patterns and fonts given directly it was told of.
    fn keys(&mut self) -> &mut Keys;

    /// The stream entered is walked.
    fn leave(&mut self);

    /// The operator `name` runs, of `operands` or none where too few, before the walk runs it.
    ///
    /// # Errors
    ///
    /// The implementation's: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
    fn operator(
        &mut self,
        run: &mut Run<'_, '_>,
        name: &[u8],
        operands: Option<&[Object]>,
    ) -> Result<(), PdfError>;

    /// The page `placed`, its id and dictionary as [`opened`] reads it, inheriting `inherited`,
    /// is walked: its content streams, then its annotations' appearances.
    ///
    /// # Errors
    ///
    /// The implementation's: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
    fn page(
        &mut self,
        job: &Job<'_>,
        placed: (ObjectId, &Object),
        inherited: &Rc<Inheritance>,
    ) -> Result<(), PdfError>;

    /// Text is shown in `font`, no Type 3 font where `code` is given: then its glyph of `code`.
    ///
    /// # Errors
    ///
    /// The implementation's: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
    fn shown(&mut self, job: &Job<'_>, font: &Font, code: Option<&Code>) -> Result<(), PdfError>;

    /// An operation of the page's content ran, lying in its content streams `spanned`; none: the
    /// content was read to its end.
    fn spanned(&mut self, spanned: Option<Spanned>);

    /// Whether the walk ends.
    fn stopped(&self) -> bool;
}

/// A stream walked.
struct Walking<'walk, 'page, V> {
    /// Where the operation read last begins.
    begun: u64,
    /// What lasts as long as the stream.
    frame: &'walk mut Frame,
    /// The page's content streams it is, where it is.
    listed: Option<Listed<'page>>,
    /// The operations run.
    ops: usize,
    /// What the walk does with what it meets.
    visit: &'walk mut V,
}

impl<V> content::Walker for Walking<'_, '_, V>
where
    V: Visit,
{
    type Stepped = Result<(), PdfError>;

    fn operation(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut Operations<'_>,
        named: (&[u8], &[Object]),
    ) -> Self::Stepped {
        step(run, self.visit, (self.frame, operations), named)
    }

    fn read(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut Operations<'_>,
        read: content::Read,
    ) -> Result<ControlFlow<()>, PdfError> {
        let job = run.job;
        // The renderer passes over a malformed operation.
        let malformed = read
            .as_ref()
            .is_err_and(|error| error.code() == ErrorCode::Malformed);
        let next = tolerated(job, self.visit, read, "7.8.2", content::UNREAD)?;
        self.begun = match next {
            Some(Some(name)) => begins(operations, name.bytes()),
            Some(None) | None => operations.begun(),
        };
        if let Some(page) = self.listed.as_mut() {
            // At the end every stream was read.
            let reached = match next {
                Some(None) => u64::MAX,
                Some(Some(_)) | None => operations.input().position(),
            };
            let runs = matches!(next, Some(Some(_)));
            let saved = &self.frame.saved;
            page.tell(
                run,
                self.visit,
                saved,
                (self.begun, reached, self.ops, runs),
            )?;
        }
        match next {
            Some(Some(_)) => Ok(ControlFlow::Continue(())),
            None if malformed => {
                // Its streams are rewritten together or not at all, as a long operation's are.
                if let Some(page) = self.listed.as_mut() {
                    let after = operations.input().position();
                    let spanned = page.spanned((self.begun, after), (true, false));
                    self.visit.spanned(Some(spanned));
                }
                Ok(ControlFlow::Continue(()))
            }
            Some(None) | None => Ok(ControlFlow::Break(())),
        }
    }

    fn stepped(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut Operations<'_>,
        name: &[u8],
        stepped: Self::Stepped,
    ) -> Result<ControlFlow<()>, PdfError> {
        let job = run.job;
        let _done: Option<()> = tolerated(job, self.visit, stepped, "7.8.2", content::UNRUN)?;
        if let Some(page) = self.listed.as_mut() {
            // An inline image's data may reach streams after.
            let (begun, after) = (self.begun, operations.input().position());
            page.tell(
                run,
                self.visit,
                &self.frame.saved,
                (begun, after, self.ops, true),
            )?;
            let long = name != b"BI" && after.saturating_sub(begun) > LONGEST;
            self.visit
                .spanned(Some(page.spanned((begun, after), (long, true))));
        }
        self.ops = self.ops.saturating_add(1);
        Ok(ControlFlow::Continue(()))
    }
}

/// Walks the appearance streams of the annotation `annotated`, each placed on its `Rect` (12.5.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged content or objects, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, and the visit's.
fn appearances<V>(
    run: &mut Run<'_, '_>,
    visit: &mut V,
    annotated: &Resolved,
) -> Result<(), PdfError>
where
    V: Visit,
{
    let job = run.job;
    let number = annotated.id().map_or(0, |id| id.number);
    let annotation = annotated.value();
    let all = data::entry(job, annotation, b"AP")?;
    if matches!(*all.value(), Object::Null) {
        return Ok(());
    }
    let Some(rectangle) = data::numbers(job, annotation, b"Rect")? else {
        // Where another viewer draws it is unknown (12.5.2).
        visit.doubt();
        return Ok(());
    };
    let kind = data::entry(job, annotation, b"Subtype")?;
    let via = if data::name(kind.value()) == Some(b"Widget".as_slice()) {
        Via::Field(number)
    } else {
        Via::Appearance(number)
    };
    let onto = Matrix::identity().extent(rectangle);
    for key in [b"N".as_slice(), b"R", b"D"] {
        let found = data::entry(job, all.value(), key)?;
        let mut streams = Vec::new();
        if matches!(*found.value(), Object::Stream(..)) {
            streams.push(found);
        } else if let Some(states) = data::pairs(found.value()) {
            for pair in states {
                job.spend(1)?;
                let state = data::resolve(job, &pair.1)?;
                if matches!(*state.value(), Object::Stream(..)) {
                    streams.push(state);
                }
            }
        } else {
            // None.
        }
        for stream in streams {
            let owner = stream.value();
            let matrix = data::matrix(job, owner, b"Matrix")?;
            let bounds =
                data::numbers(job, owner, b"BBox")?.ok_or_else(|| job.objects.malformed())?;
            let Some(placed) = placement(matrix.extent(bounds), onto) else {
                continue;
            };
            let resources = data::entry(job, owner, b"Resources")?;
            let walked = (&stream, matrix.then(&placed), resources);
            nested(run, visit, walked, via)?;
        }
    }
    Ok(())
}

/// The parameters of the `ExtGState` dictionary `found` set in turn, its soft mask's group
/// walked where it is set (8.4.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] where `found` is no dictionary, or under strict for a parameter that cannot be set, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, and the visit's.
fn applied<V>(run: &mut Run<'_, '_>, visit: &mut V, found: &Resolved) -> Result<(), PdfError>
where
    V: Visit,
{
    let job = run.job;
    let entries = data::pairs(found.value()).ok_or_else(|| job.objects.malformed())?;
    for pair in entries {
        job.spend(1)?;
        let done = match pair.0.as_slice() {
            b"SMask" => soft(run, visit, &pair.1),
            b"Font" if V::GLYPHS => state::parameter(run, found.id(), &pair.0, &pair.1)
                .and_then(|()| told(run, visit, &pair.1)),
            b"Font" => stated(run, found.id(), &pair.1).and_then(|()| told(run, visit, &pair.1)),
            _ => state::parameter(run, found.id(), &pair.0, &pair.1),
        };
        let message = "a graphics state parameter is malformed";
        let _set: Option<()> = tolerated(job, visit, done, "8.4.5", message)?;
    }
    Ok(())
}

/// Where the operation `name` `operations` read last begins, as an operation replaced is
/// measured: an inline image at its `BI`, which takes no operands (8.9.7).
pub(super) fn begins(operations: &mut Operations<'_>, name: &[u8]) -> u64 {
    if name == b"BI" {
        operations.input().position().saturating_sub(2)
    } else {
        operations.begun()
    }
}

/// A colour operator `name` where the visit sets no colours.
///
/// The pattern `found` it selects told apart from a colour; where `Pattern` is selected, a colour
/// setter not `named` with a pattern's name changes nothing, as the renderer rejects it (8.6.8,
/// 8.7.2).
fn chosen(run: &mut Run<'_, '_>, name: &[u8], (found, named): (Option<Resolved>, bool)) {
    let stroking = name.first().is_some_and(u8::is_ascii_uppercase);
    let selected = if stroking {
        &run.state.stroke_space
    } else {
        &run.state.fill_space
    };
    let rejected = matches!(*selected, Selected::Pattern(_))
        && matches!(name, b"sc" | b"SC" | b"scn" | b"SCN")
        && !named;
    if run.locked_color || rejected {
        return;
    }
    let (paint, space) = match found {
        Some(pattern) => {
            let made = Patterned {
                color: None,
                parent: run.state.parent.clone(),
                pattern: pattern.id().map_or(pattern, data::reference),
            };
            (Fill::Pattern(Rc::new(made)), Selected::Pattern(None))
        }
        // Kept as it is where the rendering intent changes (8.6.5.8).
        None => (Fill::None, Selected::Lost),
    };
    let state = &mut run.state;
    if stroking {
        (state.stroke, state.stroke_space) = (paint, space);
    } else {
        (state.fill, state.fill_space) = (paint, space);
    }
}

/// The first 128 bits of the SHA-256 digest of `bytes`.
fn digest(bytes: &[u8]) -> u128 {
    sha256(bytes)
        .iter()
        .take(16)
        .fold(0_u128, |sum, &byte| sum.wrapping_shl(8) | u128::from(byte))
}

/// Walks all content of the document of `store` and `overlay` with `visit`, each page with a
/// render's work in `bounds`.
///
/// What cannot be walked is doubt, as is a limit passed unless [`Visit::LIMITED`]. `progress` may
/// cancel.
///
/// # Errors
///
/// [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, under [`Visit::LIMITED`] [`ErrorCode::LimitExceeded`] past a limit, and the visit's other errors.
pub(super) fn document<V>(
    (store, bounds): (&Arc<Store>, &Bounds),
    overlay: &Arc<Overlay>,
    progress: Option<&dyn Progress>,
    visit: &mut V,
) -> Result<(), PdfError>
where
    V: Visit,
{
    let doubted = |error: &PdfError| {
        doubtful(error) && !(V::LIMITED && error.code() == ErrorCode::LimitExceeded)
    };
    let unbounded = store.objects(OPERATION);
    let restored = Restored::new(bounds);
    let most = work(unbounded);
    let pace = Pace::new(bounds, overlay, progress, (most, OPERATION));
    pace.height.set(u64::from(overlay.next().saturating_sub(1)));
    let objects = unbounded.within(bounds).paced(&pace);
    let mut leaves = match Leaves::new(objects, overlay) {
        Err(error) if doubted(&error) => {
            visit.doubt();
            return Ok(());
        }
        other => other?,
    };
    let (mut nodes, mut first) = (Nodes::default(), true);
    while !visit.stopped() {
        let next = match leaves.next(objects, overlay) {
            Err(error) if doubted(&error) => {
                visit.doubt();
                break;
            }
            other => other?,
        };
        let Some(id) = next else {
            break;
        };
        // Between pages, however little each holds.
        if !mem::take(&mut first) {
            pace.report()?;
        }
        bounds.work.set(most);
        pace.checkpoint.set(most.saturating_sub(WORK_STEP));
        bounds.room.set(Some(objects.spare()));
        match page(&job(objects, overlay, &pace), visit, id, &mut nodes) {
            Err(error) if doubted(&error) => visit.doubt(),
            other => other?,
        }
    }
    if leaves.stale(objects) {
        visit.doubt();
    }
    drop(restored);
    Ok(())
}

/// `Tf`: a font is set, unless only Type 3 fonts are read and it is none, and `visit` told of
/// one given directly (9.6.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged operand or object, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
fn font<V>(
    run: &mut Run<'_, '_>,
    visit: &mut V,
    frame: &mut Frame,
    operands: &[Object],
) -> Result<(), PdfError>
where
    V: Visit,
{
    if V::GLYPHS {
        state::operator(run, &mut frame.saved, b"Tf", operands)?;
    } else {
        procedural(run, operands)?;
    }
    let job = run.job;
    if let Some(set) = run.state.text.font.as_ref()
        && visit.keys().font(Some(set)).is_none()
    {
        let (scope, key) = (&run.scope, name_operand(job, operands, 0)?);
        let read = || data::named(job, scope, Category::Font, key);
        visit.keys().named(job, set, (scope, key), read)?;
    }
    Ok(())
}

/// The resources `node` gives itself, as the renderer reads them, and what its `Resources` entry
/// refers to, none where it gives them directly; none where it gives none (7.7.3.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or for references that do not end, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
fn given(
    objects: Objects<'_>,
    overlay: &Overlay,
    node: &Object,
) -> Result<Option<(Object, Option<ObjectId>)>, PdfError> {
    let (found, referred) =
        overlay.ended(objects, node.get(b"Resources").unwrap_or(Object::Null))?;
    if matches!(found, Object::Null) {
        return Ok(None);
    }
    Ok(Some((found, referred)))
}

/// `gs`: its parameters in turn, its soft mask's group walked where it is set (8.4.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged content or objects, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, and the visit's.
fn graphics<V>(run: &mut Run<'_, '_>, visit: &mut V, key: &[u8]) -> Result<(), PdfError>
where
    V: Visit,
{
    let job = run.job;
    let Some(found) = data::named(job, &run.scope, Category::ExtGState, key)? else {
        return Ok(());
    };
    applied(run, visit, &found)
}

/// Walks `stream`, of `id`, reached `via`, under `matrix` with `resources`, null being its
/// caller's.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged content or objects, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, and the visit's.
fn inside<V>(
    run: &mut Run<'_, '_>,
    visit: &mut V,
    (stream, id, matrix, resources): (&Resolved, ObjectId, Matrix, Resolved),
    via: Via,
) -> Result<(), PdfError>
where
    V: Visit,
{
    let job = run.job;
    job.spend(job::NESTING_WORK)?;
    let opened = data::open(job, &mut run.caches.streams, stream)?;
    let given = Some(&resources).filter(|found| !matches!(*found.value(), Object::Null));
    interpret::enter(
        run,
        (matrix, given),
        (Some((id, "8.10.1")), via.cost()),
        |inside| {
            visit.begin(inside)?;
            let mut frame = Frame::new(inside, matches!(via, Via::Glyph), id.number);
            walk(inside, visit, opened, (&mut frame, None))
        },
    )
}

/// A job of `objects` and `overlay` that paints nothing, paced by `pace`.
pub(super) fn job<'job>(
    objects: Objects<'job>,
    overlay: &Arc<Overlay>,
    pace: &'job Pace<'job>,
) -> Job<'job> {
    Job {
        area: Area::default(),
        beside: Cell::new(0),
        damaged: Cell::new(false),
        device: Matrix::identity(),
        known: RefCell::default(),
        lent: RefCell::default(),
        objects,
        overlay: Reading::new(overlay),
        pace,
        page: Area::default(),
        planes: Planes::new(true, objects.operation()),
        refused: Cell::new(false),
        sharing: Cell::new(false),
        usage: RenderUsage::Display,
        work: pace.work,
    }
}

/// Keeps `value` as `made` tells it in `held`, those let go dropped where there is no room.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past the policy's objects.
fn keep<T>(
    job: &Job<'_>,
    held: &mut Vec<(Weak<T>, Given)>,
    value: &Rc<T>,
    made: Given,
) -> Result<(), PdfError> {
    if held.len() == held.capacity() {
        held.retain(|entry| entry.0.strong_count() > 0);
    }
    counted(job.objects, held.len())?;
    held.push((Rc::downgrade(value), made));
    Ok(())
}

/// Walks `stream` reached `via` under `matrix` with `resources`, null being its caller's,
/// where `visit` asks; content too deep or within itself is doubt.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged content or objects, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, and the visit's.
fn nested<V>(
    run: &mut Run<'_, '_>,
    visit: &mut V,
    (stream, matrix, resources): (&Resolved, Matrix, Resolved),
    via: Via,
) -> Result<(), PdfError>
where
    V: Visit,
{
    let Some(id) = stream.id() else {
        return Ok(());
    };
    let inherited = visit.keys().inherited(run.job, &run.state)?;
    if !visit.enter(run, (stream, &resources), (matrix, inherited), via)? {
        return Ok(());
    }
    let result = if run.depth >= job::NESTING || run.active.iter().any(|entry| entry.0 == id) {
        visit.doubt();
        Ok(())
    } else {
        inside(run, visit, (stream, id, matrix, resources), via)
    };
    visit.leave();
    result
}

/// The entries `keys` of the page or page tree node `id` of `objects` and `overlay`, as the
/// renderer reads a page.
///
/// Where `overlay` holds no change, in place, the others passed over unread, so a large one takes
/// no memory; else the whole node (7.3.7, 7.7.3.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or for references that do not end, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
fn opened(
    objects: Objects<'_>,
    overlay: &Overlay,
    id: ObjectId,
    keys: &[&[u8]],
) -> Result<Object, PdfError> {
    if overlay.is_changed() {
        return overlay.resolve(objects, id);
    }
    let at = objects.dictionary(Some(Value::Reference(id)))?;
    Ok(Object::Dictionary(objects.owned_entries(id, at, keys)?))
}

/// The resources the page `id` of `objects` and `overlay` gives itself, read in place as the
/// renderer reads them; null for none (7.7.3.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or for references that do not end, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
pub(super) fn own(
    objects: Objects<'_>,
    overlay: &Overlay,
    id: ObjectId,
) -> Result<Object, PdfError> {
    let page = opened(objects, overlay, id, &NODE)?;
    Ok(given(objects, overlay, &page)?.map_or(Object::Null, |found| found.0))
}

/// Walks the page `id` with the resources it inherits, what page tree nodes give kept in `nodes`
/// (7.7.3.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged content or objects, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, and the visit's.
fn page<V>(job: &Job<'_>, visit: &mut V, id: ObjectId, nodes: &mut Nodes) -> Result<(), PdfError>
where
    V: Visit,
{
    let (objects, reading) = (job.objects, &*job.overlay);
    let found = data::made(job, opened(objects, reading, id, &PAGE)?, Some(id))?;
    let dictionary = found.value();
    let inherited = resources(objects, reading, (id, dictionary), nodes)?;
    visit.page(job, (id, dictionary), &inherited)?;
    // Moved where nothing else holds them.
    let given = Rc::try_unwrap(inherited)
        .map_or_else(|shared| shared.resources.clone(), |owned| owned.resources);
    let resources = data::made(job, given, None)?;
    let items: Rc<[Object]> = Rc::from(display::streams(
        objects,
        reading,
        Some(data::stored(dictionary, b"Contents").clone()),
    )?);
    let mut caches = Caches::default();
    let mut surface = Surface::new(job, Area::default(), None)?;
    let mut run = Run {
        active: Vec::new(),
        caches: &mut caches,
        depth: 0,
        hidden: 0,
        job,
        locked_color: false,
        scope: Rc::new(Scope::new(resources)),
        state: State::new(Matrix::identity(), Area::default()),
        surface: &mut surface,
    };
    read(&mut run, visit, dictionary, &items)
}

/// Paints with the fill and the stroke as `which` tells, a shading pattern's `ExtGState` set
/// (8.7.4.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] only under strict, else doubt, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, and the visit's.
fn painted<V>(run: &mut Run<'_, '_>, visit: &mut V, which: [bool; 2]) -> Result<(), PdfError>
where
    V: Visit,
{
    let job = run.job;
    for (paints, stroking) in which.into_iter().zip([false, true]) {
        if paints {
            let done = shaded(run, visit, stroking);
            let _done: Option<()> = tolerated(job, visit, done, "8.7", "a pattern cannot be used")?;
        }
    }
    Ok(())
}

/// Whether the operator `name` paints with the fill and with the stroke of `state`, an inline
/// image taken for a mask; a Type 3 font's glyphs paint as they are walked (8.5.3, 9.3.6).
pub(super) fn painting(name: &[u8], state: &State) -> [bool; 2] {
    let procedural = state
        .text
        .font
        .as_ref()
        .is_some_and(|font| font.procedures().is_some());
    match name {
        b"BI" | b"f" | b"F" | b"f*" => [true, false],
        b"s" | b"S" => [false, true],
        b"b" | b"B" | b"b*" | b"B*" => [true; 2],
        b"'" | b"\"" | b"Tj" | b"TJ" if !procedural => {
            let mode = state.text.mode;
            [matches!(mode, 0 | 2 | 4 | 6), matches!(mode, 1 | 2 | 5 | 6)]
        }
        _ => [false; 2],
    }
}

/// `scn` or `SCN` of the pattern `found`, the stroke's where `stroking`: a tiling pattern's
/// cell walked from the state the stream it is in began with, in the colour set where uncoloured
/// (8.7.3.1).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged content or objects, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, and the visit's.
fn pattern<V>(
    run: &mut Run<'_, '_>,
    visit: &mut V,
    found: &Resolved,
    stroking: bool,
) -> Result<(), PdfError>
where
    V: Visit,
{
    let job = run.job;
    let Some(begun) = run.state.parent.as_deref() else {
        return Ok(());
    };
    if !matches!(*found.value(), Object::Stream(..)) {
        return Ok(());
    }
    let matrix = data::matrix(job, found.value(), b"Matrix")?.then(&begun.matrix);
    let resources = data::entry(job, found.value(), b"Resources")?;
    if matches!(*resources.value(), Object::Null) {
        // The renderer reads it with the resources where it fills (8.7.3.1).
        visit.doubt();
    }
    let kind = data::entry(job, found.value(), b"PaintType")?;
    let uncoloured = matches!(*kind.value(), Object::Integer(2));
    // An uncoloured one's colour, where the walk sets colours.
    let paint = if stroking {
        &run.state.stroke
    } else {
        &run.state.fill
    };
    let color = match *paint {
        Fill::Pattern(ref chosen) if uncoloured => chosen.color,
        Fill::None | Fill::Pattern(_) | Fill::Solid(_) => None,
    };
    let cell = tiling::starting(begun, color, (matrix, Area::default()));
    let caller = mem::replace(&mut run.state, cell);
    // An uncoloured one's colours stay (8.7.3.3).
    let locked = mem::replace(&mut run.locked_color, uncoloured);
    let via = Via::Resource(Category::Pattern);
    let result = nested(run, visit, (found, matrix, resources), via);
    (run.state, run.locked_color) = (caller, locked);
    result
}

/// `Tf` of `operands` where only Type 3 fonts are read: a font is set unless it is none
/// (9.6.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged operand or object, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
pub(super) fn procedural(run: &mut Run<'_, '_>, operands: &[Object]) -> Result<(), PdfError> {
    let job = run.job;
    let key = name_operand(job, operands, 0)?;
    if let Some(found) = data::named(job, &run.scope, Category::Font, key)?
        && type3(job, &found)?
    {
        return state::operator(run, &mut Vec::new(), b"Tf", operands);
    }
    run.state.text.font = None;
    Ok(())
}

/// Walks the page `dictionary` of `run`: its content streams `items` as one, then its
/// annotations' appearances (7.8.2, 12.5.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged `Annots`, or under strict for damaged content, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, and the visit's.
fn read<V>(
    run: &mut Run<'_, '_>,
    visit: &mut V,
    dictionary: &Object,
    items: &Rc<[Object]>,
) -> Result<(), PdfError>
where
    V: Visit,
{
    let job = run.job;
    // Each page's content begins in the same state.
    let mut frame = Frame::new(run, false, 0);
    let track = RefCell::new(Track::default());
    let parts = Box::new(Joined::tracked(job, (items, 0), &track));
    let listed = Listed {
        first: None,
        found: None,
        items,
        told: 0,
        track: &track,
    };
    walk(run, visit, parts, (&mut frame, Some(listed)))?;
    if track.into_inner().unopened {
        visit.doubt();
    }
    let annotations = data::entry(job, dictionary, b"Annots")?;
    for item in data::items(annotations.value()).unwrap_or_default() {
        job.spend(job::NESTING_WORK)?;
        run.state = State::new(Matrix::identity(), Area::default());
        let done =
            data::resolve(job, item).and_then(|annotation| appearances(run, visit, &annotation));
        let message = "an annotation or its appearance is malformed";
        let _done: Option<()> = tolerated(job, visit, done, "12.5.5", message)?;
    }
    Ok(())
}

/// What the page `id`, `page`, as [`opened`] reads it with [`NODE`], inherits, as the renderer
/// reads it.
///
/// None past the depth it reads, a deviation. What page tree nodes give is kept in `nodes`, each
/// node read once (7.7.3.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged node, or under strict for a cycle, [`ErrorCode::LimitExceeded`] past a limit, as [`Nodes::descend`], or under strict past the depth limit, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
fn resources(
    objects: Objects<'_>,
    overlay: &Overlay,
    (id, page): (ObjectId, &Object),
    nodes: &mut Nodes,
) -> Result<Rc<Inheritance>, PdfError> {
    let (mut number, mut node) = (id.number, None);
    let mut visited = BTreeSet::from([id.number]);
    // The nodes read, the nearest first.
    let mut read = Vec::new();
    for level in 0..=objects.depth_limit() {
        let current = node.as_ref().unwrap_or(page);
        if let Some((resources, referred)) = given(objects, overlay, current)? {
            // The object holding their entries: theirs where referred to, else the node's.
            let made = Rc::new(Inheritance {
                holder: referred.map_or(number, |found| found.number),
                own: read.is_empty(),
                referred,
                resources,
            });
            nodes.descend(objects, (None, &read), &made)?;
            return Ok(made);
        }
        let Object::Reference(parent) = *data::stored(current, b"Parent") else {
            let made = Rc::new(Inheritance::none());
            nodes.descend(objects, (None, &read), &made)?;
            return Ok(made);
        };
        // A tree has no cycle: an ancestor met again ends the walk.
        if !visited.insert(parent.number) {
            objects.deviation("7.7.3.4", display::CYCLE, None, None)?;
            return Ok(Rc::new(Inheritance::none()));
        }
        if let Some(at) = nodes.find(parent.number)
            && let Some(&(_, ref found, levels, _)) = nodes.0.get(at)
        {
            // What gives them lies deeper than the renderer reads.
            if level.saturating_add(levels) >= objects.depth_limit() {
                break;
            }
            let known = Rc::clone(found);
            nodes.descend(objects, (Some(at), &read), &known)?;
            return Ok(known);
        }
        read.push(parent.number);
        (number, node) = (
            parent.number,
            Some(opened(objects, overlay, parent, &NODE)?),
        );
    }
    if objects.strict() {
        return Err(PdfError::new(ErrorCode::LimitExceeded, OPERATION));
    }
    objects.deviation("7.7.3.4", DEEP, None, None)?;
    Ok(Rc::new(Inheritance::none()))
}

/// Paints with the fill, or the stroke where `stroking`: a shading pattern's `ExtGState` set
/// from the state of the content that selected it, as the renderer sets it (8.7.4.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged content or objects, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, and the visit's.
fn shaded<V>(run: &mut Run<'_, '_>, visit: &mut V, stroking: bool) -> Result<(), PdfError>
where
    V: Visit,
{
    let job = run.job;
    let paint = if stroking {
        &run.state.stroke
    } else {
        &run.state.fill
    };
    let Fill::Pattern(ref chosen) = *paint else {
        return Ok(());
    };
    let (Some(parent), pattern) = (chosen.parent.clone(), chosen.pattern.clone()) else {
        return Ok(());
    };
    let found = data::followed(job, &pattern)?;
    let kind = data::entry(job, found.value(), b"PatternType")?;
    let parameters = data::entry(job, found.value(), b"ExtGState")?;
    if !matches!(*kind.value(), Object::Integer(2)) || matches!(*parameters.value(), Object::Null) {
        return Ok(());
    }
    let matrix = data::matrix(job, found.value(), b"Matrix")?.then(&parent.matrix);
    let saved = Box::new(run.state.clone());
    parent.hand_down(&mut run.state);
    run.state.matrix = matrix;
    let inner = run.active.split_off(parent.active.min(run.active.len()));
    let depth = run.depth;
    run.depth = depth.saturating_add(1);
    let result = applied(run, visit, &parameters);
    run.depth = depth;
    run.active.extend(inner);
    run.state = *saved;
    result
}

/// A text showing operator `name`: each glyph told, or of a Type 3 font walked where it is
/// drawn (9.4.3, 9.6.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged content or objects, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, and the visit's.
fn shown<V>(
    run: &mut Run<'_, '_>,
    visit: &mut V,
    frame: &mut Frame,
    name: &[u8],
    operands: &[Object],
) -> Result<(), PdfError>
where
    V: Visit,
{
    let job = run.job;
    if matches!(name, b"'" | b"\"")
        && let Some(block) = frame.text.as_mut()
    {
        text::operator(run, block, b"T*", &[])?;
    }
    let Some(font) = run.state.text.font.as_ref().map(Rc::clone) else {
        return Ok(());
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
    visit.shown(job, &font, None)?;
    let placed = frame.text.as_ref().map(Block::matrix);
    for bytes in strings {
        let mut rest = bytes;
        while !rest.is_empty() {
            job.spend(GLYPH_WORK)?;
            let Some(code) = font.next(job, rest)? else {
                break;
            };
            rest = rest.get(code.length.max(1)..).unwrap_or_default();
            let Some(procedures) = font.procedures() else {
                visit.shown(job, &font, Some(&code))?;
                continue;
            };
            let (Some(id), Some(at)) = (procedures.stream(code.selector), placed.as_ref()) else {
                continue;
            };
            let matrix = procedures
                .matrix()
                .then(&text::scaled(&run.state.text, code.origin))
                .then(at)
                .then(&run.state.matrix);
            let stream = data::resolved(job, Object::Reference(id))?;
            let resources = match procedures.resources() {
                Some(found) => found.clone(),
                None => data::made(job, Object::Null, None)?,
            };
            nested(run, visit, (&stream, matrix, resources), Via::Glyph)?;
        }
    }
    Ok(())
}

/// The soft mask `value`: its group walked under the current matrix, in colours of its own
/// (11.6.5.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged content or objects, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, and the visit's.
fn soft<V>(run: &mut Run<'_, '_>, visit: &mut V, value: &Object) -> Result<(), PdfError>
where
    V: Visit,
{
    let job = run.job;
    let mask = data::resolve(job, value)?;
    let group = data::entry(job, mask.value(), b"G")?;
    if !matches!(*group.value(), Object::Stream(..)) {
        return Ok(());
    }
    let matrix = data::matrix(job, group.value(), b"Matrix")?.then(&run.state.matrix);
    let resources = data::entry(job, group.value(), b"Resources")?;
    let locked = mem::replace(&mut run.locked_color, false);
    let result = nested(run, visit, (&group, matrix, resources), Via::Mask);
    run.locked_color = locked;
    result
}

/// The `ExtGState` font `listed`, of the dictionary `source`, where only Type 3 fonts are read: set
/// as `Tf` sets it there (8.4.5, 9.6.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged operand or object, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
pub(super) fn stated(
    run: &mut Run<'_, '_>,
    source: Option<ObjectId>,
    listed: &Object,
) -> Result<(), PdfError> {
    let job = run.job;
    let found = data::resolve(job, listed)?;
    if let Some(first) = data::items(found.value()).and_then(<[Object]>::first)
        && type3(job, &data::resolve(job, first)?)?
    {
        return state::parameter(run, source, b"Font", listed);
    }
    if !matches!(*found.value(), Object::Null) {
        run.state.text.font = None;
    }
    Ok(())
}

/// Runs the operator `name` as far as the walk needs, `visit` told of it first.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged content or objects, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, and the visit's.
fn step<V>(
    run: &mut Run<'_, '_>,
    visit: &mut V,
    (frame, operations): (&mut Frame, &mut Operations<'_>),
    (name, operands): (&[u8], &[Object]),
) -> Result<(), PdfError>
where
    V: Visit,
{
    let job = run.job;
    let taken = takes(name, operands);
    visit.operator(run, name, taken)?;
    let Some(given) = taken else {
        return Ok(());
    };
    match name {
        b"q" | b"Q" | b"cm" | b"ri" | b"Tc" | b"TL" | b"Tr" | b"Ts" | b"Tw" | b"Tz" => {
            state::operator(run, &mut frame.saved, name, given)?;
        }
        b"Tf" => font(run, visit, frame, given)?,
        // In the glyph's own stream only, as the renderer takes it (9.6.4).
        b"d1" if frame.glyph => run.locked_color = true,
        b"BT" => frame.text = Some(text::begin(run, (None, 0))?),
        b"ET" => frame.text = None,
        b"T*" | b"Td" | b"TD" | b"Tm" => {
            if let Some(block) = frame.text.as_mut() {
                text::operator(run, block, name, given)?;
            }
        }
        b"'" | b"\"" | b"Tj" | b"TJ" => shown(run, visit, frame, name, given)?,
        b"BI" => {
            if let Some(named) = inline::pass(run, operations)? {
                visit.inline(run, &named)?;
            }
        }
        b"Do" => xobject(run, visit, name_operand(job, given, 0)?)?,
        b"gs" => graphics(run, visit, name_operand(job, given, 0)?)?,
        b"cs" | b"CS" | b"g" | b"G" | b"k" | b"K" | b"rg" | b"RG" => {
            if !V::COLOURS {
                chosen(run, name, (None, false));
            }
        }
        // `sc` and `SC` as the renderer takes them: like `scn` and `SCN` (8.6.8).
        b"sc" | b"SC" | b"scn" | b"SCN" => {
            let key = given.last().and_then(data::name);
            let found = match key {
                Some(listed) => data::named(job, &run.scope, Category::Pattern, listed)?,
                None => None,
            };
            if !V::COLOURS {
                chosen(run, name, (found.clone(), key.is_some()));
            }
            if let Some(held) = found {
                pattern(run, visit, &held, matches!(name, b"SC" | b"SCN"))?;
            }
        }
        _ => {}
    }
    // Once an inline image's data is read past.
    painted(run, visit, painting(name, &run.state))
}

/// Tells `visit` of the font the `ExtGState` entry `listed` set where given directly (8.4.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged operand or object, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
fn told<V>(run: &Run<'_, '_>, visit: &mut V, listed: &Object) -> Result<(), PdfError>
where
    V: Visit,
{
    let job = run.job;
    let Some(set) = run.state.text.font.as_ref() else {
        return Ok(());
    };
    if visit.keys().font(Some(set)).is_some() {
        return Ok(());
    }
    let found = data::resolve(job, listed)?;
    if let Some(first) = data::items(found.value()).and_then(<[Object]>::first) {
        visit
            .keys()
            .note(job, set, data::resolve(job, first)?.value())?;
    }
    Ok(())
}

/// The value of `result` as [`Job::tolerate`] gives it, references that do not end tolerated too;
/// one tolerated is doubt.
///
/// # Errors
///
/// `result`'s error, but [`ErrorCode::Malformed`] only under strict and none for references that do not end; recording a warning fails as [`Job::spend`] does: [`ErrorCode::LimitExceeded`] once the work runs out, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
fn tolerated<T, V>(
    job: &Job<'_>,
    visit: &mut V,
    result: Result<T, PdfError>,
    clause: &'static str,
    message: &'static str,
) -> Result<Option<T>, PdfError>
where
    V: Visit,
{
    let kept = match result {
        Err(error) if error.is_unended() => None,
        other => job.tolerate(other, clause, message)?,
    };
    if kept.is_none() {
        visit.doubt();
    }
    Ok(kept)
}

/// Whether `font` is a Type 3 font (9.6.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed.
fn type3(job: &Job<'_>, font: &Resolved) -> Result<bool, PdfError> {
    let kind = data::entry(job, font.value(), b"Subtype")?;
    Ok(data::name(kind.value()) == Some(b"Type3".as_slice()))
}

/// Walks the content `data` in `frame`, telling `visit` where the page's content streams
/// `listed` it is lie (7.8.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged content only under strict, else doubt, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, and the visit's.
fn walk<V>(
    run: &mut Run<'_, '_>,
    visit: &mut V,
    data: Box<dyn Pull + '_>,
    (frame, listed): (&mut Frame, Option<Listed<'_>>),
) -> Result<(), PdfError>
where
    V: Visit,
{
    let mut operations = content::read(run.job, data);
    let mut walking = Walking {
        begun: 0,
        frame,
        listed,
        ops: 0,
        visit,
    };
    content::drive(run, &mut operations, &mut walking)?;
    if walking.listed.is_some() {
        walking.visit.spanned(None);
    }
    Ok(())
}

/// Runs `task` in a job of `objects` and `overlay` that paints nothing, with a render's work, in
/// the bounds `objects` reads under where it has them; `progress` may cancel.
///
/// # Errors
///
/// Only those of `task`.
pub(super) fn within<T, F>(
    objects: Objects<'_>,
    overlay: &Arc<Overlay>,
    progress: Option<&dyn Progress>,
    task: F,
) -> Result<T, PdfError>
where
    F: FnOnce(&Job<'_>) -> Result<T, PdfError>,
{
    working((objects, work(objects)), overlay, progress, task)
}

/// A render's work for a stream of `objects`.
pub(super) fn work(objects: Objects<'_>) -> u64 {
    let decoded = objects.decoded_limit();
    allowed(
        objects,
        work_limit(objects, 0).saturating_add(decoded.saturating_mul(2)),
    )
}

/// [`within`], with `units` of work.
///
/// # Errors
///
/// Only those of `task`.
pub(super) fn working<T, F>(
    (objects, units): (Objects<'_>, u64),
    overlay: &Arc<Overlay>,
    progress: Option<&dyn Progress>,
    task: F,
) -> Result<T, PdfError>
where
    F: FnOnce(&Job<'_>) -> Result<T, PdfError>,
{
    let own = Bounds::default();
    let bounds = objects.bounds().unwrap_or(&own);
    let restored = Restored::new(bounds);
    let pace = Pace::new(bounds, overlay, progress, (units, objects.operation()));
    let paced = objects.within(bounds).paced(&pace);
    if let Some(found) = bounds.room.get() {
        // Within a job, what it and those around it hold: all but the room it found.
        let around = paced.spare().saturating_add(bounds.enclosing.get());
        bounds.enclosing.set(around.saturating_sub(found));
    }
    bounds.room.set(Some(paced.spare()));
    let made = job(paced, overlay, &pace);
    // What the save's changes keep for reuse gives way to it.
    if let Some(reused) = bounds.reused.borrow().as_ref().and_then(Weak::upgrade) {
        lent::offer(&made, &reused);
    }
    let result = task(&made);
    drop(made);
    drop(restored);
    result
}

/// `Do` of the `XObject` resource `key` (8.8).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged content or objects, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Unsupported`] for a filter it lacks, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] if progress cancels, [`ErrorCode::StaleHandle`] if the document changed, and the visit's.
fn xobject<V>(run: &mut Run<'_, '_>, visit: &mut V, key: &[u8]) -> Result<(), PdfError>
where
    V: Visit,
{
    let job = run.job;
    let Some(found) = data::named(job, &run.scope, Category::XObject, key)? else {
        return Ok(());
    };
    let kind = data::entry(job, found.value(), b"Subtype")?;
    match data::name(kind.value()) {
        Some(name) if name == b"Image" => {
            let masking = data::entry(job, found.value(), b"ImageMask")?;
            let stencil = matches!(*masking.value(), Object::Boolean(true));
            // One in colour where colour may not be given is not drawn (8.7.3.3).
            if run.locked_color && !stencil {
                return Ok(());
            }
            visit.image(run, &found, stencil)?;
            // A stencil mask paints with the fill (8.9.6.2).
            painted(run, visit, [stencil, false])
        }
        Some(name) if name == b"Form" => {
            let matrix = data::matrix(job, found.value(), b"Matrix")?.then(&run.state.matrix);
            let resources = data::entry(job, found.value(), b"Resources")?;
            let via = Via::Resource(Category::XObject);
            nested(run, visit, (&found, matrix, resources), via)
        }
        Some(_) | None => Ok(()),
    }
}
