//! What structure says of content that changes (ISO 32000-2:2020, 14.6, 14.7, 14.9.3 to 14.9.5).

use alloc::collections::{BTreeMap, BTreeSet};

use crate::PdfError;
use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::render::data::{self, Category, Resolved};
use crate::render::interpret::Run;
use crate::render::job::Job;
use crate::render::rewrite::stage::Stage;
use crate::syntax::write_name;

/// Work of a node of the parent tree, or an element.
pub(crate) const NODE_WORK: u64 = 64;

/// A marked-content level open.
pub(crate) struct Level {
    /// Its `MCID`.
    pub id: Option<i64>,
    /// Its property list's name in `Properties`; none where inline or absent.
    pub name: Option<Vec<u8>>,
    /// Its property list, where it has a key that would go.
    pub properties: Option<Resolved>,
    /// Where its operator is.
    pub span: (u64, u64),
    /// Its tag.
    pub tag: Vec<u8>,
    /// Content that changes is in it.
    pub touched: bool,
}

/// What reaches structure elements: `StructParents` keys and `MCID`s, and `StructParent` keys and the
/// annotations removed, none for one that stays (14.7.5.4).
pub(crate) type Reached<'from> = (&'from [(i64, i64)], &'from [(i64, Option<ObjectId>)]);

/// Removes what no longer holds from a structure element whose content changes, or, where not, from
/// an ancestor of one; whether it had any.
pub(crate) type Strip = fn(&Job<'_>, &mut Stage, &mut Object, bool) -> Result<bool, PdfError>;

/// Runs `strip` on the structure elements `struck` and `annotations` reach, and their ancestors.
///
/// Each annotation is removed from its element's kids (14.7.4.4, 14.7.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a number tree node without `Limits`, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn clear(
    job: &Job<'_>,
    stage: &mut Stage,
    (struck, annotations): Reached<'_>,
    strip: Strip,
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
        cleared(job, stage, (element, annotation), strip)?;
    }
    Ok(())
}

/// Runs `strip` on `element` and its ancestors, and removes `annotation` from its kids.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
fn cleared(
    job: &Job<'_>,
    stage: &mut Stage,
    (element, annotation): (ObjectId, Option<ObjectId>),
    strip: Strip,
) -> Result<(), PdfError> {
    let mut at = element;
    let mut gone = annotation;
    for _ in 0..=job.objects.depth_limit() {
        job.spend(NODE_WORK)?;
        let mut value = stage.get(job, at)?;
        if !matches!(value, Object::Dictionary(_)) {
            return Ok(());
        }
        let mut changed = strip(job, stage, &mut value, at == element)?;
        if let Some(removed) = gone.take() {
            changed |= retargeted(job, stage, &mut value, (removed, None))?;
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

/// The parent tree key `key` of `owner`, a page or a form: `StructParents` or `StructParent`
/// (14.7.4.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn key(job: &Job<'_>, owner: &Object, key: &[u8]) -> Result<Option<i64>, PdfError> {
    let found = data::entry(job, owner, key)?;
    Ok(if let Object::Integer(number) = *found.value() {
        Some(number)
    } else {
        None
    })
}

/// The level `BDC` or `BMC`, `name`, with `operands` opens, its operator at `span`; `keys` of its
/// property list would go.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn level(
    run: &Run<'_, '_>,
    (name, operands): (&[u8], &[Object]),
    span: (u64, u64),
    keys: &[&[u8]],
) -> Result<Level, PdfError> {
    let job = run.job;
    let tag = operands.first().and_then(data::name).unwrap_or_default();
    let mut level = Level {
        id: None,
        name: None,
        properties: None,
        span,
        tag: tag.to_vec(),
        touched: false,
    };
    if name != b"BDC" {
        return Ok(level);
    }
    let given = operands.get(1).unwrap_or(&Object::Null);
    let found = if let Some(key) = data::name(given) {
        level.name = Some(key.to_vec());
        named(run, key)?
    } else if matches!(*given, Object::Dictionary(_)) {
        Some(data::resolve(job, given)?)
    } else {
        None
    };
    let Some(list) = found else {
        return Ok(level);
    };
    if let Object::Integer(id) = *data::entry(job, list.value(), b"MCID")?.value() {
        level.id = Some(id);
    }
    if worded(list.value(), keys) {
        level.properties = Some(list);
    }
    Ok(level)
}

/// Points the structure elements of the parent tree keys of each of `moved`, an object, its copy
/// or none where it is left out, and the keys, at the copy, or no longer at it (14.7.4.3, 14.7.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a number tree node without `Limits`, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn moved(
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
                if retargeted(job, stage, &mut value, (from, to))? {
                    stage.set(job, element, value)?;
                }
            }
        }
    }
    Ok(())
}

/// The property list `name` of `run`'s resources; none where it is not a dictionary (14.6.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn named(run: &Run<'_, '_>, name: &[u8]) -> Result<Option<Resolved>, PdfError> {
    let found = data::named(run.job, &run.scope, Category::Properties, name)?;
    Ok(found.filter(|list| matches!(*list.value(), Object::Dictionary(_))))
}

/// The values of `keys` in the number tree `tree`, as stored and followed, the first where one is
/// held twice: each node read once, and none whose limits hold none of them (7.9.7).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a node without `Limits`, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
fn numbers(
    job: &Job<'_>,
    tree: &Object,
    keys: &BTreeSet<i64>,
) -> Result<BTreeMap<i64, (Object, Object)>, PdfError> {
    let (objects, overlay) = (job.objects, &*job.overlay);
    let mut found = BTreeMap::new();
    if keys.is_empty() {
        return Ok(found);
    }
    let mut pending = vec![(tree.clone(), 0_u32)];
    while let Some((node, depth)) = pending.pop() {
        job.spend(NODE_WORK)?;
        if depth > objects.depth_limit() {
            return Err(job.limit());
        }
        if let Object::Array(pairs) = overlay.entry(objects, &node, b"Nums")? {
            let mut items = pairs.into_iter();
            while let (Some(key), Some(value)) = (items.next(), items.next()) {
                job.spend(1)?;
                if let Object::Integer(at) = overlay.direct(objects, key)?
                    && keys.contains(&at)
                    && !found.contains_key(&at)
                {
                    let followed = overlay.direct(objects, value.clone())?;
                    let _new: Option<(Object, Object)> = found.insert(at, (value, followed));
                }
            }
            continue;
        }
        let Object::Array(kids) = overlay.entry(objects, &node, b"Kids")? else {
            continue;
        };
        let mut taken = Vec::new();
        for kid in kids {
            job.spend(1)?;
            let child = overlay.direct(objects, kid)?;
            let mut bounds = Vec::new();
            if let Object::Array(limits) = overlay.entry(objects, &child, b"Limits")? {
                for limit in limits {
                    bounds.push(overlay.direct(objects, limit)?);
                }
            }
            let held = if let [Object::Integer(low), Object::Integer(high)] = *bounds.as_slice() {
                low <= high && keys.range(low..=high).next().is_some()
            } else {
                // Required, yet searched without (7.9.7).
                job.warn("7.9.7", "a number tree node lacks Limits")?;
                true
            };
            if held {
                taken.push((child, depth.saturating_add(1)));
            }
        }
        pending.extend(taken.into_iter().rev());
    }
    Ok(found)
}

/// The parent tree, as stored; null where none (14.7.5.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
fn parent_tree(job: &Job<'_>) -> Result<Object, PdfError> {
    let (objects, overlay) = (job.objects, &*job.overlay);
    let trailer = Object::Dictionary(overlay.trailer(objects)?);
    let catalog = overlay.entry(objects, &trailer, b"Root")?;
    let root = overlay.entry(objects, &catalog, b"StructTreeRoot")?;
    overlay.entry(objects, &root, b"ParentTree")
}

/// The operator of `level` up to its property list, and that list, `list`, without `keys`.
///
/// None for an optional content object, staged without them: visibility goes by it, so it keeps its
/// number (8.11.3.2, 8.11.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn relisted(
    job: &Job<'_>,
    stage: &mut Stage,
    (level, list): (&Level, &Resolved),
    keys: &[&[u8]],
) -> Result<Option<(String, Object)>, PdfError> {
    if let Some(id) = list.id()
        && level.tag == b"OC"
    {
        let held = stage.get(job, id)?;
        if worded(&held, keys) {
            stage.set(job, id, stripped(&held, keys))?;
        }
        return Ok(None);
    }
    let mut text = String::new();
    write_name(&mut text, &level.tag);
    text.push(' ');
    Ok(Some((text, stripped(list.value(), keys))))
}

/// Makes the kids of `element` that refer by `Obj` or `Stm` to `from` refer to `to`, staged where
/// their own objects, or leaves them out where none; whether any did (14.7.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
fn retargeted(
    job: &Job<'_>,
    stage: &mut Stage,
    element: &mut Object,
    (from, to): (ObjectId, Option<ObjectId>),
) -> Result<bool, PdfError> {
    let (objects, overlay) = (job.objects, &*job.overlay);
    let found = element.get(b"K").unwrap_or(Object::Null);
    let (items, single) = match overlay.direct(objects, found.clone())? {
        Object::Array(items) => (items, false),
        Object::Dictionary(_) => (vec![found], true),
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => return Ok(false),
    };
    let mut changed = false;
    let mut kept = Vec::new();
    for item in items {
        job.spend(NODE_WORK)?;
        let own = match item {
            Object::Reference(id) => Some(id),
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Stream(..)
            | Object::String(_) => None,
        };
        let mut kid = match own {
            Some(id) => stage.get(job, id)?,
            None => item.clone(),
        };
        let keys = [&b"Obj"[..], b"Stm"];
        let Some(key) = keys
            .into_iter()
            .find(|key| matches!(kid.get(key), Some(Object::Reference(id)) if id == from))
        else {
            kept.push(item);
            continue;
        };
        changed = true;
        let Some(copy) = to else {
            continue;
        };
        kid.set(key, Some(Object::Reference(copy)));
        match own {
            Some(id) => {
                stage.set(job, id, kid)?;
                kept.push(item);
            }
            None => kept.push(kid),
        }
    }
    if changed {
        element.set(
            b"K",
            if single {
                kept.pop()
            } else {
                Some(Object::Array(kept))
            },
        );
    }
    Ok(changed)
}

/// `list` without `keys`.
pub(crate) fn stripped(list: &Object, keys: &[&[u8]]) -> Object {
    let mut made = list.clone();
    let _changed = without(&mut made, keys);
    made
}

/// Removes `keys` from `value`; whether it had any.
pub(crate) fn without(value: &mut Object, keys: &[&[u8]]) -> bool {
    let mut changed = false;
    for key in keys {
        if value.get(key).is_some() {
            value.set(key, None);
            changed = true;
        }
    }
    changed
}

/// Whether `list` has one of `keys`.
fn worded(list: &Object, keys: &[&[u8]]) -> bool {
    keys.iter()
        .any(|key| !matches!(*data::stored(list, key), Object::Null))
}
