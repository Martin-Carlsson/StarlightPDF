//! What an operator that shows text becomes: what stays in its place, what is new between, then all
//! that set as it was (ISO 32000-2:2020, 9.3.1, 9.4.2, 9.4.3).

use core::{mem, slice};

use crate::PdfError;
use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::render::data::{self, Category};
use crate::render::edit::plan::Placed;
use crate::render::edit::tokens::WHOLE;
use crate::render::edit::walk::{Context, Frame, PREFIX};
use crate::render::fixed::Fixed;
use crate::render::geometry::{Matrix, Point};
use crate::render::interpret::{Run, numbers};
use crate::render::origins::Show;
use crate::render::rewrite::copy::fresh;
use crate::render::rewrite::number::decimal;
use crate::render::rewrite::show::{EXACT, Piece, backward, spacing, written};
use crate::render::text::font::THOUSAND;
use crate::syntax::write_name;

/// The least move written, in thousandths of the size: 2 to the -10.
const LEAST: Fixed = Fixed::from_bits(1_i64 << 22_u32);

/// How far apart two places are one, in units of text space: 2 to the -16.
const NEAR: Fixed = Fixed::from_bits(1_i64 << 16_u32);

/// The pieces of a `TJ` array, so that one never takes more than an operator may.
const PIECES: usize = 4096;

/// A font a stream names.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Named {
    /// One new characters are drawn in, by its index.
    Drawn(usize),
    /// One of the file.
    Own(ObjectId),
}

/// What is written of an operator.
#[derive(Default)]
struct Pen {
    /// The new color is set.
    colored: bool,
    /// The font set, and how much larger than the operator's it is; none where that is as it was.
    font: Option<(Option<usize>, Fixed)>,
    /// Those of the array being written.
    held: usize,
    /// What is written.
    pieces: Vec<Piece>,
    /// Where the text matrix is; none where the operator's goes on.
    place: Option<Point>,
}

impl Pen {
    /// Writes `piece`, codes joined to those before.
    fn add(&mut self, piece: Piece) {
        if let Piece::Shown(ref more) = piece
            && let Some(&mut Piece::Shown(ref mut last)) = self.pieces.last_mut()
        {
            last.extend_from_slice(more);
            return;
        }
        self.held = if matches!(piece, Piece::Between(_)) {
            0
        } else {
            self.held.saturating_add(1)
        };
        self.pieces.push(piece);
        if self.held >= PIECES {
            self.held = 0;
            self.pieces.push(Piece::Between(String::new()));
        }
    }
}

/// How far along the text space of `matrix` it is from `from` to `to`; none where that is off its
/// baseline.
fn between(matrix: &Matrix, from: Point, to: Point) -> Option<Fixed> {
    let (across, down) = (to.across.minus(from.across), to.down.minus(from.down));
    let [aa, bb, ..] = matrix.terms;
    let near = |one: Fixed, other: Fixed| {
        one.minus(other).bits().unsigned_abs() <= NEAR.bits().unsigned_abs()
    };
    if near(across, Fixed::default()) && near(down, Fixed::default()) {
        return Some(Fixed::default());
    }
    let long = if aa.bits().unsigned_abs() >= bb.bits().unsigned_abs() {
        across.over(aa)?
    } else {
        down.over(bb)?
    };
    (near(long.times(aa), across) && near(long.times(bb), down)).then_some(long)
}

/// Writes by `pen` the `items` of the operator `index`, whose line is at `line`: the codes that stay
/// at their places, and what is new between them.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for a code that goes whose move no number makes, else as [`shown`] and [`restored`].
fn codes(
    run: &Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    (pen, items): (&mut Pen, &[Object]),
    (index, show, line): (usize, &Show, Matrix),
) -> Result<(), PdfError> {
    let job = run.job;
    let (origins, plan) = (cx.origins, cx.plan);
    let settings = &show.settings;
    let font = settings.font.as_ref();
    let divisor = font.map_or(THOUSAND, |found| found.divisor());
    let first = plan.placed.partition_point(|placed| placed.show < index);
    let mut anew = plan.placed.get(first..).unwrap_or_default();
    anew = anew
        .get(..anew.partition_point(|placed| placed.show == index))
        .unwrap_or_default();
    let mut glyph = origins.of.partition_point(|origin| origin.show < index);
    let [_, _, _, _, across, down] = show.text.terms;
    let mut end = Point { across, down };
    for item in items {
        job.spend(1)?;
        if let Some(number) = Fixed::from_object(item) {
            if pen.place.is_none() {
                pen.add(Piece::Move(number));
            }
            let back = number.times(settings.size).over(THOUSAND);
            let moved = Point {
                across: Fixed::default()
                    .minus(back.unwrap_or_default())
                    .times(settings.scale),
                down: Fixed::default(),
            };
            end = passed(show, end, moved);
            continue;
        }
        let mut rest = data::text(item).unwrap_or_default();
        // A string may end within a code.
        while let Some(origin) = origins.of.get(glyph).filter(|found| found.show == index)
            && let Some((given, after)) = rest.split_at_checked(origin.code.length.min(rest.len()))
            && !given.is_empty()
        {
            job.spend(1)?;
            let before = anew.partition_point(|placed| placed.next <= glyph);
            let (now, later) = anew.split_at_checked(before).unwrap_or_default();
            shown(run, cx, frame, (show, &mut *pen), now)?;
            anew = later;
            let code = &origin.code;
            let extra = spacing(settings, code);
            if plan.gone.binary_search(&glyph).is_err() {
                restored(run, cx, frame, (show, &mut *pen), (&line, origin.place))?;
                pen.add(Piece::Shown(given.to_vec()));
            } else if pen.place.is_none() {
                let back = backward(code, settings.size, divisor, extra)
                    .filter(|_found| code.rise == Fixed::default());
                pen.add(Piece::Move(back.ok_or_else(|| job.unsupported())?));
            } else {
                // Its place is passed by what sets that of the next.
            }
            let scaled =
                |value: Fixed| value.times(settings.size).over(divisor).unwrap_or_default();
            let moved = Point {
                across: scaled(code.advance).plus(extra).times(settings.scale),
                down: scaled(code.rise),
            };
            end = passed(show, origin.place, moved);
            (rest, glyph) = (after, glyph.saturating_add(1));
        }
        if !rest.is_empty() {
            restored(run, cx, frame, (show, &mut *pen), (&line, end))?;
            pen.add(Piece::Shown(rest.to_vec()));
        }
    }
    shown(run, cx, frame, (show, &mut *pen), anew)?;
    restored(run, cx, frame, (show, pen), (&line, end))
}

/// The name in this stream of the font `drawn` names, else that of `show`.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for one without a name of its own or a number, else as [`fresh`] and [`Context::font`].
fn font(
    run: &Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    (show, drawn): (&Show, Option<usize>),
) -> Result<Vec<u8>, PdfError> {
    let (key, id) = if let Some(index) = drawn {
        (Named::Drawn(index), cx.font(run.job, index)?)
    } else {
        if let Some(name) = show.name.as_ref() {
            return Ok(name.to_vec());
        }
        let own = show.settings.font.as_ref().and_then(|found| found.id());
        let id = own.ok_or_else(|| run.job.unsupported())?;
        (Named::Own(id), id)
    };
    if let Some(known) = frame.fonts.iter().find(|entry| entry.0 == key) {
        return Ok(known.1.clone());
    }
    let name = fresh(run, PREFIX, &mut frame.named, Category::Font)?;
    frame
        .added
        .push((b"Font", name.clone(), Object::Reference(id)));
    frame.fonts.push((key, name.clone()));
    Ok(name)
}

/// The number of `TJ` that moves `long` along text space at `size` and `scale`; none where none does.
fn moving(long: Fixed, size: Fixed, scale: Fixed) -> Option<Fixed> {
    if long == Fixed::default() {
        return Some(long);
    }
    let back = Fixed::default().minus(long).times(THOUSAND);
    back.over(size.times(scale))
}

/// Where the text matrix of `show` is, `moved` along its text space from `place`.
fn passed(show: &Show, place: Point, moved: Point) -> Point {
    let vector = show.text.linear(moved);
    Point {
        across: place.across.plus(vector.across),
        down: place.down.plus(vector.down),
    }
}

/// Writes `matrix` and `Tm`.
fn placed(out: &mut String, matrix: &Matrix) {
    for term in matrix.terms {
        decimal(out, term);
        out.push(' ');
    }
    out.push_str("Tm ");
}

/// Writes by `pen` what sets all as it was where it is not: the text line at `line`, the text matrix
/// at `end`.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) where no operator does, else as [`font`].
fn restored(
    run: &Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    (show, pen): (&Show, &mut Pen),
    (line, end): (&Matrix, Point),
) -> Result<(), PdfError> {
    if pen.place.take().is_none() {
        return Ok(());
    }
    let settings = &show.settings;
    let mut text = String::new();
    if pen.font.take().is_some_and(|set| set != (None, WHOLE)) {
        sized(
            &mut text,
            &font(run, cx, frame, (show, None))?,
            settings.size,
        );
    }
    if mem::take(&mut pen.colored) {
        text.push_str(&frame.paint(run.job, settings.mode)?);
    }
    placed(&mut text, line);
    pen.add(Piece::Between(text));
    let [_, _, _, _, across, down] = line.terms;
    let long = between(line, Point { across, down }, end);
    let number = long.and_then(|found| moving(found, settings.size, settings.scale));
    let moved = number.ok_or_else(|| run.job.unsupported())?;
    if moved != Fixed::default() {
        pen.add(Piece::Move(moved));
    }
    Ok(())
}

/// What the operator `name` of `operands`, `index` among those that show text, whose line is at
/// `line`, becomes (9.4.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for wrong operands, else as [`codes`].
pub(super) fn rewritten(
    run: &Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    (name, operands): (&[u8], &[Object]),
    (index, line): (usize, Matrix),
) -> Result<String, PdfError> {
    let job = run.job;
    let origins = cx.origins;
    let show = origins
        .shows
        .get(index)
        .ok_or_else(|| job.objects.malformed())?;
    let mut out = String::new();
    if name == b"\"" {
        let set = numbers::<2>(job, operands.get(..2).unwrap_or_default())?;
        for (value, operator) in set.into_iter().zip([" Tw ", " Tc "]) {
            decimal(&mut out, value);
            out.push_str(operator);
        }
    }
    if matches!(name, b"'" | b"\"") {
        out.push_str("T* ");
    }
    let items = match operands.last() {
        Some(array) if name == b"TJ" => data::items(array).unwrap_or_default(),
        Some(_) | None => operands.last().map_or(&[][..], slice::from_ref),
    };
    let mut pen = Pen::default();
    codes(run, cx, frame, (&mut pen, items), (index, show, line))?;
    out.push_str(&written(&pen.pieces, EXACT));
    Ok(out)
}

/// Writes by `pen` the codes `anew` at their places.
///
/// # Errors
///
/// As [`font`] and [`Frame::paint`].
fn shown(
    run: &Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    (show, pen): (&Show, &mut Pen),
    anew: &[Placed],
) -> Result<(), PdfError> {
    let settings = &show.settings;
    let [aa, bb, cc, dd, _, _] = show.text.terms;
    for code in anew {
        run.job.spend(1)?;
        let mut text = String::new();
        let size = settings.size.times(code.factor);
        let wanted = (code.mark.font, code.factor);
        if wanted != pen.font.unwrap_or((None, WHOLE)) {
            sized(
                &mut text,
                &font(run, cx, frame, (show, code.mark.font))?,
                size,
            );
        }
        pen.font = Some(wanted);
        if code.recolored != pen.colored {
            pen.colored = code.recolored;
            text.push_str(&if code.recolored {
                cx.color(settings.mode)
            } else {
                frame.paint(run.job, settings.mode)?
            });
        }
        let place = code.place;
        let number = pen
            .place
            .and_then(|from| between(&show.text, from, place))
            .and_then(|long| moving(long, size, settings.scale));
        let mut at = place;
        if let Some(moved) = number {
            if !text.is_empty() {
                pen.add(Piece::Between(text));
            }
            if moved.bits().unsigned_abs() > LEAST.bits().unsigned_abs() {
                pen.add(Piece::Move(moved));
            } else {
                at = pen.place.unwrap_or(place);
            }
        } else {
            // Moves right before a new matrix do nothing.
            while let Some(&Piece::Move(_)) = pen.pieces.last() {
                let _moved: Option<Piece> = pen.pieces.pop();
            }
            let terms = [aa, bb, cc, dd, place.across, place.down];
            placed(&mut text, &Matrix { terms });
            pen.add(Piece::Between(text));
        }
        pen.add(Piece::Shown(code.mark.bytes().to_vec()));
        let moved = code.mark.moves(settings, size, code.mark.spacing(settings));
        pen.place = Some(passed(show, at, moved));
    }
    Ok(())
}

/// Writes `Tf` of the font `name` at `size`.
fn sized(out: &mut String, name: &[u8], size: Fixed) {
    write_name(out, name);
    out.push(' ');
    decimal(out, size);
    out.push_str(" Tf ");
}
