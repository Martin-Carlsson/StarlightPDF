//! Per-object bookkeeping within the memory budget: counting the pages of a file without a
//! cross-reference table, saving a million objects, whole or incrementally, splitting a page off a
//! million pages and changing a document.

extern crate alloc;

use alloc::sync::Arc;
use std::io::{self, Cursor, Write as _};
use std::thread;

use starlightpdf::arrange::{InsertBlankPageOptions, SplitBy, SplitOptions};
use starlightpdf::document::{
    CloseOptions, CreateOptions, Document, OpenOptions, PageOptions, SaveMode, SaveOptions,
};
use starlightpdf::input::{ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::page::RotateByOptions;
use starlightpdf::{ErrorCode, PdfError};
use starlightpdf_memory::generated::{NODE, Records, Render, Tree, Virtual, overflow};
use starlightpdf_memory::{dropped, peak};

/// The budget changing a document fails within, 64 KiB.
const CHANGE_BUDGET: u64 = 1 << 16;

/// The budget counting fails within, 16 MiB.
const COUNT_BUDGET: u64 = 1 << 24;

/// Bytes of a cross-reference entry (ISO 32000-2:2020, 7.5.4).
const ENTRY: u64 = 20;

/// Changes tried under [`CHANGE_BUDGET`] at most.
const MOST_CHANGES: u32 = 1 << 16;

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

/// Most bytes an update turning the first page of the file of [`SAVED_PAGES`] may append (ISO
/// 32000-2:2020, 7.5.6).
///
/// The page of [`PAGE`] bytes with `/Rotate 90`, a table of at most two subsections of an entry
/// each, and a trailer with `Size`, `Root`, `Prev` and a file identifier of two 16-byte strings,
/// then `startxref` and `%%EOF`: under 800 bytes.
const UPDATE_BOUND: u64 = 1 << 10;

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

/// A result: `None` if the file is not generated, else the value or the error code.
type Outcome<T> = Option<Result<T, ErrorCode>>;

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

/// Changing a document keeps within the budget.
///
/// # Panics
///
/// Unless a change adding objects, repeated under one policy of [`CHANGE_BUDGET`], fails
/// `BudgetExceeded` and leaves the document unchanged; a new document, the first dropped, takes
/// as many changes; and under the default one change more succeeds.
#[test]
fn changing_a_document_keeps_within_the_budget() {
    let small = policy(Some(CHANGE_BUDGET)).and_then(|made| {
        let first = inserting(&made, MOST_CHANGES)?;
        Ok((first, inserting(&made, first.0)?))
    });
    let inserted = small.map_or(0, |found| found.0.0);
    assert!(inserted >= 1, "64 KiB: {small:?}");
    assert_eq!(
        small,
        Ok((
            (inserted, Some(ErrorCode::BudgetExceeded), inserted),
            (inserted, None, inserted)
        )),
        "64 KiB, then again"
    );
    let more = inserted.saturating_add(1);
    assert_eq!(
        policy(None).and_then(|made| inserting(&made, more)),
        Ok((more, None, more)),
        "default budget"
    );
}

/// Counts the pages of `file` under `policy`, keeping it open.
///
/// # Errors
///
/// As [`opened`] and [`Document::page_count`].
fn counted(file: &Arc<dyn ReadAt>, policy: &ResourcePolicy) -> Result<(Document, u32), PdfError> {
    let document = opened(file, policy)?;
    let pages = document.page_count()?;
    Ok((document, pages))
}

/// Counts the pages of the file without a table under `policy`.
fn counting(policy: &ResourcePolicy) -> Outcome<u32> {
    generated(UNLISTED_PAGES.into(), false, false, OBJECTS).map(|file| pages(&file, policy))
}

/// Counting the pages of a file of [`OBJECTS`] objects without a cross-reference table fails
/// `BudgetExceeded` under [`COUNT_BUDGET`] and succeeds under the default.
///
/// A reader rebuilds the table from the objects (ISO 32000-2:2020, 7.5.4).
///
/// # Panics
///
/// Unless the counts give [`UNLISTED_PAGES`] and `BudgetExceeded` respectively.
#[test]
fn counting_pages_without_a_table_keeps_within_the_budget() {
    assert_eq!(
        once(None, &counting),
        Some(Ok(UNLISTED_PAGES)),
        "default budget"
    );
    assert_eq!(
        once(Some(COUNT_BUDGET), &counting),
        Some(Err(ErrorCode::BudgetExceeded)),
        "16 MiB"
    );
}

/// Documents of one policy share its budget: with one counted file open, counting another fails
/// `BudgetExceeded`, and succeeds once the first is closed and dropped.
///
/// # Panics
///
/// Unless the counts give [`UNLISTED_PAGES`], `BudgetExceeded` and [`UNLISTED_PAGES`].
#[test]
fn documents_of_one_policy_share_the_budget() {
    assert_eq!(
        once(Some(SHARED_BUDGET), &sharing),
        Some(Ok([
            Ok(UNLISTED_PAGES),
            Err(ErrorCode::BudgetExceeded),
            Ok(UNLISTED_PAGES)
        ])),
        "counts"
    );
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

/// Splits the first page off `document` and saves it; the bytes written, 0 without a part.
///
/// # Errors
///
/// As [`Document::split`], [`starlightpdf::document::Documents::next`] and [`Document::save`].
fn first_part(document: &Document) -> Result<u64, PdfError> {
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

/// Creates a document under `policy` and inserts blank pages until `most` are in or one fails;
/// the pages inserted, the failure and the pages it counts then. The document is dropped.
///
/// # Errors
///
/// As [`Document::create`] and [`Document::page_count`].
fn inserting(
    policy: &ResourcePolicy,
    most: u32,
) -> Result<(u32, Option<ErrorCode>, u32), ErrorCode> {
    let document =
        Document::create(Some(policy), &CreateOptions::default()).map_err(|error| error.code())?;
    let mut inserted = 0_u32;
    let mut failure = None;
    while inserted < most {
        if let Some(error) = document
            .insert_blank_page(&InsertBlankPageOptions::default())
            .err()
        {
            failure = Some(error.code());
            break;
        }
        inserted = inserted.saturating_add(1);
    }
    let pages = document.page_count().map_err(|error| error.code())?;
    Ok((inserted, failure, pages))
}

/// Runs `operation` once under a policy of `budget`, `None` the default; its result, or the
/// policy's error.
fn once<T>(budget: Option<u64>, operation: &dyn Fn(&ResourcePolicy) -> Outcome<T>) -> Outcome<T> {
    policy(budget).map_or_else(|code| Some(Err(code)), |made| operation(&made))
}

/// Opens `file` under `policy`.
///
/// # Errors
///
/// As [`Source::from_read_at`] and [`Document::open`].
fn opened(file: &Arc<dyn ReadAt>, policy: &ResourcePolicy) -> Result<Document, PdfError> {
    let source = Source::from_read_at(file, &ReadAtSourceOptions::default())?;
    Document::open(&source, Some(policy), &OpenOptions::default())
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

/// The policy of `budget`, `None` the default.
///
/// # Errors
///
/// As [`ResourcePolicy::new`].
fn policy(budget: Option<u64>) -> Result<ResourcePolicy, ErrorCode> {
    let mut limits = ResourcePolicyOptions::default();
    limits.memory_budget = budget;
    ResourcePolicy::new(&limits).map_err(|error| error.code())
}

/// Each operation of the tests above, run again under the same policy after it succeeded or
/// failed, gives the same result.
///
/// # Panics
///
/// If one gives another result the second time.
#[test]
fn repeating_gives_the_same_result() {
    let same = thread::scope(|scope| {
        [
            scope.spawn(|| repeats(None, &counting)),
            scope.spawn(|| repeats(Some(COUNT_BUDGET), &counting)),
            scope.spawn(|| repeats(None, &saving)),
            scope.spawn(|| repeats(Some(SMALL_BUDGET), &saving)),
            scope.spawn(|| repeats(None, &splitting)),
            scope.spawn(|| repeats(Some(SMALL_BUDGET), &splitting)),
            scope.spawn(|| repeats(Some(SHARED_BUDGET), &sharing)),
        ]
        .map(|handle| handle.join().unwrap_or(false))
    });
    assert_eq!(
        same, [true; 7],
        "counting, saving and splitting under each budget, sharing"
    );
}

/// Whether `operation`, run twice under one policy of `budget`, gives the same result.
fn repeats<T>(budget: Option<u64>, operation: &dyn Fn(&ResourcePolicy) -> Outcome<T>) -> bool
where
    T: PartialEq,
{
    policy(budget).is_ok_and(|made| operation(&made) == operation(&made))
}

/// Opens `file` under `policy`, then saves it; the bytes written, or the save's error.
///
/// # Errors
///
/// As [`opened`].
fn saved(
    file: &Arc<dyn ReadAt>,
    policy: &ResourcePolicy,
) -> Result<Result<u64, ErrorCode>, PdfError> {
    let document = opened(file, policy)?;
    Ok(dropped()
        .and_then(|sink| document.save(&sink, None, &SaveOptions::default()))
        .map(|written| written.length)
        .map_err(|error| error.code()))
}

/// Opens `file` under `policy`, turns its first page and saves it incrementally; the bytes
/// written, or the save's error, and the most the save held at once.
///
/// # Errors
///
/// As [`opened`], [`Document::page`] and [`starlightpdf::page::Page::rotate_by`].
fn saved_incrementally(
    file: &Arc<dyn ReadAt>,
    policy: &ResourcePolicy,
) -> Result<(Result<u64, ErrorCode>, usize), PdfError> {
    let document = opened(file, policy)?;
    let mut turn = RotateByOptions::default();
    turn.degrees = 90_i32;
    document.page(&PageOptions::default())?.rotate_by(&turn)?;
    let mut options = SaveOptions::default();
    options.mode = SaveMode::Incremental;
    let (written, held) = peak(|| -> Result<u64, PdfError> {
        let sink = dropped()?;
        Ok(document.save(&sink, None, &options)?.length)
    });
    Ok((written.map_err(|error| error.code()), held))
}

/// Saves the file of [`OBJECTS`] objects under `policy`.
fn saving(policy: &ResourcePolicy) -> Outcome<Result<u64, ErrorCode>> {
    generated(SAVED_PAGES, true, true, OBJECTS)
        .map(|file| saved(&file, policy).map_err(|error| error.code()))
}

/// Saving a small change incrementally keeps within the budget (ISO 32000-2:2020, 7.5.6).
///
/// # Panics
///
/// Unless the file of [`OBJECTS`] objects, its first page turned, saves incrementally under
/// [`SMALL_BUDGET`], holding at most that at once, to its own size plus at most
/// [`UPDATE_BOUND`] bytes. The whole save fails within that budget, and the bookkeeping of an
/// entry for each object would pass it.
#[test]
fn saving_incrementally_keeps_within_the_budget() {
    let made = generated(SAVED_PAGES, true, true, OBJECTS);
    let size = made.as_ref().and_then(|file| file.size().ok());
    let saved = made.map(|file| {
        let limits = policy(Some(SMALL_BUDGET))?;
        saved_incrementally(&file, &limits).map_err(|error| error.code())
    });
    let found = saved
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .and_then(|&(ref written, held)| Some((*written.as_ref().ok()?, held)));
    let update = found
        .zip(size)
        .and_then(|((length, _), source)| length.checked_sub(source));
    assert!(
        update.is_some_and(|added| added > 0 && added <= UPDATE_BOUND),
        "2 MiB: {saved:?} after a source of {size:?} bytes"
    );
    let most = usize::try_from(SMALL_BUDGET).unwrap_or(usize::MAX);
    assert!(
        found.is_some_and(|(_, held)| held <= most),
        "2 MiB: held {found:?}"
    );
}

/// Saving keeps within the budget.
///
/// # Panics
///
/// Unless saving a document of [`OBJECTS`] objects, each page with its own contents and
/// resources (ISO 32000-2:2020, 7.7.3.3), opens under both budgets, fails `BudgetExceeded` under
/// [`SMALL_BUDGET`] and succeeds under the default.
#[test]
fn saving_keeps_within_the_budget() {
    let unbounded = once(None, &saving);
    assert!(
        unbounded
            .is_some_and(|opened| opened.is_ok_and(|result| result.is_ok_and(|length| length > 0))),
        "default budget: {unbounded:?}"
    );
    assert_eq!(
        once(Some(SMALL_BUDGET), &saving),
        Some(Ok(Err(ErrorCode::BudgetExceeded))),
        "2 MiB"
    );
}

/// Counts the pages of the file without a table twice under `policy`: again while the first is
/// open, then once it is closed and dropped.
fn sharing(policy: &ResourcePolicy) -> Outcome<[Result<u32, ErrorCode>; 3]> {
    generated(UNLISTED_PAGES.into(), false, false, OBJECTS).map(|file| {
        let first = counted(&file, policy);
        let second = pages(&file, policy);
        let closed = first.and_then(|(document, count)| {
            document.close(&CloseOptions::default())?;
            drop(document);
            Ok(count)
        });
        Ok([
            closed.map_err(|error| error.code()),
            second,
            pages(&file, policy),
        ])
    })
}

/// Opens `file` under `policy`, then splits its first page off and saves it; as [`first_part`],
/// or its error.
///
/// # Errors
///
/// As [`opened`].
fn split(
    file: &Arc<dyn ReadAt>,
    policy: &ResourcePolicy,
) -> Result<Result<u64, ErrorCode>, PdfError> {
    let document = opened(file, policy)?;
    Ok(first_part(&document).map_err(|error| error.code()))
}

/// Splits a page off the file of [`SPLIT_PAGES`] pages under `policy`.
fn splitting(policy: &ResourcePolicy) -> Outcome<Result<u64, ErrorCode>> {
    generated(SPLIT_PAGES, false, true, SPLIT_OBJECTS)
        .map(|file| split(&file, policy).map_err(|error| error.code()))
}

/// Splitting a page off keeps within the budget.
///
/// # Panics
///
/// Unless splitting a page off a document of [`SPLIT_PAGES`] pages opens under both budgets,
/// fails `BudgetExceeded` under [`SMALL_BUDGET`] and succeeds under the default.
#[test]
fn splitting_a_page_off_keeps_within_the_budget() {
    let unbounded = once(None, &splitting);
    assert!(
        unbounded
            .is_some_and(|opened| opened.is_ok_and(|result| result.is_ok_and(|length| length > 0))),
        "default budget: {unbounded:?}"
    );
    assert_eq!(
        once(Some(SMALL_BUDGET), &splitting),
        Some(Ok(Err(ErrorCode::BudgetExceeded))),
        "2 MiB"
    );
}
