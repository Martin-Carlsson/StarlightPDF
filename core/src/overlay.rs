//! A document's changed and added objects, held in memory over its source (ISO 32000-2:2020, 7.3).

#[cfg(feature = "rendering")]
pub(crate) mod fonts;

use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use alloc::sync::Arc;
use core::fmt::Debug;
use core::mem::{replace, take};
use core::ops::Deref;
use core::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

#[cfg(feature = "rendering")]
use crate::embedding::Added;
use crate::forms::Shared;
use crate::input;
use crate::insert::Import;
use crate::limits::{mapped, reserved};
use crate::object_stream::Sequences;
use crate::objects::{ObjectId, XrefKind};
use crate::page::tree::Cursor;
#[cfg(feature = "rendering")]
use crate::page::tree::Scans;
use crate::page::{Ladders, Stop};
use crate::part::Pages;
use crate::pull::Pull;
use crate::store::{Counted, Held, Objects, Store};
#[cfg(feature = "rendering")]
use crate::syntax::Value;
use crate::syntax::{write_name, write_real, write_string};
use crate::{ErrorCode, PdfError};

/// The page tree nodes an overlay keeps read (see [`Overlay::kept_node`]).
const NODES: usize = 8;

/// What a change that may touch the page tree adds to [`Edits::changes`]: past that many others
/// between two, one more counts as touching it, which only drops what is kept.
const TOUCH: u64 = 1 << 24;

/// Bytes a page tree walk may read beyond [`WALK_PER_BYTE`] per byte of the files it reads:
/// 128 KiB.
const WALK_BEYOND: u64 = 0x2_0000;

/// Bytes a page tree walk may read per byte of the files it reads, beyond [`WALK_BEYOND`].
const WALK_PER_BYTE: u64 = 64;

/// A stream's data.
#[derive(Clone, Debug)]
pub(crate) enum Data {
    /// These bytes, shared, so a copy of the object copies none.
    Bytes(Arc<[u8]>),
    /// Written at save time.
    Produced(Arc<dyn Produce>),
    /// The stored bytes of the source's stream object, decrypted.
    Stored(ObjectId),
}

/// A dictionary's entries, in order, each key once.
pub(crate) type Dictionary = Vec<(Vec<u8>, Object)>;

/// The overlay's state.
#[derive(Debug)]
pub(crate) struct Edits {
    /// Changes made, which make [`Reading`]s from before them stale: [`TOUCH`] for each, 1 for one
    /// that leaves the page tree alone. One number, as each document holds its overlay.
    changes: u64,
    /// Whether each change counts as touching the page tree.
    every: bool,
    /// Boxed, as most documents have none and each holds its overlay.
    extra: Option<Box<Extra>>,
    /// The number the next added object gets.
    next: u32,
    /// Changed and added objects, by number: generation, value and the bytes cut from its room.
    objects: BTreeMap<u32, (u16, Object, u32)>,
    /// The entries paid for, those of `objects` and more to come, and the bytes of them, of what
    /// [`Overlay::pay`] paid for and of `extra`, taken from the memory budget; after both, so given
    /// back once they are freed.
    paid: (usize, Held),
    /// Content was redacted, which the source's bytes still hold.
    redacted: bool,
    /// The trailer's `Root` and `Info` entries, when changed; boxed, as most documents keep theirs.
    trailer: Option<Box<Dictionary>>,
}

impl Edits {
    /// As [`Overlay::add`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the last object number, [`ErrorCode::BudgetExceeded`]
    /// where its entry does not fit.
    fn add(&mut self, object: Object, operation: &'static str) -> Result<ObjectId, PdfError> {
        let number = self.next;
        let next = number
            .checked_add(1)
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, "Overlay::add"))?;
        // Entries rebuilt since the document was opened can hold an object under the number.
        let hides = number < self.paid.1.size();
        self.put(number, (0, object, 0), operation)?;
        self.next = next;
        if hides {
            self.touch();
        } else {
            self.leave();
        }
        Ok(ObjectId {
            generation: 0,
            number,
        })
    }

    /// The object [`Overlay::share`] added of `data`, unless since changed.
    fn copied(&self, data: &Arc<[u8]>) -> Option<ObjectId> {
        let (kept, id) = self.extra.as_deref()?.copies.get_key_value(data)?;
        matches!(
            self.objects.get(&id.number),
            Some(&(0, Object::Stream(_, ref found), _))
                if matches!(**found, Data::Bytes(ref held) if Arc::ptr_eq(held, kept))
        )
        .then_some(*id)
    }

    /// Object `number` as changed or added here, and its generation.
    fn edited(&self, number: u32) -> Option<(u16, Object)> {
        self.objects
            .get(&number)
            .map(|found| (found.0, found.1.clone()))
    }

    /// The fonts added, by name; none where there are none.
    #[cfg(feature = "rendering")]
    fn fonts(&self) -> Option<&BTreeMap<Arc<str>, Added>> {
        self.extra.as_deref().map(|extra| &extra.fonts)
    }

    /// The bytes the change here of object `number` held before its room was cut, as paid for.
    fn held(&self, number: u32) -> u64 {
        self.objects
            .get(&number)
            .map_or(0, |found| found.1.held().saturating_add(u64::from(found.2)))
    }

    /// The import that numbers object `number`, unless changed here.
    fn imported(&self, number: u32) -> Option<Arc<Import>> {
        if self.objects.contains_key(&number) {
            return None;
        }
        self.numbering(number).cloned()
    }

    /// Counts a change that leaves the page tree alone.
    const fn leave(&mut self) {
        self.changes = self.changes.wrapping_add(1);
    }

    /// The import that numbers object `number`.
    fn numbering(&self, number: u32) -> Option<&Arc<Import>> {
        let imports = &self.extra.as_deref()?.imports;
        let after = imports.partition_point(|import| import.base() <= number);
        imports
            .get(after.checked_sub(1)?)
            .filter(|import| import.holds(number))
    }

    /// Sets object `number` to `value`, its entry charged first where new.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where it does not fit.
    fn put(
        &mut self,
        number: u32,
        value: (u16, Object, u32),
        operation: &'static str,
    ) -> Result<(), PdfError> {
        if !self.objects.contains_key(&number) {
            self.room(1, operation)?;
        }
        let _old = self.objects.insert(number, value);
        Ok(())
    }

    /// Pays for `more` entries beside those of `objects`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where they do not fit.
    fn room(&mut self, more: usize, operation: &'static str) -> Result<(), PdfError> {
        let wanted = self.objects.len().saturating_add(more);
        if let Some(short) = wanted.checked_sub(self.paid.0).filter(|&short| short > 0) {
            self.paid
                .1
                .take(mapped::<u32, (u16, Object)>(short), operation)?;
            self.paid.0 = wanted;
        }
        Ok(())
    }

    /// Replaces object `id`; a later added object takes a number after it. The change is not
    /// counted.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where its entry does not fit.
    fn set(
        &mut self,
        id: ObjectId,
        mut object: Object,
        operation: &'static str,
    ) -> Result<(), PdfError> {
        // One changed before was copied from here, its parts without spare room.
        let freed = if self.objects.contains_key(&id.number) {
            object.fit()
        } else {
            object.compact()
        };
        let cut = u32::try_from(freed).unwrap_or(u32::MAX);
        self.put(id.number, (id.generation, object, cut), operation)?;
        self.next = self.next.max(id.number.saturating_add(1));
        Ok(())
    }

    /// Counts a change that may touch the page tree.
    const fn touch(&mut self) {
        self.changes = self.changes.wrapping_add(TOUCH);
    }
}

/// What makes the fonts drawn in part of the overlay, or fails and changes nothing.
pub(crate) type Embed<'making> = dyn Fn(&mut Edits) -> Result<(), PdfError> + 'making;

/// What few documents' overlays hold.
#[derive(Clone, Debug, Default)]
struct Extra {
    /// The objects [`Overlay::share`] added, by their data.
    copies: BTreeMap<Arc<[u8]>, ObjectId>,
    /// The fonts added, by name.
    #[cfg(feature = "rendering")]
    fonts: BTreeMap<Arc<str>, Added>,
    /// The bytes of the files of `imports`, as [`Reading::import`] counts them.
    imported: u64,
    /// Other documents' objects numbered here, by their first number.
    imports: Vec<Arc<Import>>,
}

/// A page tree node read from the source: its id, a key and the values of that key and `Parent`.
type Node = (ObjectId, Vec<u8>, Option<Object>, Option<Object>);

/// An object held in memory (ISO 32000-2:2020, 7.3).
#[derive(Clone, Debug)]
pub(crate) enum Object {
    /// An array.
    Array(Vec<Self>),
    /// A boolean.
    Boolean(bool),
    /// A dictionary.
    Dictionary(Dictionary),
    /// An integer.
    Integer(i64),
    /// A name.
    Name(Vec<u8>),
    /// The null object.
    Null,
    /// A real.
    Real(f64),
    /// An indirect reference.
    Reference(ObjectId),
    /// A stream: its dictionary, `Length` left out, and data; only as an indirect object.
    Stream(Dictionary, Box<Data>),
    /// A string's bytes.
    String(Vec<u8>),
}

impl Object {
    /// Cuts the room of each of its parts to what it holds; the bytes that frees.
    pub(crate) fn compact(&mut self) -> u64 {
        let parts = match *self {
            Self::Array(ref mut items) => items
                .iter_mut()
                .map(Self::compact)
                .fold(0, u64::saturating_add),
            Self::Dictionary(ref mut entries) | Self::Stream(ref mut entries, _) => entries
                .iter_mut()
                .map(|entry| fit(&mut entry.0).saturating_add(entry.1.compact()))
                .fold(0, u64::saturating_add),
            Self::Boolean(_)
            | Self::Integer(_)
            | Self::Name(_)
            | Self::Null
            | Self::Real(_)
            | Self::Reference(_)
            | Self::String(_) => 0,
        };
        self.fit().saturating_add(parts)
    }

    /// The value of `key`, when a dictionary or stream holds it.
    pub(crate) fn find(&self, key: &[u8]) -> Option<&Self> {
        match *self {
            Self::Dictionary(ref entries) | Self::Stream(ref entries, _) => entries
                .iter()
                .find(|entry| entry.0 == key)
                .map(|entry| &entry.1),
            Self::Array(_)
            | Self::Boolean(_)
            | Self::Integer(_)
            | Self::Name(_)
            | Self::Null
            | Self::Real(_)
            | Self::Reference(_)
            | Self::String(_) => None,
        }
    }

    /// As [`Self::compact`], but not in the parts of an array, a dictionary or a stream.
    fn fit(&mut self) -> u64 {
        match *self {
            Self::Array(ref mut items) => fit(items),
            Self::Dictionary(ref mut entries) | Self::Stream(ref mut entries, _) => fit(entries),
            Self::Name(ref mut bytes) | Self::String(ref mut bytes) => fit(bytes),
            Self::Boolean(_)
            | Self::Integer(_)
            | Self::Null
            | Self::Real(_)
            | Self::Reference(_) => 0,
        }
    }

    /// A copy of [`Self::find`]'s value.
    pub(crate) fn get(&self, key: &[u8]) -> Option<Self> {
        self.find(key).cloned()
    }

    /// The bytes it holds beside itself, of a stream's data those held here.
    pub(crate) fn held(&self) -> u64 {
        self.held_as(size_of::<Self>(), size_of::<Data>())
    }

    /// As [`Self::held`], were each object of `object` bytes and the box of a stream's data of
    /// `boxed`.
    pub(crate) fn held_as(&self, object: usize, boxed: usize) -> u64 {
        let pair = size_of::<(Vec<u8>, Self)>()
            .saturating_sub(size_of::<Self>())
            .saturating_add(object);
        let inner = |value: &Self| value.held_as(object, boxed);
        let listed = |entries: &Dictionary| {
            entries
                .iter()
                .map(|entry| reserved::<u8>(entry.0.capacity()).saturating_add(inner(&entry.1)))
                .fold(
                    reserved::<u8>(entries.capacity().saturating_mul(pair)),
                    u64::saturating_add,
                )
        };
        match *self {
            Self::Array(ref items) => items.iter().map(inner).fold(
                reserved::<u8>(items.capacity().saturating_mul(object)),
                u64::saturating_add,
            ),
            Self::Dictionary(ref entries) => listed(entries),
            Self::Name(ref bytes) | Self::String(ref bytes) => reserved::<u8>(bytes.capacity()),
            Self::Stream(ref entries, ref data) => listed(entries)
                .saturating_add(reserved::<u8>(boxed))
                .saturating_add(match **data {
                    Data::Bytes(ref bytes) => reserved::<u8>(bytes.len()),
                    Data::Produced(_) | Data::Stored(_) => 0,
                }),
            Self::Boolean(_)
            | Self::Integer(_)
            | Self::Null
            | Self::Real(_)
            | Self::Reference(_) => 0,
        }
    }

    /// Sets `key` of a dictionary or stream to `value`, or with `None` removes it.
    pub(crate) fn set(&mut self, key: &[u8], value: Option<Self>) {
        if let Self::Dictionary(ref mut entries) | Self::Stream(ref mut entries, _) = *self {
            entries.retain(|entry| entry.0 != key);
            if let Some(found) = value {
                entries.push((key.to_vec(), found));
            }
        }
    }

    /// The object in canonical PDF syntax, as [`Document::object`](crate::document::Document::object)
    /// gives it; a stream as its dictionary (ISO 32000-2:2020, 7.3).
    pub(crate) fn syntax(&self, out: &mut String) {
        match *self {
            Self::Array(ref items) => {
                out.push('[');
                for (at, item) in items.iter().enumerate() {
                    if at > 0 {
                        out.push(' ');
                    }
                    item.syntax(out);
                }
                out.push(']');
            }
            Self::Boolean(flag) => out.push_str(if flag { "true" } else { "false" }),
            Self::Dictionary(ref entries) | Self::Stream(ref entries, _) => {
                out.push_str("<<");
                for pair in entries {
                    out.push(' ');
                    write_name(out, &pair.0);
                    out.push(' ');
                    pair.1.syntax(out);
                }
                out.push_str(" >>");
            }
            Self::Integer(number) => out.push_str(&number.to_string()),
            Self::Name(ref bytes) => write_name(out, bytes),
            Self::Null => out.push_str("null"),
            Self::Real(number) => write_real(out, number),
            Self::Reference(id) => {
                out.push_str(&id.number.to_string());
                out.push(' ');
                out.push_str(&id.generation.to_string());
                out.push_str(" R");
            }
            Self::String(ref bytes) => write_string(out, bytes),
        }
    }

    /// The value of `key`, when this dictionary or stream holds it.
    pub(crate) fn take(self, key: &[u8]) -> Option<Self> {
        match self {
            Self::Dictionary(entries) | Self::Stream(entries, _) => entries
                .into_iter()
                .find(|entry| entry.0 == key)
                .map(|entry| entry.1),
            Self::Array(_)
            | Self::Boolean(_)
            | Self::Integer(_)
            | Self::Name(_)
            | Self::Null
            | Self::Real(_)
            | Self::Reference(_)
            | Self::String(_) => None,
        }
    }
}

/// Changed and added objects over a source, their entries charged to a document's memory budget
/// until it drops.
#[derive(Debug)]
pub(crate) struct Overlay {
    /// Whether the document was closed.
    closed: AtomicBool,
    /// The state.
    edits: Mutex<Edits>,
    /// What objects look like through this overlay, when not as stored.
    view: Option<Box<dyn View>>,
    /// What page lookups and attribute reads keep, made when first kept, so a document that
    /// keeps none pays neither for it nor for its lock.
    walked: Mutex<Option<Box<Walked>>>,
    /// Whether `walked` was made.
    walking: AtomicBool,
}

impl Overlay {
    /// Adds `object` under a new number, generation 0, for `operation`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the last object number, [`ErrorCode::BudgetExceeded`]
    /// where its entry does not fit.
    pub(crate) fn add(
        &self,
        object: Object,
        operation: &'static str,
    ) -> Result<ObjectId, PdfError> {
        self.edits().add(object, operation)
    }

    /// The catalog, the trailer's `Root` through references, and its id when indirect
    /// (ISO 32000-2:2020, 7.5.5, 7.7.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a catalog not a dictionary or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn catalog(
        &self,
        objects: Objects<'_>,
    ) -> Result<(Option<ObjectId>, Object), PdfError> {
        let root = Object::Dictionary(self.trailer(objects)?)
            .take(b"Root")
            .unwrap_or(Object::Null);
        let (catalog, id) = self.ended(objects, root)?;
        if !matches!(catalog, Object::Dictionary(_)) {
            return Err(objects.malformed());
        }
        Ok((id, catalog))
    }

    /// Sets the objects `changed` and adds `added`, each paired with the number of the one of
    /// `changed` that `tie` makes refer to it: all or none.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the last object number, [`ErrorCode::BudgetExceeded`]
    /// where their entries do not fit.
    pub(crate) fn change(
        &self,
        mut changed: BTreeMap<u32, (u16, Object)>,
        added: Vec<(u32, Object)>,
        operation: &'static str,
        tie: impl Fn(&mut Object, ObjectId),
    ) -> Result<(), PdfError> {
        let mut edits = self.edits();
        let above = changed
            .keys()
            .next_back()
            .map_or(0, |last| last.saturating_add(1));
        let first = edits.next.max(above);
        let next = u32::try_from(added.len())
            .ok()
            .and_then(|count| first.checked_add(count))
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, operation))?;
        let new = changed
            .keys()
            .filter(|number| !edits.objects.contains_key(number))
            .count();
        edits.room(new.saturating_add(added.len()), operation)?;
        // Nothing fails from here on.
        for (number, (user, object)) in (first..next).zip(added) {
            if let Some(found) = changed.get_mut(&user) {
                let id = ObjectId {
                    generation: 0,
                    number,
                };
                tie(&mut found.1, id);
            }
            let _none = edits.objects.insert(number, (0, object, 0));
        }
        edits.objects.extend(uncut(changed));
        edits.next = next;
        edits.touch();
        drop(edits);
        Ok(())
    }

    /// The changes made here and to the viewed document, so that what is kept of a walk lapses with
    /// either.
    pub(crate) fn changes(&self) -> u64 {
        let own = self.edits().changes;
        self.view
            .as_deref()
            .map_or(own, |view| own.wrapping_add(view.changes()))
    }

    /// Marks the document closed, for [`Self::ensure_open`].
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }

    /// Counts every change from now on, and those made, as touching the page tree.
    pub(crate) fn count_every(&self) {
        self.edits().every = true;
    }

    /// The pages [`Self::keep_count`] kept while the overlay is unchanged and the store's rebuilt
    /// state is `rebuilt`.
    pub(crate) fn counted(&self, rebuilt: bool) -> Option<u64> {
        if !self.walking.load(Ordering::Acquire) {
            return None;
        }
        let changes = self.changes();
        self.walked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|walked| walked.counts.as_ref())
            .filter(|kept| kept.0 == changes && kept.1 == rebuilt)
            .map(|kept| kept.2)
    }

    /// Where the last walk to a page stopped, kept by [`Self::keep_cursor`], while the page tree's
    /// changes and the store's rebuilt state are as `key` gives them.
    pub(crate) fn cursor(&self, (changes, rebuilt): (u64, bool)) -> Option<Cursor> {
        if !self.walking.load(Ordering::Acquire) {
            return None;
        }
        self.walked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|walked| walked.cursor.as_ref())
            .filter(|kept| kept.0 == changes && kept.1 == rebuilt)
            .map(|kept| kept.2.clone())
    }

    /// Where the last page lookup stopped, kept by [`Self::keep_descent`]; empty once the page tree
    /// changed or the store's rebuilt state is no longer `rebuilt`.
    pub(crate) fn descent(&self, rebuilt: bool) -> Vec<Stop> {
        if !self.walking.load(Ordering::Acquire) {
            return Vec::new();
        }
        let changes = self.tree_changes();
        self.walked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|walked| walked.descent.as_ref())
            .filter(|kept| kept.0 == changes && kept.1 == rebuilt)
            .map_or_else(Vec::new, |kept| kept.2.clone())
    }

    /// `value`, followed through references, also to references (ISO 32000-2:2020, 7.3.10).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] for a cycle, a chain longer than the depth limit or past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn direct(&self, objects: Objects<'_>, value: Object) -> Result<Object, PdfError> {
        self.ended(objects, value).map(|found| found.0)
    }

    /// [`Self::direct`], members of an object stream read on in `sequence`.
    ///
    /// # Errors
    ///
    /// As [`Self::direct`]: [`ErrorCode::LimitExceeded`] for a cycle, a chain longer than the depth limit or past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn direct_in<'store>(
        &self,
        objects: Objects<'store>,
        value: Object,
        sequence: &mut Sequences<'store>,
    ) -> Result<Object, PdfError> {
        let mut found = value;
        for _ in 0..=objects.depth_limit() {
            let Object::Reference(id) = found else {
                return Ok(found);
            };
            found = match self.get(objects, id.number)? {
                Some((generation, object)) => {
                    if generation == id.generation {
                        object
                    } else {
                        Object::Null
                    }
                }
                None => objects.owned_in(id, sequence, None)?,
            };
        }
        Err(PdfError::unended(objects.operation()))
    }

    /// The changed or added object of the least number from `from` on: its number, generation
    /// and value.
    pub(crate) fn edited_from(&self, from: u32) -> Option<(u32, u16, Object)> {
        self.edits()
            .objects
            .range(from..)
            .next()
            .map(|(&number, &(generation, ref object, _))| (number, generation, object.clone()))
    }

    /// The trailer's `Root` and `Info` when changed here.
    pub(crate) fn edited_trailer(&self) -> Option<Dictionary> {
        self.edits().trailer.as_deref().cloned()
    }

    /// The state, locked.
    fn edits(&self) -> MutexGuard<'_, Edits> {
        self.edits.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The id the references of `value` end at; none when direct. Each reference is followed
    /// once a save while the memo has room, ended or not (ISO 32000-2:2020, 7.3.10).
    ///
    /// # Errors
    ///
    /// As [`Self::direct`]: [`ErrorCode::LimitExceeded`] for a cycle, a chain longer than the depth limit or past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    #[cfg(feature = "rendering")]
    pub(crate) fn end(
        &self,
        objects: Objects<'_>,
        value: &Object,
    ) -> Result<Option<ObjectId>, PdfError> {
        let Object::Reference(first) = *value else {
            return Ok(None);
        };
        let (limit, most) = (objects.depth_limit(), objects.ends_most());
        let (mut id, mut count, mut links) = (first, 0_u32, Vec::new());
        // Where the walk stops, the steps there and whether the chain ends there.
        let (to, steps, ended) = loop {
            if count >= limit {
                break (id, count, false);
            }
            if let Some((to, more, ended)) = objects.ended(id) {
                (id, count) = (to, count.saturating_add(more));
                if ended {
                    break (id, count, true);
                }
                continue;
            }
            let Some(next) = self.referred(objects, id)? else {
                break (id, count, true);
            };
            // The end itself is not kept: reading it tells as much.
            if links.len() < most {
                links.push((id, count));
            }
            (id, count) = (next, count.saturating_add(1));
        };
        // Each link, with the steps left from it; a link met twice keeps the most.
        for (link, at) in links.into_iter().rev() {
            objects.keep_end(link, (to, steps.saturating_sub(at), ended));
        }
        if !ended || steps >= limit {
            return Err(PdfError::unended(objects.operation()));
        }
        Ok(Some(to))
    }

    /// [`Self::direct`] and the id the chain ends at, `None` when `value` is direct.
    ///
    /// # Errors
    ///
    /// As [`Self::direct`]: [`ErrorCode::LimitExceeded`] for a cycle, a chain longer than the depth limit or past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn ended(
        &self,
        objects: Objects<'_>,
        value: Object,
    ) -> Result<(Object, Option<ObjectId>), PdfError> {
        let (mut found, mut last) = (value, None);
        for _ in 0..=objects.depth_limit() {
            let Object::Reference(id) = found else {
                return Ok((found, last));
            };
            found = self.resolve(objects, id)?;
            last = Some(id);
        }
        Err(PdfError::unended(objects.operation()))
    }

    /// Checks that the document is not closed.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::DocumentClosed`] once closed.
    pub(crate) fn ensure_open(&self, operation: &'static str) -> Result<(), PdfError> {
        if self.closed.load(Ordering::Acquire) {
            Err(PdfError::new(ErrorCode::DocumentClosed, operation))
        } else {
            Ok(())
        }
    }

    /// The value of `key` of `object`, resolved; null when missing.
    ///
    /// # Errors
    ///
    /// As [`Self::direct`]: [`ErrorCode::LimitExceeded`] for a cycle, a chain longer than the depth limit or past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn entry(
        &self,
        objects: Objects<'_>,
        object: &Object,
        key: &[u8],
    ) -> Result<Object, PdfError> {
        self.direct(objects, object.get(key).unwrap_or(Object::Null))
    }

    /// The generation of object `number`, changed here, given by the view or the source's entry;
    /// `None` when free or missing (ISO 32000-2:2020, 7.3.10, 7.5.4).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object or table, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn generation(
        &self,
        objects: Objects<'_>,
        number: u32,
    ) -> Result<Option<u16>, PdfError> {
        // Not cloned: a node held here can have many kids.
        let edits = self.edits();
        let (edited, import) = (
            edits.objects.get(&number).map(|found| found.0),
            edits.imported(number),
        );
        drop(edits);
        if let Some(generation) = edited {
            return Ok(Some(generation));
        }
        if let Some(found) = import {
            return found.generation(objects, number);
        }
        if let Some(view) = self.view.as_deref() {
            return view.generation(objects, number);
        }
        stored_generation(objects, number)
    }

    /// Object `number` and its generation when changed, added, imported or given by the view,
    /// which reads `objects`.
    ///
    /// # Errors
    ///
    /// Only through the view: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn get(
        &self,
        objects: Objects<'_>,
        number: u32,
    ) -> Result<Option<(u16, Object)>, PdfError> {
        if self.view.is_some() {
            return self.get_in(objects, number, None, &mut Sequences::default());
        }
        let edits = self.edits();
        let (edited, import) = (edits.edited(number), edits.imported(number));
        drop(edits);
        import.map_or_else(|| Ok(edited), |found| found.object(objects, number))
    }

    /// [`Self::get`], of a dictionary or stream only the entries `keys`, so that a large one held
    /// here is not copied.
    ///
    /// # Errors
    ///
    /// As [`Self::get`]: only through the view, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn get_entries(
        &self,
        objects: Objects<'_>,
        number: u32,
        keys: &[&[u8]],
    ) -> Result<Option<(u16, Object)>, PdfError> {
        let trim = |object: &Object| {
            let kept = |entries: &Dictionary| -> Dictionary {
                entries
                    .iter()
                    .filter(|entry| keys.contains(&entry.0.as_slice()))
                    .cloned()
                    .collect()
            };
            match *object {
                Object::Dictionary(ref entries) => Object::Dictionary(kept(entries)),
                Object::Stream(ref entries, ref data) => {
                    Object::Stream(kept(entries), data.clone())
                }
                Object::Array(_)
                | Object::Boolean(_)
                | Object::Integer(_)
                | Object::Name(_)
                | Object::Null
                | Object::Real(_)
                | Object::Reference(_)
                | Object::String(_) => object.clone(),
            }
        };
        let edits = self.edits();
        if self.view.is_some() || edits.imported(number).is_some() {
            drop(edits);
            return Ok(self
                .get_in(objects, number, Some(keys), &mut Sequences::default())?
                .map(|(generation, object)| (generation, trim(&object))));
        }
        let found = edits
            .objects
            .get(&number)
            .map(|&(generation, ref object, _)| (generation, trim(object)));
        drop(edits);
        Ok(found)
    }

    /// [`Self::get`], members of an object stream the view reads read on in `sequence`; where the
    /// view gives a dictionary or stream, of it at least the entries `keys`, where given.
    ///
    /// # Errors
    ///
    /// As [`Self::get`]: only through the view, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn get_in<'view>(
        &'view self,
        objects: Objects<'view>,
        number: u32,
        keys: Option<&[&[u8]]>,
        sequence: &mut Sequences<'view>,
    ) -> Result<Option<(u16, Object)>, PdfError> {
        let edits = self.edits();
        let (edited, import) = (edits.edited(number), edits.imported(number));
        drop(edits);
        if let Some(found) = import {
            return found.object(objects, number);
        }
        match self.view.as_deref() {
            Some(view) => view.object(objects, number, edited, keys, sequence),
            None => Ok(edited),
        }
    }

    /// Gives back the `count` numbers [`Self::reserve`] gave from `first` on, for objects not added;
    /// not where others were given among them or since.
    #[cfg(feature = "rendering")]
    pub(crate) fn give_back(&self, first: u32, count: u32) {
        let mut edits = self.edits();
        if first.checked_add(count) == Some(edits.next) {
            edits.next = first;
        }
    }

    /// Whether object `number` is changed, added or imported here, or given by the view.
    pub(crate) fn holds(&self, number: u32) -> bool {
        if self.view.is_some() {
            return true;
        }
        let edits = self.edits();
        edits.objects.contains_key(&number) || edits.imported(number).is_some()
    }

    /// The bytes of the files of the documents imported here and into the viewed document, as
    /// [`Reading::import`] counts them.
    pub(crate) fn imported(&self) -> u64 {
        let viewed = self.view.as_deref().map_or(0, View::imported);
        let here = self
            .edits()
            .extra
            .as_deref()
            .map_or(0, |found| found.imported);
        viewed.saturating_add(here)
    }

    /// Whether it holds a change or a view.
    pub(crate) fn is_changed(&self) -> bool {
        let edits = self.edits();
        self.view.is_some() || !edits.objects.is_empty() || edits.trailer.is_some()
    }

    /// Whether an import numbers object `number`, changed here or not.
    pub(crate) fn is_imported(&self, number: u32) -> bool {
        self.edits().numbering(number).is_some()
    }

    /// Keeps the pages a page count found, begun after `changes` changes with the store's rebuilt
    /// state `rebuilt`.
    pub(crate) fn keep_count(&self, (changes, rebuilt): (u64, bool), pages: u64) {
        let tree = self.tree_changes();
        let counted = (self.changes() == changes).then_some(tree);
        self.walk(|walked| walked.counts = Some((changes, rebuilt, pages, counted)));
    }

    /// Keeps where a walk to a page stopped, begun after `changes` changes of the page tree with the
    /// store's rebuilt state `rebuilt`.
    pub(crate) fn keep_cursor(&self, (changes, rebuilt): (u64, bool), cursor: Cursor) {
        self.walk(|walked| walked.cursor = Some((changes, rebuilt, cursor)));
    }

    /// Keeps where a page lookup stopped, begun after `changes` changes of the page tree with the
    /// store's rebuilt state `rebuilt`.
    pub(crate) fn keep_descent(&self, changes: u64, rebuilt: bool, stops: Vec<Stop>) {
        self.walk(|walked| walked.descent = Some((changes, rebuilt, stops)));
    }

    /// Keeps what form fields share, begun after `changes` changes with the store's rebuilt state
    /// `rebuilt`, for [`Self::take_fields`], its bytes `counted` while kept.
    pub(crate) fn keep_fields(
        &self,
        (changes, rebuilt): (u64, bool),
        fields: Shared,
        counted: Counted,
    ) {
        self.walk(|walked| walked.fields = Some((changes, rebuilt, fields, counted)));
    }

    /// Keeps the ladders of page lookups begun after `changes` changes of the page tree with the
    /// store's rebuilt state `rebuilt`, for [`Self::ladders`].
    pub(crate) fn keep_ladders(&self, (changes, rebuilt): (u64, bool), ladders: Ladders) {
        self.walk(|walked| walked.ladders = Some((changes, rebuilt, ladders)));
    }

    /// Keeps the values `entries` of `key` and `Parent` of the page tree node `id`, read from the
    /// source while the store's rebuilt state was `rebuilt`, for [`Self::kept_node`].
    pub(crate) fn keep_node(
        &self,
        rebuilt: bool,
        (id, key): (ObjectId, &[u8]),
        entries: (Option<Object>, Option<Object>),
    ) {
        self.walk(|walked| {
            let nodes = &mut walked.nodes;
            if nodes.0 != rebuilt {
                *nodes = (rebuilt, VecDeque::new());
            }
            nodes.1.truncate(NODES.saturating_sub(1));
            nodes.1.push_front((id, key.to_vec(), entries.0, entries.1));
        });
    }

    /// Keeps the page index `pages`, read from after `changes` changes with the store's rebuilt
    /// state `rebuilt`, for [`Self::page_index`].
    pub(crate) fn keep_page_index(&self, (changes, rebuilt): (u64, bool), pages: Arc<Pages>) {
        self.walk(|walked| walked.pages = Some((changes, rebuilt, pages)));
    }

    /// Drops what [`Self::keep_wrong`] kept up to `changes` changes with the store's rebuilt state
    /// `rebuilt`, as a walk of the whole tree begun then found every `Count` right.
    pub(crate) fn keep_right(&self, (changes, rebuilt): (u64, bool)) {
        self.walk(|walked| {
            if walked
                .wrong
                .is_some_and(|kept| kept.1 == rebuilt && kept.0 <= changes)
            {
                walked.wrong = None;
            }
        });
    }

    /// Keeps the scans of page index lookups begun after `changes` changes of the page tree with the
    /// store's rebuilt state `rebuilt`, for [`Self::scans`].
    #[cfg(feature = "rendering")]
    pub(crate) fn keep_scans(&self, (changes, rebuilt): (u64, bool), scans: Arc<Scans>) {
        self.walk(|walked| walked.scans = Some((changes, rebuilt, scans)));
    }

    /// Keeps that a walk begun after `changes` changes with the store's rebuilt state `rebuilt`
    /// found a wrong `Count` at node `number`, 0 for a root written in the catalog, or a kid
    /// `number` skipped, and the deviation's `message`, unless one was kept then or later.
    pub(crate) fn keep_wrong(
        &self,
        (changes, rebuilt): (u64, bool),
        (number, message): (u32, &'static str),
    ) {
        self.walk(|walked| {
            if walked
                .wrong
                .is_none_or(|kept| kept.1 != rebuilt || kept.0 < changes)
            {
                walked.wrong = Some((changes, rebuilt, number, message));
            }
        });
    }

    /// The values of `key` and `Parent` of the page tree node `id` that [`Self::keep_node`] kept
    /// while the store's rebuilt state was `rebuilt`: a node read again, like a flat tree's root
    /// for each of its pages, is read once (ISO 32000-2:2020, 7.7.3.4).
    pub(crate) fn kept_node(
        &self,
        rebuilt: bool,
        id: ObjectId,
        key: &[u8],
    ) -> Option<(Option<Object>, Option<Object>)> {
        if !self.walking.load(Ordering::Acquire) {
            return None;
        }
        let mut walked = self.walked.lock().unwrap_or_else(PoisonError::into_inner);
        let nodes = &mut walked.as_mut()?.nodes;
        if nodes.0 != rebuilt {
            return None;
        }
        let at = nodes
            .1
            .iter()
            .position(|node| node.0 == id && node.1 == key)?;
        let found = nodes.1.remove(at)?;
        let entries = (found.2.clone(), found.3.clone());
        nodes.1.push_front(found);
        drop(walked);
        Some(entries)
    }

    /// Item `index` of the `Kids` of the page tree node `id`, read through the overlay, only that
    /// item copied where the overlay holds `Kids` as an array; none past the last
    /// (ISO 32000-2:2020, 7.7.3.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a node not a dictionary, `Kids` not an array or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn kid(
        &self,
        objects: Objects<'_>,
        id: ObjectId,
        index: usize,
    ) -> Result<Option<Object>, PdfError> {
        if self.view.is_none() {
            let edits = self.edits();
            let held = match edits.objects.get(&id.number) {
                Some(&(generation, Object::Dictionary(ref entries), _))
                    if generation == id.generation =>
                {
                    entries
                        .iter()
                        .find(|entry| entry.0 == b"Kids")
                        .and_then(|entry| {
                            if let Object::Array(ref items) = entry.1 {
                                Some(items.get(index).cloned())
                            } else {
                                None
                            }
                        })
                }
                Some(_) | None => None,
            };
            drop(edits);
            if let Some(found) = held {
                return Ok(found);
            }
        }
        let node = self.resolve(objects, id)?;
        if !matches!(node, Object::Dictionary(_)) {
            return Err(objects.malformed());
        }
        match self.entry(objects, &node, b"Kids")? {
            Object::Array(items) => Ok(items.into_iter().nth(index)),
            Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => Err(objects.malformed()),
        }
    }

    /// The ladders page lookups keep, taken for one to use and keep again, unless the page tree
    /// changed or the store's rebuilt state is no longer `rebuilt` since they were kept.
    pub(crate) fn ladders(&self, rebuilt: bool) -> Option<Ladders> {
        if !self.walking.load(Ordering::Acquire) {
            return None;
        }
        let changes = self.tree_changes();
        self.walked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
            .and_then(|walked| walked.ladders.take())
            .filter(|kept| kept.0 == changes && kept.1 == rebuilt)
            .map(|kept| kept.2)
    }

    /// An overlay whose first added object gets `next`, its entries charged to `held`.
    pub(crate) fn new(next: u32, held: Held) -> Self {
        Self {
            closed: AtomicBool::new(false),
            edits: Mutex::new(Edits {
                changes: 0,
                every: false,
                extra: None,
                next: next.max(1),
                objects: BTreeMap::new(),
                paid: (0, held),
                redacted: false,
                trailer: None,
            }),
            view: None,
            walked: Mutex::new(None),
            walking: AtomicBool::new(false),
        }
    }

    /// One more than the highest object number in use, the source's included.
    pub(crate) fn next(&self) -> u32 {
        self.edits().next
    }

    /// The page index [`Self::keep_page_index`] kept while the overlay and the store's rebuilt
    /// state are as `key` gives them.
    pub(crate) fn page_index(&self, (changes, rebuilt): (u64, bool)) -> Option<Arc<Pages>> {
        if !self.walking.load(Ordering::Acquire) {
            return None;
        }
        self.walked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|walked| walked.pages.as_ref())
            .filter(|kept| kept.0 == changes && kept.1 == rebuilt)
            .map(|kept| Arc::clone(&kept.2))
    }

    /// Pays for what `object`, to be added or set, holds, in place of what the change here of object
    /// `replaced`, paid for so, does.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where it does not fit.
    pub(crate) fn pay(
        &self,
        object: &Object,
        replaced: Option<u32>,
        operation: &'static str,
    ) -> Result<(), PdfError> {
        let mut edits = self.edits();
        edits.paid.1.take(object.held(), operation)?;
        let freed = replaced.map_or(0, |number| edits.held(number));
        edits.paid.1.give(freed);
        drop(edits);
        Ok(())
    }

    /// Whether content was redacted, so that the source's bytes must not be kept.
    pub(crate) fn redacted(&self) -> bool {
        self.edits().redacted
    }

    /// The id object `id` refers to; none when it is no reference (ISO 32000-2:2020, 7.3.10).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    #[cfg(feature = "rendering")]
    pub(crate) fn referred(
        &self,
        objects: Objects<'_>,
        id: ObjectId,
    ) -> Result<Option<ObjectId>, PdfError> {
        let edits = self.edits();
        let (edited, import) = (edits.edited(id.number), edits.imported(id.number));
        drop(edits);
        if let Some(found) = import {
            return Ok(match found.object(objects, id.number)? {
                Some((generation, Object::Reference(next))) if generation == id.generation => {
                    Some(next)
                }
                Some(_) | None => None,
            });
        }
        if let Some(view) = self.view.as_deref() {
            return view.referred(objects, id, edited);
        }
        Ok(match edited {
            Some((generation, Object::Reference(next))) if generation == id.generation => {
                Some(next)
            }
            Some(_) => None,
            None => match objects.resolve(id)? {
                Value::Reference(next) => Some(next),
                Value::Array(_)
                | Value::Boolean(_)
                | Value::Dictionary(_)
                | Value::Integer(_)
                | Value::Name(_)
                | Value::Null
                | Value::Real(_)
                | Value::String(_) => None,
            },
        })
    }

    /// A new number, generation 0, for an object [`Reading::commit`] adds; no change.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the last object number.
    #[cfg(feature = "rendering")]
    pub(crate) fn reserve(&self) -> Result<ObjectId, PdfError> {
        let mut edits = self.edits();
        let number = edits.next;
        edits.next = number
            .checked_add(1)
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, "Overlay::reserve"))?;
        drop(edits);
        Ok(ObjectId {
            generation: 0,
            number,
        })
    }

    /// Object `id`: changed or added here, else read from `objects`; null when missing or
    /// another generation.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn resolve(&self, objects: Objects<'_>, id: ObjectId) -> Result<Object, PdfError> {
        match self.get(objects, id.number)? {
            Some((generation, object)) => Ok(if generation == id.generation {
                object
            } else {
                Object::Null
            }),
            None => objects.owned(id),
        }
    }

    /// Pays for `more` new entries, so that as many added or set objects fit.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where they do not fit.
    pub(crate) fn room(&self, more: usize, operation: &'static str) -> Result<(), PdfError> {
        self.edits().room(more, operation)
    }

    /// The scans page index lookups keep, taken as [`Self::ladders`] takes ladders, else none yet.
    #[cfg(feature = "rendering")]
    pub(crate) fn scans(&self, rebuilt: bool) -> Arc<Scans> {
        let changes = self.tree_changes();
        self.walked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
            .and_then(|walked| walked.scans.take())
            .filter(|kept| kept.0 == changes && kept.1 == rebuilt)
            .map_or_else(|| Scans::new(self.edits().paid.1.spared()), |kept| kept.2)
    }

    /// Replaces object `id`; a later added object takes a number after it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where its entry does not fit.
    pub(crate) fn set(
        &self,
        id: ObjectId,
        object: Object,
        operation: &'static str,
    ) -> Result<(), PdfError> {
        let mut edits = self.edits();
        edits.set(id, object, operation)?;
        edits.touch();
        drop(edits);
        Ok(())
    }

    /// [`Self::set`] that leaves the page tree alone: `id` is a page, which stays one under the same
    /// `Parent`, or was just added.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where its entry does not fit.
    pub(crate) fn set_aside(
        &self,
        id: ObjectId,
        object: Object,
        operation: &'static str,
    ) -> Result<(), PdfError> {
        let mut edits = self.edits();
        edits.set(id, object, operation)?;
        edits.leave();
        drop(edits);
        Ok(())
    }

    /// Replaces the trailer's `Root` and `Info` with those of `trailer`.
    pub(crate) fn set_trailer(&self, trailer: Dictionary) {
        self.writable().trailer = Some(Box::new(trailer));
    }

    /// Puts at their places in `items` streams of `copies`, data in `FlateDecode`: each added, its
    /// data charged, unless one was before and is unchanged. Without room for the data, or where
    /// `also`, done with it, fails, none.
    ///
    /// # Errors
    ///
    /// `also`'s; [`ErrorCode::LimitExceeded`] past the last object number, [`ErrorCode::BudgetExceeded`]
    /// where they do not fit.
    pub(crate) fn share(
        &self,
        copies: BTreeMap<usize, Arc<[u8]>>,
        items: &mut [Object],
        also: &Embed<'_>,
        operation: &'static str,
    ) -> Result<(), PdfError> {
        let mut edits = self.edits();
        let new: BTreeSet<&Arc<[u8]>> = copies
            .values()
            .filter(|data| edits.copied(data).is_none())
            .collect();
        let bytes = weight(new.into_iter());
        edits.paid.1.take(bytes, operation)?;
        if let Err(error) = also(&mut edits) {
            edits.paid.1.give(bytes);
            return Err(error);
        }
        for (place, data) in copies {
            let id = if let Some(id) = edits.copied(&data) {
                id
            } else {
                let filter = (b"Filter".to_vec(), Object::Name(b"FlateDecode".to_vec()));
                let stream = Object::Stream(vec![filter], Box::new(Data::Bytes(Arc::clone(&data))));
                let id = edits.add(stream, operation)?;
                // An insert alone would keep the key of the one since changed.
                let shared = &mut edits.extra.get_or_insert_default().copies;
                let _changed = shared.remove(&data);
                let _none = shared.insert(data, id);
                id
            };
            if let Some(item) = items.get_mut(place) {
                *item = Object::Reference(id);
            }
        }
        drop(edits);
        Ok(())
    }

    /// The overlay as it is now, which later changes to it leave as it is, as is its view, of its
    /// viewed document as that is now.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::StaleHandle`] for a view of a document since changed,
    /// [`ErrorCode::BudgetExceeded`] where its entries do not fit the memory budget of `store`'s
    /// document, which asks, until the result drops.
    pub(crate) fn snapshot(
        &self,
        store: &Arc<Store>,
        operation: &'static str,
    ) -> Result<Self, PdfError> {
        let view = self
            .view
            .as_deref()
            .map(|found| found.snapshot(store, operation))
            .transpose()?;
        let edits = self.edits();
        let extra = edits.extra.as_deref().map_or(0, |found| {
            reserved::<Arc<Import>>(found.imports.len()).saturating_add(weight(found.copies.keys()))
        });
        #[cfg(feature = "rendering")]
        let fonts = edits
            .fonts()
            .map_or(0, |found| mapped::<Arc<str>, Added>(found.len()));
        #[cfg(not(feature = "rendering"))]
        let fonts = 0;
        let bytes = mapped::<u32, (u16, Object)>(edits.objects.len())
            .saturating_add(extra)
            .saturating_add(fonts);
        let copied = Edits {
            changes: edits.changes,
            every: edits.every,
            extra: edits.extra.clone(),
            next: edits.next,
            objects: edits.objects.clone(),
            paid: (edits.objects.len(), store.hold(bytes, operation)?),
            redacted: edits.redacted,
            trailer: edits.trailer.clone(),
        };
        drop(edits);
        Ok(Self {
            closed: AtomicBool::new(false),
            edits: Mutex::new(copied),
            view,
            walked: Mutex::new(None),
            walking: AtomicBool::new(false),
        })
    }

    /// Takes what [`Self::keep_fields`] kept while the overlay and the store's rebuilt state are as
    /// `key` gives them; any other goes.
    pub(crate) fn take_fields(&self, (changes, rebuilt): (u64, bool)) -> Option<Shared> {
        if !self.walking.load(Ordering::Acquire) {
            return None;
        }
        self.walked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
            .and_then(|walked| walked.fields.take())
            .filter(|kept| kept.0 == changes && kept.1 == rebuilt)
            .map(|kept| kept.2)
    }

    /// The trailer's `Root` and `Info`, changed here or read from `objects`; none without a
    /// source (ISO 32000-2:2020, 7.5.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged trailer, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn trailer(&self, objects: Objects<'_>) -> Result<Dictionary, PdfError> {
        if let Some(trailer) = self.edited_trailer() {
            return Ok(trailer);
        }
        let Object::Dictionary(entries) = objects.owned_trailer()? else {
            return Err(objects.malformed());
        };
        Ok(entries
            .into_iter()
            .filter(|entry| matches!(entry.0.as_slice(), b"Root" | b"Info"))
            .collect())
    }

    /// Those of [`Self::changes`] that may touch the page tree, all of the viewed document's among
    /// them.
    pub(crate) fn tree_changes(&self) -> u64 {
        let edits = self.edits();
        let own = if edits.every {
            edits.changes
        } else {
            edits.changes & TOUCH.wrapping_neg()
        };
        drop(edits);
        self.view
            .as_deref()
            .map_or(own, |view| own.wrapping_add(view.changes()))
    }

    /// Whether the last page count [`Self::keep_count`] kept walked the page tree as it is, the
    /// store's rebuilt state `rebuilt`.
    pub(crate) fn tree_counted(&self, rebuilt: bool) -> bool {
        let changes = self.tree_changes();
        self.walked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|walked| walked.counts.as_ref())
            .is_some_and(|kept| kept.1 == rebuilt && kept.3 == Some(changes))
    }

    /// Whether object `number` is a form field of an import, unchanged here, that is
    /// [`Import::unsigned`].
    pub(crate) fn unsigned(&self, number: u32) -> bool {
        self.edits()
            .imported(number)
            .is_some_and(|import| import.unsigned(number))
    }

    /// Whether objects are seen through a view.
    pub(crate) const fn viewed(&self) -> bool {
        self.view.is_some()
    }

    /// Changes what page lookups and attribute reads keep by `change`, made first when none is.
    fn walk(&self, change: impl FnOnce(&mut Walked)) {
        let mut walked = self.walked.lock().unwrap_or_else(PoisonError::into_inner);
        change(walked.get_or_insert_with(Box::default));
        drop(walked);
        self.walking.store(true, Ordering::Release);
    }

    /// The bytes a page tree walk of the document of `objects` may read: [`WALK_PER_BYTE`] per byte
    /// of its file and of those imported, and [`WALK_BEYOND`]. One eighth of what an operation may
    /// read, as one walks the tree several times.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] if a source fails.
    pub(crate) fn walk_bytes(&self, objects: Objects<'_>) -> Result<u64, PdfError> {
        Ok(objects
            .file_length()?
            .saturating_add(self.imported())
            .saturating_mul(WALK_PER_BYTE)
            .saturating_add(WALK_BEYOND))
    }

    /// The bytes served this thread past which a page tree walk of the document of `objects`,
    /// begun now, fails, as [`Objects::within_walk`] checks: [`Self::walk_bytes`] more.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] if a source fails.
    pub(crate) fn walk_limit(&self, objects: Objects<'_>) -> Result<u64, PdfError> {
        Ok(self.walk_bytes(objects)?.saturating_add(input::served()))
    }

    /// An empty overlay seen through `view`, whose first added object gets `next`, its entries
    /// charged to `held`.
    pub(crate) fn with_view(view: Box<dyn View>, next: u32, held: Held) -> Self {
        Self {
            view: Some(view),
            ..Self::new(next, held)
        }
    }

    /// The state, locked to change, the change counted.
    fn writable(&self) -> MutexGuard<'_, Edits> {
        let mut edits = self.edits();
        edits.touch();
        edits
    }

    /// The changes after which a walk found a wrong `Count` or skipped a kid, and the first node or
    /// kid it found, kept by [`Self::keep_wrong`], by number, 0 for a root written in the catalog,
    /// with the deviation's message, while the store's rebuilt state is `rebuilt`.
    pub(crate) fn wrong(&self, rebuilt: bool) -> Option<(u64, (u32, &'static str))> {
        if !self.walking.load(Ordering::Acquire) {
            return None;
        }
        self.walked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|walked| walked.wrong)
            .filter(|kept| kept.1 == rebuilt)
            .map(|kept| (kept.0, (kept.2, kept.3)))
    }
}

/// Stream data written at save time.
pub(crate) trait Produce: Debug + Send + Sync {
    /// Whether a save's reads of it take from its work for such data, [`Bounds::produced`]: data
    /// that decodes what other data may decode too.
    ///
    /// [`Bounds::produced`]: crate::store::Bounds::produced
    fn charged(&self) -> bool;

    /// Bytes a reader holds whole while it is alive.
    #[cfg(feature = "rendering")]
    fn held(&self) -> u64;

    /// Bytes [`Produce::write`] writes, read as `asking` reads.
    ///
    /// # Errors
    ///
    /// Whatever reading the data fails with.
    fn length(&self, asking: Objects<'_>) -> Result<u64, PdfError>;

    /// The data read in order, as `asking` reads.
    ///
    /// # Errors
    ///
    /// Whatever opening the data fails with.
    fn reader<'asking>(
        &self,
        asking: Objects<'asking>,
    ) -> Result<Box<dyn Pull + 'asking>, PdfError>;

    /// Writes the data in pieces to `out`, read as `asking` reads.
    ///
    /// # Errors
    ///
    /// Whatever `out` or reading the data fails with.
    fn write(
        &self,
        asking: Objects<'_>,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError>;
}

/// An overlay read by a split's parts, stale once it changes.
#[derive(Debug)]
pub(crate) struct Reading {
    /// The overlay's changes when read first.
    changes: u64,
    /// The overlay.
    overlay: Arc<Overlay>,
}

impl Reading {
    /// The same overlay, as stale as this.
    pub(crate) fn again(&self) -> Self {
        Self {
            changes: self.changes,
            overlay: Arc::clone(&self.overlay),
        }
    }

    /// Sets `objects` at once, `also` done first: marks the overlay `redacted`, and where `charged`
    /// pays for what they hold as [`Overlay::pay`] does. Nothing once the overlay changed or where
    /// `also` fails.
    ///
    /// # Errors
    ///
    /// `also`'s; [`ErrorCode::StaleHandle`] once the overlay changed, [`ErrorCode::BudgetExceeded`]
    /// where they do not fit.
    #[cfg(feature = "rendering")]
    pub(crate) fn commit(
        &self,
        objects: BTreeMap<u32, (u16, Object)>,
        (redacted, charged, also): (bool, bool, &Embed<'_>),
        operation: &'static str,
    ) -> Result<(), PdfError> {
        let mut edits = self.overlay.edits();
        if edits.changes != self.changes {
            return Err(PdfError::new(ErrorCode::StaleHandle, operation));
        }
        let new = objects
            .keys()
            .filter(|number| !edits.objects.contains_key(number))
            .count();
        edits.room(new, operation)?;
        let (bytes, freed) = if charged {
            objects
                .iter()
                .fold((0_u64, 0_u64), |(more, less), (&number, set)| {
                    (
                        more.saturating_add(set.1.held()),
                        less.saturating_add(edits.held(number)),
                    )
                })
        } else {
            (0, 0)
        };
        edits.paid.1.take(bytes, operation)?;
        if let Err(error) = also(&mut edits) {
            edits.paid.1.give(bytes);
            return Err(error);
        }
        edits.paid.1.give(freed);
        edits.touch();
        edits.objects.extend(uncut(objects));
        edits.redacted |= redacted;
        drop(edits);
        Ok(())
    }

    /// Checks that the overlay is unchanged.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::StaleHandle`] once it changed.
    pub(crate) fn fresh(&self, operation: &'static str) -> Result<(), PdfError> {
        if self.overlay.edits().changes == self.changes {
            Ok(())
        } else {
            Err(PdfError::new(ErrorCode::StaleHandle, operation))
        }
    }

    /// Adds `import` and sets `objects`, and `trailer` where given, at once, as one change; nothing
    /// once the overlay changed.
    /// Counts `length`, the bytes of its file and of the files imported into it, as the file's and
    /// the larger of those and of the files imported here: an insert of a document into itself, or
    /// of one holding the same imports, counts them once. The changes made since the overlay began.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::StaleHandle`] once the overlay changed, [`ErrorCode::BudgetExceeded`] where
    /// their entries and the import do not fit.
    pub(crate) fn import(
        &self,
        import: Arc<Import>,
        (file, imported): (u64, u64),
        (objects, trailer): (Vec<(ObjectId, Object)>, Option<Dictionary>),
        operation: &'static str,
    ) -> Result<u64, PdfError> {
        let viewed = self.overlay.view.as_deref().map_or(0, View::imported);
        let mut edits = self.overlay.edits();
        if edits.changes != self.changes {
            return Err(PdfError::new(ErrorCode::StaleHandle, operation));
        }
        let new = objects
            .iter()
            .filter(|found| !edits.objects.contains_key(&found.0.number))
            .count();
        edits.room(new, operation)?;
        edits.paid.1.take(
            reserved::<Arc<Import>>(1).saturating_add(reserved::<Import>(1)),
            operation,
        )?;
        edits.touch();
        edits.next = edits.next.max(import.end());
        for (id, object) in objects {
            edits.next = edits.next.max(id.number.saturating_add(1));
            edits.put(id.number, (id.generation, object, 0), operation)?;
        }
        if let Some(changed) = trailer {
            edits.trailer = Some(Box::new(changed));
        }
        // After every number in use, so the imports stay in order.
        let extra = edits.extra.get_or_insert_default();
        extra.imports.push(import);
        extra.imported = extra
            .imported
            .max(imported.saturating_sub(viewed))
            .saturating_add(file);
        let changes = edits.changes;
        drop(edits);
        Ok(changes)
    }

    /// Makes the changes of `stage`, which [`Self::stage`] gave, at once, as one change; nothing
    /// once the overlay changed.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::StaleHandle`] once the overlay changed.
    pub(crate) fn merge(&self, stage: &Overlay, operation: &'static str) -> Result<(), PdfError> {
        let mut made = stage.edits();
        let mut edits = self.overlay.edits();
        if edits.changes != self.changes {
            return Err(PdfError::new(ErrorCode::StaleHandle, operation));
        }
        if made.changes < TOUCH {
            edits.leave();
        } else {
            edits.touch();
        }
        edits.next = edits.next.max(made.next);
        // An entry paid for twice pays for a later one.
        edits.paid.0 = edits.paid.0.saturating_add(replace(&mut made.paid.0, 0));
        edits.paid.1.absorb(&mut made.paid.1);
        edits.objects.extend(take(&mut made.objects));
        if let Some(extra) = made.extra.take() {
            let shared = &mut edits.extra.get_or_insert_default().copies;
            for (data, id) in extra.copies {
                // As in `share`.
                let _old = shared.remove(&data);
                let _none = shared.insert(data, id);
            }
        }
        drop(edits);
        drop(made);
        Ok(())
    }

    /// `overlay`, as it is now.
    pub(crate) fn new(overlay: &Arc<Overlay>) -> Self {
        Self {
            changes: overlay.edits().changes,
            overlay: Arc::clone(overlay),
        }
    }

    /// An overlay over this one, whose changes [`Self::merge`] makes here; its entries are charged
    /// to the memory budget of `store`'s document.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget.
    pub(crate) fn stage(
        &self,
        store: &Arc<Store>,
        operation: &'static str,
    ) -> Result<Overlay, PdfError> {
        Ok(Overlay::with_view(
            Box::new(Staged(self.again())),
            self.overlay.next(),
            store.hold(0, operation)?,
        ))
    }
}

impl Deref for Reading {
    type Target = Overlay;

    fn deref(&self) -> &Overlay {
        &self.overlay
    }
}

/// An overlay under one that holds changes to it not yet made.
#[derive(Debug)]
struct Staged(Reading);

impl View for Staged {
    fn changes(&self) -> u64 {
        self.0.changes()
    }

    fn generation(&self, objects: Objects<'_>, number: u32) -> Result<Option<u16>, PdfError> {
        self.0.generation(objects, number)
    }

    fn imported(&self) -> u64 {
        self.0.imported()
    }

    fn object<'view>(
        &'view self,
        objects: Objects<'view>,
        number: u32,
        edited: Option<(u16, Object)>,
        keys: Option<&[&[u8]]>,
        sequence: &mut Sequences<'view>,
    ) -> Result<Option<(u16, Object)>, PdfError> {
        match (edited, keys) {
            (Some(own), _) => Ok(Some(own)),
            (None, Some(wanted)) => self.0.get_entries(objects, number, wanted),
            (None, None) => self.0.get_in(objects, number, None, sequence),
        }
    }

    #[cfg(feature = "rendering")]
    fn referred(
        &self,
        objects: Objects<'_>,
        id: ObjectId,
        edited: Option<(u16, Object)>,
    ) -> Result<Option<ObjectId>, PdfError> {
        match edited {
            Some((generation, Object::Reference(next))) if generation == id.generation => {
                Ok(Some(next))
            }
            Some(_) => Ok(None),
            None => self.0.referred(objects, id),
        }
    }

    fn snapshot(
        &self,
        store: &Arc<Store>,
        operation: &'static str,
    ) -> Result<Box<dyn View>, PdfError> {
        let under = Arc::new(self.0.snapshot(store, operation)?);
        Ok(Box::new(Self(Reading::new(&under))))
    }
}

/// Objects computed or rewritten on read.
pub(crate) trait View: Debug + Send + Sync {
    /// The changes made to the viewed document, as [`Overlay::changes`] counts them.
    fn changes(&self) -> u64;

    /// The generation of object `number` when not changed; `None` when free or missing.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object or table, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the viewed document changed.
    fn generation(&self, objects: Objects<'_>, number: u32) -> Result<Option<u16>, PdfError>;

    /// The bytes of the files of the documents imported into the viewed document, as
    /// [`Reading::import`] counts them.
    fn imported(&self) -> u64;

    /// Object `number` read from `objects` and its generation, given `edited`, the overlay's own
    /// change of it, and of a dictionary or stream the entries `keys` wanted at least, where given,
    /// members of an object stream read on in `sequence`; `None` when free or missing.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the viewed document changed.
    fn object<'view>(
        &'view self,
        objects: Objects<'view>,
        number: u32,
        edited: Option<(u16, Object)>,
        keys: Option<&[&[u8]]>,
        sequence: &mut Sequences<'view>,
    ) -> Result<Option<(u16, Object)>, PdfError>;

    /// The id object `id` refers to, as [`Self::object`] gives it, read no further than that
    /// tells; none when it is no reference.
    ///
    /// # Errors
    ///
    /// As [`Self::object`]: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the viewed document changed.
    #[cfg(feature = "rendering")]
    fn referred(
        &self,
        objects: Objects<'_>,
        id: ObjectId,
        edited: Option<(u16, Object)>,
    ) -> Result<Option<ObjectId>, PdfError>;

    /// The view as it is now, of its viewed document as that is now, which later changes to that
    /// leave as it is, charged to the memory budget of `store`'s document, which asks.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::StaleHandle`] once the viewed document changed, [`ErrorCode::BudgetExceeded`]
    /// past the memory budget.
    fn snapshot(
        &self,
        store: &Arc<Store>,
        operation: &'static str,
    ) -> Result<Box<dyn View>, PdfError>;
}

/// What page lookups and attribute reads through an overlay keep.
#[derive(Debug, Default)]
struct Walked {
    /// The pages a page count found, with the changes and whether the store was rebuilt when it
    /// began, and the page tree's changes unless the overlay changed meanwhile.
    counts: Option<(u64, bool, u64, Option<u64>)>,
    /// Where the last walk to a page stopped, with the page tree's changes and whether the store was
    /// rebuilt when it began.
    cursor: Option<(u64, bool, Cursor)>,
    /// Where the last page lookup stopped, with the page tree's changes and whether the store was
    /// rebuilt when it began.
    descent: Option<(u64, bool, Vec<Stop>)>,
    /// What form fields share, with the changes and whether the store was rebuilt when it began, and
    /// its bytes counted.
    fields: Option<(u64, bool, Shared, Counted)>,
    /// The ladders page lookups keep, with the page tree's changes and whether the store was rebuilt
    /// when the last began.
    ladders: Option<(u64, bool, Ladders)>,
    /// The values of a key and `Parent` of page tree nodes read from the source, the last read
    /// first, and whether the store was rebuilt when they were read.
    nodes: (bool, VecDeque<Node>),
    /// The page index, with the changes and whether the store was rebuilt when its read began.
    pages: Option<(u64, bool, Arc<Pages>)>,
    /// The scans page index lookups keep, with the page tree's changes and whether the store was
    /// rebuilt when the last began.
    #[cfg(feature = "rendering")]
    scans: Option<(u64, bool, Arc<Scans>)>,
    /// The first node a walk found a wrong `Count` at, by number, 0 for a root written in the
    /// catalog, or kid it skipped, with the changes and whether the store was rebuilt when it
    /// began, and the deviation's message.
    wrong: Option<(u64, bool, u32, &'static str)>,
}

/// Cuts the room of `items` to what they hold; the bytes that frees.
fn fit<T>(items: &mut Vec<T>) -> u64 {
    let room = items.capacity();
    items.shrink_to_fit();
    reserved::<T>(room.saturating_sub(items.capacity()))
}

/// The generation of object `number` that its entry in `objects` gives; `None` when free or
/// missing (ISO 32000-2:2020, 7.5.4, 7.5.8.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged table under strict, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for a cross-reference stream in an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn stored_generation(
    objects: Objects<'_>,
    number: u32,
) -> Result<Option<u16>, PdfError> {
    Ok(match objects.entry(number)? {
        Some(entry) if entry.kind == XrefKind::InUse => Some(entry.generation),
        Some(entry) if entry.kind == XrefKind::Compressed => Some(0),
        Some(_) | None => None,
    })
}

/// `objects` as [`Edits`] holds them, no room cut.
fn uncut(objects: BTreeMap<u32, (u16, Object)>) -> impl Iterator<Item = (u32, (u16, Object, u32))> {
    objects
        .into_iter()
        .map(|(number, (generation, object))| (number, (generation, object, 0)))
}

/// The bytes [`Extra::copies`] takes for the data `copies`.
fn weight<'data>(copies: impl ExactSizeIterator<Item = &'data Arc<[u8]>>) -> u64 {
    let entries = mapped::<Arc<[u8]>, ObjectId>(copies.len());
    copies
        .map(|data| reserved::<u8>(data.len()))
        .fold(entries, u64::saturating_add)
}
