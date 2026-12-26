//! What structure says of content a mark touches: its words for it, which go
//! (ISO 32000-2:2020, 14.6, 14.7, 14.9.3 to 14.9.5).

use crate::PdfError;
use crate::overlay::Object;
use crate::render::job::Job;
use crate::render::rewrite::stage::Stage;
use crate::render::rewrite::structure::{NODE_WORK, without};

/// The attributes that say how far content goes, of an element or an artifact (14.8.2.2.2,
/// 14.8.5.4).
const EXTENT: [&[u8]; 3] = [b"BBox", b"Height", b"Width"];

/// The keys that say what an element's own content is or how far it goes: its attributes, their
/// classes, its pronunciation and its title (14.7.2, 14.7.6, 14.8.5.4, 14.9.6).
const OWN: [&[u8]; 4] = [b"A", b"C", b"Phoneme", b"T"];

/// The keys that say what content is: associated files, replacement text, alternate description and
/// expansion (14.9, 14.13).
const WORDS: [&[u8]; 4] = [b"AF", b"ActualText", b"Alt", b"E"];

/// Removes the extent from `attributes`, a dictionary, a stream or an array of them, staged where
/// their own objects; whether that changed `attributes` itself (14.7.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
fn shrunk(
    job: &Job<'_>,
    stage: &mut Stage,
    attributes: &mut Object,
    depth: u8,
) -> Result<bool, PdfError> {
    job.spend(NODE_WORK)?;
    match *attributes {
        // An array, its items, and what those refer to.
        Object::Reference(id) if depth < 3 => {
            let mut held = stage.get(job, id)?;
            if shrunk(job, stage, &mut held, depth.saturating_add(1))? {
                stage.set(job, id, held)?;
            }
            Ok(false)
        }
        Object::Array(ref mut items) if depth < 3 => {
            let mut changed = false;
            for item in items {
                changed |= shrunk(job, stage, item, depth.saturating_add(1))?;
            }
            Ok(changed)
        }
        Object::Dictionary(_) | Object::Stream(..) => Ok(without(attributes, &EXTENT)),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::String(_) => Ok(false),
    }
}

/// The keys of a property list that say what content is or how far it goes.
pub(super) fn told() -> Vec<&'static [u8]> {
    [&WORDS[..], &EXTENT, &[b"Phoneme"]].concat()
}

/// Removes the words of `element`, and of one a mark touches itself, as `own` tells, what else is
/// its own, of others' attributes the extent; whether it had any.
///
/// # Errors
///
/// As [`shrunk`].
pub(super) fn wordless(
    job: &Job<'_>,
    stage: &mut Stage,
    element: &mut Object,
    own: bool,
) -> Result<bool, PdfError> {
    let mut changed = without(element, &WORDS);
    if own {
        changed |= without(element, &OWN);
    } else if let Some(mut attributes) = element.get(b"A")
        && shrunk(job, stage, &mut attributes, 0)?
    {
        element.set(b"A", Some(attributes));
        changed = true;
    } else {
        // They say nothing of an extent.
    }
    Ok(changed)
}
