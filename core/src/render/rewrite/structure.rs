//! What structure says of content that changes (ISO 32000-2:2020, 14.6, 14.7, 14.9.3 to 14.9.5).

use alloc::borrow::Cow;
use alloc::collections::{BTreeMap, BTreeSet};
use core::slice;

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

/// An object's number and generation.
type Number = (u32, u16);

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
    // Each element once, with the annotations it loses.
    let mut elements: BTreeMap<Number, BTreeSet<Number>> = BTreeMap::new();
    let mut add = |element: ObjectId, annotation: Option<ObjectId>| {
        let removed = elements.entry(number(element)).or_default();
        removed.extend(annotation.map(number));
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
    let mut above = BTreeMap::new();
    for (element, removed) in elements {
        cleared(job, stage, (element, &removed), (strip, &mut above))?;
    }
    Ok(())
}

/// Runs `strip` on `element` and its ancestors, and leaves `removed` out of its kids; `above` holds
/// how many levels each element passed has from it up, itself one, and those are not run again.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
fn cleared(
    job: &Job<'_>,
    stage: &mut Stage,
    (element, removed): (Number, &BTreeSet<Number>),
    (strip, above): (Strip, &mut BTreeMap<Number, u32>),
) -> Result<(), PdfError> {
    // As deep as objects nest, and the element itself.
    let most = job.objects.depth_limit().saturating_add(1);
    let mut path = Vec::new();
    let mut at = element;
    let mut levels = 0_u32;
    let rest = loop {
        let known = above.get(&at).copied();
        let own = path.is_empty();
        if !own && let Some(found) = known {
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
        let _old: Option<u32> = above.insert(at, known.unwrap_or(u32::MAX));
        path.push(at);
        levels = levels.saturating_add(1);
        if !matches!(value, Object::Dictionary(_)) {
            break 0;
        }
        let mut changed = strip(job, stage, &mut value, own)?;
        if own && !removed.is_empty() {
            let to = |kid: ObjectId| removed.contains(&number(kid)).then_some(None);
            changed |= retargeted(job, stage, &mut value, to)?;
        }
        let parent = value.get(b"P");
        if changed {
            stage.set(job, id, value)?;
        }
        // Its ancestors were run for one below it.
        if known.is_some() {
            return Ok(());
        }
        let Some(Object::Reference(next)) = parent else {
            break 0;
        };
        at = number(next);
    };
    let mut height = rest;
    for passed in path.into_iter().rev() {
        height = height.saturating_add(1);
        let _endless: Option<u32> = above.insert(passed, height);
    }
    if height > most {
        return Err(job.limit());
    }
    Ok(())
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
    // What takes the place of each, by the first of its copies, and the keys that lead to it.
    let mut copies: BTreeMap<Number, (Option<ObjectId>, &[i64])> = BTreeMap::new();
    let mut wanted = BTreeSet::new();
    for &(from, to, ref keys) in moved {
        let _first: &mut (Option<ObjectId>, &[i64]) =
            copies.entry(number(from)).or_insert((to, keys));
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
            own.iter().any(leads).then_some(copy)
        };
        if retargeted(job, stage, &mut value, to)? {
            stage.set(job, id, value)?;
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

/// The number and generation of `id`, by which ids are told apart and ordered.
const fn number(id: ObjectId) -> Number {
    (id.number, id.generation)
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

/// Makes the kids of `element` that refer by `Obj` or `Stm` to what `to` tells of refer to what it
/// gives, staged where their own objects, or leaves them out where that is none; whether any did
/// (14.7.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
fn retargeted<F>(
    job: &Job<'_>,
    stage: &mut Stage,
    element: &mut Object,
    to: F,
) -> Result<bool, PdfError>
where
    F: Fn(ObjectId) -> Option<Option<ObjectId>>,
{
    let (objects, overlay) = (job.objects, &*job.overlay);
    let stored = data::stored(element, b"K");
    let followed = if matches!(*stored, Object::Reference(_)) {
        Cow::Owned(overlay.direct(objects, stored.clone())?)
    } else {
        Cow::Borrowed(stored)
    };
    let (items, single) = match *followed {
        Object::Array(ref items) => (items.as_slice(), false),
        Object::Dictionary(_) => (slice::from_ref(stored), true),
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => return Ok(false),
    };
    // Made once one changes.
    let mut kept: Option<Vec<Object>> = None;
    for (place, item) in items.iter().enumerate() {
        job.spend(NODE_WORK)?;
        let own = match *item {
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
        let kid = match own {
            Some(id) => stage.look(job, id)?,
            None => Cow::Borrowed(item),
        };
        let mut found = Vec::new();
        for key in [&b"Obj"[..], b"Stm"] {
            if let Object::Reference(id) = *data::stored(&kid, key)
                && let Some(copy) = to(id)
            {
                found.push((key, copy));
            }
        }
        if found.is_empty() {
            if let Some(ref mut listed) = kept {
                listed.push(item.clone());
            }
            continue;
        }
        let mut made = kid.into_owned();
        let listed = kept.get_or_insert_with(|| items.get(..place).unwrap_or_default().to_vec());
        let mut stays = true;
        for (key, copy) in found {
            stays &= copy.is_some();
            made.set(key, copy.map(Object::Reference));
        }
        if !stays {
            continue;
        }
        if let Some(id) = own {
            stage.set(job, id, made)?;
            listed.push(item.clone());
        } else {
            listed.push(made);
        }
    }
    let Some(mut listed) = kept else {
        return Ok(false);
    };
    element.set(
        b"K",
        if single {
            listed.pop()
        } else {
            Some(Object::Array(listed))
        },
    );
    Ok(true)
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
