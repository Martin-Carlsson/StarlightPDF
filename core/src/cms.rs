//! CMS `SignedData` (RFC 5652, 5) in a `ContentInfo` (RFC 5652, 3).

use core::ptr;

use crate::der::{self, INTEGER, OCTET_STRING, OID, Reader, SEQUENCE, SET};
use crate::x509::{Algorithm, Certificate, algorithm};

/// `id-contentType` (RFC 5652, 11.1).
const CONTENT_TYPE: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x03];

/// `id-messageDigest` (RFC 5652, 11.2).
const MESSAGE_DIGEST: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x09, 0x04];

/// `id-signedData` (RFC 5652, 5.1).
const SIGNED_DATA: &[u8] = &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02];

/// `SignedData` and its first `SignerInfo` (RFC 5652, 5.1, 5.3).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cms<'der> {
    /// The `CertificateSet` contents: `CertificateChoices` one after another (RFC 5652, 10.2.3).
    pub certificates: &'der [u8],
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
        let _content = encapsulated.optional(0xA0);
        let certificates = data.optional(0xA0).map_or(&[][..], |found| found.contents);
        let _crls = data.optional(0xA1);
        let mut signers = Reader::new(data.expect(SET)?);
        if !info.is_empty() || !explicit.is_empty() || !encapsulated.is_empty() || !data.is_empty()
        {
            return None;
        }
        Some(Self {
            certificates,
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
    /// The digest algorithm.
    pub digest: Algorithm<'der>,
    /// Which certificate is the signer's.
    pub identifier: Identifier<'der>,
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
        if let Some(attributes) = fields.optional(0xA0)
            && !signed(attributes.contents, content_type)
        {
            return None;
        }
        let signature_algorithm = algorithm(fields.expect(SEQUENCE)?)?;
        let _signature = fields.expect(OCTET_STRING)?;
        let _unsigned = fields.optional(0xA1);
        if !fields.is_empty() {
            return None;
        }
        #[cfg(not(feature = "signing"))]
        let _: Algorithm<'_> = signature_algorithm;
        Some(Self {
            digest,
            identifier,
            #[cfg(feature = "signing")]
            signature_algorithm,
        })
    }
}

/// Whether signed attributes `contents` hold one content type, equal to `content_type`, and
/// one message digest (RFC 5652, 5.3, 11.1, 11.2).
fn signed(contents: &[u8], content_type: &[u8]) -> bool {
    let mut reader = Reader::new(contents);
    let (mut typed, mut digested) = (false, false);
    while !reader.is_empty() {
        let Some(attribute) = reader.expect(SEQUENCE) else {
            return false;
        };
        let mut fields = Reader::new(attribute);
        let (Some(oid), Some(values)) = (fields.expect(OID), fields.expect(SET)) else {
            return false;
        };
        let mut set = Reader::new(values);
        let one = match oid {
            CONTENT_TYPE if !typed => {
                typed = true;
                set.expect(OID) == Some(content_type) && set.is_empty()
            }
            MESSAGE_DIGEST if !digested => {
                digested = true;
                set.expect(OCTET_STRING).is_some() && set.is_empty()
            }
            CONTENT_TYPE | MESSAGE_DIGEST => false,
            _ => true,
        };
        if !one || !fields.is_empty() {
            return false;
        }
    }
    typed && digested
}
