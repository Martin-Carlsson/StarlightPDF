//! Lays a paragraph's text out in the frame its lines had.

use crate::PdfError;
use crate::render::edit::change::{Style, is_below, line_of};
use crate::render::edit::frame::{Align, Frame, NONE, Row};
use crate::render::edit::plan::{Placed, Plan};
use crate::render::edit::request::Request;
use crate::render::edit::tokens::{ONE, Token, Tokens, WHOLE, What};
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

    /// Shows the blanks `range` of the space at `index` again, as `token` says, at `place`; where
    /// none, where they were.
    ///
    /// # Errors
    ///
    /// As [`Self::show`].
    fn blanks(
        &mut self,
        token: &Token,
        (index, [first, past]): (usize, [usize; 2]),
        place: Option<(Fixed, usize)>,
    ) -> Result<(), PdfError> {
        let frame = self.frame;
        let line = line_of(frame.lines, index);
        let plain = frame.align == Align::Justify;
        let mut next = place;
        for at in first..past {
            let Some(blank) = frame.view.groups.blanks.get(at) else {
                continue;
            };
            let below = is_below(frame.lines, line, (index, at));
            let style = Style {
                ahead: false,
                glyph: blank.glyph,
                line: line.saturating_add(usize::from(below)),
                size: blank.size,
            };
            self.again(token, style, next)?;
            let wide = frame.old(blank.glyph, token.factor, plain)[0];
            next = next.map(|(along, number)| (along.plus(wide), number));
        }
        Ok(())
    }

    /// Takes the glyphs of the blanks `range` away.
    ///
    /// # Errors
    ///
    /// As [`push`] and [`Job::spend`].
    fn drop(&mut self, range: [usize; 2]) -> Result<(), PdfError> {
        for glyph in self.frame.view.blanks(range) {
            self.job.spend(1)?;
            push(self.job, self.held, &mut self.plan.gone, glyph)?;
        }
        Ok(())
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
        };
        if stays && !token.recolored {
            return Ok(());
        }
        let place = (!stays).then_some(number);
        let range = match self.frame.item(index) {
            Some(Item::Character(_)) => {
                return self.again(token, token.style, place.map(|line| (along, line)));
            }
            Some(Item::Space(range)) => range,
            None => return Ok(()),
        };
        self.blanks(token, (index, range), place.map(|line| (along, line)))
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
        let placed = Placed {
            factor: token.factor,
            mark,
            next: style.glyph.saturating_add(usize::from(!style.ahead)),
            place: found,
            recolored: token.recolored,
            show: origin.show,
            turn: self.plan.placed.len(),
        };
        push(self.job, self.held, &mut self.plan.placed, placed)
    }
}

/// Lays `tokens`, the text of the paragraph at `index`, out as `request` asks: what moves is put in
/// `plan`, held in `held`.
///
/// # Errors
///
/// As [`Placer::show`].
pub(super) fn laid(
    job: &Job<'_>,
    view: &View<'_>,
    (index, tokens, request): (usize, &Tokens, &Request),
    (plan, held): (&mut Plan, &mut Held),
) -> Result<(), PdfError> {
    let lines = view.lines(index);
    let Some(frame) = Frame::new(job, view, (lines, &tokens.marks), request)? else {
        return Ok(());
    };
    let list = tokens.list.as_slice();
    let mut rows: Vec<Row> = Vec::new();
    // Where all measures as it did, the lines stay.
    let staying = if tokens.anew { &[][..] } else { lines };
    let base = lines.first().map_or(0, |line| line.items[0]);
    let lead = usize::from(tokens.lead);
    let mut from = lead;
    for line in staying {
        let [start, past] = line
            .items
            .map(|item| item.saturating_sub(base).saturating_add(lead));
        let row = Row {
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
        from = past.saturating_add(1);
    }
    while from < list.len() {
        let (row, next) = frame.row(job, list, (from, rows.len()))?;
        push(job, held, &mut rows, row)?;
        from = next;
    }
    let mut placer = Placer {
        frame: &frame,
        held,
        inverse: None,
        job,
        plan,
    };
    if let Some(token) = list.first().filter(|_token| tokens.lead) {
        let first = rows.first();
        let stays = first.is_none_or(|row| row.kept > 0 && row.moved == NONE);
        let start = first.map_or_else(|| frame.starts(0), |row| row.start.plus(row.moved));
        let [wide, _] = frame.token(token);
        let place = (start.minus(wide), 0);
        placer.put(token, place, stays && token.factor == WHOLE)?;
    }
    for (number, row) in rows.iter().enumerate() {
        let level = lines
            .get(number)
            .is_some_and(|line| line.baseline == frame.baseline(number));
        let (mut pen, mut wider) = (row.start, row.moved);
        for at in row.from..row.to {
            job.spend(1)?;
            let Some(token) = list.get(at) else {
                continue;
            };
            let kept = at.saturating_sub(row.from) < row.kept;
            let [begins, _] = frame.step(token, kept, &mut pen);
            let same = kept || (row.whole && token.factor == WHOLE && frame.trails(token, number));
            let stays = same && level && row.moved == NONE;
            placer.put(token, (begins.plus(wider), number), stays)?;
            if token.space && !kept && at < row.text {
                wider = wider.plus(row.spread);
            }
        }
    }
    outside(&mut placer, (list, &rows), tokens.lead)
}

/// Takes the blanks at the ends of lines away but where the text beside them stays, or the first of
/// `tokens` is a `lead`.
///
/// # Errors
///
/// As [`Placer::drop`].
fn outside(
    placer: &mut Placer<'_, '_, '_>,
    (tokens, rows): (&[Token], &[Row]),
    lead: bool,
) -> Result<(), PdfError> {
    let frame = placer.frame;
    let lines = frame.lines;
    let settled = |number: usize| {
        let line = lines.get(number)?;
        let row = rows.get(number)?;
        (row.moved == NONE && line.baseline == frame.baseline(number)).then_some(row)
    };
    let mut from = usize::from(lead);
    for number in 0..=rows.len() {
        let to = rows.get(number).map_or(tokens.len(), |row| row.from);
        for token in tokens.get(from..to).unwrap_or_default() {
            placer.job.spend(1)?;
            let What::Old(index) = token.what else {
                continue;
            };
            let Some(Item::Space([first, past])) = frame.item(index) else {
                continue;
            };
            let line = line_of(lines, index);
            let joined = lines.get(line).filter(|own| index >= own.items[1]);
            let Some(own) = joined.filter(|_line| line.checked_add(1) == Some(number)) else {
                placer.drop([first, past])?;
                continue;
            };
            let middle = own.trailing[1];
            let above = settled(line).is_some_and(|row| row.whole);
            let below = settled(number).is_some_and(|row| row.kept > 0);
            for (range, stays) in [([first, middle], above), ([middle, past], below)] {
                if !stays {
                    placer.drop(range)?;
                } else if token.recolored {
                    placer.blanks(token, (index, range), None)?;
                } else {
                    // Where it was.
                }
            }
        }
        from = rows.get(number).map_or(to, |row| row.to);
    }
    let last = lines.len().saturating_sub(1);
    if let Some(line) = lines.last()
        && settled(last).is_none_or(|row| !row.whole)
    {
        placer.drop(line.trailing)?;
    }
    if let Some(line) = lines.first()
        && rows.is_empty()
        && !lead
    {
        placer.drop(line.leading)?;
    }
    Ok(())
}
