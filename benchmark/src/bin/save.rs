//! Times saving a document of one large unfiltered image.

use benchmark::{Made, open, time};
use starlightpdf::document::SaveOptions;
use starlightpdf::output::{MemorySinkOptions, Sink};

/// Runs the case.
///
/// # Errors
///
/// If it fails.
fn main() -> Made<()> {
    let document = open()?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    time(|| document.save(&sink, None, &SaveOptions::default()))
}
