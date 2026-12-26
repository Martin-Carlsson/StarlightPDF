//! A paragraph's text as an edit leaves it, before it is laid out.

use crate::PdfError;
use crate::render::edit::change::{Change, Style, line_of};
use crate::render::edit::fonts::{Fonts, beside};
use crate::render::edit::plan::Plan;
use crate::render::edit::request::Request;
use crate::render::edit::view::{Mark, View};
use crate::render::fixed::Fixed;
use crate::render::grouping::{Item, push};
use crate::render::interpret::Run;
use crate::render::job::Job;
use crate::store::Held;

/// As it was.
pub(super) const WHOLE: Fixed = Fixed::from_i64(1);

/// What makes tokens.
pub(super) struct Maker<'making, 'text> {
    /// What changes.
    pub change: &'making Change<'text>,
    /// The fonts of new characters.
    pub fonts: Fonts<'making>,
    /// What the edit makes of the content.
    pub plan: Plan,
    /// What is asked for.
    pub request: &'making Request,
    /// What the page shows.
    pub view: &'making View<'making>,
}

impl Maker<'_, '_> {
    /// Adds to `tokens` the characters that come in.
    ///
    /// # Errors
    ///
    /// As [`Self::written`].
    fn insert(
        &mut self,
        run: &mut Run<'_, '_>,
        tokens: &mut Tokens,
        held: &mut Held,
    ) -> Result<(), PdfError> {
        let Some(insert) = self.change.insert.as_ref() else {
            return Ok(());
        };
        let _line: &mut usize = tokens.first.get_or_insert(insert.line);
        if let Some((origin, _)) = self.view.origin(insert.style.glyph) {
            push(run.job, held, &mut self.plan.changed, origin.show)?;
        }
        let whole = self.request.restyled;
        self.written(run, tokens, (insert.style, insert.text, whole), held)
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
            Some(&Item::Space(range)) => view.blanks(range).try_for_each(gone),
            None => Ok(()),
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
        let coming = change
            .insert
            .as_ref()
            .filter(|insert| insert.paragraph == index)
            .map(|insert| insert.at);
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
            if coming == Some(at) {
                self.insert(run, &mut tokens, held)?;
            }
            let chosen = change
                .elements
                .get(next)
                .is_some_and(|found| found.item == Some(at));
            let replaced = chosen && change.replaced.contains(&next);
            next = next.saturating_add(usize::from(chosen));
            let line = line_of(lines, at);
            if replaced {
                self.remove(job, (at, true), held)?;
                let _line: &mut usize = tokens.first.get_or_insert(line);
                continue;
            }
            let shown = Style::of(view, lines, at);
            let Some(style) = shown.or_else(|| Style::of(view, lines, at.checked_sub(1)?)) else {
                continue;
            };
            let larger = if chosen {
                factor(job, request.size, style.size)?
            } else {
                WHOLE
            };
            if chosen && (request.restyled || larger != WHOLE) {
                let _line: &mut usize = tokens.first.get_or_insert(line);
            }
            if chosen && request.restyled {
                self.remove(job, (at, false), held)?;
                let text = view.text(view.groups.items.get(at));
                self.written(run, &mut tokens, (style, text, true), held)?;
                continue;
            }
            let space = matches!(view.groups.items.get(at), Some(&Item::Space(_)));
            let joins = lines.get(line).is_some_and(|own| at >= own.items[1]);
            let what = if shown.is_none() && joins && tokens.first.is_some() {
                self.joining(run, &mut tokens, style, held)?
            } else {
                What::Old(at)
            };
            let token = Token {
                factor: larger,
                recolored: chosen && request.color.is_some(),
                space,
                style,
                what,
            };
            push(job, held, &mut tokens.list, token)?;
        }
        if coming == Some(past) {
            self.insert(run, &mut tokens, held)?;
        }
        Ok(tokens)
    }

    /// Adds `text` to `tokens` as new characters of `style`, where `whole` in the fonts to draw in
    /// alone.
    ///
    /// # Errors
    ///
    /// As [`Fonts::mark`], and [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out.
    fn written(
        &mut self,
        run: &mut Run<'_, '_>,
        tokens: &mut Tokens,
        (style, text, whole): (Style, &str, bool),
        held: &mut Held,
    ) -> Result<(), PdfError> {
        let larger = factor(run.job, self.request.size, style.size)?;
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
                tokens.made(run.job, mark, held)?
            };
            let token = Token {
                factor: larger,
                recolored: self.request.color.is_some(),
                space: character == ' ',
                style,
                what,
            };
            push(run.job, held, &mut tokens.list, token)?;
        }
        Ok(())
    }
}

/// A part of a paragraph's text.
#[derive(Clone, Copy)]
pub(super) struct Token {
    /// How much larger it gets.
    pub factor: Fixed,
    /// Whether it takes the new color.
    pub recolored: bool,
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
    /// The line that held the first token whose measure is new; none where none is.
    pub first: Option<usize>,
    /// Its parts.
    pub list: Vec<Token>,
    /// Its new codes.
    pub marks: Vec<Mark>,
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
}

/// How much larger a character of `size` gets where `asked` is wanted.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for one without a size.
pub(super) fn factor(job: &Job<'_>, asked: Option<Fixed>, size: Fixed) -> Result<Fixed, PdfError> {
    let Some(wanted) = asked else {
        return Ok(WHOLE);
    };
    // What turning and scaling round off is no change.
    let apart = wanted.minus(size).bits().unsigned_abs();
    if apart <= size.bits().unsigned_abs() >> 20_u32 {
        return Ok(WHOLE);
    }
    wanted.over(size).ok_or_else(|| job.unsupported())
}
