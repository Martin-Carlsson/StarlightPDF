//! Making sources and opening them.

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;
use core::mem;
use core::sync::atomic::{AtomicUsize, Ordering};
use std::fs;
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::sync::Mutex;

use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{CreateOptions, Document, OpenOptions, PageOptions};
use starlightpdf::drawing::DrawImageOptions;
use starlightpdf::images::image_frames;
use starlightpdf::input::{
    BytesSourceOptions, FileSourceOptions, ReadAt, ReadAtSourceOptions, Source,
};
use starlightpdf::page::{Boundary, BoundaryOptions, Rect};
use starlightpdf::{ErrorCode, PdfError};

/// The corpus directory of header files.
const CORPUS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/corpus/header");

/// 1 GiB.
const GIB: usize = 0x4000_0000;

/// A valid header (ISO 32000-2:2020, 7.5.2).
const HEADER: &[u8] = b"%PDF-2.0\n";

/// Most bytes open may be served of a 1 GiB file whose header, objects, table and trailer lie in
/// its first and last 4 KiB: each of those ends served at most twice. A rebuild reads it all.
const SERVED_BOUND: usize = 0x4000;

/// Most bytes `Trickle` serves per read.
const TRICKLE: usize = 7;

/// Each page's media and crop boxes.
type Boxes = Vec<[Rect; 2]>;

/// Fails every read.
struct Failing;

impl ReadAt for Failing {
    fn read_at(&self, _offset: u64, _buffer: &mut [u8]) -> io::Result<usize> {
        Err(ErrorKind::TimedOut.into())
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(GIB).map_err(io::Error::other)
    }
}

/// An error's code and I/O cause.
type Failure = (ErrorCode, Option<ErrorKind>);

/// `HEADER`, zeros, then `tail` ending at `size`; counts the bytes it serves.
struct Header {
    /// Bytes served so far.
    served: AtomicUsize,
    /// The reported size.
    size: usize,
    /// The last bytes.
    tail: Vec<u8>,
}

impl ReadAt for Header {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let count = self.size.saturating_sub(start).min(buffer.len());
        let tail_at = self.size.saturating_sub(self.tail.len());
        for (byte, position) in buffer.iter_mut().take(count).zip(start..) {
            *byte = position
                .checked_sub(tail_at)
                .map_or_else(|| HEADER.get(position), |at| self.tail.get(at))
                .copied()
                .unwrap_or_default();
        }
        let _previous = self.served.fetch_add(count, Ordering::Relaxed);
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.size).map_err(io::Error::other)
    }
}

/// A `valid` source whose first read opens each of `opens` and keeps the codes.
struct Nesting {
    /// The data.
    data: Header,
    /// The sources to open, taken by the first read.
    opens: Mutex<Vec<Source>>,
    /// Per source opened, its failure.
    outcomes: Mutex<Vec<Result<(), ErrorCode>>>,
}

impl ReadAt for Nesting {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let opens = self
            .opens
            .lock()
            .map_or_else(|_| Vec::new(), |mut held| mem::take(&mut *held));
        for source in opens {
            let outcome = Document::open(&source, None, &OpenOptions::default())
                .map(drop)
                .map_err(|error| error.code());
            if let Ok(mut held) = self.outcomes.lock() {
                held.push(outcome);
            }
        }
        self.data.read_at(offset, buffer)
    }

    fn size(&self) -> io::Result<u64> {
        self.data.size()
    }
}

/// `bytes`, at most `TRICKLE` per read, reporting `extra` bytes past them.
struct Trickle {
    /// The data.
    bytes: Vec<u8>,
    /// Bytes reported past the data.
    extra: u64,
}

impl ReadAt for Trickle {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let rest = usize::try_from(offset)
            .ok()
            .and_then(|start| self.bytes.get(start..))
            .unwrap_or_default();
        let count = rest.len().min(buffer.len()).min(TRICKLE);
        buffer
            .iter_mut()
            .zip(rest)
            .take(count)
            .for_each(|(byte, served)| *byte = *served);
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.bytes.len())
            .map_err(io::Error::other)?
            .checked_add(self.extra)
            .ok_or_else(|| io::Error::other("size"))
    }
}

/// Each page's media and crop boxes in `source`; the code of a failure.
///
/// # Errors
///
/// The code of the first call that fails.
fn boxes(source: &Source) -> Result<Boxes, ErrorCode> {
    let boxed = || -> Result<Boxes, PdfError> {
        let document = Document::open(source, None, &OpenOptions::default())?;
        let mut all = Vec::new();
        for index in 0..document.page_count()? {
            let mut chosen = PageOptions::default();
            chosen.index = index;
            let page = document.page(&chosen)?;
            let [mut media, crop] = [BoundaryOptions::default(); 2];
            media.kind = Boundary::Media;
            all.push([page.boundary(&media)?, page.boundary(&crop)?]);
        }
        Ok(all)
    };
    boxed().map_err(|error| error.code())
}

/// Drawing an image from a forward-only source fails `NotSeekable`.
///
/// # Panics
///
/// If the code differs.
#[test]
fn draw_image_from_a_forward_only_source_fails_not_seekable() {
    let drawn = forward_only().and_then(|image| {
        let document = Document::create(None, &CreateOptions::default())?;
        let page = document.insert_blank_page(&InsertBlankPageOptions::default())?;
        page.draw_image(&image, None, None, &DrawImageOptions::default())
    });
    assert_eq!(
        drawn.map_err(|error| error.code()),
        Err(ErrorCode::NotSeekable),
        "draw_image"
    );
}

/// Drawing another frame than the first from a forward-only source fails `InvalidArgument`, as it cannot be a TIFF's.
///
/// # Panics
///
/// If the code differs.
#[test]
fn draw_image_of_a_later_frame_from_a_forward_only_source_fails_invalid_argument() {
    let mut options = DrawImageOptions::default();
    options.frame = 1;
    let drawn = forward_only().and_then(|image| {
        let document = Document::create(None, &CreateOptions::default())?;
        let page = document.insert_blank_page(&InsertBlankPageOptions::default())?;
        page.draw_image(&image, None, None, &options)
    });
    assert_eq!(
        drawn.map_err(|error| error.code()),
        Err(ErrorCode::InvalidArgument),
        "draw_image"
    );
}

/// A forward-only source that cannot be read.
///
/// # Errors
///
/// As [`Source::from_read_at`].
fn forward_only() -> Result<Source, PdfError> {
    let read_at: Arc<dyn ReadAt> = Arc::new(Failing);
    let mut options = ReadAtSourceOptions::default();
    options.forward_only = true;
    Source::from_read_at(&read_at, &options)
}

/// A `Header` reporting `size`, without a tail.
const fn header(size: usize) -> Header {
    Header {
        served: AtomicUsize::new(0),
        size,
        tail: Vec::new(),
    }
}

/// Reading the frames of a forward-only source fails `NotSeekable`, naming the read.
///
/// # Panics
///
/// If the code or operation differs.
#[test]
fn image_frames_of_a_forward_only_source_fails_not_seekable() {
    let read = forward_only().and_then(|image| image_frames(&image));
    assert_eq!(
        read.map(|frames| frames.count())
            .map_err(|error| (error.code(), error.operation())),
        Err((ErrorCode::NotSeekable, "image_frames")),
        "code and operation"
    );
}

/// Opens a made source without a policy; per step, the failure.
///
/// # Errors
///
/// The code and I/O cause with which `made` failed.
fn open(made: Result<Source, PdfError>) -> Result<Result<(), Failure>, Failure> {
    made.map_err(|error| (error.code(), error.io_cause()))
        .map(|source| {
            Document::open(&source, None, &OpenOptions::default())
                .map(drop)
                .map_err(|error| (error.code(), error.io_cause()))
        })
}

/// Opening a 1 GiB source does not read its body.
///
/// # Panics
///
/// If opening fails or over `SERVED_BOUND` bytes are served.
#[test]
fn open_does_not_read_the_body_of_a_1_gib_source() {
    let counted = Arc::new(valid(GIB));
    let read_at: Arc<dyn ReadAt> = Arc::<Header>::clone(&counted);
    assert_eq!(
        open(Source::from_read_at(
            &read_at,
            &ReadAtSourceOptions::default()
        )),
        Ok(Ok(())),
        "open"
    );
    let served = counted.served.load(Ordering::Relaxed);
    assert!(served <= SERVED_BOUND, "served {served} bytes");
}

/// Opening fails with the cause of a failed read.
///
/// # Panics
///
/// If opening does not fail `Io` with `TimedOut`.
#[test]
fn open_fails_with_the_cause_of_a_failed_read() {
    let read_at: Arc<dyn ReadAt> = Arc::new(Failing);
    assert_eq!(
        open(Source::from_read_at(
            &read_at,
            &ReadAtSourceOptions::default()
        )),
        Ok(Err((ErrorCode::Io, Some(ErrorKind::TimedOut)))),
        "open"
    );
}

/// Opening a forward-only source without a policy fails `NotSeekable`.
///
/// # Panics
///
/// If opening does not fail `NotSeekable`.
#[test]
fn open_forward_only_without_policy_fails_not_seekable() {
    let read_at: Arc<dyn ReadAt> = Arc::new(header(HEADER.len()));
    let mut options = ReadAtSourceOptions::default();
    options.forward_only = true;
    assert_eq!(
        open(Source::from_read_at(&read_at, &options))
            .map(|opened| opened.map_err(|(code, _)| code)),
        Ok(Err(ErrorCode::NotSeekable)),
        "open"
    );
}

/// A read may open other sources, nested three deep; opening one whose read is in progress on
/// this thread fails `Busy`, as it would wait for itself, also after a nested read returned.
///
/// # Panics
///
/// If a source cannot be made or an outcome differs.
#[test]
fn open_from_a_read_fails_busy_only_for_sources_being_read() {
    let levels = [(); 3].map(|()| {
        Arc::new(Nesting {
            data: valid(0x1000),
            opens: Mutex::new(Vec::new()),
            outcomes: Mutex::new(Vec::new()),
        })
    });
    let sources = levels
        .iter()
        .filter_map(|level| {
            let read_at: Arc<dyn ReadAt> = Arc::<Nesting>::clone(level);
            Source::from_read_at(&read_at, &ReadAtSourceOptions::default()).ok()
        })
        .collect::<Vec<_>>();
    let opens = [vec![1], vec![2, 0], vec![0, 1]];
    for (level, indexes) in levels.iter().zip(opens) {
        let picked = indexes
            .iter()
            .filter_map(|&index| sources.get(index).cloned());
        if let Ok(mut held) = level.opens.lock() {
            held.extend(picked);
        }
    }
    assert_eq!(
        sources.first().map(|source| {
            Document::open(source, None, &OpenOptions::default())
                .map(drop)
                .map_err(|error| error.code())
        }),
        Some(Ok(())),
        "outermost"
    );
    assert_eq!(
        levels.map(|level| level.outcomes.lock().map(|held| held.clone()).ok()),
        [
            Some(vec![Ok(())]),
            Some(vec![Ok(()), Err(ErrorCode::Busy)]),
            Some(vec![Err(ErrorCode::Busy), Err(ErrorCode::Busy)])
        ],
        "outcomes"
    );
}

/// A `ReadAt` may serve fewer bytes than asked (`ReadAt::read_at`): reads in pieces give the
/// same pages as one.
///
/// Also where the size claims 1 KiB more, as of a file cut after it was measured: the data is
/// intact, so repair (ISO 32000-2:2020, 7.5.4) finds every object.
///
/// # Panics
///
/// If a read fails, finds no page or the pages differ.
#[test]
fn short_reads_give_the_same_pages() {
    for extra in [0, 1024] {
        let found = trickled(extra).map_err(|error| error.to_string());
        assert!(
            matches!(&found, Ok([Ok(whole), Ok(pieces)]) if !whole.is_empty() && whole == pieces),
            "{extra} bytes past the data: {found:?}"
        );
    }
}

/// A source over a missing file fails `Io` with `NotFound`.
///
/// # Panics
///
/// If the code or cause differs.
#[test]
fn source_over_missing_file_fails_with_io_not_found() {
    let mut options = FileSourceOptions::default();
    options.file = PathBuf::from(format!("{CORPUS}/missing.pdf"));
    assert_eq!(
        open(Source::from_file(&options)),
        Err((ErrorCode::Io, Some(ErrorKind::NotFound))),
        "source"
    );
}

/// The boxes of `pages/nested-tree.pdf` from its bytes, and through `Trickle` reporting `extra`
/// bytes past them.
///
/// # Errors
///
/// If the file cannot be read.
fn trickled(extra: u64) -> Result<[Result<Boxes, ErrorCode>; 2], Box<dyn Error>> {
    let bytes = fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../tests/corpus/pages/nested-tree.pdf"
    ))?;
    let mut whole = BytesSourceOptions::default();
    whole.bytes = Arc::new(bytes.clone());
    let read_at: Arc<dyn ReadAt> = Arc::new(Trickle { bytes, extra });
    Ok([
        boxes(&Source::from_bytes(&whole)?),
        boxes(&Source::from_read_at(
            &read_at,
            &ReadAtSourceOptions::default(),
        )?),
    ])
}

/// A `Header` of `size` bytes ending in a one-page PDF's objects, cross-reference table and
/// trailer (ISO 32000-2:2020, 7.5.4, 7.5.5).
fn valid(size: usize) -> Header {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << >> >>",
    ];
    // Every offset, `startxref`'s too, is zero-padded, so the length does not depend on `start`.
    let lay = |start: usize| {
        let mut laid = Vec::new();
        let mut entries = b"0000000000 65535 f\r\n".to_vec();
        for (number, object) in (1_u32..).zip(objects) {
            let at = start.saturating_add(laid.len());
            entries.extend_from_slice(format!("{at:010} 00000 n\r\n").as_bytes());
            laid.extend_from_slice(format!("{number} 0 obj\n{object}\nendobj\n").as_bytes());
        }
        let xref = start.saturating_add(laid.len());
        laid.extend_from_slice(b"xref\n0 4\n");
        laid.extend_from_slice(&entries);
        laid.extend_from_slice(
            format!("trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{xref:010}\n%%EOF\n")
                .as_bytes(),
        );
        laid
    };
    Header {
        served: AtomicUsize::new(0),
        size,
        tail: lay(size.saturating_sub(lay(0).len())),
    }
}
