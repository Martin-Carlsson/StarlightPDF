//! Allocation of saving many small streams and large ones.

extern crate alloc;

use alloc::sync::Arc;
use core::fmt::Write as _;

use starlightpdf::PdfError;
use starlightpdf::document::{Document, OpenOptions, Optimization, SaveOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf_memory::{Made, allocated, dropped, pdf, peak};

/// 16 MiB.
const LARGE: usize = 0x100_0000;

/// What every content stream holds.
const MARK: &str = "0 1 1 re f";

/// 1 MiB.
const MEBIBYTE: usize = 0x10_0000;

/// Pages of a file of small streams.
const PAGES: usize = 2_000;

/// Bytes of a small stream.
const SMALL: usize = 100;

/// An unfiltered content stream of `length` bytes, told apart by `index`.
fn content(index: usize, length: usize) -> Vec<u8> {
    let mut data = format!("{index} {MARK}").into_bytes();
    data.resize(length, b' ');
    pdf::stream("", &data)
}

/// Occurrences of `mark` in `file`.
fn count(file: &[u8], mark: &str) -> usize {
    file.windows(mark.len())
        .filter(|&window| window == mark.as_bytes())
        .count()
}

/// Deduplicating 2,000 small streams, all distinct, allocates at most 18,000,000 bytes in all (#446).
///
/// # Panics
///
/// If the save fails, loses a stream or passes the bound.
#[test]
fn deduplicate_distinct_total() {
    let found = small_saved(1, vec![Optimization::Deduplicate]).map_err(|error| error.to_string());
    assert!(
        found
            .as_ref()
            .is_ok_and(|&[streams, total]| streams == PAGES && total <= 18_000_000),
        "{found:?} streams and bytes"
    );
}

/// Deduplicating 2,000 small streams, each equal to one other, allocates at most 18,000,000 bytes in all (#446).
///
/// # Panics
///
/// If the save fails, keeps other than one stream of each pair or passes the bound.
#[test]
fn deduplicate_pairs_total() {
    let found = small_saved(2, vec![Optimization::Deduplicate]).map_err(|error| error.to_string());
    assert!(
        found.as_ref().is_ok_and(
            |&[streams, total]| streams.saturating_mul(2) == PAGES && total <= 18_000_000
        ),
        "{found:?} streams and bytes"
    );
}

/// Saving 2,000 small streams allocates at most 10,000,000 bytes in all (#446).
///
/// # Panics
///
/// If the save fails, loses a stream or passes the bound.
#[test]
fn distinct_streams_total() {
    let found = small_saved(1, Vec::new()).map_err(|error| error.to_string());
    assert!(
        found
            .as_ref()
            .is_ok_and(|&[streams, total]| streams == PAGES && total <= 10_000_000),
        "{found:?} streams and bytes"
    );
}

/// The output of a plain save of `source` to memory, and the most bytes held.
///
/// # Errors
///
/// Where opening or saving fails.
fn in_memory(source: &BytesSourceOptions) -> Made<(Vec<u8>, usize)> {
    let (output, top) = peak(|| taken(source, &SaveOptions::default()));
    Ok((output?, top))
}

/// Saving a 16 MiB stream to a sink that drops it holds at most 200,000 bytes (#446).
///
/// # Panics
///
/// If the save fails, loses the stream or passes the bound.
#[test]
fn large_stream_dropped_peak() {
    let saved = |source: BytesSourceOptions| -> Made<[usize; 2]> {
        let (length, top) = peak(|| save(&source, &SaveOptions::default(), &dropped()?));
        Ok([usize::try_from(length?)?, top])
    };
    let found = pages_source(1, LARGE, 1)
        .and_then(saved)
        .map_err(|error| error.to_string());
    assert!(
        found
            .as_ref()
            .is_ok_and(|&[length, top]| length > LARGE && top <= 200_000),
        "{found:?} bytes written and held"
    );
}

/// Saving a 16 MiB stream to memory holds at most 1.25 times the output (#446).
///
/// # Panics
///
/// If the save fails, loses the stream or passes the bound.
#[test]
fn large_stream_in_memory_peak() {
    let found = pages_source(1, LARGE, 1)
        .and_then(|source| in_memory(&source))
        .map(|(output, top)| [output.len(), top])
        .map_err(|error| error.to_string());
    assert!(
        found
            .as_ref()
            .is_ok_and(|&[length, top]| length > LARGE
                && top.saturating_mul(4) <= length.saturating_mul(5)),
        "{found:?} bytes written and held"
    );
}

/// Saving 17 streams of 1 MiB to memory holds at most 2.4 times the output, in a buffer of at most 1.5 times (#446).
///
/// # Panics
///
/// If the save fails, loses a stream or passes a bound.
#[test]
fn megabyte_streams_in_memory_peak_and_capacity() {
    let found = pages_source(17, MEBIBYTE, 1)
        .and_then(|source| in_memory(&source))
        .map(|(output, top)| [output.len(), top, output.capacity()])
        .map_err(|error| error.to_string());
    assert!(
        found.as_ref().is_ok_and(
            |&[length, top, capacity]| length > MEBIBYTE.saturating_mul(17)
                && top.saturating_mul(5) <= length.saturating_mul(12)
                && capacity.saturating_mul(2) <= length.saturating_mul(3)
        ),
        "{found:?} bytes written, held and of capacity"
    );
}

/// The document of `source`.
///
/// # Errors
///
/// Where opening fails.
fn open(source: &BytesSourceOptions) -> Result<Document, PdfError> {
    Document::open(&Source::from_bytes(source)?, None, &OpenOptions::default())
}

/// A file of `pages` pages under one node, each with its own content stream of `length` bytes, each `alike` in a row
/// equal.
///
/// # Errors
///
/// If `alike` is 0.
fn pages_source(pages: usize, length: usize, alike: usize) -> Made<BytesSourceOptions> {
    let mut kids = String::new();
    let mut leaves = Vec::new();
    for (index, page) in (3_usize..).step_by(2).take(pages).enumerate() {
        write!(kids, " {page} 0 R")?;
        let stream = page.saturating_add(1);
        leaves.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << >> /Contents {stream} 0 R >>"
            )
            .into_bytes(),
        );
        leaves.push(content(
            index.checked_div(alike).ok_or("none alike")?,
            length,
        ));
    }
    let mut bodies = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids} ] /Count {pages} >>").into_bytes(),
    ];
    bodies.extend(leaves);
    Ok(source_of(&bodies))
}

/// Opens `source`, saves it to `sink` and returns the bytes written.
///
/// # Errors
///
/// Where opening or saving fails.
fn save(source: &BytesSourceOptions, options: &SaveOptions, sink: &Sink) -> Result<u64, PdfError> {
    Ok(open(source)?.save(sink, None, options)?.length)
}

/// The content streams a save of [`PAGES`] small ones, each `alike` in a row equal, with `optimizations` keeps, and
/// the bytes it allocates in all to a sink that drops the output.
///
/// # Errors
///
/// Where opening or saving fails, or the two sinks get different lengths.
fn small_saved(alike: usize, optimizations: Vec<Optimization>) -> Made<[usize; 2]> {
    let source = pages_source(PAGES, SMALL, alike)?;
    let mut options = SaveOptions::default();
    options.optimizations = optimizations;
    let (length, total) = allocated(|| save(&source, &options, &dropped()?));
    let output = taken(&source, &options)?;
    if usize::try_from(length?)? != output.len() {
        return Err("the sinks differ".into());
    }
    Ok([count(&output, MARK), total])
}

/// The source of a file of `bodies`.
fn source_of(bodies: &[Vec<u8>]) -> BytesSourceOptions {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(pdf::file("1.7", " \n", bodies));
    source
}

/// Opens `source`, saves it to memory and takes the bytes.
///
/// # Errors
///
/// Where opening or saving fails.
fn taken(source: &BytesSourceOptions, options: &SaveOptions) -> Result<Vec<u8>, PdfError> {
    let document = open(source)?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(document.save(&sink, None, options)?);
    sink.take_bytes()
}

/// Saving to memory a file whose 16 MiB stream nothing refers to holds at most 1 MiB (#446).
///
/// # Panics
///
/// If the save fails, loses the page, keeps the stream or passes the bound.
#[test]
fn unreferenced_stream_in_memory_peak() {
    let source = source_of(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << >> >>".to_vec(),
        content(0, LARGE),
    ]);
    let found = in_memory(&source)
        .map(|(output, top)| [count(&output, "/MediaBox"), output.len(), top])
        .map_err(|error| error.to_string());
    assert!(
        found
            .as_ref()
            .is_ok_and(|&[pages, length, top]| pages == 1 && length < MEBIBYTE && top <= MEBIBYTE),
        "{found:?} pages, bytes written and held"
    );
}
