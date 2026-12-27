//! What layout tables share: offsets, Coverage and `ClassDef` tables, and `GDEF` (OpenType 1.9.1).

use core::cmp::Ordering;

use crate::embedding::spend;
use crate::font_program::shape::Flaw;
use crate::font_program::{field, short, size};
use crate::pull::number;
use crate::store::Objects;

/// The class of a mark in a `GlyphClassDef`.
pub(super) const MARK: u16 = 3;

/// What checks a table.
pub(super) type Check<'checking> = &'checking dyn Fn(&[u8]) -> Result<(), Flaw>;

/// A `GDEF` table; a part it lacks is empty.
#[derive(Clone, Copy)]
pub(super) struct Classes<'font> {
    /// Its `GlyphClassDef`.
    glyphs: &'font [u8],
    /// Its `MarkAttachClassDef`.
    marks: &'font [u8],
    /// Its `MarkGlyphSets`.
    sets: &'font [u8],
}

impl<'font> Classes<'font> {
    /// The class of `glyph` and its mark attachment class.
    pub(super) fn of(self, glyph: u16) -> [u16; 2] {
        [self.glyphs, self.marks].map(|data| class(data, glyph))
    }

    /// The table `data`.
    ///
    /// # Errors
    ///
    /// [`Flaw::Damaged`] for a damaged one, [`Flaw::Failed`] out of work.
    pub(super) fn read(objects: Objects<'_>, data: &'font [u8]) -> Result<Self, Flaw> {
        let [Some(1), Some(minor)] = [0, 2].map(|at| short(data, at)) else {
            return Err(Flaw::Damaged);
        };
        let found = Self {
            glyphs: offset(data, 4)?.unwrap_or_default(),
            marks: offset(data, 10)?.unwrap_or_default(),
            sets: if minor < 2 {
                &[]
            } else {
                offset(data, 12)?.unwrap_or_default()
            },
        };
        for own in [found.glyphs, found.marks] {
            if !own.is_empty() {
                classed(own)?;
            }
        }
        if !found.sets.is_empty() {
            let count = short(found.sets, 2).filter(|_count| short(found.sets, 0) == Some(1));
            for index in 0..count.ok_or(Flaw::Damaged)? {
                spend(objects, 1)?;
                covers(found.set(index).ok_or(Flaw::Damaged)?)?;
            }
        }
        Ok(found)
    }

    /// The Coverage table of the set of marks at `index`.
    pub(super) fn set(self, index: u16) -> Option<&'font [u8]> {
        if index >= short(self.sets, 2)? {
            return None;
        }
        let at = field(self.sets, entry(4, index, 4), 4)?;
        self.sets.get(size(at)..)
    }
}

/// The table at the `Offset16` that `data` holds at `at`; none for a null one too.
pub(super) fn below(data: &[u8], at: usize) -> Option<&[u8]> {
    offset(data, at).ok()?
}

/// The class a `ClassDef` table gives `glyph`, 0 where none.
pub(super) fn class(data: &[u8], glyph: u16) -> u16 {
    let found = match short(data, 0) {
        Some(1) => short(data, 2)
            .and_then(|first| glyph.checked_sub(first))
            .filter(|index| short(data, 4).is_some_and(|count| *index < count))
            .and_then(|index| short(data, entry(6, index, 2))),
        Some(2) => ranged(data, glyph).map(|(_, value)| value),
        Some(_) | None => None,
    };
    found.unwrap_or(0)
}

/// Checks a `ClassDef` table.
///
/// # Errors
///
/// [`Flaw::Damaged`] for a damaged one.
pub(super) fn classed(data: &[u8]) -> Result<(), Flaw> {
    match short(data, 0) {
        Some(1) => holds(data, 4, 2),
        Some(2) => holds(data, 2, 6),
        Some(_) | None => Err(Flaw::Damaged),
    }
}

/// The index a Coverage table gives `glyph`.
pub(super) fn covered(data: &[u8], glyph: u16) -> Option<u16> {
    match short(data, 0)? {
        1 => {
            let glyphs = data.get(4..entry(4, short(data, 2)?, 2))?;
            let found = glyphs
                .as_chunks::<2>()
                .0
                .binary_search_by_key(&u32::from(glyph), |own| number(own));
            u16::try_from(found.ok()?).ok()
        }
        2 => {
            let (past, first) = ranged(data, glyph)?;
            first.checked_add(past)
        }
        _ => None,
    }
}

/// Checks a Coverage table.
///
/// # Errors
///
/// [`Flaw::Damaged`] for a damaged one.
pub(super) fn covers(data: &[u8]) -> Result<(), Flaw> {
    match short(data, 0) {
        Some(1) => holds(data, 2, 2),
        Some(2) => holds(data, 2, 6),
        Some(_) | None => Err(Flaw::Damaged),
    }
}

/// Checks by `check` each table an array in `data` gives an `Offset16` to, its count at `at`; a null
/// one is damaged unless it `may` be.
///
/// # Errors
///
/// As `check`, [`Flaw::Damaged`] for a damaged offset, [`Flaw::Failed`] out of work.
pub(super) fn each(
    objects: Objects<'_>,
    data: &[u8],
    (at, may): (usize, bool),
    check: Check<'_>,
) -> Result<(), Flaw> {
    let start = at.saturating_add(2);
    for index in 0..short(data, at).ok_or(Flaw::Damaged)? {
        spend(objects, 1)?;
        match offset(data, entry(start, index, 2))? {
            Some(table) => check(table)?,
            None if may => {}
            None => return Err(Flaw::Damaged),
        }
    }
    Ok(())
}

/// Where the entry at `index`, of `width` bytes as each, lies in an array at `at`.
pub(super) fn entry(at: usize, index: u16, width: usize) -> usize {
    usize::from(index).saturating_mul(width).saturating_add(at)
}

/// Checks that `data` holds the array that starts with its count, at `at`, of entries of `width`
/// bytes.
///
/// # Errors
///
/// [`Flaw::Damaged`] where not.
pub(super) fn holds(data: &[u8], at: usize, width: usize) -> Result<(), Flaw> {
    let end = short(data, at).map(|count| entry(at.saturating_add(2), count, width));
    if end.is_some_and(|past| past <= data.len()) {
        Ok(())
    } else {
        Err(Flaw::Damaged)
    }
}

/// The table at the `Offset16` that `data` holds at `at`; none for a null one.
///
/// # Errors
///
/// [`Flaw::Damaged`] for one past the end.
pub(super) fn offset(data: &[u8], at: usize) -> Result<Option<&[u8]>, Flaw> {
    let start = usize::from(short(data, at).ok_or(Flaw::Damaged)?);
    if start == 0 {
        return Ok(None);
    }
    data.get(start..)
        .filter(|table| !table.is_empty())
        .map(Some)
        .ok_or(Flaw::Damaged)
}

/// How far `glyph` lies in its range of a Coverage or `ClassDef` table of format 2, and that
/// range's value.
fn ranged(data: &[u8], glyph: u16) -> Option<(u16, u16)> {
    let ranges = data
        .get(4..entry(4, short(data, 2)?, 6))?
        .as_chunks::<6>()
        .0;
    let found = ranges.binary_search_by(|range| {
        if short(range, 0) > Some(glyph) {
            Ordering::Greater
        } else if short(range, 2) < Some(glyph) {
            Ordering::Less
        } else {
            Ordering::Equal
        }
    });
    let range = ranges.get(found.ok()?)?;
    let past = glyph.checked_sub(short(range, 0)?)?;
    Some((past, short(range, 4)?))
}

/// Which of `count` entries, sorted by what `key` gives of each, has `wanted`.
pub(super) fn sought(
    count: usize,
    wanted: u32,
    key: &dyn Fn(usize) -> Option<u32>,
) -> Option<usize> {
    let (mut from, mut to) = (0, count);
    while from < to {
        let middle = from.midpoint(to);
        match key(middle)?.cmp(&wanted) {
            Ordering::Less => from = middle.saturating_add(1),
            Ordering::Equal => return Some(middle),
            Ordering::Greater => to = middle,
        }
    }
    None
}
