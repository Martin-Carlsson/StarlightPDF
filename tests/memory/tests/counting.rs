//! What a measurement counts: threads its work starts, not threads already running.

use core::hint::black_box;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use starlightpdf_memory::{allocated, peak};

/// The bytes the threads allocate.
const MIB: usize = 1 << 20;

/// A helper thread that allocated before the measurements allocates [`MIB`] during each.
///
/// # Panics
///
/// Unless both measurements stay below [`MIB`].
#[test]
fn other_threads_are_left_out() {
    let (go, rounds) = mpsc::channel();
    let (finished, done) = mpsc::channel();
    let helper = thread::spawn(move || {
        rounds.iter().try_for_each(|()| {
            drop(black_box(vec![1_u8; MIB]));
            finished.send(())
        })
    });
    let early = round(&go, &done);
    let (held_ran, held) = peak(|| round(&go, &done));
    let (total_ran, total) = allocated(|| round(&go, &done));
    drop(go);
    let ended = helper.join().is_ok_and(|sent| sent.is_ok());
    assert!(early && held_ran && total_ran && ended, "helper rounds");
    assert!(held < MIB, "peak {held}");
    assert!(total < MIB, "allocated {total}");
}

/// Asks the helper for a round and waits for its end; whether it ran.
fn round(go: &Sender<()>, done: &Receiver<()>) -> bool {
    go.send(()).is_ok() && done.recv().is_ok()
}

/// Work that starts a thread allocating [`MIB`] and joins it.
///
/// # Panics
///
/// Unless both measurements reach [`MIB`].
#[test]
fn started_thread_is_counted() {
    let started = || {
        thread::spawn(|| black_box(vec![1_u8; MIB]).len())
            .join()
            .is_ok_and(|length| length == MIB)
    };
    let (held_ran, held) = peak(started);
    let (total_ran, total) = allocated(started);
    assert!(held_ran && total_ran, "thread runs");
    assert!(held >= MIB, "peak {held}");
    assert!(total >= MIB, "allocated {total}");
}
