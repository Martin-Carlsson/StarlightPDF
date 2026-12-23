//! Whether a signature's signed bytes are intact and its signer trusted (ISO 32000-2:2020, 12.8.1;
//! RFC 5652, 5.4, 5.6; RFC 5280, 6.1).

use crate::PdfError;
use crate::cms::Cms;
use crate::store::Objects;
use crate::x509::Certificate;

/// Whether the bytes `range` names, read from the source of `objects`, are intact under the
/// signer `signer` of `cms`, which `contents`, the signature's `Contents`, holds.
///
/// Placeholder: checks only that `range` is `[0 a b c]` within the file; still to check that
/// bytes `a` to `b` are exactly one hexadecimal string of `contents`, that the digest of the two
/// ranges equals the message digest attribute and that the signature verifies under the signer's
/// key.
///
/// # Errors
///
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails.
pub(crate) fn intact(
    objects: Objects<'_>,
    (cms, signer): (&Cms<'_>, Option<&Certificate<'_>>),
    (range, contents): (Option<[u64; 4]>, &[u8]),
) -> Result<bool, PdfError> {
    let size = objects.file_length()?;
    let Some([0, gap, after, length]) = range else {
        return Ok(false);
    };
    if gap > after || after.checked_add(length).is_none_or(|end| end > size) {
        return Ok(false);
    }
    let _: (&Cms<'_>, Option<&Certificate<'_>>, &[u8]) = (cms, signer, contents);
    Ok(false)
}

/// Whether a path from the signer's certificate `signer` to one of `roots` validates at `time`
/// (RFC 5280, 6.1).
///
/// The path runs through `chain`, the CMS certificates, signer first; `roots` is concatenated
/// DER, `time` seconds since 1970-01-01T00:00:00Z. Placeholder: never.
pub(crate) const fn trusted(
    (signer, chain): (Option<&Certificate<'_>>, &[&[u8]]),
    roots: &[u8],
    time: i64,
) -> bool {
    let _: (Option<&Certificate<'_>>, &[&[u8]], &[u8], i64) = (signer, chain, roots, time);
    false
}
