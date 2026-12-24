//! Glyphs a mark meets: their boxes, and the text that shows the rest where they were
//! (ISO 32000-2:2020, 9.2.4, 9.4.3, 9.4.4, 9.6.4).

use core::mem;

use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::render::data;
use crate::render::fixed::Fixed;
use crate::render::geometry::{Matrix, Point};
use crate::render::interpret::{self, Run};
use crate::render::job;
use crate::render::redact::gap::{self, Closed, Gap, Place};
use crate::render::redact::marks::{self, Marks};
use crate::render::redact::stage::Stage;
use crate::render::redact::walk::{self, Context, Edit, Ink, Mode};
use crate::render::redact::{cut, mesh};
use crate::render::stroke::Join;
use crate::render::text::font::{Code, THOUSAND};
use crate::render::text::type3::Procedures;
use crate::render::text::{self, Block, Font, Settings};
use crate::syntax::write_string;
use crate::{ErrorCode, PdfError};

/// Work of a glyph.
const GLYPH_WORK: u64 = 256;

/// The spaces an operator shows after a glyph removed, which go with that unless another glyph
/// follows.
struct Blanks {
    /// The gap before it.
    before: Gap,
    /// The codes since the last piece.
    codes: Vec<u8>,
    /// What comes before them.
    pieces: Vec<Piece>,
}

/// What an operator still shows, as far as it is read.
#[derive(Default)]
struct Left {
    /// What may go.
    blanks: Option<Blanks>,
    /// The codes since the last piece.
    codes: Vec<u8>,
    /// A gap took or gave what it shows.
    less: bool,
    /// What comes before them.
    pieces: Vec<Piece>,
}

impl Left {
    /// `codes` of spaces follow a glyph removed, `gap` not yet having moved by them.
    fn blank(&mut self, gap: &Gap, codes: &[u8]) {
        self.less = true;
        let held = self.blanks.get_or_insert_with(|| Blanks {
            before: gap.clone(),
            codes: Vec::new(),
            pieces: Vec::new(),
        });
        held.codes.extend_from_slice(codes);
    }

    /// Takes what `closed` writes in arrays here before a glyph, and gives its edits.
    fn close(&mut self, closed: Closed) -> Vec<Edit> {
        if closed.number.is_some() || closed.between.is_some() {
            self.less = true;
            self.end();
        }
        let between = closed.between.map(Piece::Between);
        let moved = closed.number.map(Piece::Move);
        self.pieces.extend(between.into_iter().chain(moved));
        closed.edits
    }

    /// Ends the string.
    fn end(&mut self) {
        if !self.codes.is_empty() {
            self.pieces.push(Piece::Shown(mem::take(&mut self.codes)));
        }
    }

    /// Ends the string before a glyph removed at `place`, whose `gap` takes the moves before it.
    fn open(&mut self, gap: &mut Gap, place: Place<'_>) {
        self.blanks = None;
        self.end();
        while let Some(&Piece::Move(number)) = self.pieces.last().filter(|_last| !gap.is_open()) {
            gap.add_number(place, number);
            let _moved: Option<Piece> = self.pieces.pop();
        }
        gap.open();
    }

    /// Ends the operator, which showed no glyph: `gap` takes its moves.
    fn pass(self, gap: &mut Gap, place: Place<'_>) {
        for piece in self.pieces {
            if let Piece::Move(number) = piece {
                gap.add_number(place, number);
            }
        }
    }

    /// Moves `block` by `number` of an array at `place`, which `gap` takes where open.
    fn shift(&mut self, block: &mut Block, gap: &mut Gap, place: Place<'_>, number: Fixed) {
        let none = Fixed::default();
        let moved = [none.minus(number), none, THOUSAND, none];
        text::advance(block, place.1, place.2, moved);
        if gap.is_open() {
            gap.add_number(place, number);
            self.less = true;
            if let Some(ref mut held) = self.blanks {
                if !held.codes.is_empty() {
                    held.pieces.push(Piece::Shown(mem::take(&mut held.codes)));
                }
                held.pieces.push(Piece::Move(number));
            }
        } else {
            self.pieces.push(Piece::Move(number));
        }
    }

    /// What it shows without the numbers after its last glyph, which `gap` takes, to stay where
    /// none is removed next; none without any.
    fn tail(&mut self, gap: &mut Gap, place: Place<'_>) -> Option<String> {
        let mut found = false;
        while let Some(&Piece::Move(number)) = self.pieces.last() {
            gap.add_number(place, number);
            let _moved: Option<Piece> = self.pieces.pop();
            found = true;
        }
        found.then(|| written(&self.pieces))
    }
}

/// What showing text found.
#[derive(Default)]
pub(super) struct Outcome {
    /// It showed a glyph that holds the place, and whether glyphs were removed before the first.
    pub closed: Option<bool>,
    /// The gaps before it, written after the operators they are from.
    pub edits: Vec<Edit>,
    /// It showed glyphs, removed or not.
    pub glyphs: bool,
    /// Where all the glyphs paint.
    pub ink: Ink,
    /// It still shows glyphs.
    pub kept: bool,
    /// The operator that begins the line, before what the operator there becomes.
    pub line: Option<Edit>,
    /// Marks met glyphs.
    pub removed: bool,
    /// What it shows without the numbers after its last glyph, where it has any.
    pub tail: Option<String>,
    /// What shows the same without those glyphs, when changed.
    pub text: Option<String>,
}

impl Outcome {
    /// A glyph that holds the place is shown at `place`, the text line matrix being `line`: it closes
    /// `gap`, before the spaces in `left`.
    ///
    /// # Errors
    ///
    /// As [`Gap::close`].
    fn close(
        &mut self,
        job: &job::Job<'_>,
        left: &mut Left,
        gap: &mut Gap,
        (place, line): (Place<'_>, &Matrix),
    ) -> Result<(), PdfError> {
        let (open, blanks) = (gap.is_open(), left.blanks.take());
        if let Some(ref held) = blanks {
            *gap = held.before.clone();
        }
        let mut closed = gap.close(job, place, line)?;
        self.closed = self.closed.or(Some(open));
        if self.line.is_none() {
            self.line = closed.line.take();
        }
        self.edits.extend(left.close(closed));
        if let Some(held) = blanks {
            left.pieces.extend(held.pieces);
            left.codes = held.codes;
        }
        Ok(())
    }
}

/// What shows text: the strings and moves of `TJ` arrays, and what is between arrays.
#[derive(Clone)]
enum Piece {
    /// Operators.
    Between(String),
    /// A move back, in thousandths of the size.
    Move(Fixed),
    /// Codes shown.
    Shown(Vec<u8>),
}

/// The move back, in thousandths of `size`, as far as `code` of a font of `divisor` units per
/// glyph space unit and `spacing` go; none where none goes as far (9.4.3, 9.4.4).
fn backward(code: &Code, size: Fixed, divisor: Fixed, spacing: Fixed) -> Option<Fixed> {
    let span = code
        .advance
        .times(size)
        .over(divisor)
        .unwrap_or_default()
        .plus(spacing);
    if span == Fixed::default() {
        return Some(span);
    }
    let thousandths = span.times(THOUSAND).over(size);
    thousandths.map(|found| Fixed::default().minus(found))
}

/// A code of `shown` that moves as far at size 0 as one of `length` bytes, `spaced` or not, and is
/// no text: zeros as long, or the space word spacing follows (9.3.3).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] where no such code is, [`ErrorCode::LimitExceeded`] past the work limit, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(super) fn blank(
    job: &job::Job<'_>,
    shown: &Font,
    (length, spaced): (usize, bool),
) -> Result<Vec<u8>, PdfError> {
    let bytes = if spaced { vec![b' '] } else { vec![0; length] };
    match shown.next(job, &bytes)? {
        Some(found) if found.length == length && found.spaced == spaced => Ok(bytes),
        _ => Err(job.unsupported()),
    }
}

/// The box of the glyph `code` of `shown` at the text matrix of `block`, in default user space;
/// none: it may paint anywhere; and whether text in it moves by the leading (9.2.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, under strict, a damaged font descriptor or glyph procedure, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter or a glyph procedure it cannot measure, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn boxed(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    block: &Block,
    shown: &Font,
    code: &Code,
) -> Result<(Option<Vec<Point>>, bool), PdfError> {
    let job = run.job;
    let mut leads = false;
    let user = text::scaled(&run.state.text, code.origin).then(&block.matrix());
    let none = Fixed::default();
    let wide = if shown.is_vertical() {
        Fixed::from_i64(1)
    } else {
        code.advance.over(shown.divisor()).unwrap_or_default()
    };
    let area = if let Some(procedures) = shown.procedures() {
        let mut ink = Ink {
            area: procedures.bounds(),
            ..Ink::default()
        };
        if let Some(id) = procedures.stream(code.selector) {
            ink.merge(procedure(run, cx, (procedures, shown.id()), id)?);
        }
        leads = ink.leads;
        if ink.all {
            return Ok((None, leads));
        }
        let inked = ink.area.map(|found| procedures.matrix().extent(found));
        let [_, bottom, _, top] = inked.unwrap_or_default();
        walk::joined(inked, [none, bottom, wide, top])
    } else {
        let read = shown.extent(job);
        let [descent, ascent] = job
            .tolerate(read, "9.8.1", "a font descriptor is malformed")?
            .unwrap_or_default();
        let advance = [none, descent, wide, ascent];
        match shown.outline(job, &mut run.caches.fonts.loaded, code)? {
            Some((traced, units)) => traced.corners().map_or(advance, |found| {
                walk::joined(Some(advance), units.extent(found))
            }),
            None => advance,
        }
    };
    // Stroked, it reaches half the line width further, times the miter limit at a miter join
    // (8.4.3.5, 9.3.6).
    if matches!(run.state.text.mode, 1 | 2 | 5 | 6) {
        let style = &run.state.style;
        let mut reach = Fixed::from_bits(style.width.bits().saturating_abs() >> 1_u32);
        if matches!(style.join, Join::Miter) {
            reach = reach.times(style.miter.max(Fixed::from_i64(1)));
        }
        let [left, bottom, right, top] = user.extent(area);
        let grown = [
            left.minus(reach),
            bottom.minus(reach),
            right.plus(reach),
            top.plus(reach),
        ];
        return Ok((Some(walk::corners(&run.state.matrix, grown)), leads));
    }
    let shape = walk::corners(&user.then(&run.state.matrix), area);
    Ok((Some(shape), leads))
}

/// Whether `shape`, none being anywhere, meets `marks`.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past the work limit, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn met(
    job: &job::Job<'_>,
    marks: Option<&Marks>,
    shape: Option<&[Point]>,
) -> Result<bool, PdfError> {
    let Some(listed) = marks else {
        return Ok(false);
    };
    shape.map_or_else(
        || Ok(!listed.list().is_empty()),
        |found| listed.meets(job, found),
    )
}

/// Fails [`crate::ErrorCode::Unsupported`] where a pattern paints glyphs of `shown` in the
/// current mode under `marks`, as [`cut::cell`] does where what a glyph surely paints is not
/// known (8.7.3.1, 9.3.6).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for such a pattern or an unknown filter, [`ErrorCode::Malformed`] for a damaged object or, under strict, a mesh's damaged data, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn patterned(
    run: &mut Run<'_, '_>,
    (marks, shown): (&Marks, &Font),
    (stage, decided): (&mut Stage, &mut mesh::Decided),
) -> Result<(), PdfError> {
    let mode = run.state.text.mode;
    let procedural = shown.procedures().is_some() && !matches!(mode, 3 | 7);
    let paints = [
        (matches!(mode, 0 | 2 | 4 | 6), run.state.fill.clone()),
        (matches!(mode, 1 | 2 | 5 | 6), run.state.stroke.clone()),
    ];
    for (used, paint) in paints {
        if used || procedural {
            cut::cell(run, (marks, &paint), None, (&mut *stage, &mut *decided))?;
        }
    }
    Ok(())
}

/// Where the glyph procedure `id` of `procedures`, of the font `font`, paints, in glyph space.
///
/// It is measured once for each line width and miter limit its strokes start with and resources it
/// runs with, where those are known (8.4.3.2, 9.6.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, under strict, a damaged glyph procedure, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter or a glyph procedure it cannot measure, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn procedure(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    (procedures, font): (&Procedures, Option<ObjectId>),
    id: ObjectId,
) -> Result<Ink, PdfError> {
    let style = &run.state.style;
    let place = match procedures.resources() {
        Some(own) if !own.same(&run.scope.resources) => own
            .id()
            .map(|found| (found, 1))
            .or_else(|| font.map(|found| (found, 3))),
        _ => cx.place,
    };
    let key = place.map(|(found, kind)| {
        let at = (found.number, kind);
        (id.number, at, style.width.bits(), style.miter.bits())
    });
    if let Some(found) = key.and_then(|known| cx.procedures.get(&known)) {
        return Ok(*found);
    }
    let job = run.job;
    let anywhere = Ink {
        all: true,
        area: None,
        leads: true,
        paints: true,
    };
    if run.depth >= job::NESTING || run.active.iter().any(|entry| entry.0 == id) {
        return Ok(anywhere);
    }
    let found = data::resolved(job, Object::Reference(id))?;
    if !matches!(*found.value(), Object::Stream(..)) {
        return Ok(Ink::default());
    }
    let opened = data::open(job, &mut run.caches.streams, &found)?;
    let outer = mem::replace(&mut cx.place, place);
    // Counted by its stack: see job::NESTING.
    let entered = (Some((id, "9.6.4")), 2);
    let result = interpret::enter(
        run,
        (Matrix::identity(), procedures.resources()),
        entered,
        |inside| walk::stream(inside, cx, opened, Mode::Measure, (false, None)),
    );
    cx.place = outer;
    let ink = match result {
        Ok(walked) => walked.ink,
        Err(error) if error.code() == ErrorCode::Malformed => {
            job.warn("9.6.4", "a glyph procedure is damaged")?;
            anywhere
        }
        Err(error) => return Err(error),
    };
    if let Some(known) = key {
        let _old: Option<Ink> = cx.procedures.insert(known, ink);
    }
    Ok(ink)
}

/// Shows `items`, strings and moves as `TJ` takes them, from `block`'s text matrix, by the
/// operator at `at`.
///
/// What it gives shows the same but the glyphs whose boxes meet `marks`, and the spaces after them
/// unless another glyph follows; `gap` holds what they and the moves by them moved until then
/// (9.4.3). No space goes where marked content `replaces` it by other text (14.9.4).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for an unknown filter or text it cannot cut, such as text without a font or in one it cannot read, [`ErrorCode::Malformed`] for a damaged object or, under strict, a damaged string or glyph procedure, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(super) fn show(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    block: &mut Block,
    (items, replaces): (&[Object], bool),
    (marks, gap, at): (Option<&Marks>, &mut Gap, u64),
) -> Result<Outcome, PdfError> {
    let job = run.job;
    let (mut outcome, mut left) = (Outcome::default(), Left::default());
    let Some(shown) = run.state.text.font.clone() else {
        // Not shown here, and where other readers would show it is not known.
        if items
            .iter()
            .any(|item| data::text(item).is_some_and(|bytes| !bytes.is_empty()))
        {
            return Err(job.unsupported());
        }
        for number in items.iter().filter_map(Fixed::from_object) {
            job.spend(1)?;
            left.shift(block, gap, (at, &run.state.text, false), number);
        }
        left.pass(gap, (at, &run.state.text, false));
        return Ok(outcome);
    };
    let (begins, divisor, vertical) = (gap.is_line(at), shown.divisor(), shown.is_vertical());
    for item in items {
        if let Some(number) = Fixed::from_object(item) {
            job.spend(1)?;
            left.shift(block, gap, (at, &run.state.text, vertical), number);
            continue;
        }
        let Some(bytes) = data::text(item) else {
            job.warn("9.4.3", "TJ holds neither a string nor a number")?;
            continue;
        };
        if bytes.is_empty() {
            continue;
        }
        if !shown.has_glyphs() || !shown.is_readable() {
            return Err(job.unsupported());
        }
        let mut rest = bytes;
        while !rest.is_empty() {
            job.spend(GLYPH_WORK)?;
            let Some(code) = shown.next(job, rest)? else {
                job.warn("9.7.6.3", "a string ends within a code")?;
                // It shows nothing, so no gap is written for it.
                if gap.is_open() {
                    left.less = true;
                } else {
                    left.codes.extend_from_slice(rest);
                    outcome.kept = true;
                }
                break;
            };
            // Its advance, so where what follows is, is not known.
            if !code.measured {
                return Err(job.unsupported());
            }
            outcome.glyphs = true;
            let (shape, leads) = boxed(run, cx, block, &shown, &code)?;
            outcome.ink.add(shape.as_deref());
            let meets = met(job, marks, shape.as_deref())?;
            if meets {
                cut::procedure(run, &shown, code.selector)?;
            }
            let codes = rest.get(..code.length).unwrap_or_default();
            // A space holds no place where others were removed.
            let open = gap.is_open() && (outcome.removed || !replaces);
            let blank = !meets && open && spaces(run, cx, &shown, (&code, codes))?;
            if !meets && !blank {
                let place = (at, &run.state.text, vertical);
                outcome.close(job, &mut left, gap, (place, &block.line()))?;
                outcome.ink.leads |= leads;
            }
            let settings = &run.state.text;
            let spacing = spacing(settings, &code);
            if meets || blank {
                let place = (at, settings, vertical);
                if meets {
                    outcome.removed = true;
                    left.open(gap, place);
                } else {
                    left.blank(gap, codes);
                }
                let moved = backward(&code, settings.size, divisor, spacing).unwrap_or(spacing);
                gap.add(place, moved, (code.length, code.spaced));
            } else {
                left.codes.extend_from_slice(codes);
                outcome.kept = true;
            }
            let moved = [code.advance, code.rise, divisor, spacing];
            text::advance(block, &run.state.text, vertical, moved);
            rest = rest.get(code.length..).unwrap_or_default();
        }
        left.end();
    }
    if let Some(found) = marks.filter(|_marks| outcome.removed) {
        patterned(run, (found, &shown), (&mut *cx.stage, &mut cx.meshes))?;
    }
    if !outcome.glyphs {
        left.pass(gap, (at, &run.state.text, vertical));
        return Ok(outcome);
    }
    if left.less || outcome.removed || (begins && outcome.closed != Some(false)) {
        outcome.text = Some(written(&left.pieces));
    }
    if marks.is_some() && outcome.closed.is_some() && !gap.is_open() {
        outcome.tail = left.tail(gap, (at, &run.state.text, vertical));
    }
    Ok(outcome)
}

/// Whether every reader paints nothing for `code` of `shown`, `bytes`, and it reads as white space
/// (9.2.4, 9.6.4, 9.10.2).
///
/// # Errors
///
/// As [`procedure`], [`Font::outline`] and [`Font::is_space`].
fn spaces(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    shown: &Font,
    (code, bytes): (&Code, &[u8]),
) -> Result<bool, PdfError> {
    if !shown.is_space(run, bytes)? {
        return Ok(false);
    }
    let Some(procedures) = shown.procedures() else {
        return shown.paints_nothing(run.job, &mut run.caches.fonts.loaded, code);
    };
    let Some(id) = procedures.stream(code.selector) else {
        return Ok(true);
    };
    let ink = procedure(run, cx, (procedures, shown.id()), id)?;
    Ok(!ink.all && ink.area.is_none())
}

/// What `code` moves on beside its advance in `settings` (9.3.2, 9.3.3).
const fn spacing(settings: &Settings, code: &Code) -> Fixed {
    if code.spaced {
        settings.character.plus(settings.word)
    } else {
        settings.character
    }
}

/// `pieces` as `TJ` arrays, moves next to each other added up, and what is between.
fn written(pieces: &[Piece]) -> String {
    let mut merged: Vec<Piece> = Vec::new();
    for piece in pieces.iter().cloned() {
        match (merged.last_mut(), piece) {
            (Some(&mut Piece::Move(ref mut total)), Piece::Move(more)) => *total = total.plus(more),
            (_, other) => merged.push(other),
        }
    }
    let mut out = String::new();
    let mut within = false;
    for piece in merged {
        let between = matches!(piece, Piece::Between(_));
        if within && between {
            out.push_str("] TJ");
        }
        if !out.is_empty() {
            out.push(' ');
        }
        if !within && !between {
            out.push('[');
        }
        within = !between;
        match piece {
            Piece::Between(text) => out.push_str(&text),
            Piece::Move(number) => marks::rounded(&mut out, number, gap::DIGITS),
            Piece::Shown(bytes) => write_string(&mut out, &bytes),
        }
    }
    if within {
        out.push_str("] TJ");
    }
    out
}
