//! Page counts as the page tree's `Kids` give them, each node's `Count` checked against them
//! (ISO 32000-2:2020, 7.7.3.2).

use alloc::vec;

use super::Kids;
use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay};
use crate::store::Objects;
use crate::syntax::{At, Value};
use crate::{ErrorCode, PdfError};

/// A node being counted: its id, none for a root written in the catalog, its kids from the next,
/// its `Count`, and the pages and kids reached under the kids read.
struct Frame<'store> {
    /// Its `Count`, where an integer.
    declared: Option<i64>,
    /// Its id.
    id: Option<ObjectId>,
    /// Its kids.
    kids: Kids<'store>,
    /// Pages under the kids read.
    pages: u64,
    /// Kids reached under the kids read, these included.
    visits: u64,
}

/// A kid: a page, a node counted before, by its pages and kids reached, or a node to count.
enum Kid<'store> {
    /// A node counted before.
    Counted((u64, u64)),
    /// A node to count.
    Node(Frame<'store>),
    /// A page.
    Page,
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
            visits: 0,
        }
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

    /// Adds a kid under which `pages` pages and `visits` more kids are reached; more kids reached
    /// than `most` is malformed, as it would be to [`crate::part::Leaves`].
    fn take(
        &mut self,
        objects: Objects<'_>,
        (pages, visits): (u64, u64),
        most: u64,
    ) -> Result<(), PdfError> {
        self.pages = self.pages.saturating_add(pages);
        self.visits = self.visits.saturating_add(visits).saturating_add(1);
        if self.visits > most {
            return Err(objects.malformed());
        }
        Ok(())
    }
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

/// The kid `id` read through `overlay`, of which only `Kids` and `Count` are read; one not a
/// dictionary is malformed.
fn kid<'store>(
    objects: Objects<'store>,
    overlay: &Overlay,
    id: ObjectId,
) -> Result<Kid<'store>, PdfError> {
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
            return Ok(Kid::Page);
        }
        if let Some(found) = counted(objects, overlay, Some(id)) {
            return Ok(Kid::Counted(found));
        }
        return Frame::held(objects, overlay, Some(id), &node).map(Kid::Node);
    }
    let node = objects.dictionary(Some(Value::Reference(id)))?;
    if objects.get(node, b"Kids")?.is_none() {
        return Ok(Kid::Page);
    }
    if let Some(found) = counted(objects, overlay, Some(id)) {
        return Ok(Kid::Counted(found));
    }
    Frame::stored(objects, overlay, Some(id), node).map(Kid::Node)
}

/// Counts node `id`, whose `Kids` ran out before a lookup's index, from its kids; one counted
/// already is malformed, as its kids give its count (ISO 32000-2:2020, 7.7.3.2).
pub(crate) fn recount(
    objects: Objects<'_>,
    overlay: &Overlay,
    id: ObjectId,
) -> Result<(), PdfError> {
    if counted(objects, overlay, Some(id)).is_some() {
        return Err(objects.malformed().in_object(id.number));
    }
    under(objects, overlay, id).map(drop)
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

/// What [`tally`] kept for node `id`, none for the root written in the catalog, while the overlay
/// and store are as they were.
fn counted(objects: Objects<'_>, overlay: &Overlay, id: Option<ObjectId>) -> Option<(u64, u64)> {
    overlay.counted(objects.rebuilt(), key(id))
}

/// The key of node `id` among those counted; object 0 is never in use (ISO 32000-2:2020, 7.5.4).
fn key(id: Option<ObjectId>) -> (u32, u16) {
    id.map_or((0, 0), |found| (found.number, found.generation))
}

/// The pages of the page tree through `overlay`, as its `Kids` give them (ISO 32000-2:2020,
/// 7.7.3.2).
pub(crate) fn pages(objects: Objects<'_>, overlay: &Overlay) -> Result<u64, PdfError> {
    if let Some(found) = counted(objects, overlay, None) {
        return Ok(found.0);
    }
    let top = if overlay.is_changed() {
        match overlay.catalog(objects)?.1.take(b"Pages") {
            Some(Object::Reference(id)) => return root(objects, overlay, id),
            Some(node @ Object::Dictionary(_)) => Frame::held(objects, overlay, None, &node)?,
            Some(_) | None => return Err(objects.malformed()),
        }
    } else {
        // Read in place: a catalog or root node can be too large to hold.
        let catalog = objects.dictionary(objects.get(objects.trailer()?, b"Root")?)?;
        match objects.get(catalog, b"Pages")? {
            Some(Value::Reference(id)) => return root(objects, overlay, id),
            Some(Value::Dictionary(node)) => Frame::stored(objects, overlay, None, node)?,
            Some(_) | None => return Err(objects.malformed()),
        }
    };
    tally(objects, overlay, top).map(|found| found.0)
}

/// The pages under the root `id`; a page there is malformed.
fn root(objects: Objects<'_>, overlay: &Overlay, id: ObjectId) -> Result<u64, PdfError> {
    match kid(objects, overlay, id).map_err(|error| error.in_object(id.number))? {
        Kid::Counted(found) => Ok(found.0),
        Kid::Node(frame) => tally(objects, overlay, frame).map(|found| found.0),
        Kid::Page => Err(objects.malformed().in_object(id.number)),
    }
}

/// Whether the kid `id` of a page tree node is a node, read through `overlay`, and the pages
/// under it: 1 for a page (ISO 32000-2:2020, 7.7.3.2).
fn under(objects: Objects<'_>, overlay: &Overlay, id: ObjectId) -> Result<(bool, u64), PdfError> {
    match kid(objects, overlay, id).map_err(|error| error.in_object(id.number))? {
        Kid::Counted(found) => Ok((true, found.0)),
        Kid::Node(frame) => tally(objects, overlay, frame).map(|found| (true, found.0)),
        Kid::Page => Ok((false, 1)),
    }
}

/// Whether the kid `id` of a page tree node is a node, read through `overlay`, and the pages a
/// lookup takes under it: 1 for a page; for a node, as counted from its kids where they were,
/// else its `Count` where not negative, else as counted now; only `Kids` and `Count` are read
/// (ISO 32000-2:2020, 7.7.3.2).
pub(crate) fn taken(
    objects: Objects<'_>,
    overlay: &Overlay,
    id: ObjectId,
) -> Result<(bool, u64), PdfError> {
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
    let Some(declared) = read().map_err(|error| error.in_object(id.number))? else {
        return Ok((false, 1));
    };
    if let Some(found) = counted(objects, overlay, Some(id)) {
        return Ok((true, found.0));
    }
    declared
        .and_then(|count| u64::try_from(count).ok())
        .map_or_else(|| under(objects, overlay, id), |found| Ok((true, found)))
}

/// The pages under the node `top` and the kids reached, kept for [`counted`] for `top` and each
/// node whose `Count` is other than its pages, which records a deviation; a node within itself,
/// or more kids reached than the document has objects, is malformed; deeper than the depth limit is
/// [`ErrorCode::LimitExceeded`] (ISO 32000-2:2020, 7.7.3.2).
fn tally<'store>(
    objects: Objects<'store>,
    overlay: &Overlay,
    top: Frame<'store>,
) -> Result<(u64, u64), PdfError> {
    let begun = (overlay.changes(), objects.rebuilt());
    let most = u64::from(overlay.next().max(objects.size()));
    let depth = usize::try_from(objects.depth_limit()).unwrap_or(usize::MAX);
    let mut stack = vec![top];
    while let Some(frame) = stack.last_mut() {
        let at = frame.id;
        let numbered = |error: PdfError| match at {
            Some(id) => error.in_object(id.number),
            None => error,
        };
        if let Some(id) = frame.kids.next(objects, overlay).map_err(numbered)? {
            let found = match kid(objects, overlay, id)
                .map_err(|error| error.in_object(id.number))?
            {
                Kid::Counted(found) => found,
                Kid::Page => (1, 0),
                Kid::Node(child) => {
                    if stack.len() >= depth {
                        return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
                    }
                    if stack.iter().any(|open| open.id == Some(id)) {
                        return Err(objects.malformed().in_object(id.number));
                    }
                    stack.push(child);
                    continue;
                }
            };
            frame.take(objects, found, most).map_err(numbered)?;
            continue;
        }
        let (slot, number) = (key(frame.id), frame.id.map(|id| id.number));
        let found = (frame.pages, frame.visits);
        let wrong = frame.declared.and_then(|count| u64::try_from(count).ok()) != Some(found.0);
        if wrong {
            // Lookups kept took the Count.
            objects.forget_descent();
            overlay.keep_descent(begun.0, begun.1, Vec::new());
            objects.deviation("7.7.3.2", "Count wrong or missing", number, None)?;
        }
        // Only these: another's Count gives its pages, and one per node would outgrow the budget.
        if wrong || stack.len() == 1 {
            overlay.keep_count(begun, slot, found);
        }
        drop(stack.pop());
        let Some(parent) = stack.last_mut() else {
            return Ok(found);
        };
        let above = parent.id;
        parent
            .take(objects, found, most)
            .map_err(|error| match above {
                Some(id) => error.in_object(id.number),
                None => error,
            })?;
    }
    Err(objects.malformed())
}
