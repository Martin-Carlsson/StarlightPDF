//! A new standard security handler from passwords (ISO 32000-2:2020, 7.6.4.4).

use core::cell::RefCell;

use stringprep::tables::unassigned_code_point;

use super::{Entries, Handler, Method, cut, denied, low_first, padded, query, random, wrap_key};
use crate::document::SaveOptions;
use crate::metadata::pdf_doc;
use crate::overlay::{Dictionary, Object};
use crate::security::{Cipher, Encryption, Permission};
use crate::{ErrorCode, PdfError, Version};

/// A new handler and what the file it encrypts says of it.
pub(crate) struct Protected {
    /// The `Encrypt` dictionary.
    pub dictionary: Dictionary,
    /// The handler.
    pub handler: Handler,
    /// The file identifier's first element.
    pub id: Vec<u8>,
}

/// The protection save options ask for, its passwords prepared.
pub(crate) struct Protection {
    /// The cipher, not [`Cipher::Unencrypted`].
    cipher: Cipher,
    /// The owner password: the user's when none is given (7.6.4.4, Algorithm 3 step a).
    owner: Vec<u8>,
    /// `P` as 32 bits.
    permissions: u32,
    /// The user password.
    user: Vec<u8>,
}

impl Protection {
    /// The protection `options` ask for, none without a cipher.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::InvalidArgument`] for a password or restriction without a cipher, a cipher without a password, or a password the cipher does not take (ISO 32000-2:2020, 7.6.4.3.2, 7.6.4.3.3).
    pub(crate) fn new(
        options: &SaveOptions,
        operation: &'static str,
    ) -> Result<Option<Self>, PdfError> {
        let invalid = || PdfError::new(ErrorCode::InvalidArgument, operation);
        let given = [&options.user_password, &options.owner_password];
        let prepared = |prepare: fn(&str) -> Option<Vec<u8>>| {
            let [user, owner] = given.map(|password| prepare(password).ok_or_else(invalid));
            Ok((user?, owner?))
        };
        let (cipher, (user, mut owner)) = match options.cipher {
            Some(cipher @ (Cipher::Aes128 | Cipher::Rc4)) => (cipher, prepared(pdf_doc)?),
            Some(cipher @ Cipher::Aes256) => (cipher, prepared(stored_password)?),
            Some(Cipher::Unencrypted) | None => {
                let plain = given.iter().all(|password| password.is_empty())
                    && options.restrictions.is_empty();
                return if plain { Ok(None) } else { Err(invalid()) };
            }
        };
        if owner.is_empty() {
            owner.clone_from(&user);
        }
        if owner.is_empty() {
            return Err(invalid());
        }
        Ok(Some(Self {
            cipher,
            owner,
            permissions: permissions(&options.restrictions),
            user,
        }))
    }

    /// Its handler for a file whose identifier's first element is `id`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] when the system's random number generator fails, [`ErrorCode::Malformed`] for a key AES does not take: none.
    pub(crate) fn protected(
        &self,
        id: Vec<u8>,
        operation: &'static str,
    ) -> Result<Protected, PdfError> {
        let (version, revision, method, filter) = match self.cipher {
            Cipher::Aes256 => (5, 6, Method::Aes256, Some((b"AESV3", 32))),
            Cipher::Aes128 => (4, 4, Method::Aes128, Some((b"AESV2", 16))),
            Cipher::Rc4 | Cipher::Unencrypted => (2, 3, Method::Rc4, None),
        };
        let mut entries = Entries {
            id,
            length: 16,
            metadata: true,
            owner: padded(&self.user).to_vec(),
            owner_key: Vec::new(),
            permissions: self.permissions,
            revision,
            user: Vec::new(),
            user_key: Vec::new(),
        };
        let mut dictionary = Vec::new();
        let mut set = |key: &[u8], value: Object| dictionary.push((key.to_vec(), value));
        let key = if revision == 6 {
            let pool = RefCell::new(Vec::new());
            let draw = || random(&pool, operation);
            let key = [draw()?, draw()?].concat();
            let wrap = |wrapping: &[u8], plain: &[u8]| {
                wrap_key(wrapping, plain)
                    .ok_or_else(|| PdfError::new(ErrorCode::Malformed, operation))
            };
            (entries.user, entries.user_key) = {
                let (user, wrapping) = entries.sealed(&self.user, draw()?, &[]);
                (user, wrap(&wrapping, &key)?)
            };
            (entries.owner, entries.owner_key) = {
                let (owner, wrapping) = entries.sealed(&self.owner, draw()?, &entries.user);
                (owner, wrap(&wrapping, &key)?)
            };
            // Algorithm 10.
            let mut perms = low_first(self.permissions).to_vec();
            perms.extend_from_slice(b"\xFF\xFF\xFF\xFFTadb");
            perms.extend_from_slice(draw()?.get(..4).unwrap_or_default());
            set(b"Perms", Object::String(wrap(&key, &perms)?));
            set(b"OE", Object::String(entries.owner_key));
            set(b"UE", Object::String(entries.user_key));
            key
        } else {
            // Algorithm 3: its RC4 passes are exclusive ors, so Algorithm 7's, in the reverse
            // order, do the same.
            entries.owner = entries.owner_to_user(&self.owner).to_vec();
            let key = entries.file_key(&padded(&self.user));
            entries.user = entries.user_hash(&key).to_vec();
            // Arbitrary padding (Algorithm 5 step f).
            entries.user.resize(32, 0);
            key
        };
        let name = |text: &[u8]| Object::Name(text.to_vec());
        set(b"Filter", name(b"Standard"));
        set(b"V", Object::Integer(version));
        set(b"R", Object::Integer(revision));
        set(b"O", Object::String(entries.owner));
        set(b"U", Object::String(entries.user));
        // Negative, as its high bits are set (7.6.4.2).
        set(
            b"P",
            Object::Integer(i64::from(self.permissions.cast_signed())),
        );
        if let Some((found, length)) = filter {
            let standard = vec![
                (b"CFM".to_vec(), name(found)),
                (b"Length".to_vec(), Object::Integer(length)),
            ];
            set(
                b"CF",
                Object::Dictionary(vec![(b"StdCF".to_vec(), Object::Dictionary(standard))]),
            );
            set(b"StmF", name(b"StdCF"));
            set(b"StrF", name(b"StdCF"));
        } else {
            set(b"Length", Object::Integer(128));
        }
        Ok(Protected {
            dictionary,
            handler: Handler {
                dictionary: None,
                embedded: method,
                encryption: Encryption {
                    certificate: false,
                    cipher: self.cipher,
                    restrictions: denied(self.permissions, revision),
                },
                filters: None,
                key,
                metadata: true,
                stream: method,
                string: method,
            },
            id: entries.id,
        })
    }

    /// `version`, or the first with the cipher where later (ISO 32000-2:2020, Tables 20 and 25).
    pub(crate) fn version(&self, version: Version) -> Version {
        let least = match self.cipher {
            Cipher::Aes256 => (2, 0),
            Cipher::Aes128 => (1, 6),
            Cipher::Rc4 | Cipher::Unencrypted => (1, 4),
        };
        let (major, minor) = least.max((version.major, version.minor));
        Version { major, minor }
    }
}

/// `P` with the bits of `restrictions` clear, and the first two, reserved
/// (ISO 32000-2:2020, 7.6.4.2, Table 22).
fn permissions(restrictions: &[Permission]) -> u32 {
    restrictions
        .iter()
        .map(|restriction| match *restriction {
            Permission::Annotate => 1 << 5_u8,
            Permission::Assemble => 1 << 10_u8,
            Permission::Copy => 1 << 4_u8,
            Permission::Edit => 1 << 3_u8,
            // Bit 6 fills forms too.
            Permission::FillForms => (1 << 8_u8) | (1 << 5_u8),
            Permission::Print => 1 << 2_u8,
            Permission::PrintHighQuality => 1 << 11_u8,
        })
        .fold(!0b11, |bits, clear: u32| bits & !clear)
}

/// `password` prepared by `SASLprep` as a stored string, cut; none where that prohibits it, as it
/// does unassigned code points (RFC 4013, 2.5; RFC 3454, 7; ISO 32000-2:2020, 7.6.4.3.3).
fn stored_password(password: &str) -> Option<Vec<u8>> {
    // Before normalizing, which newer Unicode data does to some.
    if password.contains(unassigned_code_point) {
        return None;
    }
    query(password).map(|prepared| cut(&prepared))
}
