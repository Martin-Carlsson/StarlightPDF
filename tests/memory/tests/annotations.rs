//! Bytes allocated in all listing a page's annotations, all in one object stream, and reading each;
//! work of reading the link on each page of many.

extern crate alloc;

use alloc::sync::Arc;
use std::path::PathBuf;

use starlightpdf::PdfError;
use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{BytesSourceOptions, FileSourceOptions, Source};
use starlightpdf::limits::ResourcePolicy;
use starlightpdf_memory::pdf::file;
use starlightpdf_memory::{allocated, policy};

/// Most bytes opening the file, listing the annotations and reading each may allocate in all;
/// measured 16,217,725 without a policy and 20,094,270 under [`DECODED`].
///
/// Decoding the stream again for each allocated over 400 MB without a policy and 7 GB under
/// [`DECODED`].
const BOUND: usize = 32 << 20;

/// A decoded limit under which the store keeps a quarter of it, too little to keep the object
/// stream whole.
const DECODED: u64 = 1 << 20;

/// Pages under each kid of the root in [`links_on_every_page_read_in_linear_work`].
const FANOUT: u32 = 16;

/// 5,000 annotations in one object stream that decodes to 558,416 bytes (ISO 32000-2:2020,
/// 7.5.7).
const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../corpus/render/render-annotations-one-stream.pdf"
);

/// Pages of the smaller file of [`links_on_every_page_read_in_linear_work`].
const LINKED: u32 = 256;

/// Each annotation is read without decoding its object stream again from its start, also where
/// too little of it is kept to keep it whole.
///
/// # Panics
///
/// If the policy fails, the count is not 5,000 or the bytes pass [`BOUND`].
#[test]
fn annotations_in_one_object_stream_decode_it_once() {
    let tight = policy(DECODED);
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

/// The work units reading the link on each page of a document of `pages` pages takes, a multiple
/// of [`FANOUT`], each link to the next page and the last to the first.
///
/// The root's kids are nodes of [`FANOUT`] pages each, so reading a page's attributes reads few
/// kids (ISO 32000-2:2020, 7.7.3.3).
///
/// # Errors
///
/// If a call fails or a target is not its page.
fn linked(pages: u32) -> Result<u64, String> {
    let nodes = pages.checked_div(FANOUT).unwrap_or(0);
    let page = |index: u32| {
        index
            .saturating_mul(2)
            .saturating_add(nodes)
            .saturating_add(3)
    };
    let next = |index: u32| index.saturating_add(1).checked_rem(pages).unwrap_or(0);
    let references = |numbers: &mut dyn Iterator<Item = u32>| {
        numbers
            .map(|number| format!("{number} 0 R"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut objects = vec![
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        format!(
            "<< /Type /Pages /Count {pages} /Kids [{}] >>",
            references(&mut (0..nodes).map(|node| node.saturating_add(3)))
        ),
    ];
    for node in 0..nodes {
        let first = node.saturating_mul(FANOUT);
        objects.push(format!(
            "<< /Type /Pages /Parent 2 0 R /Count {FANOUT} /Kids [{}] >>",
            references(&mut (first..first.saturating_add(FANOUT)).map(page))
        ));
    }
    for index in 0..pages {
        let parent = index.checked_div(FANOUT).unwrap_or(0).saturating_add(3);
        objects.push(format!(
            "<< /Type /Page /Parent {parent} 0 R /MediaBox [0 0 100 100] /Annots [{} 0 R] >>",
            page(index).saturating_add(1)
        ));
        objects.push(format!(
            "<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /Dest [{} 0 R /Fit] >>",
            page(next(index))
        ));
    }
    let mut bytes = BytesSourceOptions::default();
    bytes.bytes = Arc::new(file("1.7", " \n", &objects));
    let read = || -> Result<Option<u64>, PdfError> {
        let document = Document::open(&Source::from_bytes(&bytes)?, None, &OpenOptions::default())?;
        let start = starlightpdf::work_spent();
        for index in 0..pages {
            let mut options = PageOptions::default();
            options.index = index;
            let annotations = document.page(&options)?.annotations()?;
            let target = annotations.next()?.map(|link| link.info()).transpose()?;
            let shown = next(index).saturating_add(1);
            if target.map(|info| info.target) != Some(format!("#page={shown}&view=Fit")) {
                return Ok(None);
            }
        }
        Ok(Some(starlightpdf::work_spent().saturating_sub(start)))
    };
    match read() {
        Ok(Some(work)) => Ok(work),
        Ok(None) => Err(String::from("a target is not its page")),
        Err(error) => Err(format!("{error:?}")),
    }
}

/// Reading the link on each page, each to another page, takes work linear in the pages.
///
/// Twice the pages take at most three times the work, where reading the page tree again for each
/// link quadruples it (ISO 32000-2:2020, 12.5.6.5, 12.3.2.2).
///
/// # Panics
///
/// If a call fails, a target is wrong or the work passes the bound.
#[test]
fn links_on_every_page_read_in_linear_work() {
    let found = (linked(LINKED), linked(LINKED.saturating_mul(2)));
    assert!(found.0.is_ok() && found.1.is_ok(), "{found:?}");
    let (Ok(small), Ok(large)) = found else {
        return;
    };
    assert!(
        large <= small.saturating_mul(3),
        "{small} then {large} units"
    );
}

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
