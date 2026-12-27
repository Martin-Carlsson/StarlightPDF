//! How a paragraph's lines lay, and how its text breaks into them.

use crate::PdfError;
use crate::render::edit::change::line_of;
use crate::render::edit::fonts::{Fonts, Shaped};
use crate::render::edit::request::Request;
use crate::render::edit::tokens::{Growth, ONE, Token, WHOLE, What, factor};
use crate::render::edit::view::{Mark, View};
use crate::render::fixed::Fixed;
use crate::render::geometry::Point;
use crate::render::grouping::{Item, LineGroup, dot};
use crate::render::job::Job;
use crate::render::math;
use crate::store::Held;

/// Nothing.
pub(super) const NONE: Fixed = Fixed::from_i64(0);

/// How the lines of a paragraph align.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Align {
    /// Their centers agree.
    Center,
    /// Their ends agree.
    End,
    /// Their starts and ends agree.
    Justify,
    /// Their starts agree.
    Start,
}

/// The frame of a paragraph: distances are along its direction, or across it, downwards.
pub(super) struct Frame<'page> {
    /// How its lines align.
    pub align: Align,
    /// Along and across.
    pub axes: [Point; 2],
    /// The middle of its lines.
    pub center: Fixed,
    /// The width of a space nothing shows.
    pub gap: Fixed,
    /// How much larger its distances across get.
    pub growth: Fixed,
    /// The leftmost edge.
    pub left: Fixed,
    /// Its lines as they were.
    pub lines: &'page [LineGroup],
    /// The new codes of its text but those of `shaped`.
    pub marks: &'page [Mark],
    /// Between baselines past its last.
    pub pitch: Fixed,
    /// The rightmost edge; none where it does not wrap.
    pub right: Option<Fixed>,
    /// The new characters of its text in added fonts.
    pub shaped: Vec<Shaped>,
    /// Its size.
    pub size: Fixed,
    /// What the page shows.
    pub view: &'page View<'page>,
}

impl<'page> Frame<'page> {
    /// How far across `glyph` lies, its rise left out.
    pub(super) fn across(&self, glyph: usize) -> Fixed {
        self.placed(glyph)
            .map_or(NONE, |place| dot(place, self.axes[1]))
    }

    /// How the lines of `edges` align, `slack` being nothing, and the left edge.
    ///
    /// # Errors
    ///
    /// As [`Job::spend`].
    fn aligned(
        job: &Job<'_>,
        edges: &[[Fixed; 2]],
        slack: Fixed,
    ) -> Result<(Align, Fixed), PdfError> {
        job.spend(u64::try_from(edges.len()).unwrap_or(u64::MAX))?;
        let agree = |given: &[[Fixed; 2]], of: fn(&[Fixed; 2]) -> Fixed| {
            let low = given.iter().map(of).min().unwrap_or_default();
            let high = given.iter().map(of).max().unwrap_or_default();
            high.minus(low) <= slack
        };
        let start = |edge: &[Fixed; 2]| edge[0];
        let end = |edge: &[Fixed; 2]| edge[1];
        let middle = |edge: &[Fixed; 2]| halfway(*edge);
        let rest = edges.get(1..).unwrap_or_default();
        let second = rest.first().map_or_else(Fixed::default, start);
        let least = edges.iter().map(start).min().unwrap_or_default();
        let many = edges.len() > 2;
        let begins = agree(if many { rest } else { edges }, start);
        let full = edges
            .get(..edges.len().saturating_sub(1))
            .unwrap_or_default();
        Ok(if begins && many && agree(full, end) {
            (Align::Justify, second)
        } else if begins {
            (Align::Start, second)
        } else if agree(edges, end) {
            (Align::End, least)
        } else if agree(edges, middle) {
            (Align::Center, least)
        } else if many {
            (Align::Start, least)
        } else {
            (Align::Start, second)
        })
    }

    /// How far along `glyph` lies.
    pub(super) fn along(&self, glyph: usize) -> Fixed {
        self.placed(glyph)
            .map_or(NONE, |place| dot(place, self.axes[0]))
    }

    /// The baseline of the line numbered `number`, as laid out.
    pub(super) fn baseline(&self, number: usize) -> Fixed {
        let own = |line: &LineGroup| {
            let first = self.lines.first().map_or(NONE, |found| found.baseline);
            if self.growth == ONE {
                line.baseline
            } else {
                first.plus(line.baseline.minus(first).times(self.growth))
            }
        };
        let last = self.lines.len().saturating_sub(1);
        self.lines.get(number).map_or_else(
            || {
                let more = i64::try_from(number.saturating_sub(last)).unwrap_or(i64::MAX);
                let base = self.lines.last().map_or(NONE, own);
                base.plus(Fixed::from_bits(self.pitch.bits().saturating_mul(more)))
            },
            own,
        )
    }

    /// Where the item at `index` begins.
    fn begins(&self, index: usize) -> Fixed {
        let before = index.checked_sub(1).and_then(|own| self.glyph(own));
        let after = |glyph: usize| self.along(glyph).plus(self.old(glyph, WHOLE, false)[0]);
        match (self.item(index), before) {
            (Some(Item::Character(member)), _) => self.along(member.glyph),
            (Some(Item::Space(Some(at))), None) => {
                let blank = self.view.blank(at);
                blank.map_or(NONE, |member| self.along(member.glyph))
            }
            (Some(Item::Space(_)) | None, found) => found.map_or(NONE, after),
        }
    }

    /// As [`Self::row`], `kept` of its tokens where they were.
    ///
    /// # Errors
    ///
    /// As [`Self::shape`].
    fn broken(
        &mut self,
        job: &Job<'_>,
        (fonts, held): (&mut Fonts<'_>, &Held),
        tokens: &[Token],
        (from, number, kept): (usize, usize, usize),
    ) -> Result<(Row, usize), PdfError> {
        self.cut(job, tokens, from)?;
        let place = (from, number, kept);
        let (mut row, mut next, mut wrapped) = self.filled(job, tokens, place, true)?;
        // Shaped alone, it may hold more words.
        while wrapped && fonts.shapes() {
            let (to, word, more) = ended(job, tokens, next)?;
            let own = tokens.get(..to).unwrap_or_default();
            let line = own.get(from..).unwrap_or_default();
            if !line
                .iter()
                .any(|token| matches!(token.what, What::Shaped(_)))
            {
                break;
            }
            self.shape(job, (&mut *fonts, held), (line, false))?;
            let (longer, _, _) = self.filled(job, own, place, false)?;
            if self
                .most(longer.start)
                .is_some_and(|limit| longer.end > limit)
            {
                break;
            }
            (row, next, wrapped) = (longer, word, more);
        }
        // Or it gives up its last until it fits.
        while fonts.shapes() {
            let own = tokens.get(..row.to).unwrap_or_default();
            let line = own.get(from..).unwrap_or_default();
            self.shape(job, (&mut *fonts, held), (line, false))?;
            (row, _, _) = self.filled(job, own, place, false)?;
            let most = self.most(row.start);
            let Some((to, word)) = most
                .filter(|limit| row.end > *limit)
                .and_then(|_limit| before(tokens, from, row.text))
            else {
                break;
            };
            (row.to, next, wrapped) = (to, word, true);
        }
        self.fit(&mut row, tokens, wrapped);
        Ok((row, next))
    }

    /// Has a glyph that also shows what is before `from` of `tokens`, where a line begins, take no room
    /// there.
    ///
    /// # Errors
    ///
    /// As [`Job::spend`].
    fn cut(&mut self, job: &Job<'_>, tokens: &[Token], from: usize) -> Result<(), PdfError> {
        let last = from.checked_sub(1).and_then(|at| tokens.get(at));
        let Some(What::Shaped(index)) = last.map(|token| token.what) else {
            return Ok(());
        };
        let own = self.shaped.get_mut(index..).unwrap_or_default();
        if own.first().is_none_or(|shaped| shaped.loose.is_some()) {
            return Ok(());
        }
        for shaped in own {
            job.spend(1)?;
            if let Some(loose) = shaped.loose.as_mut() {
                *loose = NONE;
                break;
            }
        }
        Ok(())
    }

    /// The line of `tokens` that begins at `from`, not aligned, `kept` of them where they were, where
    /// the next does and whether it ends for want of room, which it does only where `loose`: as
    /// [`Shaped::loose`] says.
    ///
    /// # Errors
    ///
    /// As [`Job::spend`].
    fn filled(
        &self,
        job: &Job<'_>,
        tokens: &[Token],
        (from, number, kept): (usize, usize, usize),
        loose: bool,
    ) -> Result<(Row, usize, bool), PdfError> {
        let rest = tokens.get(from..).unwrap_or_default();
        let start = match rest.first().map(|token| token.what) {
            Some(What::Old(index)) if kept > 0 => self.begins(index),
            _ => self.starts(number),
        };
        let most = self.most(start).filter(|_most| loose);
        let mut pen = start;
        // The last place to break and the word after it.
        let mut cut: Option<(usize, Fixed, usize)> = None;
        let mut row = Row {
            end: start,
            from,
            kept,
            moved: NONE,
            short: false,
            spread: NONE,
            start,
            text: from,
            to: tokens.len(),
            whole: false,
        };
        let mut next = tokens.len();
        let mut wrapped = false;
        for (offset, token) in rest.iter().enumerate() {
            job.spend(1)?;
            let at = from.saturating_add(offset);
            let after = at.saturating_add(1);
            if matches!(token.what, What::Break) {
                (row.to, next) = (at, after);
                break;
            }
            let [_, reached] = self.step(token, (offset < kept, loose), &mut pen);
            if token.space {
                if row.text > from {
                    cut = Some((row.text, row.end, after));
                }
                continue;
            }
            if let Some((last, short, word)) = cut
                && most.is_some_and(|limit| reached > limit)
            {
                (row.text, row.end, row.to, next) = (last, short, last, word);
                wrapped = true;
                break;
            }
            (row.text, row.end) = (after, reached);
        }
        let count = row.text.saturating_sub(from);
        let own = self
            .lines
            .get(number)
            .map_or(0, |line| line.items[1].saturating_sub(line.items[0]));
        row.whole = own > 0 && kept >= own && count == own;
        Ok((row, next, wrapped))
    }

    /// Aligns `row` of `tokens`, which ends for want of room where `wrapped`.
    fn fit(&self, row: &mut Row, tokens: &[Token], wrapped: bool) {
        let Some(right) = self.right else {
            return;
        };
        let (start, end) = (row.start, row.end);
        let width = end.minus(start);
        let fits = width <= right.minus(self.left);
        match self.align {
            Align::Center | Align::End if row.whole => {}
            Align::Center if fits => {
                let half = Fixed::from_bits(width.bits() >> 1_u32);
                row.moved = self.center.minus(half).minus(start);
            }
            Align::End if fits => row.moved = right.minus(end),
            Align::Center | Align::End => row.moved = self.left.minus(start),
            Align::Justify if wrapped && end < right => {
                let count = |first: usize| {
                    let spaces = (first..row.text).filter(|at| self.widens(tokens, *at));
                    spaces.count()
                };
                let each = i64::try_from(count(row.from.saturating_add(row.kept)))
                    .ok()
                    .and_then(|found| right.minus(end).bits().checked_div(found));
                row.short =
                    each.is_none() && count(row.from) > 0 && right.minus(end) > self.slack();
                row.spread = Fixed::from_bits(each.unwrap_or_default());
            }
            Align::Justify | Align::Start => {}
        }
    }

    /// The glyph of the item at `index`, where it is no space.
    fn glyph(&self, index: usize) -> Option<usize> {
        match self.item(index)? {
            Item::Character(member) => Some(member.glyph),
            Item::Space(_) => None,
        }
    }

    /// Whether the space at `index` is after its line.
    fn is_after(&self, index: usize) -> bool {
        let line = self.lines.get(line_of(self.lines, index));
        line.is_some_and(|own| index >= own.items[1])
    }

    /// The item at `index`.
    pub(super) fn item(&self, index: usize) -> Option<Item> {
        self.view.groups.items.get(index).copied()
    }

    /// How many of `tokens` are, in order, those of the line numbered `number` and the blanks after
    /// it, as they were.
    fn kept(&self, tokens: &[Token], number: usize) -> usize {
        let [first, past] = self.lines.get(number).map_or([0, 0], |line| {
            let [start, end] = line.trailing;
            let blanks = end.saturating_sub(start);
            [line.items[0], line.items[1].saturating_add(blanks)]
        });
        tokens
            .iter()
            .zip(first..past)
            .take_while(|&(token, index)| {
                token.factor == WHOLE && matches!(token.what, What::Old(own) if own == index)
            })
            .count()
    }

    /// How far `mark`, shown as `style` is but `larger` times its size, goes on: with the spacing its
    /// state adds, without `Tw` where `plain`, and without any.
    fn measured(&self, mark: &Mark, (glyph, larger): (usize, Growth), plain: bool) -> [Fixed; 2] {
        let Some((_, show)) = self.view.origin(glyph) else {
            return [NONE; 2];
        };
        let settings = &show.settings;
        let size = larger.size(settings.size);
        let spacing = if plain {
            settings.character
        } else {
            mark.spacing(settings)
        };
        [spacing, NONE].map(|extra| {
            let moved = mark.moves(settings, size, extra);
            let user = show.text.linear(moved);
            dot(show.matrix.linear(user), self.axes[0])
        })
    }

    /// Where a line that starts at `start` ends at most; none where it does not wrap.
    fn most(&self, start: Fixed) -> Option<Fixed> {
        let right = self.right?;
        let edge = match self.align {
            Align::Center | Align::End => start.plus(right.minus(self.left)),
            Align::Justify | Align::Start => right,
        };
        // What rounding adds is no overflow.
        Some(edge.plus(Fixed::from_bits(self.size.bits() >> 10_u32)))
    }

    /// The frame of `lines`, whose text gets the codes `marks` and the characters `shaped`, its distances across scaled as `request` asks.
    ///
    /// # Errors
    ///
    /// As [`Job::spend`].
    pub(super) fn new(
        job: &Job<'_>,
        view: &'page View<'page>,
        (lines, (marks, shaped)): (&'page [LineGroup], (&'page [Mark], Vec<Shaped>)),
        request: &Request,
    ) -> Result<Option<Self>, PdfError> {
        let Some(first) = lines.first() else {
            return Ok(None);
        };
        // Text without a size keeps its distances.
        let (growth, size) = match request.size {
            Some(wanted) if first.size == NONE => (ONE, wanted),
            asked => (factor(job, asked, first.size)?, first.size),
        };
        let across = math::turned(first.direction);
        let mut frame = Self {
            align: Align::Start,
            axes: [first.direction, across],
            center: NONE,
            gap: NONE,
            growth,
            left: NONE,
            lines,
            marks,
            pitch: NONE,
            right: None,
            shaped,
            size: first.size,
            view,
        };
        let edges: Vec<[Fixed; 2]> = lines.iter().map(|line| frame.reach(line)).collect();
        let (align, left) = Self::aligned(job, &edges, frame.slack())?;
        (frame.align, frame.left) = (align, left);
        frame.center = edges.first().map_or(NONE, |edge| halfway(*edge));
        frame.pitch = if let Some(second) = lines.get(1) {
            frame.right = edges.iter().map(|edge| edge[1]).max();
            second.baseline.minus(first.baseline).times(growth)
        } else {
            frame.left = edges.first().map_or(NONE, |edge| edge[0]);
            let grown = size.times(growth);
            grown.plus(Fixed::from_bits(
                grown.bits().checked_div(5).unwrap_or_default(),
            ))
        };
        let mut narrowest = None;
        for line in lines {
            for index in line.items[0]..line.items[1] {
                job.spend(1)?;
                if matches!(frame.item(index), Some(Item::Space(_))) {
                    let wide = frame.wide(index);
                    narrowest = Some(narrowest.map_or(wide, |least: Fixed| least.min(wide)));
                }
            }
        }
        // Wider than what still reads as one word.
        let least = Fixed::from_bits(
            size.bits()
                .saturating_mul(3)
                .checked_div(10)
                .unwrap_or_default(),
        );
        frame.gap = narrowest.map_or(least, |found| found.max(least));
        Ok(Some(frame))
    }

    /// As [`Self::measured`], of `glyph` itself.
    pub(super) fn old(&self, glyph: usize, larger: Growth, plain: bool) -> [Fixed; 2] {
        self.view.mark(glyph).map_or([NONE; 2], |mark| {
            self.measured(&mark, (glyph, larger), plain)
        })
    }

    /// Where `glyph` is displayed, its rise left out.
    fn placed(&self, glyph: usize) -> Option<Point> {
        let (origin, show) = self.view.origin(glyph)?;
        Some(show.matrix.apply(origin.place))
    }

    /// Where `line` starts and ends.
    fn reach(&self, line: &LineGroup) -> [Fixed; 2] {
        let [first, past] = line.items;
        let edge = |index: usize| self.glyph(index);
        let start = edge(first).map_or(NONE, |glyph| self.along(glyph));
        let end = past.checked_sub(1).and_then(edge).map_or(start, |glyph| {
            self.along(glyph).plus(self.old(glyph, WHOLE, false)[1])
        });
        [start, end]
    }

    /// How far `glyph` rises above where it is placed.
    pub(super) fn risen(&self, glyph: usize) -> Fixed {
        self.view.origin(glyph).map_or(NONE, |(_, show)| {
            let up = Point {
                across: NONE,
                down: show.settings.rise,
            };
            dot(show.matrix.linear(show.text.linear(up)), self.axes[1])
        })
    }

    /// The line numbered `number` of `tokens` that begins at `from`, and where the next does.
    ///
    /// # Errors
    ///
    /// As [`Self::shape`].
    pub(super) fn row(
        &mut self,
        job: &Job<'_>,
        (fonts, held): (&mut Fonts<'_>, &Held),
        tokens: &[Token],
        (from, number): (usize, usize),
    ) -> Result<(Row, usize), PdfError> {
        let rest = tokens.get(from..).unwrap_or_default();
        let kept = self.kept(rest, number);
        let made = self.broken(job, (&mut *fonts, held), tokens, (from, number, kept))?;
        // Where it would lose its alignment, it moves as one.
        let anew = match self.align {
            Align::Center | Align::End => !made.0.whole,
            // But the last, the lines there were end at the edge.
            Align::Justify => {
                made.0.short && !(made.0.whole && number.saturating_add(1) < self.lines.len())
            }
            Align::Start => false,
        };
        if kept == 0 || !anew {
            return Ok(made);
        }
        self.broken(job, (fonts, held), tokens, (from, number, 0))
    }

    /// Shapes the new characters of `tokens` by `fonts`, each stretch of one look alone, `loose` as
    /// [`Fonts::shape`] says.
    ///
    /// # Errors
    ///
    /// As [`Fonts::shape`].
    pub(super) fn shape(
        &mut self,
        job: &Job<'_>,
        (fonts, held): (&mut Fonts<'_>, &Held),
        (tokens, loose): (&[Token], bool),
    ) -> Result<(), PdfError> {
        if !fonts.shapes() {
            return Ok(());
        }
        job.spend(u64::try_from(tokens.len()).unwrap_or(u64::MAX))?;
        let view = self.view;
        for stretch in tokens.chunk_by(|one, next| alike(view, one, next)) {
            let Some(What::Shaped(first)) = stretch.first().map(|token| token.what) else {
                continue;
            };
            let past = first.saturating_add(stretch.len());
            let own = self.shaped.get_mut(first..past).unwrap_or_default();
            fonts.shape(job, (own, loose), held)?;
        }
        Ok(())
    }

    /// Whether two of its lines share a baseline.
    ///
    /// # Errors
    ///
    /// As [`Job::spend`].
    pub(super) fn shares(&self, job: &Job<'_>) -> Result<bool, PdfError> {
        job.spend(u64::try_from(self.lines.len()).unwrap_or(u64::MAX))?;
        let mut pairs = self.lines.iter().zip(self.lines.iter().skip(1));
        Ok(pairs.any(|(one, next)| next.baseline.minus(one.baseline) <= self.slack()))
    }

    /// How far apart edges that agree may be.
    fn slack(&self) -> Fixed {
        Fixed::from_bits(self.size.bits().checked_div(20).unwrap_or_default())
    }

    /// Where the line numbered `number` starts, laid out anew.
    pub(super) fn starts(&self, number: usize) -> Fixed {
        self.lines
            .first()
            .filter(|_line| number == 0)
            .map_or(self.left, |line| self.reach(line)[0])
    }

    /// Where the token at `index` begins and its glyphs end, `pen` being past the one before, then
    /// past it; one `kept` is where it was, `loose` is as [`Self::token`] has it.
    pub(super) fn step(
        &self,
        token: &Token,
        (kept, loose): (bool, bool),
        pen: &mut Fixed,
    ) -> [Fixed; 2] {
        let old = match token.what {
            What::Old(index) if kept => Some(index),
            What::Break | What::Gap | What::Made(_) | What::Old(_) | What::Shaped(_) => None,
        };
        let begins = old.map_or(*pen, |index| self.begins(index));
        let [wide, bare] = match old {
            Some(index) if token.space && !self.is_after(index) => [self.wide(index); 2],
            Some(_) | None => self.token(token, loose),
        };
        *pen = begins.plus(wide);
        [begins, begins.plus(bare)]
    }

    /// How far `token` goes on, laid out anew, and how far without the spacing after it; where
    /// `loose`, as [`Shaped::loose`] says.
    pub(super) fn token(&self, token: &Token, loose: bool) -> [Fixed; 2] {
        // Justified, a space is as wide as its line needs.
        let plain = token.space && self.align == Align::Justify;
        let gap = self.gap.times(token.factor.ratio());
        let index = match token.what {
            What::Break => return [NONE; 2],
            What::Gap => return [gap; 2],
            What::Made(index) => {
                return self.marks.get(index).map_or([NONE; 2], |mark| {
                    self.measured(mark, (token.style.glyph, token.factor), plain)
                });
            }
            What::Old(index) => index,
            What::Shaped(index) => {
                let moved = self.shaped.get(index).and_then(|shaped| {
                    let advance = if loose { shaped.loose } else { shaped.moves }?;
                    Some(Mark {
                        advance,
                        ..shaped.mark
                    })
                });
                return moved.map_or([NONE; 2], |mark| {
                    self.measured(&mark, (token.style.glyph, token.factor), plain)
                });
            }
        };
        match self.item(index) {
            Some(Item::Character(member)) => {
                return self.old(member.glyph, token.factor, false);
            }
            Some(Item::Space(Some(at))) => {
                let blank = self.view.blank(at);
                let wide = blank.map(|member| self.old(member.glyph, token.factor, plain)[0]);
                return [wide.unwrap_or_default(); 2];
            }
            Some(Item::Space(None)) => {}
            None => return [NONE; 2],
        }
        [if self.is_after(index) || plain {
            gap
        } else {
            self.wide(index).times(token.factor.ratio())
        }; 2]
    }

    /// The width of the space at `index`, within a line.
    fn wide(&self, index: usize) -> Fixed {
        self.begins(index.saturating_add(1))
            .minus(self.begins(index))
    }

    /// Whether the token at `at` of `tokens` is a space of its own, not joined to what is beside it.
    pub(super) fn widens(&self, tokens: &[Token], at: usize) -> bool {
        let token = |index: usize| tokens.get(index);
        let joined = |index: usize| {
            let Some(What::Shaped(own)) = token(index).map(|found| found.what) else {
                return false;
            };
            self.shaped
                .get(own)
                .is_some_and(|shaped| shaped.moves.is_none())
        };
        token(at).is_some_and(|own| own.space) && !joined(at) && !joined(at.saturating_add(1))
    }
}

/// Where a line of tokens lies.
#[derive(Clone, Copy)]
pub(super) struct Row {
    /// Where its text ends, before it moves.
    pub end: Fixed,
    /// Its first token.
    pub from: usize,
    /// How many of its first tokens are those the line of its number began with, at their places.
    pub kept: usize,
    /// How far it moves along.
    pub moved: Fixed,
    /// Justified, it ends before the right edge, with a space among `kept` alone.
    pub short: bool,
    /// How much wider each of its spaces past `kept` gets.
    pub spread: Fixed,
    /// Where it starts, before it moves.
    pub start: Fixed,
    /// Past its last token that is no space.
    pub text: usize,
    /// Past its last token.
    pub to: usize,
    /// It is the line of its number, all of it.
    pub whole: bool,
}

/// Whether `one` and `next` are new characters in added fonts that look the same, so that one glyph
/// may show both.
fn alike(view: &View<'_>, one: &Token, next: &Token) -> bool {
    let look = |token: &Token| {
        let (_, show) = view.origin(token.style.glyph)?;
        let settings = &show.settings;
        let shape = [show.matrix, show.text].map(|matrix| {
            let [aa, bb, cc, dd, _, _] = matrix.terms;
            [aa, bb, cc, dd]
        });
        let spacing = [settings.character, settings.rise, settings.scale];
        let size = token.factor.size(settings.size);
        Some((shape, spacing, size, settings.mode))
    };
    matches!((one.what, next.what), (What::Shaped(_), What::Shaped(_)))
        && (one.style.glyph == next.style.glyph || look(one) == look(next))
}

/// Where the line of `tokens` from `from` to `text` ends without its last word, and that begins; none
/// where it has one word.
fn before(tokens: &[Token], from: usize, text: usize) -> Option<(usize, usize)> {
    let line = tokens.get(from..text)?;
    let space = line.iter().rposition(|token| token.space)?;
    let last = line.get(..space)?.iter().rposition(|token| !token.space)?;
    let past = |at: usize| from.saturating_add(at).saturating_add(1);
    Some((past(last), past(space)))
}

/// Where a line of `tokens` ends that takes the word at `word`, where the next begins and whether a
/// word does.
///
/// # Errors
///
/// As [`Job::spend`].
fn ended(job: &Job<'_>, tokens: &[Token], word: usize) -> Result<(usize, usize, bool), PdfError> {
    let mut past = word;
    for (at, token) in tokens.iter().enumerate().skip(word) {
        job.spend(1)?;
        if matches!(token.what, What::Break) {
            return Ok((at, at.saturating_add(1), false));
        }
        if token.space {
            continue;
        }
        if at > past {
            return Ok((past, at, true));
        }
        past = at.saturating_add(1);
    }
    Ok((tokens.len(), tokens.len(), false))
}

/// The middle of `edge`.
const fn halfway([start, end]: [Fixed; 2]) -> Fixed {
    Fixed::from_bits(start.bits().midpoint(end.bits()))
}
