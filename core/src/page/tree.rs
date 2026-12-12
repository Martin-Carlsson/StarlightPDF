//! Pages as the page tree's `Kids` give them, each node's `Count` checked against them
//! (ISO 32000-2:2020, 7.7.3.2).

use alloc::vec;

use super::Kids;
use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay};
use crate::store::Objects;
use crate::syntax::{At, Value};
use crate::{ErrorCode, PdfError};

/// The deviation a wrong `Count` records.
const WRONG: &str = "Count wrong or missing";

/// Why a lookup by `Count` gave up: a node whose `Kids` ran out before its index, or a kid whose
/// `Count` is not a whole number.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Doubt {
    /// A node whose `Kids` ran out.
    Short(ObjectId),
    /// A kid whose `Count` is negative, missing or not an integer.
    Unusable(ObjectId),
}

/// A node being walked: its id, none for a root written in the catalog, its kids from the next,
/// its `Count` and the pages under the kids read.
struct Frame<'store> {
    /// Its `Count`, where an integer.
    declared: Option<i64>,
    /// Its id.
    id: Option<ObjectId>,
    /// Its kids.
    kids: Kids<'store>,
    /// Pages under the kids read.
    pages: u64,
}

/// Where a walk ended: at the page sought, with the nodes from the root to it and its index in
/// the last one's `Kids`, or past the last page, with the pages.
pub(crate) enum Walked {
    /// The page, the nodes by id, the root's only where indirect, and its index.
    Found(ObjectId, Vec<ObjectId>, usize),
    /// The pages.
    Past(u64),
}

impl<'store> Frame<'store> {
    /// The node `node`, which the overlay holds or which is written in the catalog.
    fn held(
        objects: Objects<'store>,
        overlay: &Overlay,
        id: Option<ObjectId>,
        node: &Object,
    ) -> Result<Self, PdfError> {
        let Object::Array(items) = overlay.entry(objects, node, b"Kids")? else {
            return Err(objects.malformed());
        };
        let declared = held_count(objects, overlay, node)?;
        Ok(Self::new(id, Kids::Direct(items, 0), declared))
    }

    /// A node of `kids` and `declared`, nothing read under it.
    const fn new(id: Option<ObjectId>, kids: Kids<'store>, declared: Option<i64>) -> Self {
        Self {
            declared,
            id,
            kids,
            pages: 0,
        }
    }

    /// The kid `id` read through `overlay`, of which only `Kids` and `Count` are read; none for a
    /// page; one not a dictionary is malformed.
    fn open(
        objects: Objects<'store>,
        overlay: &Overlay,
        id: ObjectId,
    ) -> Result<Option<Self>, PdfError> {
        if overlay.holds(id.number) {
            let Some((generation, node)) =
                overlay.get_entries(objects, id.number, &[b"Kids", b"Count"])?
            else {
                return Err(objects.malformed());
            };
            if generation != id.generation || !matches!(node, Object::Dictionary(_)) {
                return Err(objects.malformed());
            }
            if node.get(b"Kids").is_none() {
                return Ok(None);
            }
            return Self::held(objects, overlay, Some(id), &node).map(Some);
        }
        let node = objects.dictionary(Some(Value::Reference(id)))?;
        if objects.get(node, b"Kids")?.is_none() {
            return Ok(None);
        }
        Self::stored(objects, overlay, Some(id), node).map(Some)
    }

    /// The root of the page tree through `overlay`; a page there is malformed.
    fn root(objects: Objects<'store>, overlay: &Overlay) -> Result<Self, PdfError> {
        let id = if overlay.is_changed() {
            match overlay.catalog(objects)?.1.take(b"Pages") {
                Some(Object::Reference(id)) => id,
                Some(node @ Object::Dictionary(_)) => {
                    return Self::held(objects, overlay, None, &node);
                }
                Some(_) | None => return Err(objects.malformed()),
            }
        } else {
            // Read in place: a catalog or root node can be too large to hold.
            let catalog = objects.dictionary(objects.get(objects.trailer()?, b"Root")?)?;
            match objects.get(catalog, b"Pages")? {
                Some(Value::Reference(id)) => id,
                Some(Value::Dictionary(node)) => {
                    return Self::stored(objects, overlay, None, node);
                }
                Some(_) | None => return Err(objects.malformed()),
            }
        };
        Self::open(objects, overlay, id)
            .and_then(|found| found.ok_or_else(|| objects.malformed()))
            .map_err(|error| error.in_object(id.number))
    }

    /// The node at `node`, read in place.
    fn stored(
        objects: Objects<'store>,
        overlay: &Overlay,
        id: Option<ObjectId>,
        node: At,
    ) -> Result<Self, PdfError> {
        let kids = match objects.get(node, b"Kids")? {
            // An array the overlay holds is read through it.
            Some(Value::Reference(array)) if overlay.holds(array.number) => {
                match overlay.direct(objects, Object::Reference(array))? {
                    Object::Array(items) => Kids::Direct(items, 0),
                    Object::Boolean(_)
                    | Object::Dictionary(_)
                    | Object::Integer(_)
                    | Object::Name(_)
                    | Object::Null
                    | Object::Real(_)
                    | Object::Reference(_)
                    | Object::Stream(..)
                    | Object::String(_) => return Err(objects.malformed()),
                }
            }
            Some(Value::Reference(array)) => Kids::read(
                objects,
                node,
                objects
                    .resolve(array)?
                    .array()
                    .ok_or_else(|| objects.malformed())?,
            )?,
            Some(found) => Kids::read(
                objects,
                node,
                found.array().ok_or_else(|| objects.malformed())?,
            )?,
            None => return Err(objects.malformed()),
        };
        let declared = stored_count(objects, overlay, node)?;
        Ok(Self::new(id, kids, declared))
    }
}

/// Where a lookup that gave up for `doubt` finds the page at `index`: the doubt recorded, a node
/// whose `Kids` ran out counted from them, which records its wrong `Count` or one under it, then
/// the page tree walked in `Kids` order (ISO 32000-2:2020, 7.7.3.2).
pub(crate) fn find(
    objects: Objects<'_>,
    overlay: &Overlay,
    index: u64,
    doubt: Doubt,
) -> Result<Walked, PdfError> {
    match doubt {
        Doubt::Short(id) => {
            let node = Frame::open(objects, overlay, id)
                .and_then(|found| found.ok_or_else(|| objects.malformed()))
                .map_err(|error| error.in_object(id.number))?;
            drop(walk(objects, overlay, node, None, &mut [])?);
        }
        Doubt::Unusable(id) => objects.deviation("7.7.3.2", WRONG, Some(id.number), None)?,
    }
    walk(
        objects,
        overlay,
        Frame::root(objects, overlay)?,
        Some(index),
        &mut [],
    )
}

/// The page at `index` through `overlay`, found by walking the page tree in `Kids` order, else the
/// pages (ISO 32000-2:2020, 7.7.3.2).
pub(crate) fn walked(
    objects: Objects<'_>,
    overlay: &Overlay,
    index: u64,
) -> Result<Walked, PdfError> {
    walk(
        objects,
        overlay,
        Frame::root(objects, overlay)?,
        Some(index),
        &mut [],
    )
}

/// The `Count` of `node`, which the overlay holds or which is written in the catalog, where an
/// integer.
fn held_count(
    objects: Objects<'_>,
    overlay: &Overlay,
    node: &Object,
) -> Result<Option<i64>, PdfError> {
    Ok(match overlay.entry(objects, node, b"Count")? {
        Object::Integer(found) => Some(found),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => None,
    })
}

/// The pages under each of the nodes `path` through `overlay`, from one walk of the page tree
/// (ISO 32000-2:2020, 7.7.3.2).
pub(crate) fn path_pages(
    objects: Objects<'_>,
    overlay: &Overlay,
    path: &[ObjectId],
) -> Result<Vec<u64>, PdfError> {
    let mut found: Vec<(ObjectId, Option<u64>)> = path.iter().map(|&id| (id, None)).collect();
    drop(walk(
        objects,
        overlay,
        Frame::root(objects, overlay)?,
        None,
        &mut found,
    )?);
    found
        .into_iter()
        .map(|(_, pages)| pages.ok_or_else(|| objects.malformed()))
        .collect()
}

/// The pages of the page tree through `overlay`, as its `Kids` give them; kept while the overlay
/// and store are as they were (ISO 32000-2:2020, 7.7.3.2).
pub(crate) fn pages(objects: Objects<'_>, overlay: &Overlay) -> Result<u64, PdfError> {
    let rebuilt = objects.rebuilt();
    if let Some(found) = overlay.counted(rebuilt) {
        return Ok(found);
    }
    let changes = overlay.changes();
    match walk(
        objects,
        overlay,
        Frame::root(objects, overlay)?,
        None,
        &mut [],
    )? {
        Walked::Past(found) => {
            overlay.keep_count((changes, rebuilt), found);
            Ok(found)
        }
        Walked::Found(..) => Err(objects.malformed()),
    }
}

/// The `Count` of the node at `node`, read in place, where an integer.
fn stored_count(
    objects: Objects<'_>,
    overlay: &Overlay,
    node: At,
) -> Result<Option<i64>, PdfError> {
    Ok(match objects.get(node, b"Count")? {
        // A count the overlay holds is read through it.
        Some(Value::Reference(held)) if overlay.holds(held.number) => {
            match overlay.direct(objects, Object::Reference(held))? {
                Object::Integer(found) => Some(found),
                Object::Array(_)
                | Object::Boolean(_)
                | Object::Dictionary(_)
                | Object::Name(_)
                | Object::Null
                | Object::Real(_)
                | Object::Reference(_)
                | Object::Stream(..)
                | Object::String(_) => None,
            }
        }
        Some(Value::Reference(stored)) => objects.resolve(stored)?.integer(),
        found => found.as_ref().and_then(Value::integer),
    })
}

/// Whether the kid `id` of a page tree node is a node, read through `overlay`, and the pages a
/// lookup takes under it: 1 for a page, a node's `Count`; none where that is not a whole number.
/// Only `Kids` and `Count` are read (ISO 32000-2:2020, 7.7.3.2).
pub(crate) fn taken(
    objects: Objects<'_>,
    overlay: &Overlay,
    id: ObjectId,
) -> Result<Option<(bool, u64)>, PdfError> {
    let read = || -> Result<Option<Option<i64>>, PdfError> {
        if overlay.holds(id.number) {
            let Some((generation, node)) =
                overlay.get_entries(objects, id.number, &[b"Kids", b"Count"])?
            else {
                return Err(objects.malformed());
            };
            if generation != id.generation || !matches!(node, Object::Dictionary(_)) {
                return Err(objects.malformed());
            }
            if node.get(b"Kids").is_none() {
                return Ok(None);
            }
            return held_count(objects, overlay, &node).map(Some);
        }
        let node = objects.dictionary(Some(Value::Reference(id)))?;
        if objects.get(node, b"Kids")?.is_none() {
            return Ok(None);
        }
        stored_count(objects, overlay, node).map(Some)
    };
    Ok(read()
        .map_err(|error| error.in_object(id.number))?
        .map_or(Some((false, 1)), |declared| {
            declared
                .and_then(|count| u64::try_from(count).ok())
                .map(|count| (true, count))
        }))
}

/// The pages under node `id` through `overlay`: its `Count` where a whole number, else as its
/// `Kids` give them (ISO 32000-2:2020, 7.7.3.2).
pub(crate) fn under(
    objects: Objects<'_>,
    overlay: &Overlay,
    id: ObjectId,
) -> Result<u64, PdfError> {
    if let Some((_, found)) = taken(objects, overlay, id)? {
        return Ok(found);
    }
    let node = Frame::open(objects, overlay, id)
        .and_then(|found| found.ok_or_else(|| objects.malformed()))
        .map_err(|error| error.in_object(id.number))?;
    match walk(objects, overlay, node, None, &mut [])? {
        Walked::Past(found) => Ok(found),
        Walked::Found(..) => Err(objects.malformed()),
    }
}

/// The page tree under `top` walked in `Kids` order to the page at `index`, else to its end, the
/// pages under each node of `counted` noted. A `Count` other than the pages under its node's
/// `Kids` records a deviation; a node within itself, or more kids reached than the document has
/// objects, is malformed, as to [`crate::part::Leaves`]; deeper than the depth limit is
/// [`ErrorCode::LimitExceeded`] (ISO 32000-2:2020, 7.7.3.2).
fn walk<'store>(
    objects: Objects<'store>,
    overlay: &Overlay,
    top: Frame<'store>,
    index: Option<u64>,
    counted: &mut [(ObjectId, Option<u64>)],
) -> Result<Walked, PdfError> {
    let mut left = objects.size().max(overlay.next());
    let depth = usize::try_from(objects.depth_limit()).unwrap_or(usize::MAX);
    let mut seen: u64 = 0;
    let mut stack = vec![top];
    while let Some(frame) = stack.last_mut() {
        let at = frame.id;
        let numbered = |error: PdfError| match at {
            Some(id) => error.in_object(id.number),
            None => error,
        };
        if let Some(id) = frame.kids.next(objects, overlay).map_err(numbered)? {
            left = left.checked_sub(1).ok_or_else(|| objects.malformed())?;
            let Some(child) =
                Frame::open(objects, overlay, id).map_err(|error| error.in_object(id.number))?
            else {
                if index == Some(seen) {
                    let position = frame.kids.index().saturating_sub(1);
                    let path = stack.iter().filter_map(|open| open.id).collect();
                    return Ok(Walked::Found(id, path, position));
                }
                seen = seen.saturating_add(1);
                frame.pages = frame.pages.saturating_add(1);
                continue;
            };
            if stack.len() >= depth {
                return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
            }
            if stack.iter().any(|open| open.id == Some(id)) {
                return Err(objects.malformed().in_object(id.number));
            }
            stack.push(child);
            continue;
        }
        let (id, pages) = (frame.id, frame.pages);
        if frame.declared.and_then(|count| u64::try_from(count).ok()) != Some(pages) {
            objects.deviation("7.7.3.2", WRONG, id.map(|found| found.number), None)?;
        }
        if let Some(slot) = counted
            .iter_mut()
            .find(|slot| id == Some(slot.0) && slot.1.is_none())
        {
            slot.1 = Some(pages);
        }
        drop(stack.pop());
        let Some(parent) = stack.last_mut() else {
            return Ok(Walked::Past(pages));
        };
        parent.pages = parent.pages.saturating_add(pages);
    }
    Err(objects.malformed())
}
