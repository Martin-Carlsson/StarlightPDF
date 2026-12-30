//! What every benchmark case shares: opening its input and timing its operation.

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;
use std::env;
use std::fs;
use std::io::{self, Write as _};
use std::time::Instant;

use starlightpdf::PdfError;
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{BytesSourceOptions, Source};

/// A result with any error.
pub type Made<T> = Result<T, Box<dyn Error>>;

/// Opens the file the first argument names.
///
/// # Errors
///
/// Without an argument, or if the file cannot be read or opened.
pub fn open() -> Made<Document> {
    let path = env::args_os().nth(1).ok_or("usage: <case> <file>")?;
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(fs::read(path)?);
    let source = Source::from_bytes(&options)?;
    Ok(Document::open(&source, None, &OpenOptions::default())?)
}

/// Prints how many nanoseconds `operation` takes.
///
/// # Errors
///
/// That of `operation`, or of writing to stdout.
pub fn time<T, F>(operation: F) -> Made<()>
where
    F: FnOnce() -> Result<T, PdfError>,
{
    let start = Instant::now();
    let result = operation();
    let elapsed = start.elapsed().as_nanos();
    drop(result?);
    writeln!(io::stdout(), "{elapsed}")?;
    Ok(())
}
// Scratch.
