//! Opens arbitrary bytes as a document and renders its first page, small: the page tree, its boxes,
//! annotations, optional content and every resource dictionary come from the input. One length in five opens
//! strictly, one in three renders for print.

#![no_main]

extern crate alloc;

use alloc::sync::Arc;

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::{RenderOptions, RenderUsage};

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(data.to_vec());
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(1_u64 << 20_u32);
    let mut options = RenderOptions::default();
    options.fit = Some(32);
    if data.len().is_multiple_of(3) {
        options.usage = RenderUsage::Print;
    }
    let mut opening = OpenOptions::default();
    opening.strict = data.len().is_multiple_of(5);
    drop(
        Source::from_bytes(&source)
            .and_then(|made| Document::open(&made, Some(&ResourcePolicy::new(&limits)?), &opening))
            .and_then(|document| {
                document.page(&PageOptions::default())?.render(
                    &Sink::in_memory(&MemorySinkOptions::default())?,
                    None,
                    &options,
                )
            }),
    );
});
