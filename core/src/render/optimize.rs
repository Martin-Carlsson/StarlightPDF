//! Pages made smaller as they are written (ISO 32000-2:2020, 8.9.5, 10.4.2.2).

pub(crate) mod changes;
mod gray;
pub(crate) mod images;
mod resample;
mod subset;
mod survey;
mod walk;

use crate::PdfError;
use crate::store::Objects;
use crate::writer::doubtful;

/// Fails with [`crate::ErrorCode::LimitExceeded`] once `count` passes the policy's objects: what is
/// noted of each object, or of each way content is drawn, grows no further.
fn counted(objects: Objects<'_>, count: usize) -> Result<(), PdfError> {
    objects
        .slots(u32::try_from(count).unwrap_or(u32::MAX))
        .map(|_size| ())
}

/// `result`'s value; none for a part that stays as it is.
fn kept<T>(result: Result<T, PdfError>) -> Result<Option<T>, PdfError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if doubtful(&error) => Ok(None),
        Err(error) => Err(error),
    }
}
