//! The `kern` table, version 0 (OpenType 1.9.1, kern).

use crate::PdfError;
use crate::embedding::spend;
use crate::font_program::shape::tables::sought;
use crate::font_program::shape::{Flaw, SEARCH_WORK, Walk};
use crate::font_program::{field, short};
use crate::store::Objects;

/// The coverage of a subtable of format 0 that moves glyphs along horizontal text by no minimum, but
/// for [`REPLACES`].
const HORIZONTAL: u16 = 1;

/// The bytes of a pair.
const PAIR: usize = 6;

/// The bit of a subtable's coverage that says it replaces what those before it give.
const REPLACES: u16 = 8;

/// The pairs of a subtable, sorted, and whether it replaces what those before it give.
type Pairs<'font> = (&'font [u8], bool);

/// Moves the glyphs of `walk`, drawn from the last to the first where `leftward`, by the pairs of `tables`,
/// each of a left-hand glyph and a right-hand one.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) out of work.
pub(super) fn apply(
    walk: &mut Walk<'_, '_>,
    tables: &[Pairs<'_>],
    leftward: bool,
) -> Result<(), PdfError> {
    let mut at = 0;
    while let Some(first) = walk.glyph(at) {
        let next = walk.past(at);
        let Some(second) = walk.glyph(next) else {
            break;
        };
        let (left, pair) = if leftward {
            (next, [second, first])
        } else {
            (at, [first, second])
        };
        let [high, low] = pair.map(u32::from);
        let wanted = high.wrapping_shl(16) | low;
        let mut moved = 0_i16;
        for &(pairs, replaces) in tables {
            spend(walk.objects, SEARCH_WORK)?;
            let count = pairs.len().checked_div(PAIR).unwrap_or(0);
            let found = sought(count, wanted, &|place| {
                field(pairs, place.checked_mul(PAIR)?, 4)
            });
            let value = found.and_then(|place| {
                short(pairs, place.checked_mul(PAIR)?.checked_add(4)?).map(u16::cast_signed)
            });
            if let Some(own) = value {
                moved = if replaces {
                    own
                } else {
                    moved.saturating_add(own)
                };
            }
        }
        walk.adjust(left, [0, 0, moved]);
        at = next;
    }
    Ok(())
}

/// The subtables of the table `data` that apply.
///
/// # Errors
///
/// [`Flaw::Damaged`] for a damaged table, [`Flaw::Failed`] out of work.
pub(super) fn read<'font>(
    objects: Objects<'_>,
    data: &'font [u8],
) -> Result<Vec<Pairs<'font>>, Flaw> {
    let word = |at| short(data, at).ok_or(Flaw::Damaged);
    if word(0)? != 0 {
        return Err(Flaw::Damaged);
    }
    let mut found = Vec::new();
    let mut at = 4_usize;
    for _ in 0..word(2)? {
        spend(objects, 1)?;
        let header = data
            .get(at..)
            .and_then(|rest| rest.first_chunk::<6>())
            .ok_or(Flaw::Damaged)?;
        let mut length = usize::from(short(header, 2).ok_or(Flaw::Damaged)?);
        let coverage = short(header, 4).ok_or(Flaw::Damaged)?;
        if coverage & !REPLACES == HORIZONTAL {
            let start = at.saturating_add(14);
            let count = usize::from(word(at.saturating_add(6))?);
            let end = count.saturating_mul(PAIR).saturating_add(start);
            let pairs = data.get(start..end).ok_or(Flaw::Damaged)?;
            found.push((pairs, coverage & REPLACES != 0));
            // 16 bits do not count the bytes of more than 10,920 pairs.
            length = length.max(end.saturating_sub(at));
        }
        if length < header.len() {
            return Err(Flaw::Damaged);
        }
        at = at.saturating_add(length);
    }
    let _whole: &[u8] = data.get(..at).ok_or(Flaw::Damaged)?;
    Ok(found)
}
