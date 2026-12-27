//! Glyph positioning (OpenType 1.9.1, GPOS); device and variation tables are ignored.

use crate::PdfError;
use crate::embedding::spend;
use crate::font_program::shape::tables::{
    below, class, classed, covered, covers, each, entry, holds, offset, sought,
};
use crate::font_program::shape::{Flaw, Link, Lookup, Walk, sequence};
use crate::font_program::short;
use crate::store::Objects;

/// Lookup flag `RIGHT_TO_LEFT`: of glyphs in cursive attachment, the last keeps its height.
const LAST_STAYS: u16 = 1;

/// The bits of a value format that name a field.
const NAMED: u16 = 0xFF;

/// A `ValueRecord`, in font units: how far a glyph moves right and up, and how much more it advances.
#[derive(Clone, Copy, Default)]
struct Value([i16; 3]);

impl Value {
    /// That of `format` at `at`.
    fn read(data: &[u8], at: usize, format: u16) -> Option<Self> {
        let mut fields = [0_i16; 3];
        let mut place = at;
        for (field, bit) in fields.iter_mut().zip([1, 2, 4]) {
            if format & bit != 0 {
                *field = short(data, place)?.cast_signed();
                place = place.checked_add(2)?;
            }
        }
        Some(Self(fields))
    }
}

/// The point an Anchor table gives.
fn anchor(data: &[u8]) -> Option<[i32; 2]> {
    Some([short(data, 2)?, short(data, 4)?].map(|value| value.cast_signed().into()))
}

/// Checks the Anchor table `data`.
///
/// # Errors
///
/// [`Flaw::Damaged`] for a damaged one.
fn anchored(data: &[u8]) -> Result<(), Flaw> {
    let length = match short(data, 0) {
        Some(1) => 6,
        Some(2) => 8,
        Some(3) => 10,
        Some(_) | None => return Err(Flaw::Damaged),
    };
    sound(data.len() >= length)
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
    if let 7 | 8 = lookup.kind {
        return sequence::apply(walk, (lookup, data), at, lookup.kind == 8);
    }
    let Some(index) = walk
        .glyph(at)
        .and_then(|glyph| covered(below(data, 2)?, glyph))
    else {
        return Ok(None);
    };
    Ok(match lookup.kind {
        1 => single(walk, data, at, index),
        2 => walk
            .beside(lookup, at, false)?
            .and_then(|second| pair(walk, data, [at, second], index)),
        3 => walk
            .beside(lookup, at, false)?
            .and_then(|second| cursive(walk, (lookup, data), [at, second], index)),
        6 => walk
            .beside(lookup, at, true)?
            .and_then(|base| attached(walk, (data, false), [at, base], index)),
        _ => walk
            .base(at)
            .and_then(|base| attached(walk, (data, lookup.kind == 5), [at, base], index)),
    })
}

/// Places the mark at the first place, of `index` in the mark Coverage of `data`, on the glyph at the
/// second, a ligature where `joined`: as [`apply`] gives.
fn attached(
    walk: &mut Walk<'_, '_>,
    (data, joined): (&[u8], bool),
    [at, base]: [usize; 2],
    index: u16,
) -> Option<usize> {
    let own = covered(below(data, 4)?, walk.glyph(base)?)?;
    let classes = short(data, 6)?;
    let marks = below(data, 8)?;
    let record = entry(2, index, 4);
    let number = (index < short(marks, 0)?).then(|| short(marks, record))??;
    let mark = anchor(below(marks, record.checked_add(2)?)?)?;
    let bases = below(data, 10)?;
    if own >= short(bases, 0)? {
        return None;
    }
    let (anchors, row) = if joined {
        // Its text ends in that of its last component, which the mark follows.
        let components = below(bases, entry(2, own, 2))?;
        (components, short(components, 0)?.checked_sub(1)?)
    } else {
        (bases, own)
    };
    let place = entry(
        entry(2, row, usize::from(classes).checked_mul(2)?),
        number,
        2,
    );
    let point = anchor(below(anchors, place)?)?;
    let [across, up] = [0, 1].map(|axis: usize| {
        let of = |values: &[i32; 2]| values.get(axis).copied().unwrap_or(0_i32);
        of(&point).saturating_sub(of(&mark))
    });
    walk.link(at, Link::Mark(base), [Some(across), Some(up)]);
    Some(walk.past(at))
}

/// Checks the subtable `data` of a lookup of type `kind`.
///
/// # Errors
///
/// [`Flaw::Damaged`] for a damaged one, [`Flaw::Failed`] out of work.
pub(super) fn check(objects: Objects<'_>, data: &[u8], kind: u16) -> Result<(), Flaw> {
    if let 7 | 8 = kind {
        return sequence::check(objects, data, kind == 8);
    }
    covers(below(data, 2).ok_or(Flaw::Damaged)?)?;
    let word = |at| short(data, at).ok_or(Flaw::Damaged);
    match (kind, word(0)?) {
        (1, 1) => sound(width(word(4)?)?.saturating_add(6) <= data.len()),
        (1, 2) => holds(data, 6, width(word(4)?)?),
        (2, 1) => {
            let record = width(word(4)?)?
                .saturating_add(width(word(6)?)?)
                .saturating_add(2);
            each(objects, data, (8, false), &|set| holds(set, 0, record))
        }
        (2, 2) => {
            for at in [8, 10] {
                classed(below(data, at).ok_or(Flaw::Damaged)?)?;
            }
            let record = width(word(4)?)?.saturating_add(width(word(6)?)?);
            let row = usize::from(word(14)?).saturating_mul(record);
            sound(entry(16, word(12)?, row) <= data.len())
        }
        (3, 1) => points(objects, data, (4, 2), word(4)?),
        (4..=6, 1) => {
            covers(below(data, 4).ok_or(Flaw::Damaged)?)?;
            let classes = word(6)?;
            let [marks, bases] = [8, 10].map(|at| below(data, at));
            marking(objects, marks.ok_or(Flaw::Damaged)?, classes)?;
            let on = bases.ok_or(Flaw::Damaged)?;
            if kind == 5 {
                each(objects, on, (0, false), &|own| {
                    points(objects, own, (0, classes), short(own, 0).unwrap_or(0))
                })
            } else {
                points(objects, on, (0, classes), short(on, 0).unwrap_or(0))
            }
        }
        _ => Err(Flaw::Damaged),
    }
}

/// Joins the entry anchor of the glyph at the second place to the exit anchor of that at the first,
/// of `index` in the Coverage of `data`: as [`apply`] gives.
fn cursive(
    walk: &mut Walk<'_, '_>,
    (lookup, data): (&Lookup<'_>, &[u8]),
    [first, second]: [usize; 2],
    index: u16,
) -> Option<usize> {
    let next = covered(below(data, 2)?, walk.glyph(second)?)?;
    let count = short(data, 4)?;
    if index >= count || next >= count {
        return None;
    }
    let [exit, up] = anchor(below(data, entry(8, index, 4))?)?;
    let [entrance, rise] = anchor(below(data, entry(6, next, 4))?)?;
    walk.meet([first, second], [exit, entrance]);
    // The line that joins them goes on at one height.
    let step = up.saturating_sub(rise);
    if lookup.flags & LAST_STAYS == 0 {
        walk.link(second, Link::Cursive(first), [None, Some(step)]);
    } else {
        walk.link(
            first,
            Link::Cursive(second),
            [None, Some(step.saturating_neg())],
        );
    }
    Some(second)
}

/// Checks the `MarkArray` `data` of marks of `classes`.
///
/// # Errors
///
/// [`Flaw::Damaged`] for a damaged one, [`Flaw::Failed`] out of work.
fn marking(objects: Objects<'_>, data: &[u8], classes: u16) -> Result<(), Flaw> {
    for index in 0..short(data, 0).ok_or(Flaw::Damaged)? {
        spend(objects, 1)?;
        let record = entry(2, index, 4);
        sound(short(data, record).is_some_and(|number| number < classes))?;
        anchored(below(data, record.saturating_add(2)).ok_or(Flaw::Damaged)?)?;
    }
    Ok(())
}

/// Adjusts the glyphs at two places, the first of `index` in the Coverage of `data`, where that has
/// them as a pair: as [`apply`] gives.
fn pair(
    walk: &mut Walk<'_, '_>,
    data: &[u8],
    [first, second]: [usize; 2],
    index: u16,
) -> Option<usize> {
    let glyph = walk.glyph(second)?;
    let formats = [short(data, 4)?, short(data, 6)?];
    let [before, after] = formats.map(|format| width(format).unwrap_or(0));
    let both = before.checked_add(after)?;
    let (values, at) = if short(data, 0)? == 1 {
        let set = (index < short(data, 8)?).then(|| below(data, entry(10, index, 2)))??;
        let record = both.checked_add(2)?;
        let found = sought(short(set, 0)?.into(), u32::from(glyph), &|place| {
            let start = place.checked_mul(record)?.checked_add(2)?;
            short(set, start).map(u32::from)
        })?;
        (set, found.checked_mul(record)?.checked_add(4)?)
    } else {
        let row = class(below(data, 8)?, walk.glyph(first)?);
        let column = class(below(data, 10)?, glyph);
        let across = short(data, 14)?;
        if row >= short(data, 12)? || column >= across {
            return None;
        }
        let start = entry(16, row, both.checked_mul(across.into())?);
        (data, entry(start, column, both))
    };
    let [own, other] = formats;
    walk.adjust(first, Value::read(values, at, own)?.0);
    if other == 0 {
        return Some(second);
    }
    walk.adjust(
        second,
        Value::read(values, at.checked_add(before)?, other)?.0,
    );
    Some(walk.past(second))
}

/// Checks the anchors `data` gives offsets to, some null, after two bytes at `at`: so many in each
/// of `rows`.
///
/// # Errors
///
/// [`Flaw::Damaged`] for a damaged one, [`Flaw::Failed`] out of work.
fn points(
    objects: Objects<'_>,
    data: &[u8],
    (at, columns): (usize, u16),
    rows: u16,
) -> Result<(), Flaw> {
    let start = at.saturating_add(2);
    sound(start <= data.len())?;
    let width = usize::from(columns).saturating_mul(2);
    for row in 0..rows {
        spend(objects, columns.max(1).into())?;
        for column in 0..columns {
            let place = entry(entry(start, row, width), column, 2);
            if let Some(table) = offset(data, place)? {
                anchored(table)?;
            }
        }
    }
    Ok(())
}

/// Adjusts the glyph at `at`, of `index` in the Coverage of `data`: as [`apply`] gives.
fn single(walk: &mut Walk<'_, '_>, data: &[u8], at: usize, index: u16) -> Option<usize> {
    let format = short(data, 4)?;
    let place = if short(data, 0)? == 1 {
        6
    } else if index < short(data, 6)? {
        entry(8, index, width(format).ok()?)
    } else {
        return None;
    };
    walk.adjust(at, Value::read(data, place, format)?.0);
    Some(walk.past(at))
}

/// Whether what is checked `holds`.
///
/// # Errors
///
/// [`Flaw::Damaged`] where not.
const fn sound(holds: bool) -> Result<(), Flaw> {
    if holds { Ok(()) } else { Err(Flaw::Damaged) }
}

/// The bytes of a `ValueRecord` of `format`.
///
/// # Errors
///
/// [`Flaw::Damaged`] for a format with a bit no field has.
fn width(format: u16) -> Result<usize, Flaw> {
    sound(format & !NAMED == 0)?;
    let fields = usize::try_from(format.count_ones()).unwrap_or(0);
    Ok(fields.saturating_mul(2))
}
