//! CMS `SignedData` (RFC 5652, 5) in a `ContentInfo` (RFC 5652, 3).

use core::ptr;

use crate::der::{self, INTEGER, OCTET_STRING, OID, Reader, SEQUENCE, SET};
#[cfg(feature = "signing")]
use crate::der::{NULL, encoded, set_of};
use crate::x509::{Algorithm, Certificate, algorithm};

/// `id-contentType` (RFC 5652, 11.1).
const CONTENT_TYPE: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x03];

/// `id-data` (RFC 5652, 4).
#[cfg(feature = "signing")]
const DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x01];

/// `id-messageDigest` (RFC 5652, 11.2).
const MESSAGE_DIGEST: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x04];

/// `id-signedData` (RFC 5652, 5.1).
const SIGNED_DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02];

/// `id-aa-signingCertificateV2` (RFC 5035, 3).
#[cfg(feature = "signing")]
const SIGNING_CERTIFICATE_V2: &[u8] = &[
    0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x2F,
];

/// `id-aa-signatureTimeStampToken` (RFC 3161, Appendix A).
#[cfg(feature = "signing")]
const TIME_STAMP_TOKEN: &[u8] = &[
    0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x10, 0x02, 0x0E,
];

/// Signed attributes (RFC 5652, 5.3).
#[cfg(feature = "signing")]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Attributes<'der> {
    /// The message digest attribute's value (RFC 5652, 11.2).
    pub digest: &'der [u8],
    /// The whole encoding, tagged `[0] IMPLICIT`.
    pub encoding: &'der [u8],
}

/// `SignedData` and its first `SignerInfo` (RFC 5652, 5.1, 5.3).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cms<'der> {
    /// The `CertificateSet` contents: `CertificateChoices` one after another (RFC 5652, 10.2.3).
    pub certificates: &'der [u8],
    /// Whether the content type is `id-data` (RFC 5652, 4).
    #[cfg(feature = "signing")]
    pub data: bool,
    /// Whether the content is absent, as in a detached signature (RFC 5652, 5.2).
    #[cfg(feature = "signing")]
    pub detached: bool,
    /// The first signer.
    pub signer: Signer<'der>,
}

impl<'der> Cms<'der> {
    /// The signer's certificate, the first its identifier names, when found and well formed; and
    /// the encodings of the X.509 certificates, the signer's first, then the rest in file order.
    pub(crate) fn chain(&self) -> (Option<Certificate<'der>>, Vec<&'der [u8]>) {
        let signer = self.signer_certificate();
        let mut all = Vec::new();
        let mut reader = Reader::new(self.certificates);
        while let Some(item) = reader.element() {
            if item.tag == SEQUENCE
                && signer.is_none_or(|found| !ptr::eq(found.encoding, item.encoding))
            {
                all.push(item.encoding);
            }
        }
        if let Some(found) = signer {
            all.insert(0, found.encoding);
        }
        (signer, all)
    }

    /// The `SignedData` in the `ContentInfo` that begins `bytes`, whatever follows it, such as the
    /// zeros that fill a signature's `Contents` (ISO 32000-2:2020, 12.8.1); `None` when it is no
    /// `SignedData`, has no signer or is malformed.
    pub(crate) fn parse(bytes: &'der [u8]) -> Option<Self> {
        let mut info = Reader::new(Reader::new(bytes).expect(SEQUENCE)?);
        if info.expect(OID)? != SIGNED_DATA {
            return None;
        }
        let mut explicit = Reader::new(info.expect(0xA0)?);
        let mut data = Reader::new(explicit.expect(SEQUENCE)?);
        let _version = der::small(data.expect(INTEGER)?)?;
        let _digest_algorithms = data.expect(SET)?;
        let mut encapsulated = Reader::new(data.expect(SEQUENCE)?);
        let content_type = encapsulated.expect(OID)?;
        let content = encapsulated.optional(0xA0);
        let certificates = data.optional(0xA0).map_or(&[][..], |found| found.contents);
        let _crls = data.optional(0xA1);
        let mut signers = Reader::new(data.expect(SET)?);
        if !info.is_empty() || !explicit.is_empty() || !encapsulated.is_empty() || !data.is_empty()
        {
            return None;
        }
        #[cfg(not(feature = "signing"))]
        let _: Option<der::Element<'_>> = content;
        Some(Self {
            certificates,
            #[cfg(feature = "signing")]
            data: content_type == DATA,
            #[cfg(feature = "signing")]
            detached: content.is_none(),
            signer: Signer::parse(signers.expect(SEQUENCE)?, content_type)?,
        })
    }

    /// The first certificate that is the signer's, by its identifier (RFC 5652, 5.3).
    fn signer_certificate(&self) -> Option<Certificate<'der>> {
        let mut reader = Reader::new(self.certificates);
        while let Some(item) = reader.element() {
            if item.tag != SEQUENCE {
                continue;
            }
            let Some(certificate) = Certificate::parse(item.encoding) else {
                continue;
            };
            let named = match self.signer.identifier {
                Identifier::IssuerSerial { issuer, serial } => {
                    certificate.issuer == issuer && certificate.serial == serial
                }
                Identifier::KeyIdentifier(identifier) => {
                    certificate.key_identifier == Some(identifier)
                }
            };
            if named {
                return Some(certificate);
            }
        }
        None
    }
}

/// A `SignerIdentifier` (RFC 5652, 5.3).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Identifier<'der> {
    /// `issuerAndSerialNumber`.
    IssuerSerial {
        /// The issuer's `Name`, its whole encoding.
        issuer: &'der [u8],
        /// The serial number, its contents octets.
        serial: &'der [u8],
    },
    /// `subjectKeyIdentifier`.
    KeyIdentifier(&'der [u8]),
}

/// A `SignerInfo` (RFC 5652, 5.3).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Signer<'der> {
    /// The signed attributes, when present.
    #[cfg(feature = "signing")]
    pub attributes: Option<Attributes<'der>>,
    /// The digest algorithm.
    pub digest: Algorithm<'der>,
    /// Which certificate is the signer's.
    pub identifier: Identifier<'der>,
    /// The signature value.
    #[cfg(feature = "signing")]
    pub signature: &'der [u8],
    /// The signature algorithm.
    #[cfg(feature = "signing")]
    pub signature_algorithm: Algorithm<'der>,
}

impl<'der> Signer<'der> {
    /// The `SignerInfo` of `SEQUENCE` contents `contents`, of content of type `content_type`;
    /// `None` when malformed, or when its signed attributes lack the content type, unequal to
    /// `content_type`, or the message digest (RFC 5652, 5.3, 11.1, 11.2).
    fn parse(contents: &'der [u8], content_type: &[u8]) -> Option<Self> {
        let mut fields = Reader::new(contents);
        let _version = der::small(fields.expect(INTEGER)?)?;
        let named = fields.element()?;
        let identifier = match named.tag {
            SEQUENCE => {
                let mut pair = Reader::new(named.contents);
                let issuer = pair.element().filter(|found| found.tag == SEQUENCE)?;
                let serial = pair.expect(INTEGER)?;
                if !pair.is_empty() || serial.is_empty() {
                    return None;
                }
                Identifier::IssuerSerial {
                    issuer: issuer.encoding,
                    serial,
                }
            }
            0x80 => Identifier::KeyIdentifier(named.contents),
            _ => return None,
        };
        let digest = algorithm(fields.expect(SEQUENCE)?)?;
        let attributes = match fields.optional(0xA0) {
            Some(found) => Some((found.encoding, signed(found.contents, content_type)?)),
            None => None,
        };
        let signature_algorithm = algorithm(fields.expect(SEQUENCE)?)?;
        let signature = fields.expect(OCTET_STRING)?;
        let _unsigned = fields.optional(0xA1);
        if !fields.is_empty() {
            return None;
        }
        #[cfg(not(feature = "signing"))]
        let _: (Algorithm<'_>, &[u8]) = (signature_algorithm, signature);
        #[cfg(not(feature = "signing"))]
        let _: Option<(&[u8], &[u8])> = attributes;
        Some(Self {
            #[cfg(feature = "signing")]
            attributes: attributes.map(|(encoding, found)| Attributes {
                digest: found,
                encoding,
            }),
            digest,
            identifier,
            #[cfg(feature = "signing")]
            signature,
            #[cfg(feature = "signing")]
            signature_algorithm,
        })
    }
}

/// An `Attribute` of type `kind` and the one value `value` (RFC 5652, 5.3).
#[cfg(feature = "signing")]
fn attribute(kind: &[u8], value: &[u8]) -> Vec<u8> {
    encoded(SEQUENCE, &[&encoded(OID, &[kind]), &encoded(SET, &[value])])
}

/// The signed attributes, a DER `SET OF` (RFC 5652, 5.3).
///
/// Content type `id-data`, message digest `digest` and signing-certificate-v2 of one
/// `ESSCertIDv2` without `issuerSerial`, of the signer certificate's digest `certificate` by the
/// digest algorithm `algorithm`, left out for SHA-256, its default (11.1, 11.2; RFC 5035, 3).
#[cfg(feature = "signing")]
pub(crate) fn attributes(digest: &[u8], certificate: &[u8], algorithm: Option<&[u8]>) -> Vec<u8> {
    let named = algorithm.map_or_else(Vec::new, |oid| encoded(SEQUENCE, &[&encoded(OID, &[oid])]));
    let identifier = encoded(SEQUENCE, &[&named, &encoded(OCTET_STRING, &[certificate])]);
    set_of(vec![
        attribute(CONTENT_TYPE, &encoded(OID, &[DATA])),
        attribute(MESSAGE_DIGEST, &encoded(OCTET_STRING, &[digest])),
        attribute(
            SIGNING_CERTIFICATE_V2,
            &encoded(SEQUENCE, &[&encoded(SEQUENCE, &[&identifier])]),
        ),
    ])
}

/// The message digest of signed attributes `contents`, when they hold one content type, equal to
/// `content_type`, and one message digest (RFC 5652, 5.3, 11.1, 11.2).
fn signed<'der>(contents: &'der [u8], content_type: &[u8]) -> Option<&'der [u8]> {
    let mut reader = Reader::new(contents);
    let (mut typed, mut digest) = (false, None);
    while !reader.is_empty() {
        let mut fields = Reader::new(reader.expect(SEQUENCE)?);
        let oid = fields.expect(OID)?;
        let mut set = Reader::new(fields.expect(SET)?);
        let one = match oid {
            CONTENT_TYPE if !typed => {
                typed = true;
                set.expect(OID)? == content_type && set.is_empty()
            }
            MESSAGE_DIGEST if digest.is_none() => {
                digest = Some(set.expect(OCTET_STRING)?);
                set.is_empty()
            }
            CONTENT_TYPE | MESSAGE_DIGEST => false,
            _ => true,
        };
        if !one || !fields.is_empty() {
            return None;
        }
    }
    digest.filter(|_found| typed)
}

/// A `ContentInfo` of `SignedData` without content (RFC 5652, 3, 5.1).
///
/// Of digest algorithm `digest`, the certificates `certificates` as given, and one `SignerInfo`
/// naming `signer` by issuer and serial number, of the signed attributes `attributes`, a DER
/// `SET OF`, and `signature` by the signature algorithm `scheme`, its parameters `NULL` for RSA
/// (RFC 5754, 3.2, 3.3), and, unless empty, the unsigned attribute signatureTimeStampToken
/// `timestamp` (5.3; RFC 3161, Appendix A). Object identifiers are contents octets.
#[cfg(feature = "signing")]
pub(crate) fn signed_data(
    (signer, certificates): (&Certificate<'_>, &[u8]),
    (digest, scheme, rsa): (&[u8], &[u8], bool),
    (attributes, signature, timestamp): (&[u8], &[u8], &[u8]),
) -> Vec<u8> {
    let version = encoded(INTEGER, &[&[1]]);
    let digest_algorithm = encoded(SEQUENCE, &[&encoded(OID, &[digest])]);
    let null: &[u8] = if rsa { &[NULL, 0] } else { &[] };
    let signature_algorithm = encoded(SEQUENCE, &[&encoded(OID, &[scheme]), null]);
    // `[0] IMPLICIT` (5.3).
    let implicit = attributes.get(1..).unwrap_or_default();
    let unsigned = if timestamp.is_empty() {
        Vec::new()
    } else {
        encoded(0xA1, &[&attribute(TIME_STAMP_TOKEN, timestamp)])
    };
    let info = encoded(
        SEQUENCE,
        &[
            &version,
            &encoded(
                SEQUENCE,
                &[signer.issuer, &encoded(INTEGER, &[signer.serial])],
            ),
            &digest_algorithm,
            &[0xA0],
            implicit,
            &signature_algorithm,
            &encoded(OCTET_STRING, &[signature]),
            &unsigned,
        ],
    );
    let data = encoded(
        SEQUENCE,
        &[
            &version,
            &encoded(SET, &[&digest_algorithm]),
            &encoded(SEQUENCE, &[&encoded(OID, &[DATA])]),
            &encoded(0xA0, &[certificates]),
            &encoded(SET, &[&info]),
        ],
    );
    encoded(
        SEQUENCE,
        &[&encoded(OID, &[SIGNED_DATA]), &encoded(0xA0, &[&data])],
    )
}
