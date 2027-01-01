//! Digital signatures.
//!
//! # Certificates
//!
//! Certificates, certificate revocation lists and OCSP responses are DER encodings, concatenated.

#[cfg(feature = "signing")]
mod changes;
#[cfg(feature = "signing")]
mod intact;
#[cfg(feature = "signing")]
mod sign;

#[cfg(feature = "signing")]
pub(crate) use sign::{PREPARE, prepare};

use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use core::fmt::{self, Debug, Formatter};
use std::sync::{Mutex, PoisonError};
#[cfg(all(
    feature = "signing",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
use std::time::{SystemTime, UNIX_EPOCH};

use crate::annotations::kept;
use crate::cms::Cms;
#[cfg(feature = "signing")]
use crate::der::{self, Element, GENERALIZED_TIME};
use crate::limits::{Charge, mapped};
use crate::metadata::{iso_date, text};
use crate::names::names;
use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay};
use crate::store::{Objects, Store};
use crate::x509::{self, Hash};
#[cfg(feature = "signing")]
use crate::x509::{Certificate, Curve, PublicKey, Scheme};
use crate::{ErrorCode, PdfError};

/// The operation verifying errors name.
const VERIFY: &str = "Signature::verify";

/// Options for [`Document::add_verification_data`](crate::document::Document::add_verification_data).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct AddVerificationDataOptions {
    /// [Certificates](crate::signatures#certificates).
    pub certificates: Vec<u8>,
    /// [Certificate revocation lists](crate::signatures#certificates).
    pub crls: Vec<u8>,
    /// [OCSP responses](crate::signatures#certificates).
    pub ocsp: Vec<u8>,
}

/// What changed after signing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ChangeStatus {
    /// Only changes the signature permits.
    Allowed,
    /// Changes the signature forbids.
    Disallowed,
    /// Nothing.
    Unchanged,
}

names!(ChangeStatus {
    Allowed,
    Disallowed,
    Unchanged
});

/// A digest algorithm.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum Digest {
    /// SHA-1; read, never written.
    Sha1,
    /// SHA-256.
    #[default]
    Sha256,
    /// SHA-384.
    Sha384,
    /// SHA-512.
    Sha512,
}

names!(Digest {
    Sha1,
    Sha256,
    Sha384,
    Sha512
});

/// Options for [`PendingSignature::finalize`]; `Debug` leaves out the private key.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct FinalizeSignatureOptions {
    /// The signer's private key (PKCS #8, DER), used when `signature` is empty; not implemented.
    pub private_key: Vec<u8>,
    /// The signer's signature over [`PendingSignature::to_sign`].
    pub signature: Vec<u8>,
    /// An RFC 3161 token over the signature; empty: none.
    pub timestamp: Vec<u8>,
}

impl Debug for FinalizeSignatureOptions {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("FinalizeSignatureOptions")
            .field("signature", &self.signature)
            .field("timestamp", &self.timestamp)
            .finish_non_exhaustive()
    }
}

/// The signed signature fields as listed, and what [`kept`] gave then.
#[derive(Debug)]
struct Listing {
    /// The fields.
    found: Vec<Signed>,
    /// What [`kept`] gave when listed.
    kept: Option<(u64, bool)>,
}

/// A prepared signature's state.
#[cfg(feature = "signing")]
type Pending = sign::Pending;

/// None: without signing, nothing is prepared.
#[cfg(not(feature = "signing"))]
type Pending = ();

/// A prepared signature waiting for the signer.
#[derive(Clone, Debug)]
pub struct PendingSignature {
    /// The state, shared by clones.
    shared: Arc<Mutex<Pending>>,
}

impl PendingSignature {
    /// Writes into the prepared file's `Contents` a CMS `SignedData` of the certificates,
    /// `signature` by the signer key's algorithm, RSA PKCS #1 v1.5 or ECDSA (DER), and `timestamp`
    /// as given, as the unsigned attribute signatureTimeStampToken (RFC 5652, 5; RFC 5754, 3.2,
    /// 3.3; RFC 3161, Appendix A).
    ///
    /// A second call, neither `signature` nor `private_key`, a CMS larger than `Contents` and a
    /// file no longer the prepared one fail with [`ErrorCode::InvalidArgument`]; `private_key`
    /// without `signature` with [`ErrorCode::NotImplemented`]. A failure leaves the file as it was.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::CapabilityMissing`] without signing built in, [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::NotImplemented`].
    pub fn finalize(&self, options: &FinalizeSignatureOptions) -> Result<(), PdfError> {
        #[cfg(feature = "signing")]
        {
            self.shared
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .finalize(options)
        }
        #[cfg(not(feature = "signing"))]
        {
            let _: (&Arc<Mutex<Pending>>, &FinalizeSignatureOptions) = (&self.shared, options);
            Err(PdfError::new(
                ErrorCode::CapabilityMissing,
                "PendingSignature::finalize",
            ))
        }
    }

    /// The bytes the signer signs, a smart card, HSM or remote service: the DER signed attributes,
    /// content type, message digest and signing certificate (RFC 5652, 5.4; RFC 5035, 3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::CapabilityMissing`] without signing built in.
    pub fn to_sign(&self) -> Result<Vec<u8>, PdfError> {
        #[cfg(feature = "signing")]
        {
            Ok(self
                .shared
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .attributes())
        }
        #[cfg(not(feature = "signing"))]
        {
            let _: &Arc<Mutex<Pending>> = &self.shared;
            Err(PdfError::new(
                ErrorCode::CapabilityMissing,
                "PendingSignature::to_sign",
            ))
        }
    }
}

/// Options for [`Document::prepare_signature`](crate::document::Document::prepare_signature).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct PrepareSignatureOptions {
    /// The signer's [certificate](crate::signatures#certificates) chain, signer first.
    pub certificates: Vec<u8>,
    /// The signer's contact information.
    pub contact: String,
    /// The digest algorithm.
    pub digest: Digest,
    /// The fully qualified name of an unsigned signature field; empty: a new invisible one.
    pub field: String,
    /// The kind.
    pub kind: SignatureKind,
    /// Where it was signed.
    pub location: String,
    /// Why it was signed.
    pub reason: String,
}

/// A certificate's revocation status.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Revocation {
    /// Not revoked.
    Good,
    /// Revoked.
    Revoked,
    /// No revocation data.
    Unknown,
}

names!(Revocation {
    Good,
    Revoked,
    Unknown
});

/// A signature in the document; fails with [`ErrorCode::StaleHandle`] once its field is no
/// longer a signed signature field.
#[derive(Clone, Debug)]
pub struct Signature {
    /// The listing it came from, and its index there.
    listing: (Arc<Listing>, usize),
    /// The document's changes.
    overlay: Arc<Overlay>,
    /// The document's shared state.
    store: Arc<Store>,
}

impl Signature {
    /// The signature's field, signer and properties; `kind` from `Type` and the `DocMDP`
    /// transform's `P`, and from the CMS `SignedData` in `Contents` the digest, certificates and
    /// signer; `Contents` that is no `SignedData` gives no signer and certificates and
    /// [`Digest::Sha256`] (ISO 32000-2:2020, 12.8.1, 12.8.2.2; RFC 5652, 5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`] for a digest algorithm [`Digest`] does not name or an unknown filter.
    pub fn info(&self) -> Result<SignatureInfo, PdfError> {
        /// The operation.
        const INFO: &str = "Signature::info";
        self.overlay.ensure_open(INFO)?;
        self.store.looked_up(INFO, |objects| {
            let (field, dictionary, _) = self.read(objects)?;
            info_of(objects, &self.overlay, field, &dictionary)
        })
    }

    /// The field's name, the signature dictionary and its object, where indirect, as listed
    /// while the document has not changed since, else read again; [`ErrorCode::StaleHandle`]
    /// once the field is no longer signed.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object or catalog, [`ErrorCode::LimitExceeded`] past a limit or fields nested past the depth limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once the field is no longer signed or a part's source changed.
    fn read(&self, objects: Objects<'_>) -> Result<(String, Object, Option<ObjectId>), PdfError> {
        let (listing, at) = (&self.listing.0, self.listing.1);
        let listed = listing
            .found
            .get(at)
            .ok_or_else(|| PdfError::new(ErrorCode::StaleHandle, objects.operation()))?;
        let found = if listing.kept == kept(objects, &self.overlay) {
            listed.clone()
        } else {
            let (_, catalog) = self.overlay.catalog(objects)?;
            signed(objects, &self.overlay, &catalog)?
                .into_iter()
                .find(|again| again.field == listed.field && again.name == listed.name)
                .ok_or_else(|| PdfError::new(ErrorCode::StaleHandle, objects.operation()))?
        };
        let id = match found.value {
            Object::Reference(id) => Some(id),
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Stream(..)
            | Object::String(_) => None,
        };
        let dictionary = self
            .overlay
            .direct(objects, found.value)
            .map_err(|error| match id {
                Some(inside) => error.in_object(inside.number),
                None => error,
            })?;
        Ok((found.name, dictionary, id))
    }

    /// Checks the signature: `intact` and `trusted` from the CMS `SignedData` in `Contents`,
    /// both false when it is none; `changes` from the file after the signed bytes and the
    /// `DocMDP` permissions; `revocation` always [`Revocation::Unknown`] (ISO 32000-2:2020,
    /// 12.8.1, 12.8.2.2; RFC 5652, 5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::CapabilityMissing`] without signing built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`] for a `time` that is no [date](crate#dates), or empty where there is no clock, or `roots` that are no certificates, [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`] for a `SubFilter` other than `adbe.pkcs7.detached` and `ETSI.CAdES.detached`, or a digest, signature algorithm, key type, curve or key size the library cannot check.
    pub fn verify(&self, options: &VerifyOptions) -> Result<Verification, PdfError> {
        self.overlay.ensure_open(VERIFY)?;
        #[cfg(feature = "signing")]
        {
            let time = moment(&options.time)?;
            let roots = intact::roots(&options.roots)?;
            self.store.looked_up(VERIFY, |objects| {
                let (_, dictionary, id) = self.read(objects)?;
                verified(objects, &self.overlay, (&dictionary, id), (&roots, time))
            })
        }
        #[cfg(not(feature = "signing"))]
        {
            let _: &VerifyOptions = options;
            Err(PdfError::new(ErrorCode::CapabilityMissing, VERIFY))
        }
    }
}

/// A signature's properties.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct SignatureInfo {
    /// The signer's [certificate](crate::signatures#certificates) chain, signer first.
    pub certificates: Vec<u8>,
    /// The signer's contact information.
    pub contact: String,
    /// The digest algorithm.
    pub digest: Digest,
    /// The signature field.
    pub field: String,
    /// The kind.
    pub kind: SignatureKind,
    /// Where it was signed.
    pub location: String,
    /// Why it was signed.
    pub reason: String,
    /// The certificate subject.
    pub signer: String,
    /// When it was signed, a [date](crate#dates).
    pub signing_time: String,
    /// The timestamp token's [date](crate#dates); empty: none.
    pub timestamp_time: String,
}

/// The kind of a signature.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum SignatureKind {
    /// An approval signature.
    #[default]
    Approval,
    /// A certification signature; no changes allowed.
    Certification,
    /// A certification signature; form filling and annotations allowed.
    CertificationAnnotations,
    /// A certification signature; form filling allowed.
    CertificationForms,
    /// A document timestamp (ISO 32000-2:2020, 12.8.5).
    DocumentTimestamp,
}

names!(SignatureKind {
    Approval,
    Certification,
    CertificationAnnotations,
    CertificationForms,
    DocumentTimestamp
});

/// A document's signatures: its signed signature fields in field tree order, as listed when
/// read (ISO 32000-2:2020, 12.7.5.5).
#[derive(Clone, Debug)]
pub struct Signatures {
    /// The listing.
    listing: Arc<Listing>,
    /// The index of the next, shared by clones.
    next: Arc<Mutex<usize>>,
    /// The document's changes.
    overlay: Arc<Overlay>,
    /// The document's shared state.
    store: Arc<Store>,
}

impl Signatures {
    /// The next signature, or `None` after the last.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::DocumentClosed`].
    pub fn next(&self) -> Result<Option<Signature>, PdfError> {
        self.overlay.ensure_open("Signatures::next")?;
        let at = {
            let mut next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
            let at = *next;
            *next = at.saturating_add(1);
            at
        };
        Ok(self.listing.found.get(at).map(|_found| Signature {
            listing: (Arc::clone(&self.listing), at),
            overlay: Arc::clone(&self.overlay),
            store: Arc::clone(&self.store),
        }))
    }
}

/// A signed signature field.
#[derive(Clone, Debug)]
pub(crate) struct Signed {
    /// The field object, when listed by reference.
    pub field: Option<ObjectId>,
    /// The fully qualified name.
    pub name: String,
    /// The value `V`, as written.
    pub value: Object,
}

/// A signature check.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Verification {
    /// Changes after signing.
    pub changes: ChangeStatus,
    /// The signed bytes are unchanged.
    pub intact: bool,
    /// The signer certificate's revocation status.
    pub revocation: Revocation,
    /// The chain reaches a trusted root.
    pub trusted: bool,
}

/// A certificate, certificate revocation list or OCSP response stored for long-term validation.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct VerificationItem {
    /// The DER encoding.
    pub data: Vec<u8>,
    /// What it is.
    pub kind: VerificationItemKind,
}

/// What a [`VerificationItem`] is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum VerificationItemKind {
    /// A certificate.
    Certificate,
    /// A certificate revocation list.
    Crl,
    /// An OCSP response.
    Ocsp,
}

names!(VerificationItemKind {
    Certificate,
    Crl,
    Ocsp
});

/// The items stored for long-term validation, one at a time.
#[derive(Clone, Debug)]
pub struct VerificationItems {
    /// Reference to the shared state.
    _shared: Arc<()>,
}

impl VerificationItems {
    /// The next item, or `None` after the last.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn next(&self) -> Result<Option<VerificationItem>, PdfError> {
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "VerificationItems::next",
        ))
    }
}

/// Options for [`Signature::verify`].
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct VerifyOptions {
    /// [Certificate revocation lists](crate::signatures#certificates) beyond what the file holds.
    pub crls: Vec<u8>,
    /// [OCSP responses](crate::signatures#certificates) beyond what the file holds.
    pub ocsp: Vec<u8>,
    /// Trusted root [certificates](crate::signatures#certificates).
    pub roots: Vec<u8>,
    /// Validation [date](crate#dates); empty: now.
    pub time: String,
}

/// The count of bits of big-endian `magnitude` from its highest set bit.
#[cfg(feature = "signing")]
fn bit_length(magnitude: &[u8]) -> u64 {
    magnitude
        .iter()
        .position(|&octet| octet != 0)
        .and_then(|start| {
            let rest = magnitude.get(start..)?;
            let high = rest.first()?;
            u64::try_from(rest.len())
                .ok()?
                .checked_mul(8)?
                .checked_sub(u64::from(high.leading_zeros()))
        })
        .unwrap_or(0)
}

/// The `ByteRange` of the signature dictionary `dictionary` when four non-negative integers
/// (ISO 32000-2:2020, 12.8.1).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
#[cfg(feature = "signing")]
fn byte_range(
    objects: Objects<'_>,
    overlay: &Overlay,
    dictionary: &Object,
) -> Result<Option<[u64; 4]>, PdfError> {
    let Object::Array(items) = overlay.entry(objects, dictionary, b"ByteRange")? else {
        return Ok(None);
    };
    let mut range = [0_u64; 4];
    if items.len() != range.len() {
        return Ok(None);
    }
    for (slot, item) in range.iter_mut().zip(items) {
        let Object::Integer(value) = overlay.direct(objects, item)? else {
            return Ok(None);
        };
        let Ok(offset) = u64::try_from(value) else {
            return Ok(None);
        };
        *slot = offset;
    }
    Ok(Some(range))
}

/// Whether `key` is RSA, where the library checks signatures by it; `None` for another.
///
/// It checks RSA of at most 4096 bits and an exponent of at most 256 bits (FIPS 186-4, B.3.1),
/// and uncompressed points on P-256 and P-384.
#[cfg(feature = "signing")]
fn checkable(key: &PublicKey<'_>) -> Option<bool> {
    match *key {
        PublicKey::Ec { curve, point } => {
            let size = match curve {
                Curve::P256 => 65,
                Curve::P384 => 97,
            };
            (point.len() == size && point.first() == Some(&4)).then_some(false)
        }
        PublicKey::Other => None,
        PublicKey::Rsa { exponent, modulus } => {
            (bit_length(modulus) <= 4_096 && bit_length(exponent) <= 256).then_some(true)
        }
    }
}

/// The [`Digest`] of `hash`, when it names one.
const fn digest(hash: Hash) -> Option<Digest> {
    match hash {
        Hash::Sha1 => Some(Digest::Sha1),
        Hash::Sha224 => None,
        Hash::Sha256 => Some(Digest::Sha256),
        Hash::Sha384 => Some(Digest::Sha384),
        Hash::Sha512 => Some(Digest::Sha512),
    }
}

/// Whether `field`, its inherited type `Sig` where `signature`, or a field under it is signed, as
/// [`signed`] finds it.
///
/// # Errors
///
/// As [`visit`].
pub(crate) fn holds_signed(
    objects: Objects<'_>,
    overlay: &Overlay,
    field: Object,
    signature: bool,
) -> Result<bool, PdfError> {
    let (mut seen, mut charge, mut found) = (BTreeSet::new(), objects.memory(), Vec::new());
    visit(
        objects,
        overlay,
        (field, "", signature.then(|| b"Sig".to_vec())),
        objects.depth_limit(),
        (&mut seen, &mut charge, &mut found),
    )?;
    Ok(!found.is_empty())
}

/// [`Signature::info`] of the field `field` with the signature dictionary `dictionary`.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for a digest algorithm [`Digest`] does not name or an unknown filter, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::StaleHandle`] once a part's source changed.
fn info_of(
    objects: Objects<'_>,
    overlay: &Overlay,
    field: String,
    dictionary: &Object,
) -> Result<SignatureInfo, PdfError> {
    let string = |key: &[u8]| -> Result<Vec<u8>, PdfError> {
        Ok(match overlay.entry(objects, dictionary, key)? {
            Object::String(bytes) => bytes,
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..) => Vec::new(),
        })
    };
    let contents = string(b"Contents")?;
    let (digest, certificates, signer) = match Cms::parse(&contents) {
        Some(cms) => {
            let named = x509::hash(&cms.signer.digest)
                .and_then(digest)
                .ok_or_else(|| PdfError::new(ErrorCode::Unsupported, objects.operation()))?;
            let (certificate, chain) = cms.chain();
            (
                named,
                chain.concat(),
                certificate
                    .and_then(|found| x509::name(found.subject))
                    .unwrap_or_default(),
            )
        }
        None => (Digest::Sha256, Vec::new(), String::new()),
    };
    Ok(SignatureInfo {
        certificates,
        contact: text(&string(b"ContactInfo")?),
        digest,
        field,
        kind: kind(objects, overlay, dictionary)?,
        location: text(&string(b"Location")?),
        reason: text(&string(b"Reason")?),
        signer,
        signing_time: iso_date(&text(&string(b"M")?)).unwrap_or_default(),
        timestamp_time: String::new(),
    })
}

/// The kind of the signature dictionary `dictionary` (ISO 32000-2:2020, 12.8.1, 12.8.2.2,
/// 12.8.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
fn kind(
    objects: Objects<'_>,
    overlay: &Overlay,
    dictionary: &Object,
) -> Result<SignatureKind, PdfError> {
    if matches!(
        overlay.entry(objects, dictionary, b"Type")?,
        Object::Name(ref name) if name == b"DocTimeStamp"
    ) {
        return Ok(SignatureKind::DocumentTimestamp);
    }
    Ok(match permission(objects, overlay, dictionary)? {
        Some(1) => SignatureKind::Certification,
        Some(3) => SignatureKind::CertificationAnnotations,
        Some(_) => SignatureKind::CertificationForms,
        None => SignatureKind::Approval,
    })
}

/// The `DocMDP` permission `P` whose value is `value`: 1, 2 or 3; 2 for another value
/// (ISO 32000-2:2020, 12.8.2.2).
pub(crate) const fn level(value: &Object) -> u8 {
    match *value {
        Object::Integer(1) => 1,
        Object::Integer(3) => 3,
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => 2,
    }
}

/// The signatures of the document of `store` and `overlay` (ISO 32000-2:2020, 12.7.5.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or catalog, [`ErrorCode::LimitExceeded`] past a limit or fields nested past the depth limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
pub(crate) fn list(store: &Arc<Store>, overlay: &Arc<Overlay>) -> Result<Signatures, PdfError> {
    let (read, found) = store.looked_up("Document::signatures", |objects| {
        let read = kept(objects, overlay);
        let (_, catalog) = overlay.catalog(objects)?;
        signed(objects, overlay, &catalog).map(|found| (read, found))
    })?;
    Ok(Signatures {
        listing: Arc::new(Listing { found, kept: read }),
        next: Arc::new(Mutex::new(0)),
        overlay: Arc::clone(overlay),
        store: Arc::clone(store),
    })
}

/// Seconds since 1970-01-01T00:00:00Z of the [date](crate#dates) `time`; empty: now.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for no date, or empty where there is no clock.
#[cfg(feature = "signing")]
fn moment(time: &str) -> Result<i64, PdfError> {
    if time.is_empty() {
        now(VERIFY)
    } else {
        seconds(time).ok_or_else(|| PdfError::new(ErrorCode::InvalidArgument, VERIFY))
    }
}

/// Seconds since 1970-01-01T00:00:00Z now, for `operation`.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] here, where there is no clock.
#[cfg(all(feature = "signing", target_arch = "wasm32", target_os = "unknown"))]
fn now(operation: &'static str) -> Result<i64, PdfError> {
    Err(PdfError::new(ErrorCode::InvalidArgument, operation))
}

/// Seconds since 1970-01-01T00:00:00Z now, for `operation`.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a clock before 1970.
#[cfg(all(
    feature = "signing",
    not(all(target_arch = "wasm32", target_os = "unknown"))
))]
fn now(operation: &'static str) -> Result<i64, PdfError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .ok_or_else(|| PdfError::new(ErrorCode::InvalidArgument, operation))
}

/// The `P` of the `DocMDP` transform among the signature references of the signature dictionary
/// `dictionary` (ISO 32000-2:2020, 12.8.1, 12.8.2.2).
///
/// It is 1, 2 or 3; 2 when absent or another value.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
fn permission(
    objects: Objects<'_>,
    overlay: &Overlay,
    dictionary: &Object,
) -> Result<Option<u8>, PdfError> {
    let Object::Array(references) = overlay.entry(objects, dictionary, b"Reference")? else {
        return Ok(None);
    };
    for item in references {
        let reference = overlay.direct(objects, item)?;
        if matches!(
            overlay.entry(objects, &reference, b"TransformMethod")?,
            Object::Name(ref method) if method == b"DocMDP"
        ) {
            let parameters = overlay.entry(objects, &reference, b"TransformParams")?;
            return Ok(Some(level(&overlay.entry(objects, &parameters, b"P")?)));
        }
    }
    Ok(None)
}

/// Seconds since 1970-01-01T00:00:00Z of ISO 8601 `time`, `YYYY-MM-DDTHH:MM:SS` then `Z`,
/// `±HH:MM` or nothing, for UTC.
#[cfg(feature = "signing")]
fn seconds(time: &str) -> Option<i64> {
    let (date, zone) = time.as_bytes().split_at_checked(19)?;
    let &[
        y1,
        y2,
        y3,
        y4,
        b'-',
        m1,
        m2,
        b'-',
        d1,
        d2,
        b'T',
        h1,
        h2,
        b':',
        n1,
        n2,
        b':',
        s1,
        s2,
    ] = date
    else {
        return None;
    };
    let compact = [y1, y2, y3, y4, m1, m2, d1, d2, h1, h2, n1, n2, s1, s2, b'Z'];
    let utc = der::time(&Element {
        contents: &compact,
        encoding: &compact,
        tag: GENERALIZED_TIME,
    })?;
    let offset = match *zone {
        [] | [b'Z'] => 0,
        [
            sign @ (b'+' | b'-'),
            hour_high,
            hour_low,
            b':',
            minute_high,
            minute_low,
        ] => {
            let two = |high: u8, low: u8| {
                (high.is_ascii_digit() && low.is_ascii_digit()).then(|| {
                    i64::from(high.wrapping_sub(b'0'))
                        .wrapping_mul(10)
                        .wrapping_add(i64::from(low.wrapping_sub(b'0')))
                })
            };
            let (hours, minutes) = (two(hour_high, hour_low)?, two(minute_high, minute_low)?);
            if hours > 23 || minutes > 59 {
                return None;
            }
            let total = hours
                .checked_mul(3_600)?
                .checked_add(minutes.checked_mul(60)?)?;
            if sign == b'+' {
                total
            } else {
                total.checked_neg()?
            }
        }
        _ => return None,
    };
    utc.checked_sub(offset)
}

/// The signed signature fields under `catalog`'s form in field tree order: those whose type,
/// inherited, is `Sig` and that have a value (ISO 32000-2:2020, 12.7.4.1, 12.7.5.5, 12.8).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or fields nested past the depth limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
pub(crate) fn signed(
    objects: Objects<'_>,
    overlay: &Overlay,
    catalog: &Object,
) -> Result<Vec<Signed>, PdfError> {
    let form = overlay.entry(objects, catalog, b"AcroForm")?;
    let mut found = Vec::new();
    if let Object::Array(fields) = overlay.entry(objects, &form, b"Fields")? {
        let (mut seen, mut charge) = (BTreeSet::new(), objects.memory());
        for field in fields {
            visit(
                objects,
                overlay,
                (field, "", None),
                objects.depth_limit(),
                (&mut seen, &mut charge, &mut found),
            )?;
        }
    }
    Ok(found)
}

/// Fails for a digest, signature algorithm, key type, curve or key size of the signer `signer` of
/// `cms` the library cannot check: one not [`checkable`] among them.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] as described.
#[cfg(feature = "signing")]
fn supported(cms: &Cms<'_>, signer: Option<&Certificate<'_>>) -> Result<(), PdfError> {
    let usable = |hash: Option<Hash>| {
        matches!(
            hash,
            Some(Hash::Sha1 | Hash::Sha256 | Hash::Sha384 | Hash::Sha512)
        )
    };
    let scheme = x509::scheme(&cms.signer.signature_algorithm);
    let algorithms = usable(x509::hash(&cms.signer.digest))
        && match scheme {
            Some(Scheme::Ecdsa(hash) | Scheme::Pkcs1(Some(hash))) => usable(Some(hash)),
            Some(Scheme::Pss(parameters)) => {
                usable(Some(parameters.hash)) && usable(Some(parameters.mask))
            }
            Some(Scheme::Pkcs1(None)) | None => true,
            Some(Scheme::Other) => false,
        };
    let key = signer
        .and_then(|found| x509::public_key(found.key))
        .is_none_or(|found| checkable(&found).is_some());
    if algorithms && key {
        Ok(())
    } else {
        Err(PdfError::new(ErrorCode::Unsupported, VERIFY))
    }
}

/// [`Signature::verify`] of the signature dictionary `dictionary`, object `id` where indirect,
/// with the roots `roots` at `time`, in seconds since 1970-01-01T00:00:00Z.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for another `SubFilter`, a digest, signature algorithm, key type, curve or key size the library cannot check, or an unknown filter, [`ErrorCode::Malformed`] for a damaged object or catalog, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::StaleHandle`] once a part's source changed.
#[cfg(feature = "signing")]
fn verified(
    objects: Objects<'_>,
    overlay: &Overlay,
    (dictionary, id): (&Object, Option<ObjectId>),
    (roots, time): (&[Certificate<'_>], i64),
) -> Result<Verification, PdfError> {
    // 12.8.3.3.1: the CMS signs the bytes ByteRange names, not their digest.
    if !matches!(
        overlay.entry(objects, dictionary, b"SubFilter")?,
        Object::Name(ref name) if name == b"adbe.pkcs7.detached" || name == b"ETSI.CAdES.detached"
    ) {
        return Err(PdfError::new(ErrorCode::Unsupported, VERIFY));
    }
    let range = byte_range(objects, overlay, dictionary)?;
    let contents = match overlay.entry(objects, dictionary, b"Contents")? {
        Object::String(bytes) => bytes,
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..) => Vec::new(),
    };
    let (intact, trusted) = match Cms::parse(&contents) {
        Some(cms) => {
            let (signer, chain) = cms.chain();
            supported(&cms, signer.as_ref())?;
            (
                intact::intact(objects, (&cms, signer.as_ref()), (range, &contents))?,
                intact::trusted((signer.as_ref(), &chain), roots, time),
            )
        }
        None => (false, false),
    };
    let end = range.and_then(|[_, _, start, length]| start.checked_add(length));
    let changes = changes::changes(objects, end, id)?;
    Ok(Verification {
        changes,
        intact,
        revocation: Revocation::Unknown,
        trusted,
    })
}

/// Visits the field `node`, under its parent's fully qualified name and inherited type, and its
/// kids, at most `depth` deep, adding the signed ones to `found`; one in `seen`, charged to
/// `charge`, is skipped.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past `depth` or a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
fn visit(
    objects: Objects<'_>,
    overlay: &Overlay,
    node: (Object, &str, Option<Vec<u8>>),
    depth: u32,
    (seen, charge, found): (&mut BTreeSet<u32>, &mut Charge<'_>, &mut Vec<Signed>),
) -> Result<(), PdfError> {
    let (item, parent, inherited) = node;
    let below = depth
        .checked_sub(1)
        .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, objects.operation()))?;
    let reference = match item {
        Object::Reference(id) => {
            if seen.contains(&id.number) {
                return Ok(());
            }
            charge.take(mapped::<u32, ()>(1), objects.operation())?;
            let _new = seen.insert(id.number);
            Some(id)
        }
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Stream(..)
        | Object::String(_) => None,
    };
    // A signed one was not inserted.
    if reference.is_some_and(|id| overlay.unsigned(id.number)) {
        return Ok(());
    }
    let field = overlay.direct(objects, item)?;
    let partial = match overlay.entry(objects, &field, b"T")? {
        Object::String(bytes) => text(&bytes),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..) => String::new(),
    };
    let full = match (parent.is_empty(), partial.is_empty()) {
        (true, _) => partial,
        (false, true) => String::from(parent),
        (false, false) => format!("{parent}.{partial}"),
    };
    let kind = match field.get(b"FT") {
        Some(Object::Name(own)) => Some(own),
        Some(_) | None => inherited,
    };
    if kind.as_deref() == Some(b"Sig".as_slice())
        && let Some(value) = field
            .get(b"V")
            .filter(|signature| !matches!(*signature, Object::Null))
    {
        found.push(Signed {
            field: reference,
            name: full.clone(),
            value,
        });
    }
    if let Object::Array(kids) = overlay.entry(objects, &field, b"Kids")? {
        for kid in kids {
            visit(
                objects,
                overlay,
                (kid, &full, kind.clone()),
                below,
                (&mut *seen, &mut *charge, &mut *found),
            )?;
        }
    }
    Ok(())
}
