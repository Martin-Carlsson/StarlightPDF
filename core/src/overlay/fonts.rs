//! The fonts added to a document.

use alloc::collections::BTreeMap;
use alloc::sync::Arc;

use crate::embedding::{Added, Codes, File};
use crate::objects::ObjectId;
use crate::overlay::{Edits, Object, Overlay};
use crate::store::Objects;
use crate::{ErrorCode, PdfError};

/// A font as [`Added::drawn`] gives it: it and its objects.
type Drawn = (Added, Vec<Object>);

/// Adds `file`, embedded whole where `whole`, or finds it added before, whole from now on where
/// `whole`.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] where another file has its name, else as [`Added::drawn`].
pub(crate) fn add(
    overlay: &Overlay,
    objects: Objects<'_>,
    file: File,
    whole: bool,
) -> Result<(), PdfError> {
    let mut edits = overlay.edits();
    let found = edits.fonts().and_then(|fonts| fonts.get(file.name()));
    let made = match found {
        Some(added) if !added.file().same(&file) => {
            return Err(PdfError::new(
                ErrorCode::InvalidArgument,
                objects.operation(),
            ));
        }
        Some(added) => added.drawn(objects, (&Codes::new(), whole), &mut 0)?,
        None => (Added::new(file, whole), Vec::new()),
    };
    keep(&mut edits, vec![made]);
    drop(edits);
    Ok(())
}

/// Embeds what a draw takes of each font of `drawn`, by name, one without objects under the number
/// reserved for it where given: of all or, where it fails, none.
///
/// # Errors
///
/// As [`Added::drawn`]; [`ErrorCode::StaleHandle`] for a font not added, [`ErrorCode::BudgetExceeded`] where the objects do not fit.
pub(crate) fn embed(
    edits: &mut Edits,
    objects: Objects<'_>,
    drawn: &[(&str, &Codes, Option<ObjectId>)],
) -> Result<(), PdfError> {
    let operation = objects.operation();
    let mut next = edits.next;
    let made = drawn
        .iter()
        .map(|&(name, codes, reserved)| {
            edits
                .fonts()
                .and_then(|fonts| fonts.get(name))
                .ok_or_else(|| PdfError::new(ErrorCode::StaleHandle, operation))?
                .numbered(reserved)
                .drawn(objects, (codes, false), &mut next)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let new = usize::try_from(next.saturating_sub(edits.next)).unwrap_or(usize::MAX);
    // Beside the entries paid for already, which the draw's other objects take.
    let unused = edits.paid.0.saturating_sub(edits.objects.len());
    edits.room(unused.saturating_add(new), operation)?;
    edits.next = next;
    keep(edits, made);
    Ok(())
}

/// The font added as `name`.
pub(crate) fn find(overlay: &Overlay, name: &str) -> Option<Added> {
    overlay.edits().fonts()?.get(name).cloned()
}

/// Keeps the fonts `made`, whose new objects are paid for.
fn keep(edits: &mut Edits, made: Vec<Drawn>) {
    for (added, objects) in made {
        if !objects.is_empty() {
            edits.changes = edits.changes.wrapping_add(1);
        }
        for (&ObjectId { generation, number }, object) in added.ids().iter().zip(objects) {
            let _old = edits.objects.insert(number, (generation, object, 0));
        }
        let fonts = &mut edits.extra.get_or_insert_default().fonts;
        let _old = fonts.insert(Arc::clone(added.file().name()), added);
    }
}

/// The programs, by number, of the fonts embedded whole.
pub(crate) fn whole(overlay: &Overlay) -> Vec<u32> {
    let edits = overlay.edits();
    let added = edits.fonts().into_iter().flat_map(BTreeMap::values);
    let found = added
        .filter(|font| font.is_whole())
        .filter_map(|font| Some(font.ids().get(3)?.number))
        .collect();
    drop(edits);
    found
}
