//! Rereads of cross-reference streams (ISO 32000-2:2020, 7.5.8).

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;
use core::fmt::Write as _;
use core::ops::Range;
use core::sync::atomic::{AtomicU64, Ordering};
use std::io;

use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::objects::ObjectOptions;
use starlightpdf::output::{Append, AppendSinkOptions, Sink};
use starlightpdf::{ErrorCode, PdfError};
use starlightpdf_memory::{adler_run, adler_value, retained, stored_lengths};

/// One-integer objects of the long files, objects [`HEAD`] on.
const INTEGERS: usize = 40_000;

/// One-integer objects of [`section_past_the_room_fails_limit_exceeded`]'s file: two sections of 25,001 entries.
const SPLIT: usize = 49_995;

/// One-integer objects of [`decoding_stops_at_the_declared_entries`]'s and
/// [`section_reads_at_a_limit_of_its_decoded_size`]'s files.
const FEW: usize = 1_000;

/// The first integer object: before it, free object 0, the catalog, page tree, page and the array of the integers.
const HEAD: usize = 5;

/// Times the data of a cross-reference stream may be read from the source.
const READS: u64 = 4;

/// Lookups of objects of a section past the room.
const LOOKUPS: usize = 100;

/// Bytes of a held stream's data two of the source's reads of nearby objects may touch.
const NEARBY: u64 = 0x2000;

/// The decoded size of [`single`]'s stream of [`INTEGERS`]: 40,006 entries of 6 bytes.
const DECODED: u64 = 240_036;

/// A decoded limit of 256 KiB, past [`DECODED`].
const ROOM: u64 = 0x4_0000;

/// Zero bytes [`decoding_stops_at_the_declared_entries`]'s stream decodes to past its entries: four times [`ROOM`].
const EXCESS: usize = 0x10_0000;

/// A result whose error is any.
type Made<T> = Result<T, Box<dyn Error>>;

/// Bytes read and allowed per watched range.
type Reads = Vec<(u64, u64)>;

/// A file's bytes, failing a read once more than allowed of a watched range was read.
struct Counting {
    /// The file.
    bytes: Vec<u8>,
    /// The ranges watched.
    watched: Vec<Watched>,
}

/// Output dropped as written.
struct Dropped;

/// A range of a file and the bytes read within it.
struct Watched {
    /// The most bytes that may be read within it.
    most: AtomicU64,
    /// The range.
    range: Range<u64>,
    /// Bytes read within it.
    read: AtomicU64,
}

impl Append for Dropped {
    fn append(&self, _bytes: &[u8]) -> io::Result<()> {
        Ok(())
    }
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

/// A zlib stream of `data` in stored blocks (RFC 1950; RFC 1951, 3.2.4).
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

/// Appends object `number` holding `text` to `file`, noting its offset.
fn put(file: &mut Vec<u8>, offsets: &mut [Option<usize>], number: usize, text: &str) -> Made<()> {
    *offsets.get_mut(number).ok_or("an object")? = Some(file.len());
    file.extend_from_slice(format!("{number} 0 obj\n{text}\nendobj\n").as_bytes());
    Ok(())
}

/// A PDF 1.7 file of a catalog, one page and an array, object 4, of `integers` objects, [`HEAD`] on, each holding
/// its own number (ISO 32000-2:2020, 7.7.2), and each object's offset by number.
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

/// Appends Flate cross-reference stream `number` of `size` objects, `W [1 4 1]`, of subsections `index`, each entry
/// type 1 at its offset, itself included, else free, then `excess` zero bytes decoded past its entries; `extra` ends
/// its dictionary. Where it starts and its data lie (ISO 32000-2:2020, 7.5.8.2, 7.5.8.3).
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

/// [`body`] of `integers` behind one cross-reference stream of every object, its data decoding `excess` bytes past
/// its entries: the file, the stream's data and the objects (ISO 32000-2:2020, 7.5.8).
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

/// [`single`] of [`INTEGERS`], then an update of the catalog whose short stream names it along `Prev`: the file, the
/// older stream's data and the objects (ISO 32000-2:2020, 7.5.6, 7.5.8.2).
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

/// [`body`] of [`INTEGERS`] behind a hybrid file's table, of object 0 only, whose trailer's `XRefStm` names a stream
/// of every object: the file, the stream's data and the objects (ISO 32000-2:2020, 7.5.4, 7.5.8.4).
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

/// [`body`] of `integers` behind two streams of about half the objects each, the newer naming the older along `Prev`:
/// the file, the older's then the newer's data and the objects (ISO 32000-2:2020, 7.5.6, 7.5.8.2).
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

/// A policy of decoded limit `decoded`.
fn policy(decoded: u64) -> Result<ResourcePolicy, PdfError> {
    let mut options = ResourcePolicyOptions::default();
    options.decoded_limit = Some(decoded);
    ResourcePolicy::new(&options)
}

/// `counting` opened under `policy`.
fn open(counting: &Arc<Counting>, policy: Option<&ResourcePolicy>) -> Result<Document, PdfError> {
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(counting);
    Document::open(
        &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
        policy,
        &OpenOptions::default(),
    )
}

/// Reads each object below `size` of `document` one call at a time, each of the `integers` its own number.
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
fn read_file(file: Vec<u8>, ranges: &[Range<u64>], size: usize) -> Made<Reads> {
    let counting = Counting::new(file, ranges);
    let document = open(&counting, None)?;
    read_all(&document, size, INTEGERS)?;
    Ok(counting.reads())
}

/// Whether each range was read at most as allowed.
fn within(found: &Made<Reads>) -> bool {
    found
        .as_ref()
        .is_ok_and(|reads| reads.iter().all(|&(read, most)| read <= most))
}

/// Reading each of [`INTEGERS`] objects one call at a time reads their one Flate cross-reference stream from the
/// source at most [`READS`] times, under the default policy (ISO 32000-2:2020, 7.5.8).
#[test]
fn one_stream_is_read_a_bounded_number_of_times() {
    let found = single(INTEGERS, 0).and_then(|(file, data, size)| read_file(file, &[data], size));
    assert!(within(&found), "bytes read and allowed {found:?}");
}

/// The same holds for an older stream reached along `Prev` (ISO 32000-2:2020, 7.5.6, 7.5.8).
#[test]
fn older_stream_is_read_a_bounded_number_of_times() {
    let found = older_file().and_then(|(file, data, size)| read_file(file, &[data], size));
    assert!(within(&found), "bytes read and allowed {found:?}");
}

/// The same holds for a hybrid file's `XRefStm` stream (ISO 32000-2:2020, 7.5.8.4).
#[test]
fn hybrid_stream_is_read_a_bounded_number_of_times() {
    let found = hybrid_file().and_then(|(file, data, size)| read_file(file, &[data], size));
    assert!(within(&found), "bytes read and allowed {found:?}");
}

/// Each of two long streams along one `Prev` chain is read at most [`READS`] times: neither rereads the other
/// (ISO 32000-2:2020, 7.5.6, 7.5.8).
#[test]
fn chained_streams_do_not_reread_each_other() {
    let found = chained_file(INTEGERS).and_then(|(file, data, size)| read_file(file, &data, size));
    assert!(
        within(&found),
        "bytes read and allowed per stream {found:?}"
    );
}

/// A plain save of [`single`]'s file of [`INTEGERS`] under a decoded limit of its stream's decoded size, [`DECODED`],
/// reads the stream at most [`READS`] times (ISO 32000-2:2020, 7.5.8).
#[test]
fn save_reads_the_stream_a_bounded_number_of_times() {
    let found = (|| -> Made<Reads> {
        let (file, data, _) = single(INTEGERS, 0)?;
        let counting = Counting::new(file, &[data]);
        let document = open(&counting, Some(&policy(DECODED)?))?;
        let append: Arc<dyn Append> = Arc::new(Dropped);
        let sink = Sink::from_append(&append, &AppendSinkOptions::default())?;
        drop(document.save(&sink, None, &SaveOptions::default())?);
        Ok(counting.reads())
    })();
    assert!(within(&found), "bytes read and allowed {found:?}");
}

/// A stream whose data decodes [`EXCESS`] bytes past its entries, more than the decoded limit of [`ROOM`], is decoded
/// no further than its entries, which `Size` and `W` declare: every object reads (ISO 32000-2:2020, 7.5.8.2).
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

/// Under a decoded limit of [`ROOM`], reading every object of [`single`]'s file leaves at most [`ROOM`] held: the
/// section held counts against that room; reading them again reads no more of the stream than [`NEARBY`]: it stays
/// held (ISO 32000-2:2020, 7.5.8).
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

/// Two sections of 150,006 bytes decoded each, each within a decoded limit of [`ROOM`] but not together, fail
/// reading an object of the older with `LimitExceeded`: no temporary storage can be allowed (ISO 32000-2:2020, 7.5.6,
/// 7.5.8).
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

/// After the older of [`section_past_the_room_fails_limit_exceeded`]'s sections fails, [`LOOKUPS`] lookups of its
/// objects each fail with `LimitExceeded` and read its stream from the source at most [`READS`] times in all: refused,
/// it is not decoded again (ISO 32000-2:2020, 7.5.6, 7.5.8).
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

/// Under a decoded limit of exactly its section's decoded size every object reads, where the section's in-use runs are
/// split mid-run by free streaks of 11 and 9 entries and its `Index` has hundreds of subsections, the free and
/// unlisted objects `null` (ISO 32000-2:2020, 7.3.10, 7.5.8.2, 7.5.8.3).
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
