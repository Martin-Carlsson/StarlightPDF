//! RSA signature verification (RFC 8017, 8.1.2 and 8.2.2); public keys only, so not constant-time.

use super::blocks::put;
use super::hash::Hash;
use super::modular::{self, Modulus};

/// The longest public exponent verified, in bits (FIPS 186-4, B.3.1).
pub(crate) const MAX_EXPONENT_BITS: usize = 256;

/// The longest modulus verified, in bits.
pub(crate) const MAX_MODULUS_BITS: usize = 4096;

/// The DER of `DigestInfo` up to the digest, for `hash` (RFC 8017, 9.2, note 1).
const fn digest_info(hash: Hash) -> &'static [u8] {
    match hash {
        Hash::Sha1 => &[
            0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2B, 0x0E, 0x03, 0x02, 0x1A, 0x05, 0x00, 0x04,
            0x14,
        ],
        Hash::Sha256 => &[
            0x30, 0x31, 0x30, 0x0D, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02,
            0x01, 0x05, 0x00, 0x04, 0x20,
        ],
        Hash::Sha384 => &[
            0x30, 0x41, 0x30, 0x0D, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02,
            0x02, 0x05, 0x00, 0x04, 0x30,
        ],
        Hash::Sha512 => &[
            0x30, 0x51, 0x30, 0x0D, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02,
            0x03, 0x05, 0x00, 0x04, 0x40,
        ],
    }
}

/// MGF1 with `hash` of `seed`, `length` bytes (RFC 8017, B.2.1).
fn mgf1(hash: Hash, seed: &[u8], length: usize) -> Vec<u8> {
    let mut mask = Vec::with_capacity(length.saturating_add(hash.size()));
    let mut input = seed.to_vec();
    let mut counter = [0; 4];
    input.extend_from_slice(&counter);
    for count in 0_u32.. {
        if mask.len() >= length {
            break;
        }
        put(&mut counter, count.into());
        if let Some(tail) = input.get_mut(seed.len()..) {
            tail.copy_from_slice(&counter);
        }
        mask.extend(hash.digest(&input));
    }
    mask.truncate(length);
    mask
}

/// EMSA-PSS verification of the encoded message `encoded` of `bits` bits (RFC 8017, 9.1.2).
fn pss_matches(
    (hash, mask, salt): (Hash, Hash, usize),
    digest: &[u8],
    encoded: &[u8],
    bits: usize,
) -> Option<()> {
    let size = hash.size();
    let rest = encoded.len().checked_sub(size)?.checked_sub(1)?;
    let padding = rest.checked_sub(salt)?.checked_sub(1)?;
    let (masked, tail) = encoded.split_at_checked(rest)?;
    let (expected, trailer) = tail.split_at_checked(size)?;
    let unused = encoded.len().checked_mul(8)?.checked_sub(bits)?;
    let top = 0xFF_u8.checked_shr(u32::try_from(unused).ok()?)?;
    if digest.len() != size || trailer != [0xBC] || masked.first()? & !top != 0 {
        return None;
    }
    let mut block: Vec<u8> = masked
        .iter()
        .zip(mgf1(mask, expected, masked.len()))
        .map(|(byte, mask_byte)| byte ^ mask_byte)
        .collect();
    *block.first_mut()? &= top;
    let (zeros, after) = block.split_at_checked(padding)?;
    let (&marker, salt_bytes) = after.split_first()?;
    if marker != 1 || zeros.iter().any(|&byte| byte != 0) {
        return None;
    }
    let mut message = vec![0; 8];
    message.extend_from_slice(digest);
    message.extend_from_slice(salt_bytes);
    (hash.digest(&message) == expected).then_some(())
}

/// The modulus's size in bits and RSAVP1 of `signature` (RFC 8017, 5.2.2), if the key is in range and the
/// signature as long as the modulus (8.1.2 and 8.2.2, steps 1 and 2).
fn recover(modulus: &[u8], exponent: &[u8], signature: &[u8]) -> Option<(usize, Vec<u64>)> {
    let modulus_limbs = modular::limbs(modulus);
    let bits = modular::bits(&modulus_limbs)
        .skip_while(|&bit| !bit)
        .count();
    let exponent_limbs = modular::limbs(exponent);
    let exponent_bits = modular::bits(&exponent_limbs)
        .skip_while(|&bit| !bit)
        .count();
    let length = bits.saturating_add(7) >> 3_u8;
    if bits > MAX_MODULUS_BITS
        || !(2..=MAX_EXPONENT_BITS).contains(&exponent_bits)
        || exponent_limbs.first()? & 1 == 0
        || signature.len() != length
    {
        return None;
    }
    let key = Modulus::new(modulus_limbs)?;
    let value = key
        .residue(&exponent_limbs)
        .and_then(|_| key.residue(&modular::limbs(signature)))?;
    let message = key.leave(&key.pow(&key.enter(&value), &exponent_limbs));
    Some((bits, message))
}

/// Whether `signature` is an RSASSA-PKCS1-v1_5 signature (RFC 8017, 8.2.2) of the `hash` digest `digest`.
///
/// The public key is `modulus`, `exponent` (big-endian). False for a key out of range.
pub(crate) fn verify_pkcs1(
    modulus: &[u8],
    exponent: &[u8],
    hash: Hash,
    digest: &[u8],
    signature: &[u8],
) -> bool {
    let Some((bits, message)) = recover(modulus, exponent, signature) else {
        return false;
    };
    let length = bits.saturating_add(7) >> 3_u8;
    let prefix = digest_info(hash);
    let Some(fill) = length
        .checked_sub(prefix.len())
        .and_then(|rest| rest.checked_sub(hash.size()))
        .and_then(|rest| rest.checked_sub(3))
        .filter(|&fill| fill >= 8 && digest.len() == hash.size())
    else {
        return false;
    };
    let mut expected = vec![0, 1];
    expected.resize(fill.saturating_add(2), 0xFF);
    expected.push(0);
    expected.extend_from_slice(prefix);
    expected.extend_from_slice(digest);
    modular::bytes(&message, length) == Some(expected)
}

/// Whether `signature` is an RSASSA-PSS signature (RFC 8017, 8.1.2) of the `hash` digest `digest`.
///
/// The mask is MGF1 over `mask`, the salt `salt` bytes long; the public key is `modulus`, `exponent`
/// (big-endian). False for a key out of range.
pub(crate) fn verify_pss(
    modulus: &[u8],
    exponent: &[u8],
    hash: Hash,
    mask: Hash,
    salt: usize,
    digest: &[u8],
    signature: &[u8],
) -> bool {
    recover(modulus, exponent, signature)
        .and_then(|(bits, message)| {
            let encoded_bits = bits.checked_sub(1)?;
            let encoded = modular::bytes(&message, encoded_bits.saturating_add(7) >> 3_u8)?;
            pss_matches((hash, mask, salt), digest, &encoded, encoded_bits)
        })
        .is_some()
}
