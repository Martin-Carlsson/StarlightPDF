//! The form fields that pages split off or inserted elsewhere keep (ISO 32000-2:2020, 12.7).
//!
//! The source's field tree is walked once. What a part or a copy keeps of it is a few bytes a field
//! and widget; its fields are rewritten as read.

pub(crate) mod fit;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use core::ops::Range;

use crate::forms::{Fault, FieldKind, Reached, acro_form, limited, walk};
use crate::limits::{Charge, mapped, reserved};
use crate::objects::ObjectId;
use crate::overlay::{Dictionary, Object, Overlay};
use crate::store::{Held, Meter, Objects, Store};
use crate::used::spend;
use crate::{ErrorCode, PdfError};

use fit::Names;

/// The mark of a field whose `Opt` loses the entries of the widgets it loses.
const CUT: u16 = 1;

/// The mark of a node marked [`VALUED`] whose `V` was read.
const GIVEN: u16 = 1 << 7;

/// The kids past which a node is held without them, so that no part reads all of them.
const MANY: usize = 64;

/// The mark of a field that is its own widget.
const MERGED: u16 = 1 << 1;

/// The mark of a node with an `Opt` of its own.
const OPTED: u16 = 1 << 2;

/// The mark of a field or widget whose `Kids` are not kept as written: it is under some, or one is no
/// object and has kids.
const REMADE: u16 = 1 << 8;

/// The mark of a node whose type, as a save reads it, is `Sig`.
const SIGNATURE: u16 = 1 << 3;

/// The mark of a signed node and those under it.
const SIGNED: u16 = 1 << 4;

/// The mark of a terminal field.
const TERMINAL: u16 = 1 << 5;

/// The parent of a top-level field.
const TOP: u32 = u32::MAX;

/// The mark of a node with a `V` of its own, not known to be null.
const VALUED: u16 = 1 << 6;

/// The mark of a signature field or a widget of one with a `V` that refers to null, which it loses.
const VOID: u16 = 1 << 9;

/// The mark of a widget in an entry, beside a node's place.
const WIDGET: u32 = 1 << 31;

/// Objects that are references, by number, and the object at the end of each.
type Aliases = Vec<(ObjectId, ObjectId)>;

/// The fields and widgets of a [`Tree`] that a part or a copy keeps.
#[derive(Debug)]
pub(crate) struct Carried {
    /// As [`Source`]'s, where pages of one are kept.
    aliases: Option<Arc<(Aliases, Held)>>,
    /// Each node kept, after its parent's place, ascending; with what all take of the memory
    /// budget.
    kids: (Vec<(u32, u32)>, Held),
    /// Each object kept, by number: a node's place, then a widget's with [`WIDGET`].
    numbers: Vec<(u32, u32)>,
    /// The fields and widgets not kept that the pages list as annotations, ascending.
    shown: Vec<u32>,
    /// The fields.
    tree: Arc<Tree>,
    /// The places of the widgets kept, ascending.
    widgets: Vec<u32>,
}

impl Carried {
    /// Gives `field`, object `number`, its parent where kept, none at the top: a widget its field or
    /// the kid it is under (ISO 32000-2:2020, 12.7.4.1).
    pub(crate) fn adopt(&self, number: u32, field: &mut Object) {
        let Some(code) = coded(&self.numbers, number).last() else {
            return;
        };
        let parent = self.tree.node(code).map_or_else(
            || self.tree.above(code & !WIDGET),
            |node| self.tree.node(node.parent).map(|up| up.id),
        );
        field.set(b"Parent", parent.map(Object::Reference));
    }

    /// The nodes kept under the node at `place`, or the top-level ones, in order.
    fn below(&self, place: u32) -> impl Iterator<Item = u32> + '_ {
        let from = self.kids.0.partition_point(|entry| entry.0 < place);
        self.kids
            .0
            .iter()
            .skip(from)
            .take_while(move |entry| entry.0 == place)
            .map(|entry| entry.1)
    }

    /// The top-level fields kept, in the source's order.
    pub(crate) fn fields(&self) -> impl Iterator<Item = Object> + '_ {
        self.below(TOP)
            .filter_map(|place| self.tree.node(place))
            .map(|node| Object::Reference(node.id))
    }

    /// The form of a document of these fields alone; none without any (ISO 32000-2:2020, 12.7.3).
    pub(crate) fn form(&self) -> Option<Object> {
        if self.is_empty() {
            return None;
        }
        let mut form = self.tree.form();
        form.push((b"Fields".to_vec(), Object::Array(self.fields().collect())));
        let order = self.order();
        if !order.is_empty() {
            form.push((b"CO".to_vec(), Object::Array(order)));
        }
        Some(Object::Dictionary(form))
    }

    /// Whether a reference to object `number` reads as null: to a field or widget not kept that no
    /// page kept lists.
    pub(crate) fn gone(&self, number: u32) -> bool {
        self.tree.holds(number) && !self.keeps(number) && self.shown.binary_search(&number).is_err()
    }

    /// Whether it keeps no field.
    pub(crate) const fn is_empty(&self) -> bool {
        self.kids.0.is_empty()
    }

    /// Whether object `number` is a field kept that is its own widget.
    pub(crate) fn is_merged(&self, number: u32) -> bool {
        self.place(number)
            .is_some_and(|place| self.tree.is(place, MERGED))
    }

    /// Whether the node at `place` is a top-level field.
    fn is_top(&self, place: u32) -> bool {
        self.tree.node(place).is_some_and(|node| node.parent == TOP)
    }

    /// Whether object `number` is a field or widget kept.
    pub(crate) fn keeps(&self, number: u32) -> bool {
        coded(&self.numbers, number).next().is_some()
    }

    /// The widgets kept among those at `places`, ascending.
    fn kept(&self, places: &Range<u32>) -> &[u32] {
        let from = self.widgets.partition_point(|&at| at < places.start);
        let until = self.widgets.partition_point(|&at| at < places.end);
        self.widgets.get(from..until).unwrap_or_default()
    }

    /// The widget that object `id`, which a page lists, is a reference to; else `id`.
    pub(crate) fn lead(&self, id: ObjectId) -> ObjectId {
        self.aliases
            .as_deref()
            .map_or(id, |aliases| end(&aliases.0, id))
    }

    /// The widget that object `id`, a kid of a field, is a reference to; else `id`.
    pub(crate) fn led(&self, id: ObjectId) -> ObjectId {
        end(&self.tree.aliases, id)
    }

    /// The kids that are the widgets at `places`: each its object, or one that is no object, of its
    /// kids those kept alone (ISO 32000-2:2020, 12.7.4.1).
    fn listed(&self, places: &[u32]) -> Vec<Object> {
        let kid = |&at: &u32| {
            let widget = self.tree.widgets.get(index(at))?;
            if widget.id.number != 0 {
                return Some(Object::Reference(widget.id));
            }
            if let Some(whole) = self.tree.loose(at) {
                return Some(whole.clone());
            }
            let mut node = self.tree.inner(at)?.node.clone()?;
            let kids = self.listed(self.kept(&self.tree.under(at)));
            node.set(b"Kids", Some(Object::Array(kids)));
            Some(node)
        };
        places.iter().filter_map(kid).collect()
    }

    /// Keeps of `tree` the fields that are or have a widget among `listed`, the numbers of its
    /// objects that the pages kept list, sorted, each once, or, `whole`, every field, and what they
    /// are under; a signed one is refused, or with `allow_loss` left out (ISO 32000-2:2020, 12.7.4.1,
    /// 12.7.5.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LossRefused`] as above, [`ErrorCode::BudgetExceeded`] past the memory budget of `store`'s document.
    pub(crate) fn new(
        (tree, store): (&Arc<Tree>, &Arc<Store>),
        listed: &[u32],
        (whole, allow_loss): (bool, bool),
        operation: &'static str,
    ) -> Result<Self, PdfError> {
        let mut held = store.hold(0, operation)?;
        let mut charge = store.objects(operation).memory();
        let (mut places, mut widgets, mut signed) = (BTreeSet::new(), Vec::new(), false);
        let all = |length: usize| 0..if whole { count(length) } else { 0 };
        let on_pages = || {
            let numbers = listed.iter().filter(|_| !whole);
            numbers.flat_map(|&number| coded(&tree.entries, number))
        };
        let mut above = BTreeSet::new();
        for at in all(tree.widgets.len()).chain(on_pages().filter_map(|code| tree.widget(code))) {
            let Some(widget) = tree.widgets.get(index(at)) else {
                continue;
            };
            if widget.marks & SIGNED != 0 {
                signed = true;
                continue;
            }
            held.reserve(&mut widgets, 1, operation)?;
            widgets.push(at);
            let mut up = widget.up;
            while let Some(kid) = tree.widgets.get(index(up)).filter(|_| !above.contains(&up)) {
                charge.take(mapped::<u32, ()>(1), operation)?;
                let _new: bool = above.insert(up);
                up = kid.up;
            }
            tree.climb(widget.field, (&mut places, &mut charge), operation)?;
        }
        // One not terminal is kept with a field under it.
        for place in all(tree.nodes.len())
            .chain(on_pages())
            .filter(|&code| tree.is(code, TERMINAL))
        {
            if tree.is(place, SIGNED) {
                signed = true;
            } else {
                tree.climb(place, (&mut places, &mut charge), operation)?;
            }
        }
        if signed && !allow_loss {
            return Err(PdfError::new(ErrorCode::LossRefused, operation));
        }
        held.reserve(&mut widgets, above.len(), operation)?;
        widgets.extend(above);
        widgets.sort_unstable();
        widgets.dedup();
        let (mut kids, mut numbers, mut shown) = (Vec::new(), Vec::new(), Vec::new());
        held.reserve(&mut kids, places.len(), operation)?;
        held.reserve(
            &mut numbers,
            places.len().saturating_add(widgets.len()),
            operation,
        )?;
        for &place in &places {
            if let Some(node) = tree.node(place) {
                kids.push((node.parent, place));
                numbers.push((node.id.number, place));
            }
        }
        kids.sort_unstable();
        for &at in &widgets {
            if let Some(widget) = tree.widgets.get(index(at))
                && widget.id.number != 0
                && !tree.is(widget.field, MERGED)
            {
                numbers.push((widget.id.number, at | WIDGET));
            }
        }
        numbers.sort_unstable();
        // An object is one node at most, or a widget of the first field that lists it or has it
        // under a kid; both, where a field lists it.
        numbers.dedup_by(|entry, first| {
            entry.0 == first.0 && (first.1 & WIDGET != 0 || entry.1 & !WIDGET >= tree.direct)
        });
        let left = |number: u32| coded(&numbers, number).next().is_none();
        held.reserve(
            &mut shown,
            listed.iter().filter(|&&number| left(number)).count(),
            operation,
        )?;
        shown.extend(listed.iter().filter(|&&number| left(number)));
        Ok(Self {
            aliases: None,
            kids: (kids, held),
            numbers,
            shown,
            tree: Arc::clone(tree),
            widgets,
        })
    }

    /// Object `number` of the document of `objects` and `overlay`, as `raw` reads it: a field or kid
    /// with the kids kept alone, and where it loses a widget, the `Opt` entries of the others;
    /// without a `V` that is null (ISO 32000-2:2020, 12.7.4.1, 12.7.5.2.3, 12.7.5.2.4).
    ///
    /// # Errors
    ///
    /// `raw`'s; as [`Tree::options`].
    pub(crate) fn object(
        &self,
        (objects, overlay): (Objects<'_>, &Overlay),
        number: u32,
        raw: impl FnOnce() -> Result<Option<(u16, Object)>, PdfError>,
    ) -> Result<Option<(u16, Object)>, PdfError> {
        let tree = &self.tree;
        let Some(code) = coded(&self.numbers, number).next() else {
            return raw();
        };
        let at = code & !WIDGET;
        let (all, id, marks) = if let Some(node) = tree.node(code) {
            (tree.range(code), node.id, node.marks)
        } else if let Some(widget) = tree.widgets.get(index(at)) {
            (tree.under(at), widget.id, widget.marks | TERMINAL)
        } else {
            return raw();
        };
        let widgets = self.kept(&all);
        let whole = marks & TERMINAL != 0
            && (marks & MERGED != 0
                || marks & REMADE == 0 && widgets.len() == ExactSizeIterator::len(&all));
        if whole && marks & VOID == 0 {
            return raw();
        }
        let many = tree.held(code);
        let held = if whole {
            None
        } else {
            match many {
                Some(found) => Some(&found.node),
                None if at == code => None,
                None => tree.inner(at).and_then(|found| found.node.as_ref()),
            }
        };
        let found = match held {
            Some(node) => Some((id.generation, node.clone())),
            None => raw()?,
        };
        let Some((generation, mut field)) = found else {
            return Ok(None);
        };
        if marks & VOID != 0 {
            field.set(b"V", None);
        }
        if whole {
            return Ok(Some((generation, field)));
        }
        let kids = if marks & TERMINAL == 0 {
            self.below(code)
                .filter_map(|kid| tree.node(kid))
                .map(|kid| Object::Reference(kid.id))
                .collect()
        } else {
            self.listed(widgets)
        };
        field.set(b"Kids", Some(Object::Array(kids)));
        if marks & CUT != 0 {
            let read;
            let options = if let Some(options) = many.and_then(|entry| entry.options.as_ref()) {
                options
            } else {
                read = tree.options((objects, overlay), code)?;
                &read
            };
            let left = widgets
                .iter()
                .filter_map(|&kid| options.get(index(kid.saturating_sub(all.start))))
                .cloned()
                .collect();
            field.set(b"Opt", Some(Object::Array(left)));
        }
        Ok(Some((generation, field)))
    }

    /// The number of each object kept, some twice, and whether it is a field, or a kid with kids,
    /// that no page need list.
    pub(crate) fn objects(&self) -> impl Iterator<Item = (u32, bool)> + '_ {
        self.numbers.iter().map(|entry| {
            let alone = self.tree.node(entry.1).map_or_else(
                || self.tree.inner(entry.1 & !WIDGET).is_some(),
                |node| node.marks & MERGED == 0,
            );
            (entry.0, alone)
        })
    }

    /// The fields kept of the source's calculation order, in that order (ISO 32000-2:2020, 12.7.3).
    pub(crate) fn order(&self) -> Vec<Object> {
        let order = &self.tree.order;
        let mut found: Vec<(u32, ObjectId)> = Vec::new();
        for &(_, place) in self.kids.0.iter().filter(|_| !order.is_empty()) {
            if let Some(node) = self.tree.node(place) {
                found.extend(coded(order, place).map(|at| (at, node.id)));
            }
        }
        found.sort_unstable_by_key(|entry| entry.0);
        found
            .into_iter()
            .map(|entry| Object::Reference(entry.1))
            .collect()
    }

    /// Whether it leaves a field or widget out.
    pub(crate) fn partial(&self) -> bool {
        self.kids.0.len() < self.tree.nodes.len() || self.widgets.len() < self.tree.widgets.len()
    }

    /// The place of the node that object `number` is, where kept.
    fn place(&self, number: u32) -> Option<u32> {
        coded(&self.numbers, number)
            .next()
            .filter(|&code| self.tree.node(code).is_some())
    }
}

/// Where annotations that are references end, each object read once (ISO 32000-2:2020, 7.3.10).
pub(crate) struct Ends<'doc> {
    /// What it takes of the memory budget.
    charge: Charge<'doc>,
    /// Each object read, by number and generation, with the one it ends at and the references
    /// between; none for one without an end.
    known: BTreeMap<(u32, u16), Option<(ObjectId, u32)>>,
}

impl<'doc> Ends<'doc> {
    /// The node or widget of `tree` that `id` is or ends at, in the document of `unbounded` and
    /// `overlay`; else `id`. Each object read takes a unit of the work of `objects`, no more, as it
    /// is read once.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::LimitExceeded`] out of work; as [`readable`].
    pub(crate) fn lead(
        &mut self,
        tree: &Tree,
        (unbounded, objects, overlay): (Objects<'_>, Objects<'_>, &Overlay),
        id: ObjectId,
    ) -> Result<ObjectId, PdfError> {
        let (mut at, mut path) = (id, Vec::new());
        let mut end = loop {
            if tree.holds(at.number) {
                break Some((at, 0));
            }
            let key = (at.number, at.generation);
            if let Some(&found) = self.known.get(&key) {
                break found;
            }
            self.charge.take(
                mapped::<(u32, u16), Option<(ObjectId, u32)>>(1),
                objects.operation(),
            )?;
            // None until its end is found, so that a loop has none.
            let _none = self.known.insert(key, None);
            spend(objects, 1)?;
            let Some(Object::Reference(next)) = readable(objects, overlay.resolve(unbounded, at))?
            else {
                break None;
            };
            self.charge.reserve(&mut path, 1, objects.operation())?;
            path.push(key);
            at = next;
        };
        for key in path.into_iter().rev() {
            end = end.map(|found| (found.0, found.1.saturating_add(1)));
            let _none = self.known.insert(key, end);
        }
        Ok(end
            .filter(|found| found.1 < objects.depth_limit())
            .map_or(id, |found| found.0))
    }

    /// None known, charged as `objects` reads.
    pub(crate) const fn new(objects: Objects<'doc>) -> Self {
        Self {
            charge: objects.memory(),
            known: BTreeMap::new(),
        }
    }
}

/// A kid, without a `T`, of a field or of another such kid, that has kids (ISO 32000-2:2020,
/// 12.7.4.1).
#[derive(Debug)]
struct Inner {
    /// Its level, that of a top-level field 1.
    level: usize,
    /// Its dictionary, without its `Kids` once those are read, where held.
    node: Option<Object>,
    /// Its place among the widgets.
    place: u32,
}

/// A node held without its `Kids`.
#[derive(Debug)]
struct Many {
    /// Its dictionary, also without an `Opt` held beside it.
    node: Object,
    /// Where it is cut, its `Opt`, inherited.
    options: Option<Vec<Object>>,
    /// Its place.
    place: u32,
}

/// A field or an ancestor of some.
#[derive(Clone, Copy, Debug)]
struct Node {
    /// The place of its first widget.
    first: u32,
    /// Its object.
    id: ObjectId,
    /// Its marks.
    marks: u16,
    /// Its parent's place, or [`TOP`].
    parent: u32,
}

/// A document's form fields and the pages that list them.
#[derive(Debug)]
pub(crate) struct Source {
    /// Each annotation that is a reference to an object of the tree; with what they take of the
    /// memory budget.
    aliases: Arc<(Aliases, Held)>,
    /// Each page that lists an object of the tree, by index, and the object's number, ascending;
    /// with what they take of the memory budget.
    listed: (Vec<(u32, u32)>, Held),
    /// The fields.
    tree: Arc<Tree>,
}

impl Source {
    /// What `pages`, runs of them, keep, all pages when `whole`, as [`Carried::new`].
    ///
    /// # Errors
    ///
    /// As [`Carried::new`].
    pub(crate) fn carried(
        &self,
        store: &Arc<Store>,
        pages: impl Iterator<Item = Range<u32>>,
        flags: (bool, bool),
        operation: &'static str,
    ) -> Result<Carried, PdfError> {
        let (mut charge, mut numbers) = (store.objects(operation).memory(), Vec::new());
        for run in pages {
            let from = self.listed.0.partition_point(|entry| entry.0 < run.start);
            let until = self.listed.0.partition_point(|entry| entry.0 < run.end);
            let found = self.listed.0.get(from..until).unwrap_or_default();
            charge.reserve(&mut numbers, found.len(), operation)?;
            numbers.extend(found.iter().map(|entry| entry.1));
        }
        numbers.sort_unstable();
        numbers.dedup();
        let mut kept = Carried::new((&self.tree, store), &numbers, flags, operation)?;
        kept.aliases = Some(Arc::clone(&self.aliases));
        Ok(kept)
    }

    /// The fields `tree` of the document of `objects` and `overlay` and the pages that list them,
    /// of `owners`, a [`part::Owners`](crate::part::Owners); each annotation is followed once.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget of `store`'s document, [`ErrorCode::LimitExceeded`] out of work; as [`Ends::lead`].
    pub(crate) fn new(
        tree: Arc<Tree>,
        (unbounded, overlay): (Objects<'_>, &Overlay),
        owners: &[(u32, u32)],
        store: &Arc<Store>,
    ) -> Result<Self, PdfError> {
        let operation = unbounded.operation();
        let (mut held, mut listed) = (store.hold(0, operation)?, Vec::new());
        let (mut room, mut aliases) = (store.hold(0, operation)?, Vec::new());
        let mut ends = Ends::new(unbounded);
        limited(unbounded, |objects| {
            for pages in owners.chunk_by(|before, after| before.0 == after.0) {
                let Some(&(number, _)) = pages.first() else {
                    continue;
                };
                let widget = if !tree.holds(number)
                    && let Some(Some(generation)) =
                        readable(objects, overlay.generation(objects, number))?
                {
                    let id = ObjectId { generation, number };
                    let end = ends.lead(&tree, (unbounded, objects, overlay), id)?;
                    if end != id {
                        room.reserve(&mut aliases, 1, operation)?;
                        aliases.push((id, end));
                    }
                    end.number
                } else {
                    number
                };
                if tree.holds(widget) {
                    held.reserve(&mut listed, pages.len(), operation)?;
                    listed.extend(pages.iter().map(|owner| (owner.1, widget)));
                }
            }
            Ok::<_, PdfError>(())
        })?;
        listed.sort_unstable();
        Ok(Self {
            aliases: Arc::new((aliases, room)),
            listed: (listed, held),
            tree,
        })
    }
}

/// A document's field tree as [`walk`] reaches it, a few bytes a field and widget
/// (ISO 32000-2:2020, 12.7.3, 12.7.4.1).
#[derive(Debug)]
pub(crate) struct Tree {
    /// Each kid that is an object that is a reference, and the object at its end, by number.
    aliases: Aliases,
    /// How many of the widgets are kids of fields, or fields themselves.
    direct: u32,
    /// Each object by number, a node by its place, a widget by its with [`WIDGET`], ascending.
    entries: Vec<(u32, u32)>,
    /// The form's `DA`, `DR` and `Q`, as written.
    form: Dictionary,
    /// What these take of the memory budget.
    held: Held,
    /// The widgets that have kids, by place.
    inner: Vec<Inner>,
    /// The kids that are no object and have no kids, by place.
    loose: Vec<(u32, Object)>,
    /// The nodes of more than [`MANY`] kids, by place.
    many: Vec<Many>,
    /// Whether the form's `NeedAppearances` is true.
    needed: bool,
    /// The nodes, in tree order, each after its parent.
    nodes: Vec<Node>,
    /// Each terminal field of the form's `CO`, by place, and where it is there, ascending.
    order: Vec<(u32, u32)>,
    /// The widgets, each field's in the order of its `Kids`, one per kid, then those under others, each
    /// one's so.
    widgets: Vec<Widget>,
}

impl Tree {
    /// The object that the widget at `at` is under: the kid, or else the field.
    fn above(&self, at: u32) -> Option<ObjectId> {
        let mut widget = self.widgets.get(index(at))?;
        while let Some(up) = self.widgets.get(index(widget.up)) {
            if up.id.number != 0 {
                return Some(up.id);
            }
            widget = up;
        }
        self.node(widget.field).map(|node| node.id)
    }

    /// Adds the node `reached`, and its widgets where terminal, of the document of `objects` and
    /// `overlay`; its name and the fonts their `DA`s name to `names`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past as many fields as it can place, [`ErrorCode::BudgetExceeded`] past the memory budget; reading, as [`Overlay::direct`].
    fn add(
        &mut self,
        (objects, overlay): (Objects<'_>, &Overlay),
        reached: &Reached<'_>,
        mut names: Option<&mut Names<'_>>,
    ) -> Result<(), PdfError> {
        let operation = objects.operation();
        let limit = || PdfError::new(ErrorCode::LimitExceeded, operation);
        let (place, own) = (count(reached.place), reached.field);
        if place >= WIDGET || count(self.widgets.len()) >= WIDGET {
            return Err(limit());
        }
        let parent = reached.parent.map_or(TOP, count);
        let above = self.node(parent).map_or(0, |node| node.marks);
        let signs = reached.kind == Some(FieldKind::Signature);
        named((objects, overlay), own)?;
        let mut marks = signing((objects, overlay), own, (above, signs))?;
        let valued = own
            .get(b"V")
            .is_some_and(|found| !matches!(found, Object::Null));
        for (holds, mark) in [
            (reached.terminal, TERMINAL),
            (reached.kids.is_none(), MERGED),
            (own.get(b"Opt").is_some(), OPTED),
            (valued && marks & VOID == 0, VALUED),
        ] {
            marks |= if holds { mark } else { 0 };
        }
        self.held.reserve(&mut self.nodes, 1, operation)?;
        self.nodes.push(Node {
            first: count(self.widgets.len()),
            id: reached.id,
            marks,
            parent,
        });
        self.held.reserve(&mut self.entries, 1, operation)?;
        self.entries.push((reached.id.number, place));
        if reached.terminal
            && marks & SIGNED == 0
            && signs
            && self.valued((objects, overlay), place)?
        {
            self.mark(SIGNED);
        }
        if let Some(found) = names.as_deref_mut() {
            found.add((objects, overlay), own)?;
        }
        let kids = reached.kids.unwrap_or_default();
        let options = if reached.terminal {
            self.add_widgets((objects, overlay), (place, reached), names)?
        } else {
            None
        };
        if kids.len() > MANY {
            let mut node = own.clone();
            node.set(b"Kids", None);
            if options.is_some() {
                node.set(b"Opt", None);
            }
            let bytes = options
                .iter()
                .flatten()
                .map(Object::held)
                .fold(node.held(), u64::saturating_add)
                .saturating_add(reserved::<Object>(
                    options.as_ref().map_or(0, Vec::capacity),
                ));
            self.held.take(bytes, operation)?;
            self.held.reserve(&mut self.many, 1, operation)?;
            self.many.push(Many {
                node,
                options,
                place,
            });
        }
        Ok(())
    }

    /// Adds the kid `id`, number 0 for one that is no object, of dictionary `node` and at `level`, as a
    /// widget `under` what it is a kid of, and the fonts its `DA` names to `names`.
    ///
    /// # Errors
    ///
    /// As [`Self::add`].
    fn add_widget(
        &mut self,
        (objects, overlay): (Objects<'_>, &Overlay),
        ((id, node), level, under): ((ObjectId, &Object), usize, Widget),
        names: Option<&mut Names<'_>>,
    ) -> Result<(), PdfError> {
        let operation = objects.operation();
        spend(objects, 1)?;
        let place = count(self.widgets.len());
        if place >= WIDGET {
            return Err(PdfError::new(ErrorCode::LimitExceeded, operation));
        }
        if let Some(found) = names {
            found.fonts.name((objects, overlay), node)?;
        }
        // One that is no object is not rewritten as read.
        let fixed = id.number == 0;
        if !fixed {
            self.held.reserve(&mut self.entries, 1, operation)?;
            self.entries.push((id.number, place | WIDGET));
        }
        let mut marks = signing((objects, overlay), node, (under.marks, false))?;
        if fixed && marks & VOID != 0 {
            marks |= SIGNED;
        }
        named((objects, overlay), node)?;
        let kids = overlay.entry(objects, node, b"Kids")?;
        let above = matches!(kids, Object::Array(ref items) if !items.is_empty());
        if above {
            if fixed {
                let field = self.nodes.get_mut(index(under.field));
                let up = self.widgets.get_mut(index(under.up));
                let marked = up.map(|found| &mut found.marks);
                if let Some(found) = marked.or_else(|| field.map(|found| &mut found.marks)) {
                    *found |= REMADE;
                }
            }
            let held = fixed.then(|| node.clone());
            self.held
                .take(held.as_ref().map_or(0, Object::held), operation)?;
            self.held.reserve(&mut self.inner, 1, operation)?;
            self.inner.push(Inner {
                level,
                node: held,
                place,
            });
        }
        if !above && fixed {
            self.held.take(node.held(), operation)?;
            self.held.reserve(&mut self.loose, 1, operation)?;
            self.loose.push((place, node.clone()));
        }
        self.held.reserve(&mut self.widgets, 1, operation)?;
        self.widgets.push(Widget { id, marks, ..under });
        Ok(())
    }

    /// Adds the widgets of the terminal field `reached`, the node at `place`: one per kid, else
    /// itself. Marks the field where the `Opt` it gives back, inherited, is to lose the entries of
    /// the widgets lost: of a checkbox or radio group, one entry a kid, unless each kid's on state
    /// is its index, which then names the entry (ISO 32000-2:2020, 12.7.5.2.3, 12.7.5.2.4).
    ///
    /// # Errors
    ///
    /// As [`Self::add`].
    fn add_widgets(
        &mut self,
        (objects, overlay): (Objects<'_>, &Overlay),
        (place, reached): (u32, &Reached<'_>),
        mut names: Option<&mut Names<'_>>,
    ) -> Result<Option<Vec<Object>>, PdfError> {
        let operation = objects.operation();
        let Some(kids) = reached.kids else {
            self.held.reserve(&mut self.widgets, 1, operation)?;
            self.widgets.push(Widget {
                field: place,
                id: reached.id,
                marks: self.marks(place) & SIGNED,
                up: TOP,
            });
            return Ok(None);
        };
        let options = if matches!(reached.kind, Some(FieldKind::Checkbox | FieldKind::Radio)) {
            let own = (place, Some(reached.field));
            let found = lenient(
                objects,
                self.inherited((objects, overlay), own, (OPTED, b"Opt")),
            )?;
            if let Object::Array(items) = found {
                // Fields beside each other may each read those of their parent.
                spend(objects, u64::from(count(items.len())))?;
                Some(items).filter(|all| all.len() == kids.len())
            } else {
                None
            }
        } else {
            None
        };
        let under = Widget {
            field: place,
            id: reached.id,
            marks: self.marks(place) & (SIGNATURE | SIGNED),
            up: TOP,
        };
        let mut positional = true;
        self.held
            .reserve(&mut self.widgets, kids.len(), operation)?;
        self.held
            .reserve(&mut self.entries, kids.len(), operation)?;
        for (at, kid) in kids.iter().enumerate() {
            let (id, widget) = self.kid((objects, overlay), kid)?;
            let below = ((id, &widget), reached.level.saturating_add(1), under);
            self.add_widget((objects, overlay), below, names.as_deref_mut())?;
            if options.is_some() {
                positional = positional && placed((objects, overlay), &widget, at)?;
            }
        }
        let cut = options.filter(|_| !positional);
        if cut.is_some() {
            self.mark(CUT);
        }
        Ok(cut)
    }

    /// Adds the node at `place` and its ancestors to `places`, charged, but those there.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn climb(
        &self,
        place: u32,
        (places, charge): (&mut BTreeSet<u32>, &mut Charge<'_>),
        operation: &'static str,
    ) -> Result<(), PdfError> {
        let mut at = place;
        while let Some(node) = self.node(at).filter(|_| !places.contains(&at)) {
            charge.take(mapped::<u32, ()>(1), operation)?;
            let _new: bool = places.insert(at);
            at = node.parent;
        }
        Ok(())
    }

    /// Adds what is under the widgets that have kids, but what is above it: an object under several
    /// once under each, within the work and memory allowed; the fonts their `DA`s name to `names`
    /// (ISO 32000-2:2020, 12.7.4.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] for nesting past the depth limit or out of work; as [`Self::add_widget`].
    fn descend(
        &mut self,
        (objects, overlay): (Objects<'_>, &Overlay),
        mut names: Option<&mut Names<'_>>,
    ) -> Result<(), Fault> {
        let operation = objects.operation();
        let depth = usize::try_from(objects.depth_limit()).unwrap_or(usize::MAX);
        let mut next = 0;
        while let Some(inner) = self.inner.get_mut(next) {
            let (level, place, held) = (inner.level, inner.place, inner.node.take());
            if level > depth {
                let error = PdfError::new(ErrorCode::LimitExceeded, operation);
                return Err(Fault::Tree(error));
            }
            let Some(&widget) = self.widgets.get(index(place)) else {
                break;
            };
            let fixed = held.is_some();
            let mut node = match held {
                Some(found) => found,
                None => overlay.resolve(objects, widget.id)?,
            };
            let under = Widget {
                marks: widget.marks & (SIGNATURE | SIGNED),
                up: place,
                ..widget
            };
            let kids = if let Object::Array(items) = overlay.entry(objects, &node, b"Kids")? {
                items
            } else {
                Vec::new()
            };
            let path = self.path(place);
            spend(objects, u64::from(count(path.len())))?;
            for kid in &kids {
                let (id, read) = self.kid((objects, overlay), kid)?;
                if id.number != 0 && path.binary_search(&id.number).is_ok() {
                    spend(objects, 1)?;
                    if let Some(found) = self.widgets.get_mut(index(place)) {
                        found.marks |= REMADE;
                    }
                    continue;
                }
                let kid_under = ((id, &read), level.saturating_add(1), under);
                self.add_widget((objects, overlay), kid_under, names.as_deref_mut())?;
            }
            if fixed || kids.len() > MANY {
                node.set(b"Kids", None);
                if !fixed {
                    self.held.take(node.held(), operation)?;
                }
                if let Some(found) = self.inner.get_mut(next) {
                    found.node = Some(node);
                }
            }
            next = next.saturating_add(1);
        }
        self.entries.sort_unstable();
        self.aliases.sort_unstable_by_key(|entry| entry.0.number);
        self.aliases.dedup();
        Ok(())
    }

    /// The dictionary of the node at `place` of the document of `objects` and `overlay`, one of
    /// many kids without them.
    ///
    /// # Errors
    ///
    /// As [`Overlay::resolve`]: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once the document changed.
    fn field(
        &self,
        (objects, overlay): (Objects<'_>, &Overlay),
        place: u32,
    ) -> Result<Object, PdfError> {
        match (self.held(place), self.node(place)) {
            (Some(found), _) => Ok(found.node.clone()),
            (None, Some(node)) => overlay.resolve(objects, node.id),
            (None, None) => Ok(Object::Null),
        }
    }

    /// Adds the form fields of the document of `objects` and `overlay`, and what their form gives
    /// them; their names and those of the fonts their `DA`s name to `names`. One that is a
    /// dictionary among others that are references, or a reference to one to it, is refused, or with
    /// `allow_loss` left out.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LossRefused`] as above; as [`walk`], [`Self::add`] and [`Self::descend`]: [`ErrorCode::Malformed`] for a damaged object or, under strict, a field reached twice, [`ErrorCode::LimitExceeded`] for nesting past the depth limit, past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once the document changed.
    fn fill(
        &mut self,
        (objects, overlay): (Objects<'_>, &Overlay),
        mut names: Option<&mut Names<'_>>,
        allow_loss: bool,
    ) -> Result<(), Fault> {
        let operation = objects.operation();
        let form = acro_form(objects, overlay)?;
        let mut each =
            |reached: &Reached<'_>| self.add((objects, overlay), reached, names.as_deref_mut());
        let mut passed = |item: &Object| {
            if !allow_loss && matches!(*item, Object::Dictionary(_) | Object::Reference(_)) {
                return Err(PdfError::new(ErrorCode::LossRefused, operation));
            }
            Ok(())
        };
        walk((objects, overlay), &form, false, &mut each, &mut passed)?;
        if self.nodes.is_empty() {
            return Ok(());
        }
        self.entries.sort_unstable();
        self.direct = count(self.widgets.len());
        self.descend((objects, overlay), names)?;
        self.void();
        for key in [b"DA".as_slice(), b"DR", b"Q"] {
            if let Some(value) = form.get(key) {
                self.held.take(value.held(), operation)?;
                self.form.push((key.to_vec(), value));
            }
        }
        self.needed = matches!(
            lenient(objects, overlay.entry(objects, &form, b"NeedAppearances"))?,
            Object::Boolean(true)
        );
        if let Object::Array(items) = lenient(objects, overlay.entry(objects, &form, b"CO"))? {
            for (item, at) in items.iter().zip(0..) {
                spend(objects, 1)?;
                if let Object::Reference(id) = *item
                    && let Some(place) = coded(&self.entries, id.number)
                        .next()
                        .filter(|&place| self.is(place, TERMINAL))
                {
                    self.held.reserve(&mut self.order, 1, operation)?;
                    self.order.push((place, at));
                }
            }
            self.order.sort_unstable();
        }
        Ok(())
    }

    /// The entries of the form that its fields take to another document, but its `Fields` and `CO`
    /// (ISO 32000-2:2020, 12.7.3).
    pub(crate) fn form(&self) -> Dictionary {
        let mut form = self.form.clone();
        if self.needed {
            form.push((b"NeedAppearances".to_vec(), Object::Boolean(true)));
        }
        form
    }

    /// The node at `place`, where held without its kids.
    fn held(&self, place: u32) -> Option<&Many> {
        let at = self.many.partition_point(|entry| entry.place < place);
        self.many.get(at).filter(|entry| entry.place == place)
    }

    /// Whether object `number` is a node or widget.
    pub(crate) fn holds(&self, number: u32) -> bool {
        coded(&self.entries, number).next().is_some()
    }

    /// The value of `key` the node at `place`, of dictionary `own` where given, or else its nearest
    /// ancestor marked `mark`, which those with one are, gives, resolved; null for none
    /// (ISO 32000-2:2020, 12.7.4.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] out of work; as [`Self::field`].
    fn inherited(
        &self,
        (objects, overlay): (Objects<'_>, &Overlay),
        (place, own): (u32, Option<&Object>),
        (mark, key): (u16, &[u8]),
    ) -> Result<Object, PdfError> {
        let Some(at) = self.nearest(objects, place, mark)? else {
            return Ok(Object::Null);
        };
        match own.filter(|_| at == place) {
            Some(found) => overlay.entry(objects, found, key),
            None => overlay.entry(objects, &self.field((objects, overlay), at)?, key),
        }
    }

    /// The widget at `place`, where it has kids.
    fn inner(&self, place: u32) -> Option<&Inner> {
        let at = self.inner.partition_point(|entry| entry.place < place);
        self.inner.get(at).filter(|entry| entry.place == place)
    }

    /// Whether the node at `place` has `mark`.
    fn is(&self, place: u32, mark: u16) -> bool {
        self.marks(place) & mark != 0
    }

    /// The object that `kid`, of the document of `objects` and `overlay`, ends at, number 0 for none,
    /// and its dictionary (ISO 32000-2:2020, 7.3.10).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget; as [`Overlay::ended`].
    fn kid(
        &mut self,
        (objects, overlay): (Objects<'_>, &Overlay),
        kid: &Object,
    ) -> Result<(ObjectId, Object), PdfError> {
        let (node, end) = overlay.ended(objects, kid.clone())?;
        let Object::Reference(own) = *kid else {
            return Ok((ObjectId::default(), node));
        };
        let id = end.unwrap_or(own);
        if id != own {
            self.held
                .reserve(&mut self.aliases, 1, objects.operation())?;
            self.aliases.push((own, id));
        }
        Ok((id, node))
    }

    /// The kid at `place`, where it is no object and has no kids.
    fn loose(&self, place: u32) -> Option<&Object> {
        let at = self.loose.partition_point(|entry| entry.0 < place);
        self.loose
            .get(at)
            .filter(|entry| entry.0 == place)
            .map(|entry| &entry.1)
    }

    /// Marks the last node `mark`.
    fn mark(&mut self, mark: u16) {
        if let Some(node) = self.nodes.last_mut() {
            node.marks |= mark;
        }
    }

    /// The marks of the node at `place`.
    fn marks(&self, place: u32) -> u16 {
        self.node(place).map_or(0, |node| node.marks)
    }

    /// The node at `place` or its nearest ancestor marked `mark`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] out of work.
    fn nearest(
        &self,
        objects: Objects<'_>,
        place: u32,
        mark: u16,
    ) -> Result<Option<u32>, PdfError> {
        let mut at = place;
        while let Some(node) = self.node(at) {
            spend(objects, 1)?;
            if node.marks & mark != 0 {
                return Ok(Some(at));
            }
            at = node.parent;
        }
        Ok(None)
    }

    /// The node at `place`.
    fn node(&self, place: u32) -> Option<Node> {
        self.nodes.get(index(place)).copied()
    }

    /// The `Opt` of the field at `place`, inherited.
    ///
    /// # Errors
    ///
    /// As [`Self::inherited`].
    fn options(
        &self,
        reading: (Objects<'_>, &Overlay),
        place: u32,
    ) -> Result<Vec<Object>, PdfError> {
        Ok(
            match self.inherited(reading, (place, None), (OPTED, b"Opt"))? {
                Object::Array(items) => items,
                Object::Boolean(_)
                | Object::Dictionary(_)
                | Object::Integer(_)
                | Object::Name(_)
                | Object::Null
                | Object::Real(_)
                | Object::Reference(_)
                | Object::Stream(..)
                | Object::String(_) => Vec::new(),
            },
        )
    }

    /// The numbers of the widget at `place` and of what it is under, as many as its level, sorted.
    fn path(&self, place: u32) -> Vec<u32> {
        let (mut path, mut up, mut field) = (Vec::new(), place, TOP);
        while let Some(widget) = self.widgets.get(index(up)) {
            path.push(widget.id.number);
            (up, field) = (widget.up, widget.field);
        }
        while let Some(node) = self.node(field) {
            path.push(node.id.number);
            field = node.parent;
        }
        path.sort_unstable();
        path
    }

    /// The places of the widgets that are kids of the node at `place`, or itself.
    fn range(&self, place: u32) -> Range<u32> {
        let first = |at: u32| self.node(at).map_or(self.direct, |node| node.first);
        first(place)..first(place.saturating_add(1))
    }

    /// The form fields of the document of `unbounded` and `overlay`, taken from the memory budget
    /// of `store`'s document, within the work [`Document::fields`](crate::document::Document::fields)
    /// may take; none without any or, with `allow_loss`, where they cannot be read. Their names and
    /// those of the fonts their `DA`s name are added to `names`, where given.
    ///
    /// # Errors
    ///
    /// As [`Self::fill`], without `allow_loss` as [`Fault::refused`]; with it none for what cannot be read.
    pub(crate) fn read(
        (unbounded, overlay, store): (Objects<'_>, &Overlay, &Arc<Store>),
        names: Option<&mut Names<'_>>,
        allow_loss: bool,
    ) -> Result<Option<Self>, PdfError> {
        let operation = unbounded.operation();
        let mut tree = Self {
            aliases: Vec::new(),
            direct: 0,
            entries: Vec::new(),
            form: Dictionary::new(),
            held: store.hold(0, operation)?,
            inner: Vec::new(),
            loose: Vec::new(),
            many: Vec::new(),
            needed: false,
            nodes: Vec::new(),
            order: Vec::new(),
            widgets: Vec::new(),
        };
        let read = limited(unbounded, |objects| {
            let read = tree.fill((objects, overlay), names, allow_loss);
            legible(objects, allow_loss, read)
        })
        .map_err(|fault| fault.refused(allow_loss))?;
        Ok(read.and_then(|()| (!tree.nodes.is_empty()).then_some(tree)))
    }

    /// The places of the widgets under that at `place`.
    fn under(&self, place: u32) -> Range<u32> {
        let below = self.widgets.get(index(self.direct)..).unwrap_or_default();
        let first = |up: u32| {
            let before = below.partition_point(|widget| widget.up < up);
            self.direct.saturating_add(count(before))
        };
        first(place)..first(place.saturating_add(1))
    }

    /// Whether the field at `place` inherits a `V` other than null, which is as none; each is read
    /// once (ISO 32000-2:2020, 7.3.7).
    ///
    /// # Errors
    ///
    /// As [`Self::inherited`].
    fn valued(
        &mut self,
        (objects, overlay): (Objects<'_>, &Overlay),
        place: u32,
    ) -> Result<bool, PdfError> {
        while let Some(holder) = self.nearest(objects, place, VALUED)? {
            if self.is(holder, GIVEN) {
                return Ok(true);
            }
            let value = self.inherited((objects, overlay), (holder, None), (VALUED, b"V"));
            // One that cannot be read may sign.
            let given = !matches!(readable(objects, value)?, Some(Object::Null));
            if let Some(node) = self.nodes.get_mut(index(holder)) {
                node.marks ^= if given { GIVEN } else { VALUED };
            }
        }
        Ok(false)
    }

    /// Marks each node and widget of an object marked [`VOID`] so, as one not under a signature field
    /// is not (ISO 32000-2:2020, 7.3.7).
    fn void(&mut self) {
        let (nodes, widgets) = (&mut self.nodes, &mut self.widgets);
        for same in self.entries.chunk_by(|before, after| before.0 == after.0) {
            let mut void = 0;
            for mark in [false, true] {
                for &(_, code) in same {
                    let marks = if code & WIDGET == 0 {
                        nodes.get_mut(index(code)).map(|found| &mut found.marks)
                    } else {
                        widgets
                            .get_mut(index(code & !WIDGET))
                            .map(|found| &mut found.marks)
                    };
                    if let Some(found) = marks {
                        void |= *found & VOID;
                        *found |= if mark { void } else { 0 };
                    }
                }
            }
        }
    }

    /// The place of the widget that `code`, of an entry, is.
    fn widget(&self, code: u32) -> Option<u32> {
        self.node(code).map_or(Some(code & !WIDGET), |node| {
            (node.marks & MERGED != 0).then_some(node.first)
        })
    }
}

/// A field's widget, or a kid that other widgets are under.
#[derive(Clone, Copy, Debug)]
struct Widget {
    /// Its field's place.
    field: u32,
    /// Its object; number 0 for a kid that is no reference.
    id: ObjectId,
    /// Its marks.
    marks: u16,
    /// The place of the widget it is a kid of, or [`TOP`].
    up: u32,
}

/// The second of each of `entries`, sorted, whose first is `key`.
fn coded(entries: &[(u32, u32)], key: u32) -> impl Iterator<Item = u32> + '_ {
    let from = entries.partition_point(|entry| entry.0 < key);
    entries
        .iter()
        .skip(from)
        .take_while(move |entry| entry.0 == key)
        .map(|entry| entry.1)
}

/// `length` as a count or place.
fn count(length: usize) -> u32 {
    u32::try_from(length).unwrap_or(u32::MAX)
}

/// The object at the end of `id` in `aliases`; `id` where not in them.
fn end(aliases: &Aliases, id: ObjectId) -> ObjectId {
    let at = aliases.partition_point(|entry| entry.0.number < id.number);
    aliases
        .get(at)
        .filter(|entry| entry.0 == id)
        .map_or(id, |entry| entry.1)
}

/// `place` as an index.
fn index(place: u32) -> usize {
    usize::try_from(place).unwrap_or(usize::MAX)
}

/// What `read`, of a form through `objects`, gives; none, with `allow_loss`, for one that cannot be
/// read.
///
/// # Errors
///
/// `read`'s; with `allow_loss` only for a tree that loops or is nested too deep, or as [`readable`].
pub(crate) fn legible<T>(
    objects: Objects<'_>,
    allow_loss: bool,
    read: Result<T, impl Into<Fault>>,
) -> Result<Option<T>, Fault> {
    match read.map_err(Into::into) {
        Err(Fault::Read(error)) if allow_loss => Ok(readable(objects, Err(error))?),
        found => found.map(Some),
    }
}

/// [`readable`], null for none.
///
/// # Errors
///
/// As [`readable`].
pub(crate) fn lenient(
    objects: Objects<'_>,
    read: Result<Object, PdfError>,
) -> Result<Object, PdfError> {
    readable(objects, read).map(|found| found.unwrap_or(Object::Null))
}

/// Fails where the `T` of `node`, a field or kid of the document of `objects` and `overlay`, cannot
/// be read, as a save does (ISO 32000-2:2020, 12.7.4.2).
///
/// # Errors
///
/// Reading, as [`Overlay::direct`].
fn named((objects, overlay): (Objects<'_>, &Overlay), node: &Object) -> Result<(), PdfError> {
    if let Some(&Object::Reference(id)) = node.find(b"T") {
        let _name: Object = overlay.direct(objects, Object::Reference(id))?;
    }
    Ok(())
}

/// Whether the on states of `widget`, of the document of `objects` and `overlay`, are `at` alone
/// (ISO 32000-2:2020, 12.7.5.2.3).
///
/// # Errors
///
/// As [`Overlay::direct`]: [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once the document changed.
fn placed(
    (objects, overlay): (Objects<'_>, &Overlay),
    widget: &Object,
    at: usize,
) -> Result<bool, PdfError> {
    let appearances = lenient(objects, overlay.entry(objects, widget, b"AP"))?;
    let Object::Dictionary(states) = lenient(objects, overlay.entry(objects, &appearances, b"N"))?
    else {
        return Ok(false);
    };
    let (mut on, name) = (false, at.to_string().into_bytes());
    for state in states.iter().filter(|entry| entry.0 != b"Off") {
        if state.0 != name {
            return Ok(false);
        }
        on = true;
    }
    Ok(on)
}

/// What `read`, of `objects`, gives; none for an object that cannot be read, as
/// [`Document::fields`](crate::document::Document::fields) fails on none it does not list.
///
/// # Errors
///
/// `read`'s where the source fails, memory or work runs out or the document changed.
pub(crate) fn readable<T>(
    objects: Objects<'_>,
    read: Result<T, PdfError>,
) -> Result<Option<T>, PdfError> {
    match read {
        Err(error)
            if matches!(
                error.code,
                ErrorCode::LimitExceeded | ErrorCode::Malformed | ErrorCode::Unsupported
            ) && !objects.work().is_some_and(Meter::exhausted) =>
        {
            Ok(None)
        }
        found => found.map(Some),
    }
}

/// The marks [`SIGNATURE`], [`SIGNED`] and [`VOID`] of `own`, a field or widget of the document of
/// `objects` and `overlay`.
///
/// It is under one of marks `above`, or a signature field where `signs`; a `V` other than null signs
/// it (ISO 32000-2:2020, 7.3.7, 12.7.4.1, 12.7.5.5).
///
/// # Errors
///
/// As [`readable`].
fn signing(
    (objects, overlay): (Objects<'_>, &Overlay),
    own: &Object,
    (above, signs): (u16, bool),
) -> Result<u16, PdfError> {
    let mut marks = above & (SIGNATURE | SIGNED);
    if let Some(Object::Name(kind)) = own.get(b"FT") {
        marks &= !SIGNATURE;
        marks |= if kind == b"Sig" { SIGNATURE } else { 0 };
    }
    marks |= if signs { SIGNATURE } else { 0 };
    if marks & SIGNATURE != 0
        && let Some(value) = own
            .get(b"V")
            .filter(|found| !matches!(*found, Object::Null))
    {
        // One that cannot be read may sign.
        let read = readable(objects, overlay.direct(objects, value))?;
        marks |= if matches!(read, Some(Object::Null)) {
            VOID
        } else {
            SIGNED
        };
    }
    Ok(marks)
}
