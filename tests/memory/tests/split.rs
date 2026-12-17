//! Work of saving parts.

extern crate alloc;

use alloc::sync::Arc;

use starlightpdf::PdfError;
use starlightpdf::arrange::{SplitBy, SplitOptions};
use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf_memory::dropped;
use starlightpdf_memory::pdf::{file, stream};

/// Pages of [`shared_file`].
const PAGES: u32 = 32;

/// `q Q` lines, or entries of an inline image, of the stream all pages of [`shared_file`] draw:
/// about a quarter of [`WORK`] to read.
const SHARED: usize = 0x8000;

/// The work limit, and so of all the content walks of a part: 4 Mi units.
const WORK: u64 = 0x40_0000;

/// The work saving the parts of [`shared_file`] in `count` pages charges.
///
/// # Errors
///
/// Where a call fails.
fn saved(shared: &[u8], own: bool, named: bool, count: u32) -> Result<u64, PdfError> {
    let mut bytes = BytesSourceOptions::default();
    bytes.bytes = Arc::new(shared_file(shared, own, named));
    let mut limits = ResourcePolicyOptions::default();
    limits.work_limit = Some(WORK);
    let policy = ResourcePolicy::new(&limits)?;
    let document = Document::open(
        &Source::from_bytes(&bytes)?,
        Some(&policy),
        &OpenOptions::default(),
    )?;
    let mut options = SplitOptions::default();
    options.by = SplitBy::Pages;
    options.count = count;
    let parts = document.split(&options)?;
    let start = starlightpdf::work_spent();
    while let Some(part) = parts.next()? {
        drop(part.save(&dropped()?, None, &SaveOptions::default())?);
    }
    Ok(starlightpdf::work_spent().saturating_sub(start))
}

/// Saving parts of pages that draw one large stream reads their content within one work limit.
///
/// One part of all pages whose content is the stream beside its own, whose reads run out of the
/// limit, also where the stream is an inline image's entries, and a part per page whose content
/// is only the stream, read once; beside saving the same parts whose resources name nothing
/// content may name, so that their content is not read (ISO 32000-2:2020, 7.8.3, 8.9.7).
///
/// # Panics
///
/// If a call fails or saving takes more work, or a part of all pages half the limit or less.
#[test]
fn saving_parts_reads_shared_content_within_one_limit() {
    let half = WORK.checked_div(2).unwrap_or_default();
    let lines = "q Q\n".repeat(SHARED);
    let entries = format!("BI {}", "/K 0 ".repeat(SHARED));
    for (at, (shared, own, count, least)) in [
        (&lines, true, PAGES, half),
        (&entries, true, PAGES, half),
        (&lines, false, 1, 0),
    ]
    .into_iter()
    .enumerate()
    {
        let found = saved(shared.as_bytes(), own, false, count)
            .and_then(|plain| Ok([plain, saved(shared.as_bytes(), own, true, count)?]))
            .map_err(|error| error.code());
        assert!(
            found.is_ok_and(|[plain, walked]| plain.saturating_add(least) < walked
                && walked <= plain.saturating_add(WORK)),
            "case {at}: {found:?} work units"
        );
    }
}

/// A file of [`PAGES`] pages, each drawing the stream `shared`.
///
/// Beside it each draws one of its own where `own`; each inherits from the root resources that
/// hold an image, named as one where `named`, else under a key no content names
/// (ISO 32000-2:2020, 7.7.3.4, 7.8.3).
fn shared_file(shared: &[u8], own: bool, named: bool) -> Vec<u8> {
    let pages = usize::try_from(PAGES).unwrap_or_default();
    let kids: Vec<String> = (0..pages)
        .map(|at| format!("{} 0 R", at.saturating_mul(2).saturating_add(5)))
        .collect();
    let category = if named { "XObject" } else { "Unnamed" };
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /MediaBox [0 0 10 10] /Resources << /{category} << /Im 4 0 R >> >> \
             /Count {PAGES} /Kids [{}] >>",
            kids.join(" ")
        )
        .into_bytes(),
        stream("", shared),
        stream(
            "/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray \
             /BitsPerComponent 8",
            b"\0",
        ),
    ];
    for at in 0..pages {
        let own_stream = at.saturating_mul(2).saturating_add(6);
        let contents = if own {
            format!("[{own_stream} 0 R 3 0 R]")
        } else {
            String::from("3 0 R")
        };
        objects.push(format!("<< /Type /Page /Parent 2 0 R /Contents {contents} >>").into_bytes());
        objects.push(stream("", b"q Q"));
    }
    file("2.0", "\n", &objects)
}
