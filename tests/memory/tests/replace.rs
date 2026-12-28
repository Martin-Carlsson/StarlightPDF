//! Work of replacing text.

extern crate alloc;

use alloc::sync::Arc;
use core::ops::Range;
use std::fs;

use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, OpenOptions, PageOptions, SaveOptions, SaveReport};
use starlightpdf::edit::ReplaceTextOptions;
use starlightpdf::extract::{BlocksOptions, SearchOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::objects::ObjectOptions;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf_memory::pdf::{file, stream};
use starlightpdf_memory::{Made, allocated, peak};

/// Highlights shared by the pages of [`sharing`].
const ANNOTATIONS: usize = 1000;

/// Regular expressions costly to match, each with its `whole_words`.
///
/// The first compiles to about 830 KiB and never matches; the second is alive to the end of the text from every word
/// start, so that each restart at a word scans the rest.
const COSTLY: [(&str, bool); 2] = [(".{2000}Z", false), ("(?:A| )+.{200}Z|A", true)];

/// A 200 by 200 page of [`WORDS`] lines of [`WORDS`] A, each line a word.
const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../corpus/blocks/many.pdf");

/// A highlight of `brown fox` on a page of [`sharing`].
const HIGHLIGHT: &str = "<< /Type /Annot /Subtype /Highlight /Rect [82 697 146.8 709] \
    /QuadPoints [82 709 146.8 709 82 697 146.8 697] >>";

/// Bytes no allocation passes: 256 MB.
const LARGEST: u64 = 256_000_000;

/// Work units of one work limit: about 3.4 s at 5 ns a unit.
const LIMIT: u64 = 0x2800_0000;

/// Characters of the line of [`a_line_replaced_reads_back`].
const LINE: usize = 4096;

/// Bytes a replacement may hold past its work limit: 4 KiB a character of [`FILE`].
const SPARE: u64 = 1 << 24;

/// Lines of [`FILE`], and characters of each.
const WORDS: u64 = 64;

/// How a replacement ended.
struct Replaced {
    /// How many matches it replaced, or the code it failed with.
    count: Result<u64, ErrorCode>,
    /// The most bytes it held.
    held: u64,
    /// The work units it charged.
    work: u64,
}

/// A replacement that fails on its last page, after pages sharing its annotations were edited, changes nothing.
///
/// The limit is what the first two pages take together, so that each fits; the last has [`ANNOTATIONS`] of its own.
///
/// # Errors
///
/// If the first two pages fail, or the replacement ends otherwise or changes a page or object.
#[test]
fn a_failed_replace_of_pages_that_share_annotations_changes_nothing() -> Made<()> {
    let shared = references(5..15);
    let own = references(15..ANNOTATIONS.saturating_add(15));
    let listed = [
        format!("[{shared}]"),
        format!("[{shared}]"),
        format!("[{shared} {own}]"),
    ];
    let highlights = vec![String::from(HIGHLIGHT); ANNOTATIONS.saturating_add(10)];
    let bytes = sharing(&listed, &highlights);
    let options = replacing("quick", "very quick");
    let mut first = options.clone();
    first.pages = Some(vec![0, 1]);
    let limit = replaced(&bytes, None, &first)?.work;
    let fitting = replaced(&bytes, Some(limit), &first)?.count;
    if fitting != Ok(2) {
        return Err(format!("{fitting:?} on the first pages at {limit} units").into());
    }
    let objects = highlights
        .len()
        .saturating_add(listed.len())
        .saturating_add(4);
    let document = opened(&bytes, Some(limit), false)?;
    let read = || -> Made<Vec<String>> {
        let mut found = Vec::new();
        for index in 0..document.page_count()? {
            let mut page = PageOptions::default();
            page.index = index;
            let blocks = document.page(&page)?.blocks(&BlocksOptions::default())?;
            while let Some(block) = blocks.next()? {
                found.push(block.text);
            }
        }
        if found != ["The quick brown fox"; 3] {
            return Err(format!("{found:?} shown").into());
        }
        for number in 1..=u32::try_from(objects)? {
            let mut object = ObjectOptions::default();
            object.id.number = number;
            found.push(document.object(&object)?);
        }
        Ok(found)
    };
    let before = read()?;
    let count = document
        .replace_text(None, &options)
        .map_err(|error| error.code());
    if count != Err(ErrorCode::LimitExceeded) {
        return Err(format!("{count:?} at {limit} units").into());
    }
    if read()? != before || document.has_changes()? {
        return Err("the document changed".into());
    }
    Ok(())
}

/// A replacement by groups past the work limit fails before what it makes is held: 250,000 times the text of [`FILE`],
/// about 1 GB.
///
/// # Errors
///
/// If it ends otherwise or holds more than [`LARGEST`].
#[test]
fn a_large_expansion_fails_before_it_is_held() -> Made<()> {
    let mut options = replacing("(?s).+", &"$0".repeat(250_000));
    options.regex = true;
    let done = replaced(&fs::read(FILE)?, None, &options)?;
    if done.count != Err(ErrorCode::LimitExceeded) || done.held > LARGEST {
        return Err(format!("{:?}, {} bytes held", done.count, done.held).into());
    }
    Ok(())
}

/// Pages that share an `Annots` array allocate nothing for the size of the first page's dictionary.
///
/// 48 pages more allocate as much whether or not the first holds an array of [`LINE`] times 16 integers: one copy of it
/// takes at least 8 bytes an integer.
///
/// # Errors
///
/// If a replacement fails or the difference is a copy.
#[test]
fn a_large_first_page_costs_later_pages_nothing() -> Made<()> {
    let integers = LINE.saturating_mul(16);
    let mut growths = Vec::new();
    for count in [0, integers] {
        let mut taken = Vec::new();
        for pages in [2, 50] {
            let mut listed = vec![String::from("5 0 R"); pages];
            if let Some(first) = listed.first_mut() {
                *first = format!("5 0 R /Own [{}]", "0 ".repeat(count));
            }
            let document = opened(&sharing(&listed, &[format!("[{HIGHLIGHT}]")]), None, false)?;
            let options = replacing("quick", "very quick");
            let (result, bytes) = allocated(|| document.replace_text(None, &options));
            if result? != u64::try_from(pages)? {
                return Err(format!("not replaced on each of {pages} pages").into());
            }
            taken.push(bytes);
        }
        let [few, many] = *taken.as_slice() else {
            return Err("not measured twice".into());
        };
        growths.push(many.saturating_sub(few));
    }
    let [small, large] = *growths.as_slice() else {
        return Err("not measured twice".into());
    };
    if large.saturating_sub(small) >= integers.saturating_mul(8) {
        return Err(format!("{large} bytes for 48 pages, {small} after a small one").into());
    }
    Ok(())
}

/// A line reads back strictly, whatever it is replaced with, or the replacement fails `LimitExceeded`: a reader takes
/// at most 1 MiB of an operator's operands.
///
/// Its [`LINE`] characters become 400 KiB, then past half of that limit to past all of it, wherever its string begins.
///
/// # Errors
///
/// If a replacement ends otherwise or does not read back.
#[test]
fn a_line_replaced_reads_back() -> Made<()> {
    for before in [0, 200, 400] {
        let bytes = shown(&format!(
            "{}BT /F 1 Tf 10 100 Td ({}) Tj ET",
            " ".repeat(before),
            "A".repeat(LINE)
        ));
        for copies in [100, 150, 200, 250, 300] {
            let document = opened(&bytes, None, false)?;
            let result = document.replace_text(None, &replacing("A", &"x".repeat(copies)));
            let count = result.map_err(|error| error.code());
            if count == Err(ErrorCode::LimitExceeded) && copies > 100 {
                continue;
            }
            let sink = Sink::in_memory(&MemorySinkOptions::default())?;
            let _report: SaveReport = document.save(&sink, None, &SaveOptions::default())?;
            let read = || {
                let saved = opened(&sink.take_bytes()?, None, true)?;
                let blocks = saved
                    .page(&PageOptions::default())?
                    .blocks(&BlocksOptions::default())?;
                Made::Ok(blocks.next()?.map(|block| block.text.len()))
            };
            let length = read().map_err(|error| error.to_string());
            if count != Ok(u64::try_from(LINE)?)
                || copies > 256
                || length != Ok(Some(LINE.saturating_mul(copies)))
            {
                return Err(
                    format!("{copies} after {before}: {count:?}, {length:?} read back").into(),
                );
            }
        }
    }
    Ok(())
}

/// A page whose search passes the search's work limit fails a replacement with the same code.
///
/// # Errors
///
/// If the search succeeds or a replacement ends otherwise.
#[test]
fn a_page_too_costly_to_search_is_not_replaced() -> Made<()> {
    let line = format!("({}) Tj T*", "A".repeat(100));
    let lines = vec![line; 140].join(" ");
    let bytes = shown(&format!("BT /F 2 Tf 3 TL 10 1580 Td {lines} ET"));
    let options = replacing("A", "B");
    let mut asked = SearchOptions::default();
    asked.query.clone_from(&options.query);
    let hits = opened(&bytes, None, false)?.search(&asked)?;
    let found = hits.next().map_err(|error| error.code());
    let count = replaced(&bytes, None, &options)?.count;
    if found.is_ok() || count.err() != found.clone().err() {
        return Err(format!("{found:?} searched, {count:?} replaced").into());
    }
    Ok(())
}

/// A reference of another generation than its object's is null (ISO 32000-2:2020, 7.3.10): a page that lists one has no
/// highlight, and one that lists the object keeps its own on its text.
///
/// # Errors
///
/// If a replacement fails, or a page has another count of highlights or one that did not move.
#[test]
fn a_reference_of_another_generation_shares_no_annotations() -> Made<()> {
    let array = format!("[{HIGHLIGHT}]");
    for (listed, object, counts) in [
        (["5 0 R", "5 1 R"], array.as_str(), [1, 0]),
        (["[5 1 R]", "[5 0 R]"], HIGHLIGHT, [0, 1]),
    ] {
        let bytes = sharing(&listed.map(String::from), &[String::from(object)]);
        let document = opened(&bytes, None, false)?;
        let count = document.replace_text(None, &replacing("quick", "very quick"))?;
        let found = [moved(&document, 0)?, moved(&document, 1)?];
        if count != 2 || found != counts {
            return Err(format!("{listed:?}: {count} replaced, {found:?} highlights").into());
        }
    }
    Ok(())
}

/// A limit is a page's: two pages alike are replaced on under three quarters of what both take.
///
/// # Errors
///
/// If a replacement fails.
#[test]
fn each_page_has_a_work_limit_of_its_own() -> Made<()> {
    let page = b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 800 1600] /Contents 5 0 R \
        /Resources << /Font << /F 6 0 R >> >> >>";
    let shown = vec!["(AAA BBB) Tj T*"; 100].join(" ");
    let bytes = file(
        "1.7",
        " \n",
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".to_vec(),
            page.to_vec(),
            page.to_vec(),
            stream(
                "",
                format!("BT /F 10 Tf 12 TL 10 1580 Td {shown} ET").as_bytes(),
            ),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>"
                .to_vec(),
        ],
    );
    let options = replacing("BBB", "AB");
    let both = replaced(&bytes, None, &options)?;
    if both.count != Ok(200) {
        return Err(format!("{:?} without a limit", both.count).into());
    }
    let limit = both.work.saturating_mul(3).div_euclid(4);
    let within = replaced(&bytes, Some(limit), &options)?;
    if within.count != Ok(200) {
        return Err(format!("{:?} at {limit} of {} units", within.count, both.work).into());
    }
    Ok(())
}

/// [`within_one_limit`] on `pages` pages that list the same [`ANNOTATIONS`], in one array they share and each in its own.
///
/// # Errors
///
/// As [`within_one_limit`].
fn listed_alike(pages: usize) -> Made<()> {
    let array = ANNOTATIONS.saturating_add(5);
    let own = format!("[{}]", references(5..array));
    let mut objects = vec![String::from(HIGHLIGHT); ANNOTATIONS];
    objects.push(own.clone());
    within_one_limit(&vec![format!("{array} 0 R"); pages], &objects)?;
    within_one_limit(&vec![own; pages], &objects)
}

/// How many highlights the page `index` of `document` has, each moved right by the 5 characters of 7.2 points put before
/// its text.
///
/// # Errors
///
/// If one is elsewhere.
fn moved(document: &Document, index: u32) -> Made<usize> {
    let mut page = PageOptions::default();
    page.index = index;
    let annotations = document.page(&page)?.annotations()?;
    let mut count = 0_usize;
    while let Some(annotation) = annotations.next()? {
        let quads = annotation.info()?.quads;
        if !quads
            .first()
            .is_some_and(|left| (117.99_f64..118.01_f64).contains(left))
        {
            return Err(format!("{quads:?} on page {index} after {count} moved").into());
        }
        count = count.saturating_add(1);
    }
    Ok(count)
}

/// The document of `bytes` under a policy of its own, of work limit `limit`, where any.
///
/// # Errors
///
/// If the file does not open.
fn opened(bytes: &[u8], limit: Option<u64>, strict: bool) -> Made<Document> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(bytes.to_vec());
    let mut limits = ResourcePolicyOptions::default();
    limits.work_limit = limit;
    let mut options = OpenOptions::default();
    options.strict = strict;
    Ok(Document::open(
        &Source::from_bytes(&source)?,
        Some(&ResourcePolicy::new(&limits)?),
        &options,
    )?)
}

/// References to the objects `numbers`.
fn references(numbers: Range<usize>) -> String {
    let each: Vec<_> = numbers.map(|number| format!("{number} 0 R")).collect();
    each.join(" ")
}

/// The document of `bytes` with a replacement by `options` under a policy of its own, of work limit `limit`, where any.
///
/// # Errors
///
/// If the file does not open, or a failure leaves the document with changes.
fn replaced(bytes: &[u8], limit: Option<u64>, options: &ReplaceTextOptions) -> Made<Replaced> {
    let document = opened(bytes, limit, false)?;
    let start = starlightpdf::work_spent();
    let (result, held) = peak(|| document.replace_text(None, options));
    let work = starlightpdf::work_spent().saturating_sub(start);
    let count = result.map_err(|error| error.code());
    if count.is_err() && document.has_changes()? {
        return Err(format!("{count:?}, but the document changed").into());
    }
    Ok(Replaced {
        count,
        held: u64::try_from(held)?,
        work,
    })
}

/// Options that replace `query` with `replacement`.
fn replacing(query: &str, replacement: &str) -> ReplaceTextOptions {
    let mut options = ReplaceTextOptions::default();
    options.query = String::from(query);
    options.replacement = String::from(replacement);
    options
}

/// Replacing on 50 pages that list the same [`ANNOTATIONS`] takes at most [`LIMIT`].
///
/// # Errors
///
/// As [`listed_alike`].
#[test]
fn replacing_fifty_pages_that_share_annotations_stays_within_one_work_limit() -> Made<()> {
    listed_alike(50)
}

/// Replacing on 50 pages whose `Annots` is one array of [`ANNOTATIONS`] direct dictionaries takes at most [`LIMIT`].
///
/// # Errors
///
/// As [`within_one_limit`].
#[test]
fn replacing_pages_that_share_an_annotation_array_stays_within_one_work_limit() -> Made<()> {
    let array = format!("[{}]", vec![HIGHLIGHT; ANNOTATIONS].join(" "));
    within_one_limit(&vec![String::from("5 0 R"); 50], &[array])
}

/// Replacing on 50 pages that reach the same [`ANNOTATIONS`] each through references of its own (ISO 32000-2:2020,
/// 7.3.10) takes at most [`LIMIT`]: to one array of direct dictionaries, and to each annotation.
///
/// # Errors
///
/// As [`within_one_limit`].
#[test]
fn replacing_pages_that_share_annotations_by_aliases_stays_within_one_work_limit() -> Made<()> {
    let mut arrays = vec![format!("[{}]", vec![HIGHLIGHT; ANNOTATIONS].join(" "))];
    arrays.extend(vec![String::from("5 0 R"); 50]);
    let listed: Vec<_> = (6..56_usize)
        .map(|number| format!("{number} 0 R"))
        .collect();
    within_one_limit(&listed, &arrays)?;
    let mut objects = vec![String::from(HIGHLIGHT); ANNOTATIONS];
    // Listed directly too, as a page shows no annotation behind two references.
    let direct = references(5..ANNOTATIONS.saturating_add(5));
    let mut own = Vec::new();
    for _ in &listed {
        let first = objects.len().saturating_add(5);
        let aliases = references(first..first.saturating_add(ANNOTATIONS));
        own.push(format!("[{aliases} {direct}]"));
        objects.extend((5..ANNOTATIONS.saturating_add(5)).map(|number| format!("{number} 0 R")));
    }
    within_one_limit(&own, &objects)
}

/// A replacement stays within its page's work limit, whatever the pattern and what it is replaced with.
///
/// Under a work limit of exactly what an ordinary replacement in [`FILE`] takes, a costlier one fails `LimitExceeded`,
/// the document unchanged: under that of a query without a match, each of [`COSTLY`]; under that of one that replaces
/// each line, one that writes 8 bytes for each unit, whether from a group or as given, which holds a byte a unit at
/// most and [`SPARE`].
///
/// # Errors
///
/// If a replacement ends otherwise, spends more than twice the limit or holds more.
#[test]
fn replacing_stays_within_the_work_limit() -> Made<()> {
    let bytes = fs::read(FILE)?;
    let line = "A".repeat(usize::try_from(WORDS)?);
    let mut cases = Vec::new();
    // Once before, so that what a first call alone does is not measured.
    let _first = replaced(&bytes, None, &replacing("B", "A"))?;
    let none = replaced(&bytes, None, &replacing("B", "A"))?;
    for (query, whole_words) in COSTLY {
        let mut options = replacing(query, "A");
        options.regex = true;
        options.whole_words = whole_words;
        cases.push((none.work, options));
    }
    let each = replaced(&bytes, None, &replacing(&line, "A"))?;
    if none.count != Ok(0) || each.count != Ok(WORDS) {
        return Err(format!("{:?} and {:?} without a limit", none.count, each.count).into());
    }
    let written = each.work.saturating_mul(8);
    let copies = usize::try_from(written.div_euclid(WORDS.saturating_mul(WORDS)))?;
    let mut grouped = replacing("(A)", &"$1".repeat(copies));
    grouped.regex = true;
    cases.push((each.work, grouped));
    let long = usize::try_from(written.div_euclid(WORDS))?;
    cases.push((each.work, replacing(&line, &"A".repeat(long))));
    for (limit, options) in cases {
        let done = replaced(&bytes, Some(limit), &options)?;
        let bound = limit.saturating_add(SPARE);
        if done.count != Err(ErrorCode::LimitExceeded)
            || done.work > limit.saturating_mul(2)
            || done.held > bound
        {
            let (count, work, held) = (done.count, done.work, done.held);
            let query = options.query;
            return Err(
                format!("{query}: {count:?}, {work} of {limit} units, {held} bytes").into(),
            );
        }
    }
    Ok(())
}

/// Replacing on 200 pages that list the same [`ANNOTATIONS`] takes at most [`LIMIT`].
///
/// # Errors
///
/// As [`listed_alike`].
#[test]
fn replacing_two_hundred_pages_that_share_annotations_stays_within_one_work_limit() -> Made<()> {
    listed_alike(200)
}

/// A file of a page for each `Annots` of `listed`, each showing `The quick brown fox`, and `objects`, numbered from 5.
fn sharing(listed: &[String], objects: &[String]) -> Vec<u8> {
    let first = objects.len().saturating_add(5);
    let kids = references(first..first.saturating_add(listed.len()));
    let count = listed.len();
    let mut all = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {count} >>").into_bytes(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>".to_vec(),
        stream("", b"BT /F 12 Tf 10 700 Td (The quick brown fox) Tj ET"),
    ];
    all.extend(objects.iter().map(|object| object.clone().into_bytes()));
    all.extend(listed.iter().map(|annots| {
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 4 0 R \
             /Resources << /Font << /F 3 0 R >> >> /Annots {annots} >>"
        )
        .into_bytes()
    }));
    file("1.7", " \n", &all)
}

/// A file of a page showing `content` in Courier as F.
fn shown(content: &str) -> Vec<u8> {
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 800 1600] /Contents 4 0 R \
          /Resources << /Font << /F 5 0 R >> >> >>"
            .to_vec(),
        stream("", content.as_bytes()),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>".to_vec(),
    ];
    file("1.7", " \n", &objects)
}

/// Replaces `quick` with `very quick` in [`sharing`] of `listed` and `objects`, on every page [`ANNOTATIONS`] [`moved`].
///
/// # Errors
///
/// If it takes more than [`LIMIT`], neither replaces on each page nor fails `LimitExceeded`, or leaves a highlight.
fn within_one_limit(listed: &[String], objects: &[String]) -> Made<()> {
    let annots = listed.first().map_or("", String::as_str);
    let document = opened(&sharing(listed, objects), None, false)?;
    let start = starlightpdf::work_spent();
    let result = document.replace_text(None, &replacing("quick", "very quick"));
    let work = starlightpdf::work_spent().saturating_sub(start);
    let count = result.map_err(|error| error.code());
    let ended = count == Ok(u64::try_from(listed.len())?) || count == Err(ErrorCode::LimitExceeded);
    if !ended || work > LIMIT {
        return Err(format!("{annots:.9}: {count:?}, {work} of {LIMIT} units").into());
    }
    if count.is_err() {
        return Ok(());
    }
    for index in 0..document.page_count()? {
        let found = moved(&document, index)?;
        if found != ANNOTATIONS {
            return Err(format!("{annots:.9}: {found} annotations on page {index}").into());
        }
    }
    Ok(())
}
