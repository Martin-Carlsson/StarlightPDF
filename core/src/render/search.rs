//! The hits of a query on a page, in its lines as [`Page::blocks`](crate::page::Page::blocks)
//! gives them, joined by U+0020, in Normalization Form KC (UAX #15).

use alloc::sync::Arc;
use core::str;

use regex::Match;
use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::{canonical_combining_class, compose, decompose_compatible};

use crate::extract::{Hit, Matcher, SEARCH};
use crate::overlay::Overlay;
use crate::page;
use crate::render::Subject;
use crate::render::characters::{self, real};
use crate::render::fixed::Fixed;
use crate::render::grouping::{self, Edge, Glyph, union};
use crate::render::job::{Job, Pace};
use crate::store::{Bounds, Held, Store, work_limit};
use crate::{ErrorCode, PdfError};

/// Work of a character read, normalized, mapped back or put in a hit.
const CHARACTER_WORK: u64 = 16;

/// A character of a page's text.
#[derive(Clone, Copy)]
struct Character {
    /// Its glyph; `None` for a space joining words or lines.
    glyph: Option<usize>,
    /// Its line.
    line: usize,
    /// The character.
    value: char,
}

/// A page's text in Normalization Form KC, and the map back to its characters.
#[derive(Default)]
struct Text {
    /// Its characters.
    characters: Vec<Character>,
    /// Its parts normalized alone: where each starts in `normalized`, and its first character.
    chunks: Vec<[usize; 2]>,
    /// The text normalized, as UTF-8.
    normalized: Vec<u8>,
    /// The first character of the part being read.
    open: usize,
    /// Its words: where each starts and ends in `normalized`.
    words: Vec<[usize; 2]>,
}

impl Text {
    /// Adds `character`, ending the part being read before it where normalizing cannot join
    /// them: before a character whose decomposition starts with a starter that does not compose
    /// with the last character normalized (UAX #15, 9), its bytes in `held`.
    ///
    /// # Errors
    ///
    /// As [`characters::walked`].
    fn add(
        &mut self,
        job: &Job<'_>,
        held: &mut Held,
        character: Character,
    ) -> Result<(), PdfError> {
        job.spend(CHARACTER_WORK)?;
        let mut first = None;
        decompose_compatible(character.value, |part| {
            if first.is_none() {
                first = Some(part);
            }
        });
        if let Some(head) = first
            && canonical_combining_class(head) == 0
            && self.open < self.characters.len()
        {
            let start = self.normalize(job, held)?;
            let added = self.normalized.get(start..).unwrap_or_default();
            let last = str::from_utf8(added)
                .ok()
                .and_then(|text| text.chars().next_back());
            if last.is_some_and(|kept| compose(kept, head).is_some()) {
                self.normalized.truncate(start);
            } else {
                self.close(held, start)?;
            }
        }
        held.reserve(&mut self.characters, 1, SEARCH)?;
        self.characters.push(character);
        Ok(())
    }

    /// Ends the part being read, normalized from `start` on.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where it does not fit.
    fn close(&mut self, held: &mut Held, start: usize) -> Result<(), PdfError> {
        held.reserve(&mut self.chunks, 1, SEARCH)?;
        self.chunks.push([start, self.open]);
        self.open = self.characters.len();
        Ok(())
    }

    /// Ends the part being read, where there is one.
    ///
    /// # Errors
    ///
    /// As [`characters::walked`].
    fn end(&mut self, job: &Job<'_>, held: &mut Held) -> Result<(), PdfError> {
        if self.open < self.characters.len() {
            let start = self.normalize(job, held)?;
            self.close(held, start)?;
        }
        Ok(())
    }

    /// Appends the part being read, normalized; where it starts.
    ///
    /// # Errors
    ///
    /// As [`characters::walked`].
    fn normalize(&mut self, job: &Job<'_>, held: &mut Held) -> Result<usize, PdfError> {
        let start = self.normalized.len();
        let part = self.characters.get(self.open..).unwrap_or_default();
        spend(job, part.len())?;
        for value in part.iter().map(|character| character.value).nfkc() {
            job.spend(CHARACTER_WORK)?;
            let mut bytes = [0; 4];
            let encoded = value.encode_utf8(&mut bytes).as_bytes();
            held.reserve(&mut self.normalized, encoded.len(), SEARCH)?;
            self.normalized.extend_from_slice(encoded);
        }
        Ok(start)
    }
}

/// Adds to `hits`, held in `held`, a hit on `page` for each line of the match `start` to `end`.
///
/// A hit holds the characters of `text` the match maps back to from the first to the last with a
/// glyph, in the least box around their glyphs of `glyphs`.
///
/// # Errors
///
/// As [`characters::walked`].
fn hit(
    job: &Job<'_>,
    (text, glyphs): (&Text, &[Glyph]),
    [start, end]: [usize; 2],
    (page, held, hits): (u32, &mut Held, &mut Vec<Hit>),
) -> Result<(), PdfError> {
    let chunks = &text.chunks;
    let first = chunks
        .partition_point(|&[at, _]| at <= start)
        .saturating_sub(1);
    let past = chunks.partition_point(|&[at, _]| at < end);
    let from = chunks.get(first).map_or(0, |&[_, character]| character);
    let to = chunks
        .get(past)
        .map_or(text.characters.len(), |&[_, character]| character);
    let span = text.characters.get(from..to).unwrap_or_default();
    for part in span.chunk_by(|one, other| one.line == other.line) {
        spend(job, part.len())?;
        let shown = |character: &Character| character.glyph.is_some();
        let (Some(opening), Some(closing)) =
            (part.iter().position(shown), part.iter().rposition(shown))
        else {
            continue;
        };
        let kept = part.get(opening..=closing).unwrap_or_default();
        let mut bounds: Option<[Fixed; 4]> = None;
        let mut length = 0_usize;
        for character in kept {
            length = length.saturating_add(character.value.len_utf8());
            if let Some(glyph) = character.glyph.and_then(|index| glyphs.get(index)) {
                bounds = Some(bounds.map_or(glyph.extent, |found| union(found, glyph.extent)));
            }
        }
        let Some([left, top, right, bottom]) = bounds else {
            continue;
        };
        held.take(u64::try_from(length).unwrap_or(u64::MAX), SEARCH)?;
        let mut found = String::new();
        found
            .try_reserve_exact(length)
            .map_err(|_error| PdfError::new(ErrorCode::BudgetExceeded, SEARCH))?;
        let more = found.capacity().saturating_sub(length);
        held.take(u64::try_from(more).unwrap_or(u64::MAX), SEARCH)?;
        found.extend(kept.iter().map(|character| character.value));
        held.reserve(hits, 1, SEARCH)?;
        hits.push(Hit {
            height: real(bottom.minus(top)),
            page,
            text: found,
            width: real(right.minus(left)),
            x: real(left),
            y: real(top),
        });
    }
    Ok(())
}

/// The hits of `matcher` on page `page` of the document of `store` and `overlay`, in order, and
/// what they hold.
///
/// # Errors
///
/// As [`page::find`] and [`characters::walked`].
pub(crate) fn hits(
    (store, overlay): (&Arc<Store>, &Arc<Overlay>),
    matcher: &Matcher,
    page: u32,
) -> Result<(Vec<Hit>, Held), PdfError> {
    let id = page::find(store, overlay, page)?.object();
    let target = Subject { id, overlay, store };
    let mut held = store.hold(0, SEARCH)?;
    let mut scratch = held.hold(0, SEARCH)?;
    let bounds = Bounds::default();
    let start = work_limit(store.objects(SEARCH), 0);
    let pacing = Pace::new(&bounds, overlay, None, (start, SEARCH));
    let found = characters::walked(
        &target,
        (&bounds, &pacing),
        (&mut scratch, true, false),
        |job, _blocks, glyphs, _styles, kept| {
            let mut holding = kept.hold(0, SEARCH)?;
            let read = text(job, glyphs, (kept, &mut holding))?;
            let mut found = Vec::new();
            matches(job, &read, matcher, |range| {
                hit(job, (&read, glyphs), range, (page, &mut held, &mut found))
            })?;
            Ok(found)
        },
    )?;
    Ok((found, held))
}

/// Calls `found` with where each match of `matcher` in `text` starts and ends, spending each
/// search's worst case before it: the bytes it may read times the work of a byte.
///
/// With `whole_words`, at each word start in turn, after the last match counted, the match from
/// there counts where it starts there and ends at a word's end; else the first later start not
/// before the match's start is tried.
///
/// # Errors
///
/// As [`characters::walked`], and those of `found`.
fn matches<F>(job: &Job<'_>, text: &Text, matcher: &Matcher, mut found: F) -> Result<(), PdfError>
where
    F: FnMut([usize; 2]) -> Result<(), PdfError>,
{
    let haystack = str::from_utf8(&text.normalized).map_err(|_error| job.objects.malformed())?;
    let length = haystack.len();
    let search = |at: usize| -> Result<Option<Match<'_>>, PdfError> {
        let read = u64::try_from(length.saturating_sub(at).saturating_add(1)).unwrap_or(u64::MAX);
        job.spend(read.saturating_mul(matcher.cost))?;
        Ok(matcher.regex.find_at(haystack, at))
    };
    if matcher.whole_words {
        let words = &text.words;
        let mut word = 0;
        while let Some(&[start, _]) = words.get(word) {
            let Some(next) = search(start)? else {
                break;
            };
            let ends = words
                .binary_search_by_key(&next.end(), |&[_, last]| last)
                .is_ok();
            word = if next.start() == start && !next.is_empty() && ends {
                found([start, next.end()])?;
                words.partition_point(|&[at, _]| at < next.end())
            } else {
                words
                    .partition_point(|&[at, _]| at < next.start())
                    .max(word.saturating_add(1))
            };
        }
        return Ok(());
    }
    let mut at = 0;
    while at <= length {
        let Some(next) = search(at)? else {
            break;
        };
        if next.is_empty() {
            let rest = haystack.get(next.end()..).unwrap_or_default();
            let skipped = rest.chars().next().map_or(1, char::len_utf8);
            at = next.end().saturating_add(skipped);
        } else {
            found([next.start(), next.end()])?;
            at = next.end();
        }
    }
    Ok(())
}

/// Takes `count` characters' work.
///
/// # Errors
///
/// As [`Job::spend`].
fn spend(job: &Job<'_>, count: usize) -> Result<(), PdfError> {
    let characters = u64::try_from(count).unwrap_or(u64::MAX);
    job.spend(characters.saturating_mul(CHARACTER_WORK))
}

/// The text of the lines of `glyphs` normalized, its bytes in `held`, what grouping holds in
/// `scratch`.
///
/// # Errors
///
/// As [`characters::walked`].
fn text(
    job: &Job<'_>,
    glyphs: &[Glyph],
    (scratch, held): (&mut Held, &mut Held),
) -> Result<Text, PdfError> {
    let mut read = Text::default();
    let mut line = 0_usize;
    grouping::lines(job, glyphs, scratch, |index, edge, _size| {
        if edge != Edge::Within {
            read.end(job, held)?;
            let at = read.normalized.len();
            if let Some(word) = read.words.last_mut() {
                word[1] = at;
                if edge == Edge::Line {
                    line = line.saturating_add(1);
                }
                let space = Character {
                    glyph: None,
                    line,
                    value: ' ',
                };
                read.add(job, held, space)?;
                read.end(job, held)?;
            }
            held.reserve(&mut read.words, 1, SEARCH)?;
            let start = read.normalized.len();
            read.words.push([start, start]);
        }
        let shown = glyphs.get(index).map_or("", |glyph| glyph.text.as_str());
        for value in shown.chars() {
            let character = Character {
                glyph: Some(index),
                line,
                value,
            };
            read.add(job, held, character)?;
        }
        Ok(())
    })?;
    read.end(job, held)?;
    let at = read.normalized.len();
    if let Some(word) = read.words.last_mut() {
        word[1] = at;
    }
    Ok(read)
}
