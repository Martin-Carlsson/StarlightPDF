//! Finding the page of a warning costs little next to reading the page, and finds the same page (#489).

extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use core::iter;

use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::extract::{BlockUnit, BlocksOptions, SearchOptions, TextOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::page::Page;
use starlightpdf::rendering::RenderOptions;
use starlightpdf::{ErrorCode, PdfError};
use starlightpdf_memory::pdf::{self, stream};
use starlightpdf_memory::{Made, big_endian, zlib};

/// The first object of every file, its page tree object 2.
const CATALOG: &str = "<< /Type /Catalog /Pages 2 0 R >>";

/// Pages of each node of [`chain`].
const CHAINED: usize = 4;

/// The clause of a stream cut short.
const CUT: &str = "ISO 32000-2:2020, 7.4.4.1";

/// Content that blackens the page.
const FILL: &str = "0 g 0 0 100 100 re f";

/// Content that blackens the left half of the page.
const HALF: &str = "0 g 0 0 50 100 re f";

/// Kids listed before the node that is its own parent, or in the shared array.
const KIDS: usize = 16_000;

/// The clause of a `Parent` met again.
const LOOP: &str = "ISO 32000-2:2020, 7.7.3.4";

/// Objects in each object stream of a file with several.
const MEMBERS: usize = 200;

/// Nodes above the page of [`shared`] and the last pages of [`chain`].
const NODES: usize = 250;

/// Every operation that fills in the page of its warnings.
const OPERATIONS: [Operation; 9] = [
    Operation::Blocks(BlockUnit::Character),
    Operation::Blocks(BlockUnit::Column),
    Operation::Blocks(BlockUnit::Line),
    Operation::Blocks(BlockUnit::Paragraph),
    Operation::Blocks(BlockUnit::Word),
    Operation::Render,
    Operation::Search,
    Operation::Text(false),
    Operation::Text(true),
];

/// Pages of [`search_under_a_loop_costs_under_a_tenth_a_page`].
const SEARCHED: u32 = 20;

/// A tenth of a page's default work limit, 671,088,640.
const TENTH: u64 = 1 << 26;

/// A document whose page `index` is read, and the warnings it then has.
struct Case {
    /// The file.
    file: Vec<u8>,
    /// The page read first, and where a blank page is then inserted.
    first: Option<(u32, Option<u32>)>,
    /// The page read.
    index: u32,
    /// What the case is.
    name: &'static str,
    /// The object and the page of each [`CUT`] warning.
    warned: Vec<(u32, Option<u32>)>,
}

impl Case {
    /// The warnings once its page is read with `operation`.
    ///
    /// # Errors
    ///
    /// Where a call fails.
    fn read(&self, operation: Operation) -> Made<Vec<Warning>> {
        let document = opened(self.file.clone())?;
        let run = |index| -> Made<()> {
            let (found, _) = operation.run(&document, index)?;
            drop(found.map_err(ErrorCode::name)?);
            Ok(())
        };
        if let Some((first, at)) = self.first {
            run(first)?;
            if at.is_some() {
                let mut options = InsertBlankPageOptions::default();
                options.index = at;
                drop(document.insert_blank_page(&options)?);
            }
        }
        run(self.index)?;
        Ok(noted(&document)?)
    }
}

/// Operations and the work of each.
type Costs = Vec<(Operation, u64)>;

/// How many blocks, spans or hits an operation found, and the image, or how it failed.
type Found = Result<(usize, Vec<u8>), ErrorCode>;

/// The objects of a file, and the numbers of its cut contents, in page order.
type Objects = (Vec<Vec<u8>>, Vec<usize>);

/// An operation on a page.
#[derive(Clone, Copy, Debug)]
enum Operation {
    /// `Page::blocks` in a unit.
    Blocks(BlockUnit),
    /// `Page::render`.
    Render,
    /// `Document::search` of the page.
    Search,
    /// `Page::text`, in reading order or not.
    Text(bool),
}

impl Operation {
    /// How many blocks, spans or hits it finds on `page`, the one at `index` of `document`; an image goes to `sink`.
    ///
    /// # Errors
    ///
    /// Where a call fails.
    fn count(
        self,
        document: &Document,
        (page, index): (&Page, u32),
        sink: &Sink,
    ) -> Result<usize, PdfError> {
        let mut count = 0_usize;
        match self {
            Self::Blocks(unit) => {
                let mut options = BlocksOptions::default();
                options.unit = unit;
                let found = page.blocks(&options)?;
                while found.next()?.is_some() {
                    count = count.saturating_add(1);
                }
            }
            Self::Render => page.render(sink, None, &RenderOptions::default())?,
            Self::Search => {
                let mut options = query();
                options.pages = Some(vec![index]);
                let found = document.search(&options)?;
                while found.next()?.is_some() {
                    count = count.saturating_add(1);
                }
            }
            Self::Text(reading_order) => {
                let mut options = TextOptions::default();
                options.reading_order = reading_order;
                let found = page.text(&options)?;
                while found.next()?.is_some() {
                    count = count.saturating_add(1);
                }
            }
        }
        Ok(count)
    }

    /// What it finds on page `index` of `document`, and its work.
    ///
    /// # Errors
    ///
    /// Where looking up the page or making or emptying a sink fails.
    fn run(self, document: &Document, index: u32) -> Result<(Found, u64), PdfError> {
        let mut options = PageOptions::default();
        options.index = index;
        let page = document.page(&options)?;
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        let start = starlightpdf::work_spent();
        let counted = self.count(document, (&page, index), &sink);
        let work = starlightpdf::work_spent().saturating_sub(start);
        let found = match counted {
            Ok(count) => Ok((count, sink.take_bytes()?)),
            Err(error) => Err(error.code()),
        };
        Ok((found, work))
    }
}

/// A search, one hit at a time.
#[derive(Debug)]
struct Searched {
    /// The work of each hit, the first with the search's start, and of finding no more.
    costs: Vec<u64>,
    /// The page of each hit, then `None`.
    pages: Vec<Option<u32>>,
    /// The warnings left.
    warnings: Vec<Warning>,
}

/// A warning's clause, object and page.
type Warning = (String, Option<u32>, Option<u32>);

/// A page index gives the same page after a warning's page was looked up as it did before the lookup left out reads
/// (ISO 32000-2:2020, 7.7.3.2).
///
/// In the file of [`deep`], index 2 is the root's third kid, by `Count`s of 1; only the lookup reaches the kid skipped.
/// In that of [`skipping`], reading all again reaches it too, so index 3 is a page under the nodes, by the kids.
///
/// # Panics
///
/// If an operation fails or the index gives another page.
#[test]
fn a_page_found_leaves_an_index_its_page() {
    let drawn = |file, first: Option<Operation>, index| -> Made<Found> {
        let document = opened(file)?;
        if let Some(operation) = first {
            drop(operation.run(&document, 0)?.0.map_err(ErrorCode::name)?);
        }
        Ok(Operation::Render.run(&document, index)?.0)
    };
    let files = [
        deep(true).map(|objects| (written(&objects), 2)),
        skipping().map(|file| (file, 3)),
    ];
    let found = files
        .into_iter()
        .map(|made| {
            let (file, index) = made?;
            // A search counts the pages, and so meets the kid itself.
            OPERATIONS
                .into_iter()
                .filter(|operation| !matches!(operation, Operation::Search))
                .map(|operation| drawn(file.clone(), Some(operation), index))
                .collect::<Made<Vec<_>>>()
        })
        .collect::<Made<Vec<_>>>();
    let alone = content(HALF, false).and_then(|half| {
        let file = [CATALOG.into(), node("", "3 0 R", 1), sheet(2, 4), half];
        drawn(written(&file), None, 0)
    });
    assert!(
        matches!((&found, &alone), (Ok(all), Ok(one)) if one.is_ok() && all.iter().flatten().all(|other| other == one)),
        "{:?}",
        (found.err(), alone.err())
    );
}

/// A change after a warning's page is found succeeds in every memory budget it succeeds in without.
///
/// # Panics
///
/// If one fails, or the change fails in every budget or in none.
#[test]
fn a_page_found_leaves_the_memory_budget_to_later_calls() {
    let found = wide(KIDS, true)
        .map(|(objects, _)| written(&objects))
        .and_then(|file| {
            (5..25)
                .map(|tenths: u64| {
                    let budget = tenths.saturating_mul(100_000);
                    Ok((
                        budget,
                        inserted(&file, budget, false)?,
                        inserted(&file, budget, true)?,
                    ))
                })
                .collect::<Made<Vec<_>>>()
        })
        .map_err(|error| error.to_string());
    let succeeded = |all: &Vec<(u64, bool, bool)>| {
        all.iter().any(|one| one.1)
            && !all.iter().all(|one| one.1)
            && all.iter().all(|one| one.1 == one.2)
    };
    assert!(
        found.as_ref().is_ok_and(succeeded),
        "{found:?}: a budget, and whether the change succeeds without and with a page found before"
    );
}

/// The cases of [`warning_keeps_its_page`].
///
/// # Errors
///
/// As [`content`].
fn cases() -> Made<[Case; 7]> {
    let flat = flat()?;
    let nested = nested()?;
    let deep = deep(false)?;
    let last = u32::try_from(deep.len())?;
    Ok([
        Case {
            file: flat.clone(),
            first: None,
            index: 2,
            name: "flat",
            warned: vec![(8, Some(2))],
        },
        // Pages 3, 6 and 8 come before.
        Case {
            file: nested.clone(),
            first: None,
            index: 3,
            name: "nested",
            warned: vec![(11, Some(3))],
        },
        // Page 3 and the 3 pages of node 4 come before.
        Case {
            file: nested.clone(),
            first: None,
            index: 4,
            name: "after a node",
            warned: vec![(12, Some(4))],
        },
        // Its first position.
        Case {
            file: twice()?,
            first: None,
            index: 3,
            name: "listed twice",
            warned: vec![(6, Some(1))],
        },
        Case {
            file: flat,
            first: Some((1, Some(0))),
            index: 3,
            name: "moved",
            warned: vec![(7, Some(1)), (8, Some(3))],
        },
        Case {
            file: nested,
            first: Some((3, Some(1))),
            index: 5,
            name: "moved by a page in a node before",
            warned: vec![(11, Some(3)), (12, Some(5))],
        },
        // Page 0's lookup, out of work before, tells no other of the kid it meets.
        Case {
            file: written(&deep),
            first: Some((0, None)),
            index: 1,
            name: "after a page deep under a kid skipped",
            warned: vec![(4, None), (last, Some(1))],
        },
    ])
}

/// A tree of [`NODES`] nodes, the root first, each holding [`CHAINED`] pages and then the next node, every page with
/// its own content, cut if `cut`; and the cut contents, in page order.
///
/// # Errors
///
/// As [`content`].
fn chain(cut: bool) -> Made<Objects> {
    let pages = NODES.saturating_mul(CHAINED);
    let first = NODES.saturating_add(2);
    let contents = first.saturating_add(pages);
    let mut objects = vec![CATALOG.into()];
    for (number, above) in (2..first).zip(0_usize..) {
        let before = above.saturating_mul(CHAINED);
        let mut kids = references(first.saturating_add(before)..)
            .take(CHAINED)
            .collect::<String>();
        let next = number.saturating_add(1);
        if next < first {
            kids.push_str(&reference(next));
        }
        let parent = if above == 0 {
            String::new()
        } else {
            format!("/Parent {} 0 R ", number.saturating_sub(1))
        };
        objects.push(node(&parent, &kids, pages.saturating_sub(before)));
    }
    for (at, held) in (contents..).take(pages).zip(0_usize..) {
        let holder = held.checked_div(CHAINED).ok_or("a node")?;
        objects.push(sheet(holder.saturating_add(2), at));
    }
    finish(objects, (contents, pages), cut)
}

/// `data` in Flate, the last 2 bytes of its Adler-32 missing if `cut` (RFC 1950, 2.2).
///
/// # Errors
///
/// As [`zlib`].
fn coded(data: &[u8], cut: bool) -> Made<Vec<u8>> {
    let mut coded = zlib(data)?;
    if cut {
        coded.truncate(coded.len().saturating_sub(2));
    }
    Ok(coded)
}

/// A content stream of `data` [`coded`].
///
/// # Errors
///
/// As [`zlib`].
fn content(data: &str, cut: bool) -> Made<Vec<u8>> {
    Ok(stream(
        "/Filter /FlateDecode",
        &coded(data.as_bytes(), cut)?,
    ))
}

/// The warning of cut stream `object` on page `page`.
fn cut(object: u32, page: Option<u32>) -> Warning {
    (CUT.into(), Some(object), page)
}

/// The page of [`shared`], under a node that lists a kid that is no dictionary, and a page blackening its left half.
///
/// The kid comes before the nodes of [`shared`]; the other page's content is the last object, cut. The root lists the
/// page, that node if `listed`, and the other page.
///
/// # Errors
///
/// As [`content`].
fn deep(listed: bool) -> Made<Vec<Vec<u8>>> {
    let mut objects = shared(false, true)?;
    let top = objects.len().saturating_add(1);
    let [skipped, other, half] = [1, 2, 3].map(|more| top.saturating_add(more));
    let root = if listed {
        node("", &references([3, top, other]).collect::<String>(), 3)
    } else {
        node("", &references([3, other]).collect::<String>(), 2)
    };
    // Objects 2 and 6.
    for (place, object) in [(1, root), (5, under(top))] {
        *objects.get_mut(place).ok_or("no object")? = object;
    }
    let kids = references([skipped, 6]).collect::<String>();
    objects.extend([
        node("/Parent 2 0 R ", &kids, 1),
        b"7".to_vec(),
        sheet(2, half),
        content(HALF, true)?,
    ]);
    Ok(objects)
}

/// `objects`, then the contents of `pages` pages from object `first` on, cut if `cut`; and the cut ones.
///
/// # Errors
///
/// As [`content`].
fn finish(mut objects: Vec<Vec<u8>>, (first, pages): (usize, usize), cut: bool) -> Made<Objects> {
    objects.extend(iter::repeat_n(content(FILL, cut)?, pages));
    let damaged = if cut { pages } else { 0 };
    Ok((objects, (first..).take(damaged).collect()))
}

/// Pages 3, 4 and 5 under the root; contents 7 and 8, of pages 4 and 5, are cut.
///
/// # Errors
///
/// As [`content`].
fn flat() -> Made<Vec<u8>> {
    Ok(written(&[
        CATALOG.into(),
        node("", "3 0 R 4 0 R 5 0 R", 3),
        sheet(2, 6),
        sheet(2, 7),
        sheet(2, 8),
        content(FILL, false)?,
        content(FILL, true)?,
        content(FILL, true)?,
    ]))
}

/// Whether a blank page can be inserted in `file` under a memory budget of `budget` bytes once its last page is looked up
/// and, if `read`, its text read, which warns.
///
/// # Errors
///
/// Where another call fails, or the insertion otherwise than [`ErrorCode::BudgetExceeded`].
fn inserted(file: &[u8], budget: u64, read: bool) -> Made<bool> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file.to_vec());
    let mut limits = ResourcePolicyOptions::default();
    limits.memory_budget = Some(budget);
    let document = Document::open(
        &Source::from_bytes(&source)?,
        Some(&ResourcePolicy::new(&limits)?),
        &OpenOptions::default(),
    )?;
    let mut options = PageOptions::default();
    options.index = u32::try_from(KIDS)?.saturating_sub(1);
    let page = document.page(&options)?;
    if read {
        drop(page.text(&TextOptions::default())?.next()?);
        if noted(&document)?
            .iter()
            .all(|one| one.2 != Some(options.index))
        {
            return Err("no page found".into());
        }
    }
    match document.insert_blank_page(&InsertBlankPageOptions::default()) {
        Ok(_) => Ok(true),
        Err(error) if error.code() == ErrorCode::BudgetExceeded => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Page 3 of cut content 5, its parent 4 its own parent, listing the page [`KIDS`] times and then itself.
///
/// # Errors
///
/// As [`content`].
fn looped() -> Made<Vec<Vec<u8>>> {
    let mut kids = reference(3).repeat(KIDS);
    kids.push_str(&reference(4));
    Ok(vec![
        CATALOG.into(),
        node("", "3 0 R", 1),
        sheet(4, 5),
        node("/Parent 4 0 R ", &kids, 1),
        content(FILL, true)?,
    ])
}

/// Page 3 of cut content 4 under `nodes` nodes, 6 and on, each the parent of the one before, the first of the last.
///
/// All have `Kids` 5: [`KIDS`] other pages, then page 3 and every node.
///
/// # Errors
///
/// As [`content`].
fn looped_apart(nodes: usize) -> Made<Vec<Vec<u8>>> {
    let end = nodes.saturating_add(6);
    let others = end..end.saturating_add(KIDS);
    let kids = references(others.clone().chain([3]).chain(6..end)).collect::<String>();
    let mut objects = vec![
        CATALOG.into(),
        node("", "3 0 R", 1),
        sheet(6, 4),
        content(FILL, true)?,
        format!("[{kids}]").into_bytes(),
    ];
    objects.extend((7..end).chain([6]).map(under));
    objects.extend(others.map(|_| sheet(6, 4)));
    Ok(objects)
}

/// Pages 3, 6, 8, 9 and 5: node 4 holds 6 and node 7, which holds 8 and 9. Contents 11 and 12, of pages 9 and 5, are
/// cut.
///
/// # Errors
///
/// As [`content`].
fn nested() -> Made<Vec<u8>> {
    Ok(written(&[
        CATALOG.into(),
        node("", "3 0 R 4 0 R 5 0 R", 5),
        sheet(2, 10),
        node("/Parent 2 0 R ", "6 0 R 7 0 R", 3),
        sheet(2, 12),
        sheet(4, 10),
        node("/Parent 4 0 R ", "8 0 R 9 0 R", 2),
        sheet(7, 10),
        sheet(7, 11),
        content(FILL, false)?,
        content(FILL, true)?,
        content(FILL, true)?,
    ]))
}

/// A page tree node of `count` pages with the entry `parent`, if any.
fn node(parent: &str, kids: &str, count: usize) -> Vec<u8> {
    format!("<< /Type /Pages {parent}/Kids [{kids}] /Count {count} >>").into_bytes()
}

/// The warnings of `document`.
///
/// # Errors
///
/// As [`Document::warnings`].
fn noted(document: &Document) -> Result<Vec<Warning>, PdfError> {
    let found = document.warnings()?;
    let mut all = Vec::new();
    while let Some(one) = found.next()? {
        all.push((one.clause, one.object_number, one.page));
    }
    Ok(all)
}

/// Opens `file` under the default limits.
///
/// # Errors
///
/// As [`Document::open`].
fn opened(file: Vec<u8>) -> Result<Document, PdfError> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    Document::open(&Source::from_bytes(&source)?, None, &OpenOptions::default())
}

/// The PDF 1.7 file of `objects`, all but streams in object streams of `members`, `before` spaces at the start of the
/// first; the last is `cut`, if so (ISO 32000-2:2020, 7.5.7, 7.5.8).
///
/// # Errors
///
/// As [`content`].
fn packed(objects: &[Vec<u8>], members: usize, (before, cut): (usize, bool)) -> Made<Vec<u8>> {
    // Each entry: type, offset or object stream, generation or index (7.5.8.3).
    let mut rows = BTreeMap::from([(0, [0, 0, 0, 0, 0, 0xFF, 0xFF])]);
    let entry = |kind: u8, value: usize, last: usize| {
        let ([one, two, three, four], [.., high, low]) = (big_endian(value), big_endian(last));
        [kind, one, two, three, four, high, low]
    };
    let (streams, held): (Vec<_>, Vec<_>) = (1_usize..)
        .zip(objects)
        .partition(|&(_, object)| object.ends_with(b"endstream"));
    let mut bodies = streams
        .into_iter()
        .map(|(number, object)| (number, object.clone()))
        .collect::<Vec<_>>();
    let last = held.len().div_ceil(members);
    for ((holder, chunk), nth) in (objects.len().saturating_add(1)..)
        .zip(held.chunks(members))
        .zip(1..)
    {
        let (mut index, mut data) = (String::new(), vec![b' '; if nth == 1 { before } else { 0 }]);
        for (place, &(number, object)) in (0..).zip(chunk) {
            index.extend([number, data.len()].map(|one| format!("{one} ")));
            data.extend_from_slice(object);
            data.push(b' ');
            let _none = rows.insert(number, entry(2, holder, place));
        }
        let coded = coded(&[index.as_bytes(), &data].concat(), cut && nth == last)?;
        let entries = format!(
            "/Type /ObjStm /N {} /First {} /Filter /FlateDecode",
            chunk.len(),
            index.len()
        );
        bodies.push((holder, stream(&entries, &coded)));
    }
    let mut file = b"%PDF-1.7\n".to_vec();
    for (number, body) in bodies {
        let _none = rows.insert(number, entry(1, file.len(), 0));
        file.extend([format!("{number} 0 obj\n").as_bytes(), &body, b"\nendobj\n"].concat());
    }
    let (table, start) = (rows.len(), file.len());
    let _none = rows.insert(table, entry(1, start, 0));
    let entries = format!("/Type /XRef /Size {} /W [1 4 2] /Root 1 0 R", rows.len());
    let data = rows.into_values().collect::<Vec<_>>().concat();
    file.extend_from_slice(format!("{table} 0 obj\n").as_bytes());
    file.extend(stream(&entries, &data));
    file.extend_from_slice(format!("\nendobj\nstartxref\n{start}\n%%EOF\n").as_bytes());
    Ok(file)
}

/// How often the `Kids` of [`shared`] list the page, before the nodes.
const fn pages_shared() -> usize {
    KIDS.saturating_sub(NODES).saturating_add(1)
}

/// On the page of [`looped`], each operation takes under [`TENTH`], also in an object stream longer than a call keeps,
/// 1 MiB, and on that of [`looped_apart`] where 200 nodes loop and the last object stream is cut.
///
/// It gives no text, the page drawn, and two warnings without a page, as the node has no position in the tree
/// (ISO 32000-2:2020, 7.7.3.2, 7.7.3.4), then one of the cut object stream.
///
/// # Panics
///
/// If an operation fails, gives anything else or takes more.
#[test]
fn parent_loop_costs_under_a_tenth() {
    let warned = [(LOOP.into(), Some(4), None), cut(5, None)];
    let apart = [
        (LOOP.into(), Some(6), None),
        cut(4, None),
        (CUT.into(), None, None),
    ];
    within(&[
        looped().and_then(|objects| same(&written(&objects), &warned, true)),
        looped().and_then(|objects| {
            let file = packed(&objects, usize::MAX, (0x10_0000, false))?;
            same(&file, &warned, true)
        }),
        looped_apart(200).and_then(|objects| {
            let file = packed(&objects, MEMBERS, (0, true))?;
            same(&file, &apart, true)
        }),
    ]);
}

/// The options of a search for `A`.
fn query() -> SearchOptions {
    let mut options = SearchOptions::default();
    options.query = String::from("A");
    options
}

/// A reference to object `number`.
fn reference(number: usize) -> String {
    format!("{number} 0 R ")
}

/// References to objects `numbers`.
fn references<I>(numbers: I) -> impl Iterator<Item = String>
where
    I: IntoIterator<Item = usize>,
{
    numbers.into_iter().map(reference)
}

/// The work of each of [`OPERATIONS`] on page 0 of `file`, each in a document of its own.
///
/// Each found no text, drew [`FILL`] and left the warnings `warned`; but where the pages are not `countable`, the
/// search failed [`ErrorCode::Malformed`] and left none.
///
/// # Errors
///
/// Where a call fails or gives anything else.
fn same(file: &[u8], warned: &[Warning], countable: bool) -> Made<Costs> {
    let sound = written(&[
        CATALOG.into(),
        node("", "3 0 R", 1),
        sheet(2, 4),
        content(FILL, false)?,
    ]);
    let mut costs = Vec::new();
    for operation in OPERATIONS {
        let (drawn, _) = operation.run(&opened(sound.clone())?, 0)?;
        let document = opened(file.to_vec())?;
        let (found, work) = operation.run(&document, 0)?;
        let warnings = noted(&document)?;
        let (expected, left) = if countable || !matches!(operation, Operation::Search) {
            (drawn, warned)
        } else {
            (Err(ErrorCode::Malformed), &[][..])
        };
        if found != expected || found.is_ok_and(|(count, _)| count != 0) {
            return Err(format!("{operation:?}: another result").into());
        }
        if warnings != left {
            return Err(format!("{operation:?}: {warnings:?}").into());
        }
        costs.push((operation, work));
    }
    Ok(costs)
}

/// Searching a valid tree of 1,000 pages, each with its own cut content, takes little for the warnings in all.
///
/// Under [`TENTH`] where the root lists them all; where 250 nodes one in the other hold 4 each, or the root's `Kids` are
/// 500,000 bytes into an object stream, under [`TENTH`] more than with whole contents, as finding such pages and what
/// they inherit takes more. Each warning carries its page.
///
/// # Panics
///
/// If a search fails, gives anything else or takes more.
#[test]
fn search_of_cut_pages_costs_under_a_tenth_in_all() {
    let pages = NODES.saturating_mul(CHAINED);
    let plain = |(objects, contents): Objects| searched(written(&objects), contents);
    let deep = |(objects, contents): Objects| {
        searched(packed(&objects, MEMBERS, (500_000, false))?, contents)
    };
    let spent = [
        wide(pages, true).and_then(plain),
        chain(true).and_then(plain),
        chain(false).and_then(plain),
        wide(pages, true).and_then(deep),
        wide(pages, false).and_then(deep),
    ]
    .map(|made| made.map_err(|error| error.to_string()));
    assert!(
        matches!(
            spent,
            [Ok(flat), Ok(damaged), Ok(whole), Ok(packed), Ok(sound)]
                if flat < TENTH
                    && damaged < whole.saturating_add(TENTH)
                    && packed < sound.saturating_add(TENTH)
        ),
        "{spent:?}: flat, chain cut, chain whole, packed cut, packed whole; the first under {TENTH}, the second and the \
         fourth under the next and {TENTH}"
    );
}

/// The search of [`searched_under_a_loop`] takes under [`TENTH`] for each page.
///
/// It finds one hit a page and leaves the loop's warning once, then one a page, all without a page.
///
/// # Panics
///
/// If the search fails, gives anything else or takes more for a page.
#[test]
fn search_under_a_loop_costs_under_a_tenth_a_page() {
    let mut pages = (0..SEARCHED).map(Some).collect::<Vec<_>>();
    pages.push(None);
    let mut warnings = vec![(LOOP.into(), Some(3), None)];
    // Contents follow the catalog, the root, the node and the pages.
    warnings.extend(
        (SEARCHED.saturating_add(4)..)
            .zip(0..SEARCHED)
            .map(|(object, _)| cut(object, None)),
    );
    let found = searched_under_a_loop().map_err(|error| error.to_string());
    assert_eq!(
        found.as_ref().map(|all| (&all.pages, &all.warnings)),
        Ok((&pages, &warnings))
    );
    let costs = found.map_or_default(|all| all.costs);
    assert!(
        costs.iter().all(|&work| work < TENTH),
        "{costs:?}, each under {TENTH}"
    );
}

/// The work of a search of every page of `file`, once it found nothing and left only a warning for each of `contents`,
/// the `i`th on page `i`.
///
/// # Errors
///
/// Where a call fails or gives anything else.
fn searched(file: Vec<u8>, contents: Vec<usize>) -> Made<u64> {
    let document = opened(file)?;
    let start = starlightpdf::work_spent();
    let hit = document.search(&query())?.next()?;
    let work = starlightpdf::work_spent().saturating_sub(start);
    if hit.is_some() {
        return Err("a hit".into());
    }
    let expected = (0..)
        .zip(contents)
        .map(|(page, object)| Ok(cut(u32::try_from(object)?, Some(page))))
        .collect::<Made<Vec<_>>>()?;
    let found = noted(&document)?;
    if found != expected {
        let other = expected.iter().zip(&found).find(|&(one, two)| one != two);
        return Err(format!("{} warnings, {other:?}", found.len()).into());
    }
    Ok(work)
}

/// A search of [`SEARCHED`] pages, each showing one `A` in its own cut content, so that a hit ends each page.
///
/// Their parent 3 is its own parent and lists them in turn, [`KIDS`] in all, and then itself.
///
/// # Errors
///
/// Where a call fails.
fn searched_under_a_loop() -> Made<Searched> {
    let count = usize::try_from(SEARCHED)?;
    let contents = count.saturating_add(4);
    let font = contents.saturating_add(count);
    let mut kids = references((4..contents).cycle().take(KIDS)).collect::<String>();
    kids.push_str(&reference(3));
    let mut objects = vec![
        CATALOG.into(),
        node("", &references(4..contents).collect::<String>(), count),
        node("/Parent 3 0 R ", &kids, 1),
    ];
    objects.extend((contents..font).map(|object| {
        format!(
            "<< /Type /Page /Parent 3 0 R /MediaBox [0 0 100 100] /Resources << /Font << /F {font} 0 R >> >> \
             /Contents {object} 0 R >>"
        )
        .into_bytes()
    }));
    let text = content("BT /F 12 Tf 10 50 Td (A) Tj ET", true)?;
    objects.extend(iter::repeat_n(text, count));
    objects.push(b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec());
    let document = opened(written(&objects))?;
    let (mut pages, mut costs) = (Vec::new(), Vec::new());
    let mut start = starlightpdf::work_spent();
    let hits = document.search(&query())?;
    for _ in 0..=SEARCHED {
        pages.push(hits.next()?.map(|hit| hit.page));
        let now = starlightpdf::work_spent();
        costs.push(now.saturating_sub(start));
        start = now;
    }
    Ok(Searched {
        costs,
        pages,
        warnings: noted(&document)?,
    })
}

/// Page 3 of cut content 4 under [`NODES`] nodes, 6 and on, each the parent of the next.
///
/// All have `Kids` 5: the page many times, or else, if `apart`, as many other pages, then every node but the first,
/// [`KIDS`] in all, and, if `apart`, the page. The root lists the page, and the first node if `reached`.
///
/// # Errors
///
/// As [`content`].
fn shared(reached: bool, apart: bool) -> Made<Vec<Vec<u8>>> {
    let end = NODES.saturating_add(6);
    let others = end..end.saturating_add(if apart { pages_shared() } else { 0 });
    let mut kids = if apart {
        references(others.clone()).collect()
    } else {
        reference(3).repeat(pages_shared())
    };
    kids.extend(references(7..end));
    if apart {
        kids.push_str(&reference(3));
    }
    let root = if reached {
        node("", "3 0 R 6 0 R", 2)
    } else {
        node("", "3 0 R", 1)
    };
    let mut objects = vec![
        CATALOG.into(),
        root,
        sheet(end.saturating_sub(1), 4),
        content(FILL, true)?,
        format!("[{kids}]").into_bytes(),
    ];
    objects.extend(iter::once(2).chain(6..end.saturating_sub(1)).map(under));
    objects.extend(others.map(|_| sheet(6, 4)));
    Ok(objects)
}

/// On the page of [`shared`], each operation takes under [`TENTH`].
///
/// It gives no text, the page drawn and its content's warning, whose page is the sum of the `Count`s, all 1, of the
/// kids before each ancestor (ISO 32000-2:2020, 7.7.3.2): the page in the root, and for each node but the first, the
/// pages listed and the nodes between. Where the root does not list the first node, neither it nor the page has a
/// position, also with other pages in object streams, the last cut, which leaves a warning more. Where it does, each node
/// is its own descendant and the pages cannot be counted, so the search fails.
///
/// # Panics
///
/// If an operation gives anything else or takes more.
#[test]
fn shared_kids_cost_under_a_tenth() {
    let before = (pages_shared()..KIDS).fold(1, usize::saturating_add);
    let page = u32::try_from(before).ok();
    within(&[
        shared(true, false).and_then(|objects| same(&written(&objects), &[cut(4, page)], false)),
        shared(false, false).and_then(|objects| same(&written(&objects), &[cut(4, None)], true)),
        shared(false, true).and_then(|objects| {
            let file = packed(&objects, MEMBERS, (0, true))?;
            same(&file, &[cut(4, None), (CUT.into(), None, None)], true)
        }),
    ]);
}

/// A page of 100 by 100 under `parent`, its content object `contents`.
fn sheet(parent: usize, contents: usize) -> Vec<u8> {
    format!(
        "<< /Type /Page /Parent {parent} 0 R /MediaBox [0 0 100 100] /Resources << >> /Contents {contents} 0 R >>"
    )
    .into_bytes()
}

/// Page 3 under nodes 7 and 8, whose `Kids` 5 list another page many times before node 8 and it, in an object stream.
///
/// Node 6 above lists a kid that is no dictionary first. The other page blackens its left half; the root lists page 3,
/// node 6 and a blackened page twice, each `Count` 1.
///
/// # Errors
///
/// As [`packed`].
fn skipping() -> Made<Vec<u8>> {
    let objects = [
        CATALOG.into(),
        node("", &references([3, 6, 12, 12]).collect::<String>(), 4),
        sheet(8, 4),
        content(FILL, true)?,
        format!("[{}8 0 R 3 0 R]", reference(10).repeat(KIDS)).into_bytes(),
        node("/Parent 2 0 R ", &references([9, 7]).collect::<String>(), 1),
        under(6),
        under(7),
        b"7".to_vec(),
        sheet(7, 11),
        content(HALF, false)?,
        sheet(2, 13),
        content(FILL, false)?,
    ];
    packed(&objects, MEMBERS, (0, false))
}

/// Page 4 listed twice, at 1 and 3, its content 6 cut.
///
/// # Errors
///
/// As [`content`].
fn twice() -> Made<Vec<u8>> {
    Ok(written(&[
        CATALOG.into(),
        node("", "3 0 R 4 0 R 3 0 R 4 0 R", 4),
        sheet(2, 5),
        sheet(2, 6),
        content(FILL, false)?,
        content(FILL, true)?,
    ]))
}

/// A page tree node under `parent` with the `Kids` 5 and a `Count` of 1.
fn under(parent: usize) -> Vec<u8> {
    format!("<< /Type /Pages /Parent {parent} 0 R /Kids 5 0 R /Count 1 >>").into_bytes()
}

/// A warning carries the page it is on, by position, where a page listed twice has its first, also after a page is
/// inserted before (ISO 32000-2:2020, 7.7.3.2).
///
/// # Panics
///
/// If an operation fails or a warning has another page.
#[test]
fn warning_keeps_its_page() {
    let found = cases().map_err(|error| error.to_string());
    for case in found.iter().flatten() {
        for operation in OPERATIONS {
            let expected = case
                .warned
                .iter()
                .map(|&(object, page)| cut(object, page))
                .collect::<Vec<_>>();
            assert_eq!(
                case.read(operation).map_err(|error| error.to_string()),
                Ok(expected),
                "{}: {operation:?}",
                case.name
            );
        }
    }
    assert_eq!(found.err(), None);
}

/// A root of `pages` pages from object 3 on, each with its own content, cut if `cut`; and the cut contents, in page
/// order.
///
/// # Errors
///
/// As [`content`].
fn wide(pages: usize, cut: bool) -> Made<Objects> {
    let first = pages.saturating_add(3);
    let mut objects = vec![
        CATALOG.into(),
        node("", &references(3..first).collect::<String>(), pages),
    ];
    objects.extend((first..).take(pages).map(|contents| sheet(2, contents)));
    finish(objects, (first, pages), cut)
}

/// Fails unless each operation of each file took under [`TENTH`].
///
/// # Panics
///
/// If one failed or took more.
fn within(files: &[Made<Costs>]) {
    assert!(
        files.iter().all(|costs| costs
            .as_ref()
            .is_ok_and(|all| all.iter().all(|&(_, work)| work < TENTH))),
        "{files:?}, each under {TENTH}"
    );
}

/// The PDF 1.7 file of `objects`.
fn written(objects: &[Vec<u8>]) -> Vec<u8> {
    pdf::file("1.7", " \n", objects)
}
