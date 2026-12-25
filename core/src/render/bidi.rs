//! Bidirectional text (UAX #9, Unicode 16.0).

use core::mem;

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

/// The most rounds [`Reading::settle`] takes.
const ROUNDS: usize = 8;

/// The most steps [`Reading::solve`] keeps.
const STEPS: usize = 0x2_0000;

/// Every code point, as sorted runs of one class, 4 bytes each: the run's first code point, big-endian in 3 bytes,
/// then its class.
static TABLE: &[u8] = include_bytes!("../../data/unicode/bidi-class.bin");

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

/// What a unit is once W1 to W5 apply.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Kind {
    /// AN.
    Arabic,
    /// The end of the line.
    End,
    /// EN.
    European,
    /// A separator joining numbers.
    Joint,
    /// Neutral from the start.
    Neutral,
    /// A terminator that is EN.
    Numeric,
    /// Another separator.
    Separator,
    /// L, R or AL.
    Strong,
    /// A terminator beside no EN.
    Terminator,
}

/// How the rules resolve a unit: right where each unit agrees with the one read next.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
struct Label {
    /// Its class.
    class: Class,
    /// Whether what is before and after its run of neutrals is read from the right (N1); where it
    /// is no neutral, twice whether it is.
    from: [bool; 2],
    /// What it is.
    kind: Kind,
    /// What the unit read next must be.
    need: Need,
    /// The last strong class, its own included.
    strong: Class,
}

impl Label {
    /// The label of a line's start or end, by `kind`, in a line read from the right where
    /// `leftward`.
    const fn edge(kind: Kind, leftward: bool) -> Self {
        let class = direction(leftward);
        Self {
            class,
            from: [leftward; 2],
            kind,
            need: Need::Any,
            strong: class,
        }
    }

    /// Its level in a line read from the right where `leftward` (N1, N2, I1, I2, L1).
    fn level(self, leftward: bool) -> u8 {
        let [before, after] = self.from;
        if self.need == Need::Trailing || separates(self.class) {
            u8::from(leftward)
        } else if self.neutral() {
            level(
                direction(if before == after { before } else { leftward }),
                leftward,
            )
        } else if matches!(self.kind, Kind::End | Kind::Strong) {
            level(self.strong, leftward)
        } else if before {
            2
        } else {
            level(Class::LeftToRight, leftward)
        }
    }

    /// Whether N1 and N2 resolve it.
    const fn neutral(self) -> bool {
        matches!(
            self.kind,
            Kind::Neutral | Kind::Separator | Kind::Terminator
        )
    }

    /// Whether `next` may be read next.
    fn precedes(self, next: Self) -> bool {
        let trailing =
            next.need == Need::Trailing || next.kind == Kind::End || separates(next.class);
        let needed = match self.need {
            Need::Any => true,
            Need::Arabic => next.kind == Kind::Arabic,
            Need::European => next.kind == Kind::European,
            Need::NotArabic => next.kind != Kind::Arabic,
            Need::NotEuropean => next.kind != Kind::European,
            Need::NotTrailing => !trailing,
            Need::Trailing => trailing,
            Need::Numeric => next.kind == Kind::European || next.need == Need::Numeric,
        };
        let [before, _] = next.from;
        let [_, after] = self.from;
        let around = if self.neutral() && next.neutral() {
            self.from == next.from
        } else {
            before == after || !(self.neutral() || next.neutral())
        };
        needed
            && around
            && (next.kind == Kind::End
                || strong(next.class)
                || (next.strong == self.strong && self.weakly(next)))
    }

    /// Whether W1, W2, W4 and W5 make `next`, not strong, what it is after this.
    fn weakly(self, next: Self) -> bool {
        let same = self.kind == next.kind;
        if next.class == Class::NonspacingMark {
            same && (next.kind != Kind::Numeric || next.need == self.need)
        } else if next.class == Class::EuropeanNumber {
            (next.kind == Kind::Arabic) == (next.strong == Class::ArabicLetter)
        } else if next.class == Class::EuropeanTerminator {
            if matches!(self.kind, Kind::Terminator | Kind::Numeric) {
                same && next.need == self.need
            } else {
                (self.kind == Kind::European) == (next.need == Need::Any)
            }
        } else if matches!(
            next.class,
            Class::CommonSeparator | Class::EuropeanSeparator
        ) {
            if self.kind == Kind::European {
                matches!(next.need, Need::European | Need::NotEuropean)
            } else if self.kind == Kind::Arabic && next.class == Class::CommonSeparator {
                matches!(next.need, Need::Arabic | Need::NotArabic)
            } else {
                next.need == Need::Any
            }
        } else {
            true
        }
    }
}

/// What a unit needs the unit read next to be.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Need {
    /// Anything.
    Any,
    /// AN.
    Arabic,
    /// EN.
    European,
    /// Not AN.
    NotArabic,
    /// Not EN.
    NotEuropean,
    /// Not what `Trailing` is.
    NotTrailing,
    /// EN, or a terminator that needs this too.
    Numeric,
    /// S, B, the end, or white space before one (L1).
    Trailing,
}

/// Finds the order a line is read in; the next line reuses its memory.
#[derive(Default)]
pub(crate) struct Reading {
    /// The class of each unit, as shown.
    classes: Vec<Class>,
    /// The steps to one unit.
    fresh: Vec<Step>,
    /// The labels one unit may have.
    labels: Vec<Label>,
    /// The guessed level of each unit, as shown.
    levels: Vec<u8>,
    /// The levels of `order`, by unit as shown.
    next: Vec<u8>,
    /// The units in the order read, by `levels`.
    order: Vec<usize>,
    /// The class of each unit in `order`, as the rules change it.
    resolved: Vec<Class>,
    /// The steps to every unit, from where the line starts.
    steps: Vec<Step>,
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

    /// Sets `next` to [`u8::MAX`] in each part whose levels do not settle, else to `levels`: strong
    /// units of the line's direction part it, and no rule looks past them.
    fn free(&mut self, leftward: bool) {
        let parts = |class: &Class| strong(*class) && backward(*class) == leftward;
        let mut start = 0_usize;
        for part in self
            .classes
            .chunk_by(|one, other| parts(one) == parts(other))
        {
            let past = start.saturating_add(part.len());
            let levels = self.levels.get(start..past).unwrap_or_default();
            let next = self.next.get_mut(start..past).unwrap_or_default();
            if levels != next {
                next.fill(u8::MAX);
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
        resolve(&mut self.resolved, leftward);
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

    /// The units in the order whose display is the order shown, in a line read from the right
    /// where `leftward`; the last guess where there is none, or [`STEPS`] are too few to find it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, else as [`Job::spend`].
    pub(crate) fn order(
        &mut self,
        job: &Job<'_>,
        scratch: &mut Held,
        leftward: bool,
    ) -> Result<&[usize], PdfError> {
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
        Ok(&self.order)
    }

    /// Whether the levels settle: `order` has the levels it is arranged by.
    ///
    /// # Errors
    ///
    /// As [`Job::spend`].
    fn settle(&mut self, job: &Job<'_>, leftward: bool) -> Result<bool, PdfError> {
        for _ in 0..ROUNDS {
            job.spend(u64::try_from(self.classes.len()).unwrap_or(u64::MAX))?;
            self.arrange();
            self.level(leftward);
            if self.next == self.levels {
                return Ok(true);
            }
            mem::swap(&mut self.next, &mut self.levels);
        }
        Ok(false)
    }

    /// Settles the levels where they can be: from the line's start, tries every label of each unit
    /// not settled, keeping each distinct [`State`] once.
    ///
    /// # Errors
    ///
    /// As [`Self::order`].
    fn solve(&mut self, job: &Job<'_>, scratch: &mut Held, leftward: bool) -> Result<(), PdfError> {
        self.free(leftward);
        let operation = job.objects.operation();
        let end = Label::edge(Kind::End, leftward);
        self.steps.clear();
        scratch.reserve(&mut self.steps, 1, operation)?;
        self.steps.push(Step {
            at: State {
                before: None,
                first: None,
                last: None,
                next: leftward.then_some(end),
                now: Label::edge(Kind::Strong, leftward),
            },
            from: 0,
        });
        let mut reached = 0;
        let count = self.classes.len();
        let shown = |index: usize| {
            if leftward {
                count.saturating_sub(index).saturating_sub(1)
            } else {
                index
            }
        };
        for unit in (0..count).map(shown) {
            let (Some(&class), Some(&level)) = (self.classes.get(unit), self.next.get(unit)) else {
                continue;
            };
            self.labels.clear();
            for label in labels(class) {
                if level == u8::MAX || label.level(leftward) == level {
                    scratch.reserve(&mut self.labels, 1, operation)?;
                    self.labels.push(label);
                }
            }
            self.fresh.clear();
            for (from, step) in self.steps.iter().enumerate().skip(reached) {
                job.spend(u64::try_from(self.labels.len()).unwrap_or(u64::MAX))?;
                for &label in &self.labels {
                    if let Some(at) = step.at.then(label, leftward) {
                        scratch.reserve(&mut self.fresh, 1, operation)?;
                        self.fresh.push(Step { at, from });
                    }
                }
                if self.fresh.len() > STEPS {
                    return Ok(());
                }
            }
            job.spend(u64::try_from(self.fresh.len()).unwrap_or(u64::MAX))?;
            self.fresh.sort_unstable();
            self.fresh.dedup_by_key(|step| step.at);
            reached = self.steps.len();
            if self.fresh.is_empty() || reached.saturating_add(self.fresh.len()) > STEPS {
                return Ok(());
            }
            scratch.reserve(&mut self.steps, self.fresh.len(), operation)?;
            self.steps.append(&mut self.fresh);
        }
        let mut found = self
            .steps
            .get(reached..)
            .unwrap_or_default()
            .iter()
            .find(|step| step.at.then(end, leftward).is_some());
        if found.is_none() {
            return Ok(());
        }
        for unit in (0..count).rev().map(shown) {
            if let (Some(step), Some(level)) = (found, self.levels.get_mut(unit)) {
                *level = step.at.now.level(leftward);
                found = self.steps.get(step.from);
            }
        }
        self.arrange();
        Ok(())
    }
}

/// The units labelled that those not yet labelled must agree with.
///
/// Told for a line read from the right; in one read from the left, "before" and "after", "first" and
/// "last" swap.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
struct State {
    /// The unit read before the run at level 2; `None` where that run starts one at level 1.
    before: Option<Label>,
    /// The unit read first in the run at level 1 or more, once known.
    first: Option<Label>,
    /// The unit read last in the run at level 2.
    last: Option<Label>,
    /// The unit read after the run at level 1 or more.
    next: Option<Label>,
    /// The last unit labelled.
    now: Label,
}

impl State {
    /// Labels the next unit `label`, where that agrees with those labelled, in a line read from the
    /// right where `leftward`.
    fn then(self, label: Label, leftward: bool) -> Option<Self> {
        let agree = |one: Label, other: Label| {
            if leftward {
                one.precedes(other)
            } else {
                other.precedes(one)
            }
        };
        let mut state = Self { now: label, ..self };
        let (from, to) = (self.now.level(leftward), label.level(leftward));
        if to == 2 {
            if from == 2 {
                return agree(label, self.now).then_some(state);
            }
            state.last = Some(label);
            if from == 1 {
                state.before = Some(self.now);
            } else {
                state.next = Some(self.now);
            }
            return Some(state);
        }
        // The unit read last in the run at level 1 or more.
        let mut last = self.now;
        if from == 2 {
            if self.before.is_some_and(|before| !agree(before, self.now)) {
                return None;
            }
            if self.before.is_none() {
                state.first = Some(self.now);
            }
            last = self.last?;
            (state.before, state.last) = (None, None);
        }
        let fits = if to == 1 && from > 0 {
            agree(last, label)
        } else if to == 1 {
            (state.first, state.next) = (Some(label), Some(self.now));
            true
        } else if from == 0 {
            agree(label, self.now)
        } else {
            let (first, next) = (state.first.take()?, state.next.take()?);
            agree(last, next) && agree(label, first)
        };
        fits.then_some(state)
    }
}

/// A unit labelled.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
struct Step {
    /// The state it leads to.
    at: State,
    /// The step before it.
    from: usize,
}

/// Whether `class` is read from the right.
pub(crate) const fn backward(class: Class) -> bool {
    matches!(class, Class::ArabicLetter | Class::RightToLeft)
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
const fn direction(leftward: bool) -> Class {
    if leftward {
        Class::RightToLeft
    } else {
        Class::LeftToRight
    }
}

/// The labels a unit of `class` may have.
fn labels(class: Class) -> impl Iterator<Item = Label> {
    const LEFTWARD: [bool; 2] = [false, true];
    let kinds: &[(Kind, Need)] = if strong(class) {
        &[(Kind::Strong, Need::Any)]
    } else if class == Class::ArabicNumber {
        &[(Kind::Arabic, Need::Any)]
    } else if class == Class::EuropeanNumber {
        &[(Kind::Arabic, Need::Any), (Kind::European, Need::Any)]
    } else if class == Class::EuropeanSeparator {
        &[
            (Kind::Joint, Need::European),
            (Kind::Separator, Need::Any),
            (Kind::Separator, Need::NotEuropean),
        ]
    } else if class == Class::CommonSeparator {
        &[
            (Kind::Joint, Need::Arabic),
            (Kind::Joint, Need::European),
            (Kind::Separator, Need::Any),
            (Kind::Separator, Need::NotArabic),
            (Kind::Separator, Need::NotEuropean),
        ]
    } else if class == Class::EuropeanTerminator {
        &[
            (Kind::Terminator, Need::NotEuropean),
            (Kind::Numeric, Need::Any),
            (Kind::Numeric, Need::Numeric),
        ]
    } else if class == Class::NonspacingMark {
        &[
            (Kind::Arabic, Need::Any),
            (Kind::European, Need::Any),
            (Kind::Neutral, Need::Any),
            (Kind::Separator, Need::Any),
            (Kind::Strong, Need::Any),
            (Kind::Terminator, Need::NotEuropean),
            (Kind::Numeric, Need::Any),
            (Kind::Numeric, Need::Numeric),
        ]
    } else if class == Class::WhiteSpace {
        &[
            (Kind::Neutral, Need::NotTrailing),
            (Kind::Neutral, Need::Trailing),
        ]
    } else {
        &[(Kind::Neutral, Need::Any)]
    };
    let lasts = [Class::ArabicLetter, Class::LeftToRight, Class::RightToLeft];
    lasts
        .into_iter()
        .filter(move |&last| !strong(class) || last == class)
        .flat_map(move |last| kinds.iter().map(move |&(kind, need)| (last, kind, need)))
        .flat_map(move |(last, kind, need)| {
            LEFTWARD
                .into_iter()
                .flat_map(|before| LEFTWARD.map(|after| [before, after]))
                .map(move |from| Label {
                    class,
                    from,
                    kind,
                    need,
                    strong: last,
                })
        })
        .filter(|label| {
            let arabic = label.kind == Kind::Arabic || label.need == Need::Arabic;
            label.neutral() || label.from == [arabic || backward(label.strong); 2]
        })
}

/// The level of `class`, resolved to L, R, EN or AN, in a line read from the right where
/// `leftward` (I1, I2).
fn level(class: Class, leftward: bool) -> u8 {
    if class == Class::LeftToRight {
        u8::from(leftward).saturating_mul(2)
    } else if backward(class) {
        1
    } else {
        2
    }
}

/// Whether `class` is of numbers.
const fn number(class: Class) -> bool {
    matches!(class, Class::ArabicNumber | Class::EuropeanNumber)
}

/// Sets each longest run of classes `within` to what `resolve` gives for it and the classes before
/// and after it, `edge` at an end.
fn replace<W, R>(classes: &mut [Class], edge: Class, within: W, resolve: R)
where
    W: Fn(Class) -> bool,
    R: Fn(&[Class], [Class; 2]) -> Class,
{
    let mut before = edge;
    let mut runs = classes
        .chunk_by_mut(|&one, &other| within(one) == within(other))
        .peekable();
    while let Some(run) = runs.next() {
        if run.first().is_some_and(|&class| within(class)) {
            let after = runs
                .peek()
                .and_then(|next| next.first())
                .copied()
                .unwrap_or(edge);
            run.fill(resolve(run, [before, after]));
        }
        before = run.last().copied().unwrap_or(edge);
    }
}

/// Resolves `classes`, as read, to L, R, EN and AN, in a line read from the right where `leftward`:
/// W1 to W7, N1 and N2; explicit formatting is neutral.
fn resolve(classes: &mut [Class], leftward: bool) {
    let base = direction(leftward);
    let (mut last, mut head) = (base, base);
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
        base,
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
        base,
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
    head = base;
    for class in &mut *classes {
        if *class == Class::EuropeanNumber && head == Class::LeftToRight {
            *class = head;
        }
        if strong(*class) {
            head = *class;
        }
    }
    // N1, N2.
    replace(
        classes,
        base,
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

/// Whether `class` is S or B.
const fn separates(class: Class) -> bool {
    matches!(class, Class::ParagraphSeparator | Class::SegmentSeparator)
}

/// Whether `class` is strong.
pub(crate) const fn strong(class: Class) -> bool {
    backward(class) || matches!(class, Class::LeftToRight)
}
