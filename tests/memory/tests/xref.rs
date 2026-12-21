//! Rereads of cross-reference streams (ISO 32000-2:2020, 7.5.8).

extern crate alloc;

use alloc::sync::Arc;
use core::fmt::Write as _;
use core::ops::Range;
use core::sync::atomic::{AtomicU64, Ordering};
use std::io;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Barrier, Mutex, OnceLock, PoisonError};
use std::thread::{self, ThreadId};

use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::limits::ResourcePolicy;
use starlightpdf::objects::ObjectOptions;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::{ErrorCode, PdfError};
use starlightpdf_memory::{
    Made, adler_run, adler_value, dropped, peak, policy, retained, stored_lengths, zlib_repeated,
};

/// The decoded size of [`single`]'s stream of [`INTEGERS`]: 40,006 entries of 6 bytes.
const DECODED: u64 = 240_036;

/// Zero bytes [`decoding_stops_at_the_declared_entries`]'s stream decodes to past its entries: four times [`ROOM`].
const EXCESS: usize = 0x10_0000;

/// One-integer objects of [`decoding_stops_at_the_declared_entries`]'s and
/// [`section_reads_at_a_limit_of_its_decoded_size`]'s files.
const FEW: usize = 1_000;

/// The first object [`long_file`]'s lookups look up.
const FIRST: u32 = 1_000;

/// Spaces of each of [`hybrid_with_a_wrong_entry`]'s runs: 128 KiB, past any read but a scan of the whole file.
const HALF: usize = 0x2_0000;

/// The first integer object: before it, free object 0, the catalog, page tree, page and the array of the integers.
const HEAD: usize = 5;

/// One-integer objects of the long files, objects [`HEAD`] on.
const INTEGERS: usize = 40_000;

/// A decoded limit of 64 MiB, past [`long_file`]'s older section of 40 MiB.
const LIMIT: u64 = 0x400_0000;

/// Objects [`long_file`]'s older section lists: 40 MiB of 7-byte entries.
const LONG: u64 = 5_999_997;

/// Lookups of objects of a section past the room.
const LOOKUPS: usize = 100;

/// Bytes of a held stream's data two of the source's reads of nearby objects may touch.
const NEARBY: u64 = 0x2000;

/// Times the data of a cross-reference stream may be read from the source.
const READS: u64 = 4;

/// A decoded limit of 256 KiB, past [`DECODED`].
const ROOM: u64 = 0x4_0000;

/// A decoded limit of 32 MiB, short of [`long_file`]'s older section.
const SHORT: u64 = 0x200_0000;

/// One-integer objects of [`section_past_the_room_fails_limit_exceeded`]'s file: two sections of 25,001 entries.
const SPLIT: usize = 49_995;

/// Threads looking up objects at once.
const THREADS: usize = 4;

/// A file's bytes, failing a read once more than allowed of a watched range was read.
struct Counting {
    /// The file.
    bytes: Vec<u8>,
    /// The ranges watched.
    watched: Vec<Watched>,
}

impl Counting {
    /// `bytes`, each of `ranges` readable [`READS`] times.
    fn new(bytes: Vec<u8>, ranges: &[Range<u64>]) -> Arc<Self> {
        let watched = ranges
            .iter()
            .map(|range| Watched {
                most: AtomicU64::new(range.end.saturating_sub(range.start).saturating_mul(READS)),
                range: range.clone(),
                read: AtomicU64::new(0),
            })
            .collect();
        Arc::new(Self { bytes, watched })
    }

    /// Bytes read and allowed per range.
    fn reads(&self) -> Reads {
        self.watched
            .iter()
            .map(|watched| {
                (
                    watched.read.load(Ordering::Relaxed),
                    watched.most.load(Ordering::Relaxed),
                )
            })
            .collect()
    }

    /// Starts counting again, `most` bytes allowed per range.
    fn reset(&self, most: u64) {
        for watched in &self.watched {
            watched.read.store(0, Ordering::Relaxed);
            watched.most.store(most, Ordering::Relaxed);
        }
    }
}

impl ReadAt for Counting {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let count = copy_at(&self.bytes, offset, buffer)?;
        let end = offset.saturating_add(u64::try_from(count).map_err(io::Error::other)?);
        for watched in &self.watched {
            let within = end
                .min(watched.range.end)
                .saturating_sub(offset.max(watched.range.start));
            let read = watched
                .read
                .fetch_add(within, Ordering::Relaxed)
                .saturating_add(within);
            if read > watched.most.load(Ordering::Relaxed) {
                return Err(io::Error::other("a cross-reference stream read too often"));
            }
        }
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.bytes.len()).map_err(io::Error::other)
    }
}

/// Ends a thread's part in a [`Relay`], however it ends: a read not yet held is no longer waited for, a held one
/// goes on.
struct Ending<'relay>(&'relay Relay);

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        drop(taken(&self.0.parked));
        drop(taken(&self.0.release));
    }
}

/// A file's bytes, holding each thread's first read within a range, once [`Gate::barrier`] is set, until it lets all
/// through.
struct Gate {
    /// Where threads wait.
    barrier: OnceLock<Barrier>,
    /// The file.
    bytes: Vec<u8>,
    /// Threads that have waited.
    passed: Mutex<Vec<ThreadId>>,
    /// The range.
    range: Range<u64>,
}

impl ReadAt for Gate {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let count = copy_at(&self.bytes, offset, buffer)?;
        let end = offset.saturating_add(u64::try_from(count).map_err(io::Error::other)?);
        if let Some(barrier) = self.barrier.get()
            && offset < self.range.end
            && self.range.start < end
        {
            let me = thread::current().id();
            let first = {
                let mut passed = self
                    .passed
                    .lock()
                    .map_err(|error| io::Error::other(error.to_string()))?;
                let first = !passed.contains(&me);
                if first {
                    passed.push(me);
                }
                first
            };
            if first {
                let _waited = barrier.wait();
            }
        }
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.bytes.len()).map_err(io::Error::other)
    }
}

/// Whether a read was held, then whether a save kept an object and a lookup's [`Outcome`], each `None` if its thread
/// panicked.
type Held = (bool, Option<Result<bool, ErrorCode>>, Option<Outcome>);

/// Each thread's [`Outcome`], and the most bytes they allocated at once together.
type Lookups = (Vec<Outcome>, usize);

/// A lookup's text or error code.
type Outcome = Result<String, ErrorCode>;

/// Bytes read and allowed per watched range.
type Reads = Vec<(u64, u64)>;

/// A file's bytes, holding the first read within `data`, once armed, until a read within `scan`.
struct Relay {
    /// The file.
    bytes: Vec<u8>,
    /// The range held.
    data: Range<u64>,
    /// Told once the read is held; dropped once a thread ends.
    parked: Mutex<Option<Sender<()>>>,
    /// Dropped to let the held read go on.
    release: Mutex<Option<Sender<()>>>,
    /// The range that lets it go on.
    scan: Range<u64>,
    /// Where the held read waits, taken by it.
    waiting: Mutex<Option<Receiver<()>>>,
}

impl ReadAt for Relay {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let count = copy_at(&self.bytes, offset, buffer)?;
        let end = offset.saturating_add(u64::try_from(count).map_err(io::Error::other)?);
        if offset < self.scan.end && self.scan.start < end {
            drop(taken(&self.release));
        }
        if offset < self.data.end
            && self.data.start < end
            && let Some(waiting) = taken(&self.waiting)
        {
            if let Some(parked) = taken(&self.parked) {
                let _told = parked.send(());
            }
            let _released = waiting.recv();
        }
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.bytes.len()).map_err(io::Error::other)
    }
}

/// A range of a file and the bytes read within it.
struct Watched {
    /// The most bytes that may be read within it.
    most: AtomicU64,
    /// The range.
    range: Range<u64>,
    /// Bytes read within it.
    read: AtomicU64,
}

/// Puts `value` in `slot`.
fn arm<T>(slot: &Mutex<Option<T>>, value: T) {
    *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(value);
}

/// A PDF 1.7 file of a catalog, one page and an array, object 4, of `integers` objects, [`HEAD`] on, each holding
/// its own number (ISO 32000-2:2020, 7.7.2), and each object's offset by number.
///
/// # Errors
///
/// Never in practice: if an object number has no offset slot.
fn body(integers: usize) -> Made<(Vec<u8>, Vec<Option<usize>>)> {
    let end = HEAD.saturating_add(integers);
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut offsets = vec![None; end];
    let mut listed = String::new();
    for number in HEAD..end {
        write!(listed, " {number} 0 R")?;
    }
    let heads = [
        String::from("<< /Type /Catalog /Pages 2 0 R /Integers 4 0 R >>"),
        String::from("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        String::from("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >>"),
        format!("[{listed} ]"),
    ];
    for (number, text) in (1..).zip(heads) {
        put(&mut file, &mut offsets, number, &text)?;
    }
    for number in HEAD..end {
        put(&mut file, &mut offsets, number, &number.to_string())?;
    }
    Ok((file, offsets))
}

/// [`body`] of `integers` behind two streams of about half the objects each, the newer naming the older along `Prev`.
///
/// The file, the older's then the newer's data and the objects (ISO 32000-2:2020, 7.5.6, 7.5.8.2).
///
/// # Errors
///
/// If an offset passes `u32`.
fn chained_file(integers: usize) -> Made<(Vec<u8>, [Range<u64>; 2], usize)> {
    let (mut file, mut offsets) = body(integers)?;
    let older = offsets.len();
    let newer = older.saturating_add(1);
    let size = newer.saturating_add(1);
    let middle = size.checked_div(2).ok_or("a middle")?;
    let (prev, first) = section(
        &mut file,
        &offsets,
        (older, middle),
        &[(0, middle)],
        ("", 0),
    )?;
    offsets.push(Some(prev));
    let (start, second) = section(
        &mut file,
        &offsets,
        (newer, size),
        &[(middle, size.saturating_sub(middle))],
        (&format!(" /Prev {prev}"), 0),
    )?;
    file.extend_from_slice(format!("startxref\n{start}\n%%EOF\n").as_bytes());
    Ok((file, [first, second], size))
}

/// Each of two long streams along one `Prev` chain is read at most [`READS`] times: neither rereads the other
/// (ISO 32000-2:2020, 7.5.6, 7.5.8).
///
/// # Panics
///
/// Unless every object reads with each stream read at most [`READS`] times.
#[test]
fn chained_streams_do_not_reread_each_other() {
    let found = chained_file(INTEGERS).and_then(|(file, data, size)| read_file(file, &data, size));
    assert!(
        within(&found),
        "bytes read and allowed per stream {found:?}"
    );
}

/// Four threads at once, each looking up its object of [`long_file`] under a decoded limit of [`LIMIT`], each get it
/// and allocate at most [`LIMIT`] together (ISO 32000-2:2020, 7.5.8).
///
/// # Panics
///
/// Unless each thread gets its object, allocating at most [`LIMIT`] together.
#[test]
fn concurrent_lookups_of_a_long_older_section_stay_within_the_decoded_limit() {
    let found = long_file()
        .and_then(|(file, data)| lookups(&file, &data, LIMIT, (FIRST, THREADS)))
        .map_err(|error| error.to_string());
    assert!(
        matches!(
            &found,
            Ok((outcomes, held)) if outcomes
                .iter()
                .cloned()
                .eq((FIRST..).take(THREADS).map(|number| Ok(number.to_string())))
                && u64::try_from(*held).is_ok_and(|bytes| bytes <= LIMIT)
        ),
        "outcomes and bytes allocated {found:?}"
    );
}

/// Four threads at once, each looking up its object of [`long_file`] under a decoded limit of [`SHORT`], each fail
/// `LimitExceeded` (ISO 32000-2:2020, 7.5.8).
///
/// # Panics
///
/// Unless each thread fails `LimitExceeded`.
#[test]
fn concurrent_lookups_past_the_decoded_limit_each_fail_limit_exceeded() {
    let found = long_file()
        .and_then(|(file, data)| lookups(&file, &data, SHORT, (FIRST, THREADS)))
        .map_err(|error| error.to_string());
    assert!(
        matches!(
            &found,
            Ok((outcomes, _)) if outcomes.len() == THREADS
                && outcomes.iter().all(|outcome| *outcome == Err(ErrorCode::LimitExceeded))
        ),
        "outcomes and bytes allocated {found:?}"
    );
}

/// Copies `bytes` from `offset` into `buffer`; the count copied.
///
/// # Errors
///
/// Never in practice: if a range is out of bounds.
fn copy_at(bytes: &[u8], offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
    let rest = usize::try_from(offset)
        .ok()
        .and_then(|start| bytes.get(start..))
        .unwrap_or_default();
    let count = rest.len().min(buffer.len());
    let none = || io::Error::other("a range");
    buffer
        .get_mut(..count)
        .ok_or_else(none)?
        .copy_from_slice(rest.get(..count).ok_or_else(none)?);
    Ok(count)
}

/// A stream whose data decodes [`EXCESS`] bytes past its entries, more than the decoded limit of [`ROOM`], is decoded
/// no further than its entries, which `Size` and `W` declare.
///
/// Every object reads (ISO 32000-2:2020, 7.5.8.2).
///
/// # Panics
///
/// Unless every object reads.
#[test]
fn decoding_stops_at_the_declared_entries() {
    let found = (|| -> Made<()> {
        let (file, data, size) = single(FEW, EXCESS)?;
        let counting = Counting::new(file, &[data]);
        let document = open(&counting, Some(&policy(ROOM)?))?;
        read_all(&document, size, FEW)
    })()
    .map_err(|error| error.to_string());
    assert!(matches!(found, Ok(())), "outcome {found:?}");
}

/// Under a decoded limit of [`ROOM`], reading every object of [`single`]'s file leaves at most [`ROOM`] held.
///
/// The section held counts against that room; reading them again reads no more of the stream than [`NEARBY`]: it
/// stays held (ISO 32000-2:2020, 7.5.8).
///
/// # Panics
///
/// Unless every object reads twice, holding at most [`ROOM`], the second time within [`NEARBY`].
#[test]
fn held_section_counts_against_the_room_and_stays_held() {
    let found = (|| -> Made<(u64, Reads, Reads)> {
        let (file, data, size) = single(INTEGERS, 0)?;
        let counting = Counting::new(file, &[data]);
        let document = open(&counting, Some(&policy(ROOM)?))?;
        let (first, held) = retained(|| read_all(&document, size, INTEGERS));
        first?;
        let once = counting.reads();
        counting.reset(NEARBY);
        read_all(&document, size, INTEGERS)?;
        Ok((u64::try_from(held)?, once, counting.reads()))
    })();
    assert!(
        matches!(
            &found,
            Ok((held, _, again)) if *held <= ROOM && again.iter().all(|&(read, most)| read <= most)
        ),
        "bytes held, then read and allowed on each pass {found:?}"
    );
}

/// [`body`] of [`INTEGERS`] behind a hybrid file's table, of object 0 only, whose trailer's `XRefStm` names a stream
/// of every object: the file, the stream's data and the objects (ISO 32000-2:2020, 7.5.4, 7.5.8.4).
///
/// # Errors
///
/// If an offset passes `u32`.
fn hybrid_file() -> Made<(Vec<u8>, Range<u64>, usize)> {
    let (mut file, offsets) = body(INTEGERS)?;
    let number = offsets.len();
    let size = number.saturating_add(1);
    let (stream, data) = section(&mut file, &offsets, (number, size), &[(0, size)], ("", 0))?;
    let table = file.len();
    file.extend_from_slice(
        format!(
            "xref\n0 1\n0000000000 65535 f\r\ntrailer\n<< /Size {size} /Root 1 0 R /XRefStm {stream} >>\nstartxref\n\
             {table}\n%%EOF\n"
        )
        .as_bytes(),
    );
    Ok((file, data, size))
}

/// The same holds for a hybrid file's `XRefStm` stream (ISO 32000-2:2020, 7.5.8.4).
///
/// # Panics
///
/// Unless every object reads with the stream read at most [`READS`] times.
#[test]
fn hybrid_stream_is_read_a_bounded_number_of_times() {
    let found = hybrid_file().and_then(|(file, data, size)| read_file(file, &[data], size));
    assert!(within(&found), "bytes read and allowed {found:?}");
}

/// A hybrid file whose table marks object 5 free and gives object 3 object 1's offset, its `XRefStm` listing 5 in
/// object stream 4 (ISO 32000-2:2020, 7.5.4, 7.5.7, 7.5.8.4).
///
/// The catalog's `Five` is object 5, `(five)`; object 3, `(three)`, is unreachable. [`HALF`] spaces lie before the
/// stream and twice that after it. The file, the stream's data and the middle byte of the spaces after it.
///
/// # Errors
///
/// Never in practice: if an object number has no offset slot.
fn hybrid_with_a_wrong_entry() -> Made<(Vec<u8>, Range<u64>, Range<u64>)> {
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut offsets = vec![None; 8];
    put(
        &mut file,
        &mut offsets,
        1,
        "<< /Type /Catalog /Pages 2 0 R /Five 5 0 R >>",
    )?;
    put(
        &mut file,
        &mut offsets,
        2,
        "<< /Type /Pages /Kids [7 0 R] /Count 1 >>",
    )?;
    put(&mut file, &mut offsets, 3, "(three)")?;
    put(
        &mut file,
        &mut offsets,
        4,
        "<< /Type /ObjStm /N 1 /First 4 /Length 10 >>\nstream\n5 0 (five)\nendstream",
    )?;
    put(
        &mut file,
        &mut offsets,
        7,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >>",
    )?;
    file.resize(file.len().saturating_add(HALF), b' ');
    let stream = file.len();
    file.extend_from_slice(
        b"6 0 obj\n<< /Type /XRef /Size 8 /W [1 4 2] /Index [5 1] /Length 7 >>\nstream\n",
    );
    let begin = u64::try_from(file.len())?;
    file.extend_from_slice(&[2, 0, 0, 0, 4, 0, 0]);
    let data = begin..u64::try_from(file.len())?;
    file.extend_from_slice(b"\nendstream\nendobj\n");
    file.resize(file.len().saturating_add(HALF), b' ');
    let middle = u64::try_from(file.len())?;
    file.resize(file.len().saturating_add(HALF), b' ');
    let at = |number: usize| offsets.get(number).copied().flatten().ok_or("an offset");
    let (one, two, four, seven) = (at(1)?, at(2)?, at(4)?, at(7)?);
    let table = file.len();
    file.extend_from_slice(
        format!(
            "xref\n0 8\n0000000000 65535 f\r\n{one:010} 00000 n\r\n{two:010} 00000 n\r\n{one:010} 00000 n\r\n\
             {four:010} 00000 n\r\n0000000000 00001 f\r\n{stream:010} 00000 n\r\n{seven:010} 00000 n\r\ntrailer\n<< /Size 8 /Root 1 0 R \
             /XRefStm {stream} >>\nstartxref\n{table}\n%%EOF\n"
        )
        .as_bytes(),
    );
    Ok((file, data, middle..middle.saturating_add(1)))
}

/// Looking up object [`FIRST`] of [`long_file`] under a decoded limit of [`LIMIT`] gets it and allocates at most
/// [`LIMIT`] (ISO 32000-2:2020, 7.5.8).
///
/// # Panics
///
/// Unless the lookup gets the object, allocating at most [`LIMIT`].
#[test]
fn lone_lookup_of_a_long_older_section_stays_within_the_decoded_limit() {
    let found = long_file()
        .and_then(|(file, data)| lookups(&file, &data, LIMIT, (FIRST, 1)))
        .map_err(|error| error.to_string());
    assert!(
        matches!(
            &found,
            Ok((outcomes, held)) if *outcomes == [Ok(FIRST.to_string())]
                && u64::try_from(*held).is_ok_and(|bytes| bytes <= LIMIT)
        ),
        "outcome and bytes allocated {found:?}"
    );
}

/// A file of a long older stream: the file and the older's data.
///
/// A catalog, an empty page tree, integer objects [`FIRST`] on, [`THREADS`] of them, each its own number, an older
/// stream listing [`LONG`] objects in use, `W [1 4 2]`, those at their offsets and the rest at its own, and a newest
/// stream of objects 0 to 2 and itself naming it along `Prev` (ISO 32000-2:2020, 7.5.6, 7.5.8.2, 7.5.8.3).
///
/// # Errors
///
/// Never in practice: on arithmetic overflow.
fn long_file() -> Made<(Vec<u8>, Range<u64>)> {
    let mut file = b"%PDF-1.7\n".to_vec();
    let known = usize::try_from(FIRST)?..usize::try_from(FIRST)?.saturating_add(THREADS);
    let mut offsets = vec![None; known.end];
    put(
        &mut file,
        &mut offsets,
        1,
        "<< /Type /Catalog /Pages 2 0 R >>",
    )?;
    put(
        &mut file,
        &mut offsets,
        2,
        "<< /Type /Pages /Kids [] /Count 0 >>",
    )?;
    for number in known.clone() {
        put(&mut file, &mut offsets, number, &number.to_string())?;
    }
    let older = file.len();
    let row = |at: usize| -> Made<[u8; 7]> {
        let value = u32::try_from(at)?;
        let mut entry = [1, 0, 0, 0, 0, 0, 0];
        for (byte, shift) in entry.iter_mut().skip(1).zip([24_u32, 16, 8, 0]) {
            *byte = u8::try_from(value.wrapping_shr(shift) & 0xFF)?;
        }
        Ok(entry)
    };
    let mut head = row(older)?.repeat(known.start);
    for offset in offsets.get(known.clone()).ok_or("offsets")? {
        head.extend(row(offset.ok_or("an offset")?)?);
    }
    let rest = LONG.checked_sub(u64::try_from(known.end)?).ok_or("rows")?;
    let stream = zlib_repeated(&head, row(older)?, rest)?;
    file.extend_from_slice(
        format!(
            "3 0 obj\n<< /Type /XRef /Size {LONG} /W [1 4 2] /Root 1 0 R /Filter /FlateDecode /Length {} >>\nstream\n",
            stream.len()
        )
        .as_bytes(),
    );
    let begin = u64::try_from(file.len())?;
    file.extend(stream);
    let data = begin..u64::try_from(file.len())?;
    file.extend_from_slice(b"\nendstream\nendobj\n");
    let (start, _) = section(
        &mut file,
        &offsets,
        (4, usize::try_from(LONG)?),
        &[(0, 3), (4, 1)],
        (&format!(" /Prev {older}"), 0),
    )?;
    file.extend_from_slice(format!("startxref\n{start}\n%%EOF\n").as_bytes());
    Ok((file, data))
}

/// A save of [`hybrid_with_a_wrong_entry`] whose lookup of object 5 waits while another thread's lookup of object 3
/// repairs the file keeps `(five)`, as a lone save does (ISO 32000-2:2020, 7.5.4, 7.5.8.4).
///
/// The save's first read of the stream's data is held until the repair reads the middle of the spaces after it.
///
/// # Panics
///
/// Unless the save is held and writes `(five)`, and the lookup gets `(three)`.
#[test]
fn lookup_waiting_for_a_repair_of_a_hybrid_file_gets_the_object() {
    let found = (|| -> Made<Held> {
        let (bytes, data, scan) = hybrid_with_a_wrong_entry()?;
        let (parked, held) = mpsc::channel();
        let (release, waiting) = mpsc::channel();
        let relay = Arc::new(Relay {
            bytes,
            data,
            parked: Mutex::new(None),
            release: Mutex::new(None),
            scan,
            waiting: Mutex::new(None),
        });
        let read_at: Arc<dyn ReadAt> = Arc::<Relay>::clone(&relay);
        let document = Document::open(
            &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
            None,
            &OpenOptions::default(),
        )?;
        arm(&relay.release, release);
        arm(&relay.waiting, waiting);
        arm(&relay.parked, parked);
        let save = || -> Result<bool, ErrorCode> {
            let _ending = Ending(&relay);
            let sink =
                Sink::in_memory(&MemorySinkOptions::default()).map_err(|error| error.code())?;
            drop(
                document
                    .save(&sink, None, &SaveOptions::default())
                    .map_err(|error| error.code())?,
            );
            let saved = sink.take_bytes().map_err(|error| error.code())?;
            Ok(saved.windows(6).any(|window| window == b"(five)"))
        };
        let lookup = || {
            let _ending = Ending(&relay);
            let mut options = ObjectOptions::default();
            options.id.number = 3;
            document.object(&options).map_err(|error| error.code())
        };
        Ok(thread::scope(|scope| {
            let first = scope.spawn(save);
            let was_held = held.recv().is_ok();
            let second = scope.spawn(lookup);
            (was_held, first.join().ok(), second.join().ok())
        }))
    })()
    .map_err(|error| error.to_string());
    assert_eq!(
        found,
        Ok((true, Some(Ok(true)), Some(Ok(String::from("(three)"))))),
        "whether the first was held, then each thread's outcome"
    );
}

/// Looks up objects from several threads at once.
///
/// Opens `file` strict, so a wrong row fails rather than being repaired, under a decoded limit of
/// `limit`, then looks up objects `first` on, one a thread, from `threads` threads at once, each
/// thread's first read of `data` held until every thread has made one. Returns each thread's
/// outcome and the most bytes they allocated at once together.
///
/// # Errors
///
/// If opening fails or a thread panics.
fn lookups(
    file: &[u8],
    data: &Range<u64>,
    limit: u64,
    (first, threads): (u32, usize),
) -> Made<Lookups> {
    let gate = Arc::new(Gate {
        barrier: OnceLock::new(),
        bytes: file.to_vec(),
        passed: Mutex::new(Vec::new()),
        range: data.clone(),
    });
    let read_at: Arc<dyn ReadAt> = Arc::<Gate>::clone(&gate);
    let mut strict = OpenOptions::default();
    strict.strict = true;
    let document = Document::open(
        &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
        Some(&policy(limit)?),
        &strict,
    )?;
    if gate.barrier.set(Barrier::new(threads)).is_err() {
        return Err("a set gate".into());
    }
    let shared = &document;
    let (outcomes, held) = peak(|| {
        thread::scope(|scope| {
            let mut handles = Vec::new();
            for number in (first..).take(threads) {
                handles.push(scope.spawn(move || {
                    let mut options = ObjectOptions::default();
                    options.id.number = number;
                    shared.object(&options).map_err(|error| error.code())
                }));
            }
            handles
                .into_iter()
                .map(|handle| handle.join().ok())
                .collect::<Option<Vec<_>>>()
        })
    });
    Ok((outcomes.ok_or("a thread panicked")?, held))
}

/// [`single`] of [`INTEGERS`], then an update of the catalog whose short stream names it along `Prev`: the file, the
/// older stream's data and the objects (ISO 32000-2:2020, 7.5.6, 7.5.8.2).
///
/// # Errors
///
/// If an offset passes `u32`.
fn older_file() -> Made<(Vec<u8>, Range<u64>, usize)> {
    let (mut file, mut offsets) = body(INTEGERS)?;
    let older = offsets.len();
    let newest = older.saturating_add(1);
    let size = newest.saturating_add(1);
    let (prev, data) = section(
        &mut file,
        &offsets,
        (older, newest),
        &[(0, newest)],
        ("", 0),
    )?;
    put(
        &mut file,
        &mut offsets,
        1,
        "<< /Type /Catalog /Pages 2 0 R /Integers 4 0 R >>",
    )?;
    let updated: Vec<Option<usize>> = offsets.iter().take(2).copied().collect();
    let (start, _) = section(
        &mut file,
        &updated,
        (newest, size),
        &[(1, 1), (newest, 1)],
        (&format!(" /Prev {prev}"), 0),
    )?;
    file.extend_from_slice(format!("startxref\n{start}\n%%EOF\n").as_bytes());
    Ok((file, data, size))
}

/// The same holds for an older stream reached along `Prev` (ISO 32000-2:2020, 7.5.6, 7.5.8).
///
/// # Panics
///
/// Unless every object reads with the stream read at most [`READS`] times.
#[test]
fn older_stream_is_read_a_bounded_number_of_times() {
    let found = older_file().and_then(|(file, data, size)| read_file(file, &[data], size));
    assert!(within(&found), "bytes read and allowed {found:?}");
}

/// Reading each of [`INTEGERS`] objects one call at a time reads their one Flate cross-reference stream from the
/// source at most [`READS`] times, under the default policy (ISO 32000-2:2020, 7.5.8).
///
/// # Panics
///
/// Unless every object reads with the stream read at most [`READS`] times.
#[test]
fn one_stream_is_read_a_bounded_number_of_times() {
    let found = single(INTEGERS, 0).and_then(|(file, data, size)| read_file(file, &[data], size));
    assert!(within(&found), "bytes read and allowed {found:?}");
}

/// `counting` opened under `policy`.
///
/// # Errors
///
/// [`ErrorCode::InvalidHeader`], [`ErrorCode::InvalidPassword`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`], [`ErrorCode::Unsupported`].
fn open(counting: &Arc<Counting>, policy: Option<&ResourcePolicy>) -> Result<Document, PdfError> {
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(counting);
    Document::open(
        &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
        policy,
        &OpenOptions::default(),
    )
}

/// Appends object `number` holding `text` to `file`, noting its offset.
///
/// # Errors
///
/// If `offsets` has no slot for `number`.
fn put(file: &mut Vec<u8>, offsets: &mut [Option<usize>], number: usize, text: &str) -> Made<()> {
    *offsets.get_mut(number).ok_or("an object")? = Some(file.len());
    file.extend_from_slice(format!("{number} 0 obj\n{text}\nendobj\n").as_bytes());
    Ok(())
}

/// Reads each object below `size` of `document` one call at a time, each of the `integers` its own number.
///
/// # Errors
///
/// If a read fails or an integer object does not hold its own number.
fn read_all(document: &Document, size: usize, integers: usize) -> Made<()> {
    let numbers = HEAD..HEAD.saturating_add(integers);
    let mut options = ObjectOptions::default();
    for number in 0..size {
        options.id.number = u32::try_from(number)?;
        let text = document.object(&options)?;
        if numbers.contains(&number) && text != number.to_string() {
            return Err(format!("object {number} is {text}").into());
        }
    }
    Ok(())
}

/// Reads every object of `file` under the default policy, watching `ranges`.
///
/// # Errors
///
/// If opening or [`read_all`] fails.
fn read_file(file: Vec<u8>, ranges: &[Range<u64>], size: usize) -> Made<Reads> {
    let counting = Counting::new(file, ranges);
    let document = open(&counting, None)?;
    read_all(&document, size, INTEGERS)?;
    Ok(counting.reads())
}

/// After the older of [`section_past_the_room_fails_limit_exceeded`]'s sections fails, [`LOOKUPS`] lookups of its
/// objects each fail with `LimitExceeded`.
///
/// They read its stream from the source at most [`READS`] times in all: refused, it is not decoded again
/// (ISO 32000-2:2020, 7.5.6, 7.5.8).
///
/// # Panics
///
/// Unless each lookup fails `LimitExceeded` with the stream read at most [`READS`] times.
#[test]
fn refused_section_is_not_decoded_again() {
    let found = (|| -> Made<(Vec<Option<ErrorCode>>, Reads)> {
        let (file, [older, _], _) = chained_file(SPLIT)?;
        let counting = Counting::new(file, &[older]);
        let document = open(&counting, Some(&policy(ROOM)?))?;
        let mut options = ObjectOptions::default();
        options.id.number = u32::try_from(HEAD.saturating_add(SPLIT).saturating_sub(1))?;
        drop(document.object(&options)?);
        let mut codes = Vec::new();
        for number in HEAD..HEAD.saturating_add(LOOKUPS) {
            options.id.number = u32::try_from(number)?;
            codes.push(document.object(&options).err().map(|error| error.code()));
        }
        Ok((codes, counting.reads()))
    })()
    .map_err(|error| error.to_string());
    assert!(
        matches!(
            &found,
            Ok((codes, reads)) if codes.iter().all(|code| *code == Some(ErrorCode::LimitExceeded))
                && reads.iter().all(|&(read, most)| read <= most)
        ),
        "codes, then bytes read and allowed {found:?}"
    );
}

/// A plain save of [`single`]'s file of [`INTEGERS`] under a decoded limit of its stream's decoded size, [`DECODED`],
/// reads the stream at most [`READS`] times (ISO 32000-2:2020, 7.5.8).
///
/// # Panics
///
/// Unless the save succeeds with the stream read at most [`READS`] times.
#[test]
fn save_reads_the_stream_a_bounded_number_of_times() {
    let found = (|| -> Made<Reads> {
        let (file, data, _) = single(INTEGERS, 0)?;
        let counting = Counting::new(file, &[data]);
        let document = open(&counting, Some(&policy(DECODED)?))?;
        drop(document.save(&dropped()?, None, &SaveOptions::default())?);
        Ok(counting.reads())
    })();
    assert!(within(&found), "bytes read and allowed {found:?}");
}

/// Appends Flate cross-reference stream `number` of `size` objects, `W [1 4 1]`, of subsections `index`.
///
/// Each entry type 1 at its offset, itself included, else free, then `excess` zero bytes decoded past its entries;
/// `extra` ends its dictionary. Where it starts and its data lie (ISO 32000-2:2020, 7.5.8.2, 7.5.8.3).
///
/// # Errors
///
/// If an offset passes `u32`.
fn section(
    file: &mut Vec<u8>,
    offsets: &[Option<usize>],
    (number, size): (usize, usize),
    index: &[(usize, usize)],
    (extra, excess): (&str, usize),
) -> Made<(usize, Range<u64>)> {
    let start = file.len();
    let mut rows = Vec::new();
    for &(first, count) in index {
        for object in first..first.saturating_add(count) {
            let offset = if object == number {
                Some(start)
            } else {
                offsets.get(object).copied().flatten()
            };
            if let Some(at) = offset {
                let value = u32::try_from(at)?;
                rows.push(1);
                for shift in [24_u32, 16, 8, 0] {
                    rows.push(u8::try_from(value.wrapping_shr(shift) & 0xFF)?);
                }
                rows.push(0);
            } else {
                rows.extend_from_slice(&[0; 6]);
            }
        }
    }
    rows.resize(rows.len().saturating_add(excess), 0);
    let data = zlib(&rows)?;
    let subsections = index
        .iter()
        .map(|&(first, count)| format!("{first} {count}"))
        .collect::<Vec<_>>()
        .join(" ");
    file.extend_from_slice(
        format!(
            "{number} 0 obj\n<< /Type /XRef /Size {size} /W [1 4 1] /Index [{subsections}] /Root 1 0 R /Filter \
             /FlateDecode /Length {}{extra} >>\nstream\n",
            data.len()
        )
        .as_bytes(),
    );
    let begin = u64::try_from(file.len())?;
    file.extend(data);
    let end = u64::try_from(file.len())?;
    file.extend_from_slice(b"\nendstream\nendobj\n");
    Ok((start, begin..end))
}

/// Two sections of 150,006 bytes decoded each, each within a decoded limit of [`ROOM`] but not together, fail
/// reading an object of the older with `LimitExceeded`.
///
/// No temporary storage can be allowed (ISO 32000-2:2020, 7.5.6, 7.5.8).
///
/// # Panics
///
/// Unless a read fails `LimitExceeded`.
#[test]
fn section_past_the_room_fails_limit_exceeded() {
    let found = (|| -> Made<Result<(), ErrorCode>> {
        let (file, _, _) = chained_file(SPLIT)?;
        let counting = Counting::new(file, &[]);
        let outcome = open(&counting, Some(&policy(ROOM)?)).and_then(|document| {
            let mut options = ObjectOptions::default();
            for number in [HEAD.saturating_add(SPLIT).saturating_sub(1), HEAD] {
                options.id.number = u32::try_from(number).unwrap_or_default();
                drop(document.object(&options)?);
            }
            Ok(())
        });
        Ok(outcome.map_err(|error| error.code()))
    })()
    .map_err(|error| error.to_string());
    assert!(
        matches!(found, Ok(Err(ErrorCode::LimitExceeded))),
        "outcome {found:?}"
    );
}

/// Under a decoded limit of exactly its section's decoded size every object reads, the free and unlisted objects
/// `null`.
///
/// The section's in-use runs are split mid-run by free streaks of 11 and 9 entries and its `Index` has hundreds of
/// subsections (ISO 32000-2:2020, 7.3.10, 7.5.8.2, 7.5.8.3).
///
/// # Panics
///
/// Unless every object reads as expected.
#[test]
fn section_reads_at_a_limit_of_its_decoded_size() {
    let found = (|| -> Made<()> {
        let (mut file, mut offsets) = body(FEW)?;
        let number = offsets.len();
        let size = number.saturating_add(1);
        let middle = HEAD.saturating_add(FEW.checked_div(2).ok_or("a middle")?);
        let mut index = vec![(0, HEAD)];
        index.extend((HEAD..middle).step_by(2).map(|at| (at, 1)));
        index.extend(
            (middle..number)
                .step_by(24)
                .map(|at| (at, number.saturating_sub(at).min(23))),
        );
        index.push((number, 1));
        let listed = |object: usize| {
            index
                .iter()
                .any(|&(first, count)| (first..first.saturating_add(count)).contains(&object))
        };
        for (object, slot) in offsets.iter_mut().enumerate().skip(middle) {
            let place = object
                .saturating_sub(middle)
                .checked_rem(24)
                .ok_or("a place")?;
            if ![0, 12, 22].contains(&place) {
                *slot = None;
            }
        }
        let entries: usize = index.iter().map(|&(_, count)| count).sum();
        let (start, _) = section(&mut file, &offsets, (number, size), &index, ("", 0))?;
        file.extend_from_slice(format!("startxref\n{start}\n%%EOF\n").as_bytes());
        let counting = Counting::new(file, &[]);
        let document = open(
            &counting,
            Some(&policy(u64::try_from(entries.saturating_mul(6))?)?),
        )?;
        let mut options = ObjectOptions::default();
        for object in 0..size {
            options.id.number = u32::try_from(object)?;
            let text = document.object(&options)?;
            let held = listed(object) && offsets.get(object).copied().flatten().is_some();
            let expected = if held {
                object.to_string()
            } else {
                String::from("null")
            };
            if (HEAD..number).contains(&object) && text != expected {
                return Err(format!("object {object} is {text}").into());
            }
        }
        Ok(())
    })()
    .map_err(|error| error.to_string());
    assert!(matches!(found, Ok(())), "outcome {found:?}");
}

/// [`body`] of `integers` behind one cross-reference stream of every object, its data decoding `excess` bytes past
/// its entries: the file, the stream's data and the objects (ISO 32000-2:2020, 7.5.8).
///
/// # Errors
///
/// If an offset passes `u32`.
fn single(integers: usize, excess: usize) -> Made<(Vec<u8>, Range<u64>, usize)> {
    let (mut file, offsets) = body(integers)?;
    let number = offsets.len();
    let size = number.saturating_add(1);
    let (start, data) = section(
        &mut file,
        &offsets,
        (number, size),
        &[(0, size)],
        ("", excess),
    )?;
    file.extend_from_slice(format!("startxref\n{start}\n%%EOF\n").as_bytes());
    Ok((file, data, size))
}

/// What `slot` holds, taken out.
fn taken<T>(slot: &Mutex<Option<T>>) -> Option<T> {
    slot.lock().unwrap_or_else(PoisonError::into_inner).take()
}

/// Whether each range was read at most as allowed.
fn within(found: &Made<Reads>) -> bool {
    found
        .as_ref()
        .is_ok_and(|reads| reads.iter().all(|&(read, most)| read <= most))
}

/// A zlib stream of `data` in stored blocks (RFC 1950; RFC 1951, 3.2.4).
///
/// # Errors
///
/// Never in practice: on arithmetic overflow.
fn zlib(data: &[u8]) -> Made<Vec<u8>> {
    let mut out = vec![0x78_u8, 0x01];
    let blocks: Vec<&[u8]> = data.chunks(usize::from(u16::MAX)).collect();
    let last = blocks.len().saturating_sub(1);
    for (place, block) in blocks.iter().enumerate() {
        out.push(u8::from(place == last));
        out.extend(stored_lengths(u16::try_from(block.len())?).ok_or("lengths")?);
        out.extend_from_slice(block);
    }
    let mut sum = (1, 0);
    for run in data.chunk_by(|one, other| one == other) {
        let byte = *run.first().ok_or("a run")?;
        sum = adler_run(sum, byte, u64::try_from(run.len())?).ok_or("Adler-32")?;
    }
    let value = adler_value(sum).ok_or("Adler-32")?;
    for shift in [24_u32, 16, 8, 0] {
        out.push(u8::try_from(value.wrapping_shr(shift) & 0xFF)?);
    }
    Ok(out)
}
