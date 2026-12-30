//! Times decoding one `FlateDecode` stream of page content.

use benchmark::{Made, open, time};
use starlightpdf::objects::StreamDataOptions;
use starlightpdf::output::{MemorySinkOptions, Sink};

/// Runs the case.
///
/// # Errors
///
/// If it fails.
fn main() -> Made<()> {
    let document = open()?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let mut options = StreamDataOptions::default();
    options.decode = true;
    // The page's content, as `inputs` numbers it.
    options.id.number = 5;
    time(|| document.stream_data(&sink, &options))
}
