//! A page's text as spans: the lines [`Page::blocks`](crate::page::Page::blocks) gives, cut where
//! font, size, colour or opacity changes (ISO 32000-2:2020, 9.3, 9.4.4, 11.6.4.4).

use crate::extract::TextSpan;
use crate::page::display::{self, SCALE};
use crate::render::Subject;
use crate::render::characters::{self, Style, Styles, real};
use crate::render::fixed::{Fixed, quotient};
use crate::render::grouping::{self, Edge, Glyph, union};
use crate::render::job::{Job, Pace};
use crate::store::{Bounds, Held, work_limit};
use crate::{ErrorCode, PdfError};

/// The operation errors name.
const OPERATION: &str = "Page::text";

/// A ten-thousandth, in units of `SCALE`: what opacity rounds to.
const TEN_THOUSANDTH: i128 = 100_000_000;

/// A span being built.
struct Open {
    /// Left, top, right and bottom.
    bounds: [Fixed; 4],
    /// Its first character, in content order.
    first: usize,
    /// Its font size as displayed.
    size: Fixed,
    /// Its style's place in the table.
    style: usize,
    /// The text.
    text: String,
}

/// Appends `part` to `text`, whose capacity `held` holds.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] where it does not fit.
fn append(held: &mut Held, text: &mut String, part: &str) -> Result<(), PdfError> {
    let before = text.capacity();
    text.try_reserve(part.len())
        .map_err(|_error| PdfError::new(ErrorCode::BudgetExceeded, OPERATION))?;
    let grown = text.capacity().saturating_sub(before);
    held.take(u64::try_from(grown).unwrap_or(u64::MAX), OPERATION)?;
    text.push_str(part);
    Ok(())
}

/// Adds `open`, of a style of `table`, to `spans`, whose capacity `listing` holds, its bytes in
/// `held`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] where it does not fit.
fn close(
    open: Open,
    table: &[Style],
    (held, listing, spans): (&mut Held, &mut Held, &mut Vec<(usize, TextSpan)>),
) -> Result<(), PdfError> {
    let Some(style) = table.get(open.style) else {
        return Ok(());
    };
    let named = style.font.len().saturating_add(style.color.len());
    held.take(u64::try_from(named).unwrap_or(u64::MAX), OPERATION)?;
    let places = SCALE.checked_div(TEN_THOUSANDTH).unwrap_or_default();
    let opacity = quotient(i128::from(style.alpha).saturating_mul(places), 0xFFFF)
        .and_then(|units| units.checked_mul(TEN_THOUSANDTH))
        .map_or_else(f64::default, |units| {
            display::decimal(units).parse().unwrap_or_default()
        });
    let [left, top, right, bottom] = open.bounds;
    listing.reserve(spans, 1, OPERATION)?;
    spans.push((
        open.first,
        TextSpan {
            color: style.color.clone(),
            font: style.font.clone(),
            font_size: real(open.size),
            height: real(bottom.minus(top)),
            layer: None,
            opacity,
            text: open.text,
            width: real(right.minus(left)),
            x: real(left),
            y: real(top),
        },
    ));
    Ok(())
}

/// The spans of `glyphs` of `styles`: line by line in reading order, else by their first
/// character in content order; their bytes in `held`, what grouping holds in `scratch`.
///
/// # Errors
///
/// As [`grouping::lines`].
fn cut(
    job: &Job<'_>,
    (glyphs, styles): (&[Glyph], &Styles),
    reading_order: bool,
    (scratch, held): (&mut Held, &mut Held),
) -> Result<Vec<TextSpan>, PdfError> {
    let table = styles.table.as_slice();
    // Holds `spans` until each is taken in order.
    let mut listing = held.hold(0, OPERATION)?;
    let mut spans = Vec::new();
    let mut open: Option<Open> = None;
    // Styles at two places are alike where the same.
    let alike = |one: usize, other: usize| -> Result<bool, PdfError> {
        if one == other {
            return Ok(true);
        }
        let (Some(first), Some(second)) = (table.get(one), table.get(other)) else {
            return Ok(false);
        };
        job.spend(u64::try_from(first.font.len()).unwrap_or(u64::MAX))?;
        Ok(first == second)
    };
    grouping::lines(job, glyphs, &mut *scratch, |index, edge, size| {
        job.spend(1)?;
        let (Some(glyph), Some(&style)) = (glyphs.get(index), styles.of.get(index)) else {
            return Ok(());
        };
        let mut continues = false;
        if let Some(current) = open.as_mut()
            && edge != Edge::Line
        {
            continues = current.size == size && alike(current.style, style)?;
            // A space between two spans ends the earlier.
            if edge == Edge::Word {
                append(held, &mut current.text, " ")?;
            }
        }
        if continues && let Some(current) = open.as_mut() {
            current.bounds = union(current.bounds, glyph.extent);
            return append(held, &mut current.text, &glyph.text);
        }
        if let Some(done) = open.take() {
            close(done, table, (held, &mut listing, &mut spans))?;
        }
        let mut text = String::new();
        append(held, &mut text, &glyph.text)?;
        open = Some(Open {
            bounds: glyph.extent,
            first: index,
            size,
            style,
            text,
        });
        Ok(())
    })?;
    if let Some(done) = open.take() {
        close(done, table, (held, &mut listing, &mut spans))?;
    }
    if !reading_order {
        let count = spans.len();
        let halvings = count.checked_ilog2().map_or(0, |log| log.saturating_add(1));
        let comparisons = u64::try_from(count).unwrap_or(u64::MAX);
        job.spend(comparisons.saturating_mul(u64::from(halvings)))?;
        spans.sort_unstable_by_key(|span| span.0);
    }
    let mut found = Vec::new();
    held.reserve(&mut found, spans.len(), OPERATION)?;
    found.extend(spans.into_iter().map(|span| span.1));
    Ok(found)
}

/// The spans of the page `target`, line by line in reading order where `reading_order`, else by
/// their first character in content order; their bytes in `held`.
///
/// # Errors
///
/// As [`characters::list`], for [`Page::text`](crate::page::Page::text).
pub(crate) fn list(
    target: &Subject<'_>,
    reading_order: bool,
    held: &mut Held,
) -> Result<Vec<TextSpan>, PdfError> {
    let bounds = Bounds::default();
    let start = work_limit(target.store.objects(OPERATION), 0);
    let pace = Pace::new(&bounds, target.overlay, None, (start, OPERATION));
    // Holds the characters while they are grouped.
    let mut scratch = held.hold(0, OPERATION)?;
    characters::walked(
        target,
        (&bounds, &pace),
        (&mut scratch, true, true),
        |job, _blocks, glyphs, styles, kept| {
            let all = Styles::default();
            cut(
                job,
                (glyphs, styles.unwrap_or(&all)),
                reading_order,
                (kept, held),
            )
        },
    )
}
