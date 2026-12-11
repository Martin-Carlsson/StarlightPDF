//! Error codes through the public API.

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;
#[cfg(feature = "rendering")]
use core::sync::atomic::{AtomicU64, Ordering};
use std::fs;

use starlightpdf::document::{Document, OpenOptions};
#[cfg(feature = "rendering")]
use starlightpdf::document::{SaveOptions, SaveReport};
use starlightpdf::edit::ApplyRedactionsOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::objects::{ObjectOptions, StreamDataOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
#[cfg(feature = "rendering")]
use starlightpdf::progress::Progress;
#[cfg(feature = "rendering")]
use starlightpdf::rendering::ColorSpace;
use starlightpdf::{ErrorCode, PdfError, Version, header_version};

/// An error's code and offset.
type Failure = (ErrorCode, Option<u64>);

/// An error's code, offset and object number.
type Located = (ErrorCode, Option<u64>, Option<u32>);

/// A warning's clause, object number and offset.
type Warning = (String, Option<u32>, Option<u64>);

/// A progress callback that lets `allowed` calls through, then returns false; it counts every call.
#[cfg(feature = "rendering")]
struct After {
    /// The calls let through.
    allowed: u64,
    /// The calls made.
    calls: AtomicU64,
}

#[cfg(feature = "rendering")]
impl Progress for After {
    fn update(&self, done: u64, total: u64) -> bool {
        let _: (u64, u64) = (done, total);
        self.calls.fetch_add(1, Ordering::Relaxed) < self.allowed
    }
}

/// Fails with a boxed error, as `?` in a caller's `main` does.
fn boxed() -> Result<(), Box<dyn Error>> {
    let _: Version = header_version(b"")?;
    Ok(())
}

/// Bytes without a header fail with `InvalidHeader` (ISO 32000-2:2020, 7.5.2).
#[test]
fn invalid_header_has_its_code() {
    assert_eq!(
        header_version(b"").map_err(|error| error.code()),
        Err(ErrorCode::InvalidHeader),
        "code"
    );
}

/// `?` carries an error into `Box<dyn Error>` with its code intact.
#[test]
fn error_converts_into_a_boxed_error() {
    assert_eq!(
        boxed().map_err(|error| error.downcast_ref::<PdfError>().map(PdfError::code)),
        Err(Some(ErrorCode::InvalidHeader)),
        "code"
    );
}

/// Each code keeps its number: bindings and C callers compile them in.
#[test]
fn codes_keep_their_numbers() {
    let numbers: [(ErrorCode, u16); 18] = [
        (ErrorCode::BudgetExceeded, 1),
        (ErrorCode::Busy, 2),
        (ErrorCode::Cancelled, 3),
        (ErrorCode::CapabilityMissing, 4),
        (ErrorCode::DocumentClosed, 5),
        (ErrorCode::IncrementalRefused, 6),
        (ErrorCode::InvalidArgument, 7),
        (ErrorCode::InvalidHeader, 8),
        (ErrorCode::InvalidPassword, 9),
        (ErrorCode::Io, 10),
        (ErrorCode::LimitExceeded, 11),
        (ErrorCode::LossRefused, 12),
        (ErrorCode::Malformed, 13),
        (ErrorCode::NotImplemented, 14),
        (ErrorCode::NotSeekable, 15),
        (ErrorCode::SignaturesWouldBreak, 16),
        (ErrorCode::StaleHandle, 17),
        (ErrorCode::Unsupported, 18),
    ];
    for (code, number) in numbers {
        assert_eq!(code.number(), number, "number");
    }
}

/// Reading object 4 of `repair/length-wrong.pdf` strictly: the error's code and offset, and the
/// code and offset expected, those of the stream's data.
fn strict_stream_error() -> Result<[Failure; 2], Box<dyn Error>> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/corpus/repair/length-wrong.pdf"
    );
    let bytes = fs::read(path)?;
    // Object 4 is the only stream; its data follows `stream` and LF.
    let keyword = b"stream\n";
    let data = bytes
        .windows(keyword.len())
        .position(|window| window == keyword)
        .ok_or("no stream keyword")?
        .saturating_add(keyword.len());
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(bytes);
    let mut options = OpenOptions::default();
    options.strict = true;
    let document = Document::open(&Source::from_bytes(&source)?, None, &options)?;
    let mut read = StreamDataOptions::default();
    read.id.number = 4;
    let error = document
        .stream_data(&Sink::in_memory(&MemorySinkOptions::default())?, &read)
        .err()
        .ok_or("read")?;
    Ok([
        (error.code(), error.offset()),
        (ErrorCode::Malformed, Some(u64::try_from(data)?)),
    ])
}

/// With `strict`, a deviation fails with `Malformed` at its offset: a wrong `Length` at the start
/// of the stream's data (ISO 32000-2:2020, 7.3.8.1 and 7.3.8.2).
#[test]
fn strict_deviation_carries_its_offset() {
    let pair = strict_stream_error().map_err(|error| error.to_string());
    assert!(
        matches!(&pair, Ok([found, expected]) if found == expected),
        "code and offset: {pair:?}"
    );
}

/// Opens `path` under `tests/corpus` from its bytes.
fn open(path: &str) -> Result<Document, Box<dyn Error>> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(fs::read(format!(
        "{}/../tests/corpus/{path}",
        env!("CARGO_MANIFEST_DIR")
    ))?);
    Ok(Document::open(
        &Source::from_bytes(&source)?,
        None,
        &OpenOptions::default(),
    )?)
}

/// Each warning `document` recorded: its clause, object number and offset.
fn warnings(document: &Document) -> Result<Vec<Warning>, Box<dyn Error>> {
    let warnings = document.warnings()?;
    let mut found = Vec::new();
    while let Some(deviation) = warnings.next()? {
        found.push((deviation.clause, deviation.object_number, deviation.offset));
    }
    Ok(found)
}

/// Reading the data of object 4 of `repair/length-wrong.pdf`: the warnings.
fn length_warnings() -> Result<Vec<Warning>, Box<dyn Error>> {
    let document = open("repair/length-wrong.pdf")?;
    let mut read = StreamDataOptions::default();
    read.id.number = 4;
    document.stream_data(&Sink::in_memory(&MemorySinkOptions::default())?, &read)?;
    warnings(&document)
}

/// A tolerated wrong `Length` in object 4 warns with that object's number and the offset of its
/// data, after `stream` and LF at 226 (ISO 32000-2:2020, 7.3.8.2).
#[test]
fn warning_carries_object_number() {
    let found = length_warnings().map_err(|error| error.to_string());
    let expected = (
        String::from("ISO 32000-2:2020, 7.3.8.2"),
        Some(4),
        Some(233),
    );
    assert!(
        matches!(&found, Ok(warnings) if warnings.contains(&expected)),
        "warnings: {found:?}"
    );
}

/// Reading object 4 of `objects/header-malformed.pdf`, whose header `4 ) obj` at 203 holds a `)`
/// at 205: the warnings.
fn header_warnings() -> Result<Vec<Warning>, Box<dyn Error>> {
    let document = open("objects/header-malformed.pdf")?;
    let mut object = ObjectOptions::default();
    object.id.number = 4;
    drop(document.object(&object)?);
    warnings(&document)
}

/// An unreadable object header rebuilds the table with a warning carrying the object's number
/// and the offset of the fault (ISO 32000-2:2020, 7.5.4).
#[test]
fn repair_warning_carries_its_cause() {
    let found = header_warnings().map_err(|error| error.to_string());
    let expected = (String::from("ISO 32000-2:2020, 7.5.4"), Some(4), Some(205));
    assert!(
        matches!(&found, Ok(warnings) if warnings.contains(&expected)),
        "warnings: {found:?}"
    );
}

/// Opening `header/version-3.0.pdf`: the error's code, offset and object number.
fn header_error() -> Result<Located, Box<dyn Error>> {
    let failure = open("header/version-3.0.pdf").err().ok_or("opened")?;
    let error = failure.downcast_ref::<PdfError>().ok_or("not a PdfError")?;
    Ok((error.code(), error.offset(), error.object_number()))
}

/// A header naming no PDF version this reads fails `InvalidHeader`, with neither an offset nor an
/// object number (ISO 32000-2:2020, 7.5.2).
#[test]
fn invalid_header_carries_neither() {
    assert_eq!(
        header_error().map_err(|error| error.to_string()),
        Ok((ErrorCode::InvalidHeader, None, None)),
        "code, offset and object number"
    );
}

/// Applying, under `strict`, a mark with neither `Rect` nor `QuadPoints`: the code, or why it could
/// not be read.
fn strict_mark_without_rect() -> Result<Option<ErrorCode>, Box<dyn Error>> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/corpus/redact/mark-no-rect.pdf"
    );
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(fs::read(path)?);
    let mut options = OpenOptions::default();
    options.strict = true;
    let document = Document::open(&Source::from_bytes(&source)?, None, &options)?;
    Ok(document
        .apply_redactions(None, &ApplyRedactionsOptions::default())
        .err()
        .map(|error| error.code()))
}

/// Under `strict`, a mark without its required `Rect` is malformed, not passed over; the
/// annotation listing cannot show it, so the conformance suite cannot (ISO 32000-2:2020, 12.5.2).
#[test]
fn strict_mark_without_rect_is_malformed() {
    let expected = if cfg!(feature = "rendering") {
        ErrorCode::Malformed
    } else {
        ErrorCode::CapabilityMissing
    };
    let found = strict_mark_without_rect().map_err(|error| error.to_string());
    assert_eq!(found, Ok(Some(expected)), "code");
}

/// The corpus file `path`, opened.
#[cfg(feature = "rendering")]
fn corpus(path: &str) -> Result<Document, Box<dyn Error>> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(fs::read(format!(
        "{}/../tests/corpus/{path}",
        env!("CARGO_MANIFEST_DIR")
    ))?);
    Ok(Document::open(
        &Source::from_bytes(&source)?,
        None,
        &OpenOptions::default(),
    )?)
}

/// Stops `operation`, run on a fresh document with a callback, at each of its progress calls in
/// turn: the operation each cancellation names, until one finishes.
#[cfg(feature = "rendering")]
fn cancelled<F>(operation: F) -> Result<Vec<String>, Box<dyn Error>>
where
    F: Fn(&After) -> Result<(), Box<dyn Error>>,
{
    let mut named = Vec::new();
    for allowed in 0_u64.. {
        let stop = After {
            allowed,
            calls: AtomicU64::new(0),
        };
        match operation(&stop) {
            Ok(()) => return Ok(named),
            Err(error) => match error.downcast_ref::<PdfError>() {
                Some(found) if found.code() == ErrorCode::Cancelled => {
                    named.push(String::from(found.operation()));
                }
                _ => return Err(error),
            },
        }
    }
    Ok(named)
}

/// A redaction or a save to Gray cancelled while the renderer walks its pages names itself, not
/// `Page::render`.
#[cfg(feature = "rendering")]
#[test]
fn cancelled_render_work_names_its_operation() -> Result<(), Box<dyn Error>> {
    let redacted = cancelled(|stop| {
        let document = corpus("redact/mark-rect.pdf")?;
        document.apply_redactions(Some(stop), &ApplyRedactionsOptions::default())?;
        Ok(())
    })?;
    let saved = cancelled(|stop| {
        let document = corpus("render/output-inherited.pdf")?;
        let mut options = SaveOptions::default();
        options.color_space = Some(ColorSpace::Gray);
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        let _report: SaveReport = document.save(&sink, Some(stop), &options)?;
        Ok(())
    })?;
    let wanted = |named: &[String], operation: &str| {
        !named.is_empty() && named.iter().all(|found| found == operation)
    };
    if wanted(&redacted, "Document::apply_redactions") && wanted(&saved, "Document::save") {
        Ok(())
    } else {
        Err(format!("{redacted:?} {saved:?}").into())
    }
}
