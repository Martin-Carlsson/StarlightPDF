//! A paragraph's text as an edit leaves it, before it is laid out.

use alloc::rc::Rc;
use core::mem;

use crate::PdfError;
use crate::font_program::script;
use crate::page::bidi::{Paragraph, mirror};
use crate::page::text::{hidden, only};
use crate::render::bidi::{self, Class};
use crate::render::data::wide;
use crate::render::edit::arabic::{self, Joined, LETTERS};
use crate::render::edit::change::{Change, Insert, Style, line_of};
use crate::render::edit::fonts::{Fonts, Shaped, beside};
use crate::render::edit::plan::Plan;
use crate::render::edit::request::{Request, is_backward};
use crate::render::edit::shown::{Shown, head};
use crate::render::edit::view::{Mark, View};
use crate::render::fixed::Fixed;
use crate::render::geometry::Point;
use crate::render::grouping::{Item, dot, push};
use crate::render::interpret::Run;
use crate::render::job::Job;
use crate::render::math;
use crate::render::text::font::Font;
use crate::store::Held;

/// Once.
pub(super) const ONE: Fixed = Fixed::from_i64(1);

/// As it was.
pub(super) const WHOLE: Growth = Growth::By(Fixed::from_i64(1));

/// What becomes of a part of a word written with presentation forms.
#[derive(Clone, Copy)]
enum Fate {
    /// This code shows it.
    Coded(Mark),
    /// The code before shows it too.
    Joined,
    /// It stays as it is.
    Stays,
}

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
    /// Gives each new character of `tokens` its code.
    ///
    /// # Errors
    ///
    /// As [`Fonts::mark`], [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) also for Arabic script where not [`Request::directed`], and [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out.
    fn coded(
        &mut self,
        run: &mut Run<'_, '_>,
        tokens: &mut Tokens,
        held: &mut Held,
    ) -> Result<(), PdfError> {
        let mut list = mem::take(&mut tokens.list);
        let mut scratch = held.hold(0, run.job.objects.operation())?;
        let joined = if tokens.mixed {
            self.joined(run.job, &mut scratch, &list)?
        } else {
            Vec::new()
        };
        for (at, token) in list.iter_mut().enumerate() {
            run.job.spend(1)?;
            let What::New(whole) = token.what else {
                continue;
            };
            if !self.request.directed && script::tag(token.character) == Some(*b"arab") {
                return Err(run.job.unsupported());
            }
            let own = self.font(token.style).filter(|_font| !whole);
            let level = token.level.unwrap_or_default();
            let mirrored = level & 1 != 0 && mirror(token.character).is_some();
            let shown = (token.character, mirrored);
            let mark = self
                .fonts
                .mark(run, (own.as_deref(), self.request.directed), shown)?;
            token.what = if self.fonts.is_added(&mark) {
                let index = tokens.shaped.len();
                let form = joined.get(at).copied().flatten().map(arabic::shape);
                let shaped = Shaped::new(shown, (level, form), mark);
                push(run.job, held, &mut tokens.shaped, shaped)?;
                What::Shaped(index)
            } else {
                tokens.made(run.job, mark, held)?
            };
        }
        tokens.list = list;
        Ok(())
    }

    /// The font of what `style` is of.
    fn font(&self, style: Style) -> Option<Rc<Font>> {
        let (_, show) = self.view.origin(style.glyph)?;
        show.settings.font.clone()
    }

    /// Writes the Arabic words of `tokens`, the paragraph at `index`, that have a new letter or one whose form
    /// changes: in the text's own font where that has each of their forms, else all but what is there in the
    /// fonts to draw in (Unicode 16.0, 9.2).
    ///
    /// # Errors
    ///
    /// As [`arabic::joined`] and [`Self::spelled`].
    fn formed(
        &mut self,
        run: &mut Run<'_, '_>,
        (index, tokens): (usize, &mut Tokens),
        held: &mut Held,
    ) -> Result<(), PdfError> {
        let (job, view) = (run.job, self.view);
        let mut scratch = held.hold(0, job.objects.operation())?;
        let [first, past] = view.items(index);
        let items = view.groups.items.get(first..past).unwrap_or_default();
        let old = items.iter().enumerate().flat_map(|(at, item)| {
            let order = tokens.shown.as_ref();
            let level = order.and_then(|own| own.level(first.saturating_add(at)));
            let text = view.text(Some(item)).chars();
            text.map(move |own| (at, level, own))
        });
        let before = arabic::joined(job, &mut scratch, old)?;
        let list = mem::take(&mut tokens.list);
        let after = self.joined(job, &mut scratch, &list)?;
        let form = |forms: &[Option<Joined>], at: usize| {
            let own = forms.get(at).copied().flatten();
            own.unwrap_or_default()
        };
        let mut wanted: Vec<Option<Joined>> = Vec::new();
        scratch.reserve(&mut wanted, list.len(), job.objects.operation())?;
        for (at, token) in list.iter().enumerate() {
            let own = form(&after, at);
            let changes = match token.what {
                What::New(whole) => !whole,
                What::Old(item) => form(&before, item.saturating_sub(first)) != own,
                What::Break | What::Gap | What::Made(_) | What::Nothing | What::Shaped(_) => false,
            };
            let mut letters = characters(view, token);
            wanted.push((changes && letters.any(arabic::is_letter)).then_some(own));
        }
        let within = |token: &Token| {
            characters(view, token).any(|own| arabic::is_within(own) || hidden(own))
        };
        let mut rest = wanted.as_slice();
        for word in list.chunk_by(|one, next| within(one) == within(next)) {
            let (own, later) = rest.split_at_checked(word.len()).unwrap_or_default();
            rest = later;
            let fates = if own.iter().any(Option::is_some) {
                self.spelled(run, (word, own), &mut scratch)?
            } else {
                Some(Vec::new())
            };
            for (at, token) in word.iter().enumerate() {
                job.spend(1)?;
                let fate = fates.as_ref().map(|all| all.get(at).copied());
                let what = match (fate, token.what) {
                    (Some(Some(Fate::Coded(mark))), _) => tokens.made(job, mark, held)?,
                    (Some(Some(Fate::Joined)), _) => What::Nothing,
                    (None, What::New(_) | What::Old(_)) | (_, What::New(true)) => {
                        self.replaced(job, token, held)?;
                        for own_character in characters(view, token) {
                            for character in arabic::letters(own_character) {
                                let what = What::New(true);
                                let letter = Token {
                                    character,
                                    what,
                                    ..*token
                                };
                                push(job, held, &mut tokens.list, letter)?;
                            }
                        }
                        continue;
                    }
                    (_, what) => {
                        push(job, held, &mut tokens.list, Token { what, ..*token })?;
                        continue;
                    }
                };
                self.replaced(job, token, held)?;
                push(job, held, &mut tokens.list, Token { what, ..*token })?;
            }
        }
        Ok(())
    }

    /// Adds to `tokens` the characters of `insert`.
    ///
    /// # Errors
    ///
    /// As [`Self::written`].
    fn insert(
        &mut self,
        run: &Run<'_, '_>,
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

    /// How each of `tokens` joins the letters beside it.
    ///
    /// # Errors
    ///
    /// As [`arabic::joined`].
    fn joined(
        &self,
        job: &Job<'_>,
        held: &mut Held,
        tokens: &[Token],
    ) -> Result<Vec<Option<Joined>>, PdfError> {
        let all = tokens.iter().enumerate().flat_map(|(at, token)| {
            characters(self.view, token).map(move |own| (at, token.level, own))
        });
        arabic::joined(job, held, all)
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
        let found = match self.font(style) {
            Some(own) => beside(run, &own, (' ', true))?,
            None => None,
        };
        found.map_or(Ok(What::Gap), |mark| tokens.made(run.job, mark, held))
    }

    /// Orders `tokens`, the paragraph at `index`, where it is [`Tokens::mixed`], each part that a break ends in a
    /// direction of its own (UAX #9, P1 to P3): a control shows nothing.
    ///
    /// # Errors
    ///
    /// As [`Shown::new`], [`Self::turned`], [`Self::formed`] and [`Paragraph::all`].
    fn ordered(
        &mut self,
        run: &mut Run<'_, '_>,
        (index, tokens): (usize, &mut Tokens),
        held: &mut Held,
    ) -> Result<(), PdfError> {
        let job = run.job;
        tokens.shown = Shown::new(job, self.view, index, held)?;
        job.spend(wide(tokens.list.len()))?;
        tokens.mixed =
            tokens.shown.is_some() || tokens.list.iter().any(|token| is_backward(token.character));
        if !tokens.mixed && !tokens.list.iter().any(|token| is_turning(token.character)) {
            return Ok(());
        }
        let operation = job.objects.operation();
        let mut scratch = held.hold(0, operation)?;
        let mut text = Vec::new();
        scratch.reserve(&mut text, tokens.list.len(), operation)?;
        text.extend(tokens.list.iter().map(|token| token.character));
        // That of the frame, which aligns all of them alike.
        tokens.level = Paragraph::new(job.objects, &mut scratch, &text, None)?.level;
        let mut read = Vec::new();
        scratch.reserve(&mut read, text.len(), operation)?;
        for part in text.split_inclusive(|character| *character == '\n') {
            let made = Paragraph::all(job.objects, &mut scratch, part, None)?;
            read.extend(made.levels.into_iter().map(|level| (made.level, level)));
        }
        let odd = |level: Option<u8>| level.is_some_and(|own| own & 1 != 0);
        tokens.mixed = tokens.mixed || read.iter().any(|&(_, level)| odd(level));
        if !tokens.mixed {
            return Ok(());
        }
        for (token, (base, level)) in tokens.list.iter_mut().zip(read) {
            job.spend(1)?;
            (token.base, token.level) = (base, level);
            if matches!(token.what, What::New(_)) && hidden(token.character) {
                token.what = What::Nothing;
            }
        }
        self.turned(job, (index, tokens), held)?;
        self.formed(run, (index, tokens), held)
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

    /// Notes that what shows `token` goes, where the page does.
    ///
    /// # Errors
    ///
    /// As [`Self::remove`].
    fn replaced(&mut self, job: &Job<'_>, token: &Token, held: &mut Held) -> Result<(), PdfError> {
        if let What::Old(item) = token.what {
            self.remove(job, (item, true), held)?;
        }
        Ok(())
    }

    /// What becomes of each part of `word` where its own font has a code of each presentation form it needs,
    /// `wanted` telling those that do and how they join; none where it lacks one.
    ///
    /// # Errors
    ///
    /// As [`beside`], and [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out.
    fn spelled(
        &self,
        run: &mut Run<'_, '_>,
        (word, wanted): (&[Token], &[Option<Joined>]),
        scratch: &mut Held,
    ) -> Result<Option<Vec<Fate>>, PdfError> {
        let (job, view) = (run.job, self.view);
        let mut fates = Vec::new();
        scratch.reserve(&mut fates, word.len(), job.objects.operation())?;
        for (at, (token, own)) in word.iter().zip(wanted).enumerate() {
            if fates.len() > at {
                continue;
            }
            let Some(mut joined) = *own else {
                fates.push(Fate::Stays);
                continue;
            };
            job.spend(arabic::WORK)?;
            let spelling = |part: &Token| -> Vec<char> {
                characters(view, part)
                    .flat_map(arabic::letters)
                    .take(LETTERS.saturating_add(1))
                    .collect()
            };
            let mut letters = spelling(token);
            let mut taken = false;
            if letters == ['\u{644}']
                && joined[1]
                && token.level.is_some_and(|level| level & 1 != 0)
            {
                let rest = word.get(at..).unwrap_or_default().iter().skip(1);
                let mut later = rest.enumerate();
                let next = loop {
                    let Some((marks, part)) = later.next() else {
                        break None;
                    };
                    job.spend(1)?;
                    if !characters(view, part).all(arabic::is_transparent) {
                        break Some((marks, part));
                    }
                };
                if let Some((marks, part)) = next
                    && let &[alef] = &*spelling(part)
                    && arabic::is_alef(alef)
                {
                    // Its code cannot show what is between, nor in another font.
                    if marks > 0 || matches!(part.what, What::New(true)) {
                        return Ok(None);
                    }
                    letters.push(alef);
                    (joined[1], taken) = (false, true);
                }
            }
            let font = self.font(token.style);
            let (Some(form), Some(held)) = (arabic::form(&letters, joined), font) else {
                return Ok(None);
            };
            let Some(mark) = beside(run, &held, (form, true))? else {
                return Ok(None);
            };
            fates.push(Fate::Coded(mark));
            if taken {
                fates.push(Fate::Joined);
            }
        }
        Ok(Some(fates))
    }

    /// The text of the paragraph at `index` as the edit leaves it, held in `held`; what goes is
    /// noted.
    ///
    /// # Errors
    ///
    /// As [`Self::written`], [`Self::ordered`] and [`Self::coded`].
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
            let text = view.text(view.groups.items.get(at));
            let token = Token {
                base: 0,
                character: head(text),
                factor: larger,
                level: None,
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
        if tokens.anew {
            if request.directed {
                self.ordered(run, (index, &mut tokens), held)?;
            }
            self.coded(run, &mut tokens, held)?;
        }
        Ok(tokens)
    }

    /// Has what is there in `tokens`, the paragraph at `index`, be new where its mirror image takes its place or
    /// gives it back (UAX #9, L4); in a line kept whole only where the edit turns it.
    ///
    /// # Errors
    ///
    /// As [`Paragraph::all`] and [`Self::remove`].
    fn turned(
        &mut self,
        job: &Job<'_>,
        (index, tokens): (usize, &mut Tokens),
        held: &mut Held,
    ) -> Result<(), PdfError> {
        let (view, operation) = (self.view, job.objects.operation());
        let lines = view.lines(index);
        let [first, past] = view.items(index);
        let items = view.groups.items.get(first..past).unwrap_or_default();
        job.spend(wide(items.len()))?;
        let mut scratch = held.hold(0, operation)?;
        let mut text = Vec::new();
        scratch.reserve(&mut text, items.len(), operation)?;
        text.extend(items.iter().map(|item| head(view.text(Some(item)))));
        let before = Paragraph::all(job.objects, &mut scratch, &text, None)?.levels;
        let shown = tokens.shown.as_ref();
        for stretch in tokens.list.chunk_by_mut(follows) {
            let Some(What::Old(from)) = stretch.first().map(|token| token.what) else {
                continue;
            };
            let end = from.saturating_add(stretch.len());
            for (item, token) in (from..).zip(stretch) {
                job.spend(1)?;
                let own = only(view.text(view.groups.items.get(item)));
                if own.and_then(mirror).is_none() {
                    continue;
                }
                let turns =
                    |level: Option<u8>| (level.unwrap_or(0) ^ token.level.unwrap_or(0)) & 1 != 0;
                let whole = lines
                    .get(line_of(lines, item))
                    .is_some_and(|line| from <= line.items[0] && line.items[1] <= end);
                let earlier = before.get(item.saturating_sub(first)).copied().flatten();
                if turns(shown.and_then(|order| order.level(item))) && (!whole || turns(earlier)) {
                    self.replaced(job, token, held)?;
                    token.what = What::New(false);
                }
            }
        }
        Ok(())
    }

    /// Adds `text` to `tokens` as new characters of `style`, where `whole` in the fonts to draw in
    /// alone, that come from `source`.
    ///
    /// # Errors
    ///
    /// As [`Growth::of`], [`push`] and [`Job::spend`].
    fn written(
        &self,
        run: &Run<'_, '_>,
        tokens: &mut Tokens,
        (style, text, whole, source): (Style, &str, bool, Source),
        held: &mut Held,
    ) -> Result<(), PdfError> {
        let sized = (style.glyph, style.size);
        let larger = Growth::of(run.job, self.view, self.request.size, sized)?;
        for character in text.chars() {
            run.job.spend(1)?;
            let what = if character == '\n' {
                What::Break
            } else {
                What::New(whole)
            };
            let token = Token {
                base: 0,
                character,
                factor: larger,
                level: None,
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
    /// The level of the part of the text it is in (UAX #9, P3).
    pub base: u8,
    /// What orders it; new, it.
    pub character: char,
    /// How much larger it gets.
    pub factor: Growth,
    /// Its level, where it has one (UAX #9).
    pub level: Option<u8>,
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
    /// The level of its frame, where `mixed`.
    pub level: u8,
    /// Its parts.
    pub list: Vec<Token>,
    /// Its new codes but those of `shaped`.
    pub marks: Vec<Mark>,
    /// Whether it has or had a character read from the right, or its order is else not that typed (UAX #9, L2).
    pub mixed: bool,
    /// Its new characters in added fonts.
    pub shaped: Vec<Shaped>,
    /// The order it was shown in, where it had one.
    pub shown: Option<Shown>,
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
    /// A new character without a code yet, where told of the fonts to draw in alone.
    New(bool),
    /// Nothing: the code before shows it too, or it is a control.
    Nothing,
    /// The item it was.
    Old(usize),
    /// A new character in an added font, by its index.
    Shaped(usize),
}

/// The characters `token` shows.
fn characters<'page>(view: &View<'page>, token: &Token) -> impl Iterator<Item = char> + 'page {
    let (text, own) = match token.what {
        What::Old(item) => (view.text(view.groups.items.get(item)), None),
        What::Break
        | What::Gap
        | What::Made(_)
        | What::New(_)
        | What::Nothing
        | What::Shaped(_) => ("", Some(token.character)),
    };
    text.chars().chain(own)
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

/// Whether `next` is the item after `one`.
fn follows(one: &Token, next: &Token) -> bool {
    matches!((one.what, next.what), (What::Old(own), What::Old(other)) if own.checked_add(1) == Some(other))
}

/// Whether `character` may give text of no class R or AL an odd level (UAX #9).
fn is_turning(character: char) -> bool {
    matches!(
        bidi::class(character),
        Class::ArabicNumber
            | Class::RightToLeftEmbedding
            | Class::RightToLeftIsolate
            | Class::RightToLeftOverride
    )
}
