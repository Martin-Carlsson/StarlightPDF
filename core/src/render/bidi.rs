//! Bidirectional text (UAX #9, Unicode 16.0).

use core::{iter, mem};

use crate::PdfError;
use crate::render::job::Job;
use crate::store::Held;

/// Each class, at its index in `TABLE`.
static CLASSES: [Class; 23] = [
    Class::ArabicLetter,
    Class::ArabicNumber,
    Class::BoundaryNeutral,
    Class::CommonSeparator,
    Class::EuropeanNumber,
    Class::EuropeanSeparator,
    Class::EuropeanTerminator,
    Class::FirstStrongIsolate,
    Class::LeftToRight,
    Class::LeftToRightEmbedding,
    Class::LeftToRightIsolate,
    Class::LeftToRightOverride,
    Class::NonspacingMark,
    Class::OtherNeutral,
    Class::ParagraphSeparator,
    Class::PopDirectionalFormat,
    Class::PopDirectionalIsolate,
    Class::RightToLeft,
    Class::RightToLeftEmbedding,
    Class::RightToLeftIsolate,
    Class::RightToLeftOverride,
    Class::SegmentSeparator,
    Class::WhiteSpace,
];

/// The classes the rules tell apart: S is as B, any other as ON.
const KINDS: [Class; 12] = [
    Class::ArabicLetter,
    Class::ArabicNumber,
    Class::CommonSeparator,
    Class::EuropeanNumber,
    Class::EuropeanSeparator,
    Class::EuropeanTerminator,
    Class::LeftToRight,
    Class::NonspacingMark,
    Class::OtherNeutral,
    Class::ParagraphSeparator,
    Class::RightToLeft,
    Class::WhiteSpace,
];

/// Room for every [`Place`]: at most 43.
const PLACES: usize = 64;

/// The most rounds [`Reading::settle`] takes.
const ROUNDS: usize = 8;

/// The work of a unit in a round of [`Reading::settle`].
const ROUND_WORK: u64 = 6;

/// The work of [`Rules::new`].
const RULES_WORK: u64 = 0x4000;

/// The part of the work left that [`Reading::solve`] may take on a page, beside [`UNIT_STATES`].
const SHARE: u64 = 32;

/// The work of a state [`Search`] makes or leaves.
const STATE_WORK: u64 = 8;

/// Every code point, as sorted runs of one class, 4 bytes each: the run's first code point, big-endian in 3 bytes,
/// then its class.
static TABLE: &[u8] = include_bytes!("../../data/unicode/bidi-class.bin");

/// The states a unit of a line lets it make.
const UNIT_STATES: u64 = 32;

/// A `Bidi_Class` (UAX #9, table 4).
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Class {
    /// AL.
    ArabicLetter,
    /// AN.
    ArabicNumber,
    /// BN.
    BoundaryNeutral,
    /// CS.
    CommonSeparator,
    /// EN.
    EuropeanNumber,
    /// ES.
    EuropeanSeparator,
    /// ET.
    EuropeanTerminator,
    /// FSI.
    FirstStrongIsolate,
    /// L.
    LeftToRight,
    /// LRE.
    LeftToRightEmbedding,
    /// LRI.
    LeftToRightIsolate,
    /// LRO.
    LeftToRightOverride,
    /// NSM.
    NonspacingMark,
    /// ON.
    OtherNeutral,
    /// B.
    ParagraphSeparator,
    /// PDF.
    PopDirectionalFormat,
    /// PDI.
    PopDirectionalIsolate,
    /// R.
    RightToLeft,
    /// RLE.
    RightToLeftEmbedding,
    /// RLI.
    RightToLeftIsolate,
    /// RLO.
    RightToLeftOverride,
    /// S.
    SegmentSeparator,
    /// WS.
    WhiteSpace,
}

/// A run shown at one level or more, as sets of places by bit: it leads from any of `from` to each of
/// `now`, or back; empty, from any place to itself.
#[derive(Clone, Copy, Default, Eq, Ord, PartialEq, PartialOrd)]
struct Frame {
    /// Where its first unit shown starts.
    from: u64,
    /// Where its last unit shown leads.
    now: u64,
}

impl Frame {
    /// This once `inner`, a level up, ends; `None` where that does not lead where it must.
    fn around(self, inner: Self, met: [u64; 3]) -> Option<Self> {
        if self == Self::default() {
            let [ends, ..] = met;
            let from = inner.now & ends;
            return (from != 0).then_some(Self {
                from,
                now: inner.from,
            });
        }
        (self.now & inner.now != 0).then_some(Self {
            now: inner.from,
            ..self
        })
    }
}

/// What the unit read last is.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Last {
    /// AN.
    Arabic,
    /// A separator between AN (W4).
    ArabicJoint,
    /// EN.
    European,
    /// A separator between EN (W4).
    EuropeanJoint,
    /// A neutral: whether what is after its run is read from the right, whether its run is (N1, N2),
    /// and what may be next.
    Neutral([bool; 2], Next),
    /// A terminator that an EN after it makes EN (W5).
    Pending,
    /// L, R or AL.
    Strong,
    /// A terminator that an EN before it makes EN (W5).
    Terminator,
}

/// How one class at one level leads from place to place.
#[derive(Clone, Copy)]
struct Moves {
    /// The runs it starts, then empty ones.
    starts: [Frame; PLACES],
    /// Where it leads from each place; at the middle level, back.
    to: [u64; PLACES],
}

impl Moves {
    /// Sets `starts` from `to`.
    fn group(&mut self) {
        let mut count = 0_usize;
        let leading = self.to.iter().enumerate().filter(|&(_, &now)| now != 0);
        for (index, &now) in leading {
            let (made, free) = self.starts.split_at_mut(count);
            if let Some(alike) = made.iter_mut().find(|start| start.now == now) {
                alike.from |= bit(index);
                continue;
            }
            if let Some(start) = free.first_mut() {
                *start = Frame {
                    from: bit(index),
                    now,
                };
            }
            count = count.saturating_add(1);
        }
    }

    /// Where it leads from any of `places`.
    fn lead(&self, mut places: u64) -> u64 {
        let mut led = 0;
        while places != 0 {
            let place = usize::try_from(places.trailing_zeros()).unwrap_or(PLACES);
            led |= self.to.get(place).copied().unwrap_or_default();
            places &= places.wrapping_sub(1);
        }
        led
    }
}

/// What may be next after a neutral.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Next {
    /// Anything.
    Any,
    /// Not AN.
    NotArabic,
    /// Not EN.
    NotEuropean,
    /// Not what `Trailing` is.
    NotTrailing,
    /// Not EN; a terminator is neutral too.
    Terminators,
    /// S, B, the end, or white space before one (L1).
    Trailing,
}

/// A place between two units as read: what the rules carry past it.
#[derive(Clone, Copy, Eq, PartialEq)]
struct Place {
    /// What the unit before it is.
    last: Last,
    /// The last strong class.
    strong: Class,
}

impl Place {
    /// The level of `class` here as no neutral, in a line read from the right where `leftward`, and
    /// the place after it.
    fn firm(self, class: Class, leftward: bool) -> Option<(u8, Self)> {
        // W7.
        let european = if self.strong == Class::LeftToRight {
            self.strong
        } else {
            Class::EuropeanNumber
        };
        let (last, resolved) = match (class, self.last) {
            (Class::ArabicLetter | Class::LeftToRight | Class::RightToLeft, _) => {
                (Last::Strong, class)
            }
            (Class::ArabicNumber, _) => (Last::Arabic, class),
            (Class::EuropeanNumber, _) => (Last::European, european),
            (Class::CommonSeparator, Last::Arabic) => (Last::ArabicJoint, Class::ArabicNumber),
            (Class::CommonSeparator | Class::EuropeanSeparator, Last::European) => {
                (Last::EuropeanJoint, european)
            }
            (Class::EuropeanTerminator, Last::European | Last::Terminator) => {
                (Last::Terminator, european)
            }
            (Class::EuropeanTerminator, last)
                if self.strong != Class::ArabicLetter
                    && !matches!(last, Last::Neutral(_, Next::Terminators)) =>
            {
                (Last::Pending, european)
            }
            _ => return None,
        };
        let backward = resolved != Class::LeftToRight;
        if matches!(self.last, Last::Neutral([after, _], _) if after != backward)
            || !self.takes(class, false)
        {
            return None;
        }
        let strong = if strong(class) { class } else { self.strong };
        Some((level(resolved, leftward), Self { last, strong }))
    }

    /// The levels a unit of `class` may have here, in a line read from the right where `leftward`,
    /// each with the place after it.
    fn moves(self, class: Class, leftward: bool) -> impl Iterator<Item = (u8, Self)> {
        // W1, W2.
        let taken = match (class, self.last) {
            (Class::EuropeanNumber, _) if self.strong == Class::ArabicLetter => Class::ArabicNumber,
            (Class::NonspacingMark, Last::Arabic) => Class::ArabicNumber,
            (Class::NonspacingMark, Last::European) => Class::EuropeanNumber,
            (Class::NonspacingMark, Last::Strong) => self.strong,
            (
                Class::NonspacingMark,
                Last::Neutral(_, Next::Terminators) | Last::Pending | Last::Terminator,
            ) => Class::EuropeanTerminator,
            (Class::NonspacingMark, _) => Class::OtherNeutral,
            _ => class,
        };
        let neutral = |after, trailing| self.neutral(taken, [after, leftward], trailing);
        [
            self.firm(taken, leftward),
            neutral(false, false),
            neutral(false, true),
            neutral(true, false),
            neutral(true, true),
        ]
        .into_iter()
        .flatten()
    }

    /// As [`Self::firm`], as a neutral whose run is before text read from the right where `after`;
    /// its level is the line's where `trailing` (L1).
    fn neutral(
        self,
        class: Class,
        [after, leftward]: [bool; 2],
        trailing: bool,
    ) -> Option<(u8, Self)> {
        // Only what `after` and `strong` leave possible is ruled out, so that like places are one.
        let next = match (class, self.last) {
            (Class::ParagraphSeparator, _) if trailing => Next::Any,
            (Class::WhiteSpace, _) if trailing => Next::Trailing,
            _ if trailing || strong(class) || number(class) => return None,
            (Class::ParagraphSeparator, _)
            | (Class::EuropeanTerminator, Last::European | Last::Pending | Last::Terminator) => {
                return None;
            }
            (Class::WhiteSpace, _) => Next::NotTrailing,
            (Class::CommonSeparator, Last::Arabic) if after => Next::NotArabic,
            _ if self.strong == Class::ArabicLetter
                || (self.strong == Class::LeftToRight) == after =>
            {
                Next::Any
            }
            (Class::CommonSeparator | Class::EuropeanSeparator, Last::European) => {
                Next::NotEuropean
            }
            (Class::EuropeanTerminator, _) => Next::Terminators,
            _ => Next::Any,
        };
        let run = if let Last::Neutral([same, run], _) = self.last {
            (same == after).then_some(run)?
        } else if (self.last == Last::Arabic || backward(self.strong)) == after {
            after
        } else {
            leftward
        };
        if !self.takes(class, trailing) {
            return None;
        }
        let raised = if trailing {
            u8::from(leftward)
        } else {
            level(direction(run), leftward)
        };
        let strong = if self.strong == Class::ArabicLetter && !after {
            Class::RightToLeft
        } else {
            self.strong
        };
        let last = Last::Neutral([after, run], next);
        Some((raised, Self { last, strong }))
    }

    /// Whether `class`, `trailing` or not, may be next.
    fn takes(self, class: Class, trailing: bool) -> bool {
        match self.last {
            Last::ArabicJoint => class == Class::ArabicNumber,
            Last::EuropeanJoint => class == Class::EuropeanNumber,
            Last::Pending => matches!(class, Class::EuropeanNumber | Class::EuropeanTerminator),
            Last::Neutral(_, Next::NotArabic) => class != Class::ArabicNumber,
            Last::Neutral(_, Next::NotEuropean | Next::Terminators) => {
                class != Class::EuropeanNumber
            }
            Last::Neutral(_, Next::NotTrailing) => !trailing,
            Last::Neutral(_, Next::Trailing) => trailing,
            Last::Arabic
            | Last::European
            | Last::Neutral(_, Next::Any)
            | Last::Strong
            | Last::Terminator => true,
        }
    }
}

/// Finds the order each line of a page is read in; the next reuses the memory of the last.
#[derive(Default)]
pub(crate) struct Reading {
    /// The class of each unit, as shown.
    classes: Vec<Class>,
    /// The guessed level of each unit, as shown.
    levels: Vec<u8>,
    /// The levels of `order`, by unit as shown.
    next: Vec<u8>,
    /// The units in the order read, by `levels`.
    order: Vec<usize>,
    /// The class of each unit in `order`, as the rules change it.
    resolved: Vec<Class>,
    /// The rules, by direction, once needed.
    rules: Vec<Rules>,
    /// The search for levels that settle.
    search: Search,
}

impl Reading {
    /// Adds a unit of `class` right of those shown, held in `scratch`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) where it does not fit.
    pub(crate) fn add(
        &mut self,
        job: &Job<'_>,
        scratch: &mut Held,
        class: Class,
    ) -> Result<(), PdfError> {
        scratch.reserve(&mut self.classes, 1, job.objects.operation())?;
        self.classes.push(class);
        Ok(())
    }

    /// Orders the units by `levels` (L2, which undoes itself).
    fn arrange(&mut self) {
        self.order.clear();
        self.order.extend(0..self.classes.len());
        for least in [2, 1] {
            let raised = |unit: &usize| self.levels.get(*unit).is_some_and(|&level| level >= least);
            for run in self
                .order
                .chunk_by_mut(|one, other| raised(one) == raised(other))
            {
                if run.first().is_some_and(raised) {
                    run.reverse();
                }
            }
        }
    }

    /// Removes the units.
    pub(crate) fn clear(&mut self) {
        self.classes.clear();
    }

    /// Sets `levels` to [`u8::MAX`] in each part that does not settle: strong units of the line's
    /// direction part it, and no rule looks past them.
    fn free(&mut self, leftward: bool) {
        let parts = |class: &Class| strong(*class) && backward(*class) == leftward;
        let mut start = 0_usize;
        for part in self
            .classes
            .chunk_by(|one, other| parts(one) == parts(other))
        {
            let past = start.saturating_add(part.len());
            let levels = self.levels.get_mut(start..past).unwrap_or_default();
            let next = self.next.get(start..past).unwrap_or_default();
            if levels != next {
                levels.fill(u8::MAX);
            }
            start = past;
        }
    }

    /// Sets `next` to the levels of `order`, in a line read from the right where `leftward`.
    fn level(&mut self, leftward: bool) {
        self.resolved.clear();
        self.resolved.extend(
            self.order
                .iter()
                .filter_map(|&unit| self.classes.get(unit).copied()),
        );
        let edge = direction(leftward);
        weak(&mut self.resolved, edge);
        neutral(&mut self.resolved, [edge; 2], edge);
        let base = u8::from(leftward);
        // L1, from the line's end.
        let mut trailing = true;
        for (&unit, &resolved) in self.order.iter().zip(&self.resolved).rev() {
            let (Some(&class), Some(raised)) = (self.classes.get(unit), self.next.get_mut(unit))
            else {
                continue;
            };
            trailing = separates(class) || (trailing && class == Class::WhiteSpace);
            *raised = if trailing {
                base
            } else {
                level(resolved, leftward)
            };
        }
    }

    /// The reading of a page's lines.
    pub(crate) fn new(job: &Job<'_>) -> Self {
        let left = job.work.get().checked_div(SHARE).unwrap_or_default();
        Self {
            search: Search {
                left,
                ..Search::default()
            },
            ..Self::default()
        }
    }

    /// The units in the order whose display is the order shown, in a line read from the right
    /// where `leftward`, and the level of each as shown, which give that display (L2); the last guess
    /// where there is none, or finding it takes too many states.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, else as [`Job::spend`].
    pub(crate) fn order(
        &mut self,
        job: &Job<'_>,
        scratch: &mut Held,
        leftward: bool,
    ) -> Result<(&[usize], &[u8]), PdfError> {
        let count = self.classes.len();
        let operation = job.objects.operation();
        self.levels.clear();
        self.next.clear();
        self.order.clear();
        self.resolved.clear();
        scratch.reserve(&mut self.levels, count, operation)?;
        scratch.reserve(&mut self.next, count, operation)?;
        scratch.reserve(&mut self.order, count, operation)?;
        scratch.reserve(&mut self.resolved, count, operation)?;
        // The order shown.
        self.levels.resize(count, 0);
        self.next.resize(count, 0);
        if !self.settle(job, leftward)? {
            self.solve(job, scratch, leftward)?;
        }
        Ok((&self.order, &self.next))
    }

    /// Whether the levels settle: `order` has the levels it is arranged by.
    ///
    /// # Errors
    ///
    /// As [`Job::spend`].
    fn settle(&mut self, job: &Job<'_>, leftward: bool) -> Result<bool, PdfError> {
        for _ in 0..ROUNDS {
            let units = u64::try_from(self.classes.len()).unwrap_or(u64::MAX);
            job.spend(units.saturating_mul(ROUND_WORK))?;
            self.arrange();
            self.level(leftward);
            if self.next == self.levels {
                return Ok(true);
            }
            mem::swap(&mut self.next, &mut self.levels);
        }
        Ok(false)
    }

    /// Settles the levels where they can be: from the line's start, reads each unit at each level it
    /// may have, or at that settled.
    ///
    /// # Errors
    ///
    /// As [`Self::order`].
    fn solve(&mut self, job: &Job<'_>, scratch: &mut Held, leftward: bool) -> Result<(), PdfError> {
        self.free(leftward);
        if !self.rules.iter().any(|known| known.leftward == leftward) {
            let rules = Rules::new(job, scratch, leftward)?;
            scratch.reserve(&mut self.rules, 1, job.objects.operation())?;
            self.rules.push(rules);
        }
        let Some(rules) = self.rules.iter().find(|known| known.leftward == leftward) else {
            return Ok(());
        };
        let count = self.classes.len();
        self.search.start(job, scratch, count)?;
        let shown = |index: usize| {
            if leftward {
                count.saturating_sub(index).saturating_sub(1)
            } else {
                index
            }
        };
        let base = u8::from(leftward);
        let units = (0..count).filter_map(|index| {
            let unit = shown(index);
            Some((*self.classes.get(unit)?, *self.levels.get(unit)?))
        });
        // The end is read as B, then as the start.
        let end = [
            (Class::ParagraphSeparator, base),
            (direction(leftward), base),
        ];
        for (class, level) in units.chain(end) {
            let Some(moves) = rules.of(class) else {
                return Ok(());
            };
            let only = (level != u8::MAX).then(|| level.saturating_sub(base));
            if !self
                .search
                .advance(job, scratch, (moves, rules.met), only)?
            {
                return Ok(());
            }
        }
        let depths = self.search.depths().skip(end.len());
        for (index, depth) in (0..count).rev().zip(depths) {
            if let Some(level) = self.levels.get_mut(shown(index)) {
                *level = base.saturating_add(depth);
            }
        }
        self.arrange();
        mem::swap(&mut self.next, &mut self.levels);
        Ok(())
    }
}

/// The rules as moves between places, by bit, that where a line starts first.
struct Rules {
    /// Whether the line is read from the right.
    leftward: bool,
    /// The places a unit leads from, or at the middle level to, at each level from the line's.
    met: [u64; 3],
    /// The moves of each of [`KINDS`] at each level from the line's.
    moves: Vec<[Moves; 3]>,
}

impl Rules {
    /// The rules of lines read from the right where `leftward`, held in `scratch`.
    ///
    /// # Errors
    ///
    /// As [`Reading::order`].
    fn new(job: &Job<'_>, scratch: &mut Held, leftward: bool) -> Result<Self, PdfError> {
        job.spend(RULES_WORK)?;
        let none = Moves {
            starts: [Frame::default(); PLACES],
            to: [0; PLACES],
        };
        let mut moves = Vec::new();
        scratch.reserve(&mut moves, KINDS.len(), job.objects.operation())?;
        moves.resize(KINDS.len(), [none; 3]);
        let mut places = Vec::new();
        scratch.reserve(&mut places, PLACES, job.objects.operation())?;
        places.push(Place {
            last: Last::Strong,
            strong: direction(leftward),
        });
        let mut from = 0;
        while let Some(&place) = places.get(from) {
            for (class, tables) in KINDS.into_iter().zip(&mut moves) {
                for (level, after) in place.moves(class, leftward) {
                    let known = places.iter().position(|&other| other == after);
                    let to = known.unwrap_or(places.len());
                    if to == PLACES {
                        continue;
                    }
                    if known.is_none() {
                        places.push(after);
                    }
                    let depth = usize::from(level.saturating_sub(u8::from(leftward)));
                    let (start, end) = if depth == 1 { (to, from) } else { (from, to) };
                    if let Some(table) = tables.get_mut(depth)
                        && let Some(set) = table.to.get_mut(start)
                    {
                        *set |= bit(end);
                    }
                }
            }
            from = from.saturating_add(1);
        }
        let mut met = [0; 3];
        for tables in &mut moves {
            for (table, set) in tables.iter_mut().zip(&mut met) {
                table.group();
                *set |= table.starts.iter().fold(0, |all, start| all | start.from);
            }
        }
        Ok(Self {
            leftward,
            met,
            moves,
        })
    }

    /// The moves of `class`.
    fn of(&self, class: Class) -> Option<&[Moves; 3]> {
        let alike = if class == Class::SegmentSeparator {
            Class::ParagraphSeparator
        } else {
            class
        };
        let kind = KINDS
            .iter()
            .position(|&kind| kind == alike)
            .or_else(|| KINDS.iter().position(|&kind| kind == Class::OtherNeutral))?;
        self.moves.get(kind)
    }
}

/// The levels that may settle a line's units so far.
#[derive(Default)]
struct Search {
    /// The states after the next unit, each with that before it, by its place in `trace`.
    fresh: Vec<(State, u32)>,
    /// The work it may still take on the page.
    left: u64,
    /// The distinct states after the last unit.
    states: Vec<State>,
    /// Each state after each unit: that before it, and the unit's level from the line's.
    trace: Vec<(u32, u8)>,
}

impl Search {
    /// Reads the next unit by `moves`, at every level or at `only`; whether any state is left and
    /// the work too.
    ///
    /// # Errors
    ///
    /// As [`Reading::order`].
    fn advance(
        &mut self,
        job: &Job<'_>,
        scratch: &mut Held,
        (moves, met): (&[Moves; 3], [u64; 3]),
        only: Option<u8>,
    ) -> Result<bool, PdfError> {
        let operation = job.objects.operation();
        let first = self.trace.len().saturating_sub(self.states.len());
        let mut work = state_work(self.states.len());
        self.fresh.clear();
        for (index, state) in (first..).zip(&self.states) {
            let from = u32::try_from(index).unwrap_or(u32::MAX);
            for (depth, table) in (0_u8..).zip(moves) {
                if only.is_some_and(|level| level != depth) {
                    continue;
                }
                let Some(lowered) = state.lower(depth, met) else {
                    continue;
                };
                scratch.reserve(&mut self.fresh, PLACES, operation)?;
                self.fresh
                    .extend(lowered.next(depth, table, met).map(|after| (after, from)));
            }
            work = state_work(self.states.len().saturating_add(self.fresh.len()));
            if work > self.left {
                break;
            }
        }
        job.spend(work)?;
        let Some(left) = self.left.checked_sub(work) else {
            return Ok(false);
        };
        self.left = left;
        self.fresh.sort_unstable();
        self.fresh.dedup_by_key(|&mut (state, _)| state);
        self.states.clear();
        scratch.reserve(&mut self.states, self.fresh.len(), operation)?;
        scratch.reserve(&mut self.trace, self.fresh.len(), operation)?;
        for &(state, from) in &self.fresh {
            self.states.push(state);
            self.trace.push((from, state.depth));
        }
        Ok(!self.states.is_empty())
    }

    /// The level from the line's of each unit read, the last first.
    fn depths(&self) -> impl Iterator<Item = u8> {
        let last = self.trace.last();
        iter::successors(last, |&&(from, _)| {
            self.trace.get(usize::try_from(from).ok()?)
        })
        .map(|&(_, depth)| depth)
    }

    /// Starts a line of `count` units.
    ///
    /// # Errors
    ///
    /// As [`Reading::order`].
    fn start(&mut self, job: &Job<'_>, scratch: &mut Held, count: usize) -> Result<(), PdfError> {
        self.left = self
            .left
            .saturating_add(state_work(count).saturating_mul(UNIT_STATES));
        self.trace.clear();
        self.states.clear();
        scratch.reserve(&mut self.states, 1, job.objects.operation())?;
        let [mut line, run, inner] = [Frame::default(); 3];
        line.now = 1;
        self.states.push(State {
            depth: 0,
            frames: [line, run, inner],
        });
        Ok(())
    }
}

/// How the units so far may have been read.
#[derive(Clone, Copy, Default, Eq, Ord, PartialEq, PartialOrd)]
struct State {
    /// The last unit's level from the line's.
    depth: u8,
    /// The runs it is in, by level from the line's.
    frames: [Frame; 3],
}

impl State {
    /// This once the runs above `depth` end; `None` where one does not start and end as it must.
    fn lower(self, depth: u8, met: [u64; 3]) -> Option<Self> {
        let [mut line, mut run, mut inner] = self.frames;
        if self.depth == 2 && depth < 2 {
            run = run.around(mem::take(&mut inner), met)?;
        }
        if self.depth > 0 && depth == 0 {
            line = line.around(mem::take(&mut run), met)?;
        }
        Some(Self {
            depth: self.depth.min(depth),
            frames: [line, run, inner],
        })
    }

    /// This after each way to read the next unit at `depth`, not lower than its own, by `moves`.
    fn next(self, depth: u8, moves: &Moves, met: [u64; 3]) -> impl Iterator<Item = Self> {
        let same = self
            .frames
            .get(usize::from(depth))
            .filter(|_| self.depth == depth)
            .map(|frame| Frame {
                now: moves.lead(frame.now),
                ..*frame
            });
        // A run starts beside a unit a level lower, or the line so far.
        let [line, ..] = self.frames;
        let [ends, begins, _] = met;
        let meets = match depth {
            0 => 0,
            1 => ends,
            _ => begins | line.now,
        };
        let started = moves
            .starts
            .iter()
            .take_while(move |start| self.depth < depth && start.now != 0)
            .map(move |start| Frame {
                from: start.from & meets,
                ..*start
            })
            .filter(|start| start.from != 0);
        same.into_iter()
            .filter(|frame| frame.now != 0)
            .chain(started)
            .map(move |led| {
                let mut after = Self { depth, ..self };
                if let Some(slot) = after.frames.get_mut(usize::from(depth)) {
                    *slot = led;
                }
                after
            })
    }
}

/// Whether `class` is read from the right.
pub(crate) const fn backward(class: Class) -> bool {
    matches!(class, Class::ArabicLetter | Class::RightToLeft)
}

/// The set of the place at `index`.
fn bit(index: usize) -> u64 {
    u32::try_from(index).map_or(0, |shift| 1_u64.wrapping_shl(shift))
}

/// The class of `character`.
pub(crate) fn class(character: char) -> Class {
    let (runs, _) = TABLE.as_chunks::<4>();
    let after = runs.partition_point(|&[ref first @ .., _]| {
        let code = first
            .iter()
            .fold(0_u32, |sum, byte| sum.wrapping_shl(8) | u32::from(*byte));
        code <= u32::from(character)
    });
    runs.get(..after)
        .and_then(<[_]>::last)
        .and_then(|&[.., index]| CLASSES.get(usize::from(index)))
        .copied()
        .unwrap_or(Class::LeftToRight)
}

/// The strong class of text read from the right where `leftward`, else from the left.
pub(crate) const fn direction(leftward: bool) -> Class {
    if leftward {
        Class::RightToLeft
    } else {
        Class::LeftToRight
    }
}

/// The level of `class`, resolved to L, R, EN or AN, in a line read from the right where
/// `leftward` (I1, I2).
pub(crate) fn level(class: Class, leftward: bool) -> u8 {
    if class == Class::LeftToRight {
        u8::from(leftward).saturating_mul(2)
    } else if backward(class) {
        1
    } else {
        2
    }
}

/// Resolves the neutrals of `classes`, as [`weak`] leaves them, between those of `edges` in text of direction
/// `base` (N1, N2).
pub(crate) fn neutral(classes: &mut [Class], edges: [Class; 2], base: Class) {
    replace(
        classes,
        edges,
        |class| !(strong(class) || number(class)),
        |_, around| {
            let [before, after] = around.map(|class| {
                if number(class) {
                    Class::RightToLeft
                } else {
                    class
                }
            });
            if before == after { before } else { base }
        },
    );
}

/// Whether `class` is of numbers.
pub(crate) const fn number(class: Class) -> bool {
    matches!(class, Class::ArabicNumber | Class::EuropeanNumber)
}

/// Sets each longest run of classes `within` to what `resolve` gives for it and the classes before
/// and after it, those of `edges` at the ends.
fn replace<W, R>(classes: &mut [Class], edges: [Class; 2], within: W, resolve: R)
where
    W: Fn(Class) -> bool,
    R: Fn(&[Class], [Class; 2]) -> Class,
{
    let [start, end] = edges;
    let mut before = start;
    let mut runs = classes
        .chunk_by_mut(|&one, &other| within(one) == within(other))
        .peekable();
    while let Some(run) = runs.next() {
        if run.first().is_some_and(|&class| within(class)) {
            let after = runs
                .peek()
                .and_then(|next| next.first())
                .copied()
                .unwrap_or(end);
            run.fill(resolve(run, [before, after]));
        }
        before = run.last().copied().unwrap_or(start);
    }
}

/// Whether `class` is S or B.
pub(crate) const fn separates(class: Class) -> bool {
    matches!(class, Class::ParagraphSeparator | Class::SegmentSeparator)
}

/// The work of `count` states.
fn state_work(count: usize) -> u64 {
    u64::try_from(count)
        .unwrap_or(u64::MAX)
        .saturating_mul(STATE_WORK)
}

/// Whether `class` is strong.
pub(crate) const fn strong(class: Class) -> bool {
    backward(class) || matches!(class, Class::LeftToRight)
}

/// Resolves `classes`, as read after `start`, to L, R, EN, AN and neutrals (W1 to W7); explicit formatting is
/// neutral.
pub(crate) fn weak(classes: &mut [Class], start: Class) {
    let (mut last, mut head) = (start, start);
    for class in &mut *classes {
        // W1.
        if *class != Class::NonspacingMark {
            last = *class;
        }
        if strong(last) {
            head = last;
        }
        // W2, W3.
        *class = if last == Class::EuropeanNumber && head == Class::ArabicLetter {
            Class::ArabicNumber
        } else if last == Class::ArabicLetter {
            Class::RightToLeft
        } else {
            last
        };
    }
    // W4, W6.
    replace(
        classes,
        [start; 2],
        |class| matches!(class, Class::CommonSeparator | Class::EuropeanSeparator),
        |run, [before, after]| {
            let joined = before == after
                && (before == Class::EuropeanNumber
                    || (before == Class::ArabicNumber && run == [Class::CommonSeparator]));
            if joined && run.len() == 1 {
                before
            } else {
                Class::OtherNeutral
            }
        },
    );
    // W5, W6.
    replace(
        classes,
        [start; 2],
        |class| class == Class::EuropeanTerminator,
        |_, around| {
            if around.contains(&Class::EuropeanNumber) {
                Class::EuropeanNumber
            } else {
                Class::OtherNeutral
            }
        },
    );
    // W7.
    head = start;
    for class in &mut *classes {
        if *class == Class::EuropeanNumber && head == Class::LeftToRight {
            *class = head;
        }
        if strong(*class) {
            head = *class;
        }
    }
}
