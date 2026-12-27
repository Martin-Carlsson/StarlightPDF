//! Reading back what a target saved.

use alloc::sync::Arc;

use starlightpdf::PdfError;
use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::extract::BlocksOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::ResourcePolicy;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;

/// The page's text and render of the file `bytes` opened strictly.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](starlightpdf::ErrorCode::Malformed) when the file or its text is malformed.
pub(crate) fn read(bytes: Vec<u8>, policy: &ResourcePolicy) -> Result<(), PdfError> {
    let mut options = OpenOptions::default();
    options.strict = true;
    let document = Document::open(&source(bytes)?, Some(policy), &options)?;
    let page = document.page(&PageOptions::default())?;
    let blocks = page.blocks(&BlocksOptions::default())?;
    while blocks.next()?.is_some() {}
    let mut rendering = RenderOptions::default();
    rendering.fit = Some(32);
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(page.render(&sink, None, &rendering));
    Ok(())
}

/// A source of `bytes`.
///
/// # Errors
///
/// As [`Source::from_bytes`].
pub(crate) fn source(bytes: Vec<u8>) -> Result<Source, PdfError> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(bytes);
    Source::from_bytes(&options)
}
