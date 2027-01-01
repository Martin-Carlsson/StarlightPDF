//! Counts heap allocations, and builds and runs inputs, for tests of the memory rule.

extern crate alloc;

pub mod generated;
#[path = "../../../core/tests/support/pdf.rs"]
pub mod pdf;

use alloc::sync::Arc;
use core::alloc::{GlobalAlloc, Layout};
use core::cell::Cell;
use core::error::Error;
use core::sync::atomic::{AtomicUsize, Ordering};
use std::alloc::System;
use std::io;

use starlightpdf::PdfError;
use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::output::{Append, AppendSinkOptions, MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;

/// The modulus of Adler-32 (RFC 1950, 8.2).
const ADLER: u64 = 0xFFF1;

/// The allocator of every test binary linking this crate.
#[global_allocator]
static COUNTING: Counting = Counting;

/// The first serial the measurement counts; `usize::MAX` if none.
static FIRST: AtomicUsize = AtomicUsize::new(usize::MAX);

/// Bytes the measurement counts as held now.
static HELD: AtomicUsize = AtomicUsize::new(0);

/// The serial of the thread measuring; 0 if none.
static MEASURER: AtomicUsize = AtomicUsize::new(0);

/// The next serial.
static NEXT: AtomicUsize = AtomicUsize::new(1);

/// The most of [`HELD`].
static TOP: AtomicUsize = AtomicUsize::new(0);

/// Bytes the measurement counts as allocated in all.
static TOTAL: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// The thread's serial, from [`NEXT`] at its first allocation; 0 before.
    static SERIAL: Cell<usize> = const { Cell::new(0) };
}

/// Bits gathered into bytes.
#[derive(Default)]
struct Bits {
    /// The bits of the byte begun.
    byte: u8,
    /// Whole bytes.
    bytes: Vec<u8>,
    /// Bits in the byte begun.
    count: u32,
}

impl Bits {
    /// Appends a Huffman code of `width` bits, its highest first (RFC 1951, 3.1.1).
    fn code(&mut self, code: u16, width: u32) {
        for place in (0..width).rev() {
            self.push(code.wrapping_shr(place) & 1 == 1);
        }
    }

    /// Ends the block, pads the last byte and appends the Adler-32 of sums `sum` (RFC 1950, 2.2; RFC 1951, 3.2.6).
    ///
    /// # Errors
    ///
    /// Never in practice: if the sums pass `u32`.
    fn finish(mut self, sum: (u64, u64)) -> Made<Vec<u8>> {
        self.code(0, 7);
        while self.count > 0 {
            self.push(false);
        }
        let value = adler_value(sum).ok_or("Adler-32")?;
        for shift in [24_u32, 16, 8, 0] {
            self.bytes
                .push(u8::try_from(value.wrapping_shr(shift) & 0xFF)?);
        }
        Ok(self.bytes)
    }

    /// A zlib header and the header of a last fixed-Huffman block (RFC 1950, 2.2; RFC 1951, 3.2.3).
    fn fixed() -> Self {
        let mut bits = Self::default();
        bits.bytes.extend_from_slice(&[0x78, 0x01]);
        for bit in [true, true, false] {
            bits.push(bit);
        }
        bits
    }

    /// Appends `byte` as a fixed-Huffman literal (RFC 1951, 3.2.6).
    fn literal(&mut self, byte: u8) {
        if byte < 144 {
            self.code(u16::from(byte).saturating_add(0x30), 8);
        } else {
            self.code(u16::from(byte).saturating_add(0x100), 9);
        }
    }

    /// Appends a bit, into each byte's lowest first.
    fn push(&mut self, one: bool) {
        if one {
            self.byte |= 1_u8.wrapping_shl(self.count);
        }
        self.count = self.count.saturating_add(1);
        if self.count == 8 {
            self.bytes.push(self.byte);
            self.byte = 0;
            self.count = 0;
        }
    }
}

/// [`System`], counting the allocations a measurement counts.
struct Counting;

#[expect(
    unsafe_code,
    reason = "a counting allocator implements an unsafe trait"
)]
// SAFETY: every method passes its arguments to `System` unchanged and only adds bookkeeping that
// never allocates or panics.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract, which `System` shares.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            grow(layout.size());
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`'s contract, which `System` shares.
        let pointer = unsafe { System.alloc_zeroed(layout) };
        if !pointer.is_null() {
            grow(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller upholds `GlobalAlloc::dealloc`'s contract; `ptr` came from
        // `System`, as every allocation here does.
        unsafe {
            System.dealloc(ptr, layout);
        }
        shrink(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller upholds `GlobalAlloc::realloc`'s contract; `ptr` came from
        // `System`, as every allocation here does.
        let moved = unsafe { System.realloc(ptr, layout, new_size) };
        if !moved.is_null() {
            // Counts old and new as held at once, as a moving reallocation does.
            grow(new_size);
            shrink(layout.size());
        }
        moved
    }
}

/// Output dropped as written.
struct Dropped;

impl Append for Dropped {
    fn append(&self, _bytes: &[u8]) -> io::Result<()> {
        Ok(())
    }
}

/// What the steps of a test return.
pub type Made<T> = Result<T, Box<dyn Error>>;

/// Adler-32 sums `(A, B)` after `count` copies of `byte` follow sums `state` (RFC 1950, 8.2):
/// `A` gains `count × byte`, `B` gains `count × A + byte × count(count + 1)/2`.
#[must_use = "it has no effect but its result"]
pub fn adler_run(state: (u64, u64), byte: u8, count: u64) -> Option<(u64, u64)> {
    let (sum, total) = state;
    let times = count.checked_rem(ADLER)?;
    let triangle = count
        .checked_mul(count.checked_add(1)?)?
        .checked_div(2)?
        .checked_rem(ADLER)?;
    let filler = u64::from(byte);
    Some((
        sum.checked_add(times.checked_mul(filler)?)?
            .checked_rem(ADLER)?,
        total
            .checked_add(times.checked_mul(sum)?)?
            .checked_add(triangle.checked_mul(filler)?)?
            .checked_rem(ADLER)?,
    ))
}

/// The Adler-32 of sums `(A, B)` (RFC 1950, 8.2).
#[must_use = "it has no effect but its result"]
pub fn adler_value(state: (u64, u64)) -> Option<u32> {
    u32::try_from(state.1.checked_mul(0x0001_0000)?.checked_add(state.0)?).ok()
}

/// Runs `work` and returns its result and the bytes it allocated in all, on this thread and those
/// it starts, each reallocation counting its new size.
pub fn allocated<F, T>(work: F) -> (T, usize)
where
    F: FnOnce() -> T,
{
    let (result, [_, _, total]) = measure(work);
    (result, total)
}

/// `value`'s 4 bytes, the highest first.
#[must_use = "it has no effect but its result"]
pub fn big_endian(value: usize) -> [u8; 4] {
    [24_u32, 16, 8, 0]
        .map(|shift| u8::try_from(value.wrapping_shr(shift) & 0xFF).unwrap_or_default())
}

/// Whether the measurement counts this thread's allocations: it is the measuring thread or first
/// allocated after the measurement began.
fn counted() -> bool {
    let serial = serial();
    serial != 0
        && (serial == MEASURER.load(Ordering::SeqCst) || serial >= FIRST.load(Ordering::SeqCst))
}

/// A sink dropping the output.
///
/// # Errors
///
/// As [`Sink::from_append`].
pub fn dropped() -> Result<Sink, PdfError> {
    let append: Arc<dyn Append> = Arc::new(Dropped);
    Sink::from_append(&append, &AppendSinkOptions::default())
}

/// Adds `size` bytes to the count, if [`counted`].
fn grow(size: usize) {
    if counted() {
        let _total = TOTAL.update(Ordering::SeqCst, Ordering::SeqCst, |total| {
            total.saturating_add(size)
        });
        let held = HELD.update(Ordering::SeqCst, Ordering::SeqCst, |held| {
            held.saturating_add(size)
        });
        let _top = TOP.fetch_max(held.saturating_add(size), Ordering::SeqCst);
    }
}

/// A box of `kind` holding `parts` (ISO/IEC 15444-1, I.4).
#[must_use = "it has no effect but its result"]
fn jp2_box(kind: [u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let body = parts.concat();
    [&big_endian(body.len().saturating_add(8))[..], &kind, &body].concat()
}

/// Runs `work` and returns its result and the bytes held after it, held at most and allocated in
/// all, by this thread and every thread whose first allocation falls within.
///
/// # Panics
///
/// If another measurement is running.
fn measure<F, T>(work: F) -> (T, [usize; 3])
where
    F: FnOnce() -> T,
{
    let me = serial();
    assert!(
        MEASURER
            .compare_exchange(0, me, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok(),
        "measurements overlap: run memory tests with ci/memory-tests.py"
    );
    FIRST.store(NEXT.load(Ordering::SeqCst), Ordering::SeqCst);
    for counter in [&HELD, &TOP, &TOTAL] {
        counter.store(0, Ordering::SeqCst);
    }
    let result = work();
    let counts = [&HELD, &TOP, &TOTAL].map(|counter| counter.load(Ordering::SeqCst));
    FIRST.store(usize::MAX, Ordering::SeqCst);
    MEASURER.store(0, Ordering::SeqCst);
    (result, counts)
}

/// A codestream of `length` bytes: a grey image of `width` by `height` of one tile whose one packet is empty, padded
/// with zeros before its end (ITU-T T.800, A.4, A.5.1, A.6.1, A.6.4, B.10.3).
#[must_use = "it has no effect but its result"]
pub fn padded_codestream([width, height]: [usize; 2], length: usize) -> Vec<u8> {
    let (across, up) = (big_endian(width), big_endian(height));
    let mut stream = [
        &[0xFF, 0x4F][..], // SOC
        &[0xFF, 0x51, 0, 41, 0, 0],
        &across,
        &up,
        &[0; 8],
        &across,
        &up,
        &[0; 8],
        &[0, 1, 7, 1, 1], // SIZ: one tile, one 8-bit component
        &[0xFF, 0x52, 0, 12, 0, 0, 0, 1, 0, 0, 4, 4, 0, 1], // COD: one layer, no decomposition, reversible
        &[0xFF, 0x5C, 0, 4, 0, 0x40],                       // QCD: no quantisation
        &[0xFF, 0x90, 0, 10, 0, 0, 0, 0, 0, 0, 0, 1],       // SOT: Psot 0, to the end
        &[0xFF, 0x93],                                      // SOD
        &[0],                                               // the empty packet
    ]
    .concat();
    stream.resize(length.saturating_sub(2), 0);
    stream.extend_from_slice(&[0xFF, 0xD9]);
    stream
}

/// Runs `work` and returns its result and the most bytes it held allocated at once, on this thread
/// and those it starts; frees of earlier allocations count down to zero, never below.
pub fn peak<F, T>(work: F) -> (T, usize)
where
    F: FnOnce() -> T,
{
    let (result, [_, top, _]) = measure(work);
    (result, top)
}

/// A policy of decoded limit `decoded`.
///
/// # Errors
///
/// As [`ResourcePolicy::new`].
pub fn policy(decoded: u64) -> Result<ResourcePolicy, PdfError> {
    let mut options = ResourcePolicyOptions::default();
    options.decoded_limit = Some(decoded);
    ResourcePolicy::new(&options)
}

/// A JP2 file of a grey image of `width` by `height` with a grey ICC display profile of `tags`.
///
/// Its `colr` box holds the profile, each tag a signature and its data, the data in order after the tag table; its
/// codestream is [`padded_codestream`] of 82 bytes.
///
/// ISO/IEC 15444-1, I.5.3.1, I.5.3.3; ICC.1:2022, 7.2, 7.3.
#[must_use = "it has no effect but its result"]
pub fn profiled_jp2([width, height]: [usize; 2], tags: &[([u8; 4], &[u8])]) -> Vec<u8> {
    let mut end = tags.len().saturating_mul(12).saturating_add(132);
    let mut table = big_endian(tags.len()).to_vec();
    for &(signature, data) in tags {
        table.extend([&signature[..], &big_endian(end), &big_endian(data.len())].concat());
        end = end.saturating_add(data.len());
    }
    let profile = [
        &big_endian(end)[..],
        &[0; 4],
        &[2, 0x10, 0, 0],
        b"mntrGRAYXYZ ",
        &[0; 12],
        b"acsp",
        &[0; 28],
        // D50 (ICC.1:2022, 7.2.16).
        &[0, 0, 0xF6, 0xD6, 0, 1, 0, 0, 0, 0, 0xD3, 0x2D],
        &[0; 48],
        &table,
        &tags
            .iter()
            .map(|&(_, data)| data)
            .collect::<Vec<_>>()
            .concat(),
    ]
    .concat();
    let header = [
        &big_endian(height)[..],
        &big_endian(width),
        &[0, 1, 7, 7, 0, 0],
    ]
    .concat();
    [
        jp2_box(*b"jP  ", &[&[0x0D, 0x0A, 0x87, 0x0A]]),
        jp2_box(*b"ftyp", &[b"jp2 ", &[0; 4], b"jp2 "]),
        jp2_box(
            *b"jp2h",
            &[
                &jp2_box(*b"ihdr", &[&header]),
                &jp2_box(*b"colr", &[&[2, 0, 0], &profile]),
            ],
        ),
        jp2_box(*b"jp2c", &[&padded_codestream([width, height], 82)]),
    ]
    .concat()
}

/// The work units rendering the first page of `file` charges.
///
/// # Errors
///
/// Where opening or rendering fails.
pub fn render_work(file: Vec<u8>) -> Made<u64> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(file);
    let document = Document::open(
        &Source::from_bytes(&options)?,
        None,
        &OpenOptions::default(),
    )?;
    let page = document.page(&PageOptions::default())?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let start = starlightpdf::work_spent();
    page.render(&sink, None, &RenderOptions::default())?;
    Ok(starlightpdf::work_spent().saturating_sub(start))
}

/// Runs `work` and returns its result and the bytes it allocated, on this thread and those it
/// starts, still held after it; frees of earlier allocations count down to zero, never below.
pub fn retained<F, T>(work: F) -> (T, usize)
where
    F: FnOnce() -> T,
{
    let (result, [held, _, _]) = measure(work);
    (result, held)
}

/// The thread's serial, taken at its first call; 0 once its thread-locals are gone.
fn serial() -> usize {
    SERIAL
        .try_with(|serial| {
            if serial.get() == 0 {
                serial.set(NEXT.fetch_add(1, Ordering::SeqCst));
            }
            serial.get()
        })
        .unwrap_or_default()
}

/// Removes `size` bytes from the count, if [`counted`].
fn shrink(size: usize) {
    if counted() {
        let _held = HELD.update(Ordering::SeqCst, Ordering::SeqCst, |held| {
            held.saturating_sub(size)
        });
    }
}

/// `LEN` and `NLEN` of a stored block of `length` bytes, after its header (RFC 1951, 3.2.4).
#[must_use = "it has no effect but its result"]
pub fn stored_lengths(length: u16) -> Option<[u8; 4]> {
    let complement = u16::MAX.checked_sub(length)?;
    let low = |value: u16| u8::try_from(value.checked_rem(256)?).ok();
    let high = |value: u16| u8::try_from(value.checked_div(256)?).ok();
    Some([
        low(length)?,
        high(length)?,
        low(complement)?,
        high(complement)?,
    ])
}

/// A zlib stream of `data` in one fixed-Huffman block: each run's first byte a literal, then repeats of the byte before
/// (RFC 1951, 3.2.6).
///
/// # Errors
///
/// Never in practice: on arithmetic overflow.
pub fn zlib(data: &[u8]) -> Made<Vec<u8>> {
    let runs = data
        .chunk_by(|one, other| one == other)
        .map(|run| -> Made<(u8, u64)> {
            Ok((*run.first().ok_or("a run")?, u64::try_from(run.len())?))
        })
        .collect::<Made<Vec<_>>>()?;
    zlib_runs(&runs)
}

/// A zlib stream of `head`, then `count` copies of `unit`, in one fixed-Huffman block.
///
/// `head` and the first copy as literals, then matches of 258 bytes at distance 7, the rest as literals
/// (RFC 1951, 3.2.5, 3.2.6).
///
/// # Errors
///
/// If `count` is 0, or on arithmetic overflow.
pub fn zlib_repeated(head: &[u8], unit: [u8; 7], count: u64) -> Made<Vec<u8>> {
    let mut bits = Bits::fixed();
    let mut sum = (1, 0);
    for &byte in head {
        sum = adler_run(sum, byte, 1).ok_or("Adler-32")?;
        bits.literal(byte);
    }
    for _ in 0..count {
        for byte in unit {
            sum = adler_run(sum, byte, 1).ok_or("Adler-32")?;
        }
    }
    for byte in unit {
        bits.literal(byte);
    }
    let rest = count
        .checked_sub(1)
        .ok_or("no copy")?
        .checked_mul(7)
        .ok_or("a length")?;
    let matches = rest.checked_div(258).ok_or("matches")?;
    for _ in 0..matches {
        // Length 258 is code 285; distance 7 is code 5, its one extra bit 0.
        bits.code(0xC5, 8);
        bits.code(5, 5);
        bits.push(false);
    }
    let done = usize::try_from(
        matches
            .checked_mul(258)
            .ok_or("a length")?
            .checked_rem(7)
            .ok_or("a place")?,
    )?;
    let tail = usize::try_from(rest.checked_rem(258).ok_or("a tail")?)?;
    for &byte in unit.iter().cycle().skip(done).take(tail) {
        bits.literal(byte);
    }
    bits.finish(sum)
}

/// A zlib stream of `runs`, each so many copies of a byte, in one fixed-Huffman block: each run's first byte a
/// literal, then repeats of the byte before (RFC 1951, 3.2.6).
///
/// # Errors
///
/// On an empty run, or on arithmetic overflow.
pub fn zlib_runs(runs: &[(u8, u64)]) -> Made<Vec<u8>> {
    let mut bits = Bits::fixed();
    let mut sum = (1, 0);
    for &(byte, count) in runs {
        bits.literal(byte);
        let mut rest = count.checked_sub(1).ok_or("an empty run")?;
        while rest >= 258 {
            // Length 258 is code 285; distance 1 is code 0.
            bits.code(0xC5, 8);
            bits.code(0, 5);
            rest = rest.saturating_sub(258);
        }
        for _ in 0..rest {
            bits.literal(byte);
        }
        sum = adler_run(sum, byte, count).ok_or("Adler-32")?;
    }
    bits.finish(sum)
}
