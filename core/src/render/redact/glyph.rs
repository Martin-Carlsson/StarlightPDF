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
use crate::render::redact::marks::{self, Marks};
use crate::render::redact::stage::Stage;
use crate::render::redact::walk::{self, Context, Ink, Mode};
use crate::render::redact::{cut, mesh};
use crate::render::stroke::Join;
use crate::render::text::font::{Code, THOUSAND};
use crate::render::text::type3::Procedures;
use crate::render::text::{self, Block, Font};
use crate::syntax::write_string;
use crate::{ErrorCode, PdfError};

/// Work of a glyph.
const GLYPH_WORK: u64 = 256;

/// What a `TJ` array shows: strings and moves.
enum Piece {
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

/// A code of `shown` that moves as far as `code` at size 0 and is no text: zeros as long, or
/// the space word spacing follows (9.3.3).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] where no such code is, [`ErrorCode::LimitExceeded`] past the work limit, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn blank(job: &job::Job<'_>, shown: &Font, code: &Code) -> Result<Vec<u8>, PdfError> {
    let bytes = if code.spaced {
        vec![b' ']
    } else {
        vec![0; code.length]
    };
    match shown.next(job, &bytes)? {
        Some(found) if found.length == code.length && found.spaced == code.spaced => Ok(bytes),
        _ => Err(job.unsupported()),
    }
}

/// The box of the glyph `code` of `shown` at the text matrix of `block`, in default user space;
/// none: it may paint anywhere (9.2.4).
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
) -> Result<Option<Vec<Point>>, PdfError> {
    let job = run.job;
    let user = text::scaled(&run.state.text, code.origin).then(&block.matrix());
    let none = Fixed::default();
    let wide = if shown.is_vertical() {
        Fixed::from_i64(1)
    } else {
        code.advance.over(shown.divisor()).unwrap_or_default()
    };
    let area = if let Some(procedures) = shown.procedures() {
        let mut ink = Ink {
            all: false,
            area: procedures.bounds(),
        };
        if let Some(id) = procedures.stream(code.selector) {
            ink.merge(procedure(run, cx, (procedures, shown.id()), id)?);
        }
        if ink.all {
            return Ok(None);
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
        return Ok(Some(walk::corners(&run.state.matrix, grown)));
    }
    Ok(Some(walk::corners(&user.then(&run.state.matrix), area)))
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

/// Shows `items`, strings and moves as `TJ` takes them, from `block`'s text matrix.
///
/// It gives the array that shows the same but the glyphs whose boxes meet `marks`, moving past
/// them instead, when any do, where all the glyphs paint, and whether it still shows any (9.4.3).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for an unknown filter or text it cannot cut, such as text without a font or in one it cannot read, [`ErrorCode::Malformed`] for a damaged object or, under strict, a damaged string or glyph procedure, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(super) fn show(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    block: &mut Block,
    items: &[Object],
    marks: Option<&Marks>,
) -> Result<(Option<String>, Ink, bool), PdfError> {
    let job = run.job;
    let mut ink = Ink::default();
    let Some(shown) = run.state.text.font.clone() else {
        // Not shown here, and where other readers would show it is not known.
        if items
            .iter()
            .any(|item| data::text(item).is_some_and(|bytes| !bytes.is_empty()))
        {
            return Err(job.unsupported());
        }
        return Ok((None, ink, false));
    };
    let (vertical, divisor) = (shown.is_vertical(), shown.divisor());
    let mut pieces = Vec::new();
    let (mut removed, mut remains) = (false, false);
    for item in items {
        if let Some(number) = Fixed::from_object(item) {
            job.spend(1)?;
            let none = Fixed::default();
            let moved = [none.minus(number), none, THOUSAND, none];
            text::advance(block, &run.state.text, vertical, moved);
            pieces.push(Piece::Move(number));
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
        let mut kept = Vec::new();
        let mut rest = bytes;
        while !rest.is_empty() {
            job.spend(GLYPH_WORK)?;
            let Some(code) = shown.next(job, rest)? else {
                job.warn("9.7.6.3", "a string ends within a code")?;
                kept.extend_from_slice(rest);
                remains = true;
                break;
            };
            // Its advance, so where what follows is, is not known.
            if !code.measured {
                return Err(job.unsupported());
            }
            let shape = boxed(run, cx, block, &shown, &code)?;
            ink.add(shape.as_deref());
            let meets = match marks {
                Some(listed) => shape.as_deref().map_or_else(
                    || Ok(!listed.list().is_empty()),
                    |found| listed.meets(job, found),
                )?,
                None => false,
            };
            if meets {
                cut::procedure(run, &shown, code.selector)?;
            }
            let settings = &run.state.text;
            let mut spacing = settings.character;
            if code.spaced {
                spacing = spacing.plus(settings.word);
            }
            if meets {
                removed = true;
                match backward(&code, settings.size, divisor, spacing) {
                    Some(moved) => {
                        if !kept.is_empty() {
                            pieces.push(Piece::Shown(mem::take(&mut kept)));
                        }
                        pieces.push(Piece::Move(moved));
                    }
                    // At size 0 it draws nothing and a move is nothing: a code that moves as far
                    // takes its place (9.4.4).
                    None if settings.size == Fixed::default() => {
                        kept.extend(blank(job, &shown, &code)?);
                    }
                    None => return Err(job.unsupported()),
                }
            } else {
                kept.extend_from_slice(rest.get(..code.length).unwrap_or_default());
                remains = true;
            }
            let moved = [code.advance, code.rise, divisor, spacing];
            text::advance(block, &run.state.text, vertical, moved);
            rest = rest.get(code.length..).unwrap_or_default();
        }
        if !kept.is_empty() {
            pieces.push(Piece::Shown(kept));
        }
    }
    if !removed {
        return Ok((None, ink, remains));
    }
    if let Some(found) = marks {
        patterned(run, (found, &shown), (&mut *cx.stage, &mut cx.meshes))?;
    }
    Ok((Some(written(pieces)), ink, remains))
}

/// `pieces` as a `TJ` array, moves next to each other added up.
fn written(pieces: Vec<Piece>) -> String {
    let mut merged: Vec<Piece> = Vec::new();
    for piece in pieces {
        match (merged.last_mut(), piece) {
            (Some(&mut Piece::Move(ref mut total)), Piece::Move(more)) => *total = total.plus(more),
            (_, other) => merged.push(other),
        }
    }
    let mut out = String::from("[");
    for (at, piece) in merged.into_iter().enumerate() {
        if at > 0 {
            out.push(' ');
        }
        match piece {
            Piece::Move(number) => marks::decimal(&mut out, number),
            Piece::Shown(bytes) => write_string(&mut out, &bytes),
        }
    }
    out.push(']');
    out
}
