//! Bytes allocated in all listing a page's annotations, all in one object stream, and reading each.

use std::path::PathBuf;

use starlightpdf::PdfError;
use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf_memory::allocated;

/// 5,000 annotations in one object stream that decodes to 558,416 bytes (ISO 32000-2:2020,
/// 7.5.7).
const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../corpus/render/render-annotations-one-stream.pdf"
);

/// Most bytes opening the file, listing the annotations and reading each may allocate in all;
/// measured 15,418,418. Decoding the stream again for each allocated over 400 MB.
const BOUND: usize = 32 << 20;

/// Each annotation is read without decoding its object stream again from its start.
#[test]
fn annotations_in_one_object_stream_decode_it_once() {
    let mut source = FileSourceOptions::default();
    source.file = PathBuf::from(FILE);
    let (count, bytes) = allocated(|| -> Result<usize, PdfError> {
        let document = Document::open(&Source::from_file(&source)?, None, &OpenOptions::default())?;
        let page = document.page(&PageOptions::default())?;
        let annotations = page.annotations()?;
        let mut count = 0_usize;
        while let Some(annotation) = annotations.next()? {
            drop(annotation.info()?);
            count = count.saturating_add(1);
        }
        Ok(count)
    });
    assert_eq!(
        count.map_err(|error| error.code()),
        Ok(5_000),
        "annotations"
    );
    assert!(bytes <= BOUND, "{bytes} bytes");
}
