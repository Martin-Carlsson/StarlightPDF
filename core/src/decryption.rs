//! The standard security handler: authenticating a password, decrypting strings and streams and
//! encrypting them again as saved (ISO 32000-2:2020, 7.6.2 to 7.6.4).

mod protection;
#[cfg(test)]
mod tests;

pub(crate) use protection::{Protected, Protection};

use alloc::collections::BTreeSet;
use core::cell::RefCell;
use core::fmt::{self, Debug, Formatter};

use stringprep::tables::{
    ascii_control_character, bidi_l, bidi_r_or_al, change_display_properties_or_deprecated,
    commonly_mapped_to_nothing, inappropriate_for_canonical_representation,
    inappropriate_for_plain_text, non_ascii_control_character, non_ascii_space_character,
    non_character_code_point, private_use, surrogate_code, tagging_character,
};
use unicode_normalization::UnicodeNormalization as _;

use crate::crypto::aes::Aes;
use crate::crypto::md5::Md5;
use crate::crypto::rc4::Rc4;
use crate::crypto::sha2::{sha256, sha384, sha512};
use crate::limits::{Charge, mapped};
use crate::metadata::pdf_doc;
use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::pull::Pull;
use crate::security::{Cipher, Encryption, Permission};
use crate::store::Objects;
use crate::syntax::{At, Value};
use crate::{ErrorCode, PdfError};

/// The AES block size.
const BLOCK: usize = 16;

/// Ciphertext bytes an AES stream reads at a time.
const CHUNK: usize = 4096;

/// The padding string (ISO 32000-2:2020, 7.6.4.3.2, Algorithm 2 step a).
const PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08,
    0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68, 0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

/// Bytes of a revision 5 or 6 password used (ISO 32000-2:2020, 7.6.4.3.3).
const PASSWORD_LIMIT: usize = 127;

/// The permissions, in declaration order.
const PERMISSIONS: [Permission; 7] = [
    Permission::Annotate,
    Permission::Assemble,
    Permission::Copy,
    Permission::Edit,
    Permission::FillForms,
    Permission::Print,
    Permission::PrintHighQuality,
];

/// AES-CBC data decrypted [`CHUNK`] bytes at a time, the IV first and the last block's padding
/// removed; a partial last block is dropped (ISO 32000-2:2020, 7.6.3.1).
struct AesData<'data> {
    /// The cipher.
    aes: Aes,
    /// Ciphertext read and not decrypted: the last whole block waits for what follows.
    cipher: Vec<u8>,
    /// The ciphertext.
    data: Box<dyn Pull + 'data>,
    /// Whether `data` has ended.
    ended: bool,
    /// Plaintext ready from `start`.
    plain: Vec<u8>,
    /// The previous ciphertext block; none before the IV is read.
    previous: Option<[u8; BLOCK]>,
    /// The next byte in `plain`.
    start: usize,
}

impl<'data> AesData<'data> {
    /// Decrypts `data` with `aes`.
    const fn new(aes: Aes, data: Box<dyn Pull + 'data>) -> Self {
        Self {
            aes,
            cipher: Vec::new(),
            data,
            ended: false,
            plain: Vec::new(),
            previous: None,
            start: 0,
        }
    }

    /// Readies the next plaintext; false at the end. Invalid padding is kept.
    ///
    /// # Errors
    ///
    /// As `data`'s [`Pull::pull`]: [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn refill(&mut self) -> Result<bool, PdfError> {
        while !self.ended {
            let before = self.cipher.len();
            self.cipher.resize(before.saturating_add(CHUNK), 0);
            let count = self
                .data
                .pull(self.cipher.get_mut(before..).unwrap_or_default())?;
            self.cipher.truncate(before.saturating_add(count));
            self.ended = count == 0;
            if self.previous.is_none() {
                let Some(&iv) = self.cipher.first_chunk::<BLOCK>() else {
                    continue;
                };
                self.previous = Some(iv);
                drop(self.cipher.drain(..BLOCK));
            }
            let held = self.cipher.len();
            let whole = held.saturating_sub(held.checked_rem(BLOCK).unwrap_or_default());
            let taken = if self.ended {
                whole
            } else {
                whole.saturating_sub(BLOCK)
            };
            let (Some(previous), Some(blocks)) = (self.previous.as_mut(), self.cipher.get(..taken))
            else {
                continue;
            };
            self.plain.clear();
            self.plain.extend_from_slice(blocks);
            drop(self.cipher.drain(..taken));
            self.start = 0;
            self.aes
                .decrypt_cbc(previous, self.plain.as_chunks_mut::<BLOCK>().0);
            if self.ended {
                let pad = usize::from(self.plain.last().copied().unwrap_or_default());
                if (1..=BLOCK).contains(&pad) {
                    self.plain.truncate(self.plain.len().saturating_sub(pad));
                }
            }
            if !self.plain.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl Pull for AesData<'_> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let mut written: usize = 0;
        while let Some(rest) = buf.get_mut(written..).filter(|rest| !rest.is_empty()) {
            if self.start >= self.plain.len() && !self.refill()? {
                break;
            }
            let ready = self.plain.get(self.start..).unwrap_or_default();
            let count = ready.len().min(rest.len());
            for (slot, byte) in rest.iter_mut().zip(ready) {
                *slot = *byte;
            }
            self.start = self.start.saturating_add(count);
            written = written.saturating_add(count);
        }
        Ok(written)
    }
}

/// One object's strings or stream data encrypted as written: by AES-CBC from a random IV written
/// first, its last block padded, or by RC4 (ISO 32000-2:2020, 7.6.3.1; RFC 8018, 6.1.1 step 4).
#[derive(Clone)]
pub(crate) struct Encryptor<'pool> {
    /// AES; none for RC4.
    aes: Option<Aes>,
    /// Plaintext not encrypted: for AES, short of a block.
    held: Vec<u8>,
    /// Random bytes the save draws IVs from.
    ivs: &'pool RefCell<Vec<u8>>,
    /// The operation errors name.
    operation: &'static str,
    /// The previous AES ciphertext block; none until the IV is drawn.
    previous: Option<[u8; BLOCK]>,
    /// RC4's keystream; none for AES.
    rc4: Option<Rc4>,
}

impl Encryptor<'_> {
    /// Encrypts what is held and `piece` to `out`; AES keeps a partial block.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] when the system's random number generator fails, and what `out` fails with.
    fn encrypt(
        &mut self,
        piece: &[u8],
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        self.held.extend_from_slice(piece);
        if let Some(rc4) = self.rc4.as_mut() {
            rc4.apply(&mut self.held);
            out(&self.held)?;
            self.held.clear();
        }
        let Some(aes) = self.aes.as_ref() else {
            return Ok(());
        };
        if self.previous.is_none() {
            let iv = random(self.ivs, self.operation)?;
            out(&iv)?;
            self.previous = Some(iv);
        }
        let Some(previous) = self.previous.as_mut() else {
            return Ok(());
        };
        let held = self.held.len();
        let whole = held.saturating_sub(held.checked_rem(BLOCK).unwrap_or_default());
        let blocks = self.held.get_mut(..whole).unwrap_or_default();
        aes.encrypt_cbc(previous, blocks);
        if let Some(&last) = blocks.last_chunk::<BLOCK>() {
            *previous = last;
        }
        out(blocks)?;
        drop(self.held.drain(..whole));
        Ok(())
    }

    /// Encrypts what is held to `out`, AES's last block padded with as many bytes of that count.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] when the system's random number generator fails, and what `out` fails with.
    pub(crate) fn finish(
        &mut self,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        if self.aes.is_some() {
            let held = self.held.len();
            let pad = BLOCK.saturating_sub(held.checked_rem(BLOCK).unwrap_or_default());
            self.held.resize(
                held.saturating_add(pad),
                u8::try_from(pad).unwrap_or_default(),
            );
            self.encrypt(&[], out)?;
        }
        Ok(())
    }

    /// The bytes `plain` bytes take encrypted: as many by RC4; by AES, the IV and whole blocks.
    pub(crate) fn length(&self, plain: u64) -> u64 {
        if self.aes.is_none() {
            return plain;
        }
        let size = u64::try_from(BLOCK).unwrap_or(u64::MAX);
        plain
            .checked_div(size)
            .unwrap_or_default()
            .saturating_add(2)
            .saturating_mul(size)
    }

    /// `bytes` encrypted alone, as a string: by a copy of this, unused, with an IV of its own.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] when the system's random number generator fails.
    pub(crate) fn seal(&self, bytes: &[u8]) -> Result<Vec<u8>, PdfError> {
        let mut copy = self.clone();
        let mut sealed = Vec::new();
        let mut out = |piece: &[u8]| {
            sealed.extend_from_slice(piece);
            Ok(())
        };
        copy.update(bytes, &mut out)?;
        copy.finish(&mut out)?;
        Ok(sealed)
    }

    /// Encrypts `bytes` to `out`, [`CHUNK`] at a time; AES keeps a partial block.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] when the system's random number generator fails, and what `out` fails with.
    pub(crate) fn update(
        &mut self,
        bytes: &[u8],
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        for piece in bytes.chunks(CHUNK) {
            self.encrypt(piece, out)?;
        }
        Ok(())
    }
}

/// The entries of an `Encrypt` dictionary that authenticate a password, and the file identifier.
struct Entries {
    /// The first element of the trailer's `ID`.
    id: Vec<u8>,
    /// Bytes of the file encryption key, revisions 2 to 4.
    length: usize,
    /// `EncryptMetadata`.
    metadata: bool,
    /// `O`.
    owner: Vec<u8>,
    /// `OE`.
    owner_key: Vec<u8>,
    /// `P` as 32 bits.
    permissions: u32,
    /// `R`.
    revision: i64,
    /// `U`.
    user: Vec<u8>,
    /// `UE`.
    user_key: Vec<u8>,
}

impl Entries {
    /// Whether `key` gives `U` (ISO 32000-2:2020, 7.6.4.4, Algorithms 4, 5 and 6).
    fn authenticates(&self, key: &[u8]) -> bool {
        if self.revision == 2 {
            let mut value = PAD;
            apply(key, &mut value);
            return self.user.get(..32) == Some(value.as_slice());
        }
        self.user.get(..BLOCK) == Some(self.user_hash(key).as_slice())
    }

    /// The file encryption key from a padded password (ISO 32000-2:2020, 7.6.4.3.2,
    /// Algorithm 2).
    fn file_key(&self, padded: &[u8; 32]) -> Vec<u8> {
        let mut md5 = Md5::default();
        md5.update(padded);
        md5.update(self.owner.get(..32).unwrap_or(&self.owner));
        md5.update(&low_first(self.permissions));
        md5.update(&self.id);
        if self.revision >= 4 && !self.metadata {
            md5.update(&[0xFF; 4]);
        }
        let mut hash = md5.finish();
        if self.revision >= 3 {
            for _ in 0..50_u8 {
                hash = digest(hash.get(..self.length).unwrap_or_default());
            }
        }
        hash.get(..self.length).unwrap_or_default().to_vec()
    }

    /// The hash of a revision 5 or 6 password with `salt` and `user` (ISO 32000-2:2020,
    /// 7.6.4.3.4, Algorithm 2.B; revision 5 hashes once).
    fn hash(&self, password: &[u8], salt: &[u8], user: &[u8]) -> Vec<u8> {
        let mut hash = sha256(&[password, salt, user].concat()).to_vec();
        if self.revision == 6 {
            let mut round = 0_u32;
            loop {
                let mut data = [password, &hash, user].concat().repeat(64);
                encrypt_cbc(&hash, &mut data);
                let sum = data
                    .get(..BLOCK)
                    .unwrap_or_default()
                    .iter()
                    .fold(0_u32, |total, &byte| total.wrapping_add(u32::from(byte)));
                hash = match sum.checked_rem(3) {
                    Some(0) => sha256(&data).to_vec(),
                    Some(1) => sha384(&data).to_vec(),
                    Some(_) | None => sha512(&data).to_vec(),
                };
                round = round.wrapping_add(1);
                if round >= 64
                    && data
                        .last()
                        .is_some_and(|&last| u32::from(last) <= round.wrapping_sub(32))
                {
                    break;
                }
            }
        }
        hash.truncate(32);
        hash
    }

    /// The file encryption key for `password`, user or owner, revisions 2 to 4
    /// (ISO 32000-2:2020, 7.6.4.4, Algorithms 6 and 7).
    fn legacy_key(&self, password: &[u8]) -> Option<Vec<u8>> {
        let user = self.file_key(&padded(password));
        if self.authenticates(&user) {
            return Some(user);
        }
        let owner = self.file_key(&self.owner_to_user(password));
        self.authenticates(&owner).then_some(owner)
    }

    /// The file encryption key for `password`, owner or user, revisions 5 and 6, trying each
    /// of its [`candidates`]; none for another.
    ///
    /// # Errors
    ///
    /// `malformed`'s error ([`ErrorCode::Malformed`]) for a `U` shorter than 48 bytes, or an `OE` or `UE` shorter than 32 for the password that matches.
    fn modern_key(
        &self,
        password: &str,
        malformed: impl Fn() -> PdfError,
    ) -> Result<Option<Vec<u8>>, PdfError> {
        for candidate in candidates(password) {
            if let Some(key) = self.prepared_key(&candidate, &malformed)? {
                return Ok(Some(key));
            }
        }
        Ok(None)
    }

    /// The padded user password `O` holds for owner password `password` (ISO 32000-2:2020,
    /// 7.6.4.4, Algorithm 7 with Algorithm 3 steps a to d).
    fn owner_to_user(&self, password: &[u8]) -> [u8; 32] {
        let mut hash = digest(&padded(password));
        if self.revision >= 3 {
            for _ in 0..50_u8 {
                hash = digest(&hash);
            }
        }
        let key = hash.get(..self.length).unwrap_or_default();
        let mut value = [0; 32];
        for (slot, byte) in value.iter_mut().zip(&self.owner) {
            *slot = *byte;
        }
        if self.revision == 2 {
            apply(key, &mut value);
        } else {
            for round in (0..=19).rev() {
                apply(&xored(key, round), &mut value);
            }
        }
        value
    }

    /// The file encryption key for prepared password `truncated`, owner or user, revisions 5
    /// and 6, none for another.
    ///
    /// A `U` shorter than 48 bytes, or an `OE` or `UE` shorter than 32 for the password that
    /// matches, is [`ErrorCode::Malformed`] (ISO 32000-2:2020, 7.6.4.3.3, Algorithm 2.A).
    ///
    /// # Errors
    ///
    /// `malformed`'s error ([`ErrorCode::Malformed`]) for a `U` shorter than 48 bytes, or an `OE` or `UE` shorter than 32 for the password that matches.
    fn prepared_key(
        &self,
        truncated: &[u8],
        malformed: &impl Fn() -> PdfError,
    ) -> Result<Option<Vec<u8>>, PdfError> {
        let user = self.user.get(..48).ok_or_else(&malformed)?;
        let unwrapped =
            |key: &[u8], wrapped: &[u8]| unwrap_key(key, wrapped).map(Some).ok_or_else(&malformed);
        if let Some((owner_hash, salts)) = self
            .owner
            .get(..48)
            .and_then(|owner| owner.split_at_checked(32))
            && let Some((validation, key_salt)) = salts.split_at_checked(8)
            && self.hash(truncated, validation, user) == owner_hash
        {
            return unwrapped(&self.hash(truncated, key_salt, user), &self.owner_key);
        }
        let (user_hash, user_salts) = user.split_at(32);
        let (validation, key_salt) = user_salts.split_at(8);
        if self.hash(truncated, validation, &[]) == user_hash {
            return unwrapped(&self.hash(truncated, key_salt, &[]), &self.user_key);
        }
        Ok(None)
    }

    /// `U`, or with `U` as `user` `O`, for prepared password `truncated` and random `salts`, and
    /// the key that wraps the file encryption key, revision 6 (ISO 32000-2:2020, 7.6.4.4,
    /// Algorithms 8 and 9).
    fn sealed(&self, truncated: &[u8], salts: [u8; BLOCK], user: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let (validation, key_salt) = salts.split_at(8);
        let mut entry = self.hash(truncated, validation, user);
        entry.extend_from_slice(&salts);
        (entry, self.hash(truncated, key_salt, user))
    }

    /// The bytes of `U` that `key` gives, revisions 3 and 4 (ISO 32000-2:2020, 7.6.4.4,
    /// Algorithm 5 steps a to e).
    fn user_hash(&self, key: &[u8]) -> [u8; BLOCK] {
        let mut md5 = Md5::default();
        md5.update(&PAD);
        md5.update(&self.id);
        let mut value = md5.finish();
        for round in 0..=19 {
            apply(&xored(key, round), &mut value);
        }
        value
    }
}

/// A document's standard security handler, authenticated.
pub(crate) struct Handler {
    /// The `Encrypt` dictionary's id, when indirect; its strings are not encrypted.
    dictionary: Option<ObjectId>,
    /// The method of embedded file streams.
    embedded: Method,
    /// What is reported.
    encryption: Encryption,
    /// The `CF` dictionary.
    filters: Option<At>,
    /// The file encryption key.
    key: Vec<u8>,
    /// Whether metadata streams are encrypted.
    metadata: bool,
    /// The method of streams.
    stream: Method,
    /// The method of strings.
    string: Method,
}

impl Handler {
    /// Whether embedded files are encrypted otherwise than other streams: `EFF` is not `StmF`.
    pub(crate) fn apart(&self) -> bool {
        self.embedded != self.stream
    }

    /// How a stream is encrypted: with crypt filter `crypt`, else `EFF` for an embedded file, else
    /// `StmF`; not a cross-reference stream, nor a metadata one if `EncryptMetadata` is false.
    ///
    /// `is` tells its `Type`, `typed` whether it has one; `embedded` whether an untyped one is an
    /// embedded file, asked only where [`Self::apart`] (ISO 32000-2:2020, 7.5.8.2, 7.6.2, 7.6.6,
    /// 7.11.4).
    ///
    /// # Errors
    ///
    /// As [`Handler::stream`]: [`ErrorCode::Unsupported`] for a crypt filter it cannot use, [`ErrorCode::Malformed`] for a damaged object or, when strict, a crypt filter missing from `CF`, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn chosen(
        &self,
        objects: Objects<'_>,
        is: &dyn Fn(&[u8]) -> bool,
        (typed, crypt): (bool, Option<&[u8]>),
        embedded: impl FnOnce() -> Result<bool, PdfError>,
    ) -> Result<Method, PdfError> {
        if is(b"XRef") || (!self.metadata && is(b"Metadata")) {
            return Ok(Method::Identity);
        }
        Ok(match crypt {
            Some(name) => method(objects, self.filters, name)?,
            None if is(b"EmbeddedFile") || (!typed && self.apart() && embedded()?) => self.embedded,
            None => self.stream,
        })
    }

    /// `data` of object `id` decrypted with `method` (ISO 32000-2:2020, 7.6.3.2 and 7.6.3.3,
    /// Algorithms 1 and 1.A).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a key the cipher does not take.
    fn decrypt<'data>(
        &self,
        id: ObjectId,
        method: Method,
        data: Box<dyn Pull + 'data>,
        operation: &'static str,
    ) -> Result<Box<dyn Pull + 'data>, PdfError> {
        let malformed = || PdfError::new(ErrorCode::Malformed, operation);
        Ok(match method {
            Method::Identity => data,
            Method::Rc4 => Box::new(Rc4Data {
                data,
                rc4: Rc4::new(&self.object_key(id, false)).ok_or_else(malformed)?,
            }),
            Method::Aes128 => Box::new(AesData::new(
                Aes::new(&self.object_key(id, true)).ok_or_else(malformed)?,
                data,
            )),
            Method::Aes256 => Box::new(AesData::new(
                Aes::new(&self.key).ok_or_else(malformed)?,
                data,
            )),
        })
    }

    /// How the document is protected.
    pub(crate) fn encryption(&self) -> Encryption {
        self.encryption.clone()
    }

    /// What encrypts object `number`'s data with `method` as a save writes it, of generation 0;
    /// none for Identity (ISO 32000-2:2020, 7.6.3.2 and 7.6.3.3, Algorithms 1 and 1.A).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a key the cipher does not take.
    fn encryptor<'pool>(
        &self,
        (number, ivs): (u32, &'pool RefCell<Vec<u8>>),
        method: Method,
        operation: &'static str,
    ) -> Result<Option<Encryptor<'pool>>, PdfError> {
        let id = ObjectId {
            generation: 0,
            number,
        };
        let malformed = || PdfError::new(ErrorCode::Malformed, operation);
        let (aes, rc4) = match method {
            Method::Identity => return Ok(None),
            Method::Rc4 => (
                None,
                Some(Rc4::new(&self.object_key(id, false)).ok_or_else(malformed)?),
            ),
            Method::Aes128 => (
                Some(Aes::new(&self.object_key(id, true)).ok_or_else(malformed)?),
                None,
            ),
            Method::Aes256 => (Some(Aes::new(&self.key).ok_or_else(malformed)?), None),
        };
        Ok(Some(Encryptor {
            aes,
            held: Vec::new(),
            ivs,
            operation,
            previous: None,
            rc4,
        }))
    }

    /// Whether the strings of object `id` are encrypted: all but the `Encrypt` dictionary's.
    pub(crate) fn encrypts(&self, id: ObjectId) -> bool {
        self.dictionary != Some(id)
    }

    /// Whether the key depends on the file identifier's first element (ISO 32000-2:2020,
    /// 7.6.4.3.2, Algorithm 2): of revisions 2 to 4, 5 to 16 bytes; 5 and 6's are 32.
    pub(crate) const fn identified(&self) -> bool {
        self.key.len() < 32
    }

    /// The key of object `id`, salted for AES (ISO 32000-2:2020, 7.6.3.2, Algorithm 1).
    fn object_key(&self, id: ObjectId, aes: bool) -> Vec<u8> {
        let mut md5 = Md5::default();
        md5.update(&self.key);
        md5.update(low_first(id.number).get(..3).unwrap_or_default());
        md5.update(
            low_first(u32::from(id.generation))
                .get(..2)
                .unwrap_or_default(),
        );
        if aes {
            md5.update(b"sAlT");
        }
        let hash = md5.finish();
        hash.get(..self.key.len().saturating_add(5).min(BLOCK))
            .unwrap_or_default()
            .to_vec()
    }

    /// The bytes stream `id`'s `length` stored bytes from `start` decrypt to with `method`: as
    /// many but for AES, whose IV and padding they lose, read from its last block
    /// (ISO 32000-2:2020, 7.6.3.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a key AES does not take or a source that ends before the last two blocks, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn plain_length(
        &self,
        objects: Objects<'_>,
        id: ObjectId,
        method: Method,
        (start, length): (u64, u64),
    ) -> Result<u64, PdfError> {
        let operation = objects.operation();
        let key = match method {
            Method::Identity | Method::Rc4 => return Ok(length),
            Method::Aes128 => self.object_key(id, true),
            Method::Aes256 => self.key.clone(),
        };
        let size = u64::try_from(BLOCK).unwrap_or(u64::MAX);
        let blocks = length.checked_div(size).unwrap_or_default();
        let Some(before) = blocks.checked_sub(2) else {
            return Ok(0);
        };
        let mut last = [0; 2 * BLOCK];
        let at = start.saturating_add(before.saturating_mul(size));
        if objects.source().read(at, &mut last, operation)? < last.len() {
            return Err(PdfError::new(ErrorCode::Malformed, operation));
        }
        let aes = Aes::new(&key).ok_or_else(|| PdfError::new(ErrorCode::Malformed, operation))?;
        let (previous, cipher) = last.as_chunks_mut::<BLOCK>().0.split_at_mut(1);
        if let Some(iv) = previous.first_mut() {
            aes.decrypt_cbc(iv, cipher);
        }
        let pad = cipher
            .first()
            .and_then(|block| block.last())
            .map_or(0, |&byte| usize::from(byte));
        let padding = if (1..=BLOCK).contains(&pad) { pad } else { 0 };
        Ok(blocks
            .saturating_sub(1)
            .saturating_mul(size)
            .saturating_sub(u64::try_from(padding).unwrap_or_default()))
    }

    /// Stream `id`'s stored data, dictionary at `dictionary`, decrypted as [`Self::chosen`] tells,
    /// and how; an untyped one is an embedded file as [`Objects::embedded`] tells, unless
    /// `packed`, an object stream.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`] for a crypt filter it cannot use or an object stream in an unknown filter, [`ErrorCode::Malformed`] for a damaged object, a key the cipher does not take or, when strict, a crypt filter missing from `CF`, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn stream<'data>(
        &self,
        objects: Objects<'_>,
        (id, packed): (ObjectId, bool),
        dictionary: At,
        crypt: Option<&[u8]>,
        data: Box<dyn Pull + 'data>,
    ) -> Result<(Box<dyn Pull + 'data>, Method), PdfError> {
        let kind = objects.get(dictionary, b"Type")?;
        let is = |name: &[u8]| kind.as_ref().is_some_and(|found| found.is_name(name));
        // An object stream is none, and asking would read objects from it again.
        let embedded = || Ok(!packed && objects.embedded(id.number)?);
        let used = self.chosen(objects, &is, (kind.is_some(), crypt), embedded)?;
        Ok((self.decrypt(id, used, data, objects.operation())?, used))
    }

    /// What encrypts the data of stream `number`, dictionary `entries`, as a save writes it, as
    /// [`Handler::stream`] decrypts it, `embedded` where it is an embedded file; none where it is
    /// not encrypted.
    ///
    /// # Errors
    ///
    /// As [`Handler::stream`] finding the crypt filter: [`ErrorCode::Unsupported`] for one it cannot use, [`ErrorCode::Malformed`] for a damaged object, a key the cipher does not take or, when strict, a crypt filter missing from `CF`, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn stream_encryptor<'pool>(
        &self,
        objects: Objects<'_>,
        (number, ivs): (u32, &'pool RefCell<Vec<u8>>),
        entries: &[(Vec<u8>, Object)],
        (crypt, embedded): (Option<&[u8]>, bool),
    ) -> Result<Option<Encryptor<'pool>>, PdfError> {
        let is = |name: &[u8]| typed(entries, name);
        let kind = entries.iter().any(|entry| entry.0 == b"Type");
        let used = self.chosen(objects, &is, (kind, crypt), || Ok(embedded))?;
        self.encryptor((number, ivs), used, objects.operation())
    }

    /// String `bytes` of object `id`, decrypted with `StrF` (ISO 32000-2:2020, 7.6.3.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a key the cipher does not take.
    pub(crate) fn string(
        &self,
        id: ObjectId,
        bytes: &[u8],
        operation: &'static str,
    ) -> Result<Vec<u8>, PdfError> {
        let mut data = self.decrypt(id, self.string, Box::new(bytes), operation)?;
        let mut plain = Vec::new();
        let mut buffer = [0; 256];
        loop {
            let count = data.pull(&mut buffer)?;
            let Some(part) = buffer.get(..count).filter(|part| !part.is_empty()) else {
                return Ok(plain);
            };
            plain.extend_from_slice(part);
        }
    }

    /// What encrypts the strings of object `number` with `StrF` as a save writes them; none for
    /// Identity (ISO 32000-2:2020, 7.6.3.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a key the cipher does not take.
    pub(crate) fn string_encryptor<'pool>(
        &self,
        (number, ivs): (u32, &'pool RefCell<Vec<u8>>),
        operation: &'static str,
    ) -> Result<Option<Encryptor<'pool>>, PdfError> {
        self.encryptor((number, ivs), self.string, operation)
    }
}

impl Debug for Handler {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("Handler").finish_non_exhaustive()
    }
}

/// How a crypt filter decrypts (ISO 32000-2:2020, 7.6.6, Table 25).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Method {
    /// AES-128 (`AESV2`).
    Aes128,
    /// AES-256 (`AESV3`).
    Aes256,
    /// None.
    Identity,
    /// RC4 (`V2`).
    Rc4,
}

/// RC4 data decrypted.
struct Rc4Data<'data> {
    /// The ciphertext.
    data: Box<dyn Pull + 'data>,
    /// The keystream.
    rc4: Rc4,
}

impl Pull for Rc4Data<'_> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let count = self.data.pull(buf)?;
        self.rc4.apply(buf.get_mut(..count).unwrap_or_default());
        Ok(count)
    }
}

/// What a value [`embedded_files`] walks is.
#[derive(Clone, Copy)]
enum Role {
    /// An annotation.
    Annotation,
    /// A page's `Annots`.
    Annotations,
    /// The catalog.
    Catalog,
    /// A value of a file specification's `EF`.
    File,
    /// A file specification's `EF`.
    Files,
    /// The catalog's `Names`.
    Names,
    /// A name tree node this deep.
    Node(u32),
    /// The `Kids` of a name tree node this deep.
    NodeKids(u32),
    /// A page tree node or page this deep.
    Page(u32),
    /// The `Kids` of a page tree node this deep.
    PageKids(u32),
    /// A name tree node's `Names`.
    Pairs,
    /// A file specification.
    Specification,
}

/// Whether `P` value `bits` grants `permission` in `revision` (ISO 32000-2:2020, Table 22).
fn allows(bits: u32, revision: i64, permission: Permission) -> bool {
    let set = |bit: u32| bits & 1_u32.wrapping_shl(bit.wrapping_sub(1)) != 0;
    let modern = revision >= 3;
    match permission {
        Permission::Annotate => set(6),
        Permission::Assemble => set(if modern { 11 } else { 4 }),
        Permission::Copy => set(5),
        Permission::Edit => set(4),
        Permission::FillForms => set(6) || (modern && set(9)),
        Permission::Print => set(3),
        Permission::PrintHighQuality => set(3) && (!modern || set(12)),
    }
}

/// XORs the RC4 keystream of `key` into `data`.
fn apply(key: &[u8], data: &mut [u8]) {
    if let Some(mut rc4) = Rc4::new(key) {
        rc4.apply(data);
    }
}

/// The file encryption key for `password` and the permissions granted, revisions 2 to 6, the
/// `Perms` of the `Encrypt` dictionary in object `number` checked.
///
/// A wrong password is [`ErrorCode::InvalidPassword`], a `U` too short to authenticate any
/// [`ErrorCode::Malformed`] (ISO 32000-2:2020, 7.6.4, Table 21).
///
/// # Errors
///
/// [`ErrorCode::InvalidPassword`] for a wrong password, [`ErrorCode::Malformed`] for a `U` too short, an `OE` or `UE` too short for the password that matches, or, when strict, a `Perms` that does not match `P`.
fn authenticate(
    objects: Objects<'_>,
    entries: &Entries,
    password: &str,
    (perms, number): (&[u8], Option<u32>),
) -> Result<(Vec<u8>, u32), PdfError> {
    let malformed = || PdfError {
        object_number: number,
        ..objects.malformed()
    };
    let least = match entries.revision {
        2 => 32,
        3 | 4 => BLOCK,
        _ => 48,
    };
    if entries.user.len() < least {
        return Err(malformed());
    }
    let key = if entries.revision >= 5 {
        entries.modern_key(password, malformed)?
    } else {
        pdf_doc(password).and_then(|bytes| entries.legacy_key(&bytes))
    }
    .ok_or_else(|| PdfError::new(ErrorCode::InvalidPassword, objects.operation()))?;
    let permissions = if entries.revision == 6 {
        permitted(objects, &key, perms, entries.permissions, number)?
    } else {
        entries.permissions
    };
    Ok((key, permissions))
}

/// The UTF-8 bytes to try for `password`, each cut to [`PASSWORD_LIMIT`].
///
/// Its `SASLprep` form as a query, then the password as typed where that differs or is
/// prohibited, as writers that skip `SASLprep` hash it (ISO 32000-2:2020, 7.6.4.3.3, Algorithm 2.A
/// steps a and b).
fn candidates(password: &str) -> Vec<Vec<u8>> {
    let typed = cut(password);
    match query(password).map(|prepared| cut(&prepared)) {
        Some(prepared) if prepared != typed => vec![prepared, typed],
        Some(_) | None => vec![typed],
    }
}

/// The cipher of the first of `methods` that encrypts.
fn cipher(methods: [Method; 3]) -> Cipher {
    match methods.into_iter().find(|used| *used != Method::Identity) {
        Some(Method::Aes128) => Cipher::Aes128,
        Some(Method::Aes256) => Cipher::Aes256,
        Some(Method::Rc4) => Cipher::Rc4,
        Some(Method::Identity) | None => Cipher::Unencrypted,
    }
}

/// The UTF-8 bytes of `password` used: the first [`PASSWORD_LIMIT`].
fn cut(password: &str) -> Vec<u8> {
    let bytes = password.as_bytes();
    bytes.get(..PASSWORD_LIMIT).unwrap_or(bytes).to_vec()
}

/// The permissions `P` value `bits` denies in `revision`.
fn denied(bits: u32, revision: i64) -> Vec<Permission> {
    PERMISSIONS
        .into_iter()
        .filter(|&permission| !allows(bits, revision, permission))
        .collect()
}

/// The MD5 digest of `bytes`.
fn digest(bytes: &[u8]) -> [u8; 16] {
    let mut md5 = Md5::default();
    md5.update(bytes);
    md5.finish()
}

/// The numbers of the embedded file streams that file specifications name in their `EF`, charged
/// to `kept` (ISO 32000-2:2020, 7.11.3, 7.11.4).
///
/// The file specifications are those reached from `root`, the catalog, through its
/// `EmbeddedFiles` name tree or a `FileAttachment` annotation's `FS` on a page; `follow` reads
/// the object an id names. Each object is read once, a reference to one read before skipped, so
/// a cycle too; what [`unreadable`] fails is skipped (7.3.10, 7.7.3.2, 7.9.6, 12.5.6.15).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] for a tree deeper than the depth limit, past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget; as `follow`, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn embedded_files(
    objects: Objects<'_>,
    root: Object,
    follow: &dyn Fn(ObjectId) -> Result<Object, PdfError>,
    kept: &mut Charge<'_>,
) -> Result<BTreeSet<u32>, PdfError> {
    let (operation, limit) = (objects.operation(), objects.depth_limit());
    let (mut seen, mut held, mut listed) = (BTreeSet::new(), objects.memory(), objects.memory());
    let mut read = |value: Object| -> Result<Option<(Object, Option<ObjectId>)>, PdfError> {
        if let Some(work) = objects.work() {
            work.take(1, operation)?;
        }
        let (mut found, mut id) = (value, None);
        while let Object::Reference(reached) = found {
            if seen.contains(&reached.number) {
                return Ok(None);
            }
            held.take(mapped::<u32, ()>(1), operation)?;
            let _new = seen.insert(reached.number);
            found = match follow(reached) {
                Err(error) if unreadable(&error) => return Ok(None),
                read => read?,
            };
            id = Some(reached);
        }
        Ok(Some((found, id)))
    };
    let (mut found, mut stack) = (BTreeSet::new(), vec![(root, Role::Catalog)]);
    while let Some((value, role)) = stack.pop() {
        let Some((object, id)) = read(value)? else {
            continue;
        };
        let deep = |depth: u32| {
            if depth > limit {
                Err(PdfError::new(ErrorCode::LimitExceeded, operation))
            } else {
                Ok(depth.saturating_add(1))
            }
        };
        let entry = |key: &[u8], each: Role| object.get(key).map(|item| (item, each));
        let next: Vec<(Object, Role)> = match role {
            Role::Catalog => [entry(b"Names", Role::Names), entry(b"Pages", Role::Page(0))]
                .into_iter()
                .flatten()
                .collect(),
            Role::Names => entry(b"EmbeddedFiles", Role::Node(0)).into_iter().collect(),
            Role::Node(depth) => {
                let below = deep(depth)?;
                [
                    entry(b"Names", Role::Pairs),
                    entry(b"Kids", Role::NodeKids(below)),
                ]
                .into_iter()
                .flatten()
                .collect()
            }
            Role::NodeKids(depth) => items(object, Role::Node(depth)),
            Role::Pairs => items(object, Role::Specification)
                .into_iter()
                .skip(1)
                .step_by(2)
                .collect(),
            // A node has `Kids`, a page none (7.7.3.2).
            Role::Page(depth) => entry(b"Kids", Role::PageKids(deep(depth)?))
                .or_else(|| entry(b"Annots", Role::Annotations))
                .into_iter()
                .collect(),
            Role::PageKids(depth) => items(object, Role::Page(depth)),
            Role::Annotations => items(object, Role::Annotation),
            Role::Annotation => {
                let attached = object.get(b"Subtype").is_some_and(
                    |kind| matches!(kind, Object::Name(ref name) if name == b"FileAttachment"),
                );
                entry(b"FS", Role::Specification)
                    .filter(|_| attached)
                    .into_iter()
                    .collect()
            }
            Role::Specification => entry(b"EF", Role::Files).into_iter().collect(),
            Role::Files => match object {
                Object::Dictionary(entries) => entries
                    .into_iter()
                    .map(|(_, file)| (file, Role::File))
                    .collect(),
                Object::Array(_)
                | Object::Boolean(_)
                | Object::Integer(_)
                | Object::Name(_)
                | Object::Null
                | Object::Real(_)
                | Object::Reference(_)
                | Object::Stream(..)
                | Object::String(_) => Vec::new(),
            },
            Role::File => {
                if let (Object::Stream(..), Some(stream)) = (object, id) {
                    kept.take(mapped::<u32, ()>(1), operation)?;
                    let _new = found.insert(stream.number);
                }
                Vec::new()
            }
        };
        listed.reserve(&mut stack, next.len(), operation)?;
        stack.extend(next);
    }
    Ok(found)
}

/// Encrypts `data` in place with AES-128-CBC, unpadded, the key and IV the first 32 bytes of
/// `key_iv` (ISO 32000-2:2020, 7.6.4.3.4, Algorithm 2.B step b).
fn encrypt_cbc(key_iv: &[u8], data: &mut [u8]) {
    let (Some(aes), Some(iv)) = (
        key_iv.get(..BLOCK).and_then(Aes::new),
        key_iv
            .get(BLOCK..)
            .and_then(|rest| rest.get(..BLOCK))
            .and_then(|iv| <[u8; BLOCK]>::try_from(iv).ok()),
    ) else {
        return;
    };
    aes.encrypt_cbc(&iv, data);
}

/// The first element of the file identifier in the trailer at `trailer`; empty when missing
/// (ISO 32000-2:2020, 7.5.5 and 14.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged trailer it is not before the damage of, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
fn file_id(objects: Objects<'_>, trailer: At) -> Result<Vec<u8>, PdfError> {
    let found = objects.get(trailer, b"ID")?;
    if found.is_none() && objects.salvaged(trailer).is_some() {
        return Err(objects.malformed());
    }
    let Some(Value::Array(at)) = found else {
        return Ok(Vec::new());
    };
    let mut reader = objects.reader(at)?;
    reader.set_keep(true);
    drop(reader.token()?);
    Ok(match reader.head(objects.depth_limit())? {
        Value::String(bytes) => bytes,
        Value::Array(_)
        | Value::Boolean(_)
        | Value::Dictionary(_)
        | Value::Integer(_)
        | Value::Name(_)
        | Value::Null
        | Value::Real(_)
        | Value::Reference(_) => Vec::new(),
    })
}

/// The value of `key` in the dictionary at `dictionary`, strings as stored; a reference the
/// object it names, none where that is not at an offset (ISO 32000-2:2020, 7.3.10).
///
/// # Errors
///
/// As [`Objects::get`].
fn followed(objects: Objects<'_>, dictionary: At, key: &[u8]) -> Result<Option<Value>, PdfError> {
    match objects.get(dictionary, key)? {
        Some(Value::Reference(id)) => stored(objects, id),
        found => Ok(found),
    }
}

/// The items of `object`, an array, each as `each`; none where it is not one.
fn items(object: Object, each: Role) -> Vec<(Object, Role)> {
    match object {
        Object::Array(items) => items.into_iter().map(|item| (item, each)).collect(),
        Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => Vec::new(),
    }
}

/// `value`'s bytes, least significant first.
fn low_first(value: u32) -> [u8; 4] {
    let mut bytes = [0; 4];
    let mut rest = value;
    for byte in &mut bytes {
        *byte = u8::try_from(rest & 0xFF).unwrap_or_default();
        rest >>= 8_u8;
    }
    bytes
}

/// The method of the crypt filter named `name` in `filters`.
///
/// `CFM` `None` or absent is Identity, one `filters` does not hold a deviation taken as Identity,
/// one the library cannot use [`ErrorCode::Unsupported`] (ISO 32000-2:2020, 7.6.6, Table 25).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for a `CFM` it cannot use or an object stream in an unknown filter, [`ErrorCode::Malformed`] for a damaged object, a crypt filter no dictionary or, when strict, one missing from `filters`, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn method(objects: Objects<'_>, filters: Option<At>, name: &[u8]) -> Result<Method, PdfError> {
    if name == b"Identity" {
        return Ok(Method::Identity);
    }
    let Some(found) = filters
        .map(|at| objects.get(at, name))
        .transpose()?
        .flatten()
    else {
        objects.deviation("7.6.6", "crypt filter missing from CF", None, None)?;
        return Ok(Method::Identity);
    };
    let filter = objects.dictionary(Some(found))?;
    match followed(objects, filter, b"CFM")? {
        None => Ok(Method::Identity),
        Some(Value::Name(cfm)) => match cfm.as_slice() {
            b"None" => Ok(Method::Identity),
            b"V2" => Ok(Method::Rc4),
            b"AESV2" => Ok(Method::Aes128),
            b"AESV3" => Ok(Method::Aes256),
            _ => Err(PdfError::new(ErrorCode::Unsupported, objects.operation())),
        },
        Some(_) => Err(PdfError::new(ErrorCode::Unsupported, objects.operation())),
    }
}

/// The standard security handler of the document whose trailer is at `trailer`, authenticated
/// with `password`, user or owner; none when unencrypted.
///
/// Another handler is [`ErrorCode::Unsupported`], a wrong password [`ErrorCode::InvalidPassword`]
/// (ISO 32000-2:2020, 7.6.2 to 7.6.4).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for another handler, `V` or `R`, or an object stream in an unknown filter, [`ErrorCode::InvalidPassword`] for a wrong password, [`ErrorCode::Malformed`] for a damaged object or `Encrypt` dictionary, a `Length` out of range, a `U`, `OE` or `UE` too short, or, when strict, a crypt filter missing from `CF` or a `Perms` that does not match `P`, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
pub(crate) fn open(
    objects: Objects<'_>,
    trailer: At,
    password: &str,
) -> Result<Option<Handler>, PdfError> {
    let Some(entry) = objects.get(trailer, b"Encrypt")? else {
        return Ok(None);
    };
    let operation = objects.operation();
    let unsupported = || PdfError::new(ErrorCode::Unsupported, operation);
    let dictionary = entry.reference();
    let encrypt = objects.dictionary(Some(entry))?;
    if !followed(objects, encrypt, b"Filter")?.is_some_and(|filter| filter.is_name(b"Standard")) {
        return Err(unsupported());
    }
    let integer = |key: &[u8]| -> Result<Option<i64>, PdfError> {
        Ok(followed(objects, encrypt, key)?
            .as_ref()
            .and_then(Value::integer))
    };
    let string = |key: &[u8]| -> Result<Vec<u8>, PdfError> {
        Ok(match followed(objects, encrypt, key)? {
            Some(Value::String(bytes)) => bytes,
            Some(_) | None => Vec::new(),
        })
    };
    let version = integer(b"V")?.unwrap_or_default();
    let filters = objects
        .get(encrypt, b"CF")?
        .map(|found| objects.dictionary(Some(found)))
        .transpose()?;
    let named = |key: &[u8], default: Method| -> Result<Method, PdfError> {
        match followed(objects, encrypt, key)? {
            Some(Value::Name(name)) => method(objects, filters, &name),
            Some(_) | None => Ok(default),
        }
    };
    let (stream, strings, embedded) = match version {
        1 | 2 => (Method::Rc4, Method::Rc4, Method::Rc4),
        4 | 5 => {
            let stream = named(b"StmF", Method::Identity)?;
            (
                stream,
                named(b"StrF", Method::Identity)?,
                named(b"EFF", stream)?,
            )
        }
        _ => return Err(unsupported()),
    };
    let revision = integer(b"R")?.unwrap_or_default();
    let bits = integer(b"Length")?.unwrap_or(if version == 4 { 128 } else { 40 });
    let length = match revision {
        2 => 5,
        3 | 4 if (40..=128).contains(&bits) && bits.trailing_zeros() >= 3 => {
            usize::try_from(bits >> 3_u8).unwrap_or_default()
        }
        3 | 4 => return Err(objects.malformed()),
        _ => 0,
    };
    let entries = Entries {
        id: file_id(objects, trailer)?,
        length,
        metadata: version < 4
            || !matches!(
                followed(objects, encrypt, b"EncryptMetadata")?,
                Some(Value::Boolean(false))
            ),
        owner: string(b"O")?,
        owner_key: string(b"OE")?,
        permissions: u32::try_from(integer(b"P")?.unwrap_or_default() & 0xFFFF_FFFF)
            .unwrap_or_default(),
        revision,
        user: string(b"U")?,
        user_key: string(b"UE")?,
    };
    if !(2..=6).contains(&revision) {
        return Err(unsupported());
    }
    let perms = string(b"Perms")?;
    let (key, permissions) = authenticate(
        objects,
        &entries,
        password,
        (&perms, dictionary.map(|id| id.number)),
    )?;
    Ok(Some(Handler {
        dictionary,
        embedded,
        encryption: Encryption {
            certificate: false,
            cipher: cipher([stream, strings, embedded]),
            restrictions: denied(permissions, revision),
        },
        filters,
        key,
        metadata: entries.metadata,
        stream,
        string: strings,
    }))
}

/// `password` padded or cut to 32 bytes (ISO 32000-2:2020, 7.6.4.3.2, Algorithm 2 step a).
fn padded(password: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    for (slot, byte) in out.iter_mut().zip(password.iter().chain(&PAD)) {
        *slot = *byte;
    }
    out
}

/// The permissions `Perms` holds, decrypted with `key`, where its bytes 9 to 11 are `adb`, else
/// `declared`.
///
/// Either differing from `declared`, `P`, is a deviation in object `number` (ISO 32000-2:2020,
/// 7.6.4.3.3, Algorithm 2.A step f).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] when strict for a `Perms` that does not match `P`.
fn permitted(
    objects: Objects<'_>,
    key: &[u8],
    perms: &[u8],
    declared: u32,
    number: Option<u32>,
) -> Result<u32, PdfError> {
    let plain = Aes::new(key)
        .zip(perms.first_chunk::<BLOCK>())
        .map(|(aes, &block)| {
            let mut blocks = [block];
            aes.decrypt_cbc(&mut [0; BLOCK], &mut blocks);
            blocks[0]
        })
        .filter(|plain| plain.get(9..12) == Some(b"adb".as_slice()));
    let found = plain.map(|bytes| {
        let low = bytes.get(..4).unwrap_or_default();
        low.iter().rev().fold(0_u32, |value, &byte| {
            value.wrapping_shl(8) | u32::from(byte)
        })
    });
    if found != Some(declared) {
        objects.deviation("7.6.4.3.3", "Perms does not match P", number, None)?;
    }
    Ok(found.unwrap_or(declared))
}

/// `password` prepared by `SASLprep` as a query, its unassigned code points kept (RFC 4013, 2;
/// RFC 3454, 6 and 7); none where the output is prohibited or its bidirectional text is.
fn query(password: &str) -> Option<String> {
    let prepared: String = password
        .chars()
        .map(|character| {
            if non_ascii_space_character(character) {
                ' '
            } else {
                character
            }
        })
        .filter(|&character| !commonly_mapped_to_nothing(character))
        .nfkc()
        .collect();
    let prohibited = |character: char| {
        non_ascii_space_character(character)
            || ascii_control_character(character)
            || non_ascii_control_character(character)
            || private_use(character)
            || non_character_code_point(character)
            || surrogate_code(character)
            || inappropriate_for_plain_text(character)
            || inappropriate_for_canonical_representation(character)
            || change_display_properties_or_deprecated(character)
            || tagging_character(character)
    };
    let right_to_left = prepared.contains(bidi_r_or_al)
        && (prepared.contains(bidi_l)
            || !prepared.starts_with(bidi_r_or_al)
            || !prepared.ends_with(bidi_r_or_al));
    (!prepared.contains(prohibited) && !right_to_left).then_some(prepared)
}

/// An AES initialization vector, the last 16 bytes of `ivs`, refilled with [`CHUNK`] random bytes
/// when short (ISO 32000-2:2020, 7.6.3.1).
///
/// # Errors
///
/// [`ErrorCode::Io`] when the system's random number generator fails.
fn random(ivs: &RefCell<Vec<u8>>, operation: &'static str) -> Result<[u8; BLOCK], PdfError> {
    let mut held = ivs.borrow_mut();
    if held.len() < BLOCK {
        let mut fresh = vec![0; CHUNK];
        getrandom::fill(&mut fresh).map_err(|_error| PdfError::new(ErrorCode::Io, operation))?;
        *held = fresh;
    }
    let at = held.len().saturating_sub(BLOCK);
    held.split_off(at)
        .try_into()
        .map_err(|_error| PdfError::new(ErrorCode::Io, operation))
}

/// Object `id`, strings as stored; none where it is not at an offset (ISO 32000-2:2020, 7.3.10).
///
/// # Errors
///
/// As [`Objects::get`].
pub(crate) fn stored(objects: Objects<'_>, id: ObjectId) -> Result<Option<Value>, PdfError> {
    let Some(mut reader) = objects.located(id)? else {
        return Ok(None);
    };
    reader.set_keep(true);
    let value = reader.head(objects.depth_limit())?;
    objects.charge(&mut reader)?;
    Ok(Some(value))
}

/// Whether `entries`' `Type` is `name`, as [`Handler::stream`] reads it: direct.
pub(crate) fn typed(entries: &[(Vec<u8>, Object)], name: &[u8]) -> bool {
    entries
        .iter()
        .find(|entry| entry.0 == b"Type")
        .is_some_and(|entry| matches!(entry.1, Object::Name(ref found) if found == name))
}

/// Whether `error` is of a part that cannot be read, which a walk skips: malformed or unsupported.
pub(crate) const fn unreadable(error: &PdfError) -> bool {
    matches!(error.code(), ErrorCode::Malformed | ErrorCode::Unsupported)
}

/// The file encryption key `wrapped` (`OE` or `UE`) holds, decrypted with `key` by AES-256-CBC
/// with a zero IV and no padding (ISO 32000-2:2020, 7.6.4.3.3, Algorithm 2.A steps d and e).
fn unwrap_key(key: &[u8], wrapped: &[u8]) -> Option<Vec<u8>> {
    let aes = Aes::new(key)?;
    let mut plain = wrapped.get(..32)?.to_vec();
    aes.decrypt_cbc(&mut [0; BLOCK], plain.as_chunks_mut::<BLOCK>().0);
    Some(plain)
}

/// `plain`, whole blocks, encrypted with `key` by AES-256-CBC with a zero IV and no padding
/// (ISO 32000-2:2020, 7.6.4.4, Algorithms 8 to 10).
fn wrap_key(key: &[u8], plain: &[u8]) -> Option<Vec<u8>> {
    let mut wrapped = plain.to_vec();
    Aes::new(key)?.encrypt_cbc(&[0; BLOCK], &mut wrapped);
    Some(wrapped)
}

/// `key`, each byte combined with `round` by exclusive or.
fn xored(key: &[u8], round: u8) -> Vec<u8> {
    key.iter().map(|byte| byte ^ round).collect()
}
