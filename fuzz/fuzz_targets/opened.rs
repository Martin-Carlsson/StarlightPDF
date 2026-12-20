//! Opening a document with the empty password, else encrypted seeds' user password.

use alloc::sync::Arc;

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::ResourcePolicy;
use starlightpdf::{ErrorCode, PdfError};

use crate::policy;

/// The passwords tried in turn.
const PASSWORDS: [&str; 2] = ["", "user"];

/// The document in `bytes`, its decoded data and objects limited, opened with `password`, strictly
/// if `strict`.
///
/// # Errors
///
/// [`ErrorCode::InvalidHeader`], [`ErrorCode::InvalidPassword`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`], [`ErrorCode::Unsupported`].
pub(crate) fn open(bytes: Vec<u8>, strict: bool, password: &str) -> Result<Document, PdfError> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(bytes);
    let mut limits = policy::limits();
    limits.object_limit = Some(1 << 16_u32);
    let mut options = OpenOptions::default();
    options.password = String::from(password);
    options.strict = strict;
    Document::open(
        &Source::from_bytes(&source)?,
        Some(&ResourcePolicy::new(&limits)?),
        &options,
    )
}

/// The document in `file`, opened as [`open`] does with the first of [`PASSWORDS`] that opens it,
/// and that password.
pub(crate) fn opened(file: &[u8], strict: bool) -> Option<(Document, &'static str)> {
    for password in PASSWORDS {
        match open(file.to_vec(), strict, password) {
            Ok(document) => return Some((document, password)),
            Err(error) if error.code() == ErrorCode::InvalidPassword => {}
            Err(_) => return None,
        }
    }
    None
}
