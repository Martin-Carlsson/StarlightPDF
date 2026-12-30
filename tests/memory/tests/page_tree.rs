//! Page lookups in hostile page trees, and inserts, read about one walk of the tree
//! (ISO 32000-2:2020, 7.7.3.2).

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;
use core::fmt::Write as _;
use core::ops::Range;
use core::sync::atomic::{AtomicU64, Ordering};
use std::fs;
use std::io::{self, Write as _};

use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind};
use starlightpdf::arrange::{InsertBlankPageOptions, InsertPagesOptions, SplitBy, SplitOptions};
use starlightpdf::document::{
    CreateOptions, Document, OpenOptions, Optimization, PageOptions, SaveOptions,
};
use starlightpdf::edit::ApplyRedactionsOptions;
#[cfg(target_pointer_width = "64")]
use starlightpdf::input::BytesSourceOptions;
use starlightpdf::input::{ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::page::Page;
use starlightpdf::page::{BoundaryOptions, RotateByOptions};
use starlightpdf::rendering::ColorSpace;
use starlightpdf::security::Cipher;
use starlightpdf::{ErrorCode, PdfError};
use starlightpdf_memory::allocated;
use starlightpdf_memory::generated::{Records, Virtual, overflow};
use starlightpdf_memory::peak;
#[cfg(target_pointer_width = "64")]
use starlightpdf_memory::{pdf, retained};

/// Bytes an operation may read of a file beyond [`PER_BYTE`] per byte of it: 1 MiB.
const BEYOND: u64 = 1 << 20;

/// Memory budget of looking up [`MILLION`] pages: 16 MiB.
const BUDGET: u64 = 1 << 24;

/// Most bytes looking up [`MILLION`] pages under [`BUDGET`] may hold allocated at once: 17 MiB.
const BUDGET_BOUND: usize = 17 << 20;

/// Times a one-page document has its first page inserted into itself in
/// [`self_inserts_keep_the_size_asked_per_walk`].
const DUPLICATES: u32 = 20;

/// Kids of each node of the balanced tree.
const FANOUT: usize = 10;

/// Pages inserted.
const INSERTS: u32 = 100;

/// Every page from the first.
const IN_ORDER: Order = |count| Ok((0..count).collect());

/// Times what counting the pages reads that 100 inserts, or looking up every page, may read.
const ITERATED: u64 = 3;

/// Kids of the root whose `Count` is too large.
const LARGE: usize = 2_000;

/// Levels of nodes of the balanced tree.
const LEVELS: u32 = 3;

/// Most that twice the pages may cost, over what they do: 2.2.
const LINEAR: [u64; 2] = [22, 10];

/// Pages of the one node whose every page is looked up under [`BUDGET`].
const MILLION: u32 = 1_000_000;

/// Kids of the root whose `Count` is negative, each over [`SHARED`].
const NEGATIVE: usize = 200;

/// Pages of the one-node documents whose lookups in order and in random order are compared.
const ONE_NODE: [u32; 2] = [6_000, 12_000];

/// The operations of [`operations_on_repeated_kids_read_within_the_bound`], by name.
const OPERATIONS: [(&str, Operation); 4] = [
    ("save", saved_with_every_option),
    ("split", split_and_saved),
    ("insert_pages", inserted),
    ("redaction", redacted),
];

/// The orders pages are looked up in, by name.
const ORDERS: [(&str, Order); 2] = [("in order", IN_ORDER), ("random", shuffled)];

/// Bytes of each page object of the [`MILLION`]-page file, padded with spaces.
const PAGE: u64 = 64;

/// Bytes an operation may read of a file per byte of it, beyond [`BEYOND`].
const PER_BYTE: u64 = 512;

/// Bytes of each reference in that file's `Kids`, padded with spaces.
const REFERENCE: u64 = 12;

/// Files of `tests/corpus/page-count/` whose page trees name a kid many times.
const REPEATED_KIDS: [&str; 3] = [
    "shared-nodes-free-high.pdf",
    "kid-repeated-4000-packed.pdf",
    "kid-repeated-1000000-packed.pdf",
];

/// The xorshift seed of [`shuffled`].
const SEED: u32 = 0x2545_F491;

/// Where all pages are, by name: under the root, one node below it, or 20 nodes evenly.
const SHAPES: [(&str, Tree); 3] = [
    ("root", one_node),
    ("one node", |pages| nodes(1, pages)),
    ("20 nodes", |pages| nodes(20, pages)),
];

/// Pages of the node every negative kid holds.
const SHARED: usize = 2_000;

/// Times what counting the pages reads, in reads and in bytes, that splitting in halves and saving
/// may read: the first measurement, 3.6, with headroom; another count is more.
const SPLITS: u64 = 4;

/// Times what counting the pages reads that a lookup may read.
const WALKS: u64 = 3;

/// A file that counts the bytes read of it.
struct Counting {
    /// The file.
    bytes: Vec<u8>,
    /// Reads.
    calls: AtomicU64,
    /// Bytes read.
    read: AtomicU64,
    /// Sizes asked.
    sizes: AtomicU64,
}

impl Counting {
    /// `bytes`, nothing read yet.
    const fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            calls: AtomicU64::new(0),
            read: AtomicU64::new(0),
            sizes: AtomicU64::new(0),
        }
    }
}

impl ReadAt for Counting {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let rest = usize::try_from(offset)
            .ok()
            .and_then(|start| self.bytes.get(start..))
            .unwrap_or_default();
        let count = rest.len().min(buffer.len());
        let none = || io::Error::other("a range");
        buffer
            .get_mut(..count)
            .ok_or_else(none)?
            .copy_from_slice(rest.get(..count).ok_or_else(none)?);
        let _calls = self.calls.fetch_add(1, Ordering::Relaxed);
        let _previous = self.read.fetch_add(
            u64::try_from(count).map_err(io::Error::other)?,
            Ordering::Relaxed,
        );
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        let _sizes = self.sizes.fetch_add(1, Ordering::Relaxed);
        u64::try_from(self.bytes.len()).map_err(io::Error::other)
    }
}

/// A lookup's error code, if any, whether its reads were bounded, the bytes it and a count read.
type Found = (Option<ErrorCode>, bool, [u64; 2]);

/// An operation on a document, its result aside from the bytes it reads.
type Operation = fn(&Document) -> Result<(), PdfError>;

/// The order to look up so many pages in.
type Order = fn(u32) -> Result<Vec<u32>, Box<dyn Error>>;

/// What is done with each page right after its lookup.
type Step = fn(&Page) -> Result<(), PdfError>;

/// The objects of a document of so many pages.
type Tree = fn(u32) -> Result<Vec<String>, Box<dyn Error>>;

/// The bytes of `bytes` that looking up every page from the last reads once its pages are
/// counted and a page inserted before page 1, then those that counting its pages reads.
///
/// # Errors
///
/// If opening `bytes` fails.
fn after_insert(bytes: Vec<u8>) -> Result<(Option<ErrorCode>, [u64; 2]), Box<dyn Error>> {
    let counting = Arc::new(Counting::new(bytes));
    let (_, walk) = reads(&counting, |document| {
        document.page_count().err().map(|error| error.code())
    })?;
    let mut before = 0;
    let (code, _) = reads(&counting, |document| {
        let mut insert = InsertBlankPageOptions::default();
        insert.index = Some(1);
        let pages = document
            .page_count()
            .and_then(|_| document.insert_blank_page(&insert))
            .and_then(|_| document.page_count());
        before = counting.read.load(Ordering::Relaxed);
        let mut options = PageOptions::default();
        for index in (0..pages.as_ref().ok().copied()?).rev() {
            options.index = index;
            if let Err(error) = document.page(&options) {
                return Some(error.code());
            }
        }
        pages.err().map(|error| error.code())
    })?;
    let lookups = counting.read.load(Ordering::Relaxed).saturating_sub(before);
    Ok((code, [lookups, walk]))
}

/// A catalog, then a balanced tree of [`LEVELS`] levels of nodes of [`FANOUT`] kids, level by
/// level, its `Count`s right; and its pages.
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn balanced() -> Result<(Vec<String>, usize), Box<dyn Error>> {
    let mut bodies = vec![String::from("<< /Type /Catalog /Pages 2 0 R >>")];
    let levels = usize::try_from(LEVELS)?;
    // Each level's first object number, the pages' last.
    let mut starts = vec![2_usize];
    for depth in 0..=LEVELS {
        let last = *starts.last().ok_or("no level")?;
        starts.push(last.saturating_add(FANOUT.pow(depth)));
    }
    let first = |depth: usize| starts.get(depth).copied().ok_or("no level");
    for depth in 0..levels {
        let width = FANOUT.pow(u32::try_from(depth)?);
        let count = FANOUT.pow(LEVELS.saturating_sub(u32::try_from(depth)?));
        for at in 0..width {
            let kids = first(depth.saturating_add(1))?.saturating_add(at.saturating_mul(FANOUT));
            let parent = match depth.checked_sub(1) {
                Some(above) => {
                    format!(
                        "/Parent {} 0 R ",
                        first(above)?.saturating_add(at.checked_div(FANOUT).ok_or("no fanout")?)
                    )
                }
                None => String::new(),
            };
            bodies.push(format!(
                "<< /Type /Pages {parent}/Kids [{}] /Count {count} >>",
                references(kids..kids.saturating_add(FANOUT))?
            ));
        }
    }
    let pages = FANOUT.pow(LEVELS);
    let leaves = first(levels.saturating_sub(1))?;
    for at in 0..pages {
        bodies.push(format!(
            "<< /Type /Page /Parent {} 0 R >>",
            leaves.saturating_add(at.checked_div(FANOUT).ok_or("no fanout")?)
        ));
    }
    Ok((bodies, pages))
}

/// The work, source bytes and bytes allocated of `step` on each page of `bodies` right after its
/// lookup, at `order`, once page `rotated` is rotated.
///
/// # Errors
///
/// If a call fails, or as soon as the work or source bytes are not [`linear`] to `smaller`.
fn costs(
    bodies: &[String],
    order: &[u32],
    rotated: Option<u32>,
    step: Step,
    smaller: [u64; 3],
) -> Result<[u64; 3], Box<dyn Error>> {
    let counting = Arc::new(Counting::new(file(bodies)?));
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(&counting);
    let document = Document::open(
        &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
        None,
        &OpenOptions::default(),
    )?;
    let mut options = PageOptions::default();
    if let Some(index) = rotated {
        options.index = index;
        rotate(&document.page(&options)?)?;
    }
    let now = || {
        (
            starlightpdf::work_spent(),
            counting.read.load(Ordering::Relaxed),
        )
    };
    let start = now();
    let (spent, total) = allocated(|| -> Result<[u64; 2], Box<dyn Error>> {
        let mut spent = [0; 2];
        for (done, &index) in order.iter().enumerate() {
            options.index = index;
            step(&document.page(&options)?)?;
            let (work, read) = now();
            spent = [work.saturating_sub(start.0), read.saturating_sub(start.1)];
            if !(linear(smaller[0], spent[0]) && linear(smaller[1], spent[1])) {
                return Err(format!(
                    "work and bytes read {spent:?} after {done} of {} pages, for half the pages {:?}",
                    order.len(),
                    [smaller[0], smaller[1]]
                )
                .into());
            }
        }
        Ok(spent)
    });
    let [work, read] = spent?;
    Ok([work, read, u64::try_from(total)?])
}

/// The last page under a root whose every kid is a node of one page with a `Count` of a million:
/// a lookup reads about one walk, not one per kid.
///
/// # Errors
///
/// If opening fails, or the lookup fails or reads more than [`WALKS`] times a count.
#[test]
fn counts_too_large_cost_one_walk() -> Result<(), Box<dyn Error>> {
    let bodies = too_large()?;
    let found = lookup(file(&bodies)?, u32::try_from(LARGE.saturating_sub(1))?)?;
    if (found.0, found.1) == (None, true) {
        Ok(())
    } else {
        Err(format!("error, bounded reads, bytes read and a count's {found:?}").into())
    }
}

/// The bytes [`costs`] allocates for `tree` at each of `sizes`, the second twice the first, the
/// middle page rotated first if `rotated`.
///
/// # Errors
///
/// If a call fails, or the work or source bytes are not [`linear`].
fn doubled(
    tree: Tree,
    sizes: [u32; 2],
    order: Order,
    rotated: bool,
    step: Step,
) -> Result<[u64; 2], Box<dyn Error>> {
    let run = |pages: u32, smaller| {
        costs(
            &tree(pages)?,
            &order(pages)?,
            rotated.then_some(pages >> 1_u32),
            step,
            smaller,
        )
    };
    let smaller = run(sizes[0], [u64::MAX; 3])?;
    Ok([smaller[2], run(sizes[1], smaller)?[2]])
}

/// Every page in turn under a root whose every kid is a node of one page with a `Count` of a
/// million: about one walk in all, not one per page.
///
/// # Errors
///
/// If opening fails, or a lookup fails or all read more than [`ITERATED`] times a count.
#[test]
fn every_page_under_wrong_counts_costs_one_walk() -> Result<(), Box<dyn Error>> {
    let counting = Arc::new(Counting::new(file(&too_large()?)?));
    let (_, walk) = reads(&counting, |document| {
        document.page_count().err().map(|error| error.code())
    })?;
    let (code, read) = reads(&counting, |document| {
        let mut options = PageOptions::default();
        for index in 0..u32::try_from(LARGE).ok()? {
            options.index = index;
            if let Err(error) = document.page(&options) {
                return Some(error.code());
            }
        }
        None
    })?;
    if code.is_none() && read <= walk.saturating_mul(ITERATED) {
        Ok(())
    } else {
        Err(format!("error {code:?}, bytes read {read} and a count's {walk}").into())
    }
}

/// A file of objects 1 on, each a body, the catalog first (ISO 32000-2:2020, 7.5).
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn file(bodies: &[String]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (number, body) in (1_usize..).zip(bodies) {
        offsets.push(out.len());
        out.extend_from_slice(format!("{number} 0 obj\n{body}\nendobj\n").as_bytes());
    }
    let start = out.len();
    let size = bodies.len().saturating_add(1);
    let mut table = format!("xref\n0 {size}\n0000000000 65535 f \n");
    for offset in offsets {
        writeln!(table, "{offset:010} 00000 n ")?;
    }
    writeln!(
        table,
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF"
    )?;
    out.extend_from_slice(table.as_bytes());
    Ok(out)
}

/// Adds a highlight annotation to `page`.
///
/// # Errors
///
/// If adding it fails.
fn highlight(page: &Page) -> Result<(), PdfError> {
    let mut mark = AddAnnotationOptions::default();
    mark.kind = AnnotationKind::Highlight;
    mark.x = 100.0_f64;
    mark.y = 100.0_f64;
    mark.width = 200.0_f64;
    mark.height = 20.0_f64;
    drop(page.add_annotation(None, &mark)?);
    Ok(())
}

/// Highlighting each page of one node right after its lookup, in order, costs work and source
/// bytes linear in the pages (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or a cost is not [`linear`].
#[test]
fn highlighting_each_page_costs_linear() -> Result<(), Box<dyn Error>> {
    let _allocated: [u64; 2] = doubled(one_node, ONE_NODE, IN_ORDER, false, highlight)?;
    Ok(())
}

/// Inserts every page of `document` into a new document, allowing loss.
///
/// # Errors
///
/// If creating or inserting fails.
fn inserted(document: &Document) -> Result<(), PdfError> {
    let mut options = InsertPagesOptions::default();
    options.allow_loss = true;
    Document::create(None, &CreateOptions::default())?.insert_pages(document, &options)
}

/// [`INSERTS`] pages inserted in the middle of a balanced tree whose `Count`s are right: about one
/// walk in all, not one per insert.
///
/// # Errors
///
/// If opening fails, or an insert fails or all read more than [`ITERATED`] times a count.
#[test]
fn inserts_cost_one_walk() -> Result<(), Box<dyn Error>> {
    let (bodies, pages) = balanced()?;
    let counting = Arc::new(Counting::new(file(&bodies)?));
    let (_, walk) = reads(&counting, |document| {
        document.page_count().err().map(|error| error.code())
    })?;
    let middle = u32::try_from(pages >> 1_u32)?;
    let (code, read) = reads(&counting, |document| {
        let mut options = InsertBlankPageOptions::default();
        options.index = Some(middle);
        for _ in 0..INSERTS {
            if let Err(error) = document.insert_blank_page(&options) {
                return Some(error.code());
            }
        }
        None
    })?;
    if code.is_none() && read <= walk.saturating_mul(ITERATED) {
        Ok(())
    } else {
        Err(format!("error {code:?}, bytes read {read} and a count's {walk}").into())
    }
}

/// [`nodes`] of 50 pages, the first `Count` one too large.
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn large_count(pages: u32) -> Result<Vec<String>, Box<dyn Error>> {
    let mut bodies = nodes(pages.checked_div(50).ok_or("no nodes")?, pages)?;
    let first = bodies.get_mut(2).ok_or("no node")?;
    *first = first.replace("/Count 50 ", "/Count 51 ");
    Ok(bodies)
}

/// Whether `larger` is at most [`LINEAR`] times `smaller`.
const fn linear(smaller: u64, larger: u64) -> bool {
    larger.saturating_mul(LINEAR[1]) <= smaller.saturating_mul(LINEAR[0])
}

/// Looks up the page at `index` of `bytes`: the error code, if any, and whether it read at most
/// [`WALKS`] times what counting the pages reads, then those bytes.
///
/// # Errors
///
/// If opening `bytes` fails.
fn lookup(bytes: Vec<u8>, index: u32) -> Result<Found, Box<dyn Error>> {
    let counting = Arc::new(Counting::new(bytes));
    let (_, walk) = reads(&counting, |document| {
        document.page_count().err().map(|error| error.code())
    })?;
    let mut options = PageOptions::default();
    options.index = index;
    let (code, read) = reads(&counting, |document| {
        document.page(&options).err().map(|error| error.code())
    })?;
    Ok((code, read <= walk.saturating_mul(WALKS), [read, walk]))
}

/// The work of looking up the pages of `file` at `order`, opened under `policy`, page `rotated`
/// rotated by 90 degrees first.
///
/// # Errors
///
/// If a call fails, or as soon as the lookups spend more than `bound`.
fn lookups(
    file: &Arc<dyn ReadAt>,
    policy: Option<&ResourcePolicy>,
    rotated: Option<u32>,
    order: &[u32],
    bound: u64,
) -> Result<u64, Box<dyn Error>> {
    let document = Document::open(
        &Source::from_read_at(file, &ReadAtSourceOptions::default())?,
        policy,
        &OpenOptions::default(),
    )?;
    let mut options = PageOptions::default();
    if let Some(index) = rotated {
        options.index = index;
        let mut rotate = RotateByOptions::default();
        rotate.degrees = 90_i32;
        document.page(&options)?.rotate_by(&rotate)?;
    }
    let start = starlightpdf::work_spent();
    let spent = || starlightpdf::work_spent().saturating_sub(start);
    for (done, &index) in order.iter().enumerate() {
        options.index = index;
        drop(document.page(&options)?);
        if spent() > bound {
            return Err(format!("{} units after {done} lookups, over {bound}", spent()).into());
        }
    }
    Ok(spent())
}

/// Every page from the last, once an insert before page 1 has made the `Count` of the node over
/// it right: what the same reads on a tree whose `Count`s were right, and about one walk more.
///
/// # Errors
///
/// If opening, the insert or a lookup fails, or the repaired tree's lookups read more than the
/// right one's and [`WALKS`] counts.
#[test]
fn lookups_after_a_repairing_insert_cost_as_on_right_counts() -> Result<(), Box<dyn Error>> {
    let (bodies, _) = balanced()?;
    let mut wrong = bodies.clone();
    // Object 13, the first node over pages, holds 10.
    let node = wrong.get_mut(12).ok_or("no node")?;
    *node = node.replace("/Count 10 ", "/Count 9 ");
    let right = after_insert(file(&bodies)?)?;
    let repaired = after_insert(file(&wrong)?)?;
    let bound = right.1[0].saturating_add(right.1[1].saturating_mul(WALKS));
    if (right.0, repaired.0) == (None, None) && repaired.1[0] <= bound {
        Ok(())
    } else {
        Err(format!("errors, bytes read and a count's {right:?} {repaired:?}").into())
    }
}

/// Looking up every page once one is rotated costs work and source bytes linear in the pages, in
/// each of [`SHAPES`] and [`ORDERS`] (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or a cost is not [`linear`].
#[test]
fn lookups_after_a_rotation_cost_linear() -> Result<(), Box<dyn Error>> {
    for (shape, tree) in SHAPES {
        for (name, order) in ORDERS {
            let _allocated: [u64; 2] = doubled(tree, ONE_NODE, order, true, |_page| Ok(()))
                .map_err(|error| format!("{shape}, {name}: {error}"))?;
        }
    }
    Ok(())
}

/// Every page in turn, no page count between, once a count found a wrong `Count` and an insert
/// left one wrong: one count again, and about one walk, not a count per page.
///
/// # Errors
///
/// If opening, the count, the insert or a lookup fails, or the lookups read more than
/// [`ITERATED`] counts and one more.
#[test]
fn lookups_after_an_edit_count_once() -> Result<(), Box<dyn Error>> {
    let counting = Arc::new(Counting::new(file(&too_large()?)?));
    let (_, walk) = reads(&counting, |document| {
        document.page_count().err().map(|error| error.code())
    })?;
    let mut before = 0;
    let (code, _) = reads(&counting, |document| {
        let mut insert = InsertBlankPageOptions::default();
        insert.index = Some(1);
        if let Err(error) = document
            .page_count()
            .and_then(|_| document.insert_blank_page(&insert))
        {
            return Some(error.code());
        }
        before = counting.read.load(Ordering::Relaxed);
        let mut options = PageOptions::default();
        for index in 0..=u32::try_from(LARGE).ok()? {
            options.index = index;
            if let Err(error) = document.page(&options) {
                return Some(error.code());
            }
        }
        None
    })?;
    let read = counting.read.load(Ordering::Relaxed).saturating_sub(before);
    // One count, then what every page in turn may read.
    if code.is_none() && read <= walk.saturating_mul(ITERATED.saturating_add(1)) {
        Ok(())
    } else {
        Err(format!("error {code:?}, bytes read {read} and a count's {walk}").into())
    }
}

/// Looking up every page below a node costs work and source bytes linear in the pages, in each of
/// [`SHAPES`] but the root's, in each of [`ORDERS`] (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or a cost is not [`linear`].
#[test]
fn lookups_below_a_node_cost_linear() -> Result<(), Box<dyn Error>> {
    for (shape, tree) in SHAPES.into_iter().skip(1) {
        for (name, order) in ORDERS {
            let _allocated: [u64; 2] = doubled(tree, ONE_NODE, order, false, |_page| Ok(()))
                .map_err(|error| format!("{shape}, {name}: {error}"))?;
        }
    }
    Ok(())
}

/// A catalog, then one node of [`MILLION`] pages, generated as read.
fn million() -> Option<Virtual> {
    let pages = u64::from(MILLION);
    let mut file = Virtual::default();
    let _: u64 = file.text(String::from("%PDF-1.7\n"))?;
    let catalog = file.text(String::from(
        "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n",
    ))?;
    let root = file.text(format!(
        "2 0 obj\n<< /Type /Pages /Count {MILLION} /MediaBox [0 0 612 792] /Kids [\n"
    ))?;
    let number = |index: u64| index.checked_add(3).ok_or_else(overflow);
    let _: u64 = file.push(Box::new(Records::new(
        pages,
        REFERENCE,
        Box::new(move |index, line| write!(line, "{} 0 R", number(index)?)),
    )))?;
    let _: u64 = file.text(String::from("] >>\nendobj\n"))?;
    let first = file.push(Box::new(Records::new(
        pages,
        PAGE,
        Box::new(move |index, line| {
            write!(
                line,
                "{} 0 obj\n<< /Type /Page /Parent 2 0 R >>\nendobj\n",
                number(index)?
            )
        }),
    )))?;
    let size = pages.checked_add(3)?;
    let table = file.text(format!("xref\n0 {size}\n"))?;
    let _: u64 = file.push(Box::new(Records::new(
        size,
        20,
        Box::new(move |object, line| {
            let offset = match object {
                0 => return line.write_all(b"0000000000 65535 f \n"),
                1 => catalog,
                2 => root,
                _ => object
                    .checked_sub(3)
                    .and_then(|index| index.checked_mul(PAGE))
                    .and_then(|within| within.checked_add(first))
                    .ok_or_else(overflow)?,
            };
            writeln!(line, "{offset:010} 00000 n ")
        }),
    )))?;
    let _: u64 = file.text(format!(
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n"
    ))?;
    Some(file)
}

/// A catalog, then a root over `count` nodes that hold `pages` pages evenly.
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn nodes(count: u32, pages: u32) -> Result<Vec<String>, Box<dyn Error>> {
    let first = usize::try_from(count)?.saturating_add(3);
    let each = usize::try_from(pages.checked_div(count).ok_or("no nodes")?)?;
    let mut bodies = vec![
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {pages} /MediaBox [0 0 612 792] >>",
            references(3..first)?
        ),
    ];
    let mut leaves = Vec::new();
    for node in 3..first {
        let start = first.saturating_add(leaves.len());
        bodies.push(format!(
            "<< /Type /Pages /Parent 2 0 R /Kids [{}] /Count {each} >>",
            references(start..start.saturating_add(each))?
        ));
        leaves.resize(
            leaves.len().saturating_add(each),
            format!("<< /Type /Page /Parent {node} 0 R >>"),
        );
    }
    bodies.extend(leaves);
    Ok(bodies)
}

/// A catalog, then one node of `pages` pages.
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn one_node(pages: u32) -> Result<Vec<String>, Box<dyn Error>> {
    let end = usize::try_from(pages)?.saturating_add(3);
    let mut bodies = vec![
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {pages} /MediaBox [0 0 612 792] >>",
            references(3..end)?
        ),
    ];
    bodies.resize(
        end.saturating_sub(1),
        String::from("<< /Type /Page /Parent 2 0 R >>"),
    );
    Ok(bodies)
}

/// A document of `objects`, numbered from 1, the first the catalog, opened under `policy`.
///
/// # Errors
///
/// If opening fails.
#[cfg(target_pointer_width = "64")]
fn opened(objects: &[String], policy: Option<&ResourcePolicy>) -> Result<Document, PdfError> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(pdf::file("1.7", " \n", objects));
    Document::open(
        &Source::from_bytes(&source)?,
        policy,
        &OpenOptions::default(),
    )
}

/// Each of [`OPERATIONS`] on each of [`REPEATED_KIDS`], opened anew, reads at most [`PER_BYTE`] per
/// byte of it and [`BEYOND`] from the open on, whether or not it fails (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a file cannot be read, or an operation reads past its bound: each one's bytes read.
#[test]
fn operations_on_repeated_kids_read_within_the_bound() -> Result<(), Box<dyn Error>> {
    let mut served = Vec::new();
    let mut past = false;
    for name in REPEATED_KIDS {
        let bytes = fs::read(format!(
            "{}/../corpus/page-count/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))?;
        let bound = u64::try_from(bytes.len())?
            .saturating_mul(PER_BYTE)
            .saturating_add(BEYOND);
        for (operation, run) in OPERATIONS {
            let counting = Arc::new(Counting::new(bytes.clone()));
            let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(&counting);
            let code = Document::open(
                &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
                None,
                &OpenOptions::default(),
            )
            .and_then(|document| run(&document))
            .err()
            .map(|error| error.code());
            let read = counting.read.load(Ordering::Relaxed);
            past |= read > bound;
            served.push(format!(
                "{name} {operation}: {read} bytes, bound {bound}, error {code:?}"
            ));
        }
    }
    if past {
        Err(served.join("\n").into())
    } else {
        Ok(())
    }
}

/// As [`random_order_lookups_cost_at_most_twice_in_order`], once a page is rotated
/// (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or random order spends more.
#[test]
fn random_order_lookups_after_a_rotation_cost_at_most_twice_in_order() -> Result<(), Box<dyn Error>>
{
    for pages in ONE_NODE {
        let file: Arc<dyn ReadAt> = Arc::new(Counting::new(file(&one_node(pages)?)?));
        let rotated = Some(pages >> 1_u32);
        let in_order = lookups(
            &file,
            None,
            rotated,
            &(0..pages).collect::<Vec<_>>(),
            u64::MAX,
        )?;
        let _: u64 = lookups(
            &file,
            None,
            rotated,
            &shuffled(pages)?,
            in_order.saturating_mul(2),
        )?;
    }
    Ok(())
}

/// Every page of one-node documents of [`ONE_NODE`] pages, looked up in random order, spends at
/// most twice the work of looking them up in order (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or random order spends more.
#[test]
fn random_order_lookups_cost_at_most_twice_in_order() -> Result<(), Box<dyn Error>> {
    for pages in ONE_NODE {
        let file: Arc<dyn ReadAt> = Arc::new(Counting::new(file(&one_node(pages)?)?));
        let in_order = lookups(&file, None, None, &(0..pages).collect::<Vec<_>>(), u64::MAX)?;
        let _: u64 = lookups(
            &file,
            None,
            None,
            &shuffled(pages)?,
            in_order.saturating_mul(2),
        )?;
    }
    Ok(())
}

/// Every page of one node of [`MILLION`] pages, looked up in random order under [`BUDGET`],
/// succeeds or fails `BudgetExceeded`.
///
/// It holds at most [`BUDGET_BOUND`] bytes allocated at once and spends at most twice the work
/// of in-order lookups (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If the file cannot be made, a lookup fails otherwise, or the work or peak is over its bound.
#[test]
fn random_order_lookups_of_a_million_pages_keep_within_the_budget() -> Result<(), Box<dyn Error>> {
    let file: Arc<dyn ReadAt> = Arc::new(million().ok_or("no file")?);
    let in_order = lookups(
        &file,
        None,
        None,
        &(0..MILLION).collect::<Vec<_>>(),
        u64::MAX,
    )?;
    let order = shuffled(MILLION)?;
    let mut limits = ResourcePolicyOptions::default();
    limits.memory_budget = Some(BUDGET);
    let policy = ResourcePolicy::new(&limits)?;
    let (found, top) = peak(|| {
        lookups(
            &file,
            Some(&policy),
            None,
            &order,
            in_order.saturating_mul(2),
        )
    });
    let refused = found
        .as_ref()
        .err()
        .and_then(|error| error.downcast_ref::<PdfError>())
        .map(PdfError::code)
        == Some(ErrorCode::BudgetExceeded);
    if (found.is_ok() || refused) && top <= BUDGET_BOUND {
        Ok(())
    } else {
        Err(format!("{found:?}, peak {top} bytes").into())
    }
}

/// The bytes of `counting` that `read` reads, the document opened first.
///
/// # Errors
///
/// If opening `counting` fails.
fn reads<F>(counting: &Arc<Counting>, read: F) -> Result<(Option<ErrorCode>, u64), Box<dyn Error>>
where
    F: FnOnce(&Document) -> Option<ErrorCode>,
{
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(counting);
    let document = Document::open(
        &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
        None,
        &OpenOptions::default(),
    )?;
    let before = counting.read.load(Ordering::Relaxed);
    let code = read(&document);
    Ok((
        code,
        counting.read.load(Ordering::Relaxed).saturating_sub(before),
    ))
}

/// Marks the middle half of the first page of `document` for redaction, applies it and saves.
///
/// # Errors
///
/// If any step fails.
fn redacted(document: &Document) -> Result<(), PdfError> {
    let mut first = PageOptions::default();
    first.index = 0;
    let page = document.page(&first)?;
    let shown = page.boundary(&BoundaryOptions::default())?;
    let mut mark = AddAnnotationOptions::default();
    mark.kind = AnnotationKind::Redact;
    mark.x = shown.width.mul_add(0.25_f64, 0.0_f64);
    mark.y = shown.height.mul_add(0.25_f64, 0.0_f64);
    mark.width = shown.width.mul_add(0.5_f64, 0.0_f64);
    mark.height = shown.height.mul_add(0.5_f64, 0.0_f64);
    drop(page.add_annotation(None, &mark)?);
    document.apply_redactions(None, &ApplyRedactionsOptions::default())?;
    save(document, &SaveOptions::default())
}

/// References to objects `numbers`.
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn references(numbers: Range<usize>) -> Result<String, Box<dyn Error>> {
    let mut list = String::new();
    for number in numbers {
        write!(list, "{number} 0 R ")?;
    }
    Ok(list)
}

/// Rotates `page` by 90 degrees.
///
/// # Errors
///
/// If rotating it fails.
fn rotate(page: &Page) -> Result<(), PdfError> {
    let mut options = RotateByOptions::default();
    options.degrees = 90_i32;
    page.rotate_by(&options)
}

/// Looks up each of the first `pages` pages of `document` and rotates it by 90 degrees.
///
/// # Errors
///
/// If a lookup or rotation fails: the page's index and the error.
#[cfg(target_pointer_width = "64")]
fn rotate_each(document: &Document, pages: u32) -> Result<(), (u32, PdfError)> {
    let mut options = PageOptions::default();
    let mut rotate = RotateByOptions::default();
    rotate.degrees = 90_i32;
    for index in 0..pages {
        options.index = index;
        document
            .page(&options)
            .and_then(|page| page.rotate_by(&rotate))
            .map_err(|error| (index, error))?;
    }
    Ok(())
}

/// A document of 2,000 pages directly under the root holds at most 1,000 bytes a page more once
/// every page is looked up and rotated than when opened.
///
/// # Errors
///
/// If a call fails, or the document holds more.
#[test]
#[cfg(target_pointer_width = "64")]
fn rotating_2000_flat_pages_holds_at_most_1000_bytes_each() -> Result<(), Box<dyn Error>> {
    let mut objects = vec![
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        format!(
            "<< /Type /Pages /Kids [{}] /Count 2000 >>",
            references(3..2_003)?
        ),
    ];
    objects.resize(2_002, small_page(2));
    let document = opened(&objects, None)?;
    let (rotated, held) = retained(|| rotate_each(&document, 2_000));
    rotated.map_err(|failed| format!("page and error {failed:?}"))?;
    if held <= 2_000 * 1_000 {
        Ok(())
    } else {
        Err(format!("{held} bytes held for 2000 pages").into())
    }
}

/// Every page of 4,000, in nodes of 50, is looked up and rotated under a memory budget of 480,000
/// bytes.
///
/// # Errors
///
/// If a call fails.
#[test]
#[cfg(target_pointer_width = "64")]
fn rotating_4000_pages_in_nodes_of_50_fits_480000_bytes() -> Result<(), Box<dyn Error>> {
    let mut objects = vec![
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        format!(
            "<< /Type /Pages /Kids [{}] /Count 4000 >>",
            references(3..83)?
        ),
    ];
    // Objects 3 to 82 are the nodes, 83 to 4082 their pages.
    for first in (83..4_083).step_by(50) {
        objects.push(format!(
            "<< /Type /Pages /Parent 2 0 R /Kids [{}] /Count 50 >>",
            references(first..first.saturating_add(50))?
        ));
    }
    for node in 3..83 {
        objects.resize(objects.len().saturating_add(50), small_page(node));
    }
    let mut limits = ResourcePolicyOptions::default();
    limits.memory_budget = Some(480_000);
    let document = opened(&objects, Some(&ResourcePolicy::new(&limits)?))?;
    rotate_each(&document, 4_000).map_err(|failed| format!("page and error {failed:?}"))?;
    Ok(())
}

/// Rotating each page right after its lookup costs work, source bytes and bytes allocated linear
/// in the pages, in each of [`SHAPES`] and [`ORDERS`] (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or a cost is not [`linear`].
#[test]
fn rotating_each_page_costs_linear() -> Result<(), Box<dyn Error>> {
    for (shape, tree) in SHAPES {
        for (name, order) in ORDERS {
            let [smaller, larger] = doubled(tree, ONE_NODE, order, false, rotate)
                .map_err(|error| format!("{shape}, {name}: {error}"))?;
            if !linear(smaller, larger) {
                return Err(format!(
                    "{shape}, {name}: {larger} bytes allocated, for half the pages {smaller}"
                )
                .into());
            }
        }
    }
    Ok(())
}

/// Rotating each page right after its lookup, in order, costs work and source bytes linear in the
/// pages where the first node's `Count` is too large (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or a cost is not [`linear`].
#[test]
fn rotating_under_a_large_count_costs_linear() -> Result<(), Box<dyn Error>> {
    let _allocated: [u64; 2] = doubled(large_count, [1_000, 2_000], IN_ORDER, false, rotate)?;
    Ok(())
}

/// Saves `document` decrypted to memory with `options`, breaking signatures.
///
/// # Errors
///
/// If saving fails.
fn save(document: &Document, options: &SaveOptions) -> Result<(), PdfError> {
    let mut given = options.clone();
    given.break_signatures = true;
    given.cipher = Some(Cipher::Unencrypted);
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(document.save(&sink, None, &given)?);
    Ok(())
}

/// Saves `document` with every option on: each optimization, gray, the lowest image quality and
/// resolution.
///
/// # Errors
///
/// If saving fails.
fn saved_with_every_option(document: &Document) -> Result<(), PdfError> {
    let mut options = SaveOptions::default();
    options.optimizations = vec![
        Optimization::CompressStreams,
        Optimization::Deduplicate,
        Optimization::ObjectStreams,
        Optimization::SubsetFonts,
    ];
    options.color_space = Some(ColorSpace::Gray);
    options.image_quality = Some(1);
    options.image_resolution = Some(1);
    save(document, &options)
}

/// A count and a lookup ask the file's size as often after [`DUPLICATES`] inserts of a page of a
/// document into itself as after one.
///
/// Each walk asks once, not once per document it reaches through earlier inserts.
///
/// # Errors
///
/// If opening, inserting or a lookup fails, or a count and lookup ask the size more often.
#[test]
fn self_inserts_keep_the_size_asked_per_walk() -> Result<(), Box<dyn Error>> {
    let counting = Arc::new(Counting::new(file(&one_node(1)?)?));
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(&counting);
    let document = Document::open(
        &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
        None,
        &OpenOptions::default(),
    )?;
    let mut insert = InsertPagesOptions::default();
    insert.pages = Some(vec![0]);
    let mut asked = Vec::new();
    for _ in 0..DUPLICATES {
        document.insert_pages(&document, &insert)?;
        let before = counting.sizes.load(Ordering::Relaxed);
        let _pages = document.page_count()?;
        let _page = document.page(&PageOptions::default())?;
        asked.push(
            counting
                .sizes
                .load(Ordering::Relaxed)
                .saturating_sub(before),
        );
    }
    if asked.windows(2).all(|pair| pair.first() == pair.last()) {
        Ok(())
    } else {
        Err(format!("sizes asked after each insert: {asked:?}").into())
    }
}

/// A page past kids of negative `Count` that each hold one node of many pages: more kids reached
/// than the file has objects is malformed, as enumerating them is, read in about one walk.
///
/// # Errors
///
/// If opening fails, or the lookup does not fail with [`ErrorCode::Malformed`] within [`WALKS`]
/// counts.
#[test]
fn shared_negative_counts_cost_one_walk() -> Result<(), Box<dyn Error>> {
    let shared = NEGATIVE.saturating_add(3);
    let mut bodies = vec![
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        format!(
            "<< /Type /Pages /Kids [{}] /Count -1 >>",
            references(3..shared)?
        ),
    ];
    for _ in 0..NEGATIVE {
        bodies.push(format!(
            "<< /Type /Pages /Parent 2 0 R /Kids [{shared} 0 R] /Count -1 >>"
        ));
    }
    let first = shared.saturating_add(1);
    let pages = references(first..first.saturating_add(SHARED))?;
    bodies.push(format!(
        "<< /Type /Pages /Kids [{pages}] /Count {SHARED} >>"
    ));
    for _ in 0..SHARED {
        bodies.push(format!("<< /Type /Page /Parent {shared} 0 R >>"));
    }
    let index = NEGATIVE.saturating_sub(1).saturating_mul(SHARED);
    let found = lookup(file(&bodies)?, u32::try_from(index)?)?;
    if (found.0, found.1) == (Some(ErrorCode::Malformed), true) {
        Ok(())
    } else {
        Err(format!("error, bounded reads, bytes read and a count's {found:?}").into())
    }
}

/// `0..count` shuffled by Fisher-Yates, driven by xorshift (G. Marsaglia, 2003) from [`SEED`].
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn shuffled(count: u32) -> Result<Vec<u32>, Box<dyn Error>> {
    let mut order: Vec<u32> = (0..count).collect();
    let mut state = SEED;
    for last in (1..order.len()).rev() {
        state ^= state.wrapping_shl(13);
        state ^= state.wrapping_shr(17);
        state ^= state.wrapping_shl(5);
        let pick = usize::try_from(state)?
            .checked_rem(last.saturating_add(1))
            .ok_or("no pick")?;
        order.swap(last, pick);
    }
    Ok(order)
}

/// A page whose parent is object `parent`, with a media box and a font of its own.
#[cfg(target_pointer_width = "64")]
fn small_page(parent: usize) -> String {
    format!(
        "<< /Type /Page /Parent {parent} 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 << /Type /Font \
         /Subtype /Type1 /BaseFont /Helvetica >> >> >> >>"
    )
}

/// A balanced tree whose `Count`s are right split in halves and saved: at most [`SPLITS`] times what
/// counting its pages reads, as splitting walks the tree once.
///
/// # Errors
///
/// If opening, splitting or saving fails, or they read more than [`SPLITS`] times a count, in
/// reads or bytes.
#[test]
fn split_and_save_walk_once() -> Result<(), Box<dyn Error>> {
    let (bodies, pages) = balanced()?;
    let counting = Arc::new(Counting::new(file(&bodies)?));
    let calls = || counting.calls.load(Ordering::Relaxed);
    let start = calls();
    let (_, walk) = reads(&counting, |document| {
        document.page_count().err().map(|error| error.code())
    })?;
    let counted = calls().saturating_sub(start);
    let mut options = SplitOptions::default();
    options.by = SplitBy::Ranges;
    options.starts = vec![0, u32::try_from(pages >> 1_u32)?];
    let begun = calls();
    let (code, read) = reads(&counting, |document| {
        let save = || -> Result<(), PdfError> {
            let parts = document.split(&options)?;
            while let Some(part) = parts.next()? {
                let sink = Sink::in_memory(&MemorySinkOptions::default())?;
                drop(part.save(&sink, None, &SaveOptions::default())?);
            }
            Ok(())
        };
        save().err().map(|error| error.code())
    })?;
    let split = calls().saturating_sub(begun);
    if code.is_none()
        && read <= walk.saturating_mul(SPLITS)
        && split <= counted.saturating_mul(SPLITS)
    {
        Ok(())
    } else {
        Err(format!(
            "error {code:?}, reads {split} and {read} bytes, a count's {counted} and {walk}"
        )
        .into())
    }
}

/// Splits `document` a page apiece, allowing loss, and saves the first two parts.
///
/// # Errors
///
/// If splitting or saving fails.
fn split_and_saved(document: &Document) -> Result<(), PdfError> {
    let mut options = SplitOptions::default();
    options.by = SplitBy::Pages;
    options.count = 1;
    options.allow_loss = true;
    let parts = document.split(&options)?;
    for _ in 0_u8..2 {
        if let Some(part) = parts.next()? {
            save(&part, &SaveOptions::default())?;
        }
    }
    Ok(())
}

/// A catalog, then a root whose every kid is a node of one page with a `Count` of a million.
///
/// # Errors
///
/// Never: writing to a `String` does not fail.
fn too_large() -> Result<Vec<String>, Box<dyn Error>> {
    let mut bodies = vec![
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {LARGE} >>",
            references(3..LARGE.saturating_add(3))?
        ),
    ];
    for node in 3..LARGE.saturating_add(3) {
        bodies.push(format!(
            "<< /Type /Pages /Parent 2 0 R /Kids [{} 0 R] /Count 1000000 >>",
            node.saturating_add(LARGE)
        ));
    }
    for node in 3..LARGE.saturating_add(3) {
        bodies.push(format!("<< /Type /Page /Parent {node} 0 R >>"));
    }
    Ok(bodies)
}
