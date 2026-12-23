//! Pages as the page tree's `Kids` give them, each node's `Count` checked against them
//! (ISO 32000-2:2020, 7.7.3.2).

use alloc::vec;

use super::Kids;
use crate::limits::Charge;
use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay};
use crate::store::Objects;
use crate::syntax::{At, Value};
use crate::{ErrorCode, PdfError};

/// The deviation the catalog's `Pages` naming a page records.
const PAGE: &str = "Pages names a page";

/// The deviation a kid skipped records.
const SKIPPED: &str = "Kid missing, free or no dictionary";

/// The deviation a wrong `Count` records.
pub(crate) const WRONG: &str = "Count wrong or missing";

/// Where a walk stopped: after the page at `index`, `page`, with the kids it may still reach and
/// the nodes open, the root's first.
#[derive(Clone, Debug)]
pub(crate) struct Cursor {
    /// The page's index.
    index: u64,
    /// The kids it may still reach.
    left: u32,
    /// The nodes open.
    marks: Vec<Mark>,
    /// The page.
    page: ObjectId,
}

impl Cursor {
    /// The page.
    pub(crate) const fn page(&self) -> ObjectId {
        self.page
    }

    /// The nodes from the root to the page, by id, the root's only where indirect.
    pub(crate) fn path(&self) -> Vec<ObjectId> {
        self.marks.iter().filter_map(|mark| mark.id).collect()
    }

    /// The page's index in its node's `Kids`.
    pub(crate) fn position(&self) -> usize {
        self.marks.last().map_or(0, |mark| match mark.kids {
            Resume::Direct(at) | Resume::Held(_, at) | Resume::Stored(_, at) => {
                at.saturating_sub(1)
            }
        })
    }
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
    /// Whether a kid was skipped under the kids read.
    skipped: bool,
}

impl<'store> Frame<'store> {
    /// The node `node`, which the overlay holds or which is written in the catalog.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for `Kids` not an array or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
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

    /// Where it is.
    fn mark(&self) -> Mark {
        let kids = match self.kids {
            Kids::Direct(_, at) => Resume::Direct(at),
            Kids::Held(id, at) => Resume::Held(id, at),
            Kids::Stored(node, array, ref reader, at) => {
                Resume::Stored(Box::new((node, array, reader.position())), at)
            }
        };
        Mark {
            declared: self.declared,
            id: self.id,
            kids,
            pages: self.pages,
            skipped: self.skipped,
        }
    }

    /// A node of `kids` and `declared`, nothing read under it.
    const fn new(id: Option<ObjectId>, kids: Kids<'store>, declared: Option<i64>) -> Self {
        Self {
            declared,
            id,
            kids,
            pages: 0,
            skipped: false,
        }
    }

    /// The kid `id` read through `overlay`, of which only `Kids` and `Count` are read; none for a
    /// page; one not a dictionary is malformed.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a kid not a dictionary, `Kids` not an array or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    fn open(
        objects: Objects<'store>,
        overlay: &Overlay,
        id: ObjectId,
    ) -> Result<Option<Self>, PdfError> {
        let found = read(objects, overlay, id, &[b"Kids", b"Count"])?;
        Self::opened(objects, overlay, id, found)
    }

    /// The node `id`, `found` as [`read`] read it; none for a page.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for `Kids` not an array or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    fn opened(
        objects: Objects<'store>,
        overlay: &Overlay,
        id: ObjectId,
        (node, branch): (Read, bool),
    ) -> Result<Option<Self>, PdfError> {
        if !branch {
            return Ok(None);
        }
        match node {
            Read::Held(held) => Self::held(objects, overlay, Some(id), &held),
            Read::Stored(at) => Self::stored(objects, overlay, Some(id), at),
        }
        .map(Some)
    }

    /// The node `mark` left, through `overlay`, which has not changed since. One the overlay holds
    /// gives its kids one at a time, as copying them for every lookup would cost as many as it
    /// holds; through a view, which would read the whole node for each, they are copied.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object or page tree, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    fn resume(objects: Objects<'store>, overlay: &Overlay, mark: &Mark) -> Result<Self, PdfError> {
        let kids = match mark.kids {
            Resume::Held(id, at) => Kids::Held(id, at),
            Resume::Stored(ref stored, at) => {
                let (node, array, place) = **stored;
                Kids::Stored(
                    node,
                    array,
                    Box::new(objects.reader(At::new(place, array.packed()))?),
                    at,
                )
            }
            Resume::Direct(at) => match mark.id {
                Some(id) if !overlay.viewed() && overlay.holds(id.number) => Kids::Held(id, at),
                found => {
                    let copied = match found {
                        Some(id) => Self::open(objects, overlay, id)?,
                        None => Some(Self::root(objects, overlay)?),
                    };
                    match copied.map(|frame| frame.kids) {
                        Some(Kids::Direct(items, _)) => Kids::Direct(items, at),
                        Some(Kids::Held(..) | Kids::Stored(..)) | None => {
                            return Err(objects.malformed());
                        }
                    }
                }
            },
        };
        Ok(Self {
            declared: mark.declared,
            id: mark.id,
            kids,
            pages: mark.pages,
            skipped: mark.skipped,
        })
    }

    /// The root of the page tree through `overlay`, as [`top`] finds it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for no trailer nor catalog found, a catalog or root not a dictionary, a root without `Kids` or a damaged object, or as [`top`], [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    fn root(objects: Objects<'store>, overlay: &Overlay) -> Result<Self, PdfError> {
        let named = if overlay.is_changed() {
            match overlay.catalog(objects)?.1.take(b"Pages") {
                Some(Object::Reference(id)) => id,
                Some(node @ Object::Dictionary(_)) => {
                    return Self::held(objects, overlay, None, &node);
                }
                Some(_) | None => return Err(objects.malformed()),
            }
        } else {
            // Read in place: a catalog or root node can be too large to hold.
            let catalog = objects.dictionary(objects.root()?)?;
            match objects.get(catalog, b"Pages")? {
                Some(Value::Reference(id)) => id,
                Some(Value::Dictionary(node)) => {
                    return Self::stored(objects, overlay, None, node);
                }
                Some(_) | None => return Err(objects.malformed()),
            }
        };
        let id = top(objects, overlay, named)?;
        Self::open(objects, overlay, id)
            .and_then(|found| found.ok_or_else(|| objects.malformed()))
            .map_err(|error| error.in_object(id.number))
    }

    /// The node at `node`, read in place.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for `Kids` missing or not an array or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory.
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

/// A node a walk left open: [`Frame`] but where its next kid is.
#[derive(Clone, Debug)]
struct Mark {
    /// Its `Count`, where an integer.
    declared: Option<i64>,
    /// Its id.
    id: Option<ObjectId>,
    /// Where its next kid is.
    kids: Resume,
    /// Pages under the kids read.
    pages: u64,
    /// Whether a kid was skipped under the kids read.
    skipped: bool,
}

/// A page tree node or page as [`read`] reads it.
pub(crate) enum Read {
    /// The overlay's, of the entries asked for.
    Held(Object),
    /// The source's, read in place.
    Stored(At),
}

/// Where a node's next kid is.
///
/// The index, of a root written in the catalog or of a node the overlay holds, or for a node read
/// in place, the node, its `Kids` array, the place and index; boxed, as the others are small.
#[derive(Clone, Debug)]
enum Resume {
    /// Of the root written in the catalog.
    Direct(usize),
    /// Of a node the overlay holds.
    Held(ObjectId, usize),
    /// Of a node read in place.
    Stored(Box<(At, At, u64)>, usize),
}

/// A walk under way: the kids it may still reach, the pages before the next and the nodes open.
struct Walk<'store> {
    /// The kids it may still reach: more than the document has objects is malformed.
    left: u32,
    /// The pages before the next.
    seen: u64,
    /// The nodes open.
    stack: Vec<Frame<'store>>,
    /// For a walk of the whole tree, the changes when it began, while every `Count` it closed was
    /// right.
    whole: Option<u64>,
}

impl<'store> Walk<'store> {
    /// A walk of the tree under `top`.
    fn new(objects: Objects<'store>, overlay: &Overlay, top: Frame<'store>) -> Self {
        Self {
            left: objects.size().max(overlay.next()),
            seen: 0,
            stack: vec![top],
            whole: None,
        }
    }

    /// The walk `cursor` left, through `overlay`, which has not changed since.
    ///
    /// # Errors
    ///
    /// As [`Frame::resume`]: [`ErrorCode::Malformed`] for a damaged object or page tree, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    fn resumed(
        objects: Objects<'store>,
        overlay: &Overlay,
        cursor: &Cursor,
    ) -> Result<Self, PdfError> {
        Ok(Self {
            left: cursor.left,
            seen: cursor.index.saturating_add(1),
            stack: cursor
                .marks
                .iter()
                .map(|mark| Frame::resume(objects, overlay, mark))
                .collect::<Result<_, _>>()?,
            whole: None,
        })
    }

    /// A walk of the whole tree through `overlay`.
    ///
    /// # Errors
    ///
    /// As [`Frame::root`]: [`ErrorCode::Malformed`] for no trailer nor catalog found, a catalog or root not a dictionary, a root without `Kids` or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    fn root(objects: Objects<'store>, overlay: &Overlay) -> Result<Self, PdfError> {
        let changes = overlay.changes();
        Ok(Self {
            whole: Some(changes),
            ..Self::new(objects, overlay, Frame::root(objects, overlay)?)
        })
    }
}

/// Where a walk ended: at the page sought, or past the last page, with the pages.
pub(crate) enum Walked {
    /// Where it stopped.
    Found(Cursor),
    /// The pages.
    Past(u64),
}

/// [`pages`], counted by a walk.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn count(objects: Objects<'_>, overlay: &Overlay) -> Result<u64, PdfError> {
    let key = (overlay.changes(), objects.rebuilt());
    match walk(
        objects,
        overlay,
        Walk::root(objects, overlay)?,
        (None, &mut []),
        None,
    )? {
        Walked::Past(found) => {
            overlay.keep_count(key, found);
            Ok(found)
        }
        Walked::Found(_) => Err(objects.malformed()),
    }
}

/// The page at `index` through `overlay` as the page tree's `Kids` give it, none past the last
/// (ISO 32000-2:2020, 7.7.3.2).
///
/// The pages counted, which records a wrong `Count`, then walked from where the last walk to a
/// page stopped, if before it.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn find(
    objects: Objects<'_>,
    overlay: &Overlay,
    index: u64,
) -> Result<Option<ObjectId>, PdfError> {
    if index >= pages(objects, overlay)? {
        return Ok(None);
    }
    Ok(match walked(objects, overlay, index)? {
        Walked::Found(cursor) => Some(cursor.page()),
        Walked::Past(_) => None,
    })
}

/// The `Count` of `node`, which the overlay holds or which is written in the catalog, where an
/// integer.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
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

/// The index of the page `page` through `overlay` (ISO 32000-2:2020, 7.7.3.2).
///
/// The pages each kid's `Count` puts before it in the nodes up from it by `Parent` to the root;
/// none where that way breaks or loops or a walk found a `Count` wrong.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
#[cfg(feature = "rendering")]
pub(crate) fn index(
    objects: Objects<'_>,
    overlay: &Overlay,
    page: ObjectId,
) -> Result<Option<u64>, PdfError> {
    if wrong(objects, overlay)?.is_some() {
        return Ok(None);
    }
    let named = if overlay.is_changed() {
        let Some(Object::Reference(id)) = overlay.catalog(objects)?.1.take(b"Pages") else {
            return Ok(None);
        };
        id
    } else {
        // Read in place: a catalog can be too large to hold.
        let catalog = objects.dictionary(objects.root()?)?;
        let Some(Value::Reference(id)) = objects.get(catalog, b"Pages")? else {
            return Ok(None);
        };
        id
    };
    let root = top(objects, overlay, named)?;
    let mut node = page;
    let mut before = 0_u64;
    // Ends a `Parent` loop.
    let mut left = objects.depth_limit();
    while node != root {
        let Some(less) = left.checked_sub(1) else {
            return Ok(None);
        };
        left = less;
        let Ok((Some(Object::Reference(parent)), _)) =
            super::display::node_entries(objects, overlay, node, b"Parent")?
        else {
            return Ok(None);
        };
        let mut kids = Kids::open(objects, overlay, parent, None)?;
        loop {
            let Some(kid) = kids.next(objects, overlay)? else {
                return Ok(None);
            };
            if kid == node {
                break;
            }
            let Some((_, pages)) = taken(objects, overlay, kid)? else {
                return Ok(None);
            };
            before = before.saturating_add(pages);
        }
        node = parent;
    }
    Ok(Some(before))
}

/// Kid `id` of a page tree node as [`read`] reads it; none where it is missing, free or no
/// dictionary, which records a deviation and that lookups walk: it is skipped
/// (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] under strict for a kid skipped, else for a part's page it cannot make, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn kid(
    objects: Objects<'_>,
    overlay: &Overlay,
    id: ObjectId,
    keys: &[&[u8]],
) -> Result<Option<(Read, bool)>, PdfError> {
    match read(objects, overlay, id, keys) {
        // Not a part's, which has only pages its source read, and fails as making one fails.
        Err(error) if error.code() == ErrorCode::Malformed && !overlay.viewed() => {
            overlay.keep_wrong((overlay.changes(), objects.rebuilt()), (id.number, SKIPPED));
            objects.deviation("7.7.3.2", SKIPPED, Some(id.number), None)?;
            Ok(None)
        }
        found => found.map(Some),
    }
}

/// The pages of the page tree through `overlay`, as its `Kids` give them; kept while the overlay
/// and store are as they were (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// As [`count`]: [`ErrorCode::Malformed`] for a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn pages(objects: Objects<'_>, overlay: &Overlay) -> Result<u64, PdfError> {
    overlay
        .counted(objects.rebuilt())
        .map_or_else(|| count(objects, overlay), Ok)
}

/// The pages under each of the nodes `path` through `overlay`, from one walk of the page tree,
/// whose pages are kept as [`pages`] keeps them (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a node of `path` the walk does not meet, a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn path_pages(
    objects: Objects<'_>,
    overlay: &Overlay,
    path: &[ObjectId],
) -> Result<Vec<u64>, PdfError> {
    let mut found: Vec<(ObjectId, Option<u64>)> = path.iter().map(|&id| (id, None)).collect();
    let key = (overlay.changes(), objects.rebuilt());
    match walk(
        objects,
        overlay,
        Walk::root(objects, overlay)?,
        (None, &mut found),
        None,
    )? {
        Walked::Past(pages) => overlay.keep_count(key, pages),
        Walked::Found(_) => return Err(objects.malformed()),
    }
    found
        .into_iter()
        .map(|(_, pages)| pages.ok_or_else(|| objects.malformed()))
        .collect()
}

/// The nodes from `top`, the root, to the one whose `Kids` hold the page at `index` through
/// `overlay`, and its index there (ISO 32000-2:2020, 7.7.3.2).
///
/// Found by each kid's `Count`, as a walk found every `Count` right; none past the last page.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a `Count` not a whole number, a node its own ancestor or a damaged object or page tree, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn placed(
    objects: Objects<'_>,
    overlay: &Overlay,
    top: ObjectId,
    index: u64,
) -> Result<Option<(Vec<ObjectId>, usize)>, PdfError> {
    let depth = usize::try_from(objects.depth_limit()).unwrap_or(usize::MAX);
    let limit = overlay.walk_limit(objects)?;
    let mut path = vec![top];
    let mut left = index;
    while let Some(&node) = path.last() {
        if path.len() > depth {
            return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
        }
        let numbered = |error: PdfError| error.in_object(node.number);
        let mut kids = Kids::open(objects, overlay, node, None).map_err(numbered)?;
        loop {
            let at = kids.index();
            let Some(kid) = kids.next(objects, overlay).map_err(numbered)? else {
                return Ok(None);
            };
            objects.within_walk(limit)?;
            let (branch, pages) =
                taken(objects, overlay, kid)?.ok_or_else(|| numbered(objects.malformed()))?;
            if left < pages {
                if !branch {
                    return Ok(Some((path, at)));
                }
                if path.contains(&kid) {
                    return Err(objects.malformed().in_object(kid.number));
                }
                path.push(kid);
                break;
            }
            left = left.saturating_sub(pages);
        }
    }
    Ok(None)
}

/// Object `id` through `overlay`, of its entries `keys`, `Kids` among them, where the overlay holds
/// it, else read in place, and whether it has `Kids`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for no dictionary or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn read(
    objects: Objects<'_>,
    overlay: &Overlay,
    id: ObjectId,
    keys: &[&[u8]],
) -> Result<(Read, bool), PdfError> {
    if overlay.holds(id.number) {
        return match overlay.get_entries(objects, id.number, keys)? {
            Some((generation, node))
                if generation == id.generation && matches!(node, Object::Dictionary(_)) =>
            {
                let branch = node.get(b"Kids").is_some();
                Ok((Read::Held(node), branch))
            }
            Some(_) | None => Err(objects.malformed()),
        };
    }
    let node = objects.dictionary(Some(Value::Reference(id)))?;
    let branch = objects.get(node, b"Kids")?.is_some();
    Ok((Read::Stored(node), branch))
}

/// The page tree nodes through `overlay` with a kid skipped under them, and the pages under each
/// (ISO 32000-2:2020, 7.7.3.2).
///
/// By number, ascending, charged to `charge`: what a save writes, those kids left out. None under
/// strict, which skips none, for a part, whose kids are pages its source read, after a count that
/// found the tree right, or for a tree a walk rejects, which a save copies as it is.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] where they do not fit; as [`count`] but for a tree it rejects.
pub(crate) fn skipped(
    objects: Objects<'_>,
    overlay: &Overlay,
    charge: &mut Charge<'_>,
) -> Result<Vec<(u32, u64)>, PdfError> {
    let mut found = Vec::new();
    let rebuilt = objects.rebuilt();
    if objects.strict()
        || overlay.viewed()
        || (overlay.counted(rebuilt).is_some() && overlay.wrong(rebuilt).is_none())
    {
        return Ok(found);
    }
    let walked = Walk::root(objects, overlay).and_then(|start| {
        walk(
            objects,
            overlay,
            start,
            (None, &mut []),
            Some((&mut found, charge)),
        )
    });
    match walked {
        Ok(_) => found.sort_unstable(),
        Err(error)
            if matches!(
                error.code(),
                ErrorCode::Malformed | ErrorCode::LimitExceeded | ErrorCode::Unsupported
            ) =>
        {
            found.clear();
        }
        Err(error) => return Err(error),
    }
    Ok(found)
}

/// The `Count` of the node at `node`, read in place, where an integer.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory.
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
/// lookup takes under it (ISO 32000-2:2020, 7.7.3.2).
///
/// 1 for a page, a node's `Count`; none where that is not a whole number; a kid skipped, as
/// [`kid`] skips it, a node of none. Only `Kids` and `Count` are read.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] under strict for a kid skipped, else for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn taken(
    objects: Objects<'_>,
    overlay: &Overlay,
    id: ObjectId,
) -> Result<Option<(bool, u64)>, PdfError> {
    let numbered = |error: PdfError| error.in_object(id.number);
    let Some((node, branch)) = kid(objects, overlay, id, &[b"Kids", b"Count"]).map_err(numbered)?
    else {
        return Ok(Some((true, 0)));
    };
    if !branch {
        return Ok(Some((false, 1)));
    }
    let declared = match node {
        Read::Held(held) => held_count(objects, overlay, &held),
        Read::Stored(at) => stored_count(objects, overlay, at),
    }
    .map_err(numbered)?;
    Ok(declared
        .and_then(|count| u64::try_from(count).ok())
        .map(|count| (true, count)))
}

/// The page tree root the catalog's `Pages`, `named`, gives through `overlay`: where that is a
/// page, the node its `Parent` entries lead up to, which records a deviation
/// (ISO 32000-2:2020, 7.7.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] where it names a page under strict or one whose `Parent` entries loop or end at it, or for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn top(
    objects: Objects<'_>,
    overlay: &Overlay,
    named: ObjectId,
) -> Result<ObjectId, PdfError> {
    // A node the overlay holds is asked past its last kid, so that its `Kids` are not copied.
    let page = (!overlay.holds(named.number) || overlay.kid(objects, named, usize::MAX).is_err())
        && matches!(read(objects, overlay, named, &[b"Kids"]), Ok((_, false)));
    if !page {
        return Ok(named);
    }
    objects.deviation("7.7.2", PAGE, Some(named.number), None)?;
    let mut node = named;
    for _ in 0..objects.depth_limit() {
        match super::display::node_entries(objects, overlay, node, b"Parent")? {
            Ok((Some(Object::Reference(up)), _)) => node = up,
            Ok((None | Some(Object::Null), _)) if node != named => return Ok(node),
            Ok(_) | Err(_) => break,
        }
    }
    Err(objects.malformed().in_object(named.number))
}

/// The pages under node `id` through `overlay`: its `Count` where a whole number, else as its
/// `Kids` give them (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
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
    match walk(
        objects,
        overlay,
        Walk::new(objects, overlay, node),
        (None, &mut []),
        None,
    )? {
        Walked::Past(found) => Ok(found),
        Walked::Found(_) => Err(objects.malformed()),
    }
}

/// The page tree walked in `Kids` order from where `walk` is to the page at `index`, else to its
/// end, the pages under each node of `counted` noted, and in `fixes` those of each node with a kid
/// skipped under it.
///
/// A kid [`kid`] skips takes no index and leaves the `Count`s above it unchecked. Another `Count`
/// other than the pages under its node's `Kids` records a deviation, and the overlay keeps that it
/// found one until a walk of the whole tree finds every `Count` right; a node within
/// itself, or more kids not skipped than the document has objects, is malformed, as to
/// [`crate::part::Leaves`]; deeper than the depth limit is [`ErrorCode::LimitExceeded`]
/// (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a node within itself, more kids than objects, a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn walk<'store>(
    objects: Objects<'store>,
    overlay: &Overlay,
    mut walk: Walk<'store>,
    (index, counted): (Option<u64>, &mut [(ObjectId, Option<u64>)]),
    mut fixes: Option<(&mut Vec<(u32, u64)>, &mut Charge<'_>)>,
) -> Result<Walked, PdfError> {
    let rebuilt = objects.rebuilt();
    let begun = walk.whole.unwrap_or_else(|| overlay.changes());
    let depth = usize::try_from(objects.depth_limit()).unwrap_or(usize::MAX);
    let limit = overlay.walk_limit(objects)?;
    while let Some(frame) = walk.stack.last_mut() {
        let at = frame.id;
        let numbered = |error: PdfError| match at {
            Some(id) => error.in_object(id.number),
            None => error,
        };
        if let Some(id) = frame.kids.next(objects, overlay).map_err(numbered)? {
            objects.within_walk(limit)?;
            let in_kid = |error: PdfError| error.in_object(id.number);
            let Some(found) = kid(objects, overlay, id, &[b"Kids", b"Count"]).map_err(in_kid)?
            else {
                frame.skipped = true;
                walk.whole = None;
                continue;
            };
            walk.left = walk
                .left
                .checked_sub(1)
                .ok_or_else(|| objects.malformed())?;
            let Some(child) = Frame::opened(objects, overlay, id, found).map_err(in_kid)? else {
                frame.pages = frame.pages.saturating_add(1);
                if index == Some(walk.seen) {
                    return Ok(Walked::Found(Cursor {
                        index: walk.seen,
                        left: walk.left,
                        marks: walk.stack.iter().map(Frame::mark).collect(),
                        page: id,
                    }));
                }
                walk.seen = walk.seen.saturating_add(1);
                continue;
            };
            if walk.stack.len() >= depth {
                return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
            }
            if walk.stack.iter().any(|open| open.id == Some(id)) {
                return Err(objects.malformed().in_object(id.number));
            }
            walk.stack.push(child);
            continue;
        }
        let (id, pages, skipped) = (frame.id, frame.pages, frame.skipped);
        // A kid skipped leaves the pages it held unknown.
        if !skipped && frame.declared.and_then(|count| u64::try_from(count).ok()) != Some(pages) {
            let number = id.map(|found| found.number);
            walk.whole = None;
            overlay.keep_wrong((begun, rebuilt), (number.unwrap_or_default(), WRONG));
            objects.deviation("7.7.3.2", WRONG, number, None)?;
        }
        if let (true, Some(node), Some(&mut (ref mut found, ref mut charge))) =
            (skipped, id, fixes.as_mut())
        {
            charge.reserve(found, 1, objects.operation())?;
            found.push((node.number, pages));
        }
        if let Some(slot) = counted
            .iter_mut()
            .find(|slot| id == Some(slot.0) && slot.1.is_none())
        {
            slot.1 = Some(pages);
        }
        drop(walk.stack.pop());
        let Some(parent) = walk.stack.last_mut() else {
            if let Some(changes) = walk.whole {
                overlay.keep_right((changes, rebuilt));
            }
            return Ok(Walked::Past(pages));
        };
        parent.pages = parent.pages.saturating_add(pages);
        parent.skipped |= skipped;
    }
    Err(objects.malformed())
}

/// The page at `index` through `overlay`, else the pages (ISO 32000-2:2020, 7.7.3.2).
///
/// Found by walking the page tree in `Kids` order from where the last walk to a page stopped, if
/// before it, else from the root.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn walked(
    objects: Objects<'_>,
    overlay: &Overlay,
    index: u64,
) -> Result<Walked, PdfError> {
    let key = (overlay.changes(), objects.rebuilt());
    let start = match overlay.cursor(key) {
        Some(cursor) if cursor.index == index => return Ok(Walked::Found(cursor)),
        Some(cursor) if cursor.index < index => Walk::resumed(objects, overlay, &cursor)?,
        Some(_) | None => Walk::root(objects, overlay)?,
    };
    let found = walk(objects, overlay, start, (Some(index), &mut []), None)?;
    if let Walked::Found(ref cursor) = found {
        overlay.keep_cursor(key, cursor.clone());
    }
    Ok(found)
}

/// The node a walk found a wrong `Count` at, by number, 0 for a root written in the catalog, or the
/// kid it skipped, and the deviation's message; none where none (ISO 32000-2:2020, 7.7.3.2).
///
/// As one found since the last change, else as a walk of the whole tree now finds.
///
/// # Errors
///
/// As [`count`], where a walk is due: [`ErrorCode::Malformed`] for a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn wrong(
    objects: Objects<'_>,
    overlay: &Overlay,
) -> Result<Option<(u32, &'static str)>, PdfError> {
    let rebuilt = objects.rebuilt();
    match overlay.wrong(rebuilt) {
        Some((changes, _)) if changes != overlay.changes() => {
            let _: u64 = count(objects, overlay)?;
            Ok(overlay.wrong(rebuilt).map(|found| found.1))
        }
        found => Ok(found.map(|kept| kept.1)),
    }
}
