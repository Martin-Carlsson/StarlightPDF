//! The forms letters that join take (Unicode Standard 16.0, 9.2; Unicode Character Database 16.0,
//! `ArabicShaping.txt`).

use crate::PdfError;
use crate::embedding::spend;
use crate::pull::number;
use crate::store::{Held, Objects};

/// The joining types that join the letter to their left.
const LEFT: [u8; 3] = *b"CDL";

/// The work of each character.
const LETTER_WORK: u64 = 4;

/// The joining types that join the letter to their right.
const RIGHT: [u8; 3] = *b"CDR";

/// Where each run of characters of one joining type starts, in order, a code point of three big-endian bytes, and
/// that type, a letter.
static TYPES: &[u8] = include_bytes!("../../data/unicode/joining-type.bin");

/// The form of a letter.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// Joined to its right.
    Final,
    /// To its left.
    Initial,
    /// To none.
    Isolated,
    /// To both.
    Medial,
}

/// The form each character of the paragraph `text` takes, none where it has no forms; `held` holds them.
///
/// `levels` are theirs before L1. Letters join as displayed, and only in a run of one level (UAX #9, 3.5).
///
/// # Errors
///
/// As [`spend`] and [`Held::reserve`].
pub(crate) fn forms(
    objects: Objects<'_>,
    held: &mut Held,
    (text, levels): (&[char], &[Option<u8>]),
) -> Result<Vec<Option<Form>>, PdfError> {
    let count = u64::try_from(text.len()).unwrap_or(u64::MAX);
    spend(objects, count.saturating_mul(LETTER_WORK))?;
    let mut found: Vec<Option<Form>> = Vec::new();
    held.reserve(&mut found, text.len(), objects.operation())?;
    let mut run = None;
    // The last character of the run that is not transparent, and its type.
    let mut last: Option<(usize, u8)> = None;
    for (at, (&character, own)) in text.iter().zip(levels).enumerate() {
        let Some(level) = *own else {
            found.push(None);
            continue;
        };
        if run != Some(level) {
            run = Some(level);
            last = None;
        }
        let mut sides = [(RIGHT, Form::Final), (LEFT, Form::Initial)];
        if level & 1 == 0 {
            sides.reverse();
        }
        // Towards the character before and the one after: the types that join there, and the form of one that does.
        let [(before, ended), (after, started)] = sides;
        let kind = joining(character);
        let mut form = Form::Isolated;
        if before.contains(&kind)
            && let Some((place, _)) = last.filter(|other| after.contains(&other.1))
        {
            form = ended;
            if let Some(slot) = found.get_mut(place).and_then(Option::as_mut) {
                *slot = if *slot == Form::Isolated {
                    started
                } else {
                    Form::Medial
                };
            }
        }
        found.push(matches!(kind, b'D' | b'L' | b'R').then_some(form));
        if kind != b'T' {
            last = Some((at, kind));
        }
    }
    Ok(found)
}

/// The joining type of `character`.
pub(crate) fn joining(character: char) -> u8 {
    let wanted = u32::from(character);
    let runs = TYPES.as_chunks::<4>().0;
    let passed =
        runs.partition_point(|&[first, middle, end, _]| number(&[first, middle, end]) <= wanted);
    passed
        .checked_sub(1)
        .and_then(|at| runs.get(at))
        .map_or(b'U', |run| run[3])
}
