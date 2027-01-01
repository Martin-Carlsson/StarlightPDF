//! The form fields that pages split off or inserted elsewhere keep (ISO 32000-2:2020, 12.7).
//!
//! The source's field tree is walked once. What a part or a copy keeps of it is a few bytes a field
//! and widget; its fields are rewritten as read.

pub(crate) mod fit;

use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use core::ops::Range;

use crate::forms::{FieldKind, Reached, acro_form, limited, walk};
use crate::limits::{Charge, mapped, reserved};
use crate::objects::ObjectId;
use crate::overlay::{Dictionary, Object, Overlay};
use crate::signatures::holds_signed;
use crate::store::{Held, Meter, Objects, Store};
use crate::used::spend;
use crate::{ErrorCode, PdfError};

use fit::Names;

/// The mark of a field whose `Opt` loses the entries of the widgets it loses.
const CUT: u8 = 1;

/// The mark of a node whose `V` was read and is not null.
const GIVEN: u8 = 1 << 7;

/// The kids past which a node is held without them, so that no part reads all of them.
const MANY: usize = 64;

/// The mark of a field that is its own widget.
const MERGED: u8 = 1 << 1;

/// The mark of a node with an `Opt` of its own.
const OPTED: u8 = 1 << 2;

/// The mark of a node whose type, as a save reads it, is `Sig`.
const SIGNATURE: u8 = 1 << 3;

/// The mark of a signed node and those under it.
const SIGNED: u8 = 1 << 4;

/// The mark of a terminal field.
const TERMINAL: u8 = 1 << 5;

/// The parent of a top-level field.
const TOP: u32 = u32::MAX;

/// The mark of a node with a `V` of its own.
const VALUED: u8 = 1 << 6;

/// The mark of a widget in an entry, beside a node's place.
const WIDGET: u32 = 1 << 31;

/// The fields and widgets of a [`Tree`] that a part or a copy keeps.
#[derive(Debug)]
pub(crate) struct Carried {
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
    /// Gives `field`, object `number`, its parent where kept, none at the top: a widget its field
    /// (ISO 32000-2:2020, 12.7.4.1).
    pub(crate) fn adopt(&self, number: u32, field: &mut Object) {
        let Some(code) = coded(&self.numbers, number).last() else {
            return;
        };
        let parent = self.tree.node(code).map_or_else(
            || {
                let widget = self.tree.widgets.get(index(code & !WIDGET));
                widget.map(|found| found.field)
            },
            |node| Some(node.parent),
        );
        let up = parent.and_then(|place| self.tree.node(place));
        field.set(b"Parent", up.map(|node| Object::Reference(node.id)));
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

    /// Keeps of `tree` the fields that are or have a widget among `listed`, the numbers of its
    /// objects that the pages kept list, sorted, each once, or, `whole`, every field, and their
    /// ancestors; a signed one, or a field's kid not listed that has kids, which may hide a widget,
    /// is refused, or with `allow_loss` left out (ISO 32000-2:2020, 12.7.4.1, 12.7.5.5).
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
        let mut deep = 0_u32;
        for at in all(tree.widgets.len()).chain(on_pages().filter_map(|code| tree.widget(code))) {
            let Some(widget) = tree.widgets.get(index(at)) else {
                continue;
            };
            deep = deep.saturating_add(u32::from(widget.deep));
            if widget.signed || tree.is(widget.field, SIGNED) {
                signed = true;
                continue;
            }
            held.reserve(&mut widgets, 1, operation)?;
            widgets.push(at);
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
        if (signed || deep < tree.deep) && !allow_loss {
            return Err(PdfError::new(ErrorCode::LossRefused, operation));
        }
        widgets.sort_unstable();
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
        // An object is one node at most, and a widget of the first field that lists it.
        numbers.dedup_by_key(|entry| (entry.0, entry.1 & WIDGET));
        let left = |number: u32| coded(&numbers, number).next().is_none();
        held.reserve(
            &mut shown,
            listed.iter().filter(|&&number| left(number)).count(),
            operation,
        )?;
        shown.extend(listed.iter().filter(|&&number| left(number)));
        Ok(Self {
            kids: (kids, held),
            numbers,
            shown,
            tree: Arc::clone(tree),
            widgets,
        })
    }

    /// Object `number` of the document of `objects` and `overlay`, as `raw` reads it: a node with
    /// the kids kept alone, and where it loses a widget, the `Opt` entries of the others
    /// (ISO 32000-2:2020, 12.7.4.1, 12.7.5.2.3, 12.7.5.2.4).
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
        let Some((place, node)) = self
            .place(number)
            .and_then(|place| Some((place, tree.node(place)?)))
        else {
            return raw();
        };
        let all = tree.range(place);
        let from = self.widgets.partition_point(|&at| at < all.start);
        let until = self.widgets.partition_point(|&at| at < all.end);
        let widgets = self.widgets.get(from..until).unwrap_or_default();
        if node.marks & TERMINAL != 0
            && (node.marks & MERGED != 0 || widgets.len() == ExactSizeIterator::len(&all))
        {
            return raw();
        }
        let held = tree.held(place);
        let found = match held {
            Some(found) => Some((node.id.generation, found.node.clone())),
            None => raw()?,
        };
        let Some((generation, mut field)) = found else {
            return Ok(None);
        };
        let kids = if node.marks & TERMINAL == 0 {
            self.below(place)
                .filter_map(|kid| tree.node(kid))
                .map(|kid| Object::Reference(kid.id))
                .collect()
        } else {
            widgets
                .iter()
                .filter_map(|&at| tree.widgets.get(index(at)))
                .filter(|widget| widget.id.number != 0)
                .map(|widget| Object::Reference(widget.id))
                .collect()
        };
        field.set(b"Kids", Some(Object::Array(kids)));
        if node.marks & CUT != 0 {
            let read;
            let options = if let Some(options) = held.and_then(|many| many.options.as_ref()) {
                options
            } else {
                read = tree.options((objects, overlay), place)?;
                &read
            };
            let left = widgets
                .iter()
                .filter_map(|&at| options.get(index(at.saturating_sub(all.start))))
                .cloned()
                .collect();
            field.set(b"Opt", Some(Object::Array(left)));
        }
        Ok(Some((generation, field)))
    }

    /// The number of each object kept, some twice, and whether it is a field that no page lists as
    /// its widget.
    pub(crate) fn objects(&self) -> impl Iterator<Item = (u32, bool)> + '_ {
        self.numbers.iter().map(|entry| {
            let node = self.tree.node(entry.1);
            (entry.0, node.is_some_and(|found| found.marks & MERGED == 0))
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
    marks: u8,
    /// Its parent's place, or [`TOP`].
    parent: u32,
}

/// A document's form fields and the pages that list them.
#[derive(Debug)]
pub(crate) struct Source {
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
        Carried::new((&self.tree, store), &numbers, flags, operation)
    }

    /// The fields `tree` and the pages that list them, of `owners`, a
    /// [`part::Owners`](crate::part::Owners).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget of `store`'s document.
    pub(crate) fn new(
        tree: Arc<Tree>,
        owners: &[(u32, u32)],
        store: &Arc<Store>,
        operation: &'static str,
    ) -> Result<Self, PdfError> {
        let (mut held, mut listed) = (store.hold(0, operation)?, Vec::new());
        for &(number, page) in owners {
            if tree.holds(number) {
                held.reserve(&mut listed, 1, operation)?;
                listed.push((page, number));
            }
        }
        listed.sort_unstable();
        Ok(Self {
            listed: (listed, held),
            tree,
        })
    }
}

/// A document's field tree as [`walk`] reaches it, a few bytes a field and widget
/// (ISO 32000-2:2020, 12.7.3, 12.7.4.1).
#[derive(Debug)]
pub(crate) struct Tree {
    /// How many of the widgets have `Kids`.
    deep: u32,
    /// Each object by number, a node by its place, a widget by its with [`WIDGET`], ascending.
    entries: Vec<(u32, u32)>,
    /// The form's `DA`, `DR` and `Q`, as written.
    form: Dictionary,
    /// What these take of the memory budget.
    held: Held,
    /// The nodes of more than [`MANY`] kids, by place.
    many: Vec<Many>,
    /// Whether the form's `NeedAppearances` is true.
    needed: bool,
    /// The nodes, in tree order, each after its parent.
    nodes: Vec<Node>,
    /// Each terminal field of the form's `CO`, by place, and where it is there, ascending.
    order: Vec<(u32, u32)>,
    /// The widgets, each field's in the order of its `Kids`, one per kid.
    widgets: Vec<Widget>,
}

impl Tree {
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
        let mut marks = above & (SIGNATURE | SIGNED);
        if let Some(Object::Name(kind)) = own.get(b"FT") {
            marks &= !SIGNATURE;
            marks |= if kind == b"Sig" { SIGNATURE } else { 0 };
        }
        let value = own.get(b"V");
        for (holds, mark) in [
            (reached.terminal, TERMINAL),
            (reached.kids.is_none(), MERGED),
            (own.get(b"Opt").is_some(), OPTED),
            (value.is_some(), VALUED),
        ] {
            marks |= if holds { mark } else { 0 };
        }
        // As a save finds a signature, then as signing does.
        if marks & SIGNATURE != 0 && value.is_some_and(|found| !matches!(found, Object::Null)) {
            marks |= SIGNED;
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
            && reached.kind == Some(FieldKind::Signature)
            && self.valued((objects, overlay), (place, own))?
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
                deep: false,
                field: place,
                id: reached.id,
                signed: false,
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
        let signature = self.is(place, SIGNATURE);
        let mut positional = true;
        self.held
            .reserve(&mut self.widgets, kids.len(), operation)?;
        self.held
            .reserve(&mut self.entries, kids.len(), operation)?;
        for (at, kid) in kids.iter().enumerate() {
            spend(objects, 1)?;
            let widget = lenient(objects, overlay.direct(objects, kid.clone()))?;
            if options.is_some() {
                positional = positional && placed((objects, overlay), &widget, at)?;
            }
            if let Some(found) = names.as_deref_mut() {
                found.fonts.name((objects, overlay), &widget)?;
            }
            let id = if let Object::Reference(id) = *kid {
                self.entries
                    .push((id.number, count(self.widgets.len()) | WIDGET));
                id
            } else {
                ObjectId {
                    generation: 0,
                    number: 0,
                }
            };
            // `Kids` that cannot be read may hold some.
            let below = readable(objects, overlay.entry(objects, &widget, b"Kids"))?;
            let deep = !matches!(below, Some(Object::Null));
            self.deep = self.deep.saturating_add(u32::from(deep));
            self.widgets.push(Widget {
                deep,
                field: place,
                id,
                signed: holds_signed(objects, overlay, widget, signature)?,
            });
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
        (mark, key): (u8, &[u8]),
    ) -> Result<Object, PdfError> {
        let Some(at) = self.nearest(objects, place, mark)? else {
            return Ok(Object::Null);
        };
        match own.filter(|_| at == place) {
            Some(found) => overlay.entry(objects, found, key),
            None => overlay.entry(objects, &self.field((objects, overlay), at)?, key),
        }
    }

    /// Whether the node at `place` has `mark`.
    fn is(&self, place: u32, mark: u8) -> bool {
        self.node(place).is_some_and(|node| node.marks & mark != 0)
    }

    /// Has no field kept, as were each signed.
    pub(crate) fn lose(&mut self) {
        for node in &mut self.nodes {
            node.marks |= SIGNED;
        }
    }

    /// Marks the last node `mark`.
    fn mark(&mut self, mark: u8) {
        if let Some(node) = self.nodes.last_mut() {
            node.marks |= mark;
        }
    }

    /// The node at `place` or its nearest ancestor marked `mark`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] out of work.
    fn nearest(&self, objects: Objects<'_>, place: u32, mark: u8) -> Result<Option<u32>, PdfError> {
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

    /// The places of the widgets of the node at `place`.
    fn range(&self, place: u32) -> Range<u32> {
        let first = |at: u32| {
            self.node(at)
                .map_or_else(|| count(self.widgets.len()), |node| node.first)
        };
        first(place)..first(place.saturating_add(1))
    }

    /// The form fields of the document of `unbounded` and `overlay`, taken from the memory budget
    /// of `store`'s document, within the work [`Document::fields`](crate::document::Document::fields)
    /// may take; none without any. Their names and those of the fonts their `DA`s name are added to
    /// `names`, where given.
    ///
    /// # Errors
    ///
    /// As [`walk`]: [`ErrorCode::Malformed`] for a damaged object or, under strict, a field reached twice, [`ErrorCode::LimitExceeded`] for nesting past the depth limit, past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn read(
        (unbounded, overlay, store): (Objects<'_>, &Overlay, &Arc<Store>),
        mut names: Option<&mut Names<'_>>,
    ) -> Result<Option<Self>, PdfError> {
        let operation = unbounded.operation();
        let mut tree = Self {
            deep: 0,
            entries: Vec::new(),
            form: Dictionary::new(),
            held: store.hold(0, operation)?,
            many: Vec::new(),
            needed: false,
            nodes: Vec::new(),
            order: Vec::new(),
            widgets: Vec::new(),
        };
        limited(unbounded, |objects| {
            let form = acro_form(objects, overlay)?;
            walk((objects, overlay), &form, false, &mut |reached| {
                tree.add((objects, overlay), reached, names.as_deref_mut())
            })?;
            if tree.nodes.is_empty() {
                return Ok(None);
            }
            tree.entries.sort_unstable();
            for key in [b"DA".as_slice(), b"DR", b"Q"] {
                if let Some(value) = form.get(key) {
                    tree.held.take(value.held(), operation)?;
                    tree.form.push((key.to_vec(), value));
                }
            }
            tree.needed = matches!(
                lenient(objects, overlay.entry(objects, &form, b"NeedAppearances"))?,
                Object::Boolean(true)
            );
            if let Object::Array(items) = lenient(objects, overlay.entry(objects, &form, b"CO"))? {
                for (item, at) in items.iter().zip(0..) {
                    spend(objects, 1)?;
                    if let Object::Reference(id) = *item
                        && let Some(place) = coded(&tree.entries, id.number)
                            .next()
                            .filter(|&place| tree.is(place, TERMINAL))
                    {
                        tree.held.reserve(&mut tree.order, 1, operation)?;
                        tree.order.push((place, at));
                    }
                }
                tree.order.sort_unstable();
            }
            Ok(Some(tree))
        })
    }

    /// Whether the field at `place`, of dictionary `own`, has a `V`, inherited, other than null; an
    /// ancestor's is read once.
    ///
    /// # Errors
    ///
    /// As [`Self::inherited`].
    fn valued(
        &mut self,
        (objects, overlay): (Objects<'_>, &Overlay),
        (place, own): (u32, &Object),
    ) -> Result<bool, PdfError> {
        let Some(holder) = self.nearest(objects, place, VALUED)? else {
            return Ok(false);
        };
        if self.is(holder, GIVEN) {
            return Ok(true);
        }
        let value = self.inherited((objects, overlay), (place, Some(own)), (VALUED, b"V"));
        // One that cannot be read may sign.
        let given = !matches!(readable(objects, value)?, Some(Object::Null));
        if given && let Some(node) = self.nodes.get_mut(index(holder)) {
            node.marks |= GIVEN;
        }
        Ok(given)
    }

    /// The place of the widget that `code`, of an entry, is.
    fn widget(&self, code: u32) -> Option<u32> {
        self.node(code).map_or(Some(code & !WIDGET), |node| {
            (node.marks & MERGED != 0).then_some(node.first)
        })
    }
}

/// A field's widget.
#[derive(Debug)]
struct Widget {
    /// Whether it is a kid with `Kids` of its own.
    deep: bool,
    /// Its field's place.
    field: u32,
    /// Its object; number 0 for a kid that is no reference.
    id: ObjectId,
    /// Whether it or a kid under it is signed.
    signed: bool,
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

/// `place` as an index.
fn index(place: u32) -> usize {
    usize::try_from(place).unwrap_or(usize::MAX)
}

/// [`readable`], null for none.
///
/// # Errors
///
/// As [`readable`].
fn lenient(objects: Objects<'_>, read: Result<Object, PdfError>) -> Result<Object, PdfError> {
    readable(objects, read).map(|found| found.unwrap_or(Object::Null))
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
fn readable(
    objects: Objects<'_>,
    read: Result<Object, PdfError>,
) -> Result<Option<Object>, PdfError> {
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
