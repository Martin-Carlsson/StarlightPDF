//! The forms Arabic letters take beside each other (Unicode 16.0, 9.2).

use crate::PdfError;
use crate::font_program::joining::{Form, forms, joining};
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
/// They are it, 1 where it joins the letter to its right and 2 more the one to its left, and its letters, then zeros;
/// code points of three big-endian bytes.
static FORMS: &[u8] = include_bytes!("../../../data/unicode/presentation-forms.bin");

/// The letters a form has at most.
pub(super) const LETTERS: usize = 4;

/// The work of finding a form.
pub(super) const WORK: u64 = 64;

/// Whether a letter joins the one to its right and the one to its left.
pub(super) type Joined = [bool; 2];

/// The presentation form of `letters` where they are `joined`.
pub(super) fn form(letters: &[char], joined: Joined) -> Option<char> {
    let [right, left] = joined.map(u8::from);
    let mut wanted = [0; 13];
    let (kind, rest) = wanted.split_first_mut()?;
    *kind = right.saturating_add(left.saturating_mul(2));
    if letters.is_empty() || letters.len() > LETTERS {
        return None;
    }
    for (slot, letter) in rest.as_chunks_mut::<3>().0.iter_mut().zip(letters) {
        let code = u32::from(*letter);
        *slot = [16_u32, 8, 0]
            .map(|shift| u8::try_from(code.wrapping_shr(shift) & 0xff).unwrap_or_default());
    }
    let mut known = FORMS.as_chunks::<16>().0.iter();
    let &[ref own @ .., _, _, _, _, _, _, _, _, _, _, _, _, _] =
        known.find(|record| record.ends_with(&wanted))?;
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

/// How each part of a text joins, none where it has no letter that does, its characters each after the place of
/// its part and its level; held in `held`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, else as [`forms`].
pub(super) fn joined<Characters>(
    job: &Job<'_>,
    held: &mut Held,
    characters: Characters,
) -> Result<Vec<Option<Joined>>, PdfError>
where
    Characters: Iterator<Item = (usize, Option<u8>, char)>,
{
    let mut found: Vec<Option<Joined>> = Vec::new();
    let mut scratch = held.hold(0, job.objects.operation())?;
    let (mut parts, mut text, mut levels) = (Vec::new(), Vec::new(), Vec::new());
    for (part, level, character) in characters {
        while found.len() <= part {
            push(job, held, &mut found, None)?;
        }
        for letter in letters(character) {
            job.spend(1)?;
            push(job, &mut scratch, &mut parts, part)?;
            push(job, &mut scratch, &mut text, letter)?;
            push(job, &mut scratch, &mut levels, level)?;
        }
    }
    let all = forms(job.objects, &mut scratch, (&text, &levels))?;
    for ((part, level), form) in parts.into_iter().zip(levels).zip(all) {
        let (Some(own), Some(slot)) = (form, found.get_mut(part)) else {
            continue;
        };
        let [right, left] = [
            matches!(own, Form::Final | Form::Medial),
            matches!(own, Form::Initial | Form::Medial),
        ];
        // Of several letters, the first and the last join others.
        *slot = Some(match *slot {
            None => [right, left],
            Some([first, _]) if level.is_some_and(|at| at & 1 != 0) => [first, left],
            Some([_, last]) => [right, last],
        });
    }
    Ok(found)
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

/// The form of a letter that is `joined`.
pub(super) const fn shape(joined: Joined) -> Form {
    match joined {
        [false, false] => Form::Isolated,
        [true, false] => Form::Final,
        [false, true] => Form::Initial,
        [true, true] => Form::Medial,
    }
}
