//! Peak allocation of inserting many small documents into one and saving it, and what inserting
//! pages keeps.

extern crate alloc;

use alloc::sync::Arc;

use starlightpdf::arrange::InsertPagesOptions;
use starlightpdf::document::{CreateOptions, Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::{ColorSpace, RenderOptions};
use starlightpdf::{ErrorCode, PdfError};
use starlightpdf_memory::pdf::{file, stream};
use starlightpdf_memory::{dropped, peak, retained};

/// Most bytes inserting [`DOCUMENTS`] documents and saving may hold allocated at once: 268,435,456.
const BOUND: usize = 0x1000_0000;

/// Memory budget of the document pages of one of [`PAGES`] pages are inserted into: 4 MiB.
const BUDGET: u64 = 0x40_0000;

/// The fuzz targets' decoded limit: 256 KiB.
const DECODED: u64 = 0x4_0000;

/// The documents inserted.
const DOCUMENTS: u32 = 2_500;

/// Inserts of a page of a document of [`PAGES`] pages: at 4 bytes per page each, twice [`BUDGET`].
const INSERTS: usize = 21;

/// Pages of [`shared_file`].
const LISTED: usize = 32;

/// Objects of the document a page is inserted from.
const OBJECTS: usize = 200_000;

/// Pages of the document a page is inserted from [`INSERTS`] times.
const PAGES: usize = 100_000;

/// `q Q` lines of the stream all pages of [`shared_file`] draw: about a quarter of [`WORK`] to
/// read.
const SHARED: usize = 0x8000;

/// Spaces in each stream of the content of the page whose rendering is measured.
const SPACES: usize = 4_096;

/// Streams of that content, each a path and [`SPACES`] spaces.
const STREAMS: usize = 256;

/// The fuzz targets' work limit, the most a render takes under it.
const WORK: u64 = 0x40_0000;

/// A Gray save of `gray-shared-tail.pdf` with its page inserted again is bounded in work.
///
/// Under the fuzz targets' limits it takes at most twice the work of one of the file alone and,
/// per page, two renders': one for its walk and one beside it. Where the chains of references of both pages end is more than those limits keep, so the walk
/// of the inserted page follows its chains again for each reference (ISO 32000-2:2020, 7.3.10).
///
/// # Panics
///
/// If a call fails or the save takes more work.
#[test]
fn gray_save_of_a_page_inserted_again_is_bounded() {
    let spent = |again: bool| -> Result<u64, PdfError> {
        let mut bytes = BytesSourceOptions::default();
        bytes.bytes =
            Arc::new(include_bytes!("../../corpus/optimize/gray-shared-tail.pdf").to_vec());
        let mut limits = ResourcePolicyOptions::default();
        limits.decoded_limit = Some(DECODED);
        limits.work_limit = Some(WORK);
        let policy = ResourcePolicy::new(&limits)?;
        let source = Source::from_bytes(&bytes)?;
        let document = Document::open(&source, Some(&policy), &OpenOptions::default())?;
        if again {
            document.insert_pages(&document, &InsertPagesOptions::default())?;
        }
        let mut options = SaveOptions::default();
        options.color_space = Some(ColorSpace::Gray);
        let sink = dropped()?;
        let start = starlightpdf::work_spent();
        // Either outcome: only the work counts.
        drop(document.save(&sink, None, &options));
        Ok(starlightpdf::work_spent().saturating_sub(start))
    };
    let found = spent(false)
        .and_then(|alone| Ok([alone, spent(true)?]))
        .map_err(|error| error.code());
    assert!(
        found.is_ok_and(|[alone, joined]| joined
            <= alone
                .saturating_mul(2)
                .saturating_add(WORK.saturating_mul(4))),
        "{found:?} work units"
    );
}

/// Rendering a page inserted from another document charges the target's work with reading it,
/// as rendering it in that document does.
///
/// Reads of another document's backing are charged to the document asking (ISO 32000-2:2020,
/// 7.7.3.2).
///
/// # Panics
///
/// If a call fails or rendering the inserted page takes an eighth of a unit per space less.
#[test]
fn inserted_pages_charge_reading_their_source() {
    let spent = |document: &Document| -> Result<u64, PdfError> {
        let page = document.page(&PageOptions::default())?;
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        let start = starlightpdf::work_spent();
        page.render(&sink, None, &RenderOptions::default())?;
        Ok(starlightpdf::work_spent().saturating_sub(start))
    };
    let work = || -> Result<[u64; 2], PdfError> {
        let streams = 4..STREAMS.saturating_add(4);
        let contents: Vec<String> = streams.clone().map(|at| format!("{at} 0 R")).collect();
        let mut objects = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents [{}] >>",
                contents.join(" ")
            )
            .into_bytes(),
        ];
        let spaces = " ".repeat(SPACES);
        objects.extend(streams.map(|_| stream("", format!("0 0 m 9 9 l S{spaces}").as_bytes())));
        let mut bytes = BytesSourceOptions::default();
        bytes.bytes = Arc::new(file("2.0", "\n", &objects));
        let source = Document::open(&Source::from_bytes(&bytes)?, None, &OpenOptions::default())?;
        let target = Document::create(None, &CreateOptions::default())?;
        target.insert_pages(&source, &InsertPagesOptions::default())?;
        Ok([spent(&target)?, spent(&source)?])
    };
    let found = work().map_err(|error| error.code());
    // Reading takes a quarter of a unit per byte: the inserted page may take less than half that
    // per space less.
    let less = u64::try_from(SPACES.saturating_mul(STREAMS) >> 3_u32).unwrap_or(u64::MAX);
    assert!(
        found.is_ok_and(|[inserted, own]| own.saturating_sub(inserted) < less),
        "{found:?} work units"
    );
}

/// Inserting the first page of a document of [`OBJECTS`] objects keeps less than a byte per
/// object of it.
///
/// No index of its pages, which takes 4 bytes per object, outlives the insert (ISO 32000-2:2020,
/// 7.7.3.2).
///
/// # Panics
///
/// If a call fails or the target keeps [`OBJECTS`] bytes or more.
#[test]
fn inserting_a_page_keeps_nothing_per_source_object() {
    let kept = || -> Result<usize, PdfError> {
        let mut objects = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>".to_vec(),
        ];
        objects.resize(OBJECTS, b"null".to_vec());
        let mut bytes = BytesSourceOptions::default();
        bytes.bytes = Arc::new(file("2.0", "\n", &objects));
        let source = Document::open(&Source::from_bytes(&bytes)?, None, &OpenOptions::default())?;
        let mut options = InsertPagesOptions::default();
        options.pages = Some(vec![0]);
        // The source's own reads, kept by it, before measuring.
        Document::create(None, &CreateOptions::default())?.insert_pages(&source, &options)?;
        let target = Document::create(None, &CreateOptions::default())?;
        let (inserted, held) = retained(|| target.insert_pages(&source, &options));
        inserted.map(|()| held)
    };
    let held = kept().map_err(|error| error.code());
    assert!(
        held.is_ok_and(|bytes| bytes < OBJECTS),
        "{held:?} bytes kept"
    );
}

/// [`DOCUMENTS`] one-page documents opened under one policy, each inserted after the pages before
/// it into a document created under that policy, which then saves (ISO 32000-2:2020, 7.7.3.2).
///
/// # Panics
///
/// If a call fails, the pages differ in number or the peak is 0 or over [`BOUND`].
#[test]
fn inserting_many_documents_is_bounded() {
    let (pages, top) = peak(|| -> Result<u32, PdfError> {
        let policy = ResourcePolicy::new(&ResourcePolicyOptions::default())?;
        let target = Document::create(Some(&policy), &CreateOptions::default())?;
        for width in 0..DOCUMENTS {
            let mut bytes = BytesSourceOptions::default();
            bytes.bytes = Arc::new(one_page(width));
            let source = Document::open(
                &Source::from_bytes(&bytes)?,
                Some(&policy),
                &OpenOptions::default(),
            )?;
            target.insert_pages(&source, &InsertPagesOptions::default())?;
        }
        drop(target.save(&dropped()?, None, &SaveOptions::default())?);
        target.page_count()
    });
    assert_eq!(pages.map_err(|error| error.code()), Ok(DOCUMENTS), "pages");
    assert!((1..=BOUND).contains(&top), "peak {top} bytes");
}

/// Inserting a page of a document of [`PAGES`] pages keeps less than the target's budget.
///
/// Of [`INSERTS`] inserts into a document of a [`BUDGET`] bytes budget, those past it fail
/// `BudgetExceeded`; dropping the document gives the budget back. What an insert keeps of its
/// source's page tree counts against the budget of the document inserted into
/// (ISO 32000-2:2020, 7.7.3.2).
///
/// # Panics
///
/// If a call fails otherwise or the document keeps [`BUDGET`] bytes or more.
#[test]
fn inserting_pages_keeps_within_the_budget() {
    let kept = || -> Result<usize, PdfError> {
        let last = PAGES.saturating_add(2);
        let kids: Vec<String> = (3..=last).map(|number| format!("{number} 0 R")).collect();
        let mut objects = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            format!(
                "<< /Type /Pages /Kids [{}] /Count {PAGES} >>",
                kids.join(" ")
            )
            .into_bytes(),
        ];
        objects.resize(
            last,
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>".to_vec(),
        );
        let mut bytes = BytesSourceOptions::default();
        bytes.bytes = Arc::new(file("2.0", "\n", &objects));
        let source = Document::open(&Source::from_bytes(&bytes)?, None, &OpenOptions::default())?;
        let mut options = InsertPagesOptions::default();
        options.pages = Some(vec![0]);
        // The source's own reads, kept by it, before measuring.
        Document::create(None, &CreateOptions::default())?.insert_pages(&source, &options)?;
        let mut limits = ResourcePolicyOptions::default();
        limits.memory_budget = Some(BUDGET);
        let policy = ResourcePolicy::new(&limits)?;
        let target = Document::create(Some(&policy), &CreateOptions::default())?;
        let (inserted, held) = retained(|| -> Result<(), PdfError> {
            for _ in 0..INSERTS {
                match target.insert_pages(&source, &options) {
                    Err(error) if error.code() == ErrorCode::BudgetExceeded => {}
                    other => other?,
                }
            }
            Ok(())
        });
        inserted?;
        drop(target);
        Document::create(Some(&policy), &CreateOptions::default())?
            .insert_pages(&source, &options)?;
        Ok(held)
    };
    let held = kept().map_err(|error| error.code());
    let most = usize::try_from(BUDGET).unwrap_or(usize::MAX);
    assert!(held.is_ok_and(|bytes| bytes < most), "{held:?} bytes kept");
}

/// Inserting the [`LISTED`] pages of [`shared_file`], listed, reads their content within one work
/// limit.
///
/// Over half of it, as each page's walk runs out of its share, at most all of it; beside inserting
/// them where their resources name nothing content may name, so that their content is not read
/// (ISO 32000-2:2020, 7.8.3).
///
/// # Panics
///
/// If a call fails or inserting takes more work, or half the limit or less.
#[test]
fn inserting_pages_reads_shared_content_within_one_limit() {
    let spent = |named: bool| -> Result<u64, PdfError> {
        let mut bytes = BytesSourceOptions::default();
        bytes.bytes = Arc::new(shared_file(named));
        let mut limits = ResourcePolicyOptions::default();
        limits.work_limit = Some(WORK);
        let policy = ResourcePolicy::new(&limits)?;
        let source = Document::open(
            &Source::from_bytes(&bytes)?,
            Some(&policy),
            &OpenOptions::default(),
        )?;
        let target = Document::create(None, &CreateOptions::default())?;
        let mut options = InsertPagesOptions::default();
        options.pages = Some((0..u32::try_from(LISTED).unwrap_or_default()).collect());
        let start = starlightpdf::work_spent();
        target.insert_pages(&source, &options)?;
        Ok(starlightpdf::work_spent().saturating_sub(start))
    };
    let found = spent(false)
        .and_then(|plain| Ok([plain, spent(true)?]))
        .map_err(|error| error.code());
    let half = WORK.checked_div(2).unwrap_or_default();
    assert!(
        found.is_ok_and(|[plain, walked]| plain.saturating_add(half) < walked
            && walked <= plain.saturating_add(WORK)),
        "{found:?} work units"
    );
}

/// A one-page document whose content sets the line width `width` (ISO 32000-2:2020, 7.7.3.3,
/// 8.4.3.2).
fn one_page(width: u32) -> Vec<u8> {
    file(
        "2.0",
        " \n",
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << >> /Contents 4 0 R >>"
                .to_vec(),
            stream("", format!("{width} w").as_bytes()),
        ],
    )
}

/// A file of [`LISTED`] pages, each drawing a stream of its own and one of [`SHARED`] lines of
/// `q Q`.
///
/// Each inherits from the root resources that hold an image, named as one where `named`, else
/// under a key no content names (ISO 32000-2:2020, 7.7.3.4, 7.8.3).
fn shared_file(named: bool) -> Vec<u8> {
    let kids: Vec<String> = (0..LISTED)
        .map(|at| format!("{} 0 R", at.saturating_mul(2).saturating_add(5)))
        .collect();
    let category = if named { "XObject" } else { "Unnamed" };
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /MediaBox [0 0 10 10] /Resources << /{category} << /Im 4 0 R >> >> \
             /Count {LISTED} /Kids [{}] >>",
            kids.join(" ")
        )
        .into_bytes(),
        stream("", "q Q\n".repeat(SHARED).as_bytes()),
        stream(
            "/Type /XObject /Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray \
             /BitsPerComponent 8",
            b"\0",
        ),
    ];
    for at in 0..LISTED {
        let own = at.saturating_mul(2).saturating_add(6);
        objects.push(
            format!("<< /Type /Page /Parent 2 0 R /Contents [{own} 0 R 3 0 R] >>").into_bytes(),
        );
        objects.push(stream("", b"q Q"));
    }
    file("2.0", "\n", &objects)
}
