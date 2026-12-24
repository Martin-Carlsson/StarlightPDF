//! The digests signatures use.

use super::sha1::Sha1;
use super::sha2::{Sha256, Sha384, Sha512, sha256, sha384, sha512};

/// A digest algorithm (FIPS 180-4).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Hash {
    /// SHA-1.
    Sha1,
    /// SHA-256.
    Sha256,
    /// SHA-384.
    Sha384,
    /// SHA-512.
    Sha512,
}

impl Hash {
    /// The digest of `data`.
    pub(crate) fn digest(self, data: &[u8]) -> Vec<u8> {
        match self {
            Self::Sha1 => {
                let mut hasher = Sha1::default();
                hasher.update(data);
                hasher.finish().to_vec()
            }
            Self::Sha256 => sha256(data).to_vec(),
            Self::Sha384 => sha384(data).to_vec(),
            Self::Sha512 => sha512(data).to_vec(),
        }
    }

    /// The digest's length in bytes.
    pub(crate) const fn size(self) -> usize {
        match self {
            Self::Sha1 => 20,
            Self::Sha256 => 32,
            Self::Sha384 => 48,
            Self::Sha512 => 64,
        }
    }
}

/// A digest being computed.
pub(crate) enum Hasher {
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
    pub(crate) fn finish(self) -> Vec<u8> {
        match self {
            Self::Sha1(state) => state.finish().to_vec(),
            Self::Sha256(state) => state.finish().to_vec(),
            Self::Sha384(state) => state.finish().to_vec(),
            Self::Sha512(state) => state.finish().to_vec(),
        }
    }

    /// A digest of `hash` over nothing yet.
    pub(crate) fn new(hash: Hash) -> Self {
        match hash {
            Hash::Sha1 => Self::Sha1(Sha1::default()),
            Hash::Sha256 => Self::Sha256(Sha256::default()),
            Hash::Sha384 => Self::Sha384(Sha384::default()),
            Hash::Sha512 => Self::Sha512(Sha512::default()),
        }
    }

    /// Hashes more bytes.
    pub(crate) fn update(&mut self, data: &[u8]) {
        match *self {
            Self::Sha1(ref mut state) => state.update(data),
            Self::Sha256(ref mut state) => state.update(data),
            Self::Sha384(ref mut state) => state.update(data),
            Self::Sha512(ref mut state) => state.update(data),
        }
    }
}
