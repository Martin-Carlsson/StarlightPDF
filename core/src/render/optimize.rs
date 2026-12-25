//! Pages made smaller as they are written (ISO 32000-2:2020, 8.9.5, 10.4.2.2).

pub(crate) mod changes;
mod filters;
mod gray;
pub(crate) mod images;
mod lossy;
mod resample;
mod subset;
mod survey;
mod walk;

pub(crate) use subset::tagged;

use crate::store::Objects;
use crate::writer::doubtful;
use crate::{ErrorCode, PdfError};

/// Fails with [`crate::ErrorCode::LimitExceeded`] once `count` passes the policy's objects: what is
/// noted of each object, or of each way content is drawn, grows no further.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past the policy's objects.
fn counted(objects: Objects<'_>, count: usize) -> Result<(), PdfError> {
    objects
        .slots(u32::try_from(count).unwrap_or(u32::MAX))
        .map(|_size| ())
}

/// `result`'s value; none for a part that stays as it is.
///
/// # Errors
///
/// `result`'s error unless [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`] or
/// [`ErrorCode::Unsupported`].
fn kept<T>(result: Result<T, PdfError>) -> Result<Option<T>, PdfError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if doubtful(&error) => Ok(None),
        Err(error) => Err(error),
    }
}

/// `result`'s value; none for a part that cannot be read, references that do not end included,
/// which stays as it is. Past a limit it fails rather than leave the part as it is.
///
/// # Errors
///
/// `result`'s error unless [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`] or
/// [`ErrorCode::LimitExceeded`] for references that do not end.
fn readable<T>(result: Result<T, PdfError>) -> Result<Option<T>, PdfError> {
    match result {
        Err(error) if error.code() == ErrorCode::LimitExceeded && !error.is_unended() => Err(error),
        other => kept(other),
    }
}
