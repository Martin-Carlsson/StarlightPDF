//! Work spent, for tests.

use core::cell::Cell;

std::thread_local! {
    /// The work units this thread has charged.
    static SPENT: Cell<u64> = const { Cell::new(0) };
}

/// What [`crate::work_spent`] tells.
pub(crate) fn spent() -> u64 {
    SPENT.get()
}

/// Adds `units` to [`spent`].
pub(crate) fn charge(units: u64) {
    SPENT.set(SPENT.get().saturating_add(units));
}
