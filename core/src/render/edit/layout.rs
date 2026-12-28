//! Lays a paragraph's text out in the frame its lines had.

use core::mem;

use crate::PdfError;
use crate::render::edit::change::{Style, is_below, line_of};
use crate::render::edit::fonts::Fonts;
use crate::render::edit::frame::{Frame, NONE, Row, placed};
use crate::render::edit::host::passed;
use crate::render::edit::plan::{Placed, Plan};
use crate::render::edit::request::Request;
use crate::render::edit::tokens::{ONE, Source, Token, Tokens, WHOLE, What};
use crate::render::edit::view::{Mark, View};
use crate::render::fixed::Fixed;
use crate::render::geometry::{Matrix, Point};
use crate::render::grouping::{Item, push};
use crate::render::job::Job;
use crate::store::Held;

/// Puts what a layout moves in a plan.
struct Placer<'laying, 'page, 'job> {
    /// The paragraph's frame.
    frame: &'laying Frame<'page>,
    /// What holds the plan.
    held: &'laying mut Held,
    /// The way back from displayed points of the operator last asked for.
    inverse: Option<(usize, Matrix)>,
    /// The job.
    job: &'laying Job<'job>,
    /// The plan.
    plan: &'laying mut Plan,
}

impl Placer<'_, '_, '_> {
    /// Shows the glyph of `style` again, as `token` says, at `place`; where none, where it was.
    ///
    /// # Errors
    ///
    /// As [`Self::show`].
    fn again(
        &mut self,
        token: &Token,
        style: Style,
        place: Option<(Fixed, usize)>,
    ) -> Result<(), PdfError> {
        push(self.job, self.held, &mut self.plan.gone, style.glyph)?;
        let mark = self.frame.view.mark(style.glyph);
        mark.map_or(Ok(()), |shown| self.show(token, (style, shown), place))
    }

    /// Shows the blank at `at`, the space at `index`, again, as `token` says, at `place`; where none,
    /// where it was.
    ///
    /// # Errors
    ///
    /// As [`Self::show`].
    fn blank(
        &mut self,
        token: &Token,
        (index, at): (usize, usize),
        place: Option<(Fixed, usize)>,
    ) -> Result<(), PdfError> {
        let frame = self.frame;
        let Some(blank) = frame.view.blank(at) else {
            return Ok(());
        };
        let line = line_of(frame.lines, index);
        let below = is_below(frame.lines, line, (index, at));
        let style = Style {
            ahead: false,
            glyph: blank.glyph,
            line: line.saturating_add(usize::from(below)),
            size: blank.size,
        };
        self.again(token, style, place)
    }

    /// Puts `token` `along` the direction of the line of the number `number`; one that `stays` is where it
    /// was.
    ///
    /// # Errors
    ///
    /// As [`Self::show`].
    fn put(
        &mut self,
        token: &Token,
        (along, number): (Fixed, usize),
        stays: bool,
    ) -> Result<(), PdfError> {
        let index = match token.what {
            What::Break | What::Gap | What::New(_) | What::Nothing => return Ok(()),
            What::Made(index) => {
                let made = self.frame.marks.get(index);
                return made.map_or(Ok(()), |&mark| {
                    self.show(token, (token.style, mark), Some((along, number)))
                });
            }
            What::Old(index) => index,
            What::Shaped(index) => {
                let Some(shaped) = self.frame.shaped.get(index) else {
                    return Ok(());
                };
                if shaped.moves.is_none() {
                    return Ok(());
                }
                return self.show(token, (token.style, shaped.mark), Some((along, number)));
            }
        };
        if stays && !token.recolored {
            return Ok(());
        }
        let place = (!stays).then_some((along, number));
        match self.frame.item(index) {
            Some(Item::Character(_)) => self.again(token, token.style, place),
            Some(Item::Space(Some(at))) => self.blank(token, (index, at), place),
            Some(Item::Space(None)) | None => Ok(()),
        }
    }

    /// Puts `row` of `tokens`, the line of the number `number`; `shower` is the turn of the last code before.
    ///
    /// # Errors
    ///
    /// As [`Frame::arranged`] and [`Self::put`].
    fn row(
        &mut self,
        (tokens, row, number): (&[Token], &Row, usize),
        shower: &mut Option<usize>,
    ) -> Result<(), PdfError> {
        let (frame, job) = (self.frame, self.job);
        let operation = job.objects.operation();
        let mut scratch = self.held.hold(0, operation)?;
        let order = frame.arranged(job, &mut scratch, (tokens, row, number))?;
        let count = row.to.saturating_sub(row.from);
        let line = frame.lines.get(number);
        let level = line.is_some_and(|own| own.baseline == frame.baseline(number));
        // Each part, where it goes and whether it stays; then the turn of each, by its place in the line.
        let mut spots: Vec<(usize, Fixed, bool)> = Vec::new();
        scratch.reserve(&mut spots, count, operation)?;
        let mut turns: Vec<Option<usize>> = Vec::new();
        scratch.reserve(&mut turns, count, operation)?;
        turns.resize(count, None);
        let (mut reached, mut wider) = (row.start, row.moved);
        for rank in 0..count {
            job.spend(1)?;
            let Some(place) = placed(&order, rank) else {
                break;
            };
            let at = row.from.saturating_add(place);
            let Some(token) = tokens.get(at) else {
                continue;
            };
            let kept = rank < row.kept;
            let ends = frame.step(token, (kept, false), &mut reached);
            let along = frame.physical(ends.map(|end| end.plus(wider)));
            spots.push((place, along, kept && level && row.moved == NONE));
            if !kept && at < row.text && frame.widens(tokens, at) {
                wider = wider.plus(row.spread);
            }
        }
        // Written from left to right, so that few moves are.
        if frame.is_leftward() {
            spots.reverse();
        }
        let own = tokens.get(row.from..row.to).unwrap_or_default();
        for (place, along, stays) in spots {
            let Some(token) = own.get(place) else {
                continue;
            };
            let turn = self.plan.placed.len();
            self.put(token, (along, number), stays)?;
            if let Some(slot) = turns.get_mut(place) {
                *slot = (self.plan.placed.len() > turn).then_some(turn);
            }
        }
        for (token, turn) in own.iter().zip(turns) {
            job.spend(1)?;
            *shower = turn.or(*shower);
            if frame.follows(token)
                && token.source == Source::Kept
                && let Some(before) = *shower
            {
                let entry = (token.style.glyph, before);
                push(job, self.held, &mut self.plan.joined, entry)?;
            }
        }
        Ok(())
    }

    /// Shows `mark` as `style` is and `token` says, `along` the line of a number; where none is given,
    /// where that is.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) where the page shows no area of the text's space, else as [`push`] and [`Job::spend`].
    fn show(
        &mut self,
        token: &Token,
        (style, mark): (Style, Mark),
        place: Option<(Fixed, usize)>,
    ) -> Result<(), PdfError> {
        self.job.spend(1)?;
        let frame = self.frame;
        let Some((origin, show)) = frame.view.origin(style.glyph) else {
            return Ok(());
        };
        let mut found = origin.place;
        if let Some((along, number)) = place {
            let line = frame.lines.get(style.line);
            let base = line.map_or(NONE, |own| own.baseline);
            let mut down = frame.baseline(number).minus(base);
            if token.factor != WHOLE {
                let own = frame.across(style.glyph).plus(frame.risen(style.glyph));
                down = down.plus(own.minus(base).times(token.factor.ratio().minus(ONE)));
            }
            let right = along.minus(frame.origin(style.glyph));
            let [forward, lower] = frame.axes;
            let vector = Point {
                across: forward.across.times(right).plus(lower.across.times(down)),
                down: forward.down.times(right).plus(lower.down.times(down)),
            };
            let back = match self.inverse {
                Some((known, matrix)) if known == origin.show => matrix,
                Some(_) | None => {
                    let made = show
                        .matrix
                        .inverse()
                        .ok_or_else(|| self.job.unsupported())?;
                    self.inverse = Some((origin.show, made));
                    made
                }
            };
            let shift = back.linear(vector);
            found = Point {
                across: found.across.plus(shift.across),
                down: found.down.plus(shift.down),
            };
        }
        if let What::Shaped(index) = token.what
            && let Some(shaped) = frame.shaped.get(index)
        {
            let size = token.factor.size(show.settings.size);
            found = passed(show, found, shaped.placed(&show.settings, size));
        }
        let placed = Placed {
            factor: token.factor,
            glyph: style.glyph,
            line: place.map_or(style.line, |(_, number)| number),
            mark,
            next: style.glyph.saturating_add(usize::from(!style.ahead)),
            place: found,
            recolored: token.recolored,
            show: origin.show,
            source: token.source,
            space: token.space,
            turn: self.plan.placed.len(),
        };
        push(self.job, self.held, &mut self.plan.placed, placed)
    }
}

/// Lays `tokens`, the text of the paragraph at `index`, out as `request` asks: what moves is put in
/// `plan`, held in `held`, its new characters shaped by `fonts`.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for lines to lay out anew two of which share a baseline, else as [`Placer::show`] and [`Fonts::shape`].
pub(super) fn laid(
    job: &Job<'_>,
    view: &View<'_>,
    (index, mut tokens, request): (usize, Tokens, &Request),
    (fonts, plan, held): (&mut Fonts<'_>, &mut Plan, &mut Held),
) -> Result<(), PdfError> {
    let lines = view.lines(index);
    let shaped = mem::take(&mut tokens.shaped);
    let Some(mut frame) = Frame::new(job, view, (lines, &tokens, shaped), request)? else {
        return Ok(());
    };
    let list = tokens.list.as_slice();
    let mut rows: Vec<Row> = Vec::new();
    // Where all measures as it did, the lines stay.
    let staying = if tokens.anew { &[][..] } else { lines };
    let [base, _] = view.items(index);
    for line in staying {
        let [start, past] = line.items.map(|item| item.saturating_sub(base));
        let row = Row {
            end: NONE,
            from: start,
            kept: past.saturating_sub(start),
            moved: NONE,
            short: false,
            spread: NONE,
            start: NONE,
            text: past,
            to: past,
            whole: true,
        };
        push(job, held, &mut rows, row)?;
    }
    let mut from = if tokens.anew { tokens.lead } else { list.len() };
    if frame.wraps {
        let rest = list.get(from..).unwrap_or_default();
        frame.shape(job, (fonts, held), (rest, true))?;
    }
    while from < list.len() {
        let (row, next) = frame.row(job, (fonts, held), list, (from, rows.len()))?;
        push(job, held, &mut rows, row)?;
        from = next;
    }
    let level = |number: usize| {
        let line = lines.get(number);
        line.is_some_and(|own| own.baseline == frame.baseline(number))
    };
    // Lines beside each other are not laid out one below another.
    let settled = |(number, row): (usize, &Row)| row.whole && level(number) || row.text == row.from;
    if !rows.iter().enumerate().all(settled) && frame.shares(job)? {
        return Err(job.unsupported());
    }
    let mut placer = Placer {
        frame: &frame,
        held,
        inverse: None,
        job,
        plan,
    };
    let leading = list.get(..tokens.lead).unwrap_or_default();
    let first = rows.first();
    let still = first.is_none_or(|row| row.kept > 0 && row.moved == NONE);
    let start = first.map_or_else(|| frame.starts(0), |row| row.start.plus(row.moved));
    let wide = |token: &Token| frame.token(token, false)[0];
    let mut pen = start.minus(leading.iter().map(wide).fold(NONE, Fixed::plus));
    for token in leading {
        job.spend(1)?;
        let begins = pen;
        pen = pen.plus(wide(token));
        let along = frame.physical([begins, pen]);
        placer.put(token, (along, 0), still && token.factor == WHOLE)?;
    }
    let mut shower = None;
    for (number, row) in rows.iter().enumerate() {
        placer.row((list, row, number), &mut shower)?;
    }
    outside(&mut placer, (list, &rows), tokens.lead)
}

/// Takes the blanks between `rows` away but where the text beside them stays; those before the first
/// are `lead` of `tokens`.
///
/// # Errors
///
/// As [`push`] and [`Job::spend`].
fn outside(
    placer: &mut Placer<'_, '_, '_>,
    (tokens, rows): (&[Token], &[Row]),
    lead: usize,
) -> Result<(), PdfError> {
    let frame = placer.frame;
    let lines = frame.lines;
    let settled = |number: usize| {
        let line = lines.get(number)?;
        let row = rows.get(number)?;
        (row.moved == NONE && line.baseline == frame.baseline(number)).then_some(row)
    };
    let mut from = lead;
    for number in 0..=rows.len() {
        let to = rows.get(number).map_or(tokens.len(), |row| row.from);
        for token in tokens.get(from..to).unwrap_or_default() {
            placer.job.spend(1)?;
            let What::Old(index) = token.what else {
                continue;
            };
            let Some(Item::Space(Some(at))) = frame.item(index) else {
                continue;
            };
            let line = line_of(lines, index);
            let joined = lines.get(line).filter(|own| index >= own.items[1]);
            let stays = joined
                .filter(|_line| line.checked_add(1) == Some(number))
                .is_some_and(|own| {
                    if at < own.trailing[1] {
                        settled(line).is_some_and(|row| row.whole)
                    } else {
                        settled(number).is_some_and(|row| row.kept > 0)
                    }
                });
            if !stays {
                if let Some(blank) = frame.view.blank(at) {
                    push(placer.job, placer.held, &mut placer.plan.gone, blank.glyph)?;
                }
            } else if token.recolored {
                placer.blank(token, (index, at), None)?;
            } else {
                // Where it was.
            }
        }
        from = rows.get(number).map_or(to, |row| row.to);
    }
    Ok(())
}
