//! Glyph substitution (OpenType 1.9.1, GSUB).

use crate::PdfError;
use crate::embedding::spend;
use crate::font_program::shape::sequence::{self, Values, covering, list, matched};
use crate::font_program::shape::tables::{below, covered, covers, each, entry, holds};
use crate::font_program::shape::{Flaw, Lookup, Walk};
use crate::font_program::short;
use crate::store::Objects;

/// A subtable of `ReverseChainSingleSubstFormat1`.
struct Reverse<'font> {
    /// The offsets of the Coverage tables of the glyphs after.
    after: &'font [u8],
    /// Of those before, the nearest first.
    before: &'font [u8],
    /// What it substitutes by.
    substitutes: &'font [u8],
}

impl<'font> Reverse<'font> {
    /// The subtable `data`.
    fn read(data: &'font [u8]) -> Option<Self> {
        let (before, next) = list(data, 4, 0)?;
        let (after, end) = list(data, next, 0)?;
        let (substitutes, _) = list(data, end, 0)?;
        (short(data, 0)? == 1).then_some(Self {
            after,
            before,
            substitutes,
        })
    }
}

/// Applies the subtable `data` of `lookup` to the glyph at `at`: where the next glyph to look at
/// lies, none where it does not apply.
///
/// # Errors
///
/// As [`sequence::apply`].
pub(super) fn apply<'font>(
    walk: &mut Walk<'_, 'font>,
    (lookup, data): (&Lookup<'font>, &'font [u8]),
    at: usize,
) -> Result<Option<usize>, PdfError> {
    if let 5 | 6 = lookup.kind {
        return sequence::apply(walk, (lookup, data), at, lookup.kind == 6);
    }
    let Some(glyph) = walk.glyph(at) else {
        return Ok(None);
    };
    let Some(index) = below(data, 2).and_then(|table| covered(table, glyph)) else {
        return Ok(None);
    };
    // That of `data` for the glyph.
    let own = short(data, 4)
        .filter(|count| index < *count)
        .and_then(|_count| below(data, entry(6, index, 2)));
    let to = match lookup.kind {
        1 if short(data, 0) == Some(1) => {
            short(data, 4).map(|difference| glyph.wrapping_add(difference))
        }
        1 => short(data, 4)
            .filter(|count| index < *count)
            .and_then(|_count| short(data, entry(6, index, 2))),
        3 => own
            .filter(|set| short(set, 0) > Some(0))
            .and_then(|set| short(set, 2)),
        8 => reversed(walk, (lookup, data), at, index)?,
        _ => {
            return match own {
                Some(set) if lookup.kind == 2 => several(walk, set, at),
                Some(set) => joined(walk, (lookup, set), at),
                None => Ok(None),
            };
        }
    };
    let Some(found) = to else {
        return Ok(None);
    };
    if !walk.selects(found)? {
        return Ok(None);
    }
    let past = walk.past(at);
    walk.put(at..past, &[found])?;
    Ok(Some(past))
}

/// Checks the subtable `data` of a lookup of type `kind`.
///
/// # Errors
///
/// [`Flaw::Damaged`] for a damaged one, [`Flaw::Failed`] out of work.
pub(super) fn check(objects: Objects<'_>, data: &[u8], kind: u16) -> Result<(), Flaw> {
    if let 5 | 6 = kind {
        return sequence::check(objects, data, kind == 6);
    }
    covers(below(data, 2).ok_or(Flaw::Damaged)?)?;
    match (kind, short(data, 0)) {
        (1, Some(1)) => short(data, 4).map(|_difference| ()).ok_or(Flaw::Damaged),
        (1, Some(2)) => holds(data, 4, 2),
        (2, Some(1)) => each(objects, data, (4, false), &|own| {
            // A sequence has a glyph at least.
            if short(own, 0) == Some(0) {
                return Err(Flaw::Damaged);
            }
            holds(own, 0, 2)
        }),
        (3, Some(1)) => each(objects, data, (4, false), &|own| holds(own, 0, 2)),
        (4, Some(1)) => each(objects, data, (4, false), &|set| {
            each(objects, set, (0, false), &|own| {
                list(own, 2, 1).map(|_components| ()).ok_or(Flaw::Damaged)
            })
        }),
        (8, Some(1)) => {
            let found = Reverse::read(data).ok_or(Flaw::Damaged)?;
            covering(objects, data, found.before)?;
            covering(objects, data, found.after)
        }
        _ => Err(Flaw::Damaged),
    }
}

/// Joins the glyph at `at` and those after it into the first ligature of `set` that they make, as
/// [`apply`] gives.
///
/// None forms over a glyph `lookup` ignores, whose text would then be out of order.
///
/// # Errors
///
/// As [`Walk::carries`] and [`Walk::selects`].
fn joined(
    walk: &mut Walk<'_, '_>,
    (lookup, set): (&Lookup<'_>, &[u8]),
    at: usize,
) -> Result<Option<usize>, PdfError> {
    for index in 0..short(set, 0).unwrap_or(0) {
        spend(walk.objects, 1)?;
        let own = below(set, entry(2, index, 2));
        let Some((ligature, (components, _))) =
            own.and_then(|table| Some((short(table, 0)?, list(table, 2, 1)?)))
        else {
            continue;
        };
        let mut end = walk.past(at);
        let mut whole = true;
        for component in components.as_chunks::<2>().0 {
            whole = walk.shows(lookup, end)
                && walk.takes(end)
                && walk.glyph(end) == short(component, 0);
            if !whole {
                break;
            }
            spend(walk.objects, 1)?;
            end = walk.past(end);
        }
        if whole && walk.carries(at..end)? && walk.selects(ligature)? {
            walk.put(at..end, &[ligature])?;
            return Ok(Some(end));
        }
    }
    Ok(None)
}

/// What the `ReverseChainSingleSubst` `data` of `lookup` substitutes the glyph at `at`, of `index` in
/// its Coverage, by.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) out of work.
fn reversed(
    walk: &Walk<'_, '_>,
    (lookup, data): (&Lookup<'_>, &[u8]),
    at: usize,
    index: u16,
) -> Result<Option<u16>, PdfError> {
    let Some(own) = Reverse::read(data) else {
        return Ok(None);
    };
    for (back, offsets) in [(true, own.before), (false, own.after)] {
        let sequence = (Values::Coverage(data), offsets);
        if matched(walk, lookup, (at, back), sequence, &mut |_place| {})?.is_none() {
            return Ok(None);
        }
    }
    Ok(short(own.substitutes, entry(0, index, 2)))
}

/// Splits the glyph at `at` into those of `sequence`, where it has a character for each, as
/// [`apply`] gives.
///
/// # Errors
///
/// As [`Walk::selects`].
fn several(walk: &mut Walk<'_, '_>, sequence: &[u8], at: usize) -> Result<Option<usize>, PdfError> {
    let past = walk.past(at);
    let Some((listed, _)) = list(sequence, 0, 0) else {
        return Ok(None);
    };
    let parts = listed.as_chunks::<2>().0;
    if parts.len() > past.saturating_sub(at) {
        return Ok(None);
    }
    spend(walk.objects, u64::from(short(sequence, 0).unwrap_or(0)))?;
    let glyphs: Vec<u16> = parts.iter().filter_map(|part| short(part, 0)).collect();
    if glyphs.is_empty() {
        return Ok(None);
    }
    for glyph in &glyphs {
        if !walk.selects(*glyph)? {
            return Ok(None);
        }
    }
    walk.put(at..past, &glyphs)?;
    Ok(Some(past))
}
