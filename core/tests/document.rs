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
use starlightpdf::arrange::{InsertBlankPageOptions, SplitBy, SplitOptions};
use starlightpdf::document::{CreateOptions, Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::input::{BytesSourceOptions, FileSourceOptions, Source};
use starlightpdf::metadata::SetInfoDictionaryOptions;
use starlightpdf::objects::{ObjectId, ObjectOptions, StreamDataOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::{ErrorCode, PdfError};

/// Pages 4, 5 and 6, the first two under node 3, whose `Count` is 1.
const COUNT_UNDER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../tests/corpus/pages/count-inner-under.pdf"
);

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

/// The number after the first `key` in `text`, past spaces, `[` and `<<`.
fn referenced(text: &str, key: &str) -> Option<u32> {
    let after = text.split_once(key)?.1;
    let digits = after.trim_start_matches([' ', '\n', '[', '<']);
    let end = digits
        .find(|found: char| !found.is_ascii_digit())
        .unwrap_or(digits.len());
    digits.get(..end)?.parse().ok()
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
