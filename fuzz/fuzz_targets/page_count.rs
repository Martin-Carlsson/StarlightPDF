//! Opens arbitrary bytes as a document, and strictly too for one length in five, and counts its pages.

#![no_main]

extern crate alloc;

use alloc::sync::Arc;

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{BytesSourceOptions, Source};

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(data.to_vec());
    let modes = if data.len().is_multiple_of(5) { 2 } else { 1 };
    for strict in [false, true].into_iter().take(modes) {
        let mut opening = OpenOptions::default();
        opening.strict = strict;
        drop(
            Source::from_bytes(&options)
                .and_then(|source| Document::open(&source, None, &opening))
                .and_then(|document| document.page_count()),
        );
    }
});
