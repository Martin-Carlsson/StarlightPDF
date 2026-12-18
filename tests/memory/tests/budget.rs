//! Per-object bookkeeping within the memory budget: counting the pages of a file without a
//! cross-reference table, saving a million objects and splitting a page off a million pages.

extern crate alloc;

use alloc::sync::Arc;
use core::fmt::Debug;
use std::io::{self, Cursor, Write as _};
use std::thread;

use starlightpdf::arrange::{SplitBy, SplitOptions};
use starlightpdf::document::{CloseOptions, Document, OpenOptions, SaveOptions};
use starlightpdf::input::{ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::{ErrorCode, PdfError};
use starlightpdf_memory::dropped;
use starlightpdf_memory::generated::{NODE, Records, Render, Tree, Virtual, overflow};

/// The budget counting fails within, 16 MiB.
const COUNT_BUDGET: u64 = 1 << 24;

/// Bytes of a cross-reference entry (ISO 32000-2:2020, 7.5.4).
const ENTRY: u64 = 20;

/// Objects of the files counted and saved.
const OBJECTS: u64 = 1_000_000;

/// Bytes of a page with its own objects, padded with spaces.
const PAGE: u64 = 128;

/// Bytes of any other small object, padded with spaces.
const RECORD: u64 = 64;

/// Pages of the file saved: with their contents and resources, 5,265 nodes and the catalog,
/// [`OBJECTS`].
const SAVED_PAGES: u64 = 331_578;

/// The budget two documents counted share, 48 MiB.
const SHARED_BUDGET: u64 = 3 << 24;

/// The budget saving and splitting fail within, 2 MiB.
const SMALL_BUDGET: u64 = 1 << 21;

/// Objects of the file split: [`SPLIT_PAGES`], 15,875 nodes and the catalog.
const SPLIT_OBJECTS: u64 = 1_015_876;

/// Pages of the file split.
const SPLIT_PAGES: u64 = 1_000_000;

/// Pages of the file counted: with 15,627 nodes and the catalog, [`OBJECTS`].
const UNLISTED_PAGES: u32 = 984_372;

/// A file laid out in runs of records.
#[derive(Default)]
struct Laid {
    /// The file.
    file: Virtual,
    /// Its runs of objects.
    runs: Vec<Run>,
}

impl Laid {
    /// Appends `count` objects, numbered on from `first`, as records of `width` bytes.
    fn add(&mut self, first: u64, count: u64, width: u64, render: Render) -> Option<()> {
        let start = self
            .file
            .push(Box::new(Records::new(count, width, render)))?;
        self.runs.push(Run {
            count,
            first,
            start,
            width,
        });
        Some(())
    }
}

/// Objects in fixed-width records, numbered on from `first`.
#[derive(Clone, Copy)]
struct Run {
    /// Objects.
    count: u64,
    /// The first's number.
    first: u64,
    /// The first's offset.
    start: u64,
    /// Bytes of each.
    width: u64,
}

/// Counts the pages of `file` under `policy`, keeping it open.
///
/// # Errors
///
/// As [`Document::open`] and [`Document::page_count`].
fn counted(file: &Arc<dyn ReadAt>, policy: &ResourcePolicy) -> Result<(Document, u32), PdfError> {
    let source = Source::from_read_at(file, &ReadAtSourceOptions::default())?;
    let document = Document::open(&source, Some(policy), &OpenOptions::default())?;
    let pages = document.page_count()?;
    Ok((document, pages))
}

/// Counts the pages of the file without a table under the default budget and [`COUNT_BUDGET`],
/// each `runs` times under one policy.
///
/// # Panics
///
/// Unless every count gives [`UNLISTED_PAGES`] and `BudgetExceeded` respectively.
fn counting(runs: u8) {
    let file = generated(UNLISTED_PAGES.into(), false, false, OBJECTS);
    let count = |budget| {
        repeated(budget, runs, &|policy| {
            file.as_ref().map(|found| pages(found, policy))
        })
    };
    assert_eq!(count(None), Some(Ok(UNLISTED_PAGES)), "default budget");
    assert_eq!(
        count(Some(COUNT_BUDGET)),
        Some(Err(ErrorCode::BudgetExceeded)),
        "16 MiB"
    );
}

/// Counting the pages of a file of [`OBJECTS`] objects without a cross-reference table fails
/// `BudgetExceeded` under [`COUNT_BUDGET`] and succeeds under the default.
///
/// A reader rebuilds the table from the objects (ISO 32000-2:2020, 7.5.4).
#[test]
fn counting_pages_without_a_table_keeps_within_the_budget() {
    counting(1);
}

/// Documents of one policy share its budget: with one counted file open, counting another fails
/// `BudgetExceeded`, and succeeds once the first is closed and dropped.
#[test]
fn documents_of_one_policy_share_the_budget() {
    sharing(1);
}

/// Renders the cross-reference entry of object `number` of `runs` (ISO 32000-2:2020, 7.5.4).
///
/// # Errors
///
/// If `number` is in no run, or a number overflows.
fn entry(runs: &[Run], number: u64, line: &mut Cursor<&mut [u8]>) -> io::Result<()> {
    if number == 0 {
        return line.write_all(b"0000000000 65535 f\r\n");
    }
    let offset = runs
        .iter()
        .find_map(|run| {
            let within = number.checked_sub(run.first)?;
            (within < run.count).then(|| run.start.checked_add(within.checked_mul(run.width)?))?
        })
        .ok_or_else(overflow)?;
    write!(line, "{offset:010} 00000 n\r\n")
}

/// The file of `pages` pages in a page tree and the catalog, the last of `objects` objects.
///
/// Each page has its own contents and resources if `own` (ISO 32000-2:2020, 7.7.3); the file
/// has a cross-reference table if `table`, else a trailer without one (7.5.4, 7.5.5).
fn generated(pages: u64, own: bool, table: bool, objects: u64) -> Option<Arc<dyn ReadAt>> {
    let tree = Arc::new(Tree::new(pages)?);
    let root = tree.root()?;
    let extra = if own { pages.checked_mul(2)? } else { 0 };
    let catalog = root.checked_add(extra)?.checked_add(1)?;
    if catalog != objects {
        return None;
    }
    let mut laid = Laid::default();
    let _: u64 = laid.file.text("%PDF-2.0\n".to_owned())?;
    let leaves = Arc::clone(&tree);
    let width = if own { PAGE } else { RECORD };
    laid.add(
        1,
        pages,
        width,
        Box::new(move |index, line| page(&leaves, own, index, line)),
    )?;
    let nodes = Arc::clone(&tree);
    laid.add(
        pages.checked_add(1)?,
        tree.nodes()?,
        NODE,
        Box::new(move |record, line| nodes.node(record, line)),
    )?;
    if own {
        let contents = root.checked_add(1)?;
        laid.add(
            contents,
            pages,
            RECORD,
            Box::new(move |index, line| {
                let number = contents.checked_add(index).ok_or_else(overflow)?;
                write!(
                    line,
                    "{number} 0 obj\n<< /Length 0 >>\nstream\n\nendstream\nendobj\n"
                )
            }),
        )?;
        let resources = contents.checked_add(pages)?;
        laid.add(
            resources,
            pages,
            RECORD,
            Box::new(move |index, line| {
                let number = resources.checked_add(index).ok_or_else(overflow)?;
                write!(line, "{number} 0 obj\n<< /ProcSet [/PDF] >>\nendobj\n")
            }),
        )?;
    }
    let text = format!("{catalog} 0 obj\n<< /Type /Catalog /Pages {root} 0 R >>\nendobj\n");
    laid.add(
        catalog,
        1,
        u64::try_from(text.len()).ok()?,
        Box::new(move |_, line| line.write_all(text.as_bytes())),
    )?;
    let Laid { mut file, runs } = laid;
    let size = catalog.checked_add(1)?;
    let trailer = format!("trailer\n<< /Size {size} /Root {catalog} 0 R >>\n");
    if table {
        let xref = file.text(format!("xref\n0 {size}\n"))?;
        let _: u64 = file.push(Box::new(Records::new(
            size,
            ENTRY,
            Box::new(move |number, line| entry(&runs, number, line)),
        )))?;
        let _: u64 = file.text(format!("{trailer}startxref\n{xref}\n%%EOF\n"))?;
    } else {
        let _: u64 = file.text(format!("{trailer}%%EOF\n"))?;
    }
    Some(Arc::new(file))
}

/// Renders page `index` of `tree`, naming its own contents and resources if `own`.
///
/// # Errors
///
/// If a number overflows or the object does not fit in `line`.
fn page(tree: &Tree, own: bool, index: u64, line: &mut Cursor<&mut [u8]>) -> io::Result<()> {
    let number = index.checked_add(1).ok_or_else(overflow)?;
    let parent = tree.parent(index).ok_or_else(overflow)?;
    write!(line, "{number} 0 obj\n<< /Type /Page /Parent {parent} 0 R ")?;
    if own {
        let contents = tree
            .root()
            .and_then(|root| root.checked_add(1)?.checked_add(index))
            .ok_or_else(overflow)?;
        let resources = contents.checked_add(tree.leaves()).ok_or_else(overflow)?;
        write!(line, "/Contents {contents} 0 R /Resources {resources} 0 R ")?;
    }
    line.write_all(b">>\nendobj\n")
}

/// Counts the pages of `file` under `policy`.
///
/// # Errors
///
/// As [`counted`].
fn pages(file: &Arc<dyn ReadAt>, policy: &ResourcePolicy) -> Result<u32, ErrorCode> {
    counted(file, policy)
        .map(|found| found.1)
        .map_err(|error| error.code())
}

/// Runs `operation` `runs` times under one policy of `budget`, `None` the default; its result,
/// or the policy's error.
///
/// # Panics
///
/// If a run gives another result than the first.
fn repeated<T>(
    budget: Option<u64>,
    runs: u8,
    operation: &dyn Fn(&ResourcePolicy) -> Option<Result<T, ErrorCode>>,
) -> Option<Result<T, ErrorCode>>
where
    T: Debug + PartialEq,
{
    let mut limits = ResourcePolicyOptions::default();
    limits.memory_budget = budget;
    let policy = match ResourcePolicy::new(&limits) {
        Ok(made) => made,
        Err(error) => return Some(Err(error.code())),
    };
    let first = operation(&policy);
    for _ in 1..runs {
        assert_eq!(operation(&policy), first, "a run again");
    }
    first
}

/// Each operation of the tests above, run again under the same policy after it succeeded or
/// failed, gives the same result.
///
/// # Panics
///
/// If a scenario's thread panics, as each of those tests does.
#[test]
fn repeating_gives_the_same_result() {
    let passed = thread::scope(|scope| {
        [counting, saving, splitting, sharing]
            .map(|scenario| scope.spawn(move || scenario(2)))
            .map(|handle| handle.join().is_ok())
    });
    assert_eq!(passed, [true; 4], "counting, saving, splitting, sharing");
}

/// Saves `file` under `policy`; the bytes written.
///
/// # Errors
///
/// As [`Document::open`] and [`Document::save`].
fn saved(file: &Arc<dyn ReadAt>, policy: &ResourcePolicy) -> Result<u64, PdfError> {
    let source = Source::from_read_at(file, &ReadAtSourceOptions::default())?;
    let document = Document::open(&source, Some(policy), &OpenOptions::default())?;
    Ok(document
        .save(&dropped()?, None, &SaveOptions::default())?
        .length)
}

/// Saves the file of [`OBJECTS`] objects under the default budget and [`SMALL_BUDGET`], each
/// `runs` times under one policy.
///
/// # Panics
///
/// Unless every save succeeds and fails `BudgetExceeded` respectively.
fn saving(runs: u8) {
    let file = generated(SAVED_PAGES, true, true, OBJECTS);
    let save = |budget| {
        repeated(budget, runs, &|policy| {
            file.as_ref()
                .map(|found| saved(found, policy).map_err(|error| error.code()))
        })
    };
    let unbounded = save(None);
    assert!(
        unbounded.is_some_and(|result| result.is_ok_and(|length| length > 0)),
        "default budget: {unbounded:?}"
    );
    let small = save(Some(SMALL_BUDGET));
    assert_eq!(
        small.and_then(Result::err),
        Some(ErrorCode::BudgetExceeded),
        "2 MiB: {small:?}"
    );
}

/// Saving a document of [`OBJECTS`] objects, each page with its own contents and resources
/// (ISO 32000-2:2020, 7.7.3.3), fails `BudgetExceeded` under [`SMALL_BUDGET`] and succeeds under
/// the default.
#[test]
fn saving_keeps_within_the_budget() {
    saving(1);
}

/// Counts the pages of the file without a table twice under one policy of [`SHARED_BUDGET`]:
/// again while the first is open, then once it is closed and dropped; each `runs` times under
/// that policy.
///
/// # Panics
///
/// Unless the counts give [`UNLISTED_PAGES`], `BudgetExceeded` and [`UNLISTED_PAGES`].
fn sharing(runs: u8) {
    let file = generated(UNLISTED_PAGES.into(), false, false, OBJECTS);
    let shared = repeated(Some(SHARED_BUDGET), runs, &|policy| {
        file.as_ref().map(|found| {
            let first = counted(found, policy);
            let second = pages(found, policy);
            let closed = first.and_then(|(document, count)| {
                document.close(&CloseOptions::default())?;
                drop(document);
                Ok(count)
            });
            Ok([
                closed.map_err(|error| error.code()),
                second,
                pages(found, policy),
            ])
        })
    });
    assert_eq!(
        shared,
        Some(Ok([
            Ok(UNLISTED_PAGES),
            Err(ErrorCode::BudgetExceeded),
            Ok(UNLISTED_PAGES)
        ])),
        "counts"
    );
}

/// Splits the first page off `file` under `policy` and saves it; the bytes written, 0 without
/// a part.
///
/// # Errors
///
/// As [`Document::open`], [`Document::split`], [`starlightpdf::document::Documents::next`] and
/// [`Document::save`].
fn split(file: &Arc<dyn ReadAt>, policy: &ResourcePolicy) -> Result<u64, PdfError> {
    let source = Source::from_read_at(file, &ReadAtSourceOptions::default())?;
    let document = Document::open(&source, Some(policy), &OpenOptions::default())?;
    let mut options = SplitOptions::default();
    options.by = SplitBy::Pages;
    options.count = 1;
    let Some(part) = document.split(&options)?.next()? else {
        return Ok(0);
    };
    Ok(part
        .save(&dropped()?, None, &SaveOptions::default())?
        .length)
}

/// Splits a page off the file of [`SPLIT_PAGES`] pages under the default budget and
/// [`SMALL_BUDGET`], each `runs` times under one policy.
///
/// # Panics
///
/// Unless every split succeeds and fails `BudgetExceeded` respectively.
fn splitting(runs: u8) {
    let file = generated(SPLIT_PAGES, false, true, SPLIT_OBJECTS);
    let part = |budget| {
        repeated(budget, runs, &|policy| {
            file.as_ref()
                .map(|found| split(found, policy).map_err(|error| error.code()))
        })
    };
    let unbounded = part(None);
    assert!(
        unbounded.is_some_and(|result| result.is_ok_and(|length| length > 0)),
        "default budget: {unbounded:?}"
    );
    let small = part(Some(SMALL_BUDGET));
    assert_eq!(
        small.and_then(Result::err),
        Some(ErrorCode::BudgetExceeded),
        "2 MiB: {small:?}"
    );
}

/// Splitting a page off a document of [`SPLIT_PAGES`] pages fails `BudgetExceeded` under
/// [`SMALL_BUDGET`] and succeeds under the default.
#[test]
fn splitting_a_page_off_keeps_within_the_budget() {
    splitting(1);
}
