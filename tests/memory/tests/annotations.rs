//! Bytes allocated in all listing a page's annotations, all in one object stream, and reading each.

use std::path::PathBuf;

use starlightpdf::PdfError;
use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf_memory::allocated;

/// 5,000 annotations in one object stream that decodes to 558,416 bytes (ISO 32000-2:2020,
/// 7.5.7).
const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../corpus/render/render-annotations-one-stream.pdf"
);

/// Most bytes opening the file, listing the annotations and reading each may allocate in all;
/// measured 16,217,725 without a policy and 20,094,270 under [`DECODED`]. Decoding the stream
/// again for each allocated over 400 MB without a policy and 7 GB under [`DECODED`].
const BOUND: usize = 32 << 20;

/// A decoded limit under which the store keeps a quarter of it, too little to keep the object
/// stream whole.
const DECODED: u64 = 1 << 20;

/// Opens the file under `policy`, lists the annotations and reads each; how many, and the bytes
/// allocated.
fn read_each(policy: Option<&ResourcePolicy>) -> (Result<usize, PdfError>, usize) {
    let mut source = FileSourceOptions::default();
    source.file = PathBuf::from(FILE);
    allocated(|| -> Result<usize, PdfError> {
        let document = Document::open(
            &Source::from_file(&source)?,
            policy,
            &OpenOptions::default(),
        )?;
        let page = document.page(&PageOptions::default())?;
        let annotations = page.annotations()?;
        let mut count = 0_usize;
        while let Some(annotation) = annotations.next()? {
            drop(annotation.info()?);
            count = count.saturating_add(1);
        }
        Ok(count)
    })
}

/// Each annotation is read without decoding its object stream again from its start, also where
/// too little of it is kept to keep it whole.
#[test]
fn annotations_in_one_object_stream_decode_it_once() {
    let mut options = ResourcePolicyOptions::default();
    options.decoded_limit = Some(DECODED);
    let tight = ResourcePolicy::new(&options);
    assert!(tight.is_ok(), "policy");
    for policy in [None, tight.as_ref().ok()] {
        let (count, bytes) = read_each(policy);
        assert_eq!(
            count.map_err(|error| error.code()),
            Ok(5_000),
            "annotations"
        );
        assert!(bytes <= BOUND, "{bytes} bytes");
    }
}
