//! The limits every target opens documents with.

use starlightpdf::limits::ResourcePolicyOptions;

/// Bytes one stream may decode to.
const DECODED: u64 = 1 << 18_u32;

/// Work units each operation with a work limit may take: a run to it takes well under 1 s
/// sanitized, where the library's own limit at [`DECODED`] takes seconds.
const WORK: u64 = 1 << 22_u32;

/// The resource policy's options: [`DECODED`] and [`WORK`].
pub(crate) fn limits() -> ResourcePolicyOptions {
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(DECODED);
    limits.work_limit = Some(WORK);
    limits
}
