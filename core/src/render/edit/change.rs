//! What of a box's text a new text changes.

use core::ops::Range;

use crate::render::edit::OPERATION;
use crate::render::edit::request::{Request, is_backward};
use crate::render::edit::view::View;
use crate::render::fixed::Fixed;
use crate::render::grouping::{Glyph, Item, LineGroup, push};
use crate::render::job::Job;
use crate::store::Held;
use crate::{ErrorCode, PdfError};

/// What changes of a box's text.
pub(super) struct Change<'text> {
    /// The box's text.
    pub elements: Vec<Element>,
    /// What comes in.
    pub insert: Option<Insert<'text>>,
    /// The elements that go.
    pub replaced: Range<usize>,
}

/// A part of a box's text.
#[derive(Clone, Copy)]
pub(super) struct Element {
    /// The item it is; none for U+000A between two paragraphs.
    pub item: Option<usize>,
    /// Its paragraph.
    pub paragraph: usize,
}

/// New characters.
pub(super) struct Insert<'text> {
    /// The item they come before; past the paragraph's last, its end.
    pub at: usize,
    /// The line they are on, as the paragraph was wrapped.
    pub line: usize,
    /// The paragraph.
    pub paragraph: usize,
    /// The character they look as.
    pub style: Style,
    /// They.
    pub text: &'text str,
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
            Item::Space([first, past]) => {
                let blank = view.groups.blanks.get(first..past)?.first()?;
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
    elements: Vec<Element>,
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
    Ok(Change {
        elements,
        insert,
        replaced: first..past,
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
    let line = line_of(lines, at);
    let below = after && lines.get(line).is_some_and(|own| at >= own.items[1]);
    Some(Insert {
        at: at.saturating_add(usize::from(after)),
        line: line.saturating_add(usize::from(below)),
        paragraph,
        style: Style { ahead, ..style },
        text,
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

/// The text of the box `area`: the characters whose boxes' centers lie in it, and the spaces between
/// two of them; else, and where the text goes, also the spaces one of whose blanks does.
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
        return Err(PdfError::new(ErrorCode::InvalidArgument, OPERATION));
    }
    let emptied = request.text.as_ref().is_some_and(String::is_empty);
    let mut elements: Vec<Element> = Vec::new();
    for alone in [false, true] {
        for paragraph in 0..view.groups.paragraphs.len() {
            let [first, past] = view.items(paragraph);
            let shown = |index: usize| matches!(view.groups.items.get(index), Some(&Item::Character(member)) if holds(member.glyph));
            for index in first..past {
                job.spend(1)?;
                let chosen = match view.groups.items.get(index) {
                    Some(&Item::Space(range)) if alone || emptied => {
                        job.spend(u64::try_from(range[1].abs_diff(range[0])).unwrap_or(u64::MAX))?;
                        view.blanks(range).any(holds)
                            || (index.checked_sub(1).is_some_and(shown)
                                && shown(index.saturating_add(1)))
                    }
                    Some(&Item::Space(_)) => {
                        index.checked_sub(1).is_some_and(shown) && shown(index.saturating_add(1))
                    }
                    Some(&Item::Character(_)) => !alone && shown(index),
                    None => false,
                };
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
                        };
                        push(job, held, &mut elements, apart)?;
                    }
                }
                push(job, held, &mut elements, Element { item, paragraph })?;
            }
        }
        if !elements.is_empty() {
            break;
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
