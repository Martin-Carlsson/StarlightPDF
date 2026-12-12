//! Counts each thread's heap allocations, for tests of the memory rule, and builds their inputs.

#[path = "../../../core/tests/support/pdf.rs"]
pub mod pdf;

use core::alloc::{GlobalAlloc, Layout};
use core::cell::Cell;
use std::alloc::System;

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

/// Adds `size` bytes to the thread's count.
fn grow(size: usize) {
    let _ignored = HELD.try_with(|held| {
        let (current, top) = held.get();
        let now = current.saturating_add(size);
        held.set((now, top.max(now)));
    });
    let _counted = TOTAL.try_with(|total| total.set(total.get().saturating_add(size)));
}

/// Removes `size` bytes from the thread's count.
fn shrink(size: usize) {
    let _ignored = HELD.try_with(|held| {
        let (current, top) = held.get();
        held.set((current.saturating_sub(size), top));
    });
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
