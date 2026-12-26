//! What of a page's text a new text changes.

use alloc::borrow::Cow;
use core::ops::Range;

use crate::drawing::is_control;
use crate::render::data::wide;
use crate::render::edit::request::{Request, is_backward};
use crate::render::edit::view::View;
use crate::render::fixed::Fixed;
use crate::render::grouping::{Glyph, Item, LineGroup, push};
use crate::render::job::Job;
use crate::render::search::{Cover, TEXT_WORK};
use crate::store::Held;
use crate::{ErrorCode, PdfError};

/// What changes of a page's text.
pub(super) struct Change<'text> {
    /// The text chosen, in order.
    pub elements: Vec<Element>,
    /// What comes in, in order.
    pub inserts: Vec<Insert<'text>>,
}

/// A part of the text chosen.
#[derive(Clone, Copy)]
pub(super) struct Element {
    /// The item it is; none for U+000A between two paragraphs.
    pub item: Option<usize>,
    /// Its paragraph.
    pub paragraph: usize,
    /// Whether it goes.
    pub replaced: bool,
}

/// New characters.
pub(super) struct Insert<'text> {
    /// The item they come before; past the paragraph's last, its end.
    pub at: usize,
    /// The paragraph.
    pub paragraph: usize,
    /// The character they look as.
    pub style: Style,
    /// They.
    pub text: Cow<'text, str>,
}

/// A character whose look another takes.
#[derive(Clone, Copy)]
pub(super) struct Style {
    /// What takes it comes before it.
    pub ahead: bool,
    /// Its glyph.
    pub glyph: usize,
    /// Its line in its paragraph.
    pub line: usize,
    /// Its font size as displayed.
    pub size: Fixed,
}

impl Style {
    /// The style of the item at `index` of a paragraph of `lines`; none for a space no blank shows.
    pub(super) fn of(view: &View<'_>, lines: &[LineGroup], index: usize) -> Option<Self> {
        let line = line_of(lines, index);
        match *view.groups.items.get(index)? {
            Item::Character(member) => Some(Self {
                ahead: false,
                glyph: member.glyph,
                line,
                size: member.size,
            }),
            Item::Space(shown) => {
                let first = shown?;
                let blank = view.blank(first)?;
                Some(Self {
                    ahead: false,
                    glyph: blank.glyph,
                    line: line.saturating_add(usize::from(is_below(lines, line, (index, first)))),
                    size: blank.size,
                })
            }
        }
    }
}

/// What `text` changes of `elements`: they share the longest start, then the longest end of the
/// rest.
///
/// # Errors
///
/// As [`Job::spend`].
pub(super) fn compared<'text>(
    job: &Job<'_>,
    view: &View<'_>,
    mut elements: Vec<Element>,
    text: &'text str,
) -> Result<Change<'text>, PdfError> {
    let own = |index: usize| {
        let element = elements.get(index)?;
        let item = element.item.and_then(|at| view.groups.items.get(at));
        Some(view.text(item))
    };
    let spend = |part: &str| {
        job.spend(
            u64::try_from(part.len())
                .unwrap_or(u64::MAX)
                .saturating_add(1),
        )
    };
    let (mut rest, mut first) = (text, 0_usize);
    while let Some(part) = own(first)
        && let Some(after) = rest.strip_prefix(part)
    {
        spend(part)?;
        (rest, first) = (after, first.saturating_add(1));
    }
    let mut past = elements.len();
    while let Some(last) = past.checked_sub(1).filter(|&last| last >= first)
        && let Some(part) = own(last)
        && let Some(before) = rest.strip_suffix(part)
    {
        spend(part)?;
        (rest, past) = (before, last);
    }
    let insert = if rest.is_empty() {
        None
    } else {
        inserted(view, (&elements, first..past), rest)
    };
    for element in elements.get_mut(first..past).unwrap_or_default() {
        element.replaced = true;
    }
    Ok(Change {
        elements,
        inserts: insert.into_iter().collect(),
    })
}

/// `text` as it comes in for the `replaced` of `elements`.
fn inserted<'text>(
    view: &View<'_>,
    (elements, replaced): (&[Element], Range<usize>),
    text: &'text str,
) -> Option<Insert<'text>> {
    let item = |index: usize| Some((elements.get(index)?.item?, elements.get(index)?.paragraph));
    let before = replaced.start.checked_sub(1).and_then(item);
    let next = item(replaced.start);
    // After the character before, but where another is replaced or begins a paragraph.
    let (at, paragraph, after) = match (before, next) {
        (Some((found, paragraph)), _) if next.is_none() || replaced.is_empty() => {
            (found, paragraph, true)
        }
        (_, Some((found, paragraph))) => (found, paragraph, false),
        (_, None) => return None,
    };
    let lines = view.lines(paragraph);
    // At the start, that of the one after.
    let ahead = !after && replaced.is_empty();
    let taken = if after || ahead { 1 } else { replaced.len() };
    let mut candidates = (at..).take(taken).take_while(|&index| {
        let place = replaced.start.saturating_add(index.saturating_sub(at));
        after || ahead || elements.get(place).and_then(|found| found.item) == Some(index)
    });
    let style = candidates
        .find_map(|index| Style::of(view, lines, index))
        .or_else(|| Style::of(view, lines, at.checked_sub(1)?))?;
    Some(Insert {
        at: at.saturating_add(usize::from(after)),
        paragraph,
        style: Style { ahead, ..style },
        text: Cow::Borrowed(text),
    })
}

/// Whether the center of `glyph`'s box lies in `area`.
pub(super) fn inside(area: [Fixed; 4], glyph: &Glyph) -> bool {
    let [left, top, right, bottom] = area;
    let [start, upper, end, lower] = glyph.extent;
    let within = |low: Fixed, (one, other): (Fixed, Fixed), high: Fixed| {
        let middle = Fixed::from_bits(one.bits().midpoint(other.bits()));
        low <= middle && middle <= high
    };
    within(left, (start, end), right) && within(top, (upper, lower), bottom)
}

/// Whether the blank at `blank` of the space at `item`, after `line` of `lines`, is on the next.
pub(super) fn is_below(lines: &[LineGroup], line: usize, (item, blank): (usize, usize)) -> bool {
    lines
        .get(line)
        .is_some_and(|own| item >= own.items[1] && blank >= own.trailing[1])
}

/// The line of `lines` that holds `item`; of a space that joins two, the first.
pub(super) fn line_of(lines: &[LineGroup], item: usize) -> usize {
    lines
        .partition_point(|line| line.items[0] <= item)
        .saturating_sub(1)
}

/// The item of each glyph, where it is a character of one, held in `held`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] when memory runs out, else as [`Job::spend`].
fn places(job: &Job<'_>, view: &View<'_>, held: &mut Held) -> Result<Vec<Option<usize>>, PdfError> {
    let (count, items) = (view.glyphs.len(), &view.groups.items);
    job.spend(wide(count.saturating_add(items.len())))?;
    let mut found = Vec::new();
    held.reserve(&mut found, count, job.objects.operation())?;
    found.resize(count, None);
    for (index, item) in items.iter().enumerate() {
        if let Item::Character(member) = *item
            && let Some(place) = found.get_mut(member.glyph)
        {
            *place = Some(index);
        }
    }
    Ok(found)
}

/// What `covers`, the matches of a page in order, change: each goes, its own text or `text` in its
/// place in the look of its first character; held in `held`.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for text with a control character but U+000A, [`ErrorCode::NotImplemented`] for text read from the right, new or in a paragraph that changes, [`ErrorCode::BudgetExceeded`] when memory runs out, else as [`Job::spend`].
pub(super) fn replacing<'text>(
    job: &Job<'_>,
    view: &View<'_>,
    (covers, text): (Vec<Cover>, &'text str),
    held: &mut Held,
) -> Result<Change<'text>, PdfError> {
    let places = places(job, view, held)?;
    let items = &view.groups.items;
    let space = |index: usize| matches!(items.get(index), Some(&Item::Space(_)));
    let mut change = Change {
        elements: Vec::new(),
        inserts: Vec::new(),
    };
    let mut paragraph = 0;
    // Matches and paragraphs both come in the order read.
    let reach = |at: &mut usize, item: usize| {
        while *at < view.groups.paragraphs.len() && view.items(*at)[1] <= item {
            job.spend(1)?;
            *at = at.saturating_add(1);
        }
        Ok::<(), PdfError>(())
    };
    for cover in covers {
        let [Some(first), Some(last)] =
            (cover.glyphs).map(|glyph| places.get(glyph).copied().flatten())
        else {
            return Err(job.unsupported());
        };
        reach(&mut paragraph, first)?;
        // What parts two words or lines is one space of the text searched, whatever shows it.
        let mut from = first;
        let [start, _] = view.items(paragraph);
        while cover.spaces[0] && from > start && space(from.saturating_sub(1)) {
            job.spend(1)?;
            from = from.saturating_sub(1);
        }
        let own = if let Some(made) = cover.text {
            Cow::Owned(made)
        } else {
            job.spend(wide(text.len()).saturating_mul(TEXT_WORK))?;
            Cow::Borrowed(text)
        };
        if own.contains(is_backward) {
            return Err(job.unimplemented());
        }
        if is_control(&own) {
            let operation = job.objects.operation();
            return Err(PdfError::new(ErrorCode::InvalidArgument, operation));
        }
        let lines = view.lines(paragraph);
        let shown = (from..=first).find_map(|index| Style::of(view, lines, index));
        if let Some(style) = shown.filter(|_style| !own.is_empty()) {
            let insert = Insert {
                at: from,
                paragraph,
                style,
                text: own,
            };
            push(job, held, &mut change.inserts, insert)?;
        }
        for item in from..items.len() {
            job.spend(1)?;
            if item > last {
                let [_, past] = view.items(paragraph);
                if !cover.spaces[1] || item >= past || !space(item) {
                    break;
                }
            }
            reach(&mut paragraph, item)?;
            let known = change.elements.last().map(|element| element.paragraph);
            if known != Some(paragraph) {
                unread(job, view, paragraph)?;
            }
            let element = Element {
                item: Some(item),
                paragraph,
                replaced: true,
            };
            push(job, held, &mut change.elements, element)?;
        }
    }
    Ok(change)
}

/// The text of the box `area`: the characters whose boxes' centers lie in it, and the spaces between
/// two of them of which none does, one for each run.
///
/// Its parts, held in `held`, are of whole paragraphs in reading order.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a box without a character, [`ErrorCode::NotImplemented`] for a paragraph with a character read from the right, [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(super) fn selected(
    job: &Job<'_>,
    view: &View<'_>,
    request: &Request,
    held: &mut Held,
) -> Result<Vec<Element>, PdfError> {
    let holds = |glyph: usize| {
        let found = view.glyphs.get(glyph);
        found.is_some_and(|own| inside(request.area, own))
    };
    job.spend(u64::try_from(view.glyphs.len()).unwrap_or(u64::MAX))?;
    if !view.glyphs.iter().any(|glyph| inside(request.area, glyph)) {
        return Err(PdfError::new(
            ErrorCode::InvalidArgument,
            job.objects.operation(),
        ));
    }
    let mut elements: Vec<Element> = Vec::new();
    for paragraph in 0..view.groups.paragraphs.len() {
        let [first, past] = view.items(paragraph);
        let own = |index: usize| {
            let known = (first..past).contains(&index).then_some(index)?;
            view.groups.items.get(known).copied()
        };
        let shown = |index: usize| matches!(own(index), Some(Item::Character(member)) if holds(member.glyph));
        let space = |index: usize| matches!(own(index), Some(Item::Space(_)));
        let blank = |index: usize| {
            let Some(Item::Space(Some(at))) = own(index) else {
                return false;
            };
            view.blank(at).is_some_and(|member| holds(member.glyph))
        };
        for index in first..past {
            job.spend(1)?;
            let mut chosen = shown(index) || blank(index);
            // Between two characters, one space at least.
            if !chosen && space(index) && index.checked_sub(1).is_some_and(shown) {
                let mut next = index;
                while space(next) && !blank(next) {
                    job.spend(1)?;
                    next = next.saturating_add(1);
                }
                chosen = shown(next);
            }
            if !chosen {
                continue;
            }
            let item = Some(index);
            if elements
                .last()
                .is_none_or(|last| last.paragraph != paragraph)
            {
                unread(job, view, paragraph)?;
                if !elements.is_empty() {
                    let apart = Element {
                        item: None,
                        paragraph,
                        replaced: false,
                    };
                    push(job, held, &mut elements, apart)?;
                }
            }
            let element = Element {
                item,
                paragraph,
                replaced: false,
            };
            push(job, held, &mut elements, element)?;
        }
    }
    Ok(elements)
}

/// Fails where a character of `paragraph` is read from the right (UAX #9).
///
/// # Errors
///
/// [`ErrorCode::NotImplemented`] for one, else as [`Job::spend`].
fn unread(job: &Job<'_>, view: &View<'_>, paragraph: usize) -> Result<(), PdfError> {
    let [first, past] = view.items(paragraph);
    for item in view.groups.items.get(first..past).unwrap_or_default() {
        let text = view.text(Some(item));
        job.spend(u64::try_from(text.len()).unwrap_or(u64::MAX))?;
        if text.contains(is_backward) {
            return Err(job.unimplemented());
        }
    }
    Ok(())
}
