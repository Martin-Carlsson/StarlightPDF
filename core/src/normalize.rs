//! Normalization Form KC (UAX #15), of Unicode 16.0.

#[cfg(test)]
mod tests;

use crate::pull::number;

/// Every code point, as sorted runs of one `Canonical_Combining_Class`, 4 bytes each: the run's first code point,
/// big-endian in 3 bytes, then its class.
static CLASSES: &[u8] = include_bytes!("../data/unicode/combining-class.bin");

/// The primary composites but Hangul syllables, sorted by what they compose, 9 bytes each: the two characters
/// composed, then the composite; code points of three big-endian bytes.
static COMPOSITES: &[u8] = include_bytes!("../data/unicode/composites.bin");

/// Every code point, as sorted runs whose full compatibility decompositions are as long, 6 bytes each.
///
/// They are the run's first code point, big-endian in 3 bytes; the code points before its decompositions in
/// [`MAPPINGS`], in 2; and those of each, none where a character has none or is a Hangul syllable.
static DECOMPOSITIONS: &[u8] = include_bytes!("../data/unicode/decompositions.bin");

/// The first leading consonant (Unicode 16.0, 3.12, as the constants below).
const LEAD: u32 = 0x1100;

/// The leading consonants.
const LEADS: u32 = 19;

/// The decompositions, joined: code points of three big-endian bytes.
static MAPPINGS: &[u8] = include_bytes!("../data/unicode/decomposition-mappings.bin");

/// The first Hangul syllable.
const SYLLABLE: u32 = 0xac00;

/// The Hangul syllables.
const SYLLABLES: u32 = 11_172;

/// The code point before the first trailing consonant.
const TAIL: u32 = 0x11a7;

/// The trailing consonants, and none.
const TAILS: u32 = 28;

/// The first vowel.
const VOWEL: u32 = 0x1161;

/// The vowels.
const VOWELS: u32 = 21;

/// The `Canonical_Combining_Class` of `character`.
pub(crate) fn combining_class(character: char) -> u8 {
    run::<4>(CLASSES, character).map_or(0, |&[_, _, _, class]| class)
}

/// The primary composite of `first` and `second`.
pub(crate) fn compose(first: char, second: char) -> Option<char> {
    let (one, two) = (u32::from(first), u32::from(second));
    if let Some(made) = syllable(one, two) {
        return Some(made);
    }
    let (known, _) = COMPOSITES.as_chunks::<9>();
    let found = known.binary_search_by_key(&(one, two), |&[ref pair @ .., _, _, _]| {
        let (left, right) = pair.split_at(3);
        (number(left), number(right))
    });
    let &[_, _, _, _, _, _, ref composite @ ..] = known.get(found.ok()?)?;
    char::from_u32(number(composite))
}

/// `text` in Normalization Form KC.
pub(crate) fn composition<I>(text: I) -> Vec<char>
where
    I: Iterator<Item = char>,
{
    let mut parts: Vec<(u8, char)> = text
        .flat_map(decomposition)
        .map(|part| (combining_class(part), part))
        .collect();
    // The canonical ordering: characters of a class but 0 sort, stably, up to the next of class 0.
    for marked in parts.chunk_by_mut(|_, next| next.0 != 0) {
        marked.sort_by_key(|part| part.0);
    }
    let mut composed: Vec<char> = Vec::with_capacity(parts.len());
    let mut starter = None;
    let mut before = 0;
    for (class, part) in parts {
        // Not blocked from the starter (D115).
        if (before == 0 || before < class)
            && let Some(kept) = starter.and_then(|at: usize| composed.get_mut(at))
            && let Some(made) = compose(*kept, part)
        {
            *kept = made;
            continue;
        }
        if class == 0 {
            starter = Some(composed.len());
        }
        before = class;
        composed.push(part);
    }
    composed
}

/// The full compatibility decomposition of `character`: itself where it has none.
pub(crate) fn decomposition(character: char) -> impl Iterator<Item = char> {
    let mapped = mapping(character).unwrap_or_default();
    let own = if mapped.is_empty() {
        jamo(character).unwrap_or([Some(character), None, None])
    } else {
        [None; 3]
    };
    let codes = mapped
        .iter()
        .filter_map(|code| char::from_u32(number(code)));
    own.into_iter().flatten().chain(codes)
}

/// The consonants and vowel of `character`, a Hangul syllable.
fn jamo(character: char) -> Option<[Option<char>; 3]> {
    let index = within(u32::from(character), SYLLABLE, SYLLABLES)?;
    let (block, tail) = (index.checked_div(TAILS)?, index.checked_rem(TAILS)?);
    let (lead, vowel) = (block.checked_div(VOWELS)?, block.checked_rem(VOWELS)?);
    let part = |base: u32, offset: u32| char::from_u32(base.saturating_add(offset));
    let last = part(TAIL, tail).filter(|_| tail > 0);
    Some([part(LEAD, lead), part(VOWEL, vowel), last])
}

/// The decomposition [`DECOMPOSITIONS`] gives `character`.
fn mapping(character: char) -> Option<&'static [[u8; 3]]> {
    let &[ref first @ .., high, low, length] = run::<6>(DECOMPOSITIONS, character)?;
    let before = u32::from(character).saturating_sub(number(first));
    let skipped = before.saturating_mul(u32::from(length));
    let start = usize::try_from(number(&[high, low]).saturating_add(skipped)).ok()?;
    let (codes, _) = MAPPINGS.as_chunks::<3>();
    codes.get(start..start.saturating_add(usize::from(length)))
}

/// `text` in Normalization Form KC.
pub(crate) fn nfkc(text: &str) -> String {
    composition(text.chars()).into_iter().collect()
}

/// The run of `table`, sorted by the code point each starts with in 3 bytes, that holds `character`.
fn run<const SIZE: usize>(table: &'static [u8], character: char) -> Option<&'static [u8; SIZE]> {
    let (runs, _) = table.as_chunks::<SIZE>();
    let after = runs.partition_point(|known| {
        let first = known.first_chunk::<3>();
        first.is_some_and(|code| number(code) <= u32::from(character))
    });
    runs.get(..after)?.last()
}

/// The Hangul syllable of `first` and `second`.
fn syllable(first: u32, second: u32) -> Option<char> {
    let code = if let Some(lead) = within(first, LEAD, LEADS) {
        let vowel = within(second, VOWEL, VOWELS)?;
        let block = lead.saturating_mul(VOWELS).saturating_add(vowel);
        SYLLABLE.saturating_add(block.saturating_mul(TAILS))
    } else {
        let index = within(first, SYLLABLE, SYLLABLES)?;
        let tail = within(second, TAIL, TAILS)?;
        if tail == 0 || index.checked_rem(TAILS)? != 0 {
            return None;
        }
        first.saturating_add(tail)
    };
    char::from_u32(code)
}

/// How far `code` is into the `count` code points from `base`.
fn within(code: u32, base: u32, count: u32) -> Option<u32> {
    code.checked_sub(base).filter(|offset| *offset < count)
}
