//! Lays a paragraph's text out in the frame its lines had.

use crate::PdfError;
use crate::render::edit::change::{Style, is_below, line_of};
use crate::render::edit::fonts::Fonts;
use crate::render::edit::frame::{Frame, NONE, Row};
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

    /// Puts `token` `along` the line of the number `number`; one that `stays` is where it was.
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
            What::Break | What::Gap => return Ok(()),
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
                if shaped.moves.is_some() {
                    return self.show(token, (token.style, shaped.mark), Some((along, number)));
                }
                return match self.plan.placed.last() {
                    Some(before) if token.source == Source::Kept => {
                        let entry = (token.style.glyph, before.turn);
                        push(self.job, self.held, &mut self.plan.joined, entry)
                    }
                    Some(_) | None => Ok(()),
                };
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
            let right = along.minus(frame.along(style.glyph));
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
    (index, tokens, request): (usize, Tokens, &Request),
    (fonts, plan, held): (&mut Fonts<'_>, &mut Plan, &mut Held),
) -> Result<(), PdfError> {
    let lines = view.lines(index);
    let new = (&*tokens.marks, tokens.shaped);
    let Some(mut frame) = Frame::new(job, view, (lines, new), request)? else {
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
    if frame.right.is_some() {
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
        placer.put(token, (pen, 0), still && token.factor == WHOLE)?;
        pen = pen.plus(wide(token));
    }
    for (number, row) in rows.iter().enumerate() {
        let (mut reached, mut wider) = (row.start, row.moved);
        for at in row.from..row.to {
            job.spend(1)?;
            let Some(token) = list.get(at) else {
                continue;
            };
            let kept = at.saturating_sub(row.from) < row.kept;
            let [begins, _] = frame.step(token, (kept, false), &mut reached);
            let stays = kept && level(number) && row.moved == NONE;
            placer.put(token, (begins.plus(wider), number), stays)?;
            if !kept && at < row.text && frame.widens(list, at) {
                wider = wider.plus(row.spread);
            }
        }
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
