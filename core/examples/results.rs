//! Prints what the library gives for the file named: each operation's result and the warnings it added.

extern crate alloc;

use alloc::sync::Arc;
use core::fmt::Display;
use std::env;
use std::fs;
use std::io::{self, StdoutLock, Write as _};
use std::process::ExitCode;

use starlightpdf::PdfError;
use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind};
use starlightpdf::compliance::Deviation;
use starlightpdf::document::{Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::edit::ApplyRedactionsOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::page::{BoundaryOptions, Page, RotateByOptions};
use starlightpdf::rendering::{ColorSpace, RenderOptions};

/// A mark's side, in displayed points: misses what lies past it, and overflows for a `UserUnit` below 0.006.
const BEYOND: f64 = 1e12;

/// First pages rendered, redacted and looked up again.
const PAGES: u32 = 10;

/// The length of `bytes` and their FNV-1a 64-bit digest.
fn digest(bytes: &[u8]) -> String {
    let hash = bytes
        .iter()
        .fold(0xcbf2_9ce4_8422_2325, |hash: u64, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{} {hash:016x}", bytes.len())
}

/// Writes `message` to stderr; failure.
fn failed(message: &str) -> ExitCode {
    drop(writeln!(io::stderr(), "{message}"));
    ExitCode::FAILURE
}

/// Prints what looking up the first of `count` pages and the last gives in one document of `source`, each rotated
/// right after, then what looking them up again gives, then the document's warnings.
///
/// # Errors
///
/// Those of writing to `out`.
fn looked_up(out: &mut StdoutLock<'_>, source: &Source, count: Option<u32>) -> io::Result<()> {
    // `open` printed the error.
    let Ok(document) = open(source, false) else {
        return Ok(());
    };
    let last = count
        .and_then(|pages| pages.checked_sub(1))
        .filter(|&index| index >= PAGES);
    let indices = (0..count.unwrap_or(PAGES).min(PAGES)).chain(last);
    let mut turn = RotateByOptions::default();
    turn.degrees = 90_i32;
    for (label, turned) in [("look up", true), ("look up again", false)] {
        for index in indices.clone() {
            let mut at = PageOptions::default();
            at.index = index;
            let number = index.saturating_add(1);
            let page = document.page(&at);
            match page
                .as_ref()
                .map_err(PdfError::code)
                .and_then(|found| shown(found).map_err(|error| error.code()))
            {
                Ok(text) => writeln!(out, "{label} {number}: {text}")?,
                Err(code) => writeln!(out, "{label} {number}: error {}", code.name())?,
            }
            if let (true, Ok(found)) = (turned, page) {
                match found.rotate_by(&turn) {
                    Ok(()) => writeln!(out, "rotate {number}: ok")?,
                    Err(error) => writeln!(out, "rotate {number}: error {}", error.code().name())?,
                }
            }
        }
    }
    warned(out, &document, 0, 0)
}

fn main() -> ExitCode {
    let Some(path) = env::args_os().nth(1) else {
        return failed("usage: results <file>");
    };
    let mut given = BytesSourceOptions::default();
    given.bytes = match fs::read(&path) {
        Ok(read) => Arc::new(read),
        Err(error) => return failed(&format!("{}: {error}", path.display())),
    };
    if Source::from_bytes(&given).is_ok_and(|source| run(&mut io::stdout().lock(), &source).is_ok())
    {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// All warnings of `document` and how many were dropped.
///
/// # Errors
///
/// [`ErrorCode::DocumentClosed`](starlightpdf::ErrorCode::DocumentClosed).
fn noted(document: &Document) -> Result<(Vec<Deviation>, u64), PdfError> {
    let warnings = document.warnings()?;
    let mut all = Vec::new();
    while let Some(next) = warnings.next()? {
        all.push(next);
    }
    Ok((all, document.dropped_warnings()?))
}

/// `source` opened, strictly if `strict`.
///
/// # Errors
///
/// Those of [`Document::open`].
fn open(source: &Source, strict: bool) -> Result<Document, PdfError> {
    let mut options = OpenOptions::default();
    options.strict = strict;
    Document::open(source, None, &options)
}

/// Prints `label` and the result of opening `source`, strictly if `strict`, with its warnings.
///
/// # Errors
///
/// Those of writing to `out`.
fn opened(out: &mut StdoutLock<'_>, label: &str, source: &Source, strict: bool) -> io::Result<()> {
    match open(source, strict) {
        Ok(document) => {
            writeln!(out, "{label}: ok")?;
            warned(out, &document, 0, 0)
        }
        Err(error) => writeln!(out, "{label}: error {}", error.code().name()),
    }
}

/// Marks the whole of page `index` as displayed for redaction, applies it and saves.
///
/// # Errors
///
/// Those of the calls.
fn redact(document: &Document, index: u32) -> Result<Vec<u8>, PdfError> {
    let mut at = PageOptions::default();
    at.index = index;
    let mut mark = AddAnnotationOptions::default();
    mark.kind = AnnotationKind::Redact;
    mark.width = BEYOND;
    mark.height = BEYOND;
    drop(document.page(&at)?.add_annotation(None, &mark)?);
    let mut options = ApplyRedactionsOptions::default();
    options.pages = Some(vec![index]);
    document.apply_redactions(None, &options)?;
    save(document, None)
}

/// Page `index` rendered with default options.
///
/// # Errors
///
/// Those of the calls.
fn render(document: &Document, index: u32) -> Result<Vec<u8>, PdfError> {
    let mut at = PageOptions::default();
    at.index = index;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    document
        .page(&at)?
        .render(&sink, None, &RenderOptions::default())?;
    sink.take_bytes()
}

/// Prints every operation's result for `source`.
///
/// # Errors
///
/// Those of writing to `out`.
fn run(out: &mut StdoutLock<'_>, source: &Source) -> io::Result<()> {
    opened(out, "open", source, false)?;
    opened(out, "open strict", source, true)?;
    let count = step(out, "page_count", source, Document::page_count)?;
    looked_up(out, source, count)?;
    let pages = count.map_or(0, |all| all.min(PAGES));
    for index in 0..pages {
        let label = format!("render {}", index.saturating_add(1));
        drop(step(out, &label, source, |document| {
            render(document, index).map(|bytes| digest(&bytes))
        })?);
    }
    for (label, space) in [
        ("save", None),
        ("save color_space=Gray", Some(ColorSpace::Gray)),
    ] {
        drop(step(out, label, source, |document| {
            written(document, source, |each| save(each, space))
        })?);
    }
    for index in 0..pages {
        let label = format!("redact {}", index.saturating_add(1));
        drop(step(out, &label, source, |document| {
            written(document, source, |each| redact(each, index))
        })?);
    }
    Ok(())
}

/// The bytes of `document` saved with `color_space`.
///
/// # Errors
///
/// Those of [`Document::save`].
fn save(document: &Document, color_space: Option<ColorSpace>) -> Result<Vec<u8>, PdfError> {
    let mut options = SaveOptions::default();
    options.color_space = color_space;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(document.save(&sink, None, &options)?);
    sink.take_bytes()
}

/// The object, crop box size and rotation of `page`.
///
/// # Errors
///
/// Those of the calls.
fn shown(page: &Page) -> Result<String, PdfError> {
    let id = page.id()?;
    let crop = page.boundary(&BoundaryOptions::default())?;
    Ok(format!(
        "object {} {}, {} by {}, rotated {}",
        id.number,
        id.generation,
        crop.width,
        crop.height,
        page.rotation()?
    ))
}

/// Prints `label` and the result of `operation` on `source` freshly opened, with the warnings it added; the value.
///
/// # Errors
///
/// Those of writing to `out`.
fn step<T, F>(
    out: &mut StdoutLock<'_>,
    label: &str,
    source: &Source,
    operation: F,
) -> io::Result<Option<T>>
where
    T: Display,
    F: FnOnce(&Document) -> Result<T, PdfError>,
{
    let document = match open(source, false) {
        Ok(opened) => opened,
        Err(error) => {
            writeln!(out, "{label}: error {}", error.code().name())?;
            return Ok(None);
        }
    };
    let (seen, lost) = noted(&document).map_or((0, 0), |(all, dropped)| (all.len(), dropped));
    let result = operation(&document);
    match result {
        Ok(ref value) => writeln!(out, "{label}: {value}")?,
        Err(ref error) => writeln!(out, "{label}: error {}", error.code().name())?,
    }
    warned(out, &document, seen, lost)?;
    Ok(result.ok())
}

/// Prints the warnings of `document` after the first `seen`, and how many past `lost` were dropped.
///
/// # Errors
///
/// Those of writing to `out`.
fn warned(out: &mut StdoutLock<'_>, document: &Document, seen: usize, lost: u64) -> io::Result<()> {
    let (all, dropped) = match noted(document) {
        Ok(found) => found,
        Err(error) => return writeln!(out, " warnings: error {}", error.code().name()),
    };
    for warning in all.iter().skip(seen) {
        write!(out, " {}: {}", warning.clause, warning.message)?;
        if let Some(number) = warning.object_number {
            write!(out, " object {number}")?;
        }
        if let Some(offset) = warning.offset {
            write!(out, " offset {offset}")?;
        }
        if let Some(page) = warning.page {
            write!(out, " page {page}")?;
        }
        writeln!(out)?;
    }
    let more = dropped.saturating_sub(lost);
    if more > 0 {
        writeln!(out, " {more} dropped")?;
    }
    Ok(())
}

/// The [`digest`] of what `operation` writes for `document`; `varies` for the hash where it writes other bytes for
/// `source` opened afresh.
///
/// # Errors
///
/// Those of `operation`.
fn written<F>(document: &Document, source: &Source, operation: F) -> Result<String, PdfError>
where
    F: Fn(&Document) -> Result<Vec<u8>, PdfError>,
{
    let first = operation(document)?;
    let same = open(source, false)
        .and_then(|other| operation(&other))
        .is_ok_and(|again| again == first);
    Ok(if same {
        digest(&first)
    } else {
        format!("{} varies", first.len())
    })
}
