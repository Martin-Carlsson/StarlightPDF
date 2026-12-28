//! Paired brackets (UAX #9, BD14 to BD16, N0).

use super::Letter;
use crate::PdfError;
use crate::embedding::spend;
use crate::pull::number;
use crate::render::bidi::{self, Class};
use crate::store::{Held, Objects};

/// The most opening brackets not yet closed (BD16).
const OPEN: usize = 63;

/// Every bracket, sorted, 7 bytes each: its code point and that of its pair, each big-endian in 3 bytes, then `o`
/// where it opens.
static TABLE: &[u8] = include_bytes!("../../../data/unicode/bidi-brackets.bin");

/// The bracket pairs of an isolating run sequence; the next reuses the memory of the last.
#[derive(Default)]
pub(super) struct Brackets {
    /// The places in `pairs` of those not yet closed.
    open: Vec<usize>,
    /// Each opening bracket.
    pairs: Vec<Pair>,
}

impl Brackets {
    /// Closes the last pair open that `closing`, at `at`, closes, and leaves those in it (BD16).
    ///
    /// # Errors
    ///
    /// As [`spend`].
    fn close(&mut self, objects: Objects<'_>, closing: u32, at: usize) -> Result<(), PdfError> {
        let closes = |index: &usize| {
            self.pairs
                .get(*index)
                .is_some_and(|pair| pair.closing == closing)
        };
        let found = self.open.iter().rposition(closes);
        let kept = found.unwrap_or(0);
        let passed = self.open.len().saturating_sub(kept);
        spend(objects, u64::try_from(passed).unwrap_or(u64::MAX))?;
        if found.is_none() {
            return Ok(());
        }
        let mut within = [false; 2];
        while self.open.len() > kept
            && let Some(pair) = self.open.pop().and_then(|index| self.pairs.get_mut(index))
        {
            pair.hold(within);
            within = pair.holds;
            if self.open.len() == kept {
                pair.end = Some(at);
            }
        }
        if let Some(pair) = self.last() {
            pair.hold(within);
        }
        Ok(())
    }

    /// Finds the pairs of `letters`, of `text`, now of `classes` (BD16).
    ///
    /// # Errors
    ///
    /// As [`Self::resolve`].
    fn find(
        &mut self,
        objects: Objects<'_>,
        scratch: &mut Held,
        (text, letters, classes): (&[char], &[Letter], &[Class]),
    ) -> Result<(), PdfError> {
        self.open.clear();
        self.pairs.clear();
        for (at, (letter, class)) in letters.iter().zip(classes).enumerate() {
            if let Some(leftward) = side(*class) {
                if let Some(pair) = self.last() {
                    pair.hold([!leftward, leftward]);
                }
                continue;
            }
            let own = text.get(letter.place).copied();
            let Some((closing, opens)) = own
                .filter(|_own| *class == Class::OtherNeutral)
                .and_then(bracket)
            else {
                continue;
            };
            if !opens {
                self.close(objects, closing, at)?;
                continue;
            }
            if self.open.len() == OPEN {
                break;
            }
            scratch.reserve(&mut self.open, 1, objects.operation())?;
            self.open.push(self.pairs.len());
            scratch.reserve(&mut self.pairs, 1, objects.operation())?;
            self.pairs.push(Pair {
                closing,
                end: None,
                holds: [false; 2],
                start: at,
            });
        }
        Ok(())
    }

    /// The last pair not yet closed.
    fn last(&mut self) -> Option<&mut Pair> {
        let index = self.open.last()?;
        self.pairs.get_mut(*index)
    }

    /// Resolves the brackets of `letters`, of `text`, in their `classes`, after sos `start` in text of direction
    /// `base` (N0).
    ///
    /// # Errors
    ///
    /// As [`spend`] and [`Held::reserve`].
    pub(super) fn resolve(
        &mut self,
        objects: Objects<'_>,
        scratch: &mut Held,
        (text, letters, classes): (&[char], &[Letter], &mut [Class]),
        [start, base]: [Class; 2],
    ) -> Result<(), PdfError> {
        self.find(objects, scratch, (text, letters, classes))?;
        let mut context = start;
        let mut read = 0_usize;
        for pair in &self.pairs {
            let Some(end) = pair.end else {
                continue;
            };
            let passed = classes.get(read..pair.start).unwrap_or_default();
            if let Some(leftward) = passed.iter().rev().find_map(|class| side(*class)) {
                context = bidi::direction(leftward);
            }
            read = pair.start;
            let [left, right] = pair.holds;
            let along = if bidi::backward(base) { right } else { left };
            let class = if along {
                base
            } else if left || right {
                context
            } else {
                continue;
            };
            for at in [pair.start, end] {
                let bracket_on = classes.get_mut(at..).unwrap_or_default().iter_mut();
                let own = letters.get(at..).unwrap_or_default();
                // The marks after it too.
                for (index, (slot, letter)) in bracket_on.zip(own).enumerate() {
                    if index > 0 && letter.class != Class::NonspacingMark {
                        break;
                    }
                    *slot = class;
                }
            }
        }
        Ok(())
    }
}

/// An opening bracket and what closes it.
struct Pair {
    /// The closing bracket, as [`bracket`] gives it.
    closing: u32,
    /// The place of the bracket that closes it.
    end: Option<usize>,
    /// Whether text read from the left and from the right is in it.
    holds: [bool; 2],
    /// Its place.
    start: usize,
}

impl Pair {
    /// Adds to `holds`.
    fn hold(&mut self, more: [bool; 2]) {
        for (held, new) in self.holds.iter_mut().zip(more) {
            *held |= new;
        }
    }
}

/// The closing bracket of the pair of `character` and whether it opens it; none for no bracket (BD14, BD15).
fn bracket(character: char) -> Option<(u32, bool)> {
    let (rows, _) = TABLE.as_chunks::<7>();
    let code = u32::from(character);
    let row = rows
        .binary_search_by_key(&code, |&[ref own @ .., _, _, _, _]| number(own))
        .ok()?;
    let &[_, _, _, ref pair @ .., kind] = rows.get(row)?;
    let opens = kind == b'o';
    let closing = if opens { number(pair) } else { code };
    // U+232A is canonically equivalent to U+3009.
    let folded = if closing == 0x232A { 0x3009 } else { closing };
    Some((folded, opens))
}

/// Whether `class` is read from the right, a number as R; none for a neutral.
fn side(class: Class) -> Option<bool> {
    let leftward = bidi::backward(class) || bidi::number(class);
    (leftward || bidi::strong(class)).then_some(leftward)
}
