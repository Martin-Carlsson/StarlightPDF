//! X.509 certificates (RFC 5280, 4.1), their algorithms and keys, and names as text (RFC 4514).

use core::str;

use crate::der::{
    self, BIT_STRING, BOOLEAN, Element, INTEGER, NULL, OCTET_STRING, OID, Reader, SEQUENCE, SET,
};

/// The tags of strings of ASCII characters: `NumericString`, `PrintableString`, `IA5String` and
/// `VisibleString`.
const ASCII_STRINGS: [u8; 4] = [0x12, 0x13, 0x16, 0x1A];

/// `basicConstraints` (RFC 5280, 4.2.1.9).
const BASIC_CONSTRAINTS: &[u8] = &[0x55, 0x1D, 0x13];

/// The tag of a `BMPString`.
const BMP_STRING: u8 = 0x1E;

/// `id-ecPublicKey` (RFC 5480, 2.1.1).
#[cfg(feature = "signing")]
const EC_PUBLIC_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];

/// The digest algorithms by identifier (RFC 3370, 2.1; RFC 5754, 2).
const HASHES: [(&[u8], Hash); 5] = [
    (&[0x2B, 0x0E, 0x03, 0x02, 0x1A], Hash::Sha1),
    (
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x04],
        Hash::Sha224,
    ),
    (
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01],
        Hash::Sha256,
    ),
    (
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02],
        Hash::Sha384,
    ),
    (
        &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03],
        Hash::Sha512,
    ),
];

/// `keyUsage` (RFC 5280, 4.2.1.3).
const KEY_USAGE: &[u8] = &[0x55, 0x1D, 0x0F];

/// `id-mgf1` (RFC 8017, B.2.1).
#[cfg(feature = "signing")]
const MGF1: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x08];

/// `secp256r1` (RFC 5480, 2.1.1.1).
#[cfg(feature = "signing")]
const P256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07];

/// `secp384r1` (RFC 5480, 2.1.1.1).
#[cfg(feature = "signing")]
const P384: &[u8] = &[0x2B, 0x81, 0x04, 0x00, 0x22];

/// Extensions path validation recognizes but does not enforce.
///
/// They are `subjectAltName`, `nameConstraints`, `certificatePolicies`, `policyMappings`,
/// `policyConstraints` and `inhibitAnyPolicy` (RFC 5280, 4.2.1.6, 4.2.1.10, 4.2.1.4, 4.2.1.5,
/// 4.2.1.11, 4.2.1.14).
const RECOGNIZED: [&[u8]; 6] = [
    &[0x55, 0x1D, 0x11],
    &[0x55, 0x1D, 0x1E],
    &[0x55, 0x1D, 0x20],
    &[0x55, 0x1D, 0x21],
    &[0x55, 0x1D, 0x24],
    &[0x55, 0x1D, 0x36],
];

/// `rsaEncryption` (RFC 8017, A.1).
#[cfg(feature = "signing")]
const RSA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x01];

/// `id-RSASSA-PSS` (RFC 8017, A.2.3).
#[cfg(feature = "signing")]
const RSASSA_PSS: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0A];

/// The signature algorithms by identifier, but RSASSA-PSS (RFC 3279, 2.2; RFC 5758, 3.2;
/// RFC 8017, A.2.4).
#[cfg(feature = "signing")]
const SCHEMES: [(&[u8], Scheme); 11] = [
    (RSA, Scheme::Pkcs1(None)),
    (
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x05],
        Scheme::Pkcs1(Some(Hash::Sha1)),
    ),
    (
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B],
        Scheme::Pkcs1(Some(Hash::Sha256)),
    ),
    (
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0C],
        Scheme::Pkcs1(Some(Hash::Sha384)),
    ),
    (
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0D],
        Scheme::Pkcs1(Some(Hash::Sha512)),
    ),
    (
        &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0E],
        Scheme::Pkcs1(Some(Hash::Sha224)),
    ),
    (
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x01],
        Scheme::Ecdsa(Hash::Sha1),
    ),
    (
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x01],
        Scheme::Ecdsa(Hash::Sha224),
    ),
    (
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02],
        Scheme::Ecdsa(Hash::Sha256),
    ),
    (
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x03],
        Scheme::Ecdsa(Hash::Sha384),
    ),
    (
        &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x04],
        Scheme::Ecdsa(Hash::Sha512),
    ),
];

/// The short names of attribute types (RFC 4514, 3).
const SHORT_NAMES: [(&[u8], &str); 9] = [
    (&[0x55, 0x04, 0x03], "CN"),
    (&[0x55, 0x04, 0x06], "C"),
    (&[0x55, 0x04, 0x07], "L"),
    (&[0x55, 0x04, 0x08], "ST"),
    (&[0x55, 0x04, 0x09], "STREET"),
    (&[0x55, 0x04, 0x0A], "O"),
    (&[0x55, 0x04, 0x0B], "OU"),
    (
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x01],
        "UID",
    ),
    (
        &[0x09, 0x92, 0x26, 0x89, 0x93, 0xF2, 0x2C, 0x64, 0x01, 0x19],
        "DC",
    ),
];

/// `subjectKeyIdentifier` (RFC 5280, 4.2.1.2).
const SUBJECT_KEY_IDENTIFIER: &[u8] = &[0x55, 0x1D, 0x0E];

/// The tag of a `TeletexString`, read as Latin-1.
const TELETEX_STRING: u8 = 0x14;

/// The tag of a `UniversalString`.
const UNIVERSAL_STRING: u8 = 0x1C;

/// The tag of a `UTF8String`.
const UTF8_STRING: u8 = 0x0C;

/// An `AlgorithmIdentifier` (RFC 5280, 4.1.1.2).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Algorithm<'der> {
    /// The algorithm's object identifier, its contents octets.
    pub oid: &'der [u8],
    /// The parameters, when present.
    pub parameters: Option<Element<'der>>,
}

/// A certificate (RFC 5280, 4.1).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Certificate<'der> {
    /// `basicConstraints`, when present: `cA` and `pathLenConstraint` (RFC 5280, 4.2.1.9).
    #[cfg(feature = "signing")]
    pub constraints: Option<(bool, Option<u64>)>,
    /// The whole encoding.
    pub encoding: &'der [u8],
    /// The issuer's `Name`, its whole encoding.
    pub issuer: &'der [u8],
    /// The `SubjectPublicKeyInfo` contents, for [`public_key`].
    #[cfg(feature = "signing")]
    pub key: &'der [u8],
    /// The `subjectKeyIdentifier` extension's key identifier (RFC 5280, 4.2.1.2).
    pub key_identifier: Option<&'der [u8]>,
    /// The end of the validity period, in seconds since 1970-01-01T00:00:00Z (RFC 5280, 4.1.2.5).
    #[cfg(feature = "signing")]
    pub not_after: i64,
    /// The start of the validity period.
    #[cfg(feature = "signing")]
    pub not_before: i64,
    /// The serial number, its contents octets.
    pub serial: &'der [u8],
    /// The signature's octets; `None` with unused bits (RFC 5280, 4.1.1.3).
    #[cfg(feature = "signing")]
    pub signature: Option<&'der [u8]>,
    /// The signature algorithm (RFC 5280, 4.1.1.2).
    #[cfg(feature = "signing")]
    pub signature_algorithm: Algorithm<'der>,
    /// The subject's `Name`, its whole encoding.
    pub subject: &'der [u8],
    /// The `TBSCertificate`, its whole encoding, which the signature signs (RFC 5280, 4.1.1.1).
    #[cfg(feature = "signing")]
    pub tbs: &'der [u8],
    /// Whether a critical extension is neither read nor [recognized](RECOGNIZED)
    /// (RFC 5280, 4.2).
    #[cfg(feature = "signing")]
    pub unknown_critical: bool,
    /// `keyUsage`, when present, as [`usage`] gives it (RFC 5280, 4.2.1.3).
    #[cfg(feature = "signing")]
    pub usage: Option<u16>,
}

impl<'der> Certificate<'der> {
    /// The certificate encoded as `encoding`; `None` when malformed. Its validity times and the
    /// extensions `basicConstraints`, `keyUsage` and `subjectKeyIdentifier` must decode.
    pub(crate) fn parse(encoding: &'der [u8]) -> Option<Self> {
        let mut outer = Reader::new(encoding);
        let whole = outer.element().filter(|found| found.tag == SEQUENCE)?;
        let mut parts = Reader::new(whole.contents);
        let tbs = parts.element().filter(|found| found.tag == SEQUENCE)?;
        let signature_algorithm = algorithm(parts.expect(SEQUENCE)?)?;
        let (signature, unused) = der::bits(parts.expect(BIT_STRING)?)?;
        if !outer.is_empty() || !parts.is_empty() {
            return None;
        }
        let mut fields = Reader::new(tbs.contents);
        if let Some(version) = fields.optional(0xA0) {
            let mut inner = Reader::new(version.contents);
            if der::small(inner.expect(INTEGER)?)? > 2 || !inner.is_empty() {
                return None;
            }
        }
        let serial = fields.expect(INTEGER)?;
        let _algorithm = algorithm(fields.expect(SEQUENCE)?)?;
        let issuer = fields.element().filter(|found| found.tag == SEQUENCE)?;
        let mut validity = Reader::new(fields.expect(SEQUENCE)?);
        let not_before = der::time(&validity.element()?)?;
        let not_after = der::time(&validity.element()?)?;
        let subject = fields.element().filter(|found| found.tag == SEQUENCE)?;
        let key = fields.expect(SEQUENCE)?;
        let _issuer_unique = fields.optional(0x81);
        let _subject_unique = fields.optional(0x82);
        let read = match fields.optional(0xA3) {
            Some(found) => extensions(found.contents)?,
            None => Extensions::default(),
        };
        #[cfg(not(feature = "signing"))]
        let _: (Algorithm<'_>, &[u8], u8, (i64, i64), Element<'_>) = (
            signature_algorithm,
            signature,
            unused,
            (not_before, not_after),
            tbs,
        );
        #[cfg(not(feature = "signing"))]
        let _: (bool, Option<u16>) = (read.unknown_critical, read.usage);
        #[cfg(not(feature = "signing"))]
        let _: Option<(bool, Option<u64>)> = read.constraints;
        (!serial.is_empty() && validity.is_empty() && fields.is_empty() && key_info(key)).then_some(
            Self {
                #[cfg(feature = "signing")]
                constraints: read.constraints,
                encoding: whole.encoding,
                issuer: issuer.encoding,
                #[cfg(feature = "signing")]
                key,
                key_identifier: read.identifier,
                #[cfg(feature = "signing")]
                not_after,
                #[cfg(feature = "signing")]
                not_before,
                serial,
                #[cfg(feature = "signing")]
                signature: (unused == 0).then_some(signature),
                #[cfg(feature = "signing")]
                signature_algorithm,
                subject: subject.encoding,
                #[cfg(feature = "signing")]
                tbs: tbs.encoding,
                #[cfg(feature = "signing")]
                unknown_critical: read.unknown_critical,
                #[cfg(feature = "signing")]
                usage: read.usage,
            },
        )
    }
}

/// An elliptic curve.
#[cfg(feature = "signing")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Curve {
    /// P-256 (FIPS 186-5, 6.1.1; RFC 5480, 2.1.1.1).
    P256,
    /// P-384.
    P384,
}

/// What [`extensions`] reads.
#[derive(Clone, Copy, Debug, Default)]
struct Extensions<'der> {
    /// `basicConstraints`: `cA` and `pathLenConstraint`.
    constraints: Option<(bool, Option<u64>)>,
    /// The `subjectKeyIdentifier`'s key identifier.
    identifier: Option<&'der [u8]>,
    /// Whether a critical extension is neither read nor [recognized](RECOGNIZED).
    unknown_critical: bool,
    /// `keyUsage`.
    usage: Option<u16>,
}

/// A digest algorithm (FIPS 180-4).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Hash {
    /// SHA-1.
    Sha1,
    /// SHA-224.
    Sha224,
    /// SHA-256.
    Sha256,
    /// SHA-384.
    Sha384,
    /// SHA-512.
    Sha512,
}

/// RSASSA-PSS parameters (RFC 4055, 3.1).
#[cfg(feature = "signing")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Pss {
    /// The digest.
    pub hash: Hash,
    /// The digest of MGF1.
    pub mask: Hash,
    /// The salt's length in bytes.
    pub salt: u8,
}

/// A subject public key (RFC 5280, 4.1.2.7).
#[cfg(feature = "signing")]
#[derive(Clone, Copy, Debug)]
pub(crate) enum PublicKey<'der> {
    /// An elliptic curve key (RFC 5480, 2.2).
    Ec {
        /// The curve.
        curve: Curve,
        /// The point as encoded, `04 || X || Y` when uncompressed (SEC 1, 2.3.3).
        point: &'der [u8],
    },
    /// A key of another type, or on another curve.
    Other,
    /// An RSA key (RFC 8017, A.1.1), from `rsaEncryption` or `id-RSASSA-PSS`.
    Rsa {
        /// The public exponent, big-endian, without leading zeros.
        exponent: &'der [u8],
        /// The modulus, big-endian, without leading zeros.
        modulus: &'der [u8],
    },
}

/// A signature algorithm.
#[cfg(feature = "signing")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Scheme {
    /// ECDSA with the digest (RFC 5758, 3.2).
    Ecdsa(Hash),
    /// Another algorithm.
    Other,
    /// RSA PKCS #1 v1.5 with the digest (RFC 8017, 8.2); `None` for `rsaEncryption`, which takes
    /// the signer's digest algorithm (RFC 5652, 5.4; RFC 3370, 3.2).
    Pkcs1(Option<Hash>),
    /// RSASSA-PSS (RFC 8017, 8.1; RFC 4055, 3.1).
    Pss(Pss),
}

/// The `AlgorithmIdentifier` of `SEQUENCE` contents `contents` (RFC 5280, 4.1.1.2).
pub(crate) fn algorithm(contents: &[u8]) -> Option<Algorithm<'_>> {
    let mut reader = Reader::new(contents);
    let oid = reader.expect(OID)?;
    let parameters = reader.element();
    reader.is_empty().then_some(Algorithm { oid, parameters })
}

/// Appends to `text` the attribute of type `oid` and value `value` (RFC 4514, 2.3 and 2.4).
fn attribute(text: &mut String, oid: &[u8], value: &Element<'_>) -> Option<()> {
    let short = SHORT_NAMES
        .iter()
        .find(|pair| pair.0 == oid)
        .map(|pair| pair.1);
    if let Some(found) = short {
        text.push_str(found);
    } else {
        dotted(text, oid)?;
    }
    text.push('=');
    if let Some(decoded) = short.and_then(|_found| string(value)) {
        escape(text, &decoded);
    } else {
        text.push('#');
        for &octet in value.encoding {
            text.extend(
                [octet >> 4_u8, octet & 0x0F]
                    .iter()
                    .filter_map(|&digit| char::from_digit(u32::from(digit), 16)),
            );
        }
    }
    Some(())
}

/// `basicConstraints` value `value`: `cA` and `pathLenConstraint` (RFC 5280, 4.2.1.9).
fn constraints(value: &[u8]) -> Option<(bool, Option<u64>)> {
    let mut outer = Reader::new(value);
    let mut fields = Reader::new(outer.expect(SEQUENCE)?);
    let authority = match fields.optional(BOOLEAN) {
        Some(found) => der::boolean(found.contents)?,
        None => false,
    };
    let length = match fields.optional(INTEGER) {
        Some(found) => Some(der::small(found.contents)?),
        None => None,
    };
    (outer.is_empty() && fields.is_empty()).then_some((authority, length))
}

/// Appends to `text` the object identifier of contents `oid` in dotted decimal (X.690, 8.19).
fn dotted(text: &mut String, oid: &[u8]) -> Option<()> {
    let mut arc = 0_u128;
    let mut first = true;
    if oid.last().is_none_or(|&octet| octet & 0x80 != 0) {
        return None;
    }
    for &octet in oid {
        arc = arc
            .checked_mul(0x80)?
            .checked_add(u128::from(octet & 0x7F))?;
        if octet & 0x80 != 0 {
            continue;
        }
        if first {
            let (top, second) = match arc {
                0..40 => (0_u8, arc),
                40..80 => (1_u8, arc.checked_sub(40)?),
                _ => (2_u8, arc.checked_sub(80)?),
            };
            text.push_str(&top.to_string());
            text.push('.');
            text.push_str(&second.to_string());
            first = false;
        } else {
            text.push('.');
            text.push_str(&arc.to_string());
        }
        arc = 0;
    }
    Some(())
}

/// Appends to `text` the attribute value `value`, escaped (RFC 4514, 2.4).
fn escape(text: &mut String, value: &str) {
    let last = value.len().saturating_sub(1);
    for (at, character) in value.char_indices() {
        match character {
            '"' | '+' | ',' | ';' | '<' | '>' | '\\' => {
                text.push('\\');
                text.push(character);
            }
            '\0' => text.push_str("\\00"),
            ' ' | '#' if at == 0 => {
                text.push('\\');
                text.push(character);
            }
            ' ' if at == last => text.push_str("\\ "),
            _ => text.push(character),
        }
    }
}

/// The extensions of `Extensions` contents `contents`; `None` when malformed (RFC 5280, 4.1.2.9,
/// 4.2.1.2, 4.2.1.3, 4.2.1.9).
fn extensions(contents: &[u8]) -> Option<Extensions<'_>> {
    let mut read = Extensions::default();
    let mut outer = Reader::new(contents);
    let mut items = Reader::new(outer.expect(SEQUENCE)?);
    if !outer.is_empty() {
        return None;
    }
    while !items.is_empty() {
        let mut fields = Reader::new(items.expect(SEQUENCE)?);
        let oid = fields.expect(OID)?;
        let critical = match fields.optional(BOOLEAN) {
            Some(found) => der::boolean(found.contents)?,
            None => false,
        };
        let value = fields.expect(OCTET_STRING)?;
        if !fields.is_empty() {
            return None;
        }
        match oid {
            BASIC_CONSTRAINTS => read.constraints = Some(constraints(value)?),
            KEY_USAGE => read.usage = Some(usage(value)?),
            SUBJECT_KEY_IDENTIFIER => {
                let mut inner = Reader::new(value);
                read.identifier = Some(inner.expect(OCTET_STRING)?);
                if !inner.is_empty() {
                    return None;
                }
            }
            _ => read.unknown_critical |= critical && !RECOGNIZED.contains(&oid),
        }
    }
    Some(read)
}

/// The digest algorithm `algorithm` names, its parameters absent or `NULL` (RFC 3370, 2.1;
/// RFC 5754, 2).
pub(crate) fn hash(algorithm: &Algorithm<'_>) -> Option<Hash> {
    if !plain(algorithm) {
        return None;
    }
    HASHES
        .iter()
        .find(|pair| pair.0 == algorithm.oid)
        .map(|pair| pair.1)
}

/// The object identifier of `hash`, its contents octets (RFC 5754, 2).
#[cfg(feature = "signing")]
pub(crate) fn hash_oid(hash: Hash) -> Option<&'static [u8]> {
    HASHES.iter().find(|pair| pair.1 == hash).map(|pair| pair.0)
}

/// Whether `SubjectPublicKeyInfo` contents `info` are an algorithm and a `BIT STRING`
/// (RFC 5280, 4.1).
fn key_info(info: &[u8]) -> bool {
    let mut reader = Reader::new(info);
    reader
        .expect(SEQUENCE)
        .and_then(algorithm)
        .and_then(|_named| reader.expect(BIT_STRING))
        .and_then(der::bits)
        .is_some()
        && reader.is_empty()
}

/// Non-negative `INTEGER` contents `contents` without leading zeros (X.690, 8.3).
#[cfg(feature = "signing")]
pub(crate) fn magnitude(contents: &[u8]) -> Option<&[u8]> {
    if contents.first().is_none_or(|&octet| octet & 0x80 != 0) {
        return None;
    }
    let start = contents
        .iter()
        .position(|&octet| octet != 0)
        .unwrap_or(contents.len());
    contents.get(start..)
}

/// The `Name` encoded as `encoding` as text (RFC 4514, 2).
///
/// Its relative distinguished names come most specific first, `,`-separated, the attributes of
/// each `+`-separated, a known type by its short name, another by its dotted identifier with the
/// value's encoding in hexadecimal.
pub(crate) fn name(encoding: &[u8]) -> Option<String> {
    let mut outer = Reader::new(encoding);
    let mut names = Reader::new(outer.expect(SEQUENCE)?);
    if !outer.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    while !names.is_empty() {
        let mut members = Reader::new(names.expect(SET)?);
        let mut part = String::new();
        while !members.is_empty() {
            let mut pair = Reader::new(members.expect(SEQUENCE)?);
            let oid = pair.expect(OID)?;
            let value = pair.element()?;
            if !pair.is_empty() {
                return None;
            }
            if !part.is_empty() {
                part.push('+');
            }
            attribute(&mut part, oid, &value)?;
        }
        parts.push(part);
    }
    parts.reverse();
    Some(parts.join(","))
}

/// Whether the parameters of `algorithm` are absent or `NULL`.
fn plain(algorithm: &Algorithm<'_>) -> bool {
    algorithm
        .parameters
        .is_none_or(|found| found.tag == NULL && found.contents.is_empty())
}

/// The RSASSA-PSS scheme of `RSASSA-PSS-params` encoding `encoding` (RFC 4055, 3.1): each field
/// at its default when absent, the mask MGF1, the trailer field 1; a salt past 255 bytes is
/// another scheme.
#[cfg(feature = "signing")]
fn pss(encoding: &[u8]) -> Option<Scheme> {
    /// The `AlgorithmIdentifier` inside explicitly tagged contents `contents`.
    fn inner(contents: &[u8]) -> Option<Algorithm<'_>> {
        let mut reader = Reader::new(contents);
        let found = algorithm(reader.expect(SEQUENCE)?)?;
        reader.is_empty().then_some(found)
    }
    /// The non-negative `INTEGER` inside explicitly tagged contents `contents`.
    fn number(contents: &[u8]) -> Option<u64> {
        let mut reader = Reader::new(contents);
        let found = der::small(reader.expect(INTEGER)?)?;
        reader.is_empty().then_some(found)
    }
    let mut outer = Reader::new(encoding);
    let mut fields = Reader::new(outer.expect(SEQUENCE)?);
    let hash_named = match fields.optional(0xA0) {
        Some(found) => Some(inner(found.contents)?),
        None => None,
    };
    let mask_named = match fields.optional(0xA1) {
        Some(found) => Some(inner(found.contents)?),
        None => None,
    };
    let salt = match fields.optional(0xA2) {
        Some(found) => number(found.contents)?,
        None => 20,
    };
    let trailer = match fields.optional(0xA3) {
        Some(found) => number(found.contents)?,
        None => 1,
    };
    if !outer.is_empty() || !fields.is_empty() {
        return None;
    }
    let mask_hash = match mask_named {
        Some(found) if found.oid == MGF1 => match found.parameters {
            Some(parameters) if parameters.tag == SEQUENCE => {
                Some(hash(&algorithm(parameters.contents)?))
            }
            Some(_) | None => return None,
        },
        Some(_) => None,
        None => Some(Some(Hash::Sha1)),
    };
    let named = hash_named.map_or(Some(Hash::Sha1), |found| hash(&found));
    Some(match (named, mask_hash, u8::try_from(salt)) {
        (Some(digest), Some(Some(mask)), Ok(length)) if trailer == 1 => Scheme::Pss(Pss {
            hash: digest,
            mask,
            salt: length,
        }),
        _ => Scheme::Other,
    })
}

/// The key of `SubjectPublicKeyInfo` contents `info` (RFC 5280, 4.1.2.7; RFC 8017, A.1.1;
/// RFC 5480, 2); `None` when malformed.
#[cfg(feature = "signing")]
pub(crate) fn public_key(info: &[u8]) -> Option<PublicKey<'_>> {
    let mut reader = Reader::new(info);
    let named = algorithm(reader.expect(SEQUENCE)?)?;
    let (key, unused) = der::bits(reader.expect(BIT_STRING)?)?;
    if unused != 0 || !reader.is_empty() {
        return None;
    }
    match named.oid {
        RSA | RSASSA_PSS => {
            let mut outer = Reader::new(key);
            let mut numbers = Reader::new(outer.expect(SEQUENCE)?);
            let modulus = magnitude(numbers.expect(INTEGER)?)?;
            let exponent = magnitude(numbers.expect(INTEGER)?)?;
            (outer.is_empty() && numbers.is_empty()).then_some(PublicKey::Rsa { exponent, modulus })
        }
        EC_PUBLIC_KEY => {
            let curve = named
                .parameters
                .filter(|found| found.tag == OID)
                .map(|found| found.contents)?;
            Some(match curve {
                P256 => PublicKey::Ec {
                    curve: Curve::P256,
                    point: key,
                },
                P384 => PublicKey::Ec {
                    curve: Curve::P384,
                    point: key,
                },
                _ => PublicKey::Other,
            })
        }
        _ => Some(PublicKey::Other),
    }
}

/// The signature algorithm `algorithm` names (RFC 3279, 2.2; RFC 4055, 3.1 and 5; RFC 5758,
/// 3.2; RFC 8017, A.2); `None` when its parameters are malformed.
#[cfg(feature = "signing")]
pub(crate) fn scheme(algorithm: &Algorithm<'_>) -> Option<Scheme> {
    if algorithm.oid == RSASSA_PSS {
        return pss(algorithm.parameters?.encoding);
    }
    // Parameters absent or, as some write them, NULL (RFC 5758, 3.2; RFC 8017, A.2.4).
    plain(algorithm).then(|| {
        SCHEMES
            .iter()
            .find(|pair| pair.0 == algorithm.oid)
            .map_or(Scheme::Other, |pair| pair.1)
    })
}

/// The object identifier of `scheme`, its contents octets; `None` for RSASSA-PSS and others
/// (RFC 5754, 3.2, 3.3).
#[cfg(feature = "signing")]
pub(crate) fn scheme_oid(scheme: Scheme) -> Option<&'static [u8]> {
    SCHEMES
        .iter()
        .find(|pair| pair.1 == scheme)
        .map(|pair| pair.0)
}

/// The text of a directory string `value`; `None` for another type or bad text.
fn string(value: &Element<'_>) -> Option<String> {
    let contents = value.contents;
    match value.tag {
        UTF8_STRING => str::from_utf8(contents).ok().map(String::from),
        BMP_STRING => {
            let (units, rest) = contents.as_chunks::<2>();
            if !rest.is_empty() {
                return None;
            }
            char::decode_utf16(
                units
                    .iter()
                    .map(|&[high, low]| u16::from(high).wrapping_shl(8) | u16::from(low)),
            )
            .collect::<Result<String, _>>()
            .ok()
        }
        UNIVERSAL_STRING => {
            let (units, rest) = contents.as_chunks::<4>();
            if !rest.is_empty() {
                return None;
            }
            units
                .iter()
                .map(|unit| {
                    char::from_u32(
                        unit.iter()
                            .fold(0_u32, |sum, &octet| sum.wrapping_shl(8) | u32::from(octet)),
                    )
                })
                .collect()
        }
        TELETEX_STRING => Some(contents.iter().map(|&octet| char::from(octet)).collect()),
        tag if ASCII_STRINGS.contains(&tag) => contents
            .is_ascii()
            .then(|| contents.iter().map(|&octet| char::from(octet)).collect()),
        _ => None,
    }
}

/// `keyUsage` value `value` (RFC 5280, 4.2.1.3): bit `n` set for named bit `n`, such as 5 for
/// `keyCertSign`.
pub(crate) fn usage(value: &[u8]) -> Option<u16> {
    let mut outer = Reader::new(value);
    let (octets, _unused) = der::bits(outer.expect(BIT_STRING)?)?;
    let [first, second] = [0, 1].map(|at| octets.get(at).copied().unwrap_or(0).reverse_bits());
    outer
        .is_empty()
        .then(|| u16::from(first) | u16::from(second).wrapping_shl(8))
}
