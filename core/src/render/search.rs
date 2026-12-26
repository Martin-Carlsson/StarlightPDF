//! The hits of a query on a page, in its lines as [`Page::blocks`](crate::page::Page::blocks)
//! gives them, joined by U+0020, in Normalization Form KC (UAX #15).

use alloc::sync::Arc;
use core::str;

use regex::{Captures, Match};
use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::{canonical_combining_class, compose, decompose_compatible};

use crate::extract::{Hit, Matcher, SEARCH};
use crate::overlay::Overlay;
use crate::page;
use crate::render::Subject;
use crate::render::characters::{self, real};
use crate::render::data::wide;
use crate::render::fixed::Fixed;
use crate::render::grouping::{self, Edge, Glyph, union};
use crate::render::job::{Job, Pace};
use crate::store::{Bounds, Held, Store, work_limit};
use crate::{ErrorCode, PdfError};

/// Work of a character read, normalized, mapped back or put in a hit.
const CHARACTER_WORK: u64 = 16;

/// Work of a byte of new text of a match: about the bytes it holds until written.
pub(crate) const TEXT_WORK: u64 = 1024;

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

/// What a match covers.
pub(crate) struct Cover {
    /// Its first and its last glyph.
    pub glyphs: [usize; 2],
    /// Whether it starts and whether it ends with a space joining words or lines.
    pub spaces: [bool; 2],
    /// What replaces it, where its groups make that.
    pub text: Option<String>,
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
                self.close(job, held, start)?;
            }
        }
        held.reserve(&mut self.characters, 1, job.objects.operation())?;
        self.characters.push(character);
        Ok(())
    }

    /// Ends the part being read, normalized from `start` on.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where it does not fit.
    fn close(&mut self, job: &Job<'_>, held: &mut Held, start: usize) -> Result<(), PdfError> {
        held.reserve(&mut self.chunks, 1, job.objects.operation())?;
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
            self.close(job, held, start)?;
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
            held.reserve(&mut self.normalized, encoded.len(), job.objects.operation())?;
            self.normalized.extend_from_slice(encoded);
        }
        Ok(start)
    }

    /// The characters `start` to `end` of `normalized` map back to, first and past the last.
    fn span(&self, [start, end]: [usize; 2]) -> [usize; 2] {
        let chunks = &self.chunks;
        let first = chunks
            .partition_point(|&[at, _]| at <= start)
            .saturating_sub(1);
        let past = chunks.partition_point(|&[at, _]| at < end);
        let character = |index: usize| chunks.get(index).map(|&[_, character]| character);
        [
            character(first).unwrap_or_default(),
            character(past).unwrap_or(self.characters.len()),
        ]
    }
}

/// What `range` of `text` covers; none for spaces joining words or lines alone.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for a part of a character, else as [`Job::spend`].
fn cover(job: &Job<'_>, text: &Text, range: [usize; 2]) -> Result<Option<Cover>, PdfError> {
    job.spend(CHARACTER_WORK)?;
    let [from, to] = text.span(range);
    let covered = text.characters.get(from..to).unwrap_or_default();
    let glyph = |character: &Character| character.glyph;
    let (Some(first), Some(last)) = (
        covered.iter().find_map(glyph),
        covered.iter().rev().find_map(glyph),
    ) else {
        return Ok(None);
    };
    let parts = |at: usize| {
        at < text.normalized.len()
            && text
                .chunks
                .binary_search_by_key(&at, |chunk| chunk[0])
                .is_err()
    };
    let shown = |index: usize| text.characters.get(index).and_then(glyph);
    let cuts = |index: usize| {
        let before = index.checked_sub(1).and_then(shown);
        before.is_some() && before == shown(index)
    };
    if range.into_iter().any(parts) || cuts(from) || cuts(to) {
        return Err(job.unsupported());
    }
    let joins = |end: Option<&Character>| end.is_some_and(|character| character.glyph.is_none());
    Ok(Some(Cover {
        glyphs: [first, last],
        spaces: [joins(covered.first()), joins(covered.last())],
        text: None,
    }))
}

/// What each match of `matcher` in the lines of `glyphs` covers, in order, held in `held`; where
/// given, `template` with its groups is its text.
///
/// # Errors
///
/// As [`characters::walked`] and [`cover`].
pub(crate) fn covers(
    job: &Job<'_>,
    glyphs: &[Glyph],
    (matcher, template): (&Matcher, Option<&str>),
    held: &mut Held,
) -> Result<Vec<Cover>, PdfError> {
    let operation = job.objects.operation();
    let (mut scratch, mut holding) = (held.hold(0, operation)?, held.hold(0, operation)?);
    let read = text(job, glyphs, (&mut scratch, &mut holding))?;
    let haystack = str::from_utf8(&read.normalized).map_err(|_error| job.objects.malformed())?;
    let mut found = Vec::new();
    matches(job, &read, matcher, |range| {
        let Some(mut covered) = cover(job, &read, range)? else {
            return Ok(());
        };
        if let Some(given) = template {
            covered.text = Some(expanded(job, (matcher, given), (haystack, range[0]), held)?);
        }
        grouping::push(job, held, &mut found, covered)
    })?;
    Ok(found)
}

/// `template` with the groups of the match at `start` of `matcher` in `haystack`, held in
/// `held`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] when memory runs out, else as [`Job::spend`].
fn expanded(
    job: &Job<'_>,
    (matcher, template): (&Matcher, &str),
    (haystack, start): (&str, usize),
    held: &mut Held,
) -> Result<String, PdfError> {
    let operation = job.objects.operation();
    // Each `${` may look for its end to the template's.
    let read = template
        .matches("${")
        .count()
        .saturating_mul(template.len());
    job.spend(wide(template.len().saturating_add(read)))?;
    searching(job, matcher, haystack.len().saturating_sub(start))?;
    let found = matcher.regex.captures_at(haystack, start);
    let groups = found.ok_or_else(|| job.unsupported())?;
    let length = expansion(template, &groups);
    job.spend(wide(length).saturating_mul(TEXT_WORK))?;
    held.take(wide(length), operation)?;
    let mut made = String::new();
    made.try_reserve_exact(length)
        .map_err(|_error| PdfError::new(ErrorCode::BudgetExceeded, operation))?;
    groups.expand(template, &mut made);
    Ok(made)
}

/// The bytes [`Captures::expand`] makes of `template` with `groups`.
fn expansion(template: &str, groups: &Captures<'_>) -> usize {
    let (mut rest, mut length) = (template, 0_usize);
    while let Some((before, after)) = rest.split_once('$') {
        length = length.saturating_add(before.len());
        let bare = || {
            let past = after.find(|next: char| !(next.is_ascii_alphanumeric() || next == '_'));
            let split = after.split_at_checked(past.unwrap_or(after.len()));
            split.filter(|found| !found.0.is_empty())
        };
        let braced = after.strip_prefix('{');
        let named = braced.map_or_else(bare, |inner| inner.split_once('}'));
        rest = if let Some((name, past)) = named {
            let group = name
                .parse()
                .map_or_else(|_error| groups.name(name), |index| groups.get(index));
            length = length.saturating_add(group.map_or(0, |found| found.len()));
            past
        } else {
            // `$$`, or one that names nothing.
            length = length.saturating_add(1);
            after.strip_prefix('$').unwrap_or(after)
        };
    }
    length.saturating_add(rest.len())
}

/// Adds to `hits`, held in `held`, a hit on `page` for each line of the match `range`.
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
    range: [usize; 2],
    (page, held, hits): (u32, &mut Held, &mut Vec<Hit>),
) -> Result<(), PdfError> {
    let [from, to] = text.span(range);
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
        held.take(
            u64::try_from(length).unwrap_or(u64::MAX),
            job.objects.operation(),
        )?;
        let mut found = String::new();
        found
            .try_reserve_exact(length)
            .map_err(|_error| PdfError::new(ErrorCode::BudgetExceeded, job.objects.operation()))?;
        let more = found.capacity().saturating_sub(length);
        held.take(
            u64::try_from(more).unwrap_or(u64::MAX),
            job.objects.operation(),
        )?;
        found.extend(kept.iter().map(|character| character.value));
        held.reserve(hits, 1, job.objects.operation())?;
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
    let bounds = Bounds::default();
    let start = work_limit(store.objects(SEARCH), 0);
    let pacing = Pace::new(&bounds, overlay, None, (start, SEARCH));
    let target = Subject { id, overlay, store };
    let held = store.hold(0, SEARCH)?;
    paced(&target, (&bounds, &pacing), (matcher, page), held)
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
        searching(job, matcher, length.saturating_sub(at))?;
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

/// [`hits`] on the page `target`, the document's at `index`, and `held`, which holds them, within
/// `bounds` at `pace`, whose operation errors name.
///
/// # Errors
///
/// As [`characters::walked`].
pub(crate) fn paced(
    target: &Subject<'_>,
    (bounds, pace): (&Bounds, &Pace<'_>),
    (matcher, index): (&Matcher, u32),
    mut held: Held,
) -> Result<(Vec<Hit>, Held), PdfError> {
    let mut scratch = held.hold(0, pace.operation)?;
    let found = characters::walked(
        target,
        (bounds, pace),
        (&mut scratch, true, false),
        |job, _blocks, glyphs, _styles, kept| {
            let mut holding = kept.hold(0, pace.operation)?;
            let read = text(job, glyphs, (kept, &mut holding))?;
            let mut found = Vec::new();
            matches(job, &read, matcher, |range| {
                hit(job, (&read, glyphs), range, (index, &mut held, &mut found))
            })?;
            Ok(found)
        },
    )?;
    Ok((found, held))
}

/// Takes the work of a search of `matcher` that may read `length` bytes, in its worst case.
///
/// # Errors
///
/// As [`Job::spend`].
fn searching(job: &Job<'_>, matcher: &Matcher, length: usize) -> Result<(), PdfError> {
    job.spend(wide(length.saturating_add(1)).saturating_mul(matcher.cost))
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
            held.reserve(&mut read.words, 1, job.objects.operation())?;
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
