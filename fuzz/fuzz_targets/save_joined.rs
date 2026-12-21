//! Opens arbitrary bytes as the `save` target does, edits where its first bytes pick so, then
//! inserts pages those bytes pick, then the whole document, into itself and saves it as that
//! target saves the document.

#![no_main]

extern crate alloc;

mod opened;
mod policy;
mod saving;

use opened::opened;
use saving::{chosen, edit, saves, split};
use starlightpdf::arrange::InsertPagesOptions;
use starlightpdf::document::{Document, SaveOptions};

/// The most pages a listed insert copies.
const LISTED: usize = 4;

/// Inserts pages of `document` into itself, then every page after its own, allowing loss, and
/// saves it as [`saves`] does if either inserted.
///
/// The first pages go before the page `picked`'s fourth byte gives, else the first; its next
/// [`LISTED`] bytes give them, else the last page alone; each byte modulo the page count.
fn joined(document: &Document, options: &SaveOptions, picked: &[u8]) {
    let mut insert = InsertPagesOptions::default();
    insert.allow_loss = true;
    let listed = if let Ok(count) = document.page_count()
        && let Some(last) = count.checked_sub(1)
    {
        let page = |byte: &u8| u32::from(*byte).checked_rem(count).unwrap_or_default();
        let pages: Vec<u32> = picked.iter().skip(4).take(LISTED).map(page).collect();
        let mut some = InsertPagesOptions::default();
        some.allow_loss = true;
        some.index = Some(picked.get(3).map_or(0, page));
        some.pages = Some(if pages.is_empty() { vec![last] } else { pages });
        document.insert_pages(document, &some).is_ok()
    } else {
        false
    };
    if document.insert_pages(document, &insert).is_ok() || listed {
        saves(document, options, false);
    }
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let (picked, file) = split(data);
    let (options, _, edits) = chosen(picked);
    if let Some((document, _)) = opened(file, false) {
        if edits {
            edit(&document);
        }
        joined(&document, &options, picked);
    }
});
