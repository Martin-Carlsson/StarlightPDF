//! A document's text as plain text, Markdown (`CommonMark` 0.31.2) or HTML.

use alloc::sync::Arc;
use core::cell::Cell;

use crate::extract::{Block, BlockUnit, OutputFormat};
use crate::output::Sink;
use crate::overlay::{Overlay, Reading};
use crate::page;
use crate::progress::Progress;
use crate::render::grouping::spaced;
use crate::render::job::{Pace, WORK_STEP};
use crate::render::{Subject, characters};
use crate::store::{Bounds, Held, Objects, Store, work_limit};
use crate::used::spend;
use crate::{ErrorCode, PdfError};

/// HTML up to the title.
const HEAD: &str = "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>";

/// Markdown's heading marks, one a level (4.2).
const LEVELS: &str = "######";

/// ASCII punctuation Markdown escapes everywhere (2.4).
const MARKED: [char; 11] = ['\\', '`', '*', '_', '[', ']', '<', '>', '&', '#', '~'];

/// HTML from the title to the first page.
const OPENED: &str = "</title>\n</head>\n<body>\n";

/// The operation errors name.
const OPERATION: &str = "Document::convert_to";

/// The HTML element of a paragraph, then of each heading level.
const TAGS: [&str; 7] = ["p", "h1", "h2", "h3", "h4", "h5", "h6"];

/// HTML after the last page.
const TAIL: &str = "</body>\n</html>\n";

/// Output measured, and written once measured.
struct Out {
    /// Its bytes.
    length: usize,
    /// The text, where written.
    text: Option<String>,
}

impl Out {
    /// Adds `text`.
    fn add(&mut self, text: &str) {
        self.length = self.length.saturating_add(text.len());
        if let Some(written) = self.text.as_mut() {
            written.push_str(text);
        }
    }

    /// Adds `character`.
    fn put(&mut self, character: char) {
        self.length = self.length.saturating_add(character.len_utf8());
        if let Some(written) = self.text.as_mut() {
            written.push(character);
        }
    }
}

/// Adds `characters` to `out`, `&`, `<` and `>` as character references (HTML 13.1.4).
fn escaped(out: &mut Out, characters: impl Iterator<Item = char>) {
    for character in characters {
        match character {
            '&' => out.add("&amp;"),
            '<' => out.add("&lt;"),
            '>' => out.add("&gt;"),
            _ => out.put(character),
        }
    }
}

/// Adds a page of `blocks` as HTML to `out`, spending through `objects`.
///
/// # Errors
///
/// As [`spend`].
fn html(out: &mut Out, objects: Objects<'_>, blocks: &[Block]) -> Result<(), PdfError> {
    out.add("<section>\n");
    for block in blocks {
        spend(objects, worth(block))?;
        let tag = TAGS.get(usize::from(block.heading)).copied().unwrap_or("p");
        out.put('<');
        out.add(tag);
        out.put('>');
        escaped(out, block.text.chars().map(spaced));
        out.add("</");
        out.add(tag);
        out.add(">\n");
    }
    out.add("</section>\n");
    Ok(())
}

/// Adds a page of `blocks` as Markdown to `out`, spending through `objects`, `after` a block;
/// whether a block was then written.
///
/// # Errors
///
/// As [`spend`].
fn markdown(
    out: &mut Out,
    objects: Objects<'_>,
    blocks: &[Block],
    after: bool,
) -> Result<bool, PdfError> {
    let mut written = after;
    for block in blocks {
        spend(objects, worth(block))?;
        // Leading spaces would open an indented code block (4.4).
        let text = block
            .text
            .trim_matches(|character| spaced(character) == ' ');
        if text.is_empty() {
            continue;
        }
        if written {
            out.put('\n');
        }
        written = true;
        let level = usize::from(block.heading);
        if level > 0 {
            out.add(LEVELS.get(..level).unwrap_or(LEVELS));
            out.put(' ');
        }
        // Whether all before are digits: then `.` or `)` would open an ordered list item (5.2).
        let mut digits = true;
        for (at, character) in text.char_indices() {
            let shown = spaced(character);
            let opens = if at == 0 {
                matches!(shown, '-' | '+')
            } else {
                digits && matches!(shown, '.' | ')')
            };
            if opens || MARKED.contains(&shown) {
                out.put('\\');
            }
            out.put(shown);
            digits &= shown.is_ascii_digit();
        }
        out.put('\n');
    }
    Ok(written)
}

/// What `fill` adds, its bytes held in `held`, and what it returns.
///
/// # Errors
///
/// `fill`'s, [`ErrorCode::BudgetExceeded`] where the text does not fit.
fn output<T, F>(held: &mut Held, mut fill: F) -> Result<(String, T), PdfError>
where
    F: FnMut(&mut Out) -> Result<T, PdfError>,
{
    let mut measured = Out {
        length: 0,
        text: None,
    };
    let _measured: T = fill(&mut measured)?;
    let length = measured.length;
    held.take(u64::try_from(length).unwrap_or(u64::MAX), OPERATION)?;
    let mut text = String::new();
    text.try_reserve_exact(length)
        .map_err(|_error| PdfError::new(ErrorCode::BudgetExceeded, OPERATION))?;
    let more = text.capacity().saturating_sub(length);
    held.take(u64::try_from(more).unwrap_or(u64::MAX), OPERATION)?;
    let mut written = Out {
        length: 0,
        text: Some(text),
    };
    let value = fill(&mut written)?;
    Ok((written.text.unwrap_or_default(), value))
}

/// The pace of `done` of `total` pages, `work` each, in `bounds`, stale once `reading` is, told to
/// `progress`.
fn paced<'run>(
    bounds: &'run Bounds,
    (reading, progress): (&Reading, Option<&'run dyn Progress>),
    (work, done, total): (u64, u64, u64),
) -> Pace<'run> {
    bounds.work.set(work);
    Pace {
        checkpoint: Cell::new(work.saturating_sub(WORK_STEP)),
        done: Cell::new(done),
        height: Cell::new(total),
        operation: OPERATION,
        overlay: reading.again(),
        progress,
        work: &bounds.work,
    }
}

/// Adds a page of `blocks`, each line apart, as plain text to `out`, spending through `objects`,
/// `after` a page.
///
/// # Errors
///
/// As [`spend`].
fn text(
    out: &mut Out,
    objects: Objects<'_>,
    blocks: &[Block],
    after: bool,
) -> Result<(), PdfError> {
    if after {
        out.put('\u{c}');
    }
    for (position, block) in blocks.iter().enumerate() {
        spend(objects, worth(block))?;
        if position > 0 {
            out.put('\n');
        }
        out.add(&block.text);
        out.put('\n');
    }
    Ok(())
}

/// The work of writing `block`.
fn worth(block: &Block) -> u64 {
    u64::try_from(block.text.len())
        .unwrap_or(u64::MAX)
        .saturating_add(1)
}

/// Writes `pages`, of `count`, none being all, as `format` to `sink` a page at a time, HTML titled
/// `title`, telling `progress` each page.
///
/// # Errors
///
/// As `Page::blocks`: [`ErrorCode::Unsupported`], [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`]; [`ErrorCode::Io`] also when the sink fails.
pub(crate) fn write(
    (store, overlay): (&Arc<Store>, &Arc<Overlay>),
    (sink, progress): (&Sink, Option<&dyn Progress>),
    (format, title): (OutputFormat, &str),
    (pages, count): (Option<&[u32]>, u32),
) -> Result<(), PdfError> {
    let unbounded = store.objects(OPERATION);
    let work = work_limit(unbounded, 0);
    let total = pages.map_or_else(
        || u64::from(count),
        |listed| u64::try_from(listed.len()).unwrap_or(u64::MAX),
    );
    let before = Bounds::default();
    let reading = Reading::new(overlay);
    let told = paced(&before, (&reading, progress), (work, 0, total));
    told.report()?;
    let html_out = format == OutputFormat::Html;
    if html_out {
        let objects = unbounded.within(&before).paced(&told);
        let mut kept = store.hold(0, OPERATION)?;
        let (head, ()) = output(&mut kept, |out| {
            spend(objects, u64::try_from(title.len()).unwrap_or(u64::MAX))?;
            out.add(HEAD);
            escaped(out, title.chars());
            out.add(OPENED);
            Ok(())
        })?;
        sink.write(head.as_bytes(), OPERATION)?;
    }
    let mut listed = pages.map(<[u32]>::iter);
    let mut all = 0..count;
    let (mut after, mut done) = (false, 0_u64);
    while let Some(index) = listed
        .as_mut()
        .map_or_else(|| all.next(), |indices| indices.next().copied())
    {
        let bounds = Bounds::default();
        let pace = paced(&bounds, (&reading, progress), (work, done, total));
        let target = Subject {
            id: page::find(store, overlay, index)?.object(),
            overlay,
            store,
        };
        let mut held = store.hold(0, OPERATION)?;
        let grouping = (BlockUnit::Paragraph, format == OutputFormat::Text);
        let blocks = characters::paced(&target, (&bounds, &pace), grouping, &mut held)?;
        let objects = unbounded.within(&bounds).paced(&pace);
        let (written, now) = output(&mut held, |out| {
            if html_out {
                html(out, objects, &blocks).map(|()| after)
            } else if format == OutputFormat::Markdown {
                markdown(out, objects, &blocks, after)
            } else {
                text(out, objects, &blocks, after).map(|()| true)
            }
        })?;
        sink.write(written.as_bytes(), OPERATION)?;
        drop((written, blocks, held));
        after = now;
        done = done.saturating_add(1);
        pace.done.set(done);
        pace.report()?;
    }
    if html_out {
        sink.write(TAIL.as_bytes(), OPERATION)?;
    }
    Ok(())
}
