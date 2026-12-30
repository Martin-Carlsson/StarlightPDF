//! Whether a document has changes, a page's object, and an annotation's as edited.

extern crate alloc;

#[path = "support/pdf.rs"]
pub mod pdf;

use alloc::sync::Arc;
use core::error::Error;
use core::iter;
use core::ops::Range;
use std::path::PathBuf;

use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind, SetAnnotationInfoOptions};
use starlightpdf::arrange::InsertPagesOptions;
use starlightpdf::arrange::{InsertBlankPageOptions, SplitBy, SplitOptions};
use starlightpdf::document::{CreateOptions, Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::input::{BytesSourceOptions, FileSourceOptions, Source};
use starlightpdf::metadata::SetInfoDictionaryOptions;
use starlightpdf::objects::{ObjectId, ObjectOptions, StreamDataOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::page::{Boundary, BoundaryOptions, RotateByOptions};
use starlightpdf::{ErrorCode, PdfError};

/// Pages 4, 5 and 6, the first two under node 3, whose `Count` is 1.
const COUNT_UNDER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../tests/corpus/pages/count-inner-under.pdf"
);

/// The edits between lookups, each at a page so many hundredths into the file's.
const EDITS: [(Edit, u32); 9] = [
    (Edit::Rotate, 50),
    (Edit::Highlight, 60),
    (Edit::Blank, 75),
    (Edit::Rotate, 75),
    (Edit::Pages, 40),
    (Edit::Highlight, 40),
    (Edit::Rotate, 90),
    (Edit::Blank, 1),
    (Edit::Rotate, 1),
];

/// Two pages: objects 3 and 4, generation 0.
const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../tests/corpus/redact/annotations.pdf"
);

/// A line, object 5, and a link with `Border [0 0 2]`, object 6.
const FOREIGN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../tests/corpus/annotate/foreign.pdf"
);

/// Kids of the root whose pages are looked up between inserts, each a node of `PAGES` pages.
const KIDS: u32 = 100;

/// Six pages under nodes nested unevenly: objects 3, 5, 7, 8, 9 and 10 in page order.
const NESTED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../tests/corpus/pages/nested-tree.pdf"
);

/// Pages of each of the `KIDS` nodes.
const PAGES: u32 = 5;

/// Quadrilaterals of [`squiggly_appearance_is_bounded`]: each gets one of the 4,096 teeth a
/// squiggly appearance draws at most.
const QUADS: usize = 4_096;

/// The xorshift seed of the lookup orders.
const SEED: u32 = 0x2545_F491;

/// The trees edited between lookups.
const SHAPES: [Shape; 7] = [
    Shape::new("root", [0, 300, 0, 0]),
    Shape::new("one node", [1, 300, 0, 0]),
    Shape::new("3 nodes", [3, 600, 0, 0]),
    Shape::new("20 nodes", [20, 1_000, 0, 0]),
    Shape::new("free numbers as kids", [1, 300, 0, 3]),
    Shape::new("50-page nodes, Count too large", [4, 200, 1, 0]),
    Shape::new("150-page nodes, Count too large", [2, 300, 1, 0]),
];

/// An edit between lookups.
#[derive(Clone, Copy, Debug)]
enum Edit {
    /// Inserts a blank page 5,000 wide before the page.
    Blank,
    /// Highlights a part of the page.
    Highlight,
    /// Inserts another document's three pages before the page.
    Pages,
    /// Rotates the page by 90 degrees.
    Rotate,
}

/// How an edit ended, and each page after it.
type Replayed = (Result<(), ErrorCode>, Vec<Seen>);

/// A page's id, `MediaBox` width and rotation, or why it cannot be had.
type Seen = Result<(ObjectId, f64, u16), ErrorCode>;

/// A page tree.
struct Shape {
    /// What the first node's `Count` is over its pages.
    excess: u32,
    /// Numbers after the last object's that the first node's `Kids` name halfway.
    free: u32,
    /// What it is called.
    name: &'static str,
    /// Nodes below the root; 0 if the root holds the pages.
    nodes: u32,
    /// Pages, held evenly.
    pages: u32,
}

impl Shape {
    /// Indices to look up: past the last page too, however many of the free numbers become pages.
    const fn looked_up(&self) -> u32 {
        self.pages.saturating_add(16)
    }

    /// The tree `name` of `nodes`, `pages`, `excess` and `free`.
    const fn new(name: &'static str, [nodes, pages, excess, free]: [u32; 4]) -> Self {
        Self {
            excess,
            free,
            name,
            nodes,
            pages,
        }
    }

    /// It opened from a new file, page `n` from 0 `width + n` wide.
    ///
    /// # Errors
    ///
    /// If opening fails.
    fn open(&self, width: u32) -> Result<Document, Box<dyn Error>> {
        let first = self.nodes.saturating_add(3);
        let end = first.saturating_add(self.pages);
        let holders = self.nodes.max(1);
        let each = self.pages.checked_div(holders).ok_or("no node")?;
        let mut objects = vec![String::from("<< /Type /Catalog /Pages 2 0 R >>")];
        if self.nodes > 0 {
            objects.push(format!(
                "<< /Type /Pages /Kids [{}] /Count {} >>",
                references(3..first),
                self.pages
            ));
        }
        let mut pages = Vec::new();
        for holder in 0..holders {
            let start = first.saturating_add(each.saturating_mul(holder));
            let middle = start.saturating_add(each >> 1_u32);
            let (excess, free) = if holder == 0 {
                (self.excess, self.free)
            } else {
                (0, 0)
            };
            objects.push(format!(
                "<< /Type /Pages {}/Kids [{} {} {}] /Count {} >>",
                if self.nodes > 0 { "/Parent 2 0 R " } else { "" },
                references(start..middle),
                references(end..end.saturating_add(free)),
                references(middle..start.saturating_add(each)),
                each.saturating_add(excess)
            ));
            let parent = objects.len();
            for page in start..start.saturating_add(each) {
                pages.push(format!(
                    "<< /Type /Page /Parent {parent} 0 R /MediaBox [0 0 {} 700] >>",
                    width.saturating_add(page.saturating_sub(first))
                ));
            }
        }
        objects.extend(pages);
        let mut bytes = BytesSourceOptions::default();
        bytes.bytes = Arc::new(pdf::file("1.7", " \n", &objects));
        Ok(Document::open(
            &Source::from_bytes(&bytes)?,
            None,
            &OpenOptions::default(),
        )?)
    }
}

/// The deviations `document` recorded.
///
/// # Errors
///
/// The error of the first call that fails.
fn deviations(document: &Document) -> Result<usize, PdfError> {
    let warnings = document.warnings()?;
    let mut count = 0_usize;
    while warnings.next()?.is_some() {
        count = count.saturating_add(1);
    }
    Ok(count)
}

/// Makes `edit` at page `index` of `document`, any pages inserted `other`'s.
///
/// # Errors
///
/// The code of the first call that fails.
fn edited(document: &Document, other: &Document, edit: Edit, index: u32) -> Result<(), ErrorCode> {
    let mut at = PageOptions::default();
    at.index = index;
    let done = match edit {
        Edit::Blank => {
            let mut options = InsertBlankPageOptions::default();
            options.index = Some(index);
            options.width = Some(5_000.0_f64);
            document.insert_blank_page(&options).map(drop)
        }
        Edit::Highlight => {
            let mut options = AddAnnotationOptions::default();
            options.kind = AnnotationKind::Highlight;
            options.width = 50.0_f64;
            options.height = 20.0_f64;
            document
                .page(&at)
                .and_then(|page| page.add_annotation(None, &options))
                .map(drop)
        }
        Edit::Pages => {
            let mut options = InsertPagesOptions::default();
            options.index = Some(index);
            document.insert_pages(other, &options)
        }
        Edit::Rotate => {
            let mut options = RotateByOptions::default();
            options.degrees = 90_i32;
            document.page(&at).and_then(|page| page.rotate_by(&options))
        }
    };
    done.map_err(|error| error.code())
}

/// Once an insert has failed, lookups are still a fresh open's, and those `Kids` give.
///
/// Node 3's `Count` is too large, and the insert walks on from page 2, past that node, to object 9,
/// whose `Kids` is no array (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If opening fails, the insert does not, or an edit or a page differs.
fn failed_insert_between_edits(other: &Document) -> Result<(), Box<dyn Error>> {
    let page = |parent: u32, width: u32| {
        format!("<< /Type /Page /Parent {parent} 0 R /MediaBox [0 0 {width} 700] >>")
    };
    let objects = [
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        String::from("<< /Type /Pages /Kids [3 0 R 6 0 R 7 0 R 8 0 R 9 0 R] /Count 6 >>"),
        String::from("<< /Type /Pages /Parent 2 0 R /Kids [4 0 R 5 0 R] /Count 3 >>"),
        page(3, 100),
        page(3, 101),
        page(2, 102),
        page(2, 103),
        page(2, 104),
        String::from("<< /Type /Page /Parent 2 0 R /Kids null >>"),
    ];
    let mut bytes = BytesSourceOptions::default();
    bytes.bytes = Arc::new(pdf::file("1.7", " \n", &objects));
    let source = Source::from_bytes(&bytes)?;
    for (edit, rotation) in [(Edit::Rotate, 90), (Edit::Highlight, 0)] {
        let after = || -> Result<_, Box<dyn Error>> {
            let document = Document::open(&source, None, &OpenOptions::default())?;
            // Finds the wrong `Count`.
            drop(in_order(&document, 6));
            let done = [(edit, 2), (Edit::Blank, 5)]
                .map(|(made, index)| edited(&document, other, made, index));
            if done != [Ok(()), Err(ErrorCode::Malformed)] {
                return Err(format!("{edit:?}, then an insert: {done:?}").into());
            }
            Ok(document)
        };
        let expected: Vec<_> = [
            (4, 100.0_f64),
            (5, 101.0_f64),
            (6, 102.0_f64),
            (7, 103.0_f64),
            (8, 104.0_f64),
        ]
        .into_iter()
        .map(|(number, width)| {
            let mut id = ObjectId::default();
            id.number = number;
            Ok((id, width, if number == 6 { rotation } else { 0 }))
        })
        .collect();
        let found = seen(&after()?, 4);
        let pages = in_order(&after()?, 5);
        if pages != expected || pages.last() != Some(&found) {
            return Err(format!(
                "{edit:?}, page 4: {found:?}, in order: {pages:?}, not {expected:?}"
            )
            .into());
        }
    }
    Ok(())
}

/// A document opened has no changes until edited; one created or split off has.
///
/// # Errors
///
/// If a call fails or a document's changes are not as expected.
#[test]
fn has_changes_once_edited_created_or_split() -> Result<(), Box<dyn Error>> {
    let document = open()?;
    let before = document.has_changes()?;
    let mut split = SplitOptions::default();
    split.allow_loss = true;
    split.by = SplitBy::Pages;
    split.count = 1;
    let part = document.split(&split)?.next()?.ok_or("no part")?;
    let mut info = SetInfoDictionaryOptions::default();
    info.title = Some(String::from("T"));
    document.set_info_dictionary(&info)?;
    let created = Document::create(None, &CreateOptions::default())?;
    let found = [
        before,
        document.has_changes()?,
        part.has_changes()?,
        created.has_changes()?,
    ];
    if found == [false, true, true, true] {
        Ok(())
    } else {
        Err(format!("{found:?}").into())
    }
}

/// The first `count` pages of `document`, looked up in order.
fn in_order(document: &Document, count: u32) -> Vec<Seen> {
    (0..count).map(|index| seen(document, index)).collect()
}

/// A link's colour, set or taken away, keeps the border its file gives (ISO 32000-2:2020, 12.5.2).
///
/// # Errors
///
/// If a call fails or the link's border changes.
#[test]
fn link_colour_keeps_its_border() -> Result<(), Box<dyn Error>> {
    let document = open_at(FOREIGN)?;
    let annotations = document.page(&PageOptions::default())?.annotations()?;
    drop(annotations.next()?);
    let link = annotations.next()?.ok_or("no link")?;
    let mut object = ObjectOptions::default();
    object.id.number = 6;
    for colour in ["#ff0000", ""] {
        let mut options = SetAnnotationInfoOptions::default();
        options.color = Some(String::from(colour));
        link.set_info(&options)?;
        let text = document.object(&object)?;
        if !text.contains("/Border [0 0 2]") {
            return Err(format!("{colour}: {text}").into());
        }
    }
    Ok(())
}

/// Once an insert before page 1 has given node 3 the pages under its `Kids`, lookups find every
/// `Count` right: they record no deviation (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or the pages or deviations are not as expected.
#[test]
fn lookups_after_a_repairing_insert() -> Result<(), Box<dyn Error>> {
    let document = open_at(COUNT_UNDER)?;
    let _: u32 = document.page_count()?;
    let mut insert = InsertBlankPageOptions::default();
    insert.index = Some(1);
    let added = document.insert_blank_page(&insert)?.id()?.number;
    let before = deviations(&document)?;
    let order = numbers(&document, &[3, 0, 2, 1])?;
    let after = deviations(&document)?;
    if order == [6, 4, 5, added] && after == before {
        Ok(())
    } else {
        Err(format!("{order:?} {before} {after}").into())
    }
}

/// Every page looked up between edits, in order or at random, is the one in-order lookups give on
/// a fresh open after the same edits (ISO 32000-2:2020, 7.7.3.2).
///
/// Those are in turn the pages that `Kids` and the edits put there, but where `Kids` names free
/// numbers, which objects added take. Random lookups under a `Count` too large follow in-order
/// ones that find it.
///
/// # Errors
///
/// If opening fails, or an edit or a page differs.
#[test]
fn lookups_between_edits_give_fresh_in_order_pages() -> Result<(), Box<dyn Error>> {
    let other = Shape::new("other", [0, 3, 0, 0]).open(6_000)?;
    for shape in SHAPES {
        let edits =
            EDITS.map(|(edit, part)| (edit, shape.pages.saturating_mul(part).div_ceil(100)));
        let mut expected = Vec::new();
        for count in 0..=edits.len() {
            let made = edits.get(..count).ok_or("no edits")?;
            let (last, pages) = replayed(&shape, &other, made)?;
            let known = planned(&shape, made)?;
            let found: Vec<_> = pages
                .iter()
                .map_while(|page| page.ok().map(|(_, width, rotation)| (width, rotation)))
                .collect();
            if shape.free == 0 && (last, &found) != (Ok(()), &known) {
                return Err(format!(
                    "{}, {count} edits, in order: {last:?} {found:?}, not {known:?}",
                    shape.name
                )
                .into());
            }
            expected.push((last, pages));
        }
        // One past the first node's pages, where its `Count` is too large.
        let finding = if shape.excess > 0 {
            shape
                .pages
                .checked_div(shape.nodes)
                .ok_or("no node")?
                .saturating_add(1)
        } else {
            0
        };
        let indices: Vec<u32> = (0..shape.looked_up()).collect();
        let random = shuffled(indices.clone())?;
        for (name, mut order, before) in [("in order", indices, 0), ("random", random, finding)] {
            let half = order.len() >> 1_u32;
            let document = shape.open(100)?;
            drop(in_order(&document, before));
            for (count, &(last, ref pages)) in expected.iter().enumerate() {
                if let Some(&(edit, index)) = count.checked_sub(1).and_then(|at| edits.get(at)) {
                    let done = edited(&document, &other, edit, index);
                    if done != last {
                        return Err(format!(
                            "{}, {count} edits, {name}: {done:?}, not {last:?}",
                            shape.name
                        )
                        .into());
                    }
                }
                // Each edit falls halfway through the order.
                let part = if count == 0 { half } else { order.len() };
                for &index in order.iter().take(part) {
                    let found = seen(&document, index);
                    let wanted = pages.get(usize::try_from(index)?).ok_or("no page")?;
                    if found != *wanted {
                        return Err(format!(
                            "{}, {count} edits, {name}, page {index}: {found:?}, not {wanted:?}",
                            shape.name
                        )
                        .into());
                    }
                }
                if count == 0 {
                    order.rotate_left(half);
                }
            }
        }
    }
    failed_insert_between_edits(&other)?;
    rebuilt_between_edits(&other)
}

/// The object numbers of the pages at `indices` of `document`.
///
/// # Errors
///
/// The error of the first call that fails.
fn numbers(document: &Document, indices: &[u32]) -> Result<Vec<u32>, PdfError> {
    indices
        .iter()
        .map(|&index| {
            let mut page = PageOptions::default();
            page.index = index;
            Ok(document.page(&page)?.id()?.number)
        })
        .collect()
}

/// `FILE`, opened.
///
/// # Errors
///
/// The error of the first call that fails.
fn open() -> Result<Document, Box<dyn Error>> {
    open_at(FILE)
}

/// The file at `path`, opened.
///
/// # Errors
///
/// The error of the first call that fails.
fn open_at(path: &str) -> Result<Document, Box<dyn Error>> {
    let mut source = FileSourceOptions::default();
    source.file = PathBuf::from(path);
    Ok(Document::open(
        &Source::from_file(&source)?,
        None,
        &OpenOptions::default(),
    )?)
}

/// A page's id is its object, which the object layer reads (ISO 32000-2:2020, 7.7.3.3).
///
/// # Errors
///
/// If a call fails or the page's id or object differs.
#[test]
fn page_id_is_its_object() -> Result<(), Box<dyn Error>> {
    let document = open()?;
    let mut page = PageOptions::default();
    page.index = 1;
    let id = document.page(&page)?.id()?;
    let mut expected = ObjectId::default();
    expected.number = 4;
    let mut object = ObjectOptions::default();
    object.id = id;
    let text = document.object(&object)?;
    if id == expected && text.starts_with("<< /Type /Page ") {
        Ok(())
    } else {
        Err(format!("{id:?}: {text}").into())
    }
}

/// A page inserted before page 1 under a node whose `Count` is too small goes where its `Kids`
/// put page 1.
///
/// Each node above it gets the pages under its `Kids`, which strict reading takes once saved
/// (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails, the page order differs or the saved file does not count 4 pages strictly.
#[test]
fn page_inserted_under_a_wrong_count() -> Result<(), Box<dyn Error>> {
    let document = open_at(COUNT_UNDER)?;
    let mut insert = InsertBlankPageOptions::default();
    insert.index = Some(1);
    let added = document.insert_blank_page(&insert)?.id()?.number;
    let order = numbers(&document, &[0, 1, 2, 3])?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(document.save(&sink, None, &SaveOptions::default())?);
    let mut bytes = BytesSourceOptions::default();
    bytes.bytes = Arc::new(sink.take_bytes()?);
    let mut strict = OpenOptions::default();
    strict.strict = true;
    let saved = Document::open(&Source::from_bytes(&bytes)?, None, &strict)?.page_count();
    if order == [4, added, 5, 6] && saved.as_ref().ok() == Some(&4) {
        Ok(())
    } else {
        Err(format!("{order:?} {saved:?}").into())
    }
}

/// After an edit, pages looked up in any order are those of the page tree, and a page inserted
/// moves those after it (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or a page order or the code past the last page differs.
#[test]
fn pages_after_edits_in_any_order() -> Result<(), Box<dyn Error>> {
    let document = open_at(NESTED)?;
    let mut info = SetInfoDictionaryOptions::default();
    info.title = Some(String::from("T"));
    document.set_info_dictionary(&info)?;
    let orders: [&[u32]; 3] = [
        &[0, 1, 2, 3, 4, 5],
        &[5, 4, 3, 2, 1, 0],
        &[3, 1, 4, 0, 5, 2],
    ];
    let mut found = Vec::new();
    for order in orders {
        found.push(numbers(&document, order)?);
    }
    let mut past = PageOptions::default();
    past.index = 6;
    let beyond = document.page(&past).err().map(|error| error.code());
    let mut insert = InsertBlankPageOptions::default();
    insert.index = Some(2);
    let added = document.insert_blank_page(&insert)?.id()?.number;
    let after = numbers(&document, &[6, 0, 1, 2, 3, 4, 5])?;
    let expected = [
        vec![3, 5, 7, 8, 9, 10],
        vec![10, 9, 8, 7, 5, 3],
        vec![8, 5, 9, 3, 10, 7],
    ];
    if found == expected
        && beyond == Some(ErrorCode::InvalidArgument)
        && after == [10, 3, 5, added, 7, 8, 9]
    {
        Ok(())
    } else {
        Err(format!("{found:?} {beyond:?} {after:?}").into())
    }
}

/// Once a page count has found node 3's `Count` too small, each page looked up in turn between
/// edits elsewhere is the next `Kids` reach (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or the page order differs.
#[test]
fn pages_by_kids_between_edits() -> Result<(), Box<dyn Error>> {
    let document = open_at(COUNT_UNDER)?;
    let _: u32 = document.page_count()?;
    let mut info = SetInfoDictionaryOptions::default();
    let mut order = Vec::new();
    for index in 0..3 {
        order.extend(numbers(&document, &[index])?);
        info.title = Some(index.to_string());
        document.set_info_dictionary(&info)?;
    }
    if order == [4, 5, 6] {
        Ok(())
    } else {
        Err(format!("{order:?}").into())
    }
}

/// The `MediaBox` widths and rotations of the pages of `shape` after `edits`.
///
/// # Errors
///
/// Never in practice: on an index out of range.
fn planned(shape: &Shape, edits: &[(Edit, u32)]) -> Result<Vec<(f64, u16)>, Box<dyn Error>> {
    let mut pages: Vec<(f64, u16)> = (0..shape.pages)
        .map(|page| (f64::from(page.saturating_add(100)), 0))
        .collect();
    for &(edit, index) in edits {
        let at = usize::try_from(index)?;
        match edit {
            Edit::Blank => pages.insert(at, (5_000.0_f64, 0)),
            Edit::Highlight => {}
            Edit::Pages => drop(pages.splice(
                at..at,
                [(6_000.0_f64, 0), (6_001.0_f64, 0), (6_002.0_f64, 0)],
            )),
            Edit::Rotate => pages.get_mut(at).ok_or("no page")?.1 = 90,
        }
    }
    Ok(pages)
}

/// Pages under `KIDS` nodes looked up in random order are those their `Kids` put there, before
/// and after an insert at the start, the middle and the end (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// If a call fails or a page differs.
#[test]
fn random_order_lookups_between_inserts_give_in_order_pages() -> Result<(), Box<dyn Error>> {
    let first = KIDS.saturating_add(3);
    let references = |numbers: Range<u32>| {
        numbers
            .map(|number| format!("{number} 0 R"))
            .collect::<Vec<String>>()
            .join(" ")
    };
    let mut objects = vec![
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} /MediaBox [0 0 612 792] >>",
            references(3..first),
            KIDS.saturating_mul(PAGES)
        ),
    ];
    let mut pages = Vec::new();
    for node in 3..first {
        let start = first.saturating_add(u32::try_from(pages.len())?);
        objects.push(format!(
            "<< /Type /Pages /Parent 2 0 R /Kids [{}] /Count {PAGES} >>",
            references(start..start.saturating_add(PAGES))
        ));
        pages.extend(iter::repeat_n(
            format!("<< /Type /Page /Parent {node} 0 R >>"),
            usize::try_from(PAGES)?,
        ));
    }
    let end = first.saturating_add(u32::try_from(pages.len())?);
    objects.extend(pages);
    let mut bytes = BytesSourceOptions::default();
    bytes.bytes = Arc::new(pdf::file("1.7", " \n", &objects));
    let document = Document::open(&Source::from_bytes(&bytes)?, None, &OpenOptions::default())?;
    let mut expected: Vec<u32> = (first..end).collect();
    let mut state = SEED;
    // At 0, 1 and 2 halves of the pages.
    for halves in 0..3 {
        let mut order: Vec<u32> = (0..u32::try_from(expected.len())?).collect();
        for last in (1..order.len()).rev() {
            state ^= state.wrapping_shl(13);
            state ^= state.wrapping_shr(17);
            state ^= state.wrapping_shl(5);
            let pick = usize::try_from(state)?
                .checked_rem(last.saturating_add(1))
                .ok_or("no pick")?;
            order.swap(last, pick);
        }
        let index = expected.len().saturating_mul(halves) >> 1_u32;
        for (part, indices) in order.chunks(order.len().div_ceil(2)).enumerate() {
            if part == 1 {
                let mut insert = InsertBlankPageOptions::default();
                insert.index = Some(u32::try_from(index)?);
                expected.insert(index, document.insert_blank_page(&insert)?.id()?.number);
            }
            let wanted = indices
                .iter()
                .map(|&at| expected.get(usize::try_from(at).ok()?).copied())
                .collect::<Option<Vec<u32>>>()
                .ok_or("no page")?;
            let found = numbers(&document, indices)?;
            if found != wanted {
                return Err(
                    format!("insert at {index}, part {part}: {found:?}, not {wanted:?}").into(),
                );
            }
        }
    }
    Ok(())
}

/// Lookups between edits are a fresh open's also where added objects take numbers a rebuilt table has.
///
/// Those are of a node and its page that a damaged table does not declare (ISO 32000-2:2020,
/// 7.5.4).
///
/// # Errors
///
/// If opening fails, or an edit or a page differs.
fn rebuilt_between_edits(other: &Document) -> Result<(), Box<dyn Error>> {
    let page = |parent: u32, width: u32| {
        format!("<< /Type /Page /Parent {parent} 0 R /MediaBox [0 0 {width} 700] >>")
    };
    let objects = [
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        String::from("<< /Type /Pages /Kids [3 0 R 6 0 R 4 0 R 5 0 R] /Count 5 >>"),
        page(2, 100),
        page(2, 103),
        // Then objects 6 to 8, which the table does not declare.
        [
            page(2, 104),
            String::from("6 0 obj\n<< /Type /Pages /Parent 2 0 R /Kids [7 0 R 8 0 R] /Count 2 >>"),
            format!("7 0 obj\n{}", page(6, 101)),
            format!("8 0 obj\n{}", page(6, 102)),
        ]
        .join("\nendobj\n"),
    ];
    let (file, offsets) = pdf::laid("1.7", " \n", &objects);
    let entry = |object: usize| {
        let offset = offsets.get(object).ok_or("no offset")?;
        Ok::<String, Box<dyn Error>>(format!("{offset:010} 00000 n"))
    };
    // Object 3's entry points at object 4.
    let damaged = String::from_utf8(file)?.replace(&entry(2)?, &entry(3)?);
    let mut bytes = BytesSourceOptions::default();
    bytes.bytes = Arc::new(damaged.into_bytes());
    let source = Source::from_bytes(&bytes)?;
    let document = Document::open(&source, None, &OpenOptions::default())?;
    let edits = [Edit::Rotate, Edit::Highlight];
    // At last every index, the page edited first: lookups go on from it.
    let orders: [&[u32]; 3] = [&[0], &[3], &[3, 4, 5, 6, 7, 0, 1, 2]];
    for (count, order) in orders.into_iter().enumerate() {
        let fresh = Document::open(&source, None, &OpenOptions::default())?;
        let mut last = Ok(());
        for &edit in edits.iter().take(count) {
            last = edited(&fresh, other, edit, 3);
        }
        if let Some(&edit) = count.checked_sub(1).and_then(|at| edits.get(at)) {
            let done = edited(&document, other, edit, 3);
            if done != last {
                return Err(format!("rebuilt, {count} edits: {done:?}, not {last:?}").into());
            }
        }
        let pages = in_order(&fresh, 8);
        for &index in order {
            let found = seen(&document, index);
            let wanted = pages.get(usize::try_from(index)?).ok_or("no page")?;
            if found != *wanted {
                return Err(format!(
                    "rebuilt, {count} edits, page {index}: {found:?}, not {wanted:?}"
                )
                .into());
            }
        }
    }
    Ok(())
}

/// The number after the first `key` in `text`, past spaces, `[` and `<<`.
fn referenced(text: &str, key: &str) -> Option<u32> {
    let after = text.split_once(key)?.1;
    let digits = after.trim_start_matches([' ', '\n', '[', '<']);
    let end = digits
        .find(|found: char| !found.is_ascii_digit())
        .unwrap_or(digits.len());
    digits.get(..end)?.parse().ok()
}

/// References to objects `numbers`.
fn references(numbers: Range<u32>) -> String {
    numbers
        .map(|number| format!("{number} 0 R"))
        .collect::<Vec<String>>()
        .join(" ")
}

/// `shape` opened afresh, then `edits`: how the last ended, and the pages in order.
///
/// Under a `Count` too large, lookups in order from the first reach each page edited.
///
/// # Errors
///
/// If opening fails.
fn replayed(
    shape: &Shape,
    other: &Document,
    edits: &[(Edit, u32)],
) -> Result<Replayed, Box<dyn Error>> {
    let fresh = shape.open(100)?;
    if shape.excess == 0 {
        let _: u32 = fresh.page_count()?;
    }
    let mut last = Ok(());
    for &(edit, index) in edits {
        if shape.excess > 0 {
            drop(in_order(&fresh, index));
        }
        last = edited(&fresh, other, edit, index);
    }
    Ok((last, in_order(&fresh, shape.looked_up())))
}

/// The page at `index` of `document`.
///
/// # Errors
///
/// The code of the first call that fails.
fn seen(document: &Document, index: u32) -> Seen {
    let mut at = PageOptions::default();
    at.index = index;
    let mut media = BoundaryOptions::default();
    media.kind = Boundary::Media;
    document
        .page(&at)
        .and_then(|page| Ok((page.id()?, page.boundary(&media)?.width, page.rotation()?)))
        .map_err(|error| error.code())
}

/// `order` shuffled by Fisher-Yates, driven by xorshift (G. Marsaglia, 2003) from [`SEED`].
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn shuffled(mut order: Vec<u32>) -> Result<Vec<u32>, Box<dyn Error>> {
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

/// A squiggly's redrawn appearance is bounded in size by the teeth it draws at most, however many
/// quadrilaterals it has (ISO 32000-2:2020, 12.5.6.10).
///
/// Each of [`QUADS`] quadrilaterals 64 by 1 gets one tooth, four points: 16,384 points at most 64
/// bytes each ("x y l", two numbers of 3 digits, a point and 12 decimals), 1 MiB. Its 256 teeth
/// each, 514 points, would take at least 6 bytes a point, over 12 MB.
///
/// # Errors
///
/// If a call fails or the appearance passes 1 MiB.
#[test]
fn squiggly_appearance_is_bounded() -> Result<(), Box<dyn Error>> {
    let document = Document::create(None, &CreateOptions::default())?;
    let page = document.insert_blank_page(&InsertBlankPageOptions::default())?;
    let mut add = AddAnnotationOptions::default();
    add.kind = AnnotationKind::Squiggly;
    let quad: [f64; 8] = [10.0, 100.0, 74.0, 100.0, 10.0, 101.0, 74.0, 101.0];
    add.quads = iter::repeat_n(quad, QUADS).flatten().collect();
    let squiggly = page.add_annotation(None, &add)?;
    let mut colour = SetAnnotationInfoOptions::default();
    colour.color = Some(String::from("#00ff00"));
    squiggly.set_info(&colour)?;
    let mut object = ObjectOptions::default();
    object.id = page.id()?;
    object.id.number = referenced(&document.object(&object)?, "/Annots").ok_or("no Annots")?;
    let annotation = document.object(&object)?;
    let mut stream = StreamDataOptions::default();
    stream.id.number = referenced(&annotation, "/N").ok_or("no appearance")?;
    stream.decode = true;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    document.stream_data(&sink, &stream)?;
    let bytes = sink.take_bytes()?.len();
    if bytes <= 1 << 20 {
        Ok(())
    } else {
        Err(format!("{bytes} bytes: {annotation}").into())
    }
}
