//! Signing with a signature the caller makes: an incremental update with room for it, the bytes to
//! sign, and the signature written in (ISO 32000-2:2020, 12.8; RFC 5652, 5).

use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use std::fs::{File, OpenOptions};
use std::io::{self, Read as _, Seek as _, SeekFrom, Write as _};
use std::path::PathBuf;
use std::sync::Mutex;

use super::{
    Digest, FinalizeSignatureOptions, PendingSignature, PrepareSignatureOptions, SignatureKind,
    checkable, now, signed,
};
use crate::annotations::{annots, page_dictionary};
use crate::cms;
use crate::crypto::hash::{Hash, Hasher};
use crate::der::{Reader, SEQUENCE};
use crate::forms;
use crate::limits::mapped;
use crate::metadata::{text, text_string};
use crate::objects::ObjectId;
use crate::output::Sink;
use crate::overlay::{Object, Overlay};
use crate::page::tree;
use crate::progress::Progress;
use crate::store::{Objects, Store};
use crate::writer::{self, hex_digits, size};
use crate::x509::{self, Certificate, Scheme};
use crate::{ErrorCode, PdfError};

/// The operation finalizing errors name.
const FINALIZE: &str = "PendingSignature::finalize";

/// The bytes read back at a time.
const PIECE: usize = 0x1_0000;

/// A `ByteRange` number before it is known, as wide as the largest offset (ISO 32000-2:2020,
/// 7.5.4).
const PLACEHOLDER: u64 = 9_999_999_999;

/// The operation preparing errors name.
pub(crate) const PREPARE: &str = "Document::prepare_signature";

/// Bytes of `Contents` beside the certificates': for the rest of the CMS and a timestamp.
const ROOM: usize = 0x4000;

/// A prepared signature.
#[derive(Debug)]
pub(crate) struct Pending {
    /// The object identifiers of the digest and signature algorithms, and whether the key is RSA.
    algorithms: (&'static [u8], &'static [u8], bool),
    /// The signed attributes, DER.
    attributes: Vec<u8>,
    /// The certificates, signer first.
    certificates: Vec<u8>,
    /// The algorithm and digest of the bytes `range` names.
    digest: (Hash, Vec<u8>),
    /// Whether finalized.
    finalized: bool,
    /// The file's `ByteRange`.
    range: Range,
    /// The bytes `Contents` holds.
    room: usize,
    /// The file.
    target: PathBuf,
}

impl Pending {
    /// [`PendingSignature::to_sign`].
    pub(crate) fn attributes(&self) -> Vec<u8> {
        self.attributes.clone()
    }

    /// [`PendingSignature::finalize`].
    ///
    /// # Errors
    ///
    /// As [`PendingSignature::finalize`].
    pub(crate) fn finalize(&mut self, options: &FinalizeSignatureOptions) -> Result<(), PdfError> {
        let invalid = || PdfError::new(ErrorCode::InvalidArgument, FINALIZE);
        if self.finalized {
            return Err(invalid());
        }
        if options.signature.is_empty() {
            return Err(if options.private_key.is_empty() {
                invalid()
            } else {
                PdfError::new(ErrorCode::NotImplemented, FINALIZE)
            });
        }
        let signer = Reader::new(&self.certificates)
            .element()
            .and_then(|found| Certificate::parse(found.encoding))
            .ok_or_else(invalid)?;
        let (digest, scheme, rsa) = self.algorithms;
        let made = cms::signed_data(
            (&signer, &self.certificates),
            (digest, scheme, rsa),
            (&self.attributes, &options.signature, &options.timestamp),
        );
        if made.len() > self.room {
            return Err(invalid());
        }
        let digits: Vec<u8> = made.iter().flat_map(|&byte| hex_digits(byte)).collect();
        let io = |error: io::Error| PdfError::io(&error, FINALIZE);
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.target)
            .map_err(io)?;
        let (hash, ref expected) = self.digest;
        if file.metadata().map_err(io)?.len() != self.range.2
            || hashed(&mut file, self.range, (hash, None), FINALIZE)? != *expected
        {
            return Err(invalid());
        }
        let _: u64 = file
            .seek(SeekFrom::Start(self.range.0.saturating_add(1)))
            .map_err(io)?;
        file.write_all(&digits).map_err(io)?;
        file.sync_all().map_err(io)?;
        self.finalized = true;
        Ok(())
    }
}

/// The offsets of `Contents`' `<` and after its `>`, and the file's length.
type Range = (u64, u64, u64);

/// The signer certificate of `certificates`, concatenated DER certificates, each well formed;
/// `None` for none or bytes that are no certificates (RFC 5280, 4.1).
fn chain(certificates: &[u8]) -> Option<Certificate<'_>> {
    let mut reader = Reader::new(certificates);
    let mut first = None;
    while !reader.is_empty() {
        let found = reader
            .element()
            .filter(|item| item.tag == SEQUENCE)
            .and_then(|item| Certificate::parse(item.encoding))?;
        first = first.or(Some(found));
    }
    first
}

/// The PDF date, in UTC, of `seconds` since 1970-01-01T00:00:00Z (ISO 32000-2:2020, 7.9.4).
fn date(seconds: i64) -> Option<String> {
    let (days, of_day) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // Years from March, so that a leap day ends one, in eras of 400 years of 146,097 days.
    let shifted = days.checked_add(719_468)?;
    let (era, of_era) = (shifted.div_euclid(146_097), shifted.rem_euclid(146_097));
    let year_of_era = of_era
        .checked_sub(of_era.div_euclid(1_460))?
        .checked_add(of_era.div_euclid(36_524))?
        .checked_sub(of_era.div_euclid(146_096))?
        .div_euclid(365);
    let of_year = of_era.checked_sub(
        year_of_era
            .checked_mul(365)?
            .checked_add(year_of_era.div_euclid(4))?
            .checked_sub(year_of_era.div_euclid(100))?,
    )?;
    let from_march = of_year.checked_mul(5)?.checked_add(2)?.div_euclid(153);
    let day = of_year
        .checked_sub(from_march.checked_mul(153)?.checked_add(2)?.div_euclid(5))?
        .checked_add(1)?;
    let month = if from_march < 10 {
        from_march.checked_add(3)?
    } else {
        from_march.checked_sub(9)?
    };
    let year = era
        .checked_mul(400)?
        .checked_add(year_of_era)?
        .checked_add(i64::from(month <= 2))?;
    let (hour, minute, second) = (
        of_day.div_euclid(3_600),
        of_day.rem_euclid(3_600).div_euclid(60),
        of_day.rem_euclid(60),
    );
    Some(format!(
        "D:{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}Z"
    ))
}

/// Adds to `overlay` the signature dictionary `dictionary`; its object (ISO 32000-2:2020, 12.8.1).
///
/// It becomes the value of `field`, its object and dictionary, or of a new invisible field on the
/// first page; the form's `SigFlags` becomes 3 and, `certifying`, the catalog's `Perms` `DocMDP`
/// it (12.7.3, 12.7.5.5, 12.8.2.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, a catalog not indirect, or a form, `Fields`, `Annots` or `Perms` of the wrong type, [`ErrorCode::LimitExceeded`] past a limit or once object numbers run out, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
fn edit(
    objects: Objects<'_>,
    overlay: &Overlay,
    (dictionary, certifying): (Object, bool),
    field: Option<(ObjectId, Object)>,
) -> Result<ObjectId, PdfError> {
    let malformed = || objects.malformed();
    let (Some(root), mut catalog) = overlay.catalog(objects)? else {
        return Err(malformed());
    };
    let (mut form, form_id) = held(objects, overlay, &catalog, b"AcroForm")?;
    let signature = overlay.add(dictionary, PREPARE)?;
    if let Some((id, mut found)) = field {
        found.set(b"V", Some(Object::Reference(signature)));
        overlay.set(id, found, PREPARE)?;
    } else {
        let page = tree::find(objects, overlay, 0)?;
        let (listed, fields_id) =
            overlay.ended(objects, form.get(b"Fields").unwrap_or(Object::Null))?;
        let mut fields = match listed {
            Object::Array(items) => items,
            Object::Null => Vec::new(),
            Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => return Err(malformed()),
        };
        let mut widget = vec![
            (b"FT".to_vec(), Object::Name(b"Sig".to_vec())),
            (
                b"T".to_vec(),
                Object::String(text_string(&unused(objects, overlay, &fields)?)),
            ),
            (b"Type".to_vec(), Object::Name(b"Annot".to_vec())),
            (b"Subtype".to_vec(), Object::Name(b"Widget".to_vec())),
            (b"Rect".to_vec(), Object::Array(vec![Object::Integer(0); 4])),
            // Print and Locked (12.5.3).
            (b"F".to_vec(), Object::Integer(132)),
            (b"V".to_vec(), Object::Reference(signature)),
        ];
        widget.extend(page.map(|found| (b"P".to_vec(), Object::Reference(found))));
        let made = overlay.add(Object::Dictionary(widget), PREPARE)?;
        fields.push(Object::Reference(made));
        let _: bool = put(
            overlay,
            (&mut form, fields_id),
            b"Fields",
            Object::Array(fields),
        )?;
        if let Some(found) = page {
            let mut shown = page_dictionary(objects, overlay, found)?;
            let mut items = annots(objects, overlay, &shown)?;
            items.push(Object::Reference(made));
            shown.set(b"Annots", Some(Object::Array(items)));
            overlay.set(found, shown, PREPARE)?;
        }
    }
    // SignaturesExist and AppendOnly (12.7.3).
    form.set(b"SigFlags", Some(Object::Integer(3)));
    let mut changed = put(overlay, (&mut catalog, form_id), b"AcroForm", form)?;
    if certifying {
        let (mut permissions, permissions_id) = held(objects, overlay, &catalog, b"Perms")?;
        permissions.set(b"DocMDP", Some(Object::Reference(signature)));
        changed |= put(
            overlay,
            (&mut catalog, permissions_id),
            b"Perms",
            permissions,
        )?;
    }
    if changed {
        overlay.set(root, catalog, PREPARE)?;
    }
    Ok(signature)
}

/// The digest by `hash` of the bytes of `file` before `gap` and from `after` to `length`, read in
/// [`PIECE`]s, `progress` told.
///
/// # Errors
///
/// [`ErrorCode::Io`] of `operation` when the file fails, [`ErrorCode::Cancelled`] when the progress
/// callback cancels.
fn hashed(
    file: &mut File,
    (gap, after, length): Range,
    (hash, progress): (Hash, Option<&dyn Progress>),
    operation: &'static str,
) -> Result<Vec<u8>, PdfError> {
    let io = |error: io::Error| PdfError::io(&error, operation);
    let (mut hasher, mut buffer, mut done) = (Hasher::new(hash), vec![0; PIECE], 0_u64);
    let total = length.saturating_sub(after.saturating_sub(gap));
    for (from, to) in [(0, gap), (after, length)] {
        let _: u64 = file.seek(SeekFrom::Start(from)).map_err(io)?;
        let mut left = to.saturating_sub(from);
        while left > 0 {
            let wanted = usize::try_from(left).unwrap_or(PIECE).min(PIECE);
            let piece = buffer.get_mut(..wanted).unwrap_or_default();
            file.read_exact(piece).map_err(io)?;
            hasher.update(piece);
            left = left.saturating_sub(size(wanted));
            done = done.saturating_add(size(wanted));
            writer::report(progress, done, total)?;
        }
    }
    Ok(hasher.finish())
}

/// The dictionary `key` of `owner` and its object where indirect; an empty one when null.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for one not a dictionary or a damaged object; as [`Overlay::ended`].
fn held(
    objects: Objects<'_>,
    overlay: &Overlay,
    owner: &Object,
    key: &[u8],
) -> Result<(Object, Option<ObjectId>), PdfError> {
    match overlay.ended(objects, owner.get(key).unwrap_or(Object::Null))? {
        (Object::Null, id) => Ok((Object::Dictionary(Vec::new()), id)),
        found @ (Object::Dictionary(_), _) => Ok(found),
        (
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_),
            _,
        ) => Err(objects.malformed()),
    }
}

/// [`Document::prepare_signature`](crate::document::Document::prepare_signature) of the document of
/// `store` and `overlay` to `sink`, `progress` told, refused where `refused`, encrypted where
/// `encrypted`; the sink checked first.
///
/// # Errors
///
/// As [`Document::prepare_signature`](crate::document::Document::prepare_signature).
pub(crate) fn prepare(
    (store, overlay): (&Arc<Store>, &Arc<Overlay>),
    (refused, encrypted): (bool, bool),
    (sink, progress): (&Sink, Option<&dyn Progress>),
    options: &PrepareSignatureOptions,
) -> Result<PendingSignature, PdfError> {
    let failed = |code| PdfError::new(code, PREPARE);
    let target = sink
        .path()
        .ok_or_else(|| failed(ErrorCode::NotSeekable))?
        .to_path_buf();
    let level = match options.kind {
        SignatureKind::Approval => None,
        SignatureKind::Certification => Some(1),
        SignatureKind::CertificationForms => Some(2),
        SignatureKind::CertificationAnnotations => Some(3),
        SignatureKind::DocumentTimestamp => return Err(failed(ErrorCode::NotImplemented)),
    };
    let (hash, named) = match options.digest {
        Digest::Sha256 => (Hash::Sha256, x509::Hash::Sha256),
        Digest::Sha384 => (Hash::Sha384, x509::Hash::Sha384),
        Digest::Sha512 => (Hash::Sha512, x509::Hash::Sha512),
        Digest::Sha1 => return Err(failed(ErrorCode::InvalidArgument)),
    };
    let signer = chain(&options.certificates).ok_or_else(|| failed(ErrorCode::InvalidArgument))?;
    let objects = store.objects(PREPARE);
    // Read and written as one state; saving never changes the document.
    let edited = overlay.snapshot(store, PREPARE)?;
    // Only the first signature certifies (12.8.2.2).
    if level.is_some() && !signed(objects, &edited, &edited.catalog(objects)?.1)?.is_empty() {
        return Err(failed(ErrorCode::InvalidArgument));
    }
    let field = if options.field.is_empty() {
        None
    } else {
        Some(
            forms::unsigned((store, &edited), &options.field, PREPARE)?
                .ok_or_else(|| failed(ErrorCode::InvalidArgument))?,
        )
    };
    let rsa = x509::public_key(signer.key)
        .and_then(|key| checkable(&key))
        .ok_or_else(|| failed(ErrorCode::Unsupported))?;
    let scheme = if rsa {
        Scheme::Pkcs1(Some(named))
    } else {
        Scheme::Ecdsa(named)
    };
    let algorithms = x509::hash_oid(named)
        .zip(x509::scheme_oid(scheme))
        .map(|(digest, signing)| (digest, signing, rsa))
        .ok_or_else(|| failed(ErrorCode::Unsupported))?;
    if refused {
        return Err(failed(ErrorCode::IncrementalRefused));
    }
    let room = options.certificates.len().saturating_add(ROOM);
    let id = edit(
        objects,
        &edited,
        (signature(options, level, room)?, level.is_some()),
        field,
    )?;
    let renamed = |error: PdfError| error.in_operation(PREPARE);
    let (length, written) = writer::append(
        objects,
        &edited,
        (encrypted, progress),
        (sink, Some(id.number)),
    )
    .map_err(renamed)?;
    let start = written.ok_or_else(|| objects.malformed())?;
    let (range, digest) = sink.pending(PREPARE, |file| {
        ranged(file, (start, id.number, length), room, (hash, progress)).map_err(renamed)
    })?;
    let certificate = hash.digest(signer.encoding);
    let default = matches!(options.digest, Digest::Sha256);
    let attributes = cms::attributes(&digest, &certificate, (!default).then_some(algorithms.0));
    Ok(PendingSignature {
        shared: Arc::new(Mutex::new(Pending {
            algorithms,
            attributes,
            certificates: options.certificates.clone(),
            digest: (hash, digest),
            finalized: false,
            range,
            room,
            target,
        })),
    })
}

/// Sets `key` of `owner` to `value`, or the object `value` replaces where indirect; whether
/// `owner` changed.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] where the object does not fit.
fn put(
    overlay: &Overlay,
    (owner, id): (&mut Object, Option<ObjectId>),
    key: &[u8],
    value: Object,
) -> Result<bool, PdfError> {
    if let Some(found) = id {
        overlay.set(found, value, PREPARE)?;
        Ok(false)
    } else {
        owner.set(key, Some(value));
        Ok(true)
    }
}

/// Writes the `ByteRange` in `file` (ISO 32000-2:2020, 12.8.1).
///
/// That of the signature dictionary, object `number` at `start`, `length` the file's, with `room`
/// bytes of `Contents`; the offsets of `Contents`' `<` and after its `>`, `length`, and the
/// digest by `hash` of the bytes the range names, `progress` told.
///
/// # Errors
///
/// [`ErrorCode::Io`] when the file fails, [`ErrorCode::LimitExceeded`] for a file past the
/// offsets a `ByteRange` takes, [`ErrorCode::Cancelled`] when the progress callback cancels.
fn ranged(
    file: &mut File,
    (start, number, length): (u64, u32, u64),
    room: usize,
    (hash, progress): (Hash, Option<&dyn Progress>),
) -> Result<(Range, Vec<u8>), PdfError> {
    let io = |error: io::Error| PdfError::io(&error, PREPARE);
    let limit = || PdfError::new(ErrorCode::LimitExceeded, PREPARE);
    let placeholder = format!("[0 {PLACEHOLDER} {PLACEHOLDER} {PLACEHOLDER}]");
    let head = format!("{number} 0 obj\n<</ByteRange ");
    // As the writer writes the dictionary's first entries (7.3.7).
    let written = format!("{head}{placeholder}/Contents <");
    let at = |offset: usize| start.checked_add(size(offset)).ok_or_else(limit);
    let gap = at(written.len().saturating_sub(1))?;
    let after = size(room)
        .checked_mul(2)
        .and_then(|digits| digits.checked_add(2))
        .and_then(|width| gap.checked_add(width))
        .filter(|&end| end <= length && length <= PLACEHOLDER)
        .ok_or_else(limit)?;
    let mut found = vec![0; written.len()];
    let _: u64 = file.seek(SeekFrom::Start(start)).map_err(io)?;
    file.read_exact(&mut found).map_err(io)?;
    if found != written.as_bytes() {
        return Err(PdfError::new(ErrorCode::Malformed, PREPARE));
    }
    let mut range = format!("[0 {gap} {after} {}", length.saturating_sub(after));
    while range.len() < placeholder.len().saturating_sub(1) {
        range.push(' ');
    }
    range.push(']');
    let _: u64 = file.seek(SeekFrom::Start(at(head.len())?)).map_err(io)?;
    file.write_all(range.as_bytes()).map_err(io)?;
    let named = (gap, after, length);
    Ok((named, hashed(file, named, (hash, progress), PREPARE)?))
}

/// The signature dictionary for `options`, of `DocMDP` permission `level`, with `room` zero
/// bytes of `Contents` and `M` now (ISO 32000-2:2020, 12.8.1, 12.8.2.2).
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] where there is no clock.
fn signature(
    options: &PrepareSignatureOptions,
    level: Option<i64>,
    room: usize,
) -> Result<Object, PdfError> {
    let placeholder = i64::try_from(PLACEHOLDER).unwrap_or_default();
    let mut dictionary = vec![
        // First, so that their offsets do not depend on encryption.
        (
            b"ByteRange".to_vec(),
            Object::Array(vec![
                Object::Integer(0),
                Object::Integer(placeholder),
                Object::Integer(placeholder),
                Object::Integer(placeholder),
            ]),
        ),
        (b"Contents".to_vec(), Object::String(vec![0; room])),
        (b"Type".to_vec(), Object::Name(b"Sig".to_vec())),
        (b"Filter".to_vec(), Object::Name(b"Adobe.PPKLite".to_vec())),
        (
            b"SubFilter".to_vec(),
            Object::Name(b"ETSI.CAdES.detached".to_vec()),
        ),
        (
            b"M".to_vec(),
            Object::String(
                date(now(PREPARE)?)
                    .ok_or_else(|| PdfError::new(ErrorCode::InvalidArgument, PREPARE))?
                    .into_bytes(),
            ),
        ),
    ];
    for (key, given) in [
        (&b"Reason"[..], &options.reason),
        (b"Location", &options.location),
        (b"ContactInfo", &options.contact),
    ] {
        if !given.is_empty() {
            dictionary.push((key.to_vec(), Object::String(text_string(given))));
        }
    }
    if let Some(permission) = level {
        let parameters = vec![
            (b"Type".to_vec(), Object::Name(b"TransformParams".to_vec())),
            (b"P".to_vec(), Object::Integer(permission)),
            (b"V".to_vec(), Object::Name(b"1.2".to_vec())),
        ];
        let reference = vec![
            (b"Type".to_vec(), Object::Name(b"SigRef".to_vec())),
            (
                b"TransformMethod".to_vec(),
                Object::Name(b"DocMDP".to_vec()),
            ),
            (b"TransformParams".to_vec(), Object::Dictionary(parameters)),
        ];
        dictionary.push((
            b"Reference".to_vec(),
            Object::Array(vec![Object::Dictionary(reference)]),
        ));
    }
    Ok(Object::Dictionary(dictionary))
}

/// `Signature1`, or the first `Signature` and a number from 1 that names no field of `fields`
/// (ISO 32000-2:2020, 12.7.4.2).
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] when memory runs out; as [`Overlay::entry`].
fn unused(objects: Objects<'_>, overlay: &Overlay, fields: &[Object]) -> Result<String, PdfError> {
    let (mut taken, mut charge) = (BTreeSet::new(), objects.memory());
    for field in fields {
        let found = overlay.direct(objects, field.clone())?;
        if let Object::String(bytes) = overlay.entry(objects, &found, b"T")? {
            let name = text(&bytes);
            if name.starts_with("Signature") {
                charge.take(
                    mapped::<String, ()>(1).saturating_add(size(name.len())),
                    PREPARE,
                )?;
                let _new: bool = taken.insert(name);
            }
        }
    }
    (1..=taken.len().saturating_add(1))
        .map(|number| format!("Signature{number}"))
        .find(|name| !taken.contains(name))
        .ok_or_else(|| objects.malformed())
}
