//! Peak allocation of a page's boundary, of a stream decoded to a sink, of a split whose parts
//! are saved, of a join that is saved and of a page redacted, on the two virtual 1 GiB files of
//! `.architecture-decisions/memory-is-bounded-by-work-not-file-size.md`.

extern crate alloc;

use alloc::sync::Arc;
use core::fmt::Write as _;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::io::{self, Cursor, Write as _};
use std::path::PathBuf;

use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind};
use starlightpdf::arrange::{InsertPagesOptions, SplitBy, SplitOptions};
use starlightpdf::document::{Document, OpenOptions, Optimization, PageOptions, SaveOptions};
use starlightpdf::drawing::DrawImageOptions;
use starlightpdf::edit::ApplyRedactionsOptions;
use starlightpdf::input::{FileSourceOptions, ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::objects::{ObjectId, StreamDataOptions};
use starlightpdf::output::{Append, AppendSinkOptions, Sink};
use starlightpdf::page::BoundaryOptions;
use starlightpdf::{ErrorCode, PdfError};
use starlightpdf_memory::{adler_run, adler_value, peak, stored_lengths};

/// Most data bytes of a stored block (RFC 1951, 3.2.4).
const BLOCK: u64 = 0xFFFF;

/// Most bytes opening and reading a page's boundary may hold allocated at once.
const BOUNDARY_BOUND: usize = 2_048;

/// Most bytes opening the file of plain large streams and saving it with streams compressed and
/// identical objects stored once may hold allocated at once; measured 845,830.
const COMPRESS_DEDUP_BOUND: usize = 1_015_808;

/// Most bytes opening the file of [`DEDUP_LEAVES`] small objects and saving it with identical
/// objects stored once may hold allocated at once; measured 8,656,600.
const DEDUP_BOUND: usize = 9_699_328;

/// Pages of the file of small objects deduplicated: an eighth of [`LEAVES`], its bound in step.
const DEDUP_LEAVES: u64 = 925_000;

/// Most bytes opening the file of large streams whose first is an image drawn on the whole page,
/// and saving it with images downsampled to 72 pixels an inch, may hold allocated at once;
/// measured 294,629.
const DOWNSAMPLE_BOUND: usize = 393_216;

/// Bytes of a cross-reference entry (ISO 32000-2:2020, 7.5.4).
const ENTRY: u64 = 20;

/// The end of run-length data (ISO 32000-2:2020, 7.4.5).
const EOD: u8 = 128;

/// Kids of a page tree node.
const FANOUT: u64 = 64;

/// Bytes of a full stored block: its header byte, `LEN`, `NLEN` and data (RFC 1951, 3.2.4).
const FULL_BLOCK: u64 = 0x0001_0004;

/// Samples of each side of the image of the file of large streams: `LARGE` 8-bit samples.
const IMAGE_SIDE: u64 = 1 << 14;

/// Most bytes opening both files, inserting the pages of the file of small objects into the file
/// of large streams and saving it to a sink may hold allocated at once.
const JOIN_BOUND: usize = 104_857_600;

/// Decoded bytes of each stream of the file of large streams but the last.
const LARGE: u64 = 1 << 28;

/// Most bytes opening the file of large streams, splitting it and saving its part to a sink may
/// hold allocated at once; measured 267,157.
const LARGE_SPLIT_BOUND: usize = 294_912;

/// Bytes of a page object, padded with spaces.
const LEAF: u64 = 96;

/// Pages of the file of small objects: about 136 bytes each, leaving at least 64 MiB.
const LEAVES: u64 = 7_400_000;

/// Bytes a record renders into.
const LINE: usize = 1_024;

/// The page tree root's media box, `[0 0 612 792]`, as x, y, width and height.
const MEDIA_BOX: [f64; 4] = [0.0, 0.0, 612.0, 792.0];

/// Bytes of a page tree node object, padded with spaces.
const NODE: u64 = 1_024;

/// Most bytes opening split/packed-kids.pdf and splitting it may hold allocated at once; measured
/// 79,400.
const PACKED_KIDS_BOUND: usize = 98_304;

/// The shortest page object a saved part can hold: a page needs its type, its parent and here its
/// contents (ISO 32000-2:2020, 7.3.10, 7.7.3.3).
const PAGE_OBJECT: &[u8] = b"1 0 obj<</Type/Page/Parent 1 0 R/Contents 1 0 R>>endobj";

/// Most bytes opening each file, drawing an image on a page, marking it and applying the mark,
/// which rewrites its content and reads every page, may hold allocated at once; measured 149,585.
const REDACT_BOUND: usize = 196_608;

/// The length byte of a run of [`RUN`] copies of the byte after it: 257 - 128 (ISO 32000-2:2020,
/// 7.4.5).
const REPEAT: u8 = 129;

/// Zeros each run of the run-length stream of the file of plain large streams repeats
/// (ISO 32000-2:2020, 7.4.5).
const RUN: u64 = 128;

/// Bytes of each virtual file.
const SIZE: u64 = 1 << 30;

/// Most bytes opening the file of small objects, splitting it and saving each part to a sink may
/// hold allocated at once; measured 98,462,875.
const SMALL_SPLIT_BOUND: usize = 104_857_600;

/// Most bytes opening and decoding a stream to a sink may hold allocated at once.
const STREAM_BOUND: usize = 49_152;

/// Bytes of a zlib stream besides its full blocks and final data: the zlib header, the final
/// block's header and the Adler-32 (RFC 1950, 2.2).
const ZLIB: u64 = 11;

/// Literal bytes.
struct Bytes(Vec<u8>);

impl Part for Bytes {
    fn fill(&self, at: u64, out: &mut [u8]) -> Option<usize> {
        let rest = self.0.get(usize::try_from(at).ok()?..)?;
        let count = rest.len().min(out.len());
        out.get_mut(..count)?.copy_from_slice(rest.get(..count)?);
        Some(count)
    }

    fn length(&self) -> Option<u64> {
        u64::try_from(self.0.len()).ok()
    }
}

/// A file, case (a) or (b), and what to read from it.
struct Case {
    /// Bytes the stream decodes to.
    decoded: u64,
    /// The file.
    file: Virtual,
    /// The page index to read.
    page: u32,
    /// The stream's object number.
    stream: u32,
}

/// A sink's appends, counted.
struct Counted {
    /// Bytes appended.
    bytes: AtomicU64,
    /// Whether every byte appended was zero.
    only_zeros: AtomicBool,
}

impl Append for Counted {
    fn append(&self, bytes: &[u8]) -> io::Result<()> {
        let length = u64::try_from(bytes.len()).map_err(io::Error::other)?;
        let _previous = self.bytes.fetch_add(length, Ordering::Relaxed);
        if bytes.iter().any(|&byte| byte != 0) {
            self.only_zeros.store(false, Ordering::Relaxed);
        }
        Ok(())
    }
}

/// What the streams of the file of large streams before its last are.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Firsts {
    /// [`Flate`] zeros.
    Flate,
    /// [`Flate`] zeros, the first an image drawn on the page.
    Image,
    /// Zeros, the first two without a filter, the third in [`RunLength`].
    Plain,
}

/// `FlateDecode` data of zeros in stored blocks (RFC 1950; RFC 1951, 3.2.4).
#[derive(Clone, Copy)]
struct Flate {
    /// Bytes of zeros.
    decoded: u64,
}

impl Flate {
    /// The Adler-32 of the zeros (RFC 1950, 8.2).
    fn adler(self) -> Option<u32> {
        adler_value(adler_run((1, 0), 0, self.decoded)?)
    }
}

impl Part for Flate {
    fn fill(&self, at: u64, out: &mut [u8]) -> Option<usize> {
        let blocks_end = self
            .decoded
            .checked_div(BLOCK)?
            .checked_mul(FULL_BLOCK)?
            .checked_add(2)?;
        if at < 2 {
            return one(out, *[0x78, 0x01].get(usize::try_from(at).ok()?)?);
        }
        if at < blocks_end {
            let within = at.checked_sub(2)?.checked_rem(FULL_BLOCK)?;
            if within < 5 {
                return one(
                    out,
                    *block_header(false, BLOCK)?.get(usize::try_from(within).ok()?)?,
                );
            }
            return zeros(out, FULL_BLOCK.checked_sub(within)?);
        }
        let rest = self.decoded.checked_rem(BLOCK)?;
        let within = at.checked_sub(blocks_end)?;
        if within < 5 {
            return one(
                out,
                *block_header(true, rest)?.get(usize::try_from(within).ok()?)?,
            );
        }
        let data_end = rest.checked_add(5)?;
        if within < data_end {
            return zeros(out, data_end.checked_sub(within)?);
        }
        let shift = 3_u64
            .checked_sub(within.checked_sub(data_end)?)?
            .checked_mul(8)?;
        let byte = self
            .adler()?
            .checked_shr(u32::try_from(shift).ok()?)?
            .checked_rem(256)?;
        one(out, u8::try_from(byte).ok()?)
    }

    fn length(&self) -> Option<u64> {
        ZLIB.checked_add(self.decoded)?
            .checked_add(self.decoded.checked_div(BLOCK)?.checked_mul(5)?)
    }
}

/// A range of a virtual file.
trait Part: Send + Sync {
    /// Writes bytes from `at` into the start of `out`, returning how many: at least one.
    fn fill(&self, at: u64, out: &mut [u8]) -> Option<usize>;

    /// Bytes of the range.
    fn length(&self) -> Option<u64>;
}

/// Fixed-width records.
struct Records {
    /// Records.
    count: u64,
    /// The text of each.
    render: Render,
    /// Bytes of each.
    width: u64,
}

impl Part for Records {
    fn fill(&self, at: u64, out: &mut [u8]) -> Option<usize> {
        let mut bytes = [b' '; LINE];
        let mut line = Cursor::new(bytes.as_mut_slice());
        (self.render)(at.checked_div(self.width)?, &mut line).ok()?;
        let width = usize::try_from(self.width).ok()?;
        if usize::try_from(line.position()).ok()? > width {
            return None;
        }
        let within = usize::try_from(at.checked_rem(self.width)?).ok()?;
        let rest = bytes.get(within..width)?;
        let count = rest.len().min(out.len());
        out.get_mut(..count)?.copy_from_slice(rest.get(..count)?);
        Some(count)
    }

    fn length(&self) -> Option<u64> {
        self.count.checked_mul(self.width)
    }
}

/// A record's text from its index.
type Render = Box<dyn Fn(u64, &mut Cursor<&mut [u8]>) -> io::Result<()> + Send + Sync>;

/// `RunLengthDecode` data of runs of [`RUN`] zeros, then its EOD (ISO 32000-2:2020, 7.4.5).
struct RunLength {
    /// Runs.
    runs: u64,
}

impl Part for RunLength {
    fn fill(&self, at: u64, out: &mut [u8]) -> Option<usize> {
        let runs_end = self.runs.checked_mul(2)?;
        if at >= runs_end {
            return one(out, EOD);
        }
        let count = usize::try_from(runs_end.checked_sub(at)?)
            .map_or(out.len(), |left| left.min(out.len()));
        let mut length = at.checked_rem(2)? == 0;
        for byte in out.get_mut(..count)? {
            *byte = if length { REPEAT } else { 0 };
            length = !length;
        }
        Some(count)
    }

    fn length(&self) -> Option<u64> {
        self.runs.checked_mul(2)?.checked_add(1)
    }
}

/// Where the objects of the file of small objects start.
#[derive(Clone, Copy)]
struct Starts {
    /// The catalog.
    catalog: u64,
    /// The first page.
    leaves: u64,
    /// The first page tree node.
    nodes: u64,
    /// The stream.
    stream: u64,
}

impl Starts {
    /// The offset of object `number` of `tree`'s file.
    fn offset(self, tree: &Tree, number: u64) -> Option<u64> {
        let nodes_end = tree.leaves.checked_add(tree.nodes()?)?;
        if number <= tree.leaves {
            self.leaves
                .checked_add(number.checked_sub(1)?.checked_mul(LEAF)?)
        } else if number <= nodes_end {
            self.nodes.checked_add(
                number
                    .checked_sub(tree.leaves)?
                    .checked_sub(1)?
                    .checked_mul(NODE)?,
            )
        } else if number == tree.stream()? {
            Some(self.stream)
        } else {
            Some(self.catalog)
        }
    }
}

/// A page tree of `leaves` pages, nodes of [`FANOUT`] kids (ISO 32000-2:2020, 7.7.3.2); pages
/// are objects 1 to `leaves`, then nodes bottom level first, the stream and the catalog.
struct Tree {
    /// Pages.
    leaves: u64,
    /// Nodes per level, bottom up; the last level is the root.
    levels: Vec<u64>,
}

impl Tree {
    /// The catalog's object number.
    fn catalog(&self) -> Option<u64> {
        self.stream()?.checked_add(1)
    }

    /// Pages under node `index` of `level`.
    fn count(&self, level: usize, index: u64) -> Option<u64> {
        let span = FANOUT.checked_pow(u32::try_from(level).ok()?)?;
        let first = index.checked_mul(span)?;
        first.checked_add(span)?.min(self.leaves).checked_sub(first)
    }

    /// The object number of item `index` of `level`; level 0 holds the pages.
    fn id(&self, level: usize, index: u64) -> Option<u64> {
        let Some(above) = level.checked_sub(1) else {
            return index.checked_add(1);
        };
        let mut below = self.leaves.checked_add(1)?;
        for &nodes in self.levels.get(..above)? {
            below = below.checked_add(nodes)?;
        }
        below.checked_add(index)
    }

    /// Renders page `index`.
    ///
    /// # Errors
    ///
    /// If a number overflows or the object does not fit in `line`.
    fn leaf(&self, index: u64, line: &mut Cursor<&mut [u8]>) -> io::Result<()> {
        let number = index.checked_add(1).ok_or_else(overflow)?;
        let parent = self
            .id(1, index.checked_div(FANOUT).ok_or_else(overflow)?)
            .ok_or_else(overflow)?;
        let stream = self.stream().ok_or_else(overflow)?;
        write!(
            line,
            "{number} 0 obj\n<< /Type /Page /Parent {parent} 0 R /Contents {stream} 0 R >>\nendobj\n"
        )
    }

    /// The tree of `leaves` pages.
    fn new(leaves: u64) -> Option<Self> {
        let mut levels = Vec::new();
        let mut below = leaves;
        loop {
            let nodes = below
                .checked_add(FANOUT.checked_sub(1)?)?
                .checked_div(FANOUT)?;
            levels.push(nodes);
            if nodes <= 1 {
                return Some(Self { leaves, levels });
            }
            below = nodes;
        }
    }

    /// Renders node `record`, counted over all levels bottom up.
    ///
    /// # Errors
    ///
    /// If a number overflows or the object does not fit in `line`.
    fn node(&self, record: u64, line: &mut Cursor<&mut [u8]>) -> io::Result<()> {
        let mut level = 1_usize;
        let mut index = record;
        for &nodes in &self.levels {
            if index < nodes {
                break;
            }
            index = index.checked_sub(nodes).ok_or_else(overflow)?;
            level = level.checked_add(1).ok_or_else(overflow)?;
        }
        let number = self.id(level, index).ok_or_else(overflow)?;
        write!(line, "{number} 0 obj\n<< /Type /Pages ")?;
        if level == self.levels.len() {
            line.write_all(b"/MediaBox [0 0 612 792] ")?;
        } else {
            let parent = self
                .id(
                    level.checked_add(1).ok_or_else(overflow)?,
                    index.checked_div(FANOUT).ok_or_else(overflow)?,
                )
                .ok_or_else(overflow)?;
            write!(line, "/Parent {parent} 0 R ")?;
        }
        let count = self.count(level, index).ok_or_else(overflow)?;
        write!(line, "/Count {count} /Kids [")?;
        let child = level.checked_sub(1).ok_or_else(overflow)?;
        let children = match child.checked_sub(1) {
            Some(lower) => *self.levels.get(lower).ok_or_else(overflow)?,
            None => self.leaves,
        };
        let first = index.checked_mul(FANOUT).ok_or_else(overflow)?;
        let end = first
            .checked_add(FANOUT)
            .ok_or_else(overflow)?
            .min(children);
        for kid in first..end {
            let kid_number = self.id(child, kid).ok_or_else(overflow)?;
            write!(line, "{kid_number} 0 R ")?;
        }
        line.write_all(b"] >>\nendobj\n")
    }

    /// Nodes in all.
    fn nodes(&self) -> Option<u64> {
        self.levels
            .iter()
            .try_fold(0_u64, |sum, &nodes| sum.checked_add(nodes))
    }

    /// The root node's object number.
    fn root(&self) -> Option<u64> {
        self.leaves.checked_add(self.nodes()?)
    }

    /// The stream's object number.
    fn stream(&self) -> Option<u64> {
        self.root()?.checked_add(1)
    }
}

/// A file generated on the fly from its parts.
#[derive(Default)]
struct Virtual {
    /// Each part and where it starts.
    parts: Vec<(u64, Box<dyn Part>)>,
    /// Bytes in all.
    size: u64,
}

impl Virtual {
    /// Writes bytes from `at` into the start of `out`, returning how many: at least one.
    fn fill(&self, at: u64, out: &mut [u8]) -> Option<usize> {
        let found = self.parts.iter().rev().find(|part| part.0 <= at)?;
        let count = found.1.fill(at.checked_sub(found.0)?, out)?;
        (count > 0).then_some(count)
    }

    /// Appends `part`, returning where it starts.
    fn push(&mut self, part: Box<dyn Part>) -> Option<u64> {
        let start = self.size;
        self.size = start.checked_add(part.length()?)?;
        self.parts.push((start, part));
        Some(start)
    }

    /// Appends `text`, returning where it starts.
    fn text(&mut self, text: String) -> Option<u64> {
        self.push(Box::new(Bytes(text.into_bytes())))
    }
}

impl ReadAt for Virtual {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let mut done = 0_usize;
        while let Some(rest) = buffer.get_mut(done..) {
            let at = u64::try_from(done)
                .ok()
                .and_then(|read| offset.checked_add(read))
                .ok_or_else(overflow)?;
            if rest.is_empty() || at >= self.size {
                break;
            }
            let count = self.fill(at, rest).ok_or_else(overflow)?;
            done = done.checked_add(count).ok_or_else(overflow)?;
        }
        Ok(done)
    }

    fn size(&self) -> io::Result<u64> {
        Ok(self.size)
    }
}

/// Bytes of zeros.
struct Zeros(u64);

impl Part for Zeros {
    fn fill(&self, at: u64, out: &mut [u8]) -> Option<usize> {
        zeros(out, self.0.checked_sub(at)?)
    }

    fn length(&self) -> Option<u64> {
        Some(self.0)
    }
}

/// A stored block's header byte, `LEN` and `NLEN` (RFC 1951, 3.2.4).
fn block_header(last: bool, length: u64) -> Option<[u8; 5]> {
    let [low, high, complement_low, complement_high] = stored_lengths(u16::try_from(length).ok()?)?;
    Some([u8::from(last), low, high, complement_low, complement_high])
}

/// The crop box of a page deep in each file defaults to the media box its root node gives
/// (ISO 32000-2:2020, 7.7.3.4, 14.11.2).
///
/// # Panics
///
/// If a file cannot be made, the crop box is not [`MEDIA_BOX`] or the peak is 0 or over
/// [`BOUNDARY_BOUND`].
#[test]
fn boundary_is_bounded() {
    for case in cases() {
        let measured = case.map(|found| {
            let read_at: Arc<dyn ReadAt> = Arc::new(found.file);
            let mut options = PageOptions::default();
            options.index = found.page;
            peak(|| {
                open(&read_at)
                    .and_then(|document| document.page(&options))
                    .and_then(|page| page.boundary(&BoundaryOptions::default()))
                    .map(|rect| [rect.x, rect.y, rect.width, rect.height])
                    .map_err(|error| error.code())
            })
        });
        assert_eq!(
            measured.as_ref().map(|&(rect, _)| rect),
            Some(Ok(MEDIA_BOX)),
            "crop box"
        );
        bounded(measured.map(|(_, bytes)| bytes), BOUNDARY_BOUND);
    }
}

/// Asserts that `top` bytes were allocated, at most `bound`.
///
/// # Panics
///
/// If `top` is `None`, 0 or over `bound`.
fn bounded(top: Option<usize>, bound: usize) {
    let bytes = top.unwrap_or(0);
    assert!((1..=bound).contains(&bytes), "peak {bytes} bytes");
}

/// Asserts that `measured` saved one part per floor, each of at least its floor's bytes, holding
/// at most `bound` bytes allocated.
///
/// # Panics
///
/// If saving failed, the parts differ in number from `floors` or one is under its floor, or as
/// [`bounded`].
fn bounded_parts(
    measured: Option<(Result<Vec<u64>, ErrorCode>, usize)>,
    floors: Option<Vec<u64>>,
    bound: usize,
) {
    let (saved, top) = measured.unzip();
    assert_eq!(
        saved.as_ref().map(|result| result.as_ref().map(Vec::len)),
        floors.as_ref().map(|found| Ok(found.len())),
        "parts"
    );
    for (bytes, floor) in saved
        .and_then(Result::ok)
        .unwrap_or_default()
        .into_iter()
        .zip(floors.unwrap_or_default())
    {
        assert!(bytes >= floor, "a part of {bytes} bytes, under {floor}");
    }
    bounded(top, bound);
}

/// The two files: (a) a few large streams, (b) millions of small objects.
fn cases() -> [Option<Case>; 2] {
    [
        fit(&few_large_streams, 1 << 28),
        fit(&many_small_objects, 1 << 26),
    ]
}

/// The file of large streams saved with streams compressed and identical objects stored once
/// takes far fewer bytes.
///
/// Its first two streams hold their zeros without a filter, its third run-length coded
/// (ISO 32000-2:2020, 7.3.10, 7.4.4, 7.4.5).
///
/// # Panics
///
/// If the file cannot be made or saved, the save keeps the plain streams' bytes or its peak is 0
/// or over [`COMPRESS_DEDUP_BOUND`].
#[test]
fn compressing_and_deduplicating_is_bounded() {
    let mut options = SaveOptions::default();
    options.optimizations = vec![Optimization::CompressStreams, Optimization::Deduplicate];
    let measured =
        fit(&few_plain_large_streams, 1 << 28).map(|found| saved_counted(found.file, &options));
    assert_eq!(measured.as_ref().map(|found| found.0), Some(Ok(())), "save");
    let saved = measured.as_ref().map_or(u64::MAX, |found| found.1);
    assert!(
        saved < SIZE.saturating_sub(LARGE.saturating_mul(2)),
        "{saved} bytes saved, the plain streams kept"
    );
    bounded(measured.map(|found| found.2), COMPRESS_DEDUP_BOUND);
}

/// Decoded bytes and padding whose stream and padding take `stored` bytes in all.
fn decoded_for(stored: u64) -> Option<(u64, u64)> {
    let blocks_and_data = stored.checked_sub(ZLIB)?;
    let blocks = blocks_and_data.checked_div(FULL_BLOCK)?;
    let data = blocks_and_data
        .checked_rem(FULL_BLOCK)?
        .min(BLOCK.checked_sub(1)?);
    let pad = blocks_and_data.checked_rem(FULL_BLOCK)?.checked_sub(data)?;
    Some((blocks.checked_mul(BLOCK)?.checked_add(data)?, pad))
}

/// The file of almost a million small objects saved with identical objects stored once keeps
/// every page an object of its own and the stream that is their contents (ISO 32000-2:2020,
/// 7.3.10, 7.7.3.3).
///
/// # Panics
///
/// If the file cannot be made or saved, the save is smaller than its pages and stream or its peak
/// is 0 or over [`DEDUP_BOUND`].
#[test]
fn deduplicating_is_bounded() {
    let case = fit(&fewer_small_objects, 1 << 26);
    let floor = case.as_ref().and_then(|found| {
        let stream = Flate {
            decoded: found.decoded,
        }
        .length()?;
        DEDUP_LEAVES
            .checked_mul(u64::try_from(PAGE_OBJECT.len()).ok()?)?
            .checked_add(stream)
    });
    let mut options = SaveOptions::default();
    options.optimizations = vec![Optimization::Deduplicate];
    let measured = case.map(|found| saved_counted(found.file, &options));
    assert_eq!(measured.as_ref().map(|found| found.0), Some(Ok(())), "save");
    let saved = measured.as_ref().map_or(0, |found| found.1);
    assert!(
        floor.is_some_and(|least| saved >= least),
        "{saved} bytes saved, under {floor:?}"
    );
    bounded(measured.map(|found| found.2), DEDUP_BOUND);
}

/// The file of large streams saved with images downsampled to 72 samples an inch loses most of its
/// image's 256 MiB (ISO 32000-2:2020, 8.9.5.1).
///
/// The image, its first stream, is 16,384 samples a side drawn on the whole 8.5 by 11 in page,
/// about 1,928 samples an inch.
///
/// # Panics
///
/// If the file cannot be made or saved, the save keeps the image's bytes or its peak is 0 or over
/// [`DOWNSAMPLE_BOUND`].
#[test]
fn downsampling_is_bounded() {
    let mut options = SaveOptions::default();
    options.image_resolution = Some(72);
    let measured =
        fit(&few_large_streams_and_image, 1 << 28).map(|found| saved_counted(found.file, &options));
    assert_eq!(measured.as_ref().map(|found| found.0), Some(Ok(())), "save");
    let saved = measured.as_ref().map_or(u64::MAX, |found| found.1);
    assert!(
        saved < SIZE.saturating_sub(LARGE),
        "{saved} bytes saved, the image not downsampled"
    );
    bounded(measured.map(|found| found.2), DOWNSAMPLE_BOUND);
}

/// The cross-reference entry of object `number` (ISO 32000-2:2020, 7.5.4).
///
/// # Errors
///
/// If the offset overflows or the entry does not fit in `line`.
fn entry(tree: &Tree, starts: Starts, number: u64, line: &mut Cursor<&mut [u8]>) -> io::Result<()> {
    if number == 0 {
        return line.write_all(b"0000000000 65535 f\r\n");
    }
    let offset = starts.offset(tree, number).ok_or_else(overflow)?;
    write!(line, "{offset:010} 00000 n\r\n")
}

/// Four `FlateDecode` streams of about 256 MiB each, the last of `last` decoded bytes, then the
/// catalog, the page tree root and its one page whose contents they are, after `pad` spaces.
fn few_large_streams(pad: u64, last: u64) -> Option<Case> {
    large_streams(pad, last, Firsts::Flate)
}

/// The file of [`few_large_streams`] whose first stream is instead a [`IMAGE_SIDE`] square 8-bit
/// grey image that a fifth, small, content stream draws on the whole page (ISO 32000-2:2020,
/// 8.9.5).
fn few_large_streams_and_image(pad: u64, last: u64) -> Option<Case> {
    large_streams(pad, last, Firsts::Image)
}

/// The file of [`few_large_streams`] whose first two streams hold their zeros without a filter and
/// whose third holds them in runs of [`RUN`] (ISO 32000-2:2020, 7.3.8.2, 7.4.5).
fn few_plain_large_streams(pad: u64, last: u64) -> Option<Case> {
    large_streams(pad, last, Firsts::Plain)
}

/// The file of [`many_small_objects`] with [`DEDUP_LEAVES`] pages.
fn fewer_small_objects(pad: u64, decoded: u64) -> Option<Case> {
    small_objects(DEDUP_LEAVES, pad, decoded)
}

/// The file of `build` with the stream's decoded bytes and the padding set so it is [`SIZE`]
/// bytes, starting from `decoded`.
fn fit(build: &dyn Fn(u64, u64) -> Option<Case>, decoded: u64) -> Option<Case> {
    let mut data = Flate { decoded };
    let mut pad = 0;
    for _ in 0_u8..4 {
        let case = build(pad, data.decoded)?;
        if case.file.size == SIZE {
            return Some(case);
        }
        let stored = data
            .length()?
            .checked_add(pad)?
            .checked_add(SIZE)?
            .checked_sub(case.file.size)?;
        (data.decoded, pad) = decoded_for(stored)?;
    }
    None
}

/// Opens `target` and `source`, inserts every page of `source` after those of `target` and saves
/// `target` to a sink counting its appends.
///
/// Gives its pages and the bytes saved, and the most bytes held allocated at once.
fn join_and_save(target: Virtual, source: Virtual) -> (Result<(u32, u64), ErrorCode>, usize) {
    let into: Arc<dyn ReadAt> = Arc::new(target);
    let from: Arc<dyn ReadAt> = Arc::new(source);
    let counted = Arc::new(Counted {
        bytes: AtomicU64::new(0),
        only_zeros: AtomicBool::new(true),
    });
    let append: Arc<dyn Append> = Arc::<Counted>::clone(&counted);
    let (result, top) = peak(|| -> Result<u32, PdfError> {
        let document = open(&into)?;
        document.insert_pages(&open(&from)?, &InsertPagesOptions::default())?;
        let sink = Sink::from_append(&append, &AppendSinkOptions::default())?;
        drop(document.save(&sink, None, &SaveOptions::default())?);
        document.page_count()
    });
    (
        result
            .map(|pages| (pages, counted.bytes.load(Ordering::Relaxed)))
            .map_err(|error| error.code()),
        top,
    )
}

/// The file of millions of small objects inserted after the page of the file of a few large
/// streams and saved gives every page of both and keeps both files' streams (ISO 32000-2:2020,
/// 7.3.8.1, 7.7.3.2).
///
/// # Panics
///
/// If a file cannot be made, the join or save fails, the pages differ in number, the save is
/// under the streams' and page objects' bytes, or the peak is 0 or over [`JOIN_BOUND`].
#[test]
fn join_and_save_is_bounded() {
    let large = fit(&few_large_streams, 1 << 28);
    let small = fit(&many_small_objects, 1 << 26);
    let floor = large
        .as_ref()
        .zip(small.as_ref())
        .and_then(|(target, source)| {
            let streams = [LARGE, LARGE, LARGE, target.decoded, source.decoded]
                .into_iter()
                .try_fold(0_u64, |sum, decoded| {
                    sum.checked_add(Flate { decoded }.length()?)
                })?;
            let page = u64::try_from(PAGE_OBJECT.len()).ok()?;
            LEAVES.checked_mul(page)?.checked_add(streams)
        });
    let measured = large
        .zip(small)
        .map(|(target, source)| join_and_save(target.file, source.file));
    let (saved, top) = measured.unzip();
    let pages = LEAVES
        .checked_add(1)
        .and_then(|all| u32::try_from(all).ok());
    assert_eq!(
        saved.as_ref().map(|result| result.map(|found| found.0)),
        pages.map(Ok),
        "pages"
    );
    let bytes = saved.and_then(Result::ok).map_or(0, |found| found.1);
    assert!(
        floor.is_some_and(|least| bytes >= least),
        "{bytes} bytes saved, under {floor:?}"
    );
    bounded(top, JOIN_BOUND);
}

/// The file of [`few_large_streams`], its streams before the last `firsts`.
fn large_streams(pad: u64, last: u64, firsts: Firsts) -> Option<Case> {
    let image = firsts == Firsts::Image;
    let mut file = Virtual::default();
    let _: u64 = file.text(format!(
        "%PDF-2.0\n{}",
        " ".repeat(usize::try_from(pad).ok()?)
    ))?;
    let mut offsets = Vec::new();
    for (number, decoded) in [(1_u8, LARGE), (2, LARGE), (3, LARGE), (4, last)] {
        let (filter, data): (&str, Box<dyn Part>) = match (firsts, number) {
            (Firsts::Plain, 1 | 2) => ("", Box::new(Zeros(decoded))),
            (Firsts::Plain, 3) => (
                "/Filter /RunLengthDecode ",
                Box::new(RunLength {
                    runs: decoded.checked_div(RUN)?,
                }),
            ),
            _ => ("/Filter /FlateDecode ", Box::new(Flate { decoded })),
        };
        let kind = if image && number == 1 {
            format!(
                "/Type /XObject /Subtype /Image /Width {IMAGE_SIDE} /Height {IMAGE_SIDE} \
                 /ColorSpace /DeviceGray /BitsPerComponent 8 "
            )
        } else {
            String::new()
        };
        offsets.push(file.text(format!(
            "{number} 0 obj\n<< {kind}{filter}/Length {} >>\nstream\n",
            data.length()?
        ))?);
        let _: u64 = file.push(data)?;
        let _: u64 = file.text("\nendstream\nendobj\n".to_owned())?;
    }
    let (page, count) = if image {
        (
            "7 0 obj\n<< /Type /Page /Parent 6 0 R /Resources << /XObject << /Im1 1 0 R >> >> \
             /Contents [2 0 R 3 0 R 4 0 R 8 0 R] >>\nendobj\n",
            9_u8,
        )
    } else {
        (
            "7 0 obj\n<< /Type /Page /Parent 6 0 R /Contents [1 0 R 2 0 R 3 0 R 4 0 R] >>\nendobj\n",
            8_u8,
        )
    };
    let draw =
        "8 0 obj\n<< /Length 30 >>\nstream\nq 612 0 0 792 0 0 cm /Im1 Do Q\nendstream\nendobj\n";
    for object in [
        "5 0 obj\n<< /Type /Catalog /Pages 6 0 R >>\nendobj\n",
        "6 0 obj\n<< /Type /Pages /Kids [7 0 R] /Count 1 /MediaBox [0 0 612 792] >>\nendobj\n",
        page,
    ]
    .into_iter()
    .chain(image.then_some(draw))
    {
        offsets.push(file.text(object.to_owned())?);
    }
    let mut table = format!("xref\n0 {count}\n0000000000 65535 f\r\n");
    for offset in offsets {
        write!(table, "{offset:010} 00000 n\r\n").ok()?;
    }
    let xref = file.text(table)?;
    let _: u64 = file.text(format!(
        "trailer\n<< /Root 5 0 R /Size {count} >>\nstartxref\n{xref}\n%%EOF\n"
    ))?;
    Some(Case {
        decoded: last,
        file,
        page: 0,
        stream: 4,
    })
}

/// [`LEAVES`] pages in a page tree, then one `FlateDecode` stream of `decoded` bytes that is
/// every page's contents, after `pad` spaces.
fn many_small_objects(pad: u64, decoded: u64) -> Option<Case> {
    small_objects(LEAVES, pad, decoded)
}

/// Writes `byte` into the start of `out`.
fn one(out: &mut [u8], byte: u8) -> Option<usize> {
    *out.first_mut()? = byte;
    Some(1)
}

/// Opens `file` with the default limits, which are above its stream and object count.
///
/// # Errors
///
/// As [`Document::open`]: [`Source::from_read_at`] does not fail.
fn open(file: &Arc<dyn ReadAt>) -> Result<Document, PdfError> {
    let source = Source::from_read_at(file, &ReadAtSourceOptions::default())?;
    Document::open(&source, None, &OpenOptions::default())
}

/// The failure of an offset computation.
fn overflow() -> io::Error {
    io::Error::other("offset overflow")
}

/// A page deep in each file, an image drawn and marked across its middle, redacts
/// (ISO 32000-2:2020, 12.5.6.23).
///
/// # Panics
///
/// If a file cannot be made, the redaction fails or its peak is 0 or over [`REDACT_BOUND`].
#[test]
fn redaction_is_bounded() {
    for case in cases() {
        let measured = case.map(|found| {
            let read_at: Arc<dyn ReadAt> = Arc::new(found.file);
            let mut page = PageOptions::default();
            page.index = found.page;
            let mut mark = AddAnnotationOptions::default();
            mark.kind = AnnotationKind::Redact;
            "#000000".clone_into(&mut mark.color);
            [mark.x, mark.y, mark.width, mark.height] =
                [206.0_f64, 296.0_f64, 200.0_f64, 200.0_f64];
            let mut options = ApplyRedactionsOptions::default();
            options.pages = Some(vec![found.page]);
            let mut image = FileSourceOptions::default();
            image.file = PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../corpus/images/c0-b8.png"
            ));
            let mut drawn = DrawImageOptions::default();
            [drawn.x, drawn.y] = [256.0_f64, 346.0_f64];
            let (result, bytes) = peak(|| -> Result<(), PdfError> {
                let document = open(&read_at)?;
                let marked = document.page(&page)?;
                marked.draw_image(&Source::from_file(&image)?, None, None, &drawn)?;
                drop(marked.add_annotation(None, &mark)?);
                document.apply_redactions(None, &options)
            });
            (result.map_err(|error| error.code()), bytes)
        });
        assert_eq!(
            measured.as_ref().map(|&(result, _)| result),
            Some(Ok(())),
            "redaction"
        );
        bounded(measured.map(|(_, bytes)| bytes), REDACT_BOUND);
    }
}

/// Opens `file` and saves it with `options` to a sink counting its appends: the outcome, the
/// bytes saved and the most bytes held allocated at once.
fn saved_counted(file: Virtual, options: &SaveOptions) -> (Result<(), ErrorCode>, u64, usize) {
    let read_at: Arc<dyn ReadAt> = Arc::new(file);
    let counted = Arc::new(Counted {
        bytes: AtomicU64::new(0),
        only_zeros: AtomicBool::new(true),
    });
    let append: Arc<dyn Append> = Arc::<Counted>::clone(&counted);
    let (result, top) = peak(|| -> Result<(), PdfError> {
        let sink = Sink::from_append(&append, &AppendSinkOptions::default())?;
        drop(open(&read_at)?.save(&sink, None, options)?);
        Ok(())
    });
    (
        result.map_err(|error| error.code()),
        counted.bytes.load(Ordering::Relaxed),
        top,
    )
}

/// The file of [`many_small_objects`] with `pages` pages.
fn small_objects(pages: u64, pad: u64, decoded: u64) -> Option<Case> {
    let tree = Arc::new(Tree::new(pages)?);
    let mut file = Virtual::default();
    let _: u64 = file.text(format!(
        "%PDF-2.0\n{}",
        " ".repeat(usize::try_from(pad).ok()?)
    ))?;
    let leaf_tree = Arc::clone(&tree);
    let leaves = file.push(Box::new(Records {
        count: pages,
        render: Box::new(move |index, line| leaf_tree.leaf(index, line)),
        width: LEAF,
    }))?;
    let node_tree = Arc::clone(&tree);
    let nodes = file.push(Box::new(Records {
        count: tree.nodes()?,
        render: Box::new(move |record, line| node_tree.node(record, line)),
        width: NODE,
    }))?;
    let data = Flate { decoded };
    let stream_number = tree.stream()?;
    let stream = file.text(format!(
        "{stream_number} 0 obj\n<< /Filter /FlateDecode /Length {} >>\nstream\n",
        data.length()?
    ))?;
    let _: u64 = file.push(Box::new(data))?;
    let _: u64 = file.text("\nendstream\nendobj\n".to_owned())?;
    let catalog_number = tree.catalog()?;
    let catalog = file.text(format!(
        "{catalog_number} 0 obj\n<< /Type /Catalog /Pages {} 0 R >>\nendobj\n",
        tree.root()?
    ))?;
    let objects = catalog_number.checked_add(1)?;
    let xref = file.text(format!("xref\n0 {objects}\n"))?;
    let starts = Starts {
        catalog,
        leaves,
        nodes,
        stream,
    };
    let entry_tree = Arc::clone(&tree);
    let _: u64 = file.push(Box::new(Records {
        count: objects,
        render: Box::new(move |number, line| entry(&entry_tree, starts, number, line)),
        width: ENTRY,
    }))?;
    let _: u64 = file.text(format!(
        "trailer\n<< /Root {catalog_number} 0 R /Size {objects} >>\nstartxref\n{xref}\n%%EOF\n"
    ))?;
    Some(Case {
        decoded,
        file,
        page: u32::try_from(pages.checked_sub(1)?).ok()?,
        stream: u32::try_from(stream_number).ok()?,
    })
}

/// Opens `file`, splits it by `options` and saves each part to a sink of its own; the bytes each
/// part saved and the most bytes held allocated at once.
fn split_and_save(file: Virtual, options: &SplitOptions) -> (Result<Vec<u64>, ErrorCode>, usize) {
    let read_at: Arc<dyn ReadAt> = Arc::new(file);
    let (result, top) = peak(|| -> Result<Vec<u64>, PdfError> {
        let parts = open(&read_at)?.split(options)?;
        let mut saved = Vec::new();
        while let Some(part) = parts.next()? {
            let counted = Arc::new(Counted {
                bytes: AtomicU64::new(0),
                only_zeros: AtomicBool::new(true),
            });
            let append: Arc<dyn Append> = Arc::<Counted>::clone(&counted);
            let sink = Sink::from_append(&append, &AppendSinkOptions::default())?;
            drop(part.save(&sink, None, &SaveOptions::default())?);
            saved.push(counted.bytes.load(Ordering::Relaxed));
        }
        Ok(saved)
    });
    (result.map_err(|error| error.code()), top)
}

/// The file of a few large streams split into its one page and saved keeps every stream's stored
/// bytes (ISO 32000-2:2020, 7.3.8.1).
#[test]
fn split_and_save_few_large_streams_is_bounded() {
    let case = fit(&few_large_streams, 1 << 28);
    let floors = case.as_ref().and_then(|found| {
        [LARGE, LARGE, LARGE, found.decoded]
            .into_iter()
            .try_fold(0_u64, |sum, decoded| {
                sum.checked_add(Flate { decoded }.length()?)
            })
            .map(|streams| vec![streams])
    });
    let mut options = SplitOptions::default();
    options.by = SplitBy::Pages;
    options.count = 1;
    bounded_parts(
        case.map(|found| split_and_save(found.file, &options)),
        floors,
        LARGE_SPLIT_BOUND,
    );
}

/// The file of millions of small objects split in two halves and saved gives each part its pages
/// and the stream that is their contents (ISO 32000-2:2020, 7.3.8.1, 7.7.3.3).
#[test]
fn split_and_save_many_small_objects_is_bounded() {
    let case = fit(&many_small_objects, 1 << 26);
    let half = LEAVES.checked_div(2);
    let floors = case.as_ref().and_then(|found| {
        let stream = Flate {
            decoded: found.decoded,
        }
        .length()?;
        let page = u64::try_from(PAGE_OBJECT.len()).ok()?;
        [half?, LEAVES.checked_sub(half?)?]
            .into_iter()
            .map(|pages| pages.checked_mul(page)?.checked_add(stream))
            .collect()
    });
    let mut options = SplitOptions::default();
    options.by = SplitBy::Ranges;
    options.starts = half
        .and_then(|start| u32::try_from(start).ok())
        .map_or_else(Vec::new, |start| vec![0, start]);
    bounded_parts(
        case.map(|found| split_and_save(found.file, &options)),
        floors,
        SMALL_SPLIT_BOUND,
    );
}

/// A page tree root in an object stream whose `Kids` holds 20,000 references, more than the
/// file's objects, fails as malformed without holding them (ISO 32000-2:2020, 7.5.7, 7.7.3.2).
///
/// # Panics
///
/// Unless the split fails with [`ErrorCode::Malformed`] at a peak of 1 to [`PACKED_KIDS_BOUND`]
/// bytes.
#[test]
fn split_of_more_packed_kids_than_objects_is_bounded() {
    let mut file = FileSourceOptions::default();
    file.file = PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../corpus/split/packed-kids.pdf"
    ));
    let mut options = SplitOptions::default();
    options.by = SplitBy::Pages;
    options.count = 1;
    let (result, top) = peak(|| -> Result<(), PdfError> {
        let source = Source::from_file(&file)?;
        drop(Document::open(&source, None, &OpenOptions::default())?.split(&options)?);
        Ok(())
    });
    assert_eq!(
        result.map_err(|error| error.code()),
        Err(ErrorCode::Malformed)
    );
    bounded(Some(top), PACKED_KIDS_BOUND);
}

/// A large `FlateDecode` stream deep in each file decodes to a sink (ISO 32000-2:2020, 7.4.4;
/// RFC 1950; RFC 1951, 3.2.4).
///
/// # Panics
///
/// If a file cannot be made, decoding fails or gives other bytes than the stream's zeros, or its
/// peak is 0 or over [`STREAM_BOUND`].
#[test]
fn stream_data_is_bounded() {
    for case in cases() {
        let counted = Arc::new(Counted {
            bytes: AtomicU64::new(0),
            only_zeros: AtomicBool::new(true),
        });
        let measured = case.map(|found| {
            let read_at: Arc<dyn ReadAt> = Arc::new(found.file);
            let append: Arc<dyn Append> = Arc::<Counted>::clone(&counted);
            let mut id = ObjectId::default();
            id.number = found.stream;
            let mut options = StreamDataOptions::default();
            options.decode = true;
            options.id = id;
            let (result, bytes) = peak(|| -> Result<(), PdfError> {
                let sink = Sink::from_append(&append, &AppendSinkOptions::default())?;
                open(&read_at)?.stream_data(&sink, &options)
            });
            (result.map_err(|error| error.code()), found.decoded, bytes)
        });
        assert_eq!(
            measured
                .as_ref()
                .map(|&(result, decoded, _)| (result, decoded)),
            Some((Ok(()), counted.bytes.load(Ordering::Relaxed))),
            "decoded bytes"
        );
        assert!(counted.only_zeros.load(Ordering::Relaxed), "decoded data");
        bounded(measured.map(|(_, _, bytes)| bytes), STREAM_BOUND);
    }
}

/// Writes up to `available` zeros into the start of `out`.
fn zeros(out: &mut [u8], available: u64) -> Option<usize> {
    let count = usize::try_from(available).map_or(out.len(), |limit| limit.min(out.len()));
    out.get_mut(..count)?.fill(0);
    Some(count)
}
