//! Glyphs in context, plain and chained (OpenType 1.9.1, `SequenceContext`, `ChainedSequenceContext`).

use crate::embedding::spend;
use crate::font_program::shape::tables::{
    Check, below, class, classed, covered, covers, each, entry, offset,
};
use crate::font_program::shape::{Flaw, Lookup, SEARCH_WORK, Walk};
use crate::font_program::short;
use crate::pull::number;
use crate::store::Objects;
use crate::{ErrorCode, PdfError};

/// Lookups inside each other.
const DEPTH: usize = 64;

/// The work of applying the lookups of a context that matches, beside theirs.
const MATCH_WORK: u64 = 16;

/// Glyphs in context and the lookups that apply there; each part lists 16-bit values.
struct Rule<'font> {
    /// The glyphs after it.
    after: &'font [u8],
    /// Those before it, the nearest first.
    before: &'font [u8],
    /// Its own.
    inside: &'font [u8],
    /// Its `SequenceLookupRecord`s.
    records: &'font [u8],
}

impl<'font> Rule<'font> {
    /// The rule at `at`, of a chained context or not; its own glyphs count `less` more than it lists.
    fn read(data: &'font [u8], at: usize, (chained, less): (bool, u16)) -> Option<Self> {
        let (rule, count, start) = if chained {
            let (before, own) = list(data, at, 0)?;
            let (inside, next) = list(data, own, less)?;
            let (after, end) = list(data, next, 0)?;
            ((before, inside, after), end, end.checked_add(2)?)
        } else {
            let first = at.checked_add(4)?;
            let end = entry(first, short(data, at)?.checked_sub(less)?, 2);
            let inside = data.get(first..end)?;
            ((&[][..], inside, &[][..]), at.checked_add(2)?, end)
        };
        let (before, inside, after) = rule;
        let records = data.get(start..entry(start, short(data, count)?, 4))?;
        // One has a glyph at least.
        (less > 0 || !inside.is_empty()).then_some(Self {
            after,
            before,
            inside,
            records,
        })
    }
}

/// What the values of a list are.
#[derive(Clone, Copy)]
pub(super) enum Values<'font> {
    /// Classes of a `ClassDef` table, each 0 where that is empty.
    Class(&'font [u8]),
    /// Offsets in a table to Coverage tables.
    Coverage(&'font [u8]),
    /// Glyphs.
    Glyph,
}

impl Values<'_> {
    /// Whether `value` stands for `glyph`.
    fn holds(self, value: [u8; 2], glyph: u16) -> bool {
        match self {
            Self::Class(classes) => u32::from(class(classes, glyph)) == number(&value),
            Self::Coverage(data) => short(&value, 0)
                .and_then(|at| data.get(usize::from(at)..))
                .is_some_and(|table| covered(table, glyph).is_some()),
            Self::Glyph => u32::from(glyph) == number(&value),
        }
    }
}

/// Applies the subtable `data` of `lookup` to the glyph at `at`: where the next glyph to look at
/// lies, none where it does not match.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] out of work or past [`DEPTH`].
pub(super) fn apply<'font>(
    walk: &mut Walk<'_, 'font>,
    (lookup, data): (&Lookup<'font>, &'font [u8]),
    at: usize,
    chained: bool,
) -> Result<Option<usize>, PdfError> {
    let Some(glyph) = walk.glyph(at) else {
        return Ok(None);
    };
    if short(data, 0) == Some(3) {
        let Some(rule) = Rule::read(data, 2, (chained, 0)) else {
            return Ok(None);
        };
        let Some((first, rest)) = rule.inside.split_first_chunk::<2>() else {
            return Ok(None);
        };
        let values = Values::Coverage(data);
        return if values.holds(*first, glyph) {
            follow(walk, lookup, (at, rest), (&rule, [values; 3]))
        } else {
            Ok(None)
        };
    }
    let Some((values, set)) = chosen(data, glyph, chained) else {
        return Ok(None);
    };
    for index in 0..short(set, 0).unwrap_or(0) {
        spend(walk.objects, 1)?;
        let rule = below(set, entry(2, index, 2)).and_then(|own| Rule::read(own, 0, (chained, 1)));
        if let Some(found) = rule {
            let next = follow(walk, lookup, (at, found.inside), (&found, values))?;
            if next.is_some() {
                return Ok(next);
            }
        }
    }
    Ok(None)
}

/// Checks the subtable `data`.
///
/// # Errors
///
/// [`Flaw::Damaged`] for a damaged one, [`Flaw::Failed`] out of work.
pub(super) fn check(objects: Objects<'_>, data: &[u8], chained: bool) -> Result<(), Flaw> {
    if short(data, 0) == Some(3) {
        let rule = Rule::read(data, 2, (chained, 0)).ok_or(Flaw::Damaged)?;
        return [rule.before, rule.inside, rule.after]
            .into_iter()
            .try_for_each(|part| covering(objects, data, part));
    }
    covers(below(data, 2).ok_or(Flaw::Damaged)?)?;
    let (values, place) = kinds(data, chained).ok_or(Flaw::Damaged)?;
    for value in values {
        if let Values::Class(own) = value
            && !own.is_empty()
        {
            classed(own)?;
        }
    }
    let ruled: Check<'_> = &|own| {
        Rule::read(own, 0, (chained, 1))
            .map(|_rule| ())
            .ok_or(Flaw::Damaged)
    };
    each(objects, data, (place, true), &|set| {
        each(objects, set, (0, false), ruled)
    })
}

/// What the values of the rules of `data`, not of format 3, are, and its rules for `glyph`.
fn chosen(data: &[u8], glyph: u16, chained: bool) -> Option<([Values<'_>; 3], &[u8])> {
    let index = covered(below(data, 2)?, glyph)?;
    let (values, place) = kinds(data, chained)?;
    let [_, own, _] = values;
    let set = if let Values::Class(classes) = own {
        class(classes, glyph)
    } else {
        index
    };
    let start = place.checked_add(2)?;
    let sets = (set < short(data, place)?).then(|| below(data, entry(start, set, 2)));
    Some((values, sets??))
}

/// Checks the Coverage tables whose offsets in `data` are `list`.
///
/// # Errors
///
/// [`Flaw::Damaged`] for a damaged one, [`Flaw::Failed`] out of work.
pub(super) fn covering(objects: Objects<'_>, data: &[u8], list: &[u8]) -> Result<(), Flaw> {
    for value in list.as_chunks::<2>().0 {
        spend(objects, 1)?;
        let at = short(value, 0).filter(|start| *start != 0);
        let table = at.and_then(|start| data.get(usize::from(start)..));
        covers(table.ok_or(Flaw::Damaged)?)?;
    }
    Ok(())
}

/// Applies the lookups of `rule` where `rest` follows the glyph at `at` in its context, as `values`
/// say, with the flags of `lookup`: where the next glyph to look at lies, none where it does not.
///
/// # Errors
///
/// As [`apply`].
fn follow<'font>(
    walk: &mut Walk<'_, 'font>,
    lookup: &Lookup<'font>,
    (at, rest): (usize, &[u8]),
    (rule, [before, inside, after]): (&Rule<'font>, [Values<'font>; 3]),
) -> Result<Option<usize>, PdfError> {
    let mut places = Vec::new();
    let mut note = |place| places.push(place);
    let Some(last) = matched(walk, lookup, (at, false), (inside, rest), &mut note)? else {
        return Ok(None);
    };
    if !places.iter().all(|place| walk.takes(*place)) {
        return Ok(None);
    }
    let around = [
        (at, true, before, rule.before),
        (last, false, after, rule.after),
    ];
    for (from, back, kind, list) in around {
        if matched(walk, lookup, (from, back), (kind, list), &mut |_place| {})?.is_none() {
            return Ok(None);
        }
    }
    if walk.frames.len() >= DEPTH {
        return Err(PdfError::new(
            ErrorCode::LimitExceeded,
            walk.objects.operation(),
        ));
    }
    spend(walk.objects, MATCH_WORK)?;
    places.insert(0, at);
    walk.frames.push(places);
    for record in rule.records.as_chunks::<4>().0 {
        spend(walk.objects, 1)?;
        let place = short(record, 0)
            .and_then(|index| walk.frames.last()?.get(usize::from(index)))
            .copied();
        let (Some(from), Some(index)) = (place, short(record, 2)) else {
            continue;
        };
        if let Some(inner) = walk.lookup(index)? {
            let _next = walk.apply(&inner, from)?;
        }
    }
    let left = walk.frames.pop();
    Ok(left.and_then(|own| Some(walk.past(*own.last()?))))
}

/// What the values before, in and after a rule's glyphs are, of format 1 or 2, and where the count
/// of its rule sets lies.
fn kinds(data: &[u8], chained: bool) -> Option<([Values<'_>; 3], usize)> {
    match short(data, 0)? {
        1 => Some(([Values::Glyph; 3], 4)),
        2 if chained => {
            let [before, after] = [4, 8].map(|at| offset(data, at));
            let around = [before.ok()?, after.ok()?];
            let [ahead, behind] = around.map(|table| Values::Class(table.unwrap_or_default()));
            Some(([ahead, Values::Class(below(data, 6)?), behind], 10))
        }
        2 => Some(([Values::Class(below(data, 4)?); 3], 6)),
        _ => None,
    }
}

/// The values listed after their count at `at`, `less` than that, and the position past them.
pub(super) fn list(data: &[u8], at: usize, less: u16) -> Option<(&[u8], usize)> {
    let start = at.checked_add(2)?;
    let end = entry(start, short(data, at)?.checked_sub(less)?, 2);
    Some((data.get(start..end)?, end))
}

/// Whether the glyphs after, or going `back` before, the one at `from` are those `list` gives, as
/// `values` says, but for those `lookup` ignores: where the last lies, `note` given each.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] out of work.
pub(super) fn matched(
    walk: &Walk<'_, '_>,
    lookup: &Lookup<'_>,
    (from, back): (usize, bool),
    (values, list): (Values<'_>, &[u8]),
    note: &mut dyn FnMut(usize),
) -> Result<Option<usize>, PdfError> {
    let mut at = from;
    for value in list.as_chunks::<2>().0 {
        spend(walk.objects, SEARCH_WORK)?;
        let found = walk.beside(lookup, at, back)?;
        let Some(place) = found.filter(|place| {
            walk.glyph(*place)
                .is_some_and(|glyph| values.holds(*value, glyph))
        }) else {
            return Ok(None);
        };
        note(place);
        at = place;
    }
    Ok(Some(at))
}
