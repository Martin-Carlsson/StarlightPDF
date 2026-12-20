//! Counts each thread's heap allocations, and builds and runs inputs, for tests of the memory rule.

extern crate alloc;

pub mod generated;
#[path = "../../../core/tests/support/pdf.rs"]
pub mod pdf;

use alloc::sync::Arc;
use core::alloc::{GlobalAlloc, Layout};
use core::cell::Cell;
use core::error::Error;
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

thread_local! {
    /// The thread's bytes allocated since [`peak`] started and their peak.
    static HELD: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    /// The thread's bytes allocated since [`allocated`] started.
    static TOTAL: Cell<usize> = const { Cell::new(0) };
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

/// [`System`], counting allocations on the allocating thread.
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
#[must_use]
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
#[must_use]
pub fn adler_value(state: (u64, u64)) -> Option<u32> {
    u32::try_from(state.1.checked_mul(0x0001_0000)?.checked_add(state.0)?).ok()
}

/// Runs `work` and returns its result and the bytes it allocated on this thread in all, each
/// reallocation counting its new size.
pub fn allocated<F, T>(work: F) -> (T, usize)
where
    F: FnOnce() -> T,
{
    TOTAL.set(0);
    let result = work();
    (result, TOTAL.get())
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

/// Adds `size` bytes to the thread's count.
fn grow(size: usize) {
    let _ignored = HELD.try_with(|held| {
        let (current, top) = held.get();
        let now = current.saturating_add(size);
        held.set((now, top.max(now)));
    });
    let _counted = TOTAL.try_with(|total| total.set(total.get().saturating_add(size)));
}

/// Runs `work` and returns its result and the most bytes it held allocated at once on this
/// thread; frees of earlier allocations count down to zero, never below.
pub fn peak<F, T>(work: F) -> (T, usize)
where
    F: FnOnce() -> T,
{
    HELD.set((0, 0));
    let result = work();
    let (_, top) = HELD.get();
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

/// Runs `work` and returns its result and the bytes it allocated on this thread still held after
/// it; frees of earlier allocations count down to zero, never below.
pub fn retained<F, T>(work: F) -> (T, usize)
where
    F: FnOnce() -> T,
{
    HELD.set((0, 0));
    let result = work();
    let (now, _) = HELD.get();
    (result, now)
}

/// Removes `size` bytes from the thread's count.
fn shrink(size: usize) {
    let _ignored = HELD.try_with(|held| {
        let (current, top) = held.get();
        held.set((current.saturating_sub(size), top));
    });
}

/// `LEN` and `NLEN` of a stored block of `length` bytes, after its header (RFC 1951, 3.2.4).
#[must_use]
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
