//! From a character to the code that writes it (ISO 32000-2:2020, 9.6.5, 9.10.3).

use alloc::rc::Rc;

use crate::font_program::Table;
use crate::overlay::Object;
use crate::page::bidi::mirror;
use crate::render::data;
use crate::render::interpret::Run;
use crate::render::text::cmap::Cmap;
use crate::render::text::font::{Code, Font, Texts};
use crate::{ErrorCode, PdfError};

/// The bytes an answer kept takes.
const ANSWER: u64 = 160;

/// Work of reading a code's text, beside its length.
const TEXT_WORK: u64 = 32;

/// A code to write a character with.
#[derive(Clone, Copy)]
pub(crate) struct Coded {
    /// What the font says of it.
    pub code: Code,
    /// Its bytes, from the first, then zeros.
    pub given: [u8; 4],
}

/// The code of `font` that reads as `character` alone and has a glyph: of several the shortest,
/// then the lowest; none for U+FFFD, which stands for no character. Found once a character.
///
/// Where `exact`, the same throughout an operation, a code that shows its mirror image alone, as text
/// read from the right does (UAX #9, L4), is none.
///
/// # Errors
///
/// As [`Font::texts`]: [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`]; [`ErrorCode::Malformed`] under strict also for a broken glyph.
pub(crate) fn coded(
    run: &mut Run<'_, '_>,
    font: &Font,
    (character, exact): (char, bool),
) -> Result<Option<Coded>, PdfError> {
    if character == char::REPLACEMENT_CHARACTER {
        return Ok(None);
    }
    run.job.spend(1)?;
    let kept = font.tables.coded.borrow().get(&character).cloned();
    if let Some(found) = kept {
        return Ok(*found);
    }
    let made = Rc::new(sought(run, font, (character, exact))?);
    run.job.lend(&made, ANSWER)?;
    let answer = *made;
    let _none: Option<Rc<Option<Coded>>> = font.tables.coded.borrow_mut().insert(character, made);
    Ok(answer)
}

/// Whether `code` of `font`, the bytes `bytes`, has a glyph for `character`: not `.notdef` and, but
/// for white space, an outline neither empty nor broken; a Type 3 font's is a stream.
///
/// Where `exact`, as in [`coded`].
///
/// # Errors
///
/// As [`coded`].
fn has_glyph(
    run: &mut Run<'_, '_>,
    font: &Font,
    (code, bytes): (&Code, &[u8]),
    (character, exact): (char, bool),
) -> Result<bool, PdfError> {
    let job = run.job;
    if let Some(procedures) = font.procedures() {
        let Some(id) = procedures.stream(code.selector) else {
            return Ok(false);
        };
        let read = match data::resolved(job, Object::Reference(id)) {
            Err(error) if error.code() == ErrorCode::Unsupported => return Ok(false),
            read => read,
        };
        let found = job.tolerate(read, "9.6.4", "a glyph procedure is damaged")?;
        return Ok(found.is_some_and(|held| matches!(*held.value(), Object::Stream(..))));
    }
    let blank = character.is_whitespace();
    if let Some(composite) = font.tables.composite.as_ref() {
        // CID 0 and what a notdef range gives stand for no character (9.7.6.3).
        let maps = match composite.cmap.as_ref() {
            Some(cmap) => cmap.maps(job, bytes)?,
            None => false,
        };
        if !maps || code.selector == 0 {
            return Ok(false);
        }
        if font.program.is_none() {
            let drawn = font.substitute(run, bytes)?;
            return Ok(blank || drawn.is_some_and(|(traced, _)| !traced.broken));
        }
    }
    let cache = &mut run.caches.fonts.loaded;
    let Some(embedded) = font.drawing(job, cache, code)? else {
        return Ok(false);
    };
    let program = &embedded.program;
    let glyph = font.tables.composite.as_ref().map_or_else(
        || font.chosen(program, code),
        |composite| composite.mapped(program, code.selector),
    );
    let Some(chosen) = glyph.filter(|found| *found != 0) else {
        return Ok(false);
    };
    if blank {
        return Ok(true);
    }
    let maps = |own: char| program.mapped(Table::Unicode, own.into()) == Some(chosen);
    if exact && mirror(character).is_some_and(maps) && !maps(character) {
        return Ok(false);
    }
    let traced = cache.traced(job, &embedded, chosen)?;
    Ok(traced.bounds.is_some() && !traced.broken)
}

/// As [`coded`], not kept.
///
/// # Errors
///
/// As [`coded`].
fn sought(
    run: &mut Run<'_, '_>,
    font: &Font,
    (character, exact): (char, bool),
) -> Result<Option<Coded>, PdfError> {
    let texts = font.texts(run)?;
    if font.tables.composite.is_none() {
        for byte in 0..=u8::MAX {
            let found = tried(run, font, &texts, ([byte, 0, 0, 0], 1), (character, exact))?;
            if found.is_some() {
                return Ok(found);
            }
        }
        return Ok(None);
    }
    // Its other codes read as U+FFFD.
    let Some(unicode) = texts.unicode.as_ref() else {
        return Ok(None);
    };
    run.job.spend(unicode.sought())?;
    let mut buffer = [0; 2];
    for key in unicode.codes(character.encode_utf16(&mut buffer)) {
        let found = tried(run, font, &texts, Cmap::unkeyed(key), (character, exact))?;
        if found.is_some() {
            return Ok(found);
        }
    }
    Ok(None)
}

/// The code of `font` in the first `length` bytes of `given`, where it reads as `character` and
/// has a glyph.
///
/// # Errors
///
/// As [`coded`].
fn tried(
    run: &mut Run<'_, '_>,
    font: &Font,
    texts: &Texts,
    (given, length): ([u8; 4], usize),
    (character, exact): (char, bool),
) -> Result<Option<Coded>, PdfError> {
    let bytes = given.get(..length).unwrap_or_default();
    let text = texts.text(bytes);
    let long = u64::try_from(text.len()).unwrap_or(u64::MAX);
    run.job.spend(long.saturating_add(TEXT_WORK))?;
    if !text.chars().eq([character]) {
        return Ok(None);
    }
    let read = font.next(run.job, bytes)?;
    let Some(code) = read.filter(|code| code.placed && code.length == length) else {
        return Ok(None);
    };
    let held = has_glyph(run, font, (&code, bytes), (character, exact))?;
    Ok(held.then_some(Coded { code, given }))
}
