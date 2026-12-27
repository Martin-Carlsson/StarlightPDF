//! A paragraph's text as an edit leaves it, before it is laid out.

use crate::PdfError;
use crate::render::edit::change::{Change, Insert, Style, line_of};
use crate::render::edit::fonts::{Fonts, Shaped, beside};
use crate::render::edit::plan::Plan;
use crate::render::edit::request::Request;
use crate::render::edit::view::{Mark, View};
use crate::render::fixed::Fixed;
use crate::render::geometry::Point;
use crate::render::grouping::{Item, dot, push};
use crate::render::interpret::Run;
use crate::render::job::Job;
use crate::render::math;
use crate::store::Held;

/// Once.
pub(super) const ONE: Fixed = Fixed::from_i64(1);

/// As it was.
pub(super) const WHOLE: Growth = Growth::By(Fixed::from_i64(1));

/// How much larger text gets.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Growth {
    /// So many times.
    By(Fixed),
    /// From nothing to this font size.
    To(Fixed),
}

impl Growth {
    /// That of what `glyph`, of `size` as displayed, shows where `asked` is wanted.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) where no font size has it.
    fn of(
        job: &Job<'_>,
        view: &View<'_>,
        asked: Option<Fixed>,
        (glyph, size): (usize, Fixed),
    ) -> Result<Self, PdfError> {
        let Some(wanted) = asked.filter(|_wanted| size == Fixed::default()) else {
            return factor(job, asked, size).map(Self::By);
        };
        if wanted == size {
            return Ok(WHOLE);
        }
        let Some((_, show)) = view.origin(glyph) else {
            return Err(job.unsupported());
        };
        let [right, up] = [(1, 0), (0, 1)].map(|(across, down)| {
            let one = Point {
                across: Fixed::from_i64(across),
                down: Fixed::from_i64(down),
            };
            show.matrix.linear(show.text.linear(one))
        });
        let lower = math::unit(right).map(math::turned);
        let unit = lower.map_or(size, |axis| dot(up, axis));
        let grown = wanted.over(unit.max(Fixed::default().minus(unit)));
        grown.map(Self::To).ok_or_else(|| job.unsupported())
    }

    /// How many times larger what has a size gets.
    pub(super) const fn ratio(self) -> Fixed {
        match self {
            Self::By(times) => times,
            Self::To(_) => Fixed::from_i64(1),
        }
    }

    /// What the font size `own` becomes.
    pub(super) fn size(self, own: Fixed) -> Fixed {
        match self {
            Self::By(times) => own.times(times),
            Self::To(size) => size,
        }
    }
}

/// What makes tokens.
pub(super) struct Maker<'making, 'request> {
    /// What changes.
    pub change: &'making Change<'request>,
    /// The fonts of new characters.
    pub fonts: &'making mut Fonts<'request>,
    /// What the edit makes of the content.
    pub plan: Plan,
    /// What is asked for.
    pub request: &'making Request,
    /// What the page shows.
    pub view: &'making View<'making>,
}

impl Maker<'_, '_> {
    /// Adds to `tokens` the characters of `insert`.
    ///
    /// # Errors
    ///
    /// As [`Self::written`].
    fn insert(
        &mut self,
        run: &mut Run<'_, '_>,
        (tokens, insert): (&mut Tokens, &Insert<'_>),
        held: &mut Held,
    ) -> Result<(), PdfError> {
        tokens.anew = true;
        if let Some((origin, _)) = self.view.origin(insert.style.glyph) {
            push(run.job, held, &mut self.plan.changed, origin.show)?;
        }
        let whole = self.request.restyled;
        self.written(
            run,
            tokens,
            (insert.style, &insert.text, whole, Source::Typed),
            held,
        )
    }

    /// The space at `index`, which joined two lines and shows no blank, as one that may come within
    /// a line: that of its neighbor's font, else a gap.
    ///
    /// # Errors
    ///
    /// As [`beside`] and [`Tokens::made`].
    fn joining(
        &self,
        run: &mut Run<'_, '_>,
        tokens: &mut Tokens,
        style: Style,
        held: &mut Held,
    ) -> Result<What, PdfError> {
        let font = self
            .view
            .origin(style.glyph)
            .and_then(|(_, show)| show.settings.font.clone());
        let found = match font {
            Some(own) => beside(run, &own, ' ')?,
            None => None,
        };
        found.map_or(Ok(What::Gap), |mark| tokens.made(run.job, mark, held))
    }

    /// Notes that the glyphs of the item at `index` go, and where `replaced` that the text of what
    /// shows them changes.
    ///
    /// # Errors
    ///
    /// As [`push`] and [`Job::spend`].
    fn remove(
        &mut self,
        job: &Job<'_>,
        (index, replaced): (usize, bool),
        held: &mut Held,
    ) -> Result<(), PdfError> {
        let view = self.view;
        let mut gone = |glyph: usize| {
            job.spend(1)?;
            push(job, held, &mut self.plan.gone, glyph)?;
            match view.origin(glyph) {
                Some((origin, _)) if replaced => {
                    push(job, held, &mut self.plan.changed, origin.show)
                }
                Some(_) | None => Ok(()),
            }
        };
        match view.groups.items.get(index) {
            Some(&Item::Character(member)) => gone(member.glyph),
            Some(&Item::Space(Some(at))) => view.blank(at).map_or(Ok(()), |own| gone(own.glyph)),
            Some(&Item::Space(None)) | None => Ok(()),
        }
    }

    /// The text of the paragraph at `index` as the edit leaves it, held in `held`; what goes is
    /// noted.
    ///
    /// # Errors
    ///
    /// As [`Self::written`].
    pub(super) fn tokens(
        &mut self,
        run: &mut Run<'_, '_>,
        index: usize,
        held: &mut Held,
    ) -> Result<Tokens, PdfError> {
        let job = run.job;
        let (view, change, request) = (self.view, self.change, self.request);
        let lines = view.lines(index);
        let earlier = change
            .inserts
            .partition_point(|insert| insert.paragraph < index);
        let mut coming = change
            .inserts
            .get(earlier..)
            .unwrap_or_default()
            .iter()
            .take_while(|insert| insert.paragraph == index)
            .peekable();
        let mut tokens = Tokens::default();
        let mut next = change
            .elements
            .partition_point(|element| element.paragraph < index);
        // U+000A before the paragraph.
        if change
            .elements
            .get(next)
            .is_some_and(|found| found.item.is_none())
        {
            next = next.saturating_add(1);
        }
        let [first, past] = view.items(index);
        for at in first..past {
            job.spend(1)?;
            while let Some(insert) = coming.next_if(|insert| insert.at == at) {
                self.insert(run, (&mut tokens, insert), held)?;
            }
            let element = change
                .elements
                .get(next)
                .filter(|found| found.item == Some(at));
            let chosen = element.is_some();
            next = next.saturating_add(usize::from(chosen));
            let leads = lines.first().is_some_and(|own| at < own.items[0]);
            let line = line_of(lines, at);
            if element.is_some_and(|found| found.replaced) {
                self.remove(job, (at, true), held)?;
                tokens.anew = true;
                continue;
            }
            let shown = Style::of(view, lines, at);
            let Some(style) = shown.or_else(|| Style::of(view, lines, at.checked_sub(1)?)) else {
                continue;
            };
            let source = if shown.is_some() {
                Source::Kept
            } else {
                Source::Joining
            };
            if leads && tokens.list.len() == tokens.lead {
                tokens.lead = tokens.lead.saturating_add(1);
            }
            let larger = if chosen {
                Growth::of(job, view, request.size, (style.glyph, style.size))?
            } else {
                WHOLE
            };
            if chosen && (request.restyled || larger != WHOLE) {
                tokens.anew = true;
            }
            if chosen && request.restyled {
                self.remove(job, (at, false), held)?;
                let text = view.text(view.groups.items.get(at));
                self.written(run, &mut tokens, (style, text, true, source), held)?;
                continue;
            }
            let space = matches!(view.groups.items.get(at), Some(&Item::Space(_)));
            let joins = lines.get(line).is_some_and(|own| at >= own.items[1]);
            let what = if shown.is_none() && joins {
                self.joining(run, &mut tokens, style, held)?
            } else {
                What::Old(at)
            };
            let token = Token {
                factor: larger,
                recolored: chosen && request.color.is_some(),
                source,
                space,
                style,
                what,
            };
            push(job, held, &mut tokens.list, token)?;
        }
        if let Some(insert) = coming.next() {
            self.insert(run, (&mut tokens, insert), held)?;
        }
        Ok(tokens)
    }

    /// Adds `text` to `tokens` as new characters of `style`, where `whole` in the fonts to draw in
    /// alone, that come from `source`.
    ///
    /// # Errors
    ///
    /// As [`Fonts::mark`], and [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out.
    fn written(
        &mut self,
        run: &mut Run<'_, '_>,
        tokens: &mut Tokens,
        (style, text, whole, source): (Style, &str, bool, Source),
        held: &mut Held,
    ) -> Result<(), PdfError> {
        let sized = (style.glyph, style.size);
        let larger = Growth::of(run.job, self.view, self.request.size, sized)?;
        let own = self
            .view
            .origin(style.glyph)
            .and_then(|(_, show)| show.settings.font.clone())
            .filter(|_font| !whole);
        for character in text.chars() {
            run.job.spend(1)?;
            let what = if character == '\n' {
                What::Break
            } else {
                let mark = self.fonts.mark(run, own.as_deref(), character)?;
                if self.fonts.is_added(&mark) {
                    let index = tokens.shaped.len();
                    let shaped = Shaped::new(character, mark);
                    push(run.job, held, &mut tokens.shaped, shaped)?;
                    What::Shaped(index)
                } else {
                    tokens.made(run.job, mark, held)?
                }
            };
            let token = Token {
                factor: larger,
                recolored: self.request.color.is_some(),
                source,
                space: character == ' ',
                style,
                what,
            };
            push(run.job, held, &mut tokens.list, token)?;
        }
        Ok(())
    }
}

/// Where a character comes from.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Source {
    /// The end of a line, for which it is a space.
    Joining,
    /// The page: it shows the glyph of its style again.
    Kept,
    /// The edit's text.
    Typed,
}

/// A part of a paragraph's text.
#[derive(Clone, Copy)]
pub(super) struct Token {
    /// How much larger it gets.
    pub factor: Growth,
    /// Whether it takes the new color.
    pub recolored: bool,
    /// Where it comes from.
    pub source: Source,
    /// Whether a line may break at it.
    pub space: bool,
    /// The character it looks as.
    pub style: Style,
    /// What it is.
    pub what: What,
}

/// A paragraph's text.
#[derive(Default)]
pub(super) struct Tokens {
    /// Whether one measures anew.
    pub anew: bool,
    /// How many of the first are the spaces before its first line.
    pub lead: usize,
    /// Its parts.
    pub list: Vec<Token>,
    /// Its new codes but those of `shaped`.
    pub marks: Vec<Mark>,
    /// Its new characters in added fonts.
    pub shaped: Vec<Shaped>,
}

impl Tokens {
    /// The new code `mark`, held in `held`.
    ///
    /// # Errors
    ///
    /// As [`push`].
    fn made(&mut self, job: &Job<'_>, mark: Mark, held: &mut Held) -> Result<What, PdfError> {
        let index = self.marks.len();
        push(job, held, &mut self.marks, mark)?;
        Ok(What::Made(index))
    }
}

/// What a token is.
#[derive(Clone, Copy)]
pub(super) enum What {
    /// The end of a line.
    Break,
    /// A space nothing shows.
    Gap,
    /// A new code, by its index.
    Made(usize),
    /// The item it was.
    Old(usize),
    /// A new character in an added font, by its index.
    Shaped(usize),
}

/// How much larger what is of `size` gets where `asked` is wanted.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for what has no size.
pub(super) fn factor(job: &Job<'_>, asked: Option<Fixed>, size: Fixed) -> Result<Fixed, PdfError> {
    let Some(wanted) = asked else {
        return Ok(ONE);
    };
    // What turning and scaling round off is no change.
    let apart = wanted.minus(size).bits().unsigned_abs();
    if apart <= size.bits().unsigned_abs() >> 20_u32 {
        return Ok(ONE);
    }
    wanted.over(size).ok_or_else(|| job.unsupported())
}
