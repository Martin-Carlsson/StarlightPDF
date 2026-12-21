//! Opens arbitrary bytes as the `save` target does, splits the document into a part per page and
//! saves the first parts as that target saves the document, again after edits and opening strictly
//! where its first bytes pick so.

#![no_main]

extern crate alloc;

mod opened;
mod policy;
mod saving;

use opened::opened;
use saving::{chosen, edit, saves, split};
use starlightpdf::arrange::{SplitBy, SplitOptions};
use starlightpdf::document::{Document, SaveOptions};

/// The most parts split from a document that are saved: each more saves a page as the first did.
const PARTS: usize = 2;

/// Saves the first [`PARTS`] parts split from `document` a page apiece, reopening strictly if
/// `strict`.
fn parts(document: &Document, options: &SaveOptions, strict: bool) {
    let mut apiece = SplitOptions::default();
    apiece.by = SplitBy::Pages;
    apiece.count = 1;
    apiece.allow_loss = true;
    if let Ok(parts) = document.split(&apiece) {
        for _ in 0..PARTS {
            let Ok(Some(part)) = parts.next() else {
                break;
            };
            saves(&part, options, strict);
        }
    }
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let (picked, file) = split(data);
    let (options, strict, edits) = chosen(picked);
    if let Some((document, _)) = opened(file, false) {
        parts(&document, &options, false);
        if edits {
            edit(&document);
            parts(&document, &options, false);
        }
    }
    if strict && let Some((document, _)) = opened(file, true) {
        parts(&document, &options, true);
    }
});
