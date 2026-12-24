//! What content without marks to paint sets where some was removed: how much was, and how wide,
//! shows in it, so only what later content needs stays (ISO 32000-2:2020, 8.4.2, 9.3.1, 14.6).

use alloc::rc::Rc;
use core::mem;
use core::ops::RangeInclusive;

use crate::PdfError;
use crate::render::allocate;
use crate::render::geometry::Matrix;
use crate::render::job::Job;
use crate::render::redact::marks;
use crate::render::redact::walk::Edit;

/// Bytes of a list of a stream held before they count against the decoded limit.
const LENT: u64 = 0x4000;

/// What an operator does.
pub(super) enum Kind {
    /// `BT`.
    Begin,
    /// `Q`.
    Close,
    /// `ET`, and whether glyphs were removed since one held the place.
    End(bool),
    /// May read the whole state.
    Fence,
    /// Moves by the leading.
    Line,
    /// `BDC` or `BMC`, and whether structure refers to it by an `MCID`.
    Mark(bool),
    /// `cm`: [`Step::matrix`].
    Matrix,
    /// Moves by numbers alone.
    Number,
    /// `q`.
    Open,
    /// Goes by the matrix.
    Place,
    /// Sets a parameter.
    Set(Parameter),
    /// `EMC`.
    Unmark,
}

/// A list whose memory counts.
pub(super) struct Listed<T> {
    /// The bytes counted while alive, and what counts them.
    pub lent: (u64, Option<Rc<()>>),
    /// The items.
    pub list: Vec<T>,
    /// The bytes their texts take.
    pub texts: u64,
}

impl<T> Listed<T> {
    /// Adds `item`, whose text takes `text` bytes; past [`LENT`] bytes the list counts against
    /// the decoded limit beside all else held.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) if they do not fit or the work runs out, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
    pub(super) fn push(&mut self, job: &Job<'_>, item: T, text: usize) -> Result<(), PdfError> {
        let (count, room) = (self.list.len(), self.list.capacity());
        let grown = if count < room {
            room
        } else {
            room.saturating_mul(2).max(4)
        };
        let more = u64::try_from(text).unwrap_or(u64::MAX);
        self.texts = self.texts.saturating_add(more);
        let bytes = u64::try_from(grown.saturating_mul(size_of::<T>()))
            .unwrap_or(u64::MAX)
            .saturating_add(self.texts);
        if bytes > self.lent.0.saturating_add(LENT) {
            let token = Rc::new(());
            job.lend(&token, bytes)?;
            self.lent = (bytes, Some(token));
        }
        if grown > room {
            allocate::reserve(
                &mut self.list,
                grown.saturating_sub(count),
                job.objects.operation(),
            )?;
        }
        self.list.push(item);
        Ok(())
    }
}

impl Listed<Edit> {
    /// Adds `edit`.
    ///
    /// # Errors
    ///
    /// As [`Self::push`].
    pub(super) fn add(&mut self, job: &Job<'_>, edit: Edit) -> Result<(), PdfError> {
        let text = edit.text.capacity();
        self.push(job, edit, text)
    }
}

impl<T> Default for Listed<T> {
    fn default() -> Self {
        Self {
            lent: (0, None),
            list: Vec::new(),
            texts: 0,
        }
    }
}

/// A parameter of the state.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Parameter {
    /// `J`.
    Cap,
    /// `Tc`.
    Character,
    /// `d`.
    Dash,
    /// The colour to fill with, in its space.
    Fill,
    /// The space to fill with, and its first colour.
    FillSpace,
    /// `i`.
    Flatness,
    /// `Tf`.
    Font,
    /// `ri`.
    Intent,
    /// `j`.
    Join,
    /// `TL`.
    Leading,
    /// `M`.
    Miter,
    /// `Tr`.
    Mode,
    /// `Ts`.
    Rise,
    /// `Tz`.
    Scale,
    /// The colour to stroke with, in its space.
    Stroke,
    /// The space to stroke with, and its first colour.
    StrokeSpace,
    /// `w`.
    Width,
    /// `Tw`.
    Word,
}

impl Parameter {
    /// Whether text shown reads it.
    const fn is_text(self) -> bool {
        matches!(
            self,
            Self::Character
                | Self::Font
                | Self::Leading
                | Self::Mode
                | Self::Rise
                | Self::Scale
                | Self::Word
        )
    }

    /// The parameter the operator `name` sets.
    pub(super) const fn of(name: &[u8]) -> Option<Self> {
        Some(match name {
            b"Tc" => Self::Character,
            b"TL" => Self::Leading,
            b"Tf" => Self::Font,
            b"Tr" => Self::Mode,
            b"Ts" => Self::Rise,
            b"Tw" => Self::Word,
            b"Tz" => Self::Scale,
            b"cs" | b"g" | b"k" | b"rg" => Self::FillSpace,
            b"CS" | b"G" | b"K" | b"RG" => Self::StrokeSpace,
            b"sc" | b"scn" => Self::Fill,
            b"SC" | b"SCN" => Self::Stroke,
            b"d" => Self::Dash,
            b"i" => Self::Flatness,
            b"j" => Self::Join,
            b"J" => Self::Cap,
            b"M" => Self::Miter,
            b"ri" => Self::Intent,
            b"w" => Self::Width,
            _ => return None,
        })
    }

    /// Whether setting it sets `other` too.
    fn sets(self, other: Self) -> bool {
        self == other
            || matches!(
                (self, other),
                (Self::FillSpace, Self::Fill) | (Self::StrokeSpace, Self::Stroke)
            )
    }
}

/// An operator of a stretch.
pub(super) struct Step {
    /// Where it is: what a removed one leaves is nowhere, at its place.
    at: (u64, u64),
    /// It goes.
    goes: bool,
    /// It is in a `q` to `Q` that goes.
    grouped: bool,
    /// What it does.
    kind: Kind,
    /// Something after it, and before the next, was removed.
    lost: bool,
    /// What `cm` puts before the matrix.
    matrix: Option<Matrix>,
    /// What stays of one that goes, or what a parameter nowhere becomes if it stays.
    text: Option<String>,
}

impl Step {
    /// The operator at `at` of `kind`.
    pub(super) const fn new(at: (u64, u64), kind: Kind) -> Self {
        Self {
            at,
            goes: false,
            grouped: false,
            kind,
            lost: false,
            matrix: None,
            text: None,
        }
    }

    /// It with the matrix `matrix`.
    pub(super) const fn placing(mut self, matrix: Matrix) -> Self {
        self.matrix = Some(matrix);
        self
    }

    /// It with the text `text`.
    pub(super) fn written(mut self, text: String) -> Self {
        self.text = Some(text);
        self
    }
}

/// The operators since something painted.
#[derive(Default)]
pub(super) struct Stretch {
    /// Something was removed before the operators.
    early: bool,
    /// Something was removed.
    removed: bool,
    /// The operators that count.
    steps: Listed<Step>,
}

impl Stretch {
    /// Adds `step`.
    ///
    /// # Errors
    ///
    /// As [`Listed::push`].
    pub(super) fn add(&mut self, job: &Job<'_>, step: Step) -> Result<(), PdfError> {
        let text = step.text.as_ref().map_or(0, String::capacity);
        self.steps.push(job, step, text)
    }

    /// Glyphs are removed: what only moved the text's place before them in the text object goes.
    pub(super) fn open(&mut self) {
        self.remove();
        let text = self.steps.list.iter_mut().rev();
        for step in text.take_while(|step| !matches!(step.kind, Kind::Begin)) {
            step.goes |= matches!(step.kind, Kind::Line | Kind::Number);
        }
    }

    /// Something is removed.
    pub(super) fn remove(&mut self) {
        self.removed = true;
        if let Some(last) = self.steps.list.last_mut() {
            last.lost = true;
        } else {
            self.early = true;
        }
    }

    /// Something paints, or at `end` nothing more does: where something was removed, `gone` takes
    /// what the operators that go become, in place of other changes there, and `edits` what those
    /// removed before leave. The operators at `pins` read the text state.
    ///
    /// # Errors
    ///
    /// As [`Listed::push`].
    pub(super) fn settle(
        &mut self,
        job: &Job<'_>,
        (edits, gone): (&mut Listed<Edit>, &mut Listed<Edit>),
        pins: &[u64],
        end: bool,
    ) -> Result<(), PdfError> {
        let mut steps = mem::take(&mut self.steps);
        let early = mem::take(&mut self.early);
        if !mem::take(&mut self.removed) {
            steps.list.clear();
            self.steps = steps;
            return Ok(());
        }
        job.spend(u64::try_from(steps.list.len()).unwrap_or(u64::MAX))?;
        let groups = paired(&mut steps.list, early);
        lasting(&mut steps.list, pins, end);
        for range in groups {
            let mut from = None;
            let mut to = 0;
            for step in steps.list.get(range).unwrap_or_default() {
                let start = *from.get_or_insert(step.at.0);
                to = step.at.1;
                if !step.goes {
                    let text = String::new();
                    let edit = Edit {
                        from: start,
                        text,
                        to: step.at.0,
                    };
                    gone.add(job, edit)?;
                    from = Some(to);
                }
            }
            if let Some(start) = from {
                let text = String::new();
                gone.add(
                    job,
                    Edit {
                        from: start,
                        text,
                        to,
                    },
                )?;
            }
        }
        for step in steps.list.drain(..).filter(|step| !step.grouped) {
            let (from, to) = step.at;
            match (step.goes, step.kind, step.text) {
                (true, Kind::End(_), Some(text)) | (false, Kind::Matrix, Some(text)) => {
                    gone.add(job, Edit { from, text, to })?;
                }
                (true, ..) if from < to => {
                    let text = String::new();
                    gone.add(job, Edit { from, text, to })?;
                }
                (false, Kind::Set(_), Some(text)) => {
                    edits.add(job, Edit { from, text, to })?;
                }
                _ => {}
            }
        }
        self.steps = steps;
        Ok(())
    }
}

/// All of `steps`, from a `q` to its `Q`, goes but marked content with an `MCID` or that begins or
/// ends elsewhere.
fn emptied(steps: &mut [Step]) {
    let mut marks = Vec::new();
    for at in 0..steps.len() {
        let Some((step, before)) = steps
            .get_mut(..=at)
            .and_then(|found| found.split_last_mut())
        else {
            break;
        };
        step.grouped = true;
        match step.kind {
            Kind::Mark(_) => marks.push(at),
            Kind::Unmark => {
                if let Some(first) = marks.pop().and_then(|from| before.get_mut(from))
                    && matches!(first.kind, Kind::Mark(false))
                {
                    (first.goes, step.goes) = (true, true);
                }
            }
            Kind::Begin
            | Kind::Close
            | Kind::End(_)
            | Kind::Fence
            | Kind::Line
            | Kind::Matrix
            | Kind::Number
            | Kind::Open
            | Kind::Place
            | Kind::Set(_) => step.goes = true,
        }
    }
}

/// Of the operators of `steps` that set the state, those go that others set anew before anything
/// reads them, or whose state `Q` or the `end` drops; what stays of several `cm` is one.
fn lasting(steps: &mut [Step], pins: &[u64], end: bool) {
    let mut pinned = pins.iter().peekable();
    let mut live: Vec<(Parameter, usize)> = Vec::new();
    let (mut placed, mut since): (Option<(usize, Matrix)>, usize) = (None, 0);
    for at in 0..steps.len() {
        let Some((step, before)) = steps
            .get_mut(..=at)
            .and_then(|found| found.split_last_mut())
            .filter(|found| !found.0.goes && !found.0.grouped)
        else {
            continue;
        };
        if pinned.next_if(|pin| **pin <= step.at.0).is_some() {
            live.clear();
        }
        match step.kind {
            Kind::Number => live.retain(|found| !found.0.is_text()),
            Kind::Close | Kind::Fence | Kind::Open => {
                if matches!(step.kind, Kind::Close) {
                    swept(before.get_mut(since..).unwrap_or_default());
                }
                if !matches!(step.kind, Kind::Fence) {
                    since = at;
                }
                live.clear();
                placed = None;
            }
            Kind::Line => live.retain(|found| found.0 != Parameter::Leading),
            Kind::Matrix => {
                let own = step.matrix.unwrap_or_else(Matrix::identity);
                let total = if let Some((earlier, moved)) = placed {
                    if let Some(found) = before.get_mut(earlier) {
                        found.goes = true;
                    }
                    let joined = own.then(&moved);
                    step.text = Some(written(&joined));
                    joined
                } else {
                    own
                };
                placed = Some((at, total));
            }
            Kind::Place => {
                placed = None;
                live.retain(|found| found.0 != Parameter::Flatness);
            }
            Kind::Set(set) => {
                live.retain(|&(found, earlier)| {
                    let anew = set.sets(found);
                    if anew && let Some(last) = before.get_mut(earlier) {
                        last.goes = true;
                    }
                    !anew
                });
                live.push((set, at));
            }
            Kind::Begin | Kind::End(_) | Kind::Mark(_) | Kind::Unmark => {}
        }
    }
    if end {
        swept(steps);
    }
}

/// Of `steps` the text objects go whose glyphs were removed, marked content left empty without an
/// `MCID`, and what is from a `q` to its `Q` but marked content with one; where the last are.
///
/// What ends before anything was removed, `early` being before all, stays.
fn paired(steps: &mut [Step], early: bool) -> Vec<RangeInclusive<usize>> {
    let mut groups: Vec<RangeInclusive<usize>> = Vec::new();
    let (mut opened, mut marks) = (Vec::new(), Vec::new());
    let mut lost = early;
    for at in 0..steps.len() {
        let Some((step, before)) = steps
            .get_mut(..=at)
            .and_then(|found| found.split_last_mut())
        else {
            break;
        };
        match step.kind {
            Kind::Begin | Kind::Open => opened.push(at),
            Kind::Close | Kind::End(_) => {
                let closes = matches!(step.kind, Kind::Close);
                let Some(from) = opened.pop() else {
                    continue;
                };
                let Some(first) = before.get_mut(from) else {
                    continue;
                };
                if matches!(first.kind, Kind::Open) != closes {
                    // Not nested, so what is within is not known.
                    opened.clear();
                } else if closes && !lost {
                    // It stays as it is.
                } else if closes {
                    while groups.pop_if(|group| *group.start() > from).is_some() {}
                    groups.push(from..=at);
                } else if matches!(step.kind, Kind::End(true)) {
                    (first.goes, step.goes) = (true, true);
                } else {
                    // Shows something.
                }
            }
            Kind::Mark(_) => marks.push(at),
            Kind::Unmark => {
                if let Some(from) = marks.pop()
                    && lost
                    && let Some(first) = before.get_mut(from)
                    && matches!(first.kind, Kind::Mark(false))
                {
                    (first.goes, step.goes) = (true, true);
                }
            }
            Kind::Fence | Kind::Line | Kind::Matrix | Kind::Number | Kind::Place | Kind::Set(_) => {
            }
        }
        lost |= step.lost;
    }
    for group in &groups {
        emptied(steps.get_mut(group.clone()).unwrap_or_default());
    }
    groups
}

/// What `steps` set goes.
fn swept(steps: &mut [Step]) {
    for step in steps.iter_mut().filter(|step| !step.grouped) {
        step.goes |= matches!(step.kind, Kind::Matrix | Kind::Set(_));
    }
}

/// `cm` of `matrix`.
fn written(matrix: &Matrix) -> String {
    let mut out = String::new();
    marks::combined(&mut out, matrix);
    out.push_str("cm");
    out
}
