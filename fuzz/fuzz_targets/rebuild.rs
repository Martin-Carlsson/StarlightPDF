//! Opens arbitrary bytes, rebuilding a damaged file, and strictly too for one length in five, and reads its
//! version, catalog, information dictionary, objects, bookmarks, first page and its first annotations, and
//! warnings.

#![no_main]

extern crate alloc;

mod policy;

use alloc::sync::Arc;

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::ResourcePolicy;
use starlightpdf::objects::{ObjectOptions, StreamDataOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::page::{Boundary, BoundaryOptions};

/// The most annotations read: each one's info reads its page's `Annots` again, so thousands take
/// longer than a fuzz input may.
const ANNOTATIONS: usize = 16;

/// Reads each bookmark of `document` and its children, depth-first.
fn bookmarks(document: &Document) {
    let Ok(top) = document.bookmarks() else {
        return;
    };
    let mut levels = vec![top];
    while let Some(level) = levels.last() {
        let Ok(Some(bookmark)) = level.next() else {
            drop(levels.pop());
            continue;
        };
        drop(bookmark.info());
        if let Ok(children) = bookmark.children() {
            levels.push(children);
        }
    }
}

/// Reads from `document` what the target's doc names.
fn read(document: &Document) {
    drop(document.page_count());
    drop(document.version());
    drop(document.encryption());
    drop(document.catalog());
    drop(document.info_dictionary());
    bookmarks(document);
    for number in 1..=16 {
        let mut object = ObjectOptions::default();
        object.id.number = number;
        drop(document.object(&object));
        let mut stream = StreamDataOptions::default();
        stream.decode = true;
        stream.id = object.id;
        drop(
            Sink::in_memory(&MemorySinkOptions::default())
                .and_then(|sink| document.stream_data(&sink, &stream)),
        );
    }
    if let Ok(page) = document.page(&PageOptions::default()) {
        for kind in [
            Boundary::Art,
            Boundary::Bleed,
            Boundary::Crop,
            Boundary::Media,
            Boundary::Trim,
        ] {
            let mut boundary = BoundaryOptions::default();
            boundary.kind = kind;
            drop(page.boundary(&boundary));
        }
        drop(page.rotation());
        drop(page.id());
        if let Ok(annotations) = page.annotations() {
            for _ in 0..ANNOTATIONS {
                let Ok(Some(annotation)) = annotations.next() else {
                    break;
                };
                drop(annotation.info());
            }
        }
    }
    if let Ok(warnings) = document.warnings() {
        while let Ok(Some(_)) = warnings.next() {}
    }
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(data.to_vec());
    let limits = policy::limits();
    let modes = if data.len().is_multiple_of(5) { 2 } else { 1 };
    for strict in [false, true].into_iter().take(modes) {
        let mut opening = OpenOptions::default();
        opening.strict = strict;
        if let Ok(document) = Source::from_bytes(&source)
            .and_then(|made| Document::open(&made, Some(&ResourcePolicy::new(&limits)?), &opening))
        {
            read(&document);
        }
    }
});
