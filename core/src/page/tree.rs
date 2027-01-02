//! Pages as the page tree's `Kids` give them, each node's `Count` checked against them
//! (ISO 32000-2:2020, 7.7.3.2).

#[cfg(feature = "rendering")]
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
#[cfg(feature = "rendering")]
use alloc::sync::Weak;
use alloc::vec;
#[cfg(feature = "rendering")]
use core::mem::take;
#[cfg(feature = "rendering")]
use std::sync::{Mutex, PoisonError};

#[cfg(feature = "rendering")]
use super::Node;
use super::{KEPT_NODE, Kids, Ladders};
use crate::limits::Charge;
#[cfg(feature = "rendering")]
use crate::limits::{Spare, mapped};
use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay};
#[cfg(feature = "rendering")]
use crate::store::{Meter, Spared, Warmth};
use crate::store::{Objects, Store};
use crate::syntax::{At, Value};
use crate::{ErrorCode, PdfError};

/// The deviation the catalog's `Pages` naming a page records.
const PAGE: &str = "Pages names a page";

/// The deviation a kid skipped records.
const SKIPPED: &str = "Kid missing, free or no dictionary";

/// The deviation a wrong `Count` records.
pub(crate) const WRONG: &str = "Count wrong or missing";

/// What the kids read of a node are kept by.
#[cfg(feature = "rendering")]
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum By {
    /// Their array, read in place.
    Array(At),
    /// The node.
    Node(Id),
}

#[cfg(feature = "rendering")]
impl By {
    /// That of the kids of `node`, of id `id`, where no other node's stand in the way.
    const fn new(node: Node, id: ObjectId) -> Self {
        match node {
            Node::Held(_) => Self::Node(key(id)),
            Node::Stored(_, array) => Self::Array(array),
        }
    }
}

/// A page index lookup under way. It leaves out the reads `scans` keep and reckons their work, as
/// though it read all again.
#[cfg(feature = "rendering")]
struct Climb<'store, 'kept> {
    /// The last read of the source.
    last: Option<Step>,
    /// The objects.
    objects: Objects<'store>,
    /// Whether `last` was left out.
    out: bool,
    /// The overlay.
    overlay: &'kept Overlay,
    /// What lookups keep.
    scans: &'kept Scans,
    /// [`Objects::warmth`] after `last`.
    warm: Warmth,
}

#[cfg(feature = "rendering")]
impl<'store> Climb<'store, '_> {
    /// The pages before kid `sought` of node `parent`, by each kid's `Count`; none where it has no
    /// such kid or a `Count` before it is no whole number.
    ///
    /// # Errors
    ///
    /// As [`index`].
    fn before(&mut self, parent: ObjectId, sought: ObjectId) -> Result<Option<u64>, PdfError> {
        let (objects, overlay) = (self.objects, self.overlay);
        let known = self.with(|kept| kept.nodes.get(&key(parent)).copied());
        let left = known.and_then(|read| {
            let cost = read.cost(self.warm, parent)?;
            let scan = self.scanned(&read, parent, sought)?;
            Some((read, cost, scan))
        });
        let (mut kids, opened, scanned) = if let Some((read, cost, scan)) = left {
            self.skip(Step::Kids(parent), read.left, cost);
            (None, read, Some(scan))
        } else {
            let mut kids = None;
            let Some((read, _)) = self.read(Step::Kids(parent), parent, known.as_ref(), || {
                let opened = Kids::open(objects, overlay, parent, (None, None))?;
                Ok(Some(kids.insert(opened).node()))
            })?
            else {
                return Ok(None);
            };
            self.with(|kept| keep((&mut kept.nodes, &mut kept.taken), parent, read));
            let scan = self.scanned(&read, parent, sought);
            (kids, read, scan)
        };
        let warm = self.warm;
        let (by, at) = if let Some((by, found, at, last)) = scanned {
            self.objects.reckon(at.cost);
            if at.recent.is_some() {
                self.out = true;
                self.warm.0 = at.recent;
            }
            if let Some((id, read)) = last {
                self.last = Some(Step::Under(id));
                self.warm.1 = read;
            }
            if found {
                return Ok(Some(at.before));
            }
            let place = (at.index, at.place, at.window);
            kids = Some(
                objects
                    .unreckoned(|| Kids::resume(objects, (opened.found, parent), kids, place))?,
            );
            (by, at)
        } else {
            let shared = By::new(opened.found, parent);
            // Another node's, whose first kid costs another work.
            let taken = self.with(|kept| kept.arrays.contains_key(&shared));
            let by = if taken { By::Node(key(parent)) } else { shared };
            (by, Reached::default())
        };
        kids.map_or(Ok(None), |from| self.scan((from, by, warm), at, sought))
    }

    /// The pages before `page` in the tree under `root`, as [`index`] counts them.
    ///
    /// # Errors
    ///
    /// As [`index`].
    fn climb(&mut self, page: ObjectId, root: ObjectId) -> Result<Option<u64>, PdfError> {
        let (mut node, mut before, mut mark) = (page, 0_u64, (page, 1_u32));
        for step in 0..self.objects.depth_limit() {
            if node == root {
                return Ok(Some(before));
            }
            let Some(parent) = self.parent(node, node == page)? else {
                return Ok(None);
            };
            let Some(pages) = self.before(parent, node)? else {
                return Ok(None);
            };
            before = before.saturating_add(pages);
            node = parent;
            // Ends a `Parent` loop once what else it meets changes nothing.
            if node == mark.0 && self.objects.past() {
                return Ok(None);
            }
            if step == mark.1 {
                mark = (node, step.saturating_mul(2));
            }
        }
        Ok((node == root).then_some(before))
    }

    /// Leaves what the next operation reads for less as reading all again would.
    ///
    /// # Errors
    ///
    /// As [`Self::restore`].
    fn end(&mut self) -> Result<(), PdfError> {
        self.restore(!self.objects.past()).map(drop)
    }

    /// The `Parent` of `node`, where a reference, not kept of the `page` sought.
    ///
    /// # Errors
    ///
    /// As [`index`].
    fn parent(&mut self, node: ObjectId, page: bool) -> Result<Option<ObjectId>, PdfError> {
        let (objects, overlay, rebuilt) = (self.objects, self.overlay, self.objects.rebuilt());
        let up = |entries: (Option<Object>, _)| match entries.0 {
            Some(Object::Reference(parent)) => Some(parent),
            Some(
                Object::Array(_)
                | Object::Boolean(_)
                | Object::Dictionary(_)
                | Object::Integer(_)
                | Object::Name(_)
                | Object::Null
                | Object::Real(_)
                | Object::Stream(..)
                | Object::String(_),
            )
            | None => None,
        };
        let large = || {
            (!overlay.holds(node.number) && !objects.past())
                .then(|| overlay.kept_node(rebuilt, node, b"Parent"))
                .flatten()
        };
        if let Some(entries) = large() {
            return Ok(up(entries));
        }
        let known = self.with(|kept| kept.parents.get(&key(node)).copied());
        if let Some(read) = known
            && let Some(cost) = read.cost(self.warm, node)
        {
            self.skip(Step::Parent(node), read.left, cost);
            let (parent, keeps) = read.found;
            if keeps && !objects.past() {
                let entry = || Some(Object::Reference(parent));
                overlay.keep_node(rebuilt, (node, b"Parent"), (entry(), entry()));
            }
            return Ok(Some(parent));
        }
        let read = self.read(Step::Parent(node), node, known.as_ref(), || {
            let found = super::display::node_entries(objects, overlay, node, b"Parent")?;
            Ok(found
                .ok()
                .and_then(up)
                .map(|parent| (parent, large().is_some())))
        })?;
        if let Some((found, _)) = read
            && !page
        {
            self.with(|kept| keep((&mut kept.parents, &mut kept.taken), node, found));
        }
        Ok(read.map(|found| found.0.found.0))
    }

    /// What `read`, which is `step`, of node `id`, gives, to be kept, and its work where it is, `known`
    /// what is kept of it; none where it gives none.
    ///
    /// # Errors
    ///
    /// As `read`.
    fn read<T>(
        &mut self,
        step: Step,
        id: ObjectId,
        known: Option<&Kept<T>>,
        read: impl FnOnce() -> Result<Option<T>, PdfError>,
    ) -> Result<Option<(Kept<T>, u64)>, PdfError> {
        let warm = self.warm;
        let expected = known.map_or_else(
            || usize::from(warm.0 == Some(id.number)),
            |kept| kept.state(warm, id),
        );
        // A kid may be no dictionary, and leave the one before.
        let warmed = expected != 0
            || matches!(step, Step::Under(_))
            || matches!(self.last, Some(Step::Kids(last) | Step::Under(last)) if last == id);
        let cooled = self.restore(warmed)?;
        let (before, raised) = (self.sound(), self.objects.raises());
        let (given, cost) = self.objects.reckoning(read);
        let found = given?;
        let left = if self.overlay.holds(id.number) {
            None
        } else {
            (self.last, self.warm) = (Some(step), self.objects.warmth());
            // A kid skipped leaves the dictionary before, whichever that is.
            (raised == self.objects.raises()).then_some(self.warm)
        };
        Ok(found.map(|value| {
            let mut kept = Kept {
                costs: [u32::MAX; 4],
                found: value,
                left,
            };
            let state = kept.state(warm, id);
            if before.is_some()
                && before == self.sound()
                && (!cooled || state == expected)
                && let Some(place) = kept.costs.get_mut(state)
            {
                *place = u32::try_from(cost).unwrap_or(u32::MAX);
            }
            (kept, cost)
        }))
    }

    /// Before a read after one left out, leaves what that one leaves: where `warm`, by making it,
    /// else nothing that costs less to read; whether the latter.
    ///
    /// # Errors
    ///
    /// As [`index`].
    fn restore(&mut self, warm: bool) -> Result<bool, PdfError> {
        if !take(&mut self.out) {
            return Ok(false);
        }
        let (objects, overlay) = (self.objects, self.overlay);
        if objects.warmth() == self.warm {
            return Ok(false);
        }
        let Some(last) = self.last.filter(|_| warm) else {
            objects.cool();
            return Ok(true);
        };
        objects.unreckoned(|| {
            if objects.warmth().1 != self.warm.1 {
                match last {
                    Step::Kids(id) => drop(Kids::open(objects, overlay, id, (None, None))?),
                    Step::Parent(id) => drop(read(objects, overlay, (id, None), &[b"Parent"])?),
                    Step::Root => drop(root(objects, overlay)?),
                    Step::Under(id) => drop(taken(objects, overlay, None, id)?),
                }
            }
            // That of a kid skipped after it.
            if let Some(number) = self.warm.0
                && objects.warmth().0 != self.warm.0
            {
                let _entry = objects.entry(number)?;
            }
            Ok(())
        })?;
        Ok(false)
    }

    /// The page tree's root, as [`root`] gives it.
    ///
    /// # Errors
    ///
    /// As [`index`].
    fn root(&mut self) -> Result<Option<ObjectId>, PdfError> {
        let trailer = self.objects.trailer_at();
        let known = self.with(|kept| kept.root);
        if let Some((kept, first)) = known
            && trailer.is_some()
            && self.warm.0 != Some(first)
            && self.warm.1 != trailer
            && let Some(cost) = kept.cost((None, None), kept.found)
        {
            self.skip(Step::Root, kept.left, cost);
            return Ok(Some(kept.found));
        }
        let before = self.sound();
        let (given, cost) = self.objects.reckoning(|| root(self.objects, self.overlay));
        let Some((found, first)) = given? else {
            return Ok(None);
        };
        let cold = self.warm.0 != Some(first) && self.warm.1 != trailer;
        (self.last, self.warm) = (Some(Step::Root), self.objects.warmth());
        if cold && before.is_some() && before == self.sound() {
            let read = Kept {
                costs: [u32::try_from(cost).unwrap_or(u32::MAX); 4],
                found,
                left: Some(self.warm),
            };
            self.with(|kept| kept.root = Some((read, first)));
        }
        Ok(Some(found))
    }

    /// [`Self::before`], from where `kids`, kept by `by`, the first read after `warm`, are, `at`.
    ///
    /// # Errors
    ///
    /// As [`index`].
    fn scan(
        &mut self,
        (mut kids, by, warm): (Kids<'store>, By, Warmth),
        mut at: Reached,
        sought: ObjectId,
    ) -> Result<Option<u64>, PdfError> {
        let (objects, overlay) = (self.objects, self.overlay);
        loop {
            at = Reached {
                index: kids.index(),
                place: kids.place(),
                window: kids.window(),
                ..at
            };
            let (next, cost) = objects.reckoning(|| kids.next(objects, overlay));
            let Some(id) = next? else {
                return Ok(None);
            };
            let known = self.with(|kept| kept.note((by, warm), (at, cost), id));
            if id == sought {
                return Ok(Some(at.before));
            }
            let again = known.and_then(|kept| Some((kept, kept.cost(self.warm, id)?)));
            let (under, spent, left) = if let Some((kept, spent)) = again {
                self.skip(Step::Under(id), kept.left, spent);
                (u64::from(kept.found), spent, kept.left)
            } else {
                let mut pages = 0;
                let Some((read, spent)) = self.read(Step::Under(id), id, known.as_ref(), || {
                    Ok(taken(objects, overlay, None, id)?.map(|found| {
                        pages = found.1;
                        u32::try_from(found.1).unwrap_or(u32::MAX)
                    }))
                })?
                else {
                    return Ok(None);
                };
                let _old = self.with(|kept| {
                    let kid = kept.arrays.get_mut(&by)?.kids.get_mut(&key(id))?;
                    if u64::from(read.found) == pages {
                        match kid.1.as_mut() {
                            Some(before) => before.learn(&read),
                            None => kid.1 = Some(read),
                        }
                    }
                    Some(())
                });
                (pages, spent, read.left)
            };
            at.before = at.before.saturating_add(under);
            at.cost = at.cost.saturating_add(cost).saturating_add(spent);
            if left.is_some() {
                at.last = Some(id);
            }
            if !overlay.holds(id.number) {
                at.recent = self.warm.0;
            }
        }
    }

    /// Where a scan kept, of the kids of `node`, opened as `read` gave, has kid `sought`: what it is
    /// kept by, whether there, else where it goes on, and the last kid before read from the source
    /// with the dictionary that left, where known.
    fn scanned(&self, read: &Kept<Node>, node: ObjectId, sought: ObjectId) -> Option<Known> {
        let warm = read.left.unwrap_or(self.warm);
        self.with(|kept| {
            [By::Node(key(node)), By::new(read.found, node)]
                .into_iter()
                .find_map(|by| {
                    let scan = kept.arrays.get(&by).filter(|scan| scan.fits(warm))?;
                    let found = scan.kids.get(&key(sought)).map(|kid| kid.0);
                    let at = found.unwrap_or(scan.next);
                    let last = at.last.map(|id| {
                        let before = scan.kids.get(&key(id)).and_then(|kid| kid.1);
                        (id, before.and_then(|under| under.left?.1))
                    });
                    Some((by, found.is_some(), at, last))
                })
        })
    }

    /// Leaves `step` out, a read that took `cost` and left `left`.
    fn skip(&mut self, step: Step, left: Option<Warmth>, cost: u64) {
        self.objects.reckon(cost);
        if let Some(after) = left {
            (self.last, self.out, self.warm) = (Some(step), true, after);
        }
    }

    /// What tells, unchanged by a read, that it would cost as much again; none once work ran out,
    /// which may have cut it short.
    fn sound(&self) -> Option<((bool, usize), u64)> {
        let spent = self.objects.work().is_some_and(Meter::exhausted);
        (!spent).then(|| (self.state(), self.objects.raises()))
    }

    /// What [`Scanned::turn`] takes.
    fn state(&self) -> (bool, usize) {
        (self.objects.warned_out(), self.objects.section_bytes())
    }

    /// What `change` gives of what is kept and still holds.
    fn with<T>(&self, change: impl FnOnce(&mut Scanned) -> T) -> T {
        let state = self.state();
        self.scans.with(|kept| {
            kept.turn(state);
            change(kept)
        })
    }
}

/// Where a walk stopped: after the page at `index`, `page`, with the kids it reached and the nodes
/// open, the root's first.
#[derive(Clone, Debug)]
pub(crate) struct Cursor {
    /// The page's index.
    index: u64,
    /// The nodes open; a boxed slice, to keep [`Walked`] small.
    marks: Box<[Mark]>,
    /// The page.
    page: ObjectId,
    /// The kids it reached.
    reached: u32,
    /// The first node closed with a wrong `Count`, by number, 0 for a root written in the catalog.
    wrong: Option<u32>,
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
        let found = read(objects, overlay, (id, None), &[b"Kids", b"Count"])?;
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

    /// The node `mark` left, through `overlay`, whose page tree has not changed since. One the
    /// overlay holds gives its kids one at a time, as copying them for every lookup would cost as
    /// many as it holds; through a view, which would read the whole node for each, they are copied.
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

/// An object's number and generation.
#[cfg(feature = "rendering")]
type Id = (u32, u16);

/// A read of a page tree node, kept.
#[cfg(feature = "rendering")]
#[derive(Clone, Copy, Debug)]
struct Kept<T> {
    /// Its work, by [`Self::state`]; [`u32::MAX`] where not known.
    costs: [u32; 4],
    /// What it gave.
    found: T,
    /// [`Objects::warmth`] after it; none where it reads nothing of the source.
    left: Option<Warmth>,
}

#[cfg(feature = "rendering")]
impl<T> Kept<T> {
    /// Its work after a read that left `warm`, of node `id`, where known.
    fn cost(&self, warm: Warmth, id: ObjectId) -> Option<u64> {
        let cost = *self.costs.get(self.state(warm, id))?;
        (cost != u32::MAX).then(|| u64::from(cost))
    }

    /// Adds to what is known what `other`, of the same node, knows.
    fn learn(&mut self, other: &Self) {
        for (cost, known) in self.costs.iter_mut().zip(other.costs) {
            *cost = known.min(*cost);
        }
    }

    /// What of node `id`, its entry and its dictionary, a read that left `warm` leaves to be read
    /// for less, as an index of `costs`.
    fn state(&self, warm: Warmth, id: ObjectId) -> usize {
        self.left.map_or(0, |left| {
            usize::from(warm.0 == Some(id.number))
                | (usize::from(warm.1.is_some() && warm.1 == left.1) << 1_u32)
        })
    }
}

/// A kid of a `Kids` array: the pages before its first position, the work of reading to it, the
/// last kid before it read from the source, and the pages under it, where read.
#[cfg(feature = "rendering")]
type Kid = (Reached, Option<Kept<u32>>);

/// A scan as [`Climb::scanned`] gives it.
#[cfg(feature = "rendering")]
type Known = (By, bool, Reached, Option<(ObjectId, Option<At>)>);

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

/// Where a [`Scan`] is: at a kid not read yet.
#[cfg(feature = "rendering")]
#[derive(Clone, Copy, Debug, Default)]
struct Reached {
    /// The pages before it.
    before: u64,
    /// The work of reading the kids before it, from the first on.
    cost: u64,
    /// Its index.
    index: usize,
    /// The last kid before it read from the source and not skipped.
    last: Option<ObjectId>,
    /// Its place, as [`Kids::place`] gives it.
    place: u64,
    /// The object looked up last before it, where a kid was read from the source.
    recent: Option<u32>,
    /// [`Kids::window`] there.
    window: u64,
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

/// The kids of a `Kids` array read so far.
#[cfg(feature = "rendering")]
#[derive(Debug)]
struct Scan {
    /// The first kid.
    first: ObjectId,
    /// The kids.
    kids: BTreeMap<Id, Kid>,
    /// Where it goes on.
    next: Reached,
    /// [`Objects::warmth`] before the first kid.
    warm: Warmth,
}

#[cfg(feature = "rendering")]
impl Scan {
    /// Whether the first kid costs as much read after `warm`.
    fn fits(&self, warm: Warmth) -> bool {
        let read = self.kids.get(&key(self.first)).and_then(|kid| kid.1);
        // A kid skipped leaves the dictionary before.
        if read.is_some_and(|kept| kept.costs == [u32::MAX; 4]) {
            return self.warm == warm;
        }
        let state = |before: Warmth| {
            read.map_or_else(
                || usize::from(before.0 == Some(self.first.number)),
                |kept| kept.state(before, self.first),
            )
        };
        state(warm) == state(self.warm)
    }
}

/// What [`Scans`] keep.
#[cfg(feature = "rendering")]
#[derive(Debug)]
struct Scanned {
    /// The kids read, by their array where read in place, else by their node.
    arrays: BTreeMap<By, Scan>,
    /// Each node's kids opened.
    nodes: BTreeMap<Id, Kept<Node>>,
    /// Each node's `Parent`, and whether the overlay keeps it.
    parents: BTreeMap<Id, Kept<(ObjectId, bool)>>,
    /// The page tree's root and the number of the first object read for it.
    root: Option<(Kept<ObjectId>, u32)>,
    /// [`Objects::warned_out`] and [`Objects::section_bytes`] when the others were read.
    state: (bool, usize),
    /// The bytes of the maps; after them, so given back once they are freed.
    taken: Spared,
}

#[cfg(feature = "rendering")]
impl Scanned {
    /// Gives up what is kept.
    fn clear(&mut self) {
        self.arrays.clear();
        self.nodes.clear();
        self.parents.clear();
        self.root = None;
        self.taken.clear();
    }

    /// Notes that the scan of `array`, its first kid read after `warm`, is at kid `id`, read for
    /// work of `cost` from `at`; what reading `id` gave before.
    fn note(
        &mut self,
        (array, warm): (By, Warmth),
        (at, cost): (Reached, u64),
        id: ObjectId,
    ) -> Option<Kept<u32>> {
        if at.index == 0
            && !self.arrays.contains_key(&array)
            && self.taken.take(mapped::<By, Scan>(1))
        {
            let scan = Scan {
                first: id,
                kids: BTreeMap::new(),
                next: at,
                warm,
            };
            let _none = self.arrays.insert(array, scan);
        }
        let scan = self.arrays.get_mut(&array)?;
        if scan.next.index.saturating_add(1) == at.index {
            scan.next = at;
        }
        if let Some(found) = scan.kids.get(&key(id)) {
            return found.1;
        }
        // Nothing after a kid that did not fit.
        if scan.next.index == at.index && self.taken.take(mapped::<Id, Kid>(1)) {
            let reached = Reached {
                cost: at.cost.saturating_add(cost),
                ..at
            };
            let _none = scan.kids.insert(key(id), (reached, None));
        }
        None
    }

    /// Gives up what was read before the operation warned [`Objects::warned_out`], as read again it
    /// may record a deviation again, once, or before another section was held, as an entry of one
    /// held costs less.
    fn turn(&mut self, state: (bool, usize)) {
        if self.state != state {
            self.clear();
            self.state = state;
        }
    }
}

/// What [`index`] lookups keep so that none reads a kid again (ISO 32000-2:2020, 7.7.3.2).
#[cfg(feature = "rendering")]
#[derive(Debug)]
pub(crate) struct Scans(Mutex<Scanned>);

#[cfg(feature = "rendering")]
impl Scans {
    /// None, their bytes to be taken by `taken`.
    pub(crate) fn new(taken: Spared) -> Arc<Self> {
        let scans = Arc::new(Self(Mutex::new(Scanned {
            arrays: BTreeMap::new(),
            nodes: BTreeMap::new(),
            parents: BTreeMap::new(),
            root: None,
            state: (false, 0),
            taken,
        })));
        let spare: Weak<dyn Spare> = Arc::<Self>::downgrade(&scans);
        scans.with(|kept| kept.taken.offer(spare));
        scans
    }

    /// What `change` gives of what is kept, locked.
    fn with<T>(&self, change: impl FnOnce(&mut Scanned) -> T) -> T {
        change(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(feature = "rendering")]
impl Spare for Scans {
    fn give_up(&self) {
        self.with(Scanned::clear);
    }
}

/// A read of a page index lookup.
#[cfg(feature = "rendering")]
#[derive(Clone, Copy)]
enum Step {
    /// Of a node's `Kids`.
    Kids(ObjectId),
    /// Of a node's `Parent`.
    Parent(ObjectId),
    /// Of the page tree's root.
    Root,
    /// Of the pages under a kid.
    Under(ObjectId),
}

/// A walk under way: the kids it reached, the pages before the next and the nodes open.
struct Walk<'store> {
    /// The kids it reached: more than the document has objects is malformed.
    reached: u32,
    /// The pages before the next.
    seen: u64,
    /// The nodes open.
    stack: Vec<Frame<'store>>,
    /// For a walk of the whole tree, the changes when it began, while every `Count` it closed was
    /// right.
    whole: Option<u64>,
    /// As [`Cursor::wrong`].
    wrong: Option<u32>,
}

impl<'store> Walk<'store> {
    /// A walk of the tree under `top`.
    fn new(top: Frame<'store>) -> Self {
        Self {
            reached: 0,
            seen: 0,
            stack: vec![top],
            whole: None,
            wrong: None,
        }
    }

    /// The walk `cursor` left, through `overlay`, whose page tree has not changed since.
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
            reached: cursor.reached,
            seen: cursor.index.saturating_add(1),
            stack: cursor
                .marks
                .iter()
                .map(|mark| Frame::resume(objects, overlay, mark))
                .collect::<Result<_, _>>()?,
            whole: None,
            wrong: cursor.wrong,
        })
    }

    /// A walk of the whole tree through `overlay`.
    ///
    /// # Errors
    ///
    /// As [`Frame::root`]: [`ErrorCode::Malformed`] for no trailer nor catalog found, a catalog or root not a dictionary, a root without `Kids` or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    fn root(objects: Objects<'store>, overlay: &Overlay) -> Result<Self, PdfError> {
        let changes = overlay.changes();
        let top = Frame::root(objects, overlay)?;
        // Its wrong `Count` names no object, so each count records it again.
        if top.id.is_none() {
            overlay.count_every();
        }
        Ok(Self {
            whole: Some(changes),
            ..Self::new(top)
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
    settled(objects, || {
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
    })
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
    objects.looking(|| settled(objects, || index_once(objects, overlay, page)))
}

/// [`index`], of the store as it is.
///
/// # Errors
///
/// As [`index`].
#[cfg(feature = "rendering")]
fn index_once(
    objects: Objects<'_>,
    overlay: &Overlay,
    page: ObjectId,
) -> Result<Option<u64>, PdfError> {
    if wrong(objects, overlay)?.is_some() {
        return Ok(None);
    }
    let key = (overlay.tree_changes(), objects.rebuilt());
    let raised = objects.raised();
    let scans = overlay.scans(key.1);
    // Another operation warns anew.
    scans.with(|kept| kept.state.0 = objects.warned_out());
    let mut climb = Climb {
        last: None,
        objects,
        out: false,
        overlay,
        scans: &scans,
        warm: objects.warmth(),
    };
    let found = climb
        .root()
        .and_then(|top| top.map_or(Ok(None), |root| climb.climb(page, root)));
    let ended = climb.end();
    // Not where reading raised a deviation, as the next operation raises it again.
    if raised.is_some() && objects.raised() == raised {
        overlay.keep_scans(key, scans);
    }
    ended.and(found)
}

/// Keeps `read` of node `id` in `map`, its bytes taken from `taken`, where they fit.
#[cfg(feature = "rendering")]
fn keep<T>((map, taken): (&mut BTreeMap<Id, Kept<T>>, &mut Spared), id: ObjectId, read: Kept<T>) {
    if let Some(kept) = map.get_mut(&key(id)) {
        kept.learn(&read);
        return;
    }
    if taken.take(mapped::<Id, Kept<T>>(1)) {
        let _none = map.insert(key(id), read);
    }
}

/// `id` to look it up by.
#[cfg(feature = "rendering")]
const fn key(id: ObjectId) -> Id {
    (id.number, id.generation)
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
    known_kid(objects, overlay, (id, None), keys)
}

/// [`kid`], one `ladders` know not read again.
///
/// # Errors
///
/// As [`kid`].
fn known_kid(
    objects: Objects<'_>,
    overlay: &Overlay,
    (id, ladders): (ObjectId, Option<&Ladders>),
    keys: &[&[u8]],
) -> Result<Option<(Read, bool)>, PdfError> {
    match read(objects, overlay, (id, ladders), keys) {
        // Not a part's, which has only pages its source read, and fails as making one fails.
        // Nor one a page index lookup would not have reached reading all again.
        Err(error)
            if error.code() == ErrorCode::Malformed && !overlay.viewed() && !objects.past() =>
        {
            // An object added later may take its number.
            overlay.count_every();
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
    settled(objects, || {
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
    })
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
        let mut kids = Kids::open(objects, overlay, node, (None, None)).map_err(numbered)?;
        loop {
            let at = kids.index();
            let Some(kid) = kids.next(objects, overlay).map_err(numbered)? else {
                return Ok(None);
            };
            objects.within_walk(limit)?;
            let (branch, pages) =
                taken(objects, overlay, None, kid)?.ok_or_else(|| numbered(objects.malformed()))?;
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
/// it, else read in place, and whether it has `Kids`, as `ladders` know where they do.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for no dictionary or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn read(
    objects: Objects<'_>,
    overlay: &Overlay,
    (id, ladders): (ObjectId, Option<&Ladders>),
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
    let known = ladders.is_some_and(|kept| kept.node(node).is_some());
    let branch = known || objects.get(node, b"Kids")?.is_some();
    Ok((Read::Stored(node), branch))
}

/// The page tree root the catalog's `Pages` refers to, as [`top`] gives it, and the number of the
/// first object read; none where it is no reference.
///
/// # Errors
///
/// As [`index`].
#[cfg(feature = "rendering")]
fn root(objects: Objects<'_>, overlay: &Overlay) -> Result<Option<(ObjectId, u32)>, PdfError> {
    let (catalog, named) = if overlay.is_changed() {
        let (catalog, held) = overlay.catalog(objects)?;
        let Some(Object::Reference(id)) = held.take(b"Pages") else {
            return Ok(None);
        };
        (catalog, id)
    } else {
        // Read in place: a catalog can be too large to hold.
        let written = objects.root()?;
        let catalog = if let Some(Value::Reference(id)) = written {
            Some(id)
        } else {
            None
        };
        let Some(Value::Reference(id)) = objects.get(objects.dictionary(written)?, b"Pages")?
        else {
            return Ok(None);
        };
        (catalog, id)
    };
    let root = top(objects, overlay, named)?;
    Ok(Some((root, catalog.unwrap_or(named).number)))
}

/// What `walk` gives of the page tree, walked again if it rebuilt the store, whose entries may
/// hold a kid it skipped before; once, as a store is rebuilt at most once (ISO 32000-2:2020,
/// 7.5.4).
///
/// # Errors
///
/// As `walk`.
pub(crate) fn settled<T>(
    objects: Objects<'_>,
    mut walk: impl FnMut() -> Result<T, PdfError>,
) -> Result<T, PdfError> {
    let rebuilt = objects.rebuilt();
    let found = walk();
    if objects.rebuilt() == rebuilt {
        return found;
    }
    drop(found);
    walk()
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
    let walked = settled(objects, || {
        found.clear();
        walk(
            objects,
            overlay,
            Walk::root(objects, overlay)?,
            (None, &mut []),
            Some((&mut found, &mut *charge)),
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
/// [`kid`] skips it, a node of none. Only `Kids` and `Count` are read, of a node of [`KEPT_NODE`]
/// bytes once while `ladders`, of the store beside them, keep them.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] under strict for a kid skipped, else for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn taken(
    objects: Objects<'_>,
    overlay: &Overlay,
    ladders: Option<(&mut Option<Ladders>, &Arc<Store>)>,
    id: ObjectId,
) -> Result<Option<(bool, u64)>, PdfError> {
    let numbered = |error: PdfError| error.in_object(id.number);
    let known = ladders.as_ref().and_then(|found| found.0.as_ref());
    let Some((node, branch)) =
        known_kid(objects, overlay, (id, known), &[b"Kids", b"Count"]).map_err(numbered)?
    else {
        return Ok(Some((true, 0)));
    };
    if !branch {
        return Ok(Some((false, 1)));
    }
    let (declared, large) = match node {
        Read::Held(held) => (held_count(objects, overlay, &held), None),
        Read::Stored(at) => {
            if let Some((_, count)) = known.and_then(|kept| kept.node(at)) {
                return Ok(Some((true, count)));
            }
            // Asked before `Count`, which may be in an object stream, whose dictionary is read then.
            let kids = match objects.last_length(at) {
                Some(KEPT_NODE..) => objects.get(at, b"Kids").map_err(numbered)?,
                Some(_) | None => None,
            };
            let array = kids.as_ref().and_then(Value::array);
            (
                stored_count(objects, overlay, at),
                array.map(|found| (at, found)),
            )
        }
    };
    let Some(count) = declared
        .map_err(numbered)?
        .and_then(|count| u64::try_from(count).ok())
    else {
        return Ok(None);
    };
    if let (Some(kept), Some((at, kids))) = (ladders, large) {
        Ladders::keep_node(kept, (at, kids, count), objects.operation())?;
    }
    Ok(Some((true, count)))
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
        && matches!(
            read(objects, overlay, (named, None), &[b"Kids"]),
            Ok((_, false))
        );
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
    if let Some((_, found)) = taken(objects, overlay, None, id)? {
        return Ok(found);
    }
    settled(objects, || {
        let node = Frame::open(objects, overlay, id)
            .and_then(|found| found.ok_or_else(|| objects.malformed()))
            .map_err(|error| error.in_object(id.number))?;
        match walk(objects, overlay, Walk::new(node), (None, &mut []), None)? {
            Walked::Past(found) => Ok(found),
            Walked::Found(_) => Err(objects.malformed()),
        }
    })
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
    let most = objects.size().max(overlay.next());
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
            if walk.reached >= most {
                return Err(objects.malformed());
            }
            walk.reached = walk.reached.saturating_add(1);
            let Some(child) = Frame::opened(objects, overlay, id, found).map_err(in_kid)? else {
                frame.pages = frame.pages.saturating_add(1);
                if index == Some(walk.seen) {
                    return Ok(Walked::Found(Cursor {
                        index: walk.seen,
                        marks: walk.stack.iter().map(Frame::mark).collect(),
                        page: id,
                        reached: walk.reached,
                        wrong: walk.wrong,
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
            let found = number.unwrap_or_default();
            walk.wrong = walk.wrong.or(Some(found));
            overlay.keep_wrong((begun, rebuilt), (found, WRONG));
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
/// before it, else from the root. A wrong `Count` before there is kept as found now, as a walk from
/// the root would find it again.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn walked(
    objects: Objects<'_>,
    overlay: &Overlay,
    index: u64,
) -> Result<Walked, PdfError> {
    settled(objects, || {
        let changes = overlay.changes();
        let key = (overlay.tree_changes(), objects.rebuilt());
        let kept = overlay.cursor(key).filter(|cursor| cursor.index <= index);
        if let Some(number) = kept.as_ref().and_then(|cursor| cursor.wrong) {
            overlay.keep_wrong((changes, key.1), (number, WRONG));
        }
        let start = match kept {
            Some(cursor) if cursor.index == index => return Ok(Walked::Found(cursor)),
            Some(cursor) => Walk::resumed(objects, overlay, &cursor)?,
            None => Walk::root(objects, overlay)?,
        };
        let found = walk(objects, overlay, start, (Some(index), &mut []), None)?;
        if let Walked::Found(ref cursor) = found {
            overlay.keep_cursor(key, cursor.clone());
        }
        Ok(found)
    })
}

/// The node a walk found a wrong `Count` at, by number, 0 for a root written in the catalog, or the
/// kid it skipped, and the deviation's message; none where none (ISO 32000-2:2020, 7.7.3.2).
///
/// As one found since the last change, or since the page tree's last if a walk of the whole tree
/// ended since, else as one now finds.
///
/// # Errors
///
/// As [`count`], where a walk is due: [`ErrorCode::Malformed`] for a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn wrong(
    objects: Objects<'_>,
    overlay: &Overlay,
) -> Result<Option<(u32, &'static str)>, PdfError> {
    settled(objects, || {
        let rebuilt = objects.rebuilt();
        match overlay.wrong(rebuilt) {
            Some((changes, _))
                if changes != overlay.changes() && !overlay.tree_counted(rebuilt) =>
            {
                let _: u64 = count(objects, overlay)?;
                Ok(overlay.wrong(rebuilt).map(|found| found.1))
            }
            found => Ok(found.map(|kept| kept.1)),
        }
    })
}
