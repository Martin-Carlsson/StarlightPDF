//! Scripts that need a shaping engine beyond the default one (Microsoft Typography, script development specifications).

use crate::pull::number;

/// Where each run of their characters starts and where it has ended, in order: code points of three big-endian bytes.
static EDGES: &[u8] = include_bytes!("../../data/scripts.bin");

/// Whether `character` is of such a script by its `Script` property (Unicode Character Database 16.0).
pub(crate) fn refused(character: char) -> bool {
    let wanted = u32::from(character);
    let passed = EDGES
        .as_chunks::<3>()
        .0
        .partition_point(|edge| number(edge) <= wanted);
    passed & 1 == 1
}
