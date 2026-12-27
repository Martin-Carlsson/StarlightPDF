//! Work of replacing text.

extern crate alloc;

use alloc::sync::Arc;
use std::fs;

use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, OpenOptions, PageOptions, SaveOptions, SaveReport};
use starlightpdf::edit::ReplaceTextOptions;
use starlightpdf::extract::{BlocksOptions, SearchOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf_memory::pdf::{file, stream};
use starlightpdf_memory::{Made, peak};

/// Regular expressions costly to match, each with its `whole_words`.
///
/// The first compiles to about 830 KiB and never matches; the second is alive to the end of the text from every word
/// start, so that each restart at a word scans the rest.
const COSTLY: [(&str, bool); 2] = [(".{2000}Z", false), ("(?:A| )+.{200}Z|A", true)];

/// A 200 by 200 page of [`WORDS`] lines of [`WORDS`] A, each line a word.
const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../corpus/blocks/many.pdf");

/// Bytes no allocation passes: 256 MB.
const LARGEST: u64 = 256_000_000;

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
