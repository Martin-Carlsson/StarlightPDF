//! Opens arbitrary bytes as a document, and strictly too for one length in five, and counts its pages.

#![no_main]

extern crate alloc;

mod reads;

use starlightpdf::document::{Document, OpenOptions};

use reads::Counting;

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let counting = Counting::new(data);
    let modes = if data.len().is_multiple_of(5) { 2 } else { 1 };
    for strict in [false, true].into_iter().take(modes) {
        let mut opening = OpenOptions::default();
        opening.strict = strict;
        drop(
            Counting::source(&counting)
                .and_then(|source| Document::open(&source, None, &opening))
                .and_then(|document| document.page_count()),
        );
    }
    counting.bound();
});
