//! Published test vectors.

mod md5_lengths;
#[cfg(feature = "signing")]
mod rsa_sigver;
#[cfg(feature = "signing")]
mod vectors;

use core::slice;
use core::str;

use super::aes::Aes;
#[cfg(feature = "signing")]
use super::ecdsa::{self, Curve};
#[cfg(feature = "signing")]
use super::hash::Hash;
use super::md5::Md5;
use super::rc4::Rc4;
#[cfg(feature = "signing")]
use super::rsa;
#[cfg(feature = "signing")]
use super::sha1::Sha1;
use super::sha2::{sha256, sha384, sha512};
use md5_lengths::MD5_LENGTHS;
#[cfg(feature = "signing")]
use rsa_sigver::{RSA_SIGVER_15, RSA_SIGVER_PSS};
#[cfg(feature = "signing")]
use vectors::{ECDSA_SIGVER, RSA_PSS};

/// FIPS 197, Appendix C.1 (AES-128), C.3 (AES-256): key, plaintext, ciphertext.
///
/// # Panics
///
/// If encrypting or decrypting a vector gives other bytes.
#[test]
fn aes_fips_197() {
    for (key, plain, cipher) in [
        (
            "000102030405060708090a0b0c0d0e0f",
            "00112233445566778899aabbccddeeff",
            "69c4e0d86a7b0430d8cdb78070b4c55a",
        ),
        (
            "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f",
            "00112233445566778899aabbccddeeff",
            "8ea2b7ca516745bfeafc49904b496089",
        ),
    ] {
        let aes = hex(key).and_then(|bytes| Aes::new(&bytes));
        let mut encrypted = block(plain);
        let mut decrypted = block(cipher);
        if let (Some(cipher_key), Some(enc), Some(dec)) =
            (aes.as_ref(), encrypted.as_mut(), decrypted.as_mut())
        {
            cipher_key.encrypt_cbc(&[0; 16], enc);
            cipher_key.decrypt_cbc(&mut [0; 16], slice::from_mut(dec));
        }
        assert_eq!(encrypted, block(cipher), "encrypting with key {key}");
        assert_eq!(decrypted, block(plain), "decrypting with key {key}");
    }
}

/// The 16 bytes of 32 hex digits.
fn block(digits: &str) -> Option<[u8; 16]> {
    hex(digits)?.try_into().ok()
}

/// Whether ECDSA on `curve` accepts the signature (`r`, `s`) of `message` hashed with `hash` under the key
/// (`qx`, `qy`), all hex; `None` if the hex is malformed.
#[cfg(feature = "signing")]
fn ecdsa_accepts(
    curve: Curve,
    hash: Hash,
    [message, qx, qy, r_hex, s_hex]: [&str; 5],
) -> Option<bool> {
    Some(ecdsa::verify(
        curve,
        &hex(&format!("04{qx}{qy}"))?,
        &hash.digest(&hex(message)?),
        &hex(r_hex)?,
        &hex(s_hex)?,
    ))
}

/// NIST CAVP, FIPS 186-3 ECDSA `SigVer.rsp`, sections P-256 and P-384 with SHA-1, SHA-256, SHA-384 and
/// SHA-512: verifying (FIPS 186-5, 6.4.2) gives each vector's published result.
///
/// # Panics
///
/// If a vector's verification differs from its result.
#[cfg(feature = "signing")]
#[test]
fn ecdsa_nist_sigver() {
    for (section, curve, hash, vectors) in ECDSA_SIGVER {
        for (index, (message, qx, qy, r_hex, s_hex, valid)) in vectors.into_iter().enumerate() {
            assert_eq!(
                ecdsa_accepts(curve, hash, [message, qx, qy, r_hex, s_hex]),
                Some(valid),
                "[{section}] vector {index}"
            );
        }
    }
}

/// The bytes of pairs of hex digits.
fn hex(digits: &str) -> Option<Vec<u8>> {
    digits
        .as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(str::from_utf8(pair).ok()?, 16).ok())
        .collect()
}

/// RFC 1321, 3: messages of 0 to 200 bytes, hashed whole and in two parts split at every place.
///
/// # Panics
///
/// If a digest differs from the table's.
#[test]
fn md5_every_length_and_split() {
    let bytes: Vec<u8> = (0..200).collect();
    for (length, digest) in MD5_LENGTHS.into_iter().enumerate() {
        let message = bytes.get(..length).unwrap_or_default();
        assert_eq!(message.len(), length, "message length");
        let expected = hex(digest);
        let mut whole = Md5::default();
        whole.update(message);
        assert_eq!(
            Some(whole.finish().to_vec()),
            expected,
            "MD5 of {length} bytes"
        );
        for split in 0..=length {
            let (head, tail) = message.split_at(split);
            let mut parts = Md5::default();
            parts.update(head);
            parts.update(tail);
            assert_eq!(
                Some(parts.finish().to_vec()),
                expected,
                "MD5 of {length} bytes split at {split}"
            );
        }
    }
}

/// RFC 1321, A.5: the test suite, hashed whole and a byte at a time.
///
/// # Panics
///
/// If a digest differs from the vector's.
#[test]
fn md5_rfc_1321() {
    for (message, digest) in [
        ("", "d41d8cd98f00b204e9800998ecf8427e"),
        ("a", "0cc175b9c0f1b6a831c399e269772661"),
        ("abc", "900150983cd24fb0d6963f7d28e17f72"),
        ("message digest", "f96b697d7cb7938d525a2f31aaf161d0"),
        (
            "abcdefghijklmnopqrstuvwxyz",
            "c3fcd3d76192e4007dfb496cca67e13b",
        ),
        (
            "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
            "d174ab98d277d9f5a5611c2c9f419d9f",
        ),
        (
            "12345678901234567890123456789012345678901234567890123456789012345678901234567890",
            "57edf4a22be3c955ac49da2e2107b67a",
        ),
    ] {
        let mut whole = Md5::default();
        whole.update(message.as_bytes());
        assert_eq!(
            Some(whole.finish().to_vec()),
            hex(digest),
            "MD5 of \"{message}\""
        );
        let mut bytewise = Md5::default();
        for byte in message.as_bytes() {
            bytewise.update(slice::from_ref(byte));
        }
        assert_eq!(
            Some(bytewise.finish().to_vec()),
            hex(digest),
            "MD5 of \"{message}\" a byte at a time"
        );
    }
}

/// Whether RSASSA-PSS accepts a signature, the signature with a byte changed, and another digest.
///
/// SHA-1, MGF1 with SHA-1 and a 20-byte salt; all hex. `None` if the hex is malformed.
#[cfg(feature = "signing")]
fn pss_accepts(
    (modulus, exponent, message, signature): (&str, &str, &str, &str),
) -> Option<[bool; 3]> {
    let key_modulus = hex(modulus)?;
    let key_exponent = hex(exponent)?;
    let verify = |digest: &[u8], bytes: &[u8]| {
        rsa::verify_pss(
            &key_modulus,
            &key_exponent,
            Hash::Sha1,
            Hash::Sha1,
            20,
            digest,
            bytes,
        )
    };
    let genuine = hex(signature)?;
    let mut tampered = genuine.clone();
    *tampered.last_mut()? ^= 1;
    let right = Hash::Sha1.digest(&hex(message)?);
    let mut wrong = right.clone();
    *wrong.first_mut()? ^= 1;
    Some([
        verify(&right, &genuine),
        verify(&right, &tampered),
        verify(&wrong, &genuine),
    ])
}

/// RFC 6229, 2: keystream at offsets 0, 16, 1536 and 4096 of the 40- and 128-bit keys.
///
/// # Panics
///
/// If the keystream differs from a vector.
#[test]
fn rc4_rfc_6229() {
    for (key, vectors) in [
        (
            "0102030405",
            [
                (0, "b2396305f03dc027ccc3524a0a1118a8"),
                (16, "6982944f18fc82d589c403a47a0d0919"),
                (1536, "d8729db41882259bee4f825325f5a130"),
                (4096, "ff25b58995996707e51fbdf08b34d875"),
            ],
        ),
        (
            "0102030405060708090a0b0c0d0e0f10",
            [
                (0, "9ac7cc9a609d1ef7b2932899cde41b97"),
                (16, "5248c4959014126a6e8a84f11d1a9e1c"),
                (1536, "ffa0b514647ec04f6306b892ae661181"),
                (4096, "a36a4c301ae8ac13610ccbc12256cacc"),
            ],
        ),
    ] {
        let mut stream = vec![0_u8; 4112];
        if let Some(mut rc4) = hex(key).and_then(|bytes| Rc4::new(&bytes)) {
            let (head, tail) = stream.split_at_mut(1536);
            rc4.apply(head);
            rc4.apply(tail);
        }
        for (offset, expected) in vectors {
            assert_eq!(
                stream
                    .get(offset..)
                    .and_then(|rest| rest.get(..16))
                    .map(<[u8]>::to_vec),
                hex(expected),
                "key {key} at offset {offset}"
            );
        }
    }
}

/// Whether RSA under the key `modulus`, `exponent` accepts `signature` of `message` hashed with `hash`: by
/// RSASSA-PSS with MGF1 over `hash` and a `salt`-byte salt, or without one by RSASSA-PKCS1-v1_5.
///
/// All are hex integers, as in NIST's files, which may drop the leading zeros of the 128-byte message and of
/// the signature, as long as the modulus. `None` if the hex is malformed.
#[cfg(feature = "signing")]
fn rsa_accepts(
    hash: Hash,
    salt: Option<usize>,
    [modulus, exponent, message, signature]: [&str; 4],
) -> Option<bool> {
    let padded = |digits: &str, width: usize| hex(&format!("{digits:0>width$}"));
    let key_modulus = hex(modulus)?;
    let key_exponent = padded(exponent, exponent.len().next_multiple_of(2))?;
    let digest = hash.digest(&padded(message, 256)?);
    let bytes = padded(signature, modulus.len())?;
    Some(salt.map_or_else(
        || rsa::verify_pkcs1(&key_modulus, &key_exponent, hash, &digest, &bytes),
        |length| {
            rsa::verify_pss(
                &key_modulus,
                &key_exponent,
                hash,
                hash,
                length,
                &digest,
                &bytes,
            )
        },
    ))
}

/// NIST CAVP, FIPS 186-3 RSA `SigVer15_186-3.rsp` and `SigVerPSS_186-3.rsp`: verifying (FIPS 186-4, 5.5;
/// RFC 8017, 8.1.2 and 8.2.2) gives each vector's published result.
///
/// Sections with SHA-1, SHA-256, SHA-384 and SHA-512.
///
/// # Panics
///
/// If a vector's verification differs from its result.
#[cfg(feature = "signing")]
#[test]
fn rsa_nist_sigver() {
    for (file, sections) in [
        ("SigVer15_186-3.rsp", &RSA_SIGVER_15),
        ("SigVerPSS_186-3.rsp", &RSA_SIGVER_PSS),
    ] {
        for &(section, hash, salt, keys) in sections {
            let vectors = keys
                .into_iter()
                .flat_map(|(modulus, vectors)| vectors.map(|vector| (modulus, vector)));
            for (index, (modulus, (exponent, message, signature, valid))) in vectors.enumerate() {
                assert_eq!(
                    rsa_accepts(hash, salt, [modulus, exponent, message, signature]),
                    Some(valid),
                    "{file} [{section}] vector {index}"
                );
            }
        }
    }
}

/// RFC 8017, 8.1.2 and 9.1.2; RSA Laboratories' "Test vectors for RSASSA-PSS" (PKCS #1 v2.1).
///
/// The first example of each key (1024 to 1031, 1536 and 2048 bits) verifies, and fails with a signature byte
/// changed or another digest.
///
/// # Panics
///
/// If verifying a vector gives another result.
#[cfg(feature = "signing")]
#[test]
fn rsa_pss_pkcs_1() {
    for (key, vector) in (1_usize..).zip(RSA_PSS) {
        assert_eq!(
            pss_accepts(vector),
            Some([true, false, false]),
            "example {key}.1"
        );
    }
}

/// FIPS 180-4, 6.1; NIST's SHA-1 examples: "abc" and the 448-bit message, hashed whole and a byte at a time.
///
/// # Panics
///
/// If a digest differs from the vector's.
#[cfg(feature = "signing")]
#[test]
fn sha1_fips_180_4() {
    for (message, digest) in [
        ("abc", "a9993e364706816aba3e25717850c26c9cd0d89d"),
        (
            "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1",
        ),
    ] {
        let mut whole = Sha1::default();
        whole.update(message.as_bytes());
        assert_eq!(
            Some(whole.finish().to_vec()),
            hex(digest),
            "SHA-1 of {message}"
        );
        let mut bytewise = Sha1::default();
        for byte in message.as_bytes() {
            bytewise.update(slice::from_ref(byte));
        }
        assert_eq!(
            Some(bytewise.finish().to_vec()),
            hex(digest),
            "SHA-1 of {message} a byte at a time"
        );
    }
}

/// FIPS 180-4, 6.2; NIST's SHA-256 examples: "abc" and the 448-bit message.
///
/// # Panics
///
/// If a digest differs from the vector's.
#[test]
fn sha256_fips_180_4() {
    for (message, digest) in [
        (
            "abc",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
        (
            "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
        ),
    ] {
        assert_eq!(
            Some(sha256(message.as_bytes()).to_vec()),
            hex(digest),
            "SHA-256 of {message}"
        );
    }
}

/// FIPS 180-4, 6.5; NIST's SHA-384 examples: "abc" and the 896-bit message.
///
/// # Panics
///
/// If a digest differs from the vector's.
#[test]
fn sha384_fips_180_4() {
    for (message, digest) in [
        (
            "abc",
            "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7",
        ),
        (
            "abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu",
            "09330c33f71147e83d192fc782cd1b4753111b173b3b05d22fa08086e3b0f712fcc7c71a557e2db966c3e9fa91746039",
        ),
    ] {
        assert_eq!(
            Some(sha384(message.as_bytes()).to_vec()),
            hex(digest),
            "SHA-384 of {message}"
        );
    }
}

/// FIPS 180-4, 6.4; NIST's SHA-512 examples: "abc" and the 896-bit message.
///
/// # Panics
///
/// If a digest differs from the vector's.
#[test]
fn sha512_fips_180_4() {
    for (message, digest) in [
        (
            "abc",
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
        ),
        (
            "abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu",
            "8e959b75dae313da8cf4f72814fc143f8f7779c6eb9f7fa17299aeadb6889018501d289e4900f7e4331b99dec4b5433ac7d329eeb6dd26545e96e55b874be909",
        ),
    ] {
        assert_eq!(
            Some(sha512(message.as_bytes()).to_vec()),
            hex(digest),
            "SHA-512 of {message}"
        );
    }
}
