//! Whether a signature's signed bytes are intact and its signer trusted (ISO 32000-2:2020, 12.8.1;
//! RFC 5652, 5.4, 5.6; RFC 5280, 6.1).

use super::VERIFY;
use crate::cms::Cms;
use crate::crypto::ecdsa::{self, Curve};
use crate::crypto::hash::Hash;
use crate::crypto::rsa;
use crate::crypto::sha1::Sha1;
use crate::crypto::sha2::{Sha256, Sha384, Sha512};
use crate::der::{INTEGER, Reader, SEQUENCE};
use crate::store::Objects;
use crate::syntax::is_white_space;
use crate::x509::{self, Certificate, PublicKey, Scheme};
use crate::{ErrorCode, PdfError};

/// The `keyUsage` bit `keyCertSign`, as [`x509::usage`] gives it (RFC 5280, 4.2.1.3).
const KEY_CERT_SIGN: u16 = 0b10_0000;

/// The most certificates on a path, signer and root included.
const PATH: usize = 8;

/// The bytes read from the source at a time.
const PIECE: usize = 0x1_0000;

/// The most certificate signatures one path search checks; past them it fails.
const SIGNATURE_CHECKS: u32 = 32;

/// The `keyUsage` bits `digitalSignature` and `nonRepudiation`.
const SIGNING: u16 = 0b11;

/// A digest being computed.
enum Hasher {
    /// SHA-1.
    Sha1(Sha1),
    /// SHA-256.
    Sha256(Sha256),
    /// SHA-384.
    Sha384(Sha384),
    /// SHA-512.
    Sha512(Sha512),
}

impl Hasher {
    /// The digest of the bytes given.
    fn finish(self) -> Vec<u8> {
        match self {
            Self::Sha1(state) => state.finish().to_vec(),
            Self::Sha256(state) => state.finish().to_vec(),
            Self::Sha384(state) => state.finish().to_vec(),
            Self::Sha512(state) => state.finish().to_vec(),
        }
    }

    /// A digest of `hash` over nothing yet.
    fn new(hash: Hash) -> Self {
        match hash {
            Hash::Sha1 => Self::Sha1(Sha1::default()),
            Hash::Sha256 => Self::Sha256(Sha256::default()),
            Hash::Sha384 => Self::Sha384(Sha384::default()),
            Hash::Sha512 => Self::Sha512(Sha512::default()),
        }
    }

    /// Hashes more bytes.
    fn update(&mut self, data: &[u8]) {
        match *self {
            Self::Sha1(ref mut state) => state.update(data),
            Self::Sha256(ref mut state) => state.update(data),
            Self::Sha384(ref mut state) => state.update(data),
            Self::Sha512(ref mut state) => state.update(data),
        }
    }
}

/// A search for a path to a root (RFC 5280, 6.1).
struct Search<'list, 'der> {
    /// The certificate signatures checked so far.
    checks: u32,
    /// The certificates that may stand between the signer and a root.
    pool: &'list [Certificate<'der>],
    /// The roots.
    roots: &'list [Certificate<'der>],
    /// The validation time, in seconds since 1970-01-01T00:00:00Z.
    time: i64,
}

impl<'list, 'der> Search<'list, 'der> {
    /// Whether the last of `path` leads to a root through issuers each valid for `below`
    /// certificates under it that are not self-issued (RFC 5280, 6.1.4 l, m).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past [`SIGNATURE_CHECKS`].
    fn climb(
        &mut self,
        path: &mut Vec<&'list Certificate<'der>>,
        below: u64,
    ) -> Result<bool, PdfError> {
        let Some(&child) = path.last() else {
            return Ok(false);
        };
        let candidates = self
            .roots
            .iter()
            .map(|found| (found, true))
            .chain(self.pool.iter().map(|found| (found, false)));
        for (candidate, root) in candidates {
            if candidate.subject != child.issuer
                || (!root && path.len().saturating_add(2) > PATH)
                || path.iter().any(|on| on.encoding == candidate.encoding)
                || !issues(candidate, below, self.time)
            {
                continue;
            }
            self.checks = self.checks.saturating_add(1);
            if self.checks > SIGNATURE_CHECKS {
                return Err(PdfError::new(ErrorCode::LimitExceeded, VERIFY));
            }
            if !signed_by(child, candidate) {
                continue;
            }
            if root {
                return Ok(true);
            }
            path.push(candidate);
            let self_issued = candidate.subject == candidate.issuer;
            if self.climb(path, below.saturating_add(u64::from(!self_issued)))? {
                return Ok(true);
            }
            let _: Option<&Certificate<'der>> = path.pop();
        }
        Ok(false)
    }
}

/// Whether `signature` is one in `scheme` under `key` of `digest`, a digest by `hash`.
fn checks(
    key: Option<PublicKey<'_>>,
    (scheme, hash): (Scheme, Hash),
    digest: &[u8],
    signature: &[u8],
) -> bool {
    match (scheme, key) {
        (Scheme::Pkcs1(_), Some(PublicKey::Rsa { exponent, modulus })) => {
            rsa::verify_pkcs1(modulus, exponent, hash, digest, signature)
        }
        (Scheme::Pss(parameters), Some(PublicKey::Rsa { exponent, modulus })) => {
            usable(parameters.mask).is_some_and(|mask_hash| {
                rsa::verify_pss(
                    modulus,
                    exponent,
                    hash,
                    mask_hash,
                    usize::from(parameters.salt),
                    digest,
                    signature,
                )
            })
        }
        (Scheme::Ecdsa(_), Some(PublicKey::Ec { curve, point })) => {
            let mut outer = Reader::new(signature);
            let mut pair = Reader::new(outer.expect(SEQUENCE).unwrap_or_default());
            let numbers = pair
                .expect(INTEGER)
                .and_then(x509::magnitude)
                .zip(pair.expect(INTEGER).and_then(x509::magnitude));
            let on = match curve {
                x509::Curve::P256 => Curve::P256,
                x509::Curve::P384 => Curve::P384,
            };
            numbers.is_some_and(|(first, second)| {
                outer.is_empty()
                    && pair.is_empty()
                    && ecdsa::verify(on, point, digest, first, second)
            })
        }
        _ => false,
    }
}

/// The digest by `hash` of the bytes `ranges` name, read from the source of `objects` in
/// [`PIECE`]s; `None` when the source ends first.
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails.
fn digested(
    objects: Objects<'_>,
    hash: Hash,
    ranges: [(u64, u64); 2],
) -> Result<Option<Vec<u8>>, PdfError> {
    let mut hasher = Hasher::new(hash);
    let mut buffer = vec![0; PIECE];
    for (start, length) in ranges {
        if !read(objects, (start, length), &mut buffer, |piece| {
            hasher.update(piece);
            true
        })? {
            return Ok(None);
        }
    }
    Ok(Some(hasher.finish()))
}

/// Whether the bytes from `start`, `length` long, in the source of `objects` are one hexadecimal
/// string, white space allowed, whose value is `contents` (ISO 32000-2:2020, 7.3.4.3).
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails.
fn hexadecimal(
    objects: Objects<'_>,
    (start, length): (u64, u64),
    contents: &[u8],
) -> Result<bool, PdfError> {
    let mut buffer = vec![0; PIECE];
    // Bytes read, the value's bytes matched and the high digit waiting for its low one.
    let (mut at, mut matched, mut high) = (0_u64, 0_usize, None);
    let last = length.saturating_sub(1);
    let whole = read(objects, (start, length), &mut buffer, |piece| {
        for &byte in piece {
            let place = at;
            at = at.saturating_add(1);
            let fits = match byte {
                b'<' => place == 0,
                b'>' => place == last && place > 0,
                _ if place == 0 || place == last => false,
                _ if is_white_space(byte) => true,
                _ => match (char::from(byte).to_digit(16), high.take()) {
                    (Some(low), Some(upper)) => {
                        let value = u32::wrapping_shl(upper, 4) | low;
                        let fit = contents
                            .get(matched)
                            .is_some_and(|&expected| u32::from(expected) == value);
                        matched = matched.saturating_add(1);
                        fit
                    }
                    (Some(digit), None) => {
                        high = Some(digit);
                        true
                    }
                    (None, _) => false,
                },
            };
            if !fits {
                return false;
            }
        }
        true
    })?;
    // A final odd digit is followed by 0 (7.3.4.3).
    if let Some(upper) = high {
        let fit = contents
            .get(matched)
            .is_some_and(|&expected| u32::from(expected) == u32::wrapping_shl(upper, 4));
        if !fit {
            return Ok(false);
        }
        matched = matched.saturating_add(1);
    }
    Ok(whole && length >= 2 && matched == contents.len())
}

/// Whether the bytes `range` names, read from the source of `objects`, are intact under the
/// signer `signer` of `cms`, which `contents`, the signature's `Contents`, holds.
///
/// `range` must be `[0 a b c]` within the file, the bytes `a` to `b` exactly one hexadecimal
/// string whose value is `contents`, the digest of the two ranges the message digest attribute,
/// the content type as RFC 5652, 5.3 requires, and the signature verify under the signer's key
/// (ISO 32000-2:2020, 12.8.1; RFC 5652, 5.4, 5.6).
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails.
pub(crate) fn intact(
    objects: Objects<'_>,
    (cms, signer): (&Cms<'_>, Option<&Certificate<'_>>),
    (range, contents): (Option<[u64; 4]>, &[u8]),
) -> Result<bool, PdfError> {
    let size = objects.file_length()?;
    let Some([0, gap, after, length]) = range else {
        return Ok(false);
    };
    let (Some(certificate), Some(digest), Some(scheme), Some(between)) = (
        signer,
        x509::hash(&cms.signer.digest).and_then(usable),
        x509::scheme(&cms.signer.signature_algorithm),
        after.checked_sub(gap),
    ) else {
        return Ok(false);
    };
    // Signed attributes must name content other than data (RFC 5652, 5.3).
    if after.checked_add(length).is_none_or(|end| end > size)
        || !cms.detached
        || (cms.signer.attributes.is_none() && !cms.data)
        || !hexadecimal(objects, (gap, between), contents)?
    {
        return Ok(false);
    }
    let hash = match scheme {
        Scheme::Pss(parameters) => match usable(parameters.hash) {
            Some(found) => found,
            None => return Ok(false),
        },
        Scheme::Ecdsa(_) | Scheme::Other | Scheme::Pkcs1(_) => digest,
    };
    let ranges = [(0, gap), (after, length)];
    let message = match cms.signer.attributes {
        Some(attributes) => {
            if digested(objects, digest, ranges)?.as_deref() != Some(attributes.digest) {
                return Ok(false);
            }
            // The attributes as a SET OF, not [0] IMPLICIT (RFC 5652, 5.4).
            let Some((_, rest)) = attributes.encoding.split_first() else {
                return Ok(false);
            };
            hash.digest(&[&[0x31], rest].concat())
        }
        None => match digested(objects, hash, ranges)? {
            Some(found) => found,
            None => return Ok(false),
        },
    };
    Ok(checks(
        x509::public_key(certificate.key),
        (scheme, hash),
        &message,
        cms.signer.signature,
    ))
}

/// Whether `certificate` may issue a certificate at `time` with `below` under it not self-issued.
///
/// It must be valid then, a CA whose `pathLenConstraint` allows them, with `keyCertSign` when
/// `keyUsage` is present and no unknown critical extension (RFC 5280, 6.1.3 a 2, 6.1.4 k to o).
fn issues(certificate: &Certificate<'_>, below: u64, time: i64) -> bool {
    usable_at(certificate, time)
        && matches!(
            certificate.constraints,
            Some((true, limit)) if limit.is_none_or(|most| below <= most)
        )
        && certificate
            .usage
            .is_none_or(|bits| bits & KEY_CERT_SIGN != 0)
}

/// Passes each piece of the bytes from `start`, `length` long, in the source of `objects` to
/// `each`, read into `buffer`, until it answers false; whether all were read and passed.
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails.
fn read(
    objects: Objects<'_>,
    (start, length): (u64, u64),
    buffer: &mut [u8],
    mut each: impl FnMut(&[u8]) -> bool,
) -> Result<bool, PdfError> {
    let (mut offset, mut left) = (start, length);
    while left > 0 {
        let want = usize::try_from(left).map_or(buffer.len(), |rest| rest.min(buffer.len()));
        let Some(slot) = buffer.get_mut(..want) else {
            return Ok(false);
        };
        let count = objects.input().read(offset, slot, objects.operation())?;
        let Some(piece) = slot.get(..count).filter(|piece| !piece.is_empty()) else {
            return Ok(false);
        };
        if !each(piece) {
            return Ok(false);
        }
        let step = u64::try_from(count).unwrap_or(u64::MAX);
        offset = offset.saturating_add(step);
        left = left.saturating_sub(step);
    }
    Ok(true)
}

/// The certificates of `roots`, concatenated DER (RFC 5280, 4.1).
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] when one is malformed.
pub(crate) fn roots(roots: &[u8]) -> Result<Vec<Certificate<'_>>, PdfError> {
    let mut reader = Reader::new(roots);
    let mut found = Vec::new();
    while !reader.is_empty() {
        let certificate = reader
            .element()
            .and_then(|element| Certificate::parse(element.encoding))
            .ok_or_else(|| PdfError::new(ErrorCode::InvalidArgument, VERIFY))?;
        found.push(certificate);
    }
    Ok(found)
}

/// Whether `issuer`'s key verifies the signature of `certificate` (RFC 5280, 6.1.3 a 1).
fn signed_by(certificate: &Certificate<'_>, issuer: &Certificate<'_>) -> bool {
    let Some(signature) = certificate.signature else {
        return false;
    };
    let scheme = x509::scheme(&certificate.signature_algorithm);
    let named = match scheme {
        Some(Scheme::Ecdsa(found) | Scheme::Pkcs1(Some(found))) => Some(found),
        Some(Scheme::Pss(parameters)) => Some(parameters.hash),
        Some(Scheme::Other | Scheme::Pkcs1(None)) | None => None,
    };
    match (scheme, named.and_then(usable)) {
        (Some(found), Some(hash)) => checks(
            x509::public_key(issuer.key),
            (found, hash),
            &hash.digest(certificate.tbs),
            signature,
        ),
        _ => false,
    }
}

/// Whether a path from the signer's certificate `signer` to one of `roots` validates at `time`
/// (RFC 5280, 6.1).
///
/// The path runs through `chain`, the CMS certificates, signer first, at most [`PATH`]
/// certificates long; `time` is seconds since 1970-01-01T00:00:00Z. Every certificate is valid
/// then, the root's too; each issuer a CA with `keyCertSign` when `keyUsage` is present, within its
/// `pathLenConstraint`; the signer with `digitalSignature` or `nonRepudiation` when `keyUsage` is
/// present; none with a critical extension unknown. A signer that is a root is trusted.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past [`SIGNATURE_CHECKS`] signature checks.
pub(crate) fn trusted(
    (signer, chain): (Option<&Certificate<'_>>, &[&[u8]]),
    roots: &[Certificate<'_>],
    time: i64,
) -> Result<bool, PdfError> {
    let Some(leaf) = signer.filter(|found| {
        usable_at(found, time) && found.usage.is_none_or(|bits| bits & SIGNING != 0)
    }) else {
        return Ok(false);
    };
    if roots.iter().any(|root| root.encoding == leaf.encoding) {
        return Ok(true);
    }
    let pool: Vec<Certificate<'_>> = chain
        .iter()
        .skip(1)
        .filter(|&&encoding| !roots.iter().any(|root| root.encoding == encoding))
        .filter_map(|&encoding| Certificate::parse(encoding))
        .collect();
    let mut search = Search {
        checks: 0,
        pool: &pool,
        roots,
        time,
    };
    search.climb(&mut vec![leaf], 0)
}

/// The digest `hash` names, when one the library computes.
const fn usable(hash: x509::Hash) -> Option<Hash> {
    match hash {
        x509::Hash::Sha1 => Some(Hash::Sha1),
        x509::Hash::Sha224 => None,
        x509::Hash::Sha256 => Some(Hash::Sha256),
        x509::Hash::Sha384 => Some(Hash::Sha384),
        x509::Hash::Sha512 => Some(Hash::Sha512),
    }
}

/// Whether `certificate` is valid at `time` and has no unknown critical extension
/// (RFC 5280, 6.1.3 a 2, 6.1.4 o, 6.1.5 f).
const fn usable_at(certificate: &Certificate<'_>, time: i64) -> bool {
    certificate.not_before <= time && time <= certificate.not_after && !certificate.unknown_critical
}
