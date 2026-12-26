//! Characters' scripts by their `Script` property (UAX #24; Unicode Character Database 16.0).

use crate::pull::number;

/// Where each run of characters of scripts that need a shaping engine beyond the default one (Microsoft Typography, script development specifications) starts and where it has ended, in order: code points of three big-endian bytes.
static EDGES: &[u8] = include_bytes!("../../data/scripts.bin");

/// Where each run of characters of one tag starts, in order, a code point of three big-endian bytes, and that tag, zeros where [`tag`] gives none.
static TAGS: &[u8] = include_bytes!("../../data/script-tags.bin");

/// Whether `character` is of a script that needs a shaping engine beyond the default one.
pub(crate) fn refused(character: char) -> bool {
    let wanted = u32::from(character);
    let passed = EDGES
        .as_chunks::<3>()
        .0
        .partition_point(|edge| number(edge) <= wanted);
    passed & 1 == 1
}

/// The OpenType script tag of `character`, `DFLT` for one of no script; none for one that takes that
/// of its neighbor (UAX #24, 5.1).
pub(crate) fn tag(character: char) -> Option<[u8; 4]> {
    let wanted = u32::from(character);
    let runs = TAGS.as_chunks::<7>().0;
    let passed = runs.partition_point(|run| {
        run.first_chunk::<3>()
            .is_some_and(|at| number(at) <= wanted)
    });
    let run = runs.get(passed.checked_sub(1)?)?;
    run.last_chunk::<4>()
        .copied()
        .filter(|found| *found != [0; 4])
}
