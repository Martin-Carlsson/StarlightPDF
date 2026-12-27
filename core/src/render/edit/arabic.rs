//! The forms Arabic letters take beside each other (Unicode 16.0, 9.2).

use crate::PdfError;
use crate::font_program::script;
use crate::pull::number;
use crate::render::bidi::{self, Class};
use crate::render::grouping::push;
use crate::render::job::Job;
use crate::store::Held;

/// The letters that make a ligature with U+0644 before them: those of the joining group `Alef`.
const ALEFS: [char; 10] = [
    '\u{622}', '\u{623}', '\u{625}', '\u{627}', '\u{671}', '\u{672}', '\u{673}', '\u{675}',
    '\u{773}', '\u{774}',
];

/// Each presentation form but those with a space, in order, 16 bytes each.
///
/// They are it, 1 where it joins the letter before and 2 more the one after, and its letters, then zeros; code
/// points of three big-endian bytes.
static FORMS: &[u8] = include_bytes!("../../../data/unicode/presentation-forms.bin");

/// The letters a form has at most.
pub(super) const LETTERS: usize = 4;

/// Where each run of characters of one `Joining_Type` starts, in order, a code point of three big-endian bytes,
/// and that type's letter.
static TYPES: &[u8] = include_bytes!("../../../data/unicode/joining-type.bin");

/// The work of finding a form.
pub(super) const WORK: u64 = 64;

/// Whether a character joins the one before it and the one after.
pub(super) type Joined = [bool; 2];

/// The presentation form of `letters` where they are `joined`.
pub(super) fn form(letters: &[char], joined: Joined) -> Option<char> {
    let [before, after] = joined.map(u8::from);
    let mut wanted = [0; 13];
    let (kind, rest) = wanted.split_first_mut()?;
    *kind = before.saturating_add(after.saturating_mul(2));
    if letters.is_empty() || letters.len() > LETTERS {
        return None;
    }
    for (slot, letter) in rest.as_chunks_mut::<3>().0.iter_mut().zip(letters) {
        let code = u32::from(*letter);
        *slot = [16_u32, 8, 0]
            .map(|shift| u8::try_from(code.wrapping_shr(shift) & 0xff).unwrap_or_default());
    }
    let mut forms = FORMS.as_chunks::<16>().0.iter();
    let &[ref own @ .., _, _, _, _, _, _, _, _, _, _, _, _, _] =
        forms.find(|record| record.ends_with(&wanted))?;
    char::from_u32(number(own))
}

/// Whether `character` is one of [`ALEFS`].
pub(super) fn is_alef(character: char) -> bool {
    ALEFS.contains(&character)
}

/// Whether `character` is an Arabic letter.
pub(super) fn is_letter(character: char) -> bool {
    bidi::class(character) == Class::ArabicLetter
        && character.is_alphabetic()
        && script::tag(character) == Some(*b"arab")
}

/// Whether `character` is passed over by joining.
pub(super) fn is_transparent(character: char) -> bool {
    joining(character) == b'T'
}

/// Whether `character` is a part of a word that joins: a letter, or no letter that joins.
pub(super) fn is_within(character: char) -> bool {
    joining(character) != b'U' || is_letter(character)
}

/// Whether each part of a text joins the letter before it and the one after, its characters each
/// after the place of its part; held in `held`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, else as [`Job::spend`].
pub(super) fn joined<Characters>(
    job: &Job<'_>,
    held: &mut Held,
    characters: Characters,
) -> Result<Vec<Joined>, PdfError>
where
    Characters: Iterator<Item = (usize, char)>,
{
    let mut found: Vec<Joined> = Vec::new();
    let mut last: Option<(usize, u8)> = None;
    for (part, character) in characters {
        while found.len() <= part {
            push(job, held, &mut found, [false; 2])?;
        }
        for letter in letters(character) {
            job.spend(1)?;
            let kind = joining(letter);
            if kind == b'T' {
                continue;
            }
            if let Some((before, own)) = last.replace((part, kind))
                && before != part
                && matches!(own, b'C' | b'D' | b'L')
                && matches!(kind, b'C' | b'D' | b'R')
            {
                for (at, side) in [(before, 1), (part, 0)] {
                    if let Some(slot) = found.get_mut(at).and_then(|sides| sides.get_mut(side)) {
                        *slot = true;
                    }
                }
            }
        }
    }
    Ok(found)
}

/// The `Joining_Type` of `character`.
fn joining(character: char) -> u8 {
    let runs = TYPES.as_chunks::<4>().0;
    let past = runs.partition_point(|&[ref at @ .., _]| number(at) <= u32::from(character));
    let run = past.checked_sub(1).and_then(|at| runs.get(at));
    run.map_or(b'U', |&[_, _, _, kind]| kind)
}

/// The letters `character` is a form of, else it alone.
pub(super) fn letters(character: char) -> impl Iterator<Item = char> {
    let forms = FORMS.as_chunks::<16>().0;
    let found = forms
        .binary_search_by_key(
            &u32::from(character),
            |&[ref own @ .., _, _, _, _, _, _, _, _, _, _, _, _, _]| number(own),
        )
        .ok()
        .and_then(|at| forms.get(at));
    let own = found.is_none().then_some(character);
    let made = found
        .into_iter()
        .filter_map(|record| record.last_chunk::<12>())
        .flat_map(|known| known.as_chunks::<3>().0)
        .map(|letter| number(letter))
        .filter(|code| *code != 0)
        .filter_map(char::from_u32);
    own.into_iter().chain(made)
}
