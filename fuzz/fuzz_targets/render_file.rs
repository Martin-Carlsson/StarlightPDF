//! Opens arbitrary bytes as a document and renders its first page, small: the page tree, its boxes,
//! annotations, optional content and every resource dictionary come from the input. One length in five also opens
//! strictly, one in three also renders for print.

#![no_main]

extern crate alloc;

mod policy;

use alloc::sync::Arc;

use starlightpdf::PdfError;
use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::ResourcePolicy;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::{RenderOptions, RenderUsage};

/// Renders the first page of `document` small, for `usage`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`](starlightpdf::ErrorCode::BudgetExceeded), [`ErrorCode::CapabilityMissing`](starlightpdf::ErrorCode::CapabilityMissing), [`ErrorCode::DocumentClosed`](starlightpdf::ErrorCode::DocumentClosed), [`ErrorCode::InvalidArgument`](starlightpdf::ErrorCode::InvalidArgument), [`ErrorCode::Io`](starlightpdf::ErrorCode::Io), [`ErrorCode::LimitExceeded`](starlightpdf::ErrorCode::LimitExceeded), [`ErrorCode::Malformed`](starlightpdf::ErrorCode::Malformed), [`ErrorCode::NotImplemented`](starlightpdf::ErrorCode::NotImplemented), [`ErrorCode::StaleHandle`](starlightpdf::ErrorCode::StaleHandle), [`ErrorCode::Unsupported`](starlightpdf::ErrorCode::Unsupported).
fn render(document: &Document, usage: RenderUsage) -> Result<(), PdfError> {
    let mut options = RenderOptions::default();
    options.fit = Some(32);
    options.usage = usage;
    document
        .page(&PageOptions::default())?
        .render(
            &Sink::in_memory(&MemorySinkOptions::default())?,
            None,
            &options,
        )
        .map(drop)
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(data.to_vec());
    let limits = policy::limits();
    let modes = if data.len().is_multiple_of(5) { 2 } else { 1 };
    for strict in [false, true].into_iter().take(modes) {
        let mut opening = OpenOptions::default();
        opening.strict = strict;
        let Ok(document) = Source::from_bytes(&source)
            .and_then(|made| Document::open(&made, Some(&ResourcePolicy::new(&limits)?), &opening))
        else {
            continue;
        };
        drop(render(&document, RenderUsage::default()));
        if !strict && data.len().is_multiple_of(3) {
            drop(render(&document, RenderUsage::Print));
        }
    }
});
