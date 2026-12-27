//! What an operator that shows text becomes: what stays in its place, what is new between, then all
//! that set as it was (ISO 32000-2:2020, 9.3.1, 9.4.2, 9.4.3).

use core::{mem, slice};

use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::render::data::{self, Category};
use crate::render::edit::paint;
use crate::render::edit::plan::Placed;
use crate::render::edit::tokens::{Growth, WHOLE};
use crate::render::edit::walk::{Context, Frame, MOST, PREFIX};
use crate::render::fixed::Fixed;
use crate::render::geometry::{Matrix, Point};
use crate::render::interpret::{Run, numbers};
use crate::render::job::{Job, OPERANDS_HELD};
use crate::render::origins::Show;
use crate::render::rewrite::copy::fresh;
use crate::render::rewrite::number::decimal;
use crate::render::rewrite::show::{EXACT, Piece, backward, spacing, written};
use crate::render::text::font::THOUSAND;
use crate::store::Held;
use crate::syntax::write_name;
use crate::{ErrorCode, PdfError};

/// The most bytes an object read takes, on any platform.
const ITEM: usize = 48;

/// The least move written, in thousandths of the size: 2 to the -10.
const LEAST: Fixed = Fixed::from_bits(1_i64 << 22_u32);

/// How far apart two places are one, in units of text space: 2 to the -16.
pub(super) const NEAR: Fixed = Fixed::from_bits(1_i64 << 16_u32);

/// The pieces of a `TJ` array, so that one never takes more than an operator may.
const PIECES: usize = 4096;

const _: () = assert!(size_of::<Object>() <= ITEM, "an object takes more");

/// A font a stream names.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Named {
    /// One new characters are drawn in, by its index.
    Drawn(usize),
    /// One of the file.
    Own(ObjectId),
}

/// What is written of an operator.
struct Pen {
    /// The new color is set.
    colored: bool,
    /// The font set, and how much larger than the operator's it is; none where that is as it was.
    font: Option<(Option<usize>, Growth)>,
    /// Those of the array being written.
    held: usize,
    /// What holds `pieces` and what they become.
    lent: Held,
    /// What is written.
    pieces: Vec<Piece>,
    /// Where the text matrix is; none where the operator's goes on.
    place: Option<Point>,
    /// The most bytes `pieces` become.
    room: usize,
}

impl Pen {
    /// Writes `piece`, codes joined to those before, held first.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::LimitExceeded`] past [`MOST`] bytes or once work runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn add(&mut self, job: &Job<'_>, mut piece: Piece) -> Result<(), PdfError> {
        let operation = job.objects.operation();
        // Spaces, brackets, `TJ` and a number's digits, then two bytes a code's at most.
        let (own, text) = match piece {
            Piece::Between(ref mut text) => {
                text.shrink_to_fit();
                job.spend(data::wide(text.len()))?;
                (text.capacity(), text.len())
            }
            Piece::Move(_) => (0, 0),
            Piece::Shown(ref bytes) => (bytes.capacity(), bytes.len().saturating_mul(2)),
        };
        let more = text.saturating_add(32);
        self.room = self.room.saturating_add(more);
        if data::wide(self.room) > MOST {
            return Err(job.limit());
        }
        self.lent.take(data::wide(more), operation)?;
        if let Piece::Shown(ref codes) = piece
            && let Some(&mut Piece::Shown(ref mut last)) = self.pieces.last_mut()
        {
            self.lent.reserve(last, codes.len(), operation)?;
            last.extend_from_slice(codes);
            return Ok(());
        }
        self.lent.take(data::wide(own), operation)?;
        self.held = if matches!(piece, Piece::Between(_)) {
            0
        } else {
            self.held.saturating_add(1)
        };
        // And one to end the array.
        self.lent.reserve(&mut self.pieces, 2, operation)?;
        self.pieces.push(piece);
        if self.held >= PIECES {
            self.held = 0;
            self.pieces.push(Piece::Between(String::new()));
        }
        Ok(())
    }

    /// `out`, then what is written.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] when memory runs out.
    fn finish(self, job: &Job<'_>, mut out: String) -> Result<String, PdfError> {
        out.try_reserve_exact(self.room)
            .map_err(|_error| PdfError::new(ErrorCode::BudgetExceeded, job.objects.operation()))?;
        Ok(written(out, &self.pieces, EXACT))
    }

    /// Whether strict reading takes every array of `pieces`: a string counts as an object and the
    /// room its bytes were read into, which may double.
    fn is_readable(&self) -> bool {
        self.pieces
            .split(|piece| matches!(*piece, Piece::Between(_)))
            .all(|array| {
                let held = array.iter().fold(ITEM, |held, piece| {
                    let own = match *piece {
                        Piece::Shown(ref codes) => {
                            let room = codes.len().saturating_mul(2).max(8);
                            room.saturating_add(ITEM)
                        }
                        Piece::Between(_) | Piece::Move(_) => 0,
                    };
                    held.saturating_add(own).saturating_add(ITEM)
                });
                held <= OPERANDS_HELD
            })
    }

    /// Nothing written, what will be held beside `held`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] when memory runs out.
    fn new(job: &Job<'_>, held: &Held) -> Result<Self, PdfError> {
        Ok(Self {
            colored: false,
            font: None,
            held: 0,
            lent: held.hold(0, job.objects.operation())?,
            pieces: Vec::new(),
            place: None,
            room: 0,
        })
    }
}

/// How far along the text space of `matrix` it is from `from` to `to`; none where that is off its
/// baseline.
fn between(matrix: &Matrix, from: Point, to: Point) -> Option<Fixed> {
    let (across, down) = (to.across.minus(from.across), to.down.minus(from.down));
    let [aa, bb, ..] = matrix.terms;
    if is_near(across, Fixed::default()) && is_near(down, Fixed::default()) {
        return Some(Fixed::default());
    }
    let long = if aa.bits().unsigned_abs() >= bb.bits().unsigned_abs() {
        across.over(aa)?
    } else {
        down.over(bb)?
    };
    (is_near(long.times(aa), across) && is_near(long.times(bb), down)).then_some(long)
}

/// Writes by `pen` the `items` of the operator `index`, whose line is at `line`: the codes that stay
/// at their places, and what is new between them.
///
/// # Errors
///
/// As [`shown`] and [`restored`].
fn codes(
    run: &mut Run<'_, '_>,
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
                pen.add(job, Piece::Move(number))?;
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
                pen.add(job, Piece::Shown(given.to_vec()))?;
            } else if pen.place.is_none() {
                let back = backward(code, settings.size, divisor, extra).filter(|found| {
                    code.rise == Fixed::default() && found.bits().saturating_abs() < i64::MAX
                });
                match back {
                    Some(moved) => pen.add(job, Piece::Move(moved))?,
                    // A matrix sets the place of the next.
                    None => pen.place = Some(origin.place),
                }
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
            pen.add(job, Piece::Shown(rest.to_vec()))?;
        }
    }
    shown(run, cx, frame, (show, &mut *pen), anew)?;
    restored(run, cx, frame, (show, pen), (&line, end))
}

/// The name in this stream of the font `drawn` names, else that of `show`.
///
/// # Errors
///
/// As [`fresh`], [`Context::font`] and [`Context::indirect`].
fn font(
    run: &Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    (show, drawn): (&Show, Option<usize>),
) -> Result<Vec<u8>, PdfError> {
    let job = run.job;
    let (key, id) = if let Some(index) = drawn {
        (Named::Drawn(index), cx.font(job, index)?)
    } else {
        if let Some(name) = show.name.as_ref() {
            return Ok(name.to_vec());
        }
        let set = show.settings.font.as_ref();
        let own = set.ok_or_else(|| job.unsupported())?;
        let id = match own.id() {
            Some(known) => known,
            None => cx.indirect(job, own.given())?,
        };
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

/// Whether `one` and `other` are one place.
pub(super) const fn is_near(one: Fixed, other: Fixed) -> bool {
    one.minus(other).bits().unsigned_abs() <= NEAR.bits().unsigned_abs()
}

/// Writes what begins the line `line` before what `name` of `operands` shows, the text line matrix
/// being another where `adrift` (9.4.2, 9.4.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for wrong operands.
pub(super) fn led(
    out: &mut String,
    job: &Job<'_>,
    (name, operands): (&[u8], &[Object]),
    (line, adrift): (&Matrix, bool),
) -> Result<(), PdfError> {
    if name == b"\"" {
        let set = numbers::<2>(job, operands.get(..2).unwrap_or_default())?;
        for (value, operator) in set.into_iter().zip([" Tw ", " Tc "]) {
            decimal(out, value);
            out.push_str(operator);
        }
    }
    if adrift {
        placed(out, line);
    } else if matches!(name, b"'" | b"\"") {
        out.push_str("T* ");
    } else {
        // It shows on the line it is on.
    }
    Ok(())
}

/// The number of `TJ` that moves `long` along text space at `size` and `scale`; none where none does.
fn moving(long: Fixed, size: Fixed, scale: Fixed) -> Option<Fixed> {
    if long == Fixed::default() {
        return Some(long);
    }
    let back = Fixed::default().minus(long).times(THOUSAND);
    let number = back.over(size.times(scale))?;
    let moved = number.times(size).over(THOUSAND)?.times(scale);
    is_near(moved, Fixed::default().minus(long)).then_some(number)
}

/// Where the text matrix of `show` is, `moved` along its text space from `place`.
pub(super) fn passed(show: &Show, place: Point, moved: Point) -> Point {
    let vector = show.text.linear(moved);
    Point {
        across: place.across.plus(vector.across),
        down: place.down.plus(vector.down),
    }
}

/// Writes `matrix` and `Tm`.
pub(super) fn placed(out: &mut String, matrix: &Matrix) {
    for term in matrix.terms {
        decimal(out, term);
        out.push(' ');
    }
    out.push_str("Tm ");
}

/// Writes by `pen` what sets all as it was where it is not: the text line at `line`, where a number
/// then moves to `end`, and the text matrix at `end`.
///
/// # Errors
///
/// As [`font`], [`paint::restored`] and [`Pen::add`].
fn restored(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    (show, pen): (&Show, &mut Pen),
    (line, end): (&Matrix, Point),
) -> Result<(), PdfError> {
    if pen.place.take().is_none() {
        return Ok(());
    }
    let job = run.job;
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
        text.push_str(&paint::restored(run, cx, frame, settings.mode)?);
    }
    let [aa, bb, cc, dd, across, down] = line.terms;
    let long = between(line, Point { across, down }, end);
    let number = long.and_then(|found| moving(found, settings.size, settings.scale));
    // Else the next operator to begin a line is told where.
    frame.adrift = number.is_none();
    if number.is_some() {
        placed(&mut text, line);
    } else {
        let terms = [aa, bb, cc, dd, end.across, end.down];
        placed(&mut text, &Matrix { terms });
    }
    pen.add(job, Piece::Between(text))?;
    if let Some(moved) = number.filter(|found| *found != Fixed::default()) {
        pen.add(job, Piece::Move(moved))?;
    }
    Ok(())
}

/// What the operator `name` of `operands`, `index` among those that show text, whose line is at
/// `line`, becomes (9.4.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for wrong operands, [`ErrorCode::LimitExceeded`] for an array [`Request::readable`](crate::render::edit::request::Request::readable) refuses, else as [`codes`].
pub(super) fn rewritten(
    run: &mut Run<'_, '_>,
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
    let adrift = matches!(name, b"'" | b"\"") && mem::take(&mut frame.adrift);
    led(&mut out, job, (name, operands), (&line, adrift))?;
    let items = match operands.last() {
        Some(array) if name == b"TJ" => data::items(array).unwrap_or_default(),
        Some(_) | None => operands.last().map_or(&[][..], slice::from_ref),
    };
    let mut pen = Pen::new(job, cx.held)?;
    codes(run, cx, frame, (&mut pen, items), (index, show, line))?;
    if cx.request.readable && !pen.is_readable() {
        return Err(job.limit());
    }
    pen.finish(job, out)
}

/// Writes by `pen` the codes `anew` at their places.
///
/// # Errors
///
/// As [`font`] and [`paint::restored`].
fn shown(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    (show, pen): (&Show, &mut Pen),
    anew: &[Placed],
) -> Result<(), PdfError> {
    let job = run.job;
    let settings = &show.settings;
    let [aa, bb, cc, dd, _, _] = show.text.terms;
    for code in anew {
        job.spend(1)?;
        let mut text = String::new();
        let size = code.factor.size(settings.size);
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
                paint::restored(run, cx, frame, settings.mode)?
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
                pen.add(job, Piece::Between(text))?;
            }
            if moved.bits().unsigned_abs() > LEAST.bits().unsigned_abs() {
                pen.add(job, Piece::Move(moved))?;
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
            pen.add(job, Piece::Between(text))?;
        }
        pen.add(job, Piece::Shown(code.mark.bytes().to_vec()))?;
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
