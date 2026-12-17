//! Work spent, for tests.

use core::cell::Cell;

std::thread_local! {
    /// The work units this thread has charged.
    static SPENT: Cell<u64> = const { Cell::new(0) };
    /// The compressor steps this thread has taken.
    static STEPS: Cell<u64> = const { Cell::new(0) };
}

/// Adds `units` to [`spent`].
pub(crate) fn charge(units: u64) {
    SPENT.set(SPENT.get().saturating_add(units));
}

/// What [`crate::work_spent`] tells.
pub(crate) fn spent() -> u64 {
    SPENT.get()
}

/// Adds `count` to [`steps`].
pub(crate) fn step(count: usize) {
    STEPS.set(
        STEPS
            .get()
            .saturating_add(u64::try_from(count).unwrap_or(u64::MAX)),
    );
}

/// What [`crate::compress_steps`] tells.
pub(crate) fn steps() -> u64 {
    STEPS.get()
}
