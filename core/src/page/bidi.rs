//! The order text is shown in (UAX #9, Unicode 16.0).

mod brackets;
#[cfg(test)]
mod tests;

use core::{iter, mem};

use self::brackets::Brackets;
use crate::PdfError;
use crate::embedding::spend;
use crate::pull::number;
use crate::render::bidi::{self, Class};
use crate::store::{Held, Objects};

/// The deepest level text is embedded at (BD2).
const DEPTH: u8 = 125;

/// The work of a character in [`Paragraph::new`], beside that of its bracket.
const LETTER_WORK: u64 = 16;

/// The work of a character in [`order`], beside that of L2.
const LINE_WORK: u64 = 8;

/// `BidiMirroring.txt`: each character that has a mirror image, in order, and that, code points of three
/// big-endian bytes.
static MIRRORS: &[u8] = include_bytes!("../../data/unicode/bidi-mirroring.bin");

/// The state of X1 to X8.
struct Explicit {
    /// The statuses below `top`.
    below: Vec<Status>,
    /// The overflow embedding count.
    embeddings: usize,
    /// The overflow isolate count.
    isolates: usize,
    /// The paragraph's level.
    level: u8,
    /// The last status.
    top: Status,
    /// The valid isolate count.
    valid: usize,
}

impl Explicit {
    /// Ends the last isolate (X6a).
    fn close(&mut self) {
        if self.isolates > 0 {
            self.isolates = self.isolates.saturating_sub(1);
        } else if self.valid > 0 {
            self.embeddings = 0;
            while !self.top.isolate && self.pop() {}
            let _closed = self.pop();
            self.valid = self.valid.saturating_sub(1);
        } else {
            // It matches no isolate initiator.
        }
    }

    /// Starts an embedding or `isolate`, read from the right where `leftward`, its characters taken for
    /// `forced` (X2 to X5c).
    fn enter(&mut self, isolate: bool, leftward: bool, forced: Option<Class>) {
        let level = if leftward {
            self.top.level.saturating_add(1) | 1
        } else {
            self.top.level.saturating_add(2) & !1
        };
        if level <= DEPTH && self.isolates == 0 && self.embeddings == 0 {
            self.valid = self.valid.saturating_add(isolate.into());
            let next = Status {
                forced,
                isolate,
                level,
            };
            self.below.push(mem::replace(&mut self.top, next));
        } else if isolate {
            self.isolates = self.isolates.saturating_add(1);
        } else if self.isolates == 0 {
            self.embeddings = self.embeddings.saturating_add(1);
        } else {
            // It ends with the isolate past the depth.
        }
    }

    /// Ends the last embedding (X7).
    fn leave(&mut self) {
        if self.isolates > 0 {
            // It is in an isolate past the depth.
        } else if self.embeddings > 0 {
            self.embeddings = self.embeddings.saturating_sub(1);
        } else if !self.top.isolate {
            let _left = self.pop();
        } else {
            // It matches no embedding.
        }
    }

    /// That of a paragraph at `level`, held in `scratch`.
    ///
    /// # Errors
    ///
    /// As [`Held::reserve`].
    fn new(objects: Objects<'_>, scratch: &mut Held, level: u8) -> Result<Self, PdfError> {
        let mut below = Vec::new();
        scratch.reserve(&mut below, DEPTH.into(), objects.operation())?;
        Ok(Self {
            below,
            embeddings: 0,
            isolates: 0,
            level,
            top: Status {
                forced: None,
                isolate: false,
                level,
            },
            valid: 0,
        })
    }

    /// Drops the last status; false for the only one.
    fn pop(&mut self) -> bool {
        self.below.pop().is_some_and(|status| {
            self.top = status;
            true
        })
    }

    /// The class and level of the next character, of `class`; `None` where X9 removes it.
    fn read(&mut self, class: Class) -> Option<(Class, u8)> {
        match class {
            Class::BoundaryNeutral => None,
            Class::LeftToRightEmbedding => {
                self.enter(false, false, None);
                None
            }
            Class::LeftToRightOverride => {
                self.enter(false, false, Some(Class::LeftToRight));
                None
            }
            Class::RightToLeftEmbedding => {
                self.enter(false, true, None);
                None
            }
            Class::RightToLeftOverride => {
                self.enter(false, true, Some(Class::RightToLeft));
                None
            }
            Class::PopDirectionalFormat => {
                self.leave();
                None
            }
            Class::FirstStrongIsolate | Class::LeftToRightIsolate | Class::RightToLeftIsolate => {
                let taken = self.taken(class);
                self.enter(true, class == Class::RightToLeftIsolate, None);
                Some(taken)
            }
            Class::PopDirectionalIsolate => {
                self.close();
                Some(self.taken(class))
            }
            // X8.
            Class::ParagraphSeparator => Some((class, self.level)),
            Class::ArabicLetter
            | Class::ArabicNumber
            | Class::CommonSeparator
            | Class::EuropeanNumber
            | Class::EuropeanSeparator
            | Class::EuropeanTerminator
            | Class::LeftToRight
            | Class::NonspacingMark
            | Class::OtherNeutral
            | Class::RightToLeft
            | Class::SegmentSeparator
            | Class::WhiteSpace => Some(self.taken(class)),
        }
    }

    /// What a character of `class` is taken for here, and its level (X6).
    fn taken(&self, class: Class) -> (Class, u8) {
        (self.top.forced.unwrap_or(class), self.top.level)
    }
}

/// A character X9 keeps.
#[derive(Clone, Copy)]
struct Letter {
    /// Its class before W1.
    class: Class,
    /// Its level before I1 and I2.
    level: u8,
    /// Its place in the text.
    place: usize,
}

/// The levels of a paragraph.
pub(crate) struct Paragraph {
    /// The paragraph's own.
    pub level: u8,
    /// Each character's before L1; `None` where X9 removes it.
    pub levels: Vec<Option<u8>>,
}

impl Paragraph {
    /// As [`Self::new`], but with levels of their own for the characters after each paragraph separator in
    /// `text`, at the same paragraph level (P1), and for each BN that of the character before it (5.2).
    ///
    /// # Errors
    ///
    /// As [`Self::new`].
    pub(crate) fn all(
        objects: Objects<'_>,
        held: &mut Held,
        text: &[char],
        given: Option<u8>,
    ) -> Result<Self, PdfError> {
        let mut whole = Self::new(objects, held, text, given)?;
        let ends = |character: &char| bidi::class(*character) == Class::ParagraphSeparator;
        if text
            .split_last()
            .is_some_and(|(_, before)| before.iter().any(ends))
        {
            whole.levels.clear();
            for part in text.split_inclusive(ends) {
                let own = Self::new(objects, held, part, Some(whole.level))?;
                whole.levels.extend(own.levels);
            }
        }
        follow(text, &mut whole.levels, Some(whole.level));
        Ok(whole)
    }

    /// Resolves the levels of `text`, one paragraph, at paragraph level `given` (HL1), else by P2 and P3; `held`
    /// holds them.
    ///
    /// # Errors
    ///
    /// As [`spend`] and [`Held::reserve`].
    pub(crate) fn new(
        objects: Objects<'_>,
        held: &mut Held,
        text: &[char],
        given: Option<u8>,
    ) -> Result<Self, PdfError> {
        let operation = objects.operation();
        spend(objects, work(text.len(), LETTER_WORK))?;
        let mut scratch = held.hold(0, operation)?;
        let mut classes = Vec::new();
        scratch.reserve(&mut classes, text.len(), operation)?;
        classes.extend(text.iter().copied().map(bidi::class));
        let leftward = directed(objects, &mut scratch, &mut classes)?;
        let level = given.unwrap_or_else(|| leftward.into());
        let mut explicit = Explicit::new(objects, &mut scratch, level)?;
        let mut letters = Vec::new();
        scratch.reserve(&mut letters, text.len(), operation)?;
        letters.extend(classes.iter().enumerate().filter_map(|(place, original)| {
            let (class, embedded) = explicit.read(*original)?;
            Some(Letter {
                class,
                level: embedded,
                place,
            })
        }));
        let mut levels = Vec::new();
        held.reserve(&mut levels, text.len(), operation)?;
        levels.resize(text.len(), None);
        let runs = Run::all(objects, &mut scratch, &classes, &letters)?;
        let mut sequence = Sequence::default();
        scratch.reserve(&mut sequence.letters, letters.len(), operation)?;
        scratch.reserve(&mut sequence.classes, letters.len(), operation)?;
        for (index, run) in runs.iter().enumerate() {
            if run.continues {
                continue;
            }
            let mut last = index;
            sequence.letters.clear();
            for at in iter::successors(Some(index), |at| runs.get(*at)?.next) {
                last = at;
                let own = runs.get(at).and_then(|one| letters.get(one.start..one.end));
                sequence.letters.extend_from_slice(own.unwrap_or_default());
            }
            // X10.
            let near = |at: Option<usize>| {
                let beside = at.and_then(|other| runs.get(other));
                let other = beside.map_or(level, |one| one.level);
                bidi::direction(other.max(run.level) & 1 != 0)
            };
            let ends = runs.get(last).is_some_and(|one| one.isolates);
            let after = last.checked_add(1).filter(|_next| !ends);
            let edges = [near(index.checked_sub(1)), near(after)];
            sequence.resolve(objects, &mut scratch, (text, run.level), edges)?;
            for (letter, class) in sequence.letters.iter().zip(&sequence.classes) {
                if let Some(slot) = levels.get_mut(letter.place) {
                    *slot = Some(raised(run.level, *class));
                }
            }
        }
        Ok(Self { level, levels })
    }
}

/// A level run (BD7) of the characters X9 keeps.
struct Run {
    /// Whether it starts with the PDI of an isolate initiator that ends a run before.
    continues: bool,
    /// Where it ends.
    end: usize,
    /// Whether it ends with an isolate initiator.
    isolates: bool,
    /// Its level.
    level: u8,
    /// The run that continues it (BD13).
    next: Option<usize>,
    /// Where it starts.
    start: usize,
}

impl Run {
    /// Those of `letters`, of a text of `classes`, held in `scratch`.
    ///
    /// # Errors
    ///
    /// As [`Held::reserve`].
    fn all(
        objects: Objects<'_>,
        scratch: &mut Held,
        classes: &[Class],
        letters: &[Letter],
    ) -> Result<Vec<Self>, PdfError> {
        let operation = objects.operation();
        let original = |letter: Option<&Letter>| classes.get(letter?.place).copied();
        let mut runs: Vec<Self> = Vec::new();
        // The runs an isolate not yet closed ends.
        let mut open = Vec::new();
        let mut start = 0_usize;
        for own in letters.chunk_by(|one, other| one.level == other.level) {
            let index = runs.len();
            let end = start.saturating_add(own.len());
            let before = if original(own.first()) == Some(Class::PopDirectionalIsolate) {
                open.pop().and_then(|at: usize| runs.get_mut(at))
            } else {
                None
            };
            let continues = before.is_some();
            if let Some(run) = before {
                run.next = Some(index);
            }
            let ends = original(own.last()).is_some_and(isolates);
            if ends {
                scratch.reserve(&mut open, 1, operation)?;
                open.push(index);
            }
            scratch.reserve(&mut runs, 1, operation)?;
            runs.push(Self {
                continues,
                end,
                isolates: ends,
                level: own.first().map_or(0, |letter| letter.level),
                next: None,
                start,
            });
            start = end;
        }
        Ok(runs)
    }
}

/// An isolating run sequence (BD13); the next reuses the memory of the last.
#[derive(Default)]
struct Sequence {
    /// Its bracket pairs.
    brackets: Brackets,
    /// The class of each of its characters, as the rules change it.
    classes: Vec<Class>,
    /// Its characters.
    letters: Vec<Letter>,
}

impl Sequence {
    /// Sets `classes` to L, R, EN and AN (W1 to W7, N0 to N2), in `text` at a level, between sos and eos.
    ///
    /// # Errors
    ///
    /// As [`Brackets::resolve`].
    fn resolve(
        &mut self,
        objects: Objects<'_>,
        scratch: &mut Held,
        (text, level): (&[char], u8),
        edges: [Class; 2],
    ) -> Result<(), PdfError> {
        let [start, _] = edges;
        let base = bidi::direction(level & 1 != 0);
        self.classes.clear();
        self.classes
            .extend(self.letters.iter().map(|letter| letter.class));
        bidi::weak(&mut self.classes, start);
        self.brackets.resolve(
            objects,
            scratch,
            (text, &self.letters, &mut self.classes),
            [start, base],
        )?;
        bidi::neutral(&mut self.classes, edges, base);
        Ok(())
    }
}

/// An entry of the directional status stack (X1).
struct Status {
    /// The directional override: what characters are taken for.
    forced: Option<Class>,
    /// The directional isolate status.
    isolate: bool,
    /// The embedding level.
    level: u8,
}

/// Whether the first strong character of `classes` outside isolates is read from the right (P2, P3); makes
/// each FSI whose own is LRI or RLI by it (X5c).
///
/// # Errors
///
/// As [`Held::reserve`].
fn directed(
    objects: Objects<'_>,
    scratch: &mut Held,
    classes: &mut [Class],
) -> Result<bool, PdfError> {
    // The isolate initiators not yet closed.
    let mut open = Vec::new();
    let mut first = None;
    for place in 0..classes.len() {
        let Some(&class) = classes.get(place) else {
            continue;
        };
        if isolates(class) {
            scratch.reserve(&mut open, 1, objects.operation())?;
            open.push(place);
        } else if class == Class::PopDirectionalIsolate {
            let _closed = open.pop();
        } else if bidi::strong(class) {
            let leftward = bidi::backward(class);
            let Some(&at) = open.last() else {
                let _known = first.get_or_insert(leftward);
                continue;
            };
            if let Some(initiator) = classes.get_mut(at)
                && *initiator == Class::FirstStrongIsolate
            {
                *initiator = if leftward {
                    Class::RightToLeftIsolate
                } else {
                    Class::LeftToRightIsolate
                };
            }
        } else {
            // Not strong.
        }
    }
    Ok(first.unwrap_or(false))
}

/// Gives each BN of `text` in `levels` the level of the character before it, at the start `first`; without that,
/// only those that have one (5.2).
fn follow(text: &[char], levels: &mut [Option<u8>], first: Option<u8>) {
    let mut last = first;
    for (character, slot) in text.iter().zip(levels) {
        if (first.is_some() || slot.is_some()) && bidi::class(*character) == Class::BoundaryNeutral
        {
            *slot = last.or(*slot);
        }
        last = slot.or(last);
    }
}

/// Whether `class` is an isolate initiator (BD8).
const fn isolates(class: Class) -> bool {
    matches!(
        class,
        Class::FirstStrongIsolate | Class::LeftToRightIsolate | Class::RightToLeftIsolate
    )
}

/// The character whose glyph shows `character` in text read from the right, where it has a mirror image (L4).
pub(crate) fn mirror(character: char) -> Option<char> {
    let (pairs, _) = MIRRORS.as_chunks::<6>();
    let found = pairs
        .binary_search_by_key(&u32::from(character), |&[ref own @ .., _, _, _]| {
            number(own)
        })
        .ok()?;
    let &[_, _, _, ref image @ ..] = pairs.get(found)?;
    char::from_u32(number(image))
}

/// The places in `text`, a line of a paragraph at `level`, from left to right, without those of no level (L2).
///
/// First resets `levels`, its characters', by L1; a BN that has one takes that of the character before it. `held`
/// holds the places.
///
/// # Errors
///
/// As [`spend`] and [`Held::reserve`].
pub(crate) fn order(
    objects: Objects<'_>,
    held: &mut Held,
    text: &[char],
    levels: &mut [Option<u8>],
    level: u8,
) -> Result<Vec<usize>, PdfError> {
    spend(objects, work(text.len(), LINE_WORK))?;
    let mut trailing = true;
    for (character, slot) in text.iter().zip(&mut *levels).rev() {
        let Some(ref mut own) = *slot else {
            continue;
        };
        let class = bidi::class(*character);
        if class == Class::BoundaryNeutral {
            continue;
        }
        trailing = bidi::separates(class)
            || (trailing
                && (isolates(class)
                    || matches!(class, Class::PopDirectionalIsolate | Class::WhiteSpace)));
        if trailing {
            *own = level;
        }
    }
    follow(text, levels, None);
    let mut places = Vec::new();
    held.reserve(&mut places, levels.len(), objects.operation())?;
    places
        .extend((0..levels.len()).filter(|place| levels.get(*place).is_some_and(Option::is_some)));
    let known = || levels.iter().flatten().copied();
    let highest = known().max().unwrap_or(0);
    let lowest = known().filter(|own| own & 1 != 0).min().unwrap_or(u8::MAX);
    for least in (lowest..=highest).rev() {
        spend(objects, work(places.len(), 1))?;
        let high = |place: &usize| levels.get(*place).copied().flatten() >= Some(least);
        for run in places.chunk_by_mut(|one, other| high(one) == high(other)) {
            if run.first().is_some_and(high) {
                run.reverse();
            }
        }
    }
    Ok(places)
}

/// The level of a character at `level` resolved to `class` (I1, I2).
fn raised(level: u8, class: Class) -> u8 {
    let odd = level & 1;
    level
        .saturating_sub(odd)
        .saturating_add(bidi::level(class, odd != 0))
}

/// The work of `count` characters, `each` one's.
fn work(count: usize, each: u64) -> u64 {
    u64::try_from(count)
        .unwrap_or(u64::MAX)
        .saturating_mul(each)
}
