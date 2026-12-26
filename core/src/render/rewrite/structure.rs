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

/// The level `BDC` or `BMC`, `name`, with `operands` opens, its operator at `span`, and its property
/// list, which it does not hold yet.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn level(
    run: &Run<'_, '_>,
    (name, operands): (&[u8], &[Object]),
    span: (u64, u64),
) -> Result<(Level, Option<Resolved>), PdfError> {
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
        return Ok((level, None));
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
    if let Some(list) = found.as_ref()
        && let Object::Integer(id) = *data::entry(job, list.value(), b"MCID")?.value()
    {
        level.id = Some(id);
    }
    Ok((level, found))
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
pub(crate) fn numbers(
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
pub(crate) fn parent_tree(job: &Job<'_>) -> Result<Object, PdfError> {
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
/// Of a kid with both, `every` changes both, else only the first.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn retargeted<F>(
    job: &Job<'_>,
    stage: &mut Stage,
    element: &mut Object,
    (to, every): (F, bool),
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
                if !every {
                    break;
                }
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
pub(crate) fn worded(list: &Object, keys: &[&[u8]]) -> bool {
    keys.iter()
        .any(|key| !matches!(*data::stored(list, key), Object::Null))
}
