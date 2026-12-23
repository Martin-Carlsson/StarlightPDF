//! What changed in a file after a signature (ISO 32000-2:2020, 12.8.2.2).

use crate::PdfError;
use crate::overlay::Overlay;
use crate::signatures::ChangeStatus;
use crate::store::Objects;

/// What changed in the source of `objects` after the signed bytes, which end at `end`, under
/// the `DocMDP` permission `permission`, if any; `overlay` holds the document's changes.
///
/// Placeholder: [`ChangeStatus::Unchanged`] when the signed bytes end the file, else
/// [`ChangeStatus::Allowed`]; still to compare the objects as of the signed revision with the
/// file's.
///
/// # Errors
///
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails.
pub(crate) fn changes(
    objects: Objects<'_>,
    overlay: &Overlay,
    end: Option<u64>,
    permission: Option<u8>,
) -> Result<ChangeStatus, PdfError> {
    if end == Some(objects.file_length()?) {
        return Ok(ChangeStatus::Unchanged);
    }
    let _: (&Overlay, Option<u8>) = (overlay, permission);
    Ok(ChangeStatus::Allowed)
}
