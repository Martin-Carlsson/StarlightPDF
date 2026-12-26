//! What structure says of content a mark touches: its words for it removed
//! (ISO 32000-2:2020, 14.6, 14.7, 14.9.3 to 14.9.5).

use alloc::collections::BTreeSet;

use crate::PdfError;
use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::render::job::Job;
use crate::render::rewrite::stage::Stage;
use crate::render::rewrite::structure::{NODE_WORK, numbers, parent_tree, retargeted, without};

/// The attributes that say how far content goes, of an element or an artifact (14.8.2.2.2,
/// 14.8.5.4).
const EXTENT: [&[u8]; 3] = [b"BBox", b"Height", b"Width"];

/// The keys that say what an element's own content is or how far it goes: its attributes, their
/// classes, its pronunciation and its title (14.7.2, 14.7.6, 14.8.5.4, 14.9.6).
const OWN: [&[u8]; 4] = [b"A", b"C", b"Phoneme", b"T"];

/// The keys that say what content is: associated files, replacement text, alternate description and
/// expansion (14.9, 14.13).
const WORDS: [&[u8]; 4] = [b"AF", b"ActualText", b"Alt", b"E"];

/// Removes the words of the structure elements `struck`, parent tree keys and `MCID`s, reaches,
/// and those of `annotations`, keys and the annotations removed.
///
/// Each annotation is removed from its element's kids, and the words of their ancestors too
/// (14.7.4.4, 14.7.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a number tree node without `Limits`, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(super) fn clear(
    job: &Job<'_>,
    stage: &mut Stage,
    struck: &[(i64, i64)],
    annotations: &[(i64, Option<ObjectId>)],
) -> Result<(), PdfError> {
    if struck.is_empty() && annotations.is_empty() {
        return Ok(());
    }
    let keys = struck
        .iter()
        .map(|entry| entry.0)
        .chain(annotations.iter().map(|entry| entry.0));
    let found = numbers(job, &parent_tree(job)?, &keys.collect())?;
    let mut elements = Vec::new();
    let mut seen = BTreeSet::new();
    let mut add = |element: ObjectId, annotation: Option<ObjectId>| {
        let key = (element.number, element.generation);
        if seen.insert((key, annotation.map(|id| (id.number, id.generation)))) {
            elements.push((element, annotation));
        }
    };
    for &(key, id) in struck {
        if let Some(&(_, Object::Array(ref items))) = found.get(&key)
            && let Some(&Object::Reference(element)) =
                usize::try_from(id).ok().and_then(|at| items.get(at))
        {
            add(element, None);
        }
    }
    for &(key, annotation) in annotations {
        if let Some(&(Object::Reference(element), _)) = found.get(&key) {
            add(element, annotation);
        }
    }
    for (element, annotation) in elements {
        cleared(job, stage, element, annotation)?;
    }
    Ok(())
}

/// Removes the words of `element` and its ancestors, what else is its own, of the ancestors'
/// attributes the extent, and `annotation` from its kids.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
fn cleared(
    job: &Job<'_>,
    stage: &mut Stage,
    element: ObjectId,
    annotation: Option<ObjectId>,
) -> Result<(), PdfError> {
    let mut at = element;
    let mut gone = annotation;
    for _ in 0..=job.objects.depth_limit() {
        job.spend(NODE_WORK)?;
        let mut value = stage.get(job, at)?;
        if !matches!(value, Object::Dictionary(_)) {
            return Ok(());
        }
        let mut changed = without(&mut value, &WORDS);
        if at == element {
            changed |= without(&mut value, &OWN);
        } else if let Some(mut attributes) = value.get(b"A")
            && shrunk(job, stage, &mut attributes, 0)?
        {
            value.set(b"A", Some(attributes));
            changed = true;
        } else {
            // They say nothing of an extent.
        }
        if let Some(removed) = gone.take() {
            changed |= retargeted(
                job,
                stage,
                &mut value,
                (|kid| (kid == removed).then_some(None), false),
            )?;
        }
        let parent = value.get(b"P");
        if changed {
            stage.set(job, at, value)?;
        }
        let Some(Object::Reference(next)) = parent else {
            return Ok(());
        };
        at = next;
    }
    Err(job.limit())
}

/// Points the structure elements of the parent tree keys of each of `moved`, an object, its copy
/// or none where it is left out, and the keys, at the copy, or no longer at it (14.7.4.3, 14.7.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a number tree node without `Limits`, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(super) fn moved(
    job: &Job<'_>,
    stage: &mut Stage,
    moved: &[(ObjectId, Option<ObjectId>, Vec<i64>)],
) -> Result<(), PdfError> {
    if moved.is_empty() {
        return Ok(());
    }
    let wanted = moved.iter().flat_map(|entry| entry.2.iter().copied());
    let found = numbers(job, &parent_tree(job)?, &wanted.collect())?;
    for &(from, to, ref keys) in moved {
        for key in keys {
            let elements = found.get(key).map_or_else(Vec::new, |entry| {
                if let Object::Array(ref items) = entry.1 {
                    items.clone()
                } else {
                    vec![entry.0.clone()]
                }
            });
            for item in elements {
                let Object::Reference(element) = item else {
                    continue;
                };
                job.spend(NODE_WORK)?;
                let mut value = stage.get(job, element)?;
                if retargeted(
                    job,
                    stage,
                    &mut value,
                    (|kid| (kid == from).then_some(to), false),
                )? {
                    stage.set(job, element, value)?;
                }
            }
        }
    }
    Ok(())
}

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
