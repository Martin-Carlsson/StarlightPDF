//! The structure of content an edit changes, each element read once (ISO 32000-2:2020, 14.7).

use alloc::collections::{BTreeMap, BTreeSet};
use core::slice;

use crate::PdfError;
use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::render::data;
use crate::render::edit::walk::WORDS;
use crate::render::job::Job;
use crate::render::rewrite::stage::Stage;
use crate::render::rewrite::structure::{NODE_WORK, numbers, parent_tree, retargeted, without};

/// An object's number and generation.
type Number = (u32, u16);

/// Removes [`WORDS`] from the structure elements `struck`, `StructParents` keys and `MCID`s, and
/// `forms`, `StructParent` keys, reach, and from their ancestors (14.7.5.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a number tree node without `Limits`, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(super) fn clear(
    job: &Job<'_>,
    stage: &mut Stage,
    (struck, forms): (&[(i64, i64)], &[i64]),
) -> Result<(), PdfError> {
    if struck.is_empty() && forms.is_empty() {
        return Ok(());
    }
    let keys = struck
        .iter()
        .map(|entry| entry.0)
        .chain(forms.iter().copied());
    let found = numbers(job, &parent_tree(job)?, &keys.collect())?;
    let mut elements = BTreeSet::new();
    for &(key, id) in struck {
        if let Some(&(_, Object::Array(ref items))) = found.get(&key)
            && let Some(&Object::Reference(element)) =
                usize::try_from(id).ok().and_then(|at| items.get(at))
        {
            let _new: bool = elements.insert(number(element));
        }
    }
    for key in forms {
        if let Some(&(Object::Reference(element), _)) = found.get(key) {
            let _new: bool = elements.insert(number(element));
        }
    }
    let mut above = BTreeMap::new();
    for element in elements {
        cleared(job, stage, element, &mut above)?;
    }
    Ok(())
}

/// Removes [`WORDS`] from `element` and its ancestors but those in `above`, which holds how many
/// levels each element passed has from it up, itself one.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
fn cleared(
    job: &Job<'_>,
    stage: &mut Stage,
    element: Number,
    above: &mut BTreeMap<Number, u32>,
) -> Result<(), PdfError> {
    // As deep as objects nest, and the element itself.
    let most = job.objects.depth_limit().saturating_add(1);
    let mut path = Vec::new();
    let mut at = element;
    let mut levels = 0_u32;
    let mut height = loop {
        if let Some(&found) = above.get(&at) {
            break found;
        }
        if levels >= most {
            return Err(job.limit());
        }
        job.spend(NODE_WORK)?;
        let id = ObjectId {
            generation: at.1,
            number: at.0,
        };
        let mut value = stage.get(job, id)?;
        // Endless until its end is found.
        let _none: Option<u32> = above.insert(at, u32::MAX);
        path.push(at);
        levels = levels.saturating_add(1);
        if !matches!(value, Object::Dictionary(_)) {
            break 0;
        }
        let parent = value.get(b"P");
        if without(&mut value, &WORDS) {
            stage.set(job, id, value)?;
        }
        let Some(Object::Reference(next)) = parent else {
            break 0;
        };
        at = number(next);
    };
    for passed in path.into_iter().rev() {
        height = height.saturating_add(1);
        let _endless: Option<u32> = above.insert(passed, height);
    }
    if height > most {
        return Err(job.limit());
    }
    Ok(())
}

/// Points the structure elements of the parent tree keys of each of `moved`, a form, its copy
/// and the keys, at the copy (14.7.4.3, 14.7.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a number tree node without `Limits`, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(super) fn moved(
    job: &Job<'_>,
    stage: &mut Stage,
    moved: &[(ObjectId, ObjectId, Vec<i64>)],
) -> Result<(), PdfError> {
    if moved.is_empty() {
        return Ok(());
    }
    // What takes the place of each, by the first of its copies, and the keys that lead to it.
    let mut copies: BTreeMap<Number, (ObjectId, &[i64])> = BTreeMap::new();
    let mut wanted = BTreeSet::new();
    for &(from, to, ref keys) in moved {
        let _first: &mut (ObjectId, &[i64]) = copies.entry(number(from)).or_insert((to, keys));
        wanted.extend(keys.iter().copied());
    }
    // Each element once, with the keys that lead to it.
    let mut reached = BTreeSet::new();
    for (key, (stored, followed)) in numbers(job, &parent_tree(job)?, &wanted)? {
        let listed = data::items(&followed).unwrap_or_else(|| slice::from_ref(&stored));
        reached.extend(listed.iter().filter_map(|item| match *item {
            Object::Reference(element) => Some((number(element), key)),
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Stream(..)
            | Object::String(_) => None,
        }));
    }
    let listed: Vec<(Number, i64)> = reached.into_iter().collect();
    for keys in listed.chunk_by(|one, next| one.0 == next.0) {
        let Some(&((element, generation), _)) = keys.first() else {
            continue;
        };
        job.spend(NODE_WORK)?;
        let id = ObjectId {
            generation,
            number: element,
        };
        let mut value = stage.get(job, id)?;
        let to = |kid: ObjectId| {
            let &(copy, own) = copies.get(&number(kid))?;
            let leads = |key: &i64| keys.binary_search_by_key(key, |entry| entry.1).is_ok();
            own.iter().any(leads).then_some(Some(copy))
        };
        // A reader may follow either of a kid's references, so none is left at the original.
        if retargeted(job, stage, &mut value, (to, true))? {
            stage.set(job, id, value)?;
        }
    }
    Ok(())
}

/// The number and generation of `id`, by which ids are told apart and ordered.
const fn number(id: ObjectId) -> Number {
    (id.number, id.generation)
}
