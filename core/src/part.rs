//! A part of a split: a run of a document's pages under a page tree of its own, its objects
//! rewritten as read so that it reaches no other page (ISO 32000-2:2020, 7.7.3).

use alloc::collections::{BTreeSet, VecDeque};
use alloc::sync::Arc;
use core::fmt::{self, Debug, Formatter};
use core::{iter, mem};
use std::sync::{Mutex, PoisonError};

use crate::carry::{Carried, Source};
use crate::forms::Fault;
use crate::input;
use crate::limits::reserved;
use crate::object_stream::Sequences;
use crate::objects::ObjectId;
use crate::overlay::{Dictionary, Object, Overlay, Reading, View, stored_generation};
use crate::page::display::{nearest_each, node_entries};
use crate::page::tree;
use crate::store::{Held, Objects, Store, work_limit};
use crate::syntax::{At, Token, Value};
use crate::used;
use crate::{ErrorCode, PdfError};

/// Kids read from the source at a time.
const BATCH: usize = 64;

/// The catalog entries a part keeps as they are (ISO 32000-2:2020, 7.7.2, 8.11.4, 14.3.2,
/// 14.11.5, 12.6.4.8).
const CARRIED: [&[u8]; 11] = [
    b"Extensions",
    b"Lang",
    b"MarkInfo",
    b"Metadata",
    b"OCProperties",
    b"OutputIntents",
    b"PageLayout",
    b"PageMode",
    b"URI",
    b"Version",
    b"ViewerPreferences",
];

/// Kids of a new page tree node.
pub(crate) const FANOUT: u32 = 64;

/// The attributes a page inherits (ISO 32000-2:2020, 7.7.3.4).
pub(crate) const INHERITED: [&[u8]; 4] = [b"CropBox", b"MediaBox", b"Resources", b"Rotate"];

/// The mark of a page tree node in [`Pages`].
const NODE: u32 = 1 << 31;

/// The operation errors name.
const OPERATION: &str = "Document::split";

/// A name tree kid's `Limits`, as read (ISO 32000-2:2020, 7.9.6).
#[derive(Clone, Debug)]
pub(crate) enum Bounds {
    /// Its first and last key.
    Held(Vec<u8>, Vec<u8>),
    /// Missing or not two strings.
    Missing,
    /// Not read yet.
    Unread,
}

/// Where a walk of the page tree stopped: the next page's index and the kids left per level.
#[derive(Debug)]
struct Cursor {
    /// The index of the next page.
    next: u32,
    /// The kids left, the root's first.
    stack: Vec<Level>,
}

/// Attributes a page inherits, as written, and the node holding its `Resources` when a direct
/// dictionary.
type Inherited = (Dictionary, Option<ObjectId>);

/// A document's pages in page tree order, its kids read a batch at a time (ISO 32000-2:2020,
/// 7.7.3.2).
pub(crate) struct Leaves {
    /// The nodes and pages it may still reach, one per object: more come only through a node
    /// reached twice.
    left: u32,
    /// The bytes served this thread past which it fails, as [`Overlay::walk_limit`] sets it when
    /// made, moved on by those served between calls of [`Self::next`].
    limit: u64,
    /// The bytes served this thread when [`Self::next`] last gave a page.
    paused: u64,
    /// Whether the store was rebuilt when it first skipped a kid, if it did.
    #[cfg(feature = "rendering")]
    skipped: Option<bool>,
    /// The nodes descended through, the root's first, and their kids left.
    stack: Vec<(ObjectId, Level)>,
}

impl Leaves {
    /// The pages of the document of `objects` and `overlay`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a catalog without a `Pages` reference or a root whose `Kids` are not an array of references, [`ErrorCode::BudgetExceeded`] when memory runs out; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn new(objects: Objects<'_>, overlay: &Overlay) -> Result<Self, PdfError> {
        let held = |root: ObjectId| -> Result<Option<Object>, PdfError> {
            Ok(overlay
                .get(objects, root.number)?
                .map(|(generation, catalog)| {
                    if generation == root.generation {
                        catalog
                    } else {
                        Object::Null
                    }
                }))
        };
        let (root, whole) = if let Some(edited) = overlay.edited_trailer() {
            let trailer = Object::Dictionary(edited);
            match trailer.get(b"Root") {
                Some(Object::Reference(id)) => (Some(Value::Reference(id)), held(id)?),
                _ => (None, Some(overlay.entry(objects, &trailer, b"Root")?)),
            }
        } else {
            let found = objects.root()?;
            let catalog = match found {
                Some(Value::Reference(id)) => held(id)?,
                _ => None,
            };
            (found, catalog)
        };
        let limit = overlay.walk_limit(objects)?;
        let named = if let Some(catalog) = whole {
            let Some(Object::Reference(top)) = catalog.get(b"Pages") else {
                return Err(objects.malformed());
            };
            top
        } else {
            // Read in place, as a render reads it: a catalog can be too large to hold.
            let catalog = objects.dictionary(root)?;
            let Some(Value::Reference(top)) = objects.get(catalog, b"Pages")? else {
                return Err(objects.malformed());
            };
            top
        };
        let top = tree::top(objects, overlay, named)?;
        Ok(Self {
            left: overlay.next().max(objects.size()),
            limit,
            paused: input::served(),
            #[cfg(feature = "rendering")]
            skipped: None,
            stack: vec![(top, Level::new(objects, overlay, top)?)],
        })
    }

    /// The next page; more nodes and pages than the document has objects, or a node within
    /// itself, is malformed; a kid [`tree::kid`] skips is skipped.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for more nodes and pages than objects, a node within itself, a kid no dictionary or `Kids` not an array of references, [`ErrorCode::LimitExceeded`] deeper than the depth limit, [`ErrorCode::BudgetExceeded`] when memory runs out; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn next(
        &mut self,
        objects: Objects<'_>,
        overlay: &Overlay,
    ) -> Result<Option<ObjectId>, PdfError> {
        let depth = usize::try_from(objects.depth_limit()).unwrap_or(usize::MAX);
        // What is done with each page between calls is not the walk's.
        self.limit = self
            .limit
            .saturating_add(input::served().saturating_sub(self.paused));
        while let Some(&mut (_, ref mut level)) = self.stack.last_mut() {
            let Some(id) = level.next(objects)? else {
                drop(self.stack.pop());
                continue;
            };
            objects.within_walk(self.limit)?;
            let Some((node, _)) = kind(objects, overlay, id)? else {
                #[cfg(feature = "rendering")]
                let _first = self.skipped.get_or_insert_with(|| objects.rebuilt());
                continue;
            };
            self.left = self
                .left
                .checked_sub(1)
                .ok_or_else(|| objects.malformed())?;
            if !node {
                self.paused = input::served();
                return Ok(Some(id));
            }
            if self.stack.len() >= depth {
                return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
            }
            if self.stack.iter().any(|entry| entry.0 == id) {
                return Err(objects.malformed());
            }
            self.stack.push((id, Level::new(objects, overlay, id)?));
        }
        Ok(None)
    }

    /// Whether the store was rebuilt since a kid was skipped, which it may hold after all
    /// (ISO 32000-2:2020, 7.5.4).
    #[cfg(feature = "rendering")]
    pub(crate) fn stale(&self, objects: Objects<'_>) -> bool {
        self.skipped
            .is_some_and(|rebuilt| rebuilt != objects.rebuilt())
    }
}

/// The kids of a page tree node left to read, a batch at a time.
#[derive(Debug)]
struct Level {
    /// Where the next batch starts in the source, until the array ends.
    at: Option<At>,
    /// Kids read and not taken.
    batch: VecDeque<ObjectId>,
    /// The most kids a node in an object stream can have: the document's objects.
    room: usize,
}

impl Level {
    /// Reads the next batch when none is left; all the kids in an object stream, whose data a
    /// later batch would decode again from its start.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a kid no reference or more kids in an object stream than objects, [`ErrorCode::BudgetExceeded`] when memory runs out; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn fill(&mut self, objects: Objects<'_>) -> Result<(), PdfError> {
        let Some(at) = self.at.filter(|_| self.batch.is_empty()) else {
            return Ok(());
        };
        let mut reader = objects.reader(at)?;
        self.at = None;
        // Kids skipped may outnumber the objects, so only all of them held is bounded so.
        let (size, room) = if at.packed().is_some() {
            (usize::MAX, self.room)
        } else {
            (BATCH, usize::MAX)
        };
        while self.batch.len() < size {
            match reader.item()? {
                Token::Reference(_) if self.batch.len() >= room => {
                    return Err(objects.malformed());
                }
                Token::Reference(id) => {
                    self.batch.try_reserve(1).map_err(|_error| {
                        PdfError::new(ErrorCode::BudgetExceeded, objects.operation())
                    })?;
                    self.batch.push_back(id);
                }
                Token::ArrayEnd => return Ok(()),
                Token::ArrayStart
                | Token::DictionaryEnd
                | Token::DictionaryStart
                | Token::Integer(_)
                | Token::Keyword(_)
                | Token::Name(_)
                | Token::Real(_)
                | Token::String(_) => return Err(objects.malformed()),
            }
        }
        self.at = Some(At::new(reader.position(), at.packed()));
        Ok(())
    }

    /// The kids of page tree node `id` of the document of `objects` and `overlay`; read from the
    /// source a batch at a time unless the overlay holds the node (ISO 32000-2:2020, 7.7.3.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for `Kids` not an array of references; otherwise as [`Level::fill`].
    fn new(objects: Objects<'_>, overlay: &Overlay, id: ObjectId) -> Result<Self, PdfError> {
        let malformed = || objects.malformed();
        let room = usize::try_from(overlay.next().max(objects.size())).unwrap_or(usize::MAX);
        if let Some((generation, node)) = overlay.get(objects, id.number)? {
            let kids = if generation == id.generation {
                overlay.entry(objects, &node, b"Kids")?
            } else {
                Object::Null
            };
            let Object::Array(items) = kids else {
                return Err(malformed());
            };
            let batch = items
                .iter()
                .map(|item| target(item).ok_or_else(malformed))
                .collect::<Result<_, _>>()?;
            return Ok(Self {
                at: None,
                batch,
                room,
            });
        }
        let node = objects.dictionary(Some(Value::Reference(id)))?;
        let array = match objects.get(node, b"Kids")? {
            Some(Value::Reference(kids)) => objects.resolve(kids)?.array(),
            found => found.as_ref().and_then(Value::array),
        }
        .ok_or_else(malformed)?;
        let mut reader = objects.reader(array)?;
        if reader.token()? != Token::ArrayStart {
            return Err(malformed());
        }
        let mut level = Self {
            at: Some(At::new(reader.position(), array.packed())),
            batch: VecDeque::new(),
            room,
        };
        level.fill(objects)?;
        Ok(level)
    }

    /// The next kid, taken.
    ///
    /// # Errors
    ///
    /// As [`Level::fill`].
    fn next(&mut self, objects: Objects<'_>) -> Result<Option<ObjectId>, PdfError> {
        self.fill(objects)?;
        Ok(self.batch.pop_front())
    }

    /// The next kid, not taken.
    ///
    /// # Errors
    ///
    /// As [`Level::fill`].
    fn peek(&mut self, objects: Objects<'_>) -> Result<Option<ObjectId>, PdfError> {
        self.fill(objects)?;
        Ok(self.batch.front().copied())
    }
}

/// A reading of a document's links and actions for the pages it keeps of it, each rewritten as
/// read so that it leads only to those (ISO 32000-2:2020, 12.3.2, 12.6.4.2).
pub(crate) trait Links {
    /// The catalog's `Dests`, kept once read (ISO 32000-2:2020, 12.3.2.4).
    ///
    /// # Errors
    ///
    /// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn dests(&self, objects: Objects<'_>) -> Result<Arc<Named>, PdfError>;

    /// Whether object `number` is an annotation only pages not kept list.
    fn foreign(&self, number: u32) -> bool;

    /// Whether object `number` is a form field or widget not kept that no page kept lists.
    fn gone(&self, number: u32) -> bool;

    /// Whether object `number` is a page of the document.
    fn is_page(&self, number: u32) -> bool;

    /// The widget that object `id`, a kid of a form field, is a reference to; else `id`.
    fn led(&self, id: ObjectId) -> ObjectId;

    /// Whether object `number` is a page or page tree node of the document not kept.
    fn outside(&self, number: u32) -> bool;

    /// The destinations the strings gathered name, once read.
    fn resolved(&self) -> Option<&Named>;

    /// The document read.
    fn source(&self) -> &Overlay;
}

/// Named destinations, sorted by key (ISO 32000-2:2020, 7.9.6, 12.3.2.4).
#[derive(Clone, Debug)]
pub(crate) struct Named {
    /// Keys and values.
    entries: Vec<(Vec<u8>, Object)>,
}

impl Named {
    /// The value of `key`, the first when held twice.
    pub(crate) fn find(&self, key: &[u8]) -> Option<Object> {
        let at = self
            .entries
            .partition_point(|entry| entry.0.as_slice() < key);
        self.entries
            .get(at)
            .filter(|entry| entry.0 == key)
            .map(|entry| entry.1.clone())
    }

    /// `entries`, sorted.
    pub(crate) fn new(mut entries: Vec<(Vec<u8>, Object)>) -> Self {
        entries.sort_by(|before, after| before.0.cmp(&after.0));
        Self { entries }
    }
}

/// The annotations pages list in `Annots`, each with the index of a page listing it, ascending,
/// and what they take of the memory budget (ISO 32000-2:2020, 12.5.2).
pub(crate) type Owners = Arc<(Vec<(u32, u32)>, Held)>;

/// Where a document's pages are in its page tree: 4 bytes per object.
pub(crate) struct Pages {
    /// Whether a page has annotations or actions.
    annotated: bool,
    /// The document's catalog.
    catalog: Object,
    /// The number of pages.
    count: u32,
    /// The work of the page cut last and its `Annots`, `Contents` and `Resources`, in syntax, and
    /// its resources as cut, none where kept.
    cut: Mutex<Option<(String, Option<Object>)>>,
    /// The catalog's `Dests`, once read.
    dests: Mutex<Option<Arc<Named>>>,
    /// Per object number: a page's index plus 1, [`NODE`] with the index of the first page
    /// under it for a page tree node, else 0; and what it takes of the memory budget.
    index: (Vec<u32>, Held),
    /// The page tree node looked up last and [`Pages::ancestors`] of it.
    inherited: Mutex<Option<(u32, Inherited)>>,
    /// Once read, [`Pages::owners`].
    owners: Mutex<Option<Owners>>,
    /// The root page tree node.
    top: ObjectId,
    /// Where the last walk stopped, which a walk from there or later goes on from, so parts
    /// taken in order read each node once.
    walked: Mutex<Option<Cursor>>,
}

impl Pages {
    /// The attributes `parent`, a page's parent of the document of `objects` and `overlay`, and
    /// its ancestors give the page, each from the nearest that has it (ISO 32000-2:2020, 7.7.3.4).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a `Parent` neither null nor a dictionary or, in strict mode, an ancestor met again, [`ErrorCode::LimitExceeded`] in strict mode for ancestors deeper than the depth limit; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn ancestors(
        &self,
        objects: Objects<'_>,
        overlay: &Overlay,
        parent: &Object,
    ) -> Result<Inherited, PdfError> {
        let last = || {
            self.inherited
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        let start = target(parent).map(|id| id.number);
        let cached = last()
            .as_ref()
            .filter(|entry| Some(entry.0) == start)
            .map(|entry| entry.1.clone());
        if let Some(found) = cached {
            return Ok(found);
        }
        let mut found = (Dictionary::new(), None);
        let all = nearest_each(
            objects,
            overlay,
            parent,
            (INHERITED, true),
            |(written, _, holder)| (written, holder),
        )?;
        for (key, nearest) in INHERITED.into_iter().zip(all) {
            if let Some((written, holder)) = nearest {
                if key == b"Resources" && matches!(written, Object::Dictionary(_)) {
                    found.1 = holder;
                }
                found.0.push((key.to_vec(), written));
            }
        }
        if let Some(number) = start {
            *last() = Some((number, found.clone()));
        }
        Ok(found)
    }

    /// Whether a page has annotations or actions.
    pub(crate) const fn annotated(&self) -> bool {
        self.annotated
    }

    /// The number of pages.
    pub(crate) const fn count(&self) -> u32 {
        self.count
    }

    /// As [`used::pruned`], sets on `page` of the document of `objects` and `overlay` its cut
    /// `Resources`, within the work of a render shared by `pages` pages; whether it did
    /// (ISO 32000-2:2020, 7.8.3).
    ///
    /// # Errors
    ///
    /// As [`used::pruned`]: [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn cut(
        &self,
        objects: Objects<'_>,
        overlay: &Overlay,
        page: &mut Object,
        pages: usize,
    ) -> Result<bool, PdfError> {
        let last = || self.cut.lock().unwrap_or_else(PoisonError::into_inner);
        let work = work_limit(objects, 0)
            .checked_div(u64::try_from(pages).unwrap_or(u64::MAX))
            .unwrap_or(0);
        // Pages that share these share what they use; no stream is direct (7.3.8.1).
        let mut key = String::new();
        let mut entries = vec![Object::Integer(i64::try_from(work).unwrap_or(i64::MAX))];
        for name in [&b"Annots"[..], b"Contents", b"Resources"] {
            entries.push(page.get(name).unwrap_or(Object::Null));
        }
        Object::Array(entries).syntax(&mut key);
        let cached = last()
            .as_ref()
            .filter(|entry| entry.0 == key)
            .map(|entry| entry.1.clone());
        let found = if let Some(found) = cached {
            found
        } else {
            let made = used::pruned(objects, overlay, page, work)?;
            *last() = Some((key, made.clone()));
            made
        };
        let cut = found.is_some();
        if let Some(resources) = found {
            page.set(b"Resources", Some(resources));
        }
        Ok(cut)
    }

    /// The pages at `indices`, sorted, by number: where among `indices` and the number.
    pub(crate) fn numbers<'pages>(
        &'pages self,
        indices: &'pages [u32],
    ) -> impl Iterator<Item = (usize, u32)> + 'pages {
        self.index
            .0
            .iter()
            .zip(0..=u32::MAX)
            .filter_map(|(&tag, number)| {
                let index = (tag < NODE).then(|| tag.checked_sub(1)).flatten()?;
                Some((indices.binary_search(&index).ok()?, number))
            })
    }

    /// The pages not at `indices`, sorted, and the page tree nodes, by number, ascending, and
    /// whether each is a node.
    pub(crate) fn others<'pages>(
        &'pages self,
        indices: &'pages [u32],
    ) -> impl Iterator<Item = (u32, bool)> + 'pages {
        self.index
            .0
            .iter()
            .zip(0..=u32::MAX)
            .filter_map(|(&tag, number)| match tag {
                0 => None,
                _ if tag >= NODE => Some((number, true)),
                _ => indices
                    .binary_search(&tag.saturating_sub(1))
                    .is_err()
                    .then_some((number, false)),
            })
    }

    /// Page `all` of the document of `objects` and `overlay` without its parent and article beads,
    /// the attributes it inherits its own, as written, and the node of a direct `Resources` it
    /// took; a parent the document does not number, a part's new node, gives none
    /// (ISO 32000-2:2020, 7.7.3.3, 7.7.3.4, 12.4.3).
    ///
    /// # Errors
    ///
    /// As [`Pages::ancestors`].
    pub(crate) fn own(
        &self,
        objects: Objects<'_>,
        overlay: &Overlay,
        all: Dictionary,
    ) -> Result<Inherited, PdfError> {
        let parent = all
            .iter()
            .find(|entry| entry.0 == b"Parent")
            .map_or(Object::Null, |entry| entry.1.clone());
        let mut entries = Vec::with_capacity(all.len());
        for entry in all {
            if !(matches!(entry.0.as_slice(), b"B" | b"Parent")
                || INHERITED.contains(&entry.0.as_slice()) && !present(objects, overlay, &entry.1)?)
            {
                entries.push(entry);
            }
        }
        let mut holder = None;
        if target(&parent).is_none_or(|up| up.number < overlay.next())
            && INHERITED
                .iter()
                .any(|key| !entries.iter().any(|entry| entry.0 == *key))
        {
            let (given, node) = self.ancestors(objects, overlay, &parent)?;
            for (key, value) in given {
                if !entries.iter().any(|entry| entry.0 == key) {
                    if key == b"Resources" {
                        holder = node;
                    }
                    entries.push((key, value));
                }
            }
        }
        Ok((entries, holder))
    }

    /// [`Owners`] of the document of `objects` and `overlay`, read once, taken from the memory
    /// budget of `store`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn owners(
        &self,
        objects: Objects<'_>,
        overlay: &Overlay,
        store: &Arc<Store>,
    ) -> Result<Owners, PdfError> {
        let cached = self
            .owners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(found) = cached {
            return Ok(found);
        }
        let (mut charge, mut owners) = (objects.memory(), Vec::new());
        for (&tag, number) in self.index.0.iter().zip(0..=u32::MAX) {
            let Some(at) = (tag < NODE).then(|| tag.checked_sub(1)).flatten() else {
                continue;
            };
            let Some(generation) = overlay.generation(objects, number)? else {
                continue;
            };
            let page = overlay.resolve(objects, ObjectId { generation, number })?;
            if let Object::Array(items) = overlay.entry(objects, &page, b"Annots")? {
                charge.reserve(&mut owners, items.len(), objects.operation())?;
                owners.extend(items.iter().filter_map(target).map(|id| (id.number, at)));
            }
        }
        owners.sort_unstable();
        let mut held = store.hold(0, objects.operation())?;
        held.keep(&mut charge, reserved::<(u32, u32)>(owners.capacity()));
        let made = Arc::new((owners, held));
        *self.owners.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&made));
        Ok(made)
    }

    /// The index of page `number`, when it is a page.
    pub(crate) fn page(&self, number: u32) -> Option<u32> {
        let tag = self.tag(number);
        (tag < NODE).then(|| tag.checked_sub(1)).flatten()
    }

    /// The pages of the document of `objects` and `overlay`, in page tree order, the index taken
    /// from the memory budget of `store`, the document asking; a node or page reached twice is
    /// malformed. A `Count` other than the pages under its node's `Kids` records a deviation, and
    /// the overlay keeps the pages and whether one was wrong, as a page count does
    /// (ISO 32000-2:2020, 7.7.3.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a catalog without a `Pages` reference, a node or page reached twice, a kid no dictionary, `Kids` not an array of references, or a `Count` wrong in strict mode, [`ErrorCode::LimitExceeded`] for more objects than the object limit, a tree deeper than the depth limit, too many pages or no memory for the index, [`ErrorCode::BudgetExceeded`] past the memory budget or when memory for kids runs out; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    pub(crate) fn read(
        objects: Objects<'_>,
        overlay: &Overlay,
        store: &Arc<Store>,
    ) -> Result<Self, PdfError> {
        tree::settled(objects, || Self::read_once(objects, overlay, store))
    }

    /// [`Self::read`], of the store as it is.
    ///
    /// # Errors
    ///
    /// As [`Self::read`].
    fn read_once(
        objects: Objects<'_>,
        overlay: &Overlay,
        store: &Arc<Store>,
    ) -> Result<Self, PdfError> {
        let malformed = || objects.malformed();
        let limit = || PdfError::new(ErrorCode::LimitExceeded, objects.operation());
        let mut catalog = overlay.catalog(objects)?.1;
        let Some(Object::Reference(named)) = catalog.get(b"Pages") else {
            return Err(malformed());
        };
        // Each part copies the catalog, and has a form of its own.
        catalog.set(b"AcroForm", None);
        let top = tree::top(objects, overlay, named)?;
        let size = objects.slots(overlay.next().max(objects.size()))?;
        let held = store.hold(reserved::<u32>(size), objects.operation())?;
        // Reserved whole, so no growth holds two copies.
        let mut index = Vec::new();
        index.try_reserve_exact(size).map_err(|_error| limit())?;
        index.resize(size, 0);
        *slot(&mut index, top.number).ok_or_else(malformed)? = NODE;
        let (mut annotated, mut count) = (false, 0_u32);
        let key = (overlay.changes(), objects.rebuilt());
        let mut right = true;
        // Each open node, its `Count` where a whole number, the pages before it and whether a kid
        // was skipped under it.
        let open = |id: ObjectId, before: u32| -> Result<_, PdfError> {
            let declared = tree::taken(objects, overlay, None, id)?.map(|(_, pages)| pages);
            Ok((
                Level::new(objects, overlay, id)?,
                id,
                declared,
                before,
                false,
            ))
        };
        let walked = overlay.walk_limit(objects)?;
        let mut stack = vec![open(top, 0)?];
        let depth = usize::try_from(objects.depth_limit()).unwrap_or(usize::MAX);
        while let Some(&mut (ref mut level, holder, declared, before, ref mut skipped)) =
            stack.last_mut()
        {
            let Some(id) = level.next(objects)? else {
                let under = *skipped;
                // A kid skipped leaves the pages it held unknown.
                if !under && declared != Some(u64::from(count.saturating_sub(before))) {
                    right = false;
                    overlay.keep_wrong(key, (holder.number, tree::WRONG));
                    objects.deviation("7.7.3.2", tree::WRONG, Some(holder.number), None)?;
                }
                drop(stack.pop());
                if let Some(parent) = stack.last_mut() {
                    parent.4 |= under;
                }
                continue;
            };
            objects.within_walk(walked)?;
            let Some((node, annotations)) = kind(objects, overlay, id)? else {
                *skipped = true;
                right = false;
                continue;
            };
            let mark = slot(&mut index, id.number)
                .filter(|mark| **mark == 0)
                .ok_or_else(malformed)?;
            if node {
                *mark = NODE | count;
                if stack.len() >= depth {
                    return Err(limit());
                }
                stack.push(open(id, count)?);
            } else {
                count = count
                    .checked_add(1)
                    .filter(|&next| next < NODE)
                    .ok_or_else(limit)?;
                *mark = count;
                annotated |= annotations;
            }
        }
        overlay.keep_count(key, u64::from(count));
        if right {
            overlay.keep_right(key);
        }
        Ok(Self {
            annotated,
            catalog,
            count,
            cut: Mutex::new(None),
            dests: Mutex::new(None),
            index: (index, held),
            inherited: Mutex::new(None),
            owners: Mutex::new(None),
            top,
            walked: Mutex::new(None),
        })
    }

    /// The generation of page tree node `number` of the document of `objects` and `overlay` and
    /// its `Resources` when a direct dictionary, else null, from [`Pages::ancestors`] when that
    /// found it there last; none when free or missing (ISO 32000-2:2020, 7.7.3.4).
    ///
    /// # Errors
    ///
    /// As [`Pages::ancestors`].
    fn resources(
        &self,
        objects: Objects<'_>,
        overlay: &Overlay,
        number: u32,
    ) -> Result<Option<(u16, Object)>, PdfError> {
        let cached = self
            .inherited
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|entry| {
                let holder = entry.1.1.filter(|id| id.number == number)?;
                let found = entry.1.0.iter().find(|key| key.0 == b"Resources")?;
                Some((holder.generation, found.1.clone()))
            });
        if cached.is_some() {
            return Ok(cached);
        }
        let Some(generation) = overlay.generation(objects, number)? else {
            return Ok(None);
        };
        // Not followed: a reference is no shared dictionary.
        let written = node_entries(
            objects,
            overlay,
            ObjectId { generation, number },
            b"Resources",
        )?
        .ok()
        .and_then(|entries| entries.0)
        .filter(|value| matches!(value, Object::Dictionary(_)));
        Ok(Some((generation, written.unwrap_or(Object::Null))))
    }

    /// The index of page `number`, or of the first page under page tree node `number`.
    fn start(&self, number: u32) -> Option<u32> {
        match self.tag(number) {
            0 => None,
            tag if tag >= NODE => Some(tag & !NODE),
            tag => tag.checked_sub(1),
        }
    }

    /// The entry of object `number`.
    fn tag(&self, number: u32) -> u32 {
        usize::try_from(number)
            .ok()
            .and_then(|at| self.index.0.get(at))
            .copied()
            .unwrap_or_default()
    }

    /// Gives `visit` the pages from `from` to before `until`, in order, reading only the page
    /// tree nodes that hold them, through `overlay`, from where `cursor` stopped when it stopped
    /// at or before `from`, and leaves `cursor` where it stops (ISO 32000-2:2020, 7.7.3.2).
    ///
    /// # Errors
    ///
    /// What `visit` fails with; [`ErrorCode::LimitExceeded`] deeper than the depth limit; otherwise as [`Level::new`].
    fn walk(
        &self,
        (objects, overlay): (Objects<'_>, &Overlay),
        (from, until): (u32, u32),
        cursor: &mut Option<Cursor>,
        visit: &mut dyn FnMut(ObjectId) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        let depth = usize::try_from(objects.depth_limit()).unwrap_or(usize::MAX);
        let mut stack = match cursor.take() {
            Some(found) if found.next <= from => found.stack,
            Some(_) | None => vec![Level::new(objects, overlay, self.top)?],
        };
        while let Some(level) = stack.last_mut() {
            let Some(id) = level.next(objects)? else {
                drop(stack.pop());
                continue;
            };
            // A kid followed by one starting at or before `from` holds none of the pages.
            if level
                .peek(objects)?
                .and_then(|next| self.start(next.number))
                .is_some_and(|next| next <= from)
            {
                continue;
            }
            // A kid `Pages::read` skipped.
            let Some(start) = self.start(id.number) else {
                continue;
            };
            if start >= until {
                level.batch.push_front(id);
                *cursor = Some(Cursor { next: until, stack });
                return Ok(());
            }
            if self.tag(id.number) >= NODE {
                if stack.len() >= depth {
                    return Err(PdfError::new(ErrorCode::LimitExceeded, OPERATION));
                }
                stack.push(Level::new(objects, overlay, id)?);
                continue;
            }
            if start >= from {
                visit(id)?;
            }
        }
        Ok(())
    }
}

impl Debug for Pages {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pages")
            .field("annotated", &self.annotated)
            .field("count", &self.count)
            .finish_non_exhaustive()
    }
}

/// Pages `first..end` of a document under new page tree nodes numbered from `base`.
#[derive(Debug)]
pub(crate) struct Part {
    /// The first new node's number.
    base: u32,
    /// The new node built last and its number.
    built: Mutex<Option<(u32, Object)>>,
    /// The document's catalog.
    catalog: Object,
    /// One past the part's last page.
    end: u32,
    /// The part's first page.
    first: u32,
    /// The form fields it keeps, once [`Part::prepare`] has found them; shared by snapshots.
    form: Option<Arc<Carried>>,
    /// New nodes per level, the pages' parents first, the root last.
    levels: Vec<u32>,
    /// The part's pages, when [`Part::prepare`] has listed them, and what they take of the
    /// memory budget; shared by snapshots.
    listed: Option<Arc<(Vec<ObjectId>, Held)>>,
    /// The document's [`Owners`], when [`Part::prepare`] has listed its pages.
    owners: Option<Owners>,
    /// The document's pages.
    pages: Arc<Pages>,
    /// The destinations the strings its open action and its pages' links and actions name name,
    /// null when none, once [`Part::prepare`] has read them.
    resolved: Option<Named>,
    /// The document's changes, as when split.
    source: Reading,
    /// The document's shared state.
    store: Arc<Store>,
    /// One more than the highest object number the source holds.
    stored: u32,
}

impl Part {
    /// The new catalog: the page tree, the carried entries, the page labels from the part's
    /// first page and an open action into the part, one leading elsewhere left out; `MarkInfo`
    /// goes with the structure tree (ISO 32000-2:2020, 7.7.2, 12.3.2, 12.4.2, 14.7.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a page label tree with a kid direct or reached twice or a key no integer, [`ErrorCode::LimitExceeded`] for one deeper than the depth limit; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    pub(crate) fn catalog(&self) -> Result<Dictionary, PdfError> {
        let objects = self.store.objects(OPERATION);
        let mut entries = carried(objects, &self.source, &self.catalog, reference(self.root()))?;
        let labels = self.labels(objects)?;
        if !labels.is_empty() {
            entries.push((
                b"PageLabels".to_vec(),
                Object::Dictionary(vec![(b"Nums".to_vec(), Object::Array(labels))]),
            ));
        }
        let action = self.source.entry(objects, &self.catalog, b"OpenAction")?;
        if !matches!(action, Object::Null)
            && let Some(kept) = self.open(objects, action)?
        {
            entries.push((b"OpenAction".to_vec(), kept));
        }
        Ok(entries)
    }

    /// The part's form: the fields it keeps and what the document's gives them; none without any
    /// (ISO 32000-2:2020, 12.7.3).
    pub(crate) fn form(&self) -> Option<Object> {
        self.form.as_deref().and_then(Carried::form)
    }

    /// Whether object `number` is a form field or widget kept.
    fn keeps(&self, number: u32) -> bool {
        self.form.as_deref().is_some_and(|form| form.keeps(number))
    }

    /// The part's page label ranges, keys and dictionaries of a number tree's `Nums`: the range
    /// of its first page from 0, its `St` moved on, then those starting in the part
    /// (ISO 32000-2:2020, 7.9.7, 12.4.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a kid direct or reached twice or a key no integer, [`ErrorCode::LimitExceeded`] for a tree deeper than the depth limit; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    fn labels(&self, objects: Objects<'_>) -> Result<Vec<Object>, PdfError> {
        let source = &*self.source;
        let malformed = || objects.malformed();
        let mut labels = Vec::new();
        let mut stack = vec![(source.entry(objects, &self.catalog, b"PageLabels")?, 0)];
        let mut seen = BTreeSet::new();
        let mut before: Option<(i64, Object)> = None;
        let (first, end) = (i64::from(self.first), i64::from(self.end));
        while let Some((node, depth)) = stack.pop() {
            if let Object::Array(kids) = source.entry(objects, &node, b"Kids")? {
                if depth >= objects.depth_limit() {
                    return Err(PdfError::new(ErrorCode::LimitExceeded, OPERATION));
                }
                for kid in kids.into_iter().rev() {
                    let (child, reached) = source.ended(objects, kid)?;
                    if !reached.is_some_and(|id| seen.insert(id.number)) {
                        return Err(malformed());
                    }
                    stack.push((child, depth.saturating_add(1)));
                }
                continue;
            }
            let Object::Array(pairs) = source.entry(objects, &node, b"Nums")? else {
                continue;
            };
            let mut items = pairs.into_iter();
            while let (Some(key), Some(value)) = (items.next(), items.next()) {
                let Object::Integer(start) = source.direct(objects, key)? else {
                    return Err(malformed());
                };
                let label = source.direct(objects, value)?;
                if start <= first {
                    before = Some((start, label));
                } else if start < end {
                    labels.push(Object::Integer(start.saturating_sub(first)));
                    labels.push(label);
                } else {
                    break;
                }
            }
        }
        if let Some((start, mut label)) = before {
            let at = match source.entry(objects, &label, b"St")? {
                Object::Integer(found) => found,
                Object::Array(_)
                | Object::Boolean(_)
                | Object::Dictionary(_)
                | Object::Name(_)
                | Object::Null
                | Object::Real(_)
                | Object::Reference(_)
                | Object::Stream(..)
                | Object::String(_) => 1,
            };
            label.set(
                b"St",
                Some(Object::Integer(
                    at.saturating_add(first.saturating_sub(start)),
                )),
            );
            labels.insert(0, label);
            labels.insert(0, Object::Integer(0));
        }
        Ok(labels)
    }

    /// The level and index of new node `number`.
    fn locate(&self, number: u32) -> Option<(usize, u32)> {
        let mut offset = number.checked_sub(self.base)?;
        for (at, &nodes) in self.levels.iter().enumerate() {
            if offset < nodes {
                return Some((at.saturating_add(1), offset));
            }
            offset = offset.saturating_sub(nodes);
        }
        None
    }

    /// A part of `pages`, those from `first` to before `end`, of the document of `source` and
    /// `store`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] when its new nodes and catalog would take object numbers past the last.
    pub(crate) fn new(
        (source, store): (&Reading, &Arc<Store>),
        pages: &Arc<Pages>,
        (first, end): (u32, u32),
    ) -> Result<Self, PdfError> {
        let objects = store.objects(OPERATION);
        let mut levels = Vec::new();
        let mut below = end.saturating_sub(first);
        loop {
            let nodes = below.div_ceil(FANOUT);
            levels.push(nodes);
            if nodes <= 1 {
                break;
            }
            below = nodes;
        }
        let base = source.next();
        // Room for the nodes and the catalog.
        let _last: u32 = levels
            .iter()
            .try_fold(base, |sum, &nodes| sum.checked_add(nodes))
            .and_then(|sum| sum.checked_add(1))
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, OPERATION))?;
        Ok(Self {
            base,
            built: Mutex::new(None),
            catalog: pages.catalog.clone(),
            end,
            first,
            form: None,
            levels,
            listed: None,
            owners: None,
            pages: Arc::clone(pages),
            resolved: None,
            source: source.again(),
            store: Arc::clone(store),
            stored: objects.size(),
        })
    }

    /// The first object number after the new nodes.
    pub(crate) fn next(&self) -> u32 {
        self.number(self.levels.len().saturating_add(1), 0)
    }

    /// The new node `index` of `level`, 1 the pages' parents: a page tree node over its share of
    /// the part's pages (ISO 32000-2:2020, 7.7.3.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] for a level whose pages overflow a count; otherwise as [`Pages::walk`].
    fn node(&self, objects: Objects<'_>, level: usize, index: u32) -> Result<Object, PdfError> {
        let limit = || PdfError::new(ErrorCode::LimitExceeded, OPERATION);
        let pages = self.end.saturating_sub(self.first);
        let span = u32::try_from(level)
            .ok()
            .and_then(|power| u64::from(FANOUT).checked_pow(power))
            .ok_or_else(limit)?;
        let low = u64::from(index).saturating_mul(span);
        let count = low
            .saturating_add(span)
            .min(u64::from(pages))
            .saturating_sub(low);
        let below = level.checked_sub(2).map_or(pages, |lower| {
            self.levels.get(lower).copied().unwrap_or_default()
        });
        let start = index.saturating_mul(FANOUT);
        let stop = start.saturating_add(FANOUT).min(below);
        let mut kids = Vec::new();
        if let Some(listed) = self
            .listed
            .as_deref()
            .map(|found| &found.0)
            .filter(|_| level == 1)
        {
            let range = usize::try_from(start).ok().zip(usize::try_from(stop).ok());
            kids.extend(
                range
                    .and_then(|(from, until)| listed.get(from..until))
                    .unwrap_or_default()
                    .iter()
                    .map(|&id| Object::Reference(id)),
            );
        } else if level == 1 {
            let range = (
                self.first.saturating_add(start),
                self.first.saturating_add(stop),
            );
            let mut walked = self
                .pages
                .walked
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            self.pages
                .walk((objects, &self.source), range, &mut walked, &mut |id| {
                    kids.push(Object::Reference(id));
                    Ok(())
                })?;
        } else {
            let lower = level.saturating_sub(1);
            kids.extend((start..stop).map(|kid| reference(self.number(lower, kid))));
        }
        let mut node = vec![
            (b"Type".to_vec(), Object::Name(b"Pages".to_vec())),
            (b"Kids".to_vec(), Object::Array(kids)),
            (
                b"Count".to_vec(),
                Object::Integer(i64::try_from(count).map_err(|_error| limit())?),
            ),
        ];
        if level < self.levels.len() {
            let parent = index.checked_div(FANOUT).unwrap_or_default();
            node.push((
                b"Parent".to_vec(),
                reference(self.number(level.saturating_add(1), parent)),
            ));
        }
        Ok(Object::Dictionary(node))
    }

    /// The number of the new node `index` of `level`, 1 the pages' parents.
    fn number(&self, level: usize, index: u32) -> u32 {
        self.levels
            .get(..level.saturating_sub(1))
            .unwrap_or_default()
            .iter()
            .fold(self.base, |sum, &nodes| sum.saturating_add(nodes))
            .saturating_add(index)
    }

    /// The open action `action` when it leads to a page of the part: a destination made
    /// explicit or a `GoTo` action to one, without a next action (ISO 32000-2:2020, 12.3.2,
    /// 12.6.2, 12.6.4.2).
    ///
    /// # Errors
    ///
    /// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    fn open(&self, objects: Objects<'_>, action: Object) -> Result<Option<Object>, PdfError> {
        let Object::Dictionary(_) = action else {
            return Ok(match aim(self, objects, action)? {
                Some((explicit, false)) => Some(explicit),
                Some((_, true)) | None => None,
            });
        };
        let Some(destination) = alone(objects, &self.source, &action)? else {
            return Ok(None);
        };
        Ok(match aim(self, objects, destination)? {
            Some((explicit, false)) => Some(Object::Dictionary(vec![
                (b"S".to_vec(), Object::Name(b"GoTo".to_vec())),
                (b"D".to_vec(), explicit),
            ])),
            Some((_, true)) | None => None,
        })
    }

    /// `object`, page `at` of the part, as [`Pages::own`] with its new parent.
    ///
    /// # Errors
    ///
    /// As [`Pages::own`].
    fn page(
        &self,
        objects: Objects<'_>,
        object: Object,
        at: u32,
    ) -> Result<(Object, Option<ObjectId>), PdfError> {
        let Object::Dictionary(all) = object else {
            return Ok((object, None));
        };
        let (mut entries, holder) = self.pages.own(objects, &self.source, all)?;
        let node = self.number(1, at.checked_div(FANOUT).unwrap_or_default());
        entries.push((b"Parent".to_vec(), reference(node)));
        Ok((Object::Dictionary(entries), holder))
    }

    /// The part's index of object `number` when it is one of its pages.
    fn position(&self, number: u32) -> Option<u32> {
        self.pages
            .page(number)
            .filter(|&at| self.first <= at && at < self.end)
            .map(|at| at.saturating_sub(self.first))
    }

    /// Finds the fields of `form`, the document's, the part keeps, as [`Source::carried`] does,
    /// lists the part's pages, when one of the document's has annotations or actions, and reads
    /// the destinations the strings its open action and its pages' links and actions name name,
    /// in one pass over the name tree; then, unless `allow_loss`, fails with
    /// [`ErrorCode::LossRefused`] when a link or a `GoTo` action of a page or an annotation leads
    /// to a page outside the part, or an `IRT` or `Popup` to its annotation (ISO 32000-2:2020,
    /// 7.9.6, 12.3.2.4, 12.5.6.2, 12.5.6.5, 12.6.3, 12.6.4.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LossRefused`] as above or for a signed field, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Malformed`] for a damaged page tree or a `Dests` name tree node reached twice, [`ErrorCode::LimitExceeded`] for either deeper than the depth limit; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    pub(crate) fn prepare(
        &mut self,
        form: Option<&Source>,
        allow_loss: bool,
    ) -> Result<(), PdfError> {
        let objects = self.store.objects(OPERATION);
        if let Some(source) = form {
            let run = self.first..self.end;
            let flags = (run == (0..self.pages.count), allow_loss);
            let kept = source
                .carried(&self.store, iter::once(run), flags, OPERATION)
                .map_err(|error| Fault::from(error).refused(allow_loss))?;
            self.form = Some(Arc::new(kept));
        }
        let (mut keys, mut seen) = (Vec::new(), BTreeSet::new());
        let action = self.source.entry(objects, &self.catalog, b"OpenAction")?;
        if let Object::String(key) = action {
            keys.push(key);
        } else {
            actions(self, objects, vec![action], (&mut keys, &mut seen))?;
        }
        // Listed only where read again: a list held costs 8 bytes a page, and nodes built in order
        // walk the tree once, each from where the last walk stopped (7.7.3.2).
        let mut held = None;
        let mut listed = Vec::new();
        if self.pages.annotated {
            let count = usize::try_from(self.end.saturating_sub(self.first)).unwrap_or(usize::MAX);
            held = Some(self.store.hold(reserved::<ObjectId>(count), OPERATION)?);
            listed
                .try_reserve_exact(count)
                .map_err(|_error| PdfError::new(ErrorCode::BudgetExceeded, OPERATION))?;
            let mut walked = self
                .pages
                .walked
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            self.pages.walk(
                (objects, &self.source),
                (self.first, self.end),
                &mut walked,
                &mut |id| {
                    listed.push(id);
                    let page = self.source.resolve(objects, id)?;
                    gather(self, objects, &page, (&mut keys, &mut seen))
                },
            )?;
        }
        let resolved = resolve(objects, (&self.source, &self.catalog), keys)?;
        self.resolved = Some(resolved);
        let Some(charged) = held else {
            return Ok(());
        };
        self.owners = Some(self.pages.owners(objects, &self.source, &self.store)?);
        if !allow_loss {
            seen.clear();
            for &id in &listed {
                let page = self.source.resolve(objects, id)?;
                refuse_links(self, objects, &page, &mut seen)?;
            }
        }
        self.listed = Some(Arc::new((listed, charged)));
        Ok(())
    }

    /// Object `number` of the document and its generation.
    ///
    /// # Errors
    ///
    /// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn raw<'view>(
        &self,
        objects: Objects<'view>,
        number: u32,
        sequence: &mut Sequences<'view>,
    ) -> Result<Option<(u16, Object)>, PdfError> {
        if let Some(found) = self.source.get(objects, number)? {
            return Ok(Some(found));
        }
        if number >= self.stored {
            return Ok(None);
        }
        let Some(generation) = stored_generation(objects, number)? else {
            return Ok(None);
        };
        Ok(Some((
            generation,
            objects.owned_in(ObjectId { generation, number }, sequence, None)?,
        )))
    }

    /// The new root node's number.
    fn root(&self) -> u32 {
        self.number(self.levels.len(), 0)
    }
}

impl Links for Part {
    fn dests(&self, objects: Objects<'_>) -> Result<Arc<Named>, PdfError> {
        dests(objects, (&self.source, &self.catalog), &self.pages.dests)
    }

    fn foreign(&self, number: u32) -> bool {
        self.owners.as_deref().is_some_and(|owners| {
            let from = owners.0.partition_point(|owner| owner.0 < number);
            let mut listing = owners
                .0
                .get(from..)
                .unwrap_or_default()
                .iter()
                .take_while(|owner| owner.0 == number)
                .peekable();
            listing.peek().is_some()
                && !listing.any(|owner| self.first <= owner.1 && owner.1 < self.end)
        })
    }

    fn gone(&self, number: u32) -> bool {
        self.form.as_deref().is_some_and(|form| form.gone(number))
    }

    fn is_page(&self, number: u32) -> bool {
        self.pages.page(number).is_some()
    }

    fn led(&self, id: ObjectId) -> ObjectId {
        self.form.as_deref().map_or(id, |form| form.led(id))
    }

    fn outside(&self, number: u32) -> bool {
        self.pages.tag(number) != 0 && self.position(number).is_none()
    }

    fn resolved(&self) -> Option<&Named> {
        self.resolved.as_ref()
    }

    fn source(&self) -> &Overlay {
        &self.source
    }
}

impl View for Part {
    fn changes(&self) -> u64 {
        self.source.changes()
    }

    fn generation(&self, objects: Objects<'_>, number: u32) -> Result<Option<u16>, PdfError> {
        self.source.fresh(objects.operation())?;
        if self.locate(number).is_some() {
            return Ok(Some(0));
        }
        self.source.generation(objects, number)
    }

    fn imported(&self) -> u64 {
        self.source.imported()
    }

    fn object<'view>(
        &'view self,
        objects: Objects<'view>,
        number: u32,
        edited: Option<(u16, Object)>,
        keys: Option<&[&[u8]]>,
        sequence: &mut Sequences<'view>,
    ) -> Result<Option<(u16, Object)>, PdfError> {
        self.source.fresh(objects.operation())?;
        // Rebuilding its pages is not held to the per-object limit.
        let rebuilding = objects.unchecked();
        // What a page edited here draws the source does not hold.
        let cut =
            edited.is_none() && keys.is_none_or(|wanted| wanted.contains(&b"Resources".as_slice()));
        // A widget changed or added here keeps its parent.
        let parent = match edited {
            Some((_, ref own)) if number >= self.base || self.keeps(number) => {
                own.get(b"Parent").filter(|_| is_widget(own))
            }
            Some(_) | None => None,
        };
        let form = self.form.as_deref().filter(|_| edited.is_none());
        let found = match edited {
            Some(own) => Some(own),
            None => match self.locate(number) {
                Some((level, index)) => {
                    objects.ensure_free()?;
                    let mut built = self.built.lock().unwrap_or_else(PoisonError::into_inner);
                    let node = if let Some(last) = built.as_ref().filter(|last| last.0 == number) {
                        last.1.clone()
                    } else {
                        let made = self.node(rebuilding, level, index)?;
                        *built = Some((number, made.clone()));
                        made
                    };
                    drop(built);
                    Some((0, node))
                }
                // A node's direct `Resources`, which its pages here share.
                None if self.pages.tag(number) >= NODE => {
                    self.pages.resources(rebuilding, &self.source, number)?
                }
                None if self.outside(number) || self.gone(number) => self
                    .source
                    .generation(objects, number)?
                    .map(|generation| (generation, Object::Null)),
                None if self.position(number).is_some() => {
                    self.raw(rebuilding, number, sequence)?
                }
                None => match form {
                    Some(fields) => fields.object((rebuilding, &self.source), number, || {
                        self.raw(objects, number, sequence)
                    })?,
                    None => self.raw(objects, number, sequence)?,
                },
            },
        };
        let Some((generation, read)) = found else {
            return Ok(None);
        };
        let Some(at) = self.position(number) else {
            let mut cleaned = clean(self, rebuilding, read)?;
            if parent.is_some() {
                cleaned.set(b"Parent", parent);
            }
            if let Some(fields) = form {
                fields.adopt(number, &mut cleaned);
            }
            return Ok(Some((generation, cleaned)));
        };
        let (mut page, holder) = self.page(rebuilding, read, at)?;
        let pages = usize::try_from(self.end.saturating_sub(self.first));
        let pruned = cut
            && self.pages.cut(
                objects,
                &self.source,
                &mut page,
                pages.unwrap_or(usize::MAX),
            )?;
        // Uncut, a node's direct `Resources` is served at its number, which `clean` leaves out.
        let shared = holder
            .filter(|_| !pruned)
            .map(Object::Reference)
            .or_else(|| page.get(b"Resources"))
            .filter(|value| target(value).is_some_and(|id| self.pages.tag(id.number) >= NODE));
        let mut cleaned = clean(self, rebuilding, page)?;
        if shared.is_some() {
            cleaned.set(b"Resources", shared);
        }
        Ok(Some((generation, cleaned)))
    }

    #[cfg(feature = "rendering")]
    fn referred(
        &self,
        objects: Objects<'_>,
        id: ObjectId,
        edited: Option<(u16, Object)>,
    ) -> Result<Option<ObjectId>, PdfError> {
        let number = id.number;
        // The source's, as it is but where it refers to a page outside.
        if edited.is_none()
            && self.locate(number).is_none()
            && self.position(number).is_none()
            && !self.outside(number)
            && !self.gone(number)
        {
            self.source.fresh(objects.operation())?;
            let next = self.source.referred(objects, id)?;
            return Ok(next.filter(|found| !self.outside(found.number) && !self.gone(found.number)));
        }
        let found = self.object(
            objects,
            number,
            edited,
            Some(&[]),
            &mut Sequences::default(),
        )?;
        Ok(match found {
            Some((generation, Object::Reference(next))) if generation == id.generation => {
                Some(next)
            }
            Some(_) | None => None,
        })
    }

    fn snapshot(
        &self,
        store: &Arc<Store>,
        operation: &'static str,
    ) -> Result<Box<dyn View>, PdfError> {
        self.source.fresh(operation)?;
        let source = Arc::new(self.source.snapshot(store, operation)?);
        Ok(Box::new(Self {
            base: self.base,
            built: Mutex::new(None),
            catalog: self.catalog.clone(),
            end: self.end,
            first: self.first,
            form: self.form.as_ref().map(Arc::clone),
            levels: self.levels.clone(),
            listed: self.listed.as_ref().map(Arc::clone),
            owners: self.owners.as_ref().map(Arc::clone),
            pages: Arc::clone(&self.pages),
            resolved: self.resolved.clone(),
            source: Reading::new(&source),
            store: Arc::clone(&self.store),
            stored: self.stored,
        }))
    }
}

/// Adds to `keys` the strings by which the `GoTo` actions among `actions` and the actions
/// after them name destinations, each action object once by `seen` (ISO 32000-2:2020,
/// 12.3.2.4, 12.6.2, 12.6.4.2).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn actions(
    links: &dyn Links,
    objects: Objects<'_>,
    actions: Vec<Object>,
    (keys, seen): (&mut Vec<Vec<u8>>, &mut BTreeSet<u32>),
) -> Result<(), PdfError> {
    let source = links.source();
    let _: bool = gotos(links, objects, actions, seen, &mut |destination| {
        if let Object::String(key) = source.direct(objects, destination)? {
            keys.push(key);
        }
        Ok(false)
    })?;
    Ok(())
}

/// `destination`, explicit, and whether its page is not kept; `None` when it names
/// no page of the document (ISO 32000-2:2020, 12.3.2).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn aim(
    links: &dyn Links,
    objects: Objects<'_>,
    destination: Object,
) -> Result<Option<(Object, bool)>, PdfError> {
    let mut found = links.source().direct(objects, destination)?;
    if matches!(found, Object::Name(_) | Object::String(_)) {
        found = named(links, objects, found)?;
    }
    if matches!(found, Object::Dictionary(_)) {
        found = links.source().entry(objects, &found, b"D")?;
    }
    let Object::Array(items) = found else {
        return Ok(None);
    };
    let Some(&Object::Reference(page)) = items.first() else {
        return Ok(None);
    };
    if !links.is_page(page.number) {
        return Ok(None);
    }
    Ok(Some((Object::Array(items), links.outside(page.number))))
}

/// The destination of `action` of the document of `objects` and `overlay` when it is a `GoTo`
/// action without a next action (ISO 32000-2:2020, 7.3.10, 12.6.2, 12.6.4.2).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn alone(
    objects: Objects<'_>,
    overlay: &Overlay,
    action: &Object,
) -> Result<Option<Object>, PdfError> {
    let next = overlay.entry(objects, action, b"Next")?;
    Ok(goto(objects, overlay, action)?.filter(|_| matches!(next, Object::Null)))
}

/// Gives `visit` each annotation of `page` of the document of `objects` and `source`
/// (ISO 32000-2:2020, 12.5.2).
///
/// # Errors
///
/// What `visit` fails with; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn annotations(
    objects: Objects<'_>,
    source: &Overlay,
    page: &Object,
    visit: &mut dyn FnMut(Object) -> Result<(), PdfError>,
) -> Result<(), PdfError> {
    if let Object::Array(items) = source.entry(objects, page, b"Annots")? {
        // Packed annotations are read on, each from the one before.
        let mut sequence = Sequences::default();
        for item in items {
            visit(source.direct_in(objects, item, &mut sequence)?)?;
        }
    }
    Ok(())
}

/// Whether a `GoTo` action of `holder`, an annotation or a page, in its `A` or `AA` or after
/// them, leads to a page not kept, each action object once by `seen`
/// (ISO 32000-2:2020, 12.6.2, 12.6.3, 12.6.4.2).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn astray(
    links: &dyn Links,
    objects: Objects<'_>,
    holder: &Object,
    seen: &mut BTreeSet<u32>,
) -> Result<bool, PdfError> {
    let actions = triggered(objects, links.source(), holder)?;
    gotos(links, objects, actions, seen, &mut |destination| {
        Ok(matches!(aim(links, objects, destination)?, Some((_, true))))
    })
}

/// Whether `object` is a `GoTo` action to a page not kept (ISO 32000-2:2020,
/// 12.6.4.2).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn astray_goto(
    links: &dyn Links,
    objects: Objects<'_>,
    object: &Object,
) -> Result<bool, PdfError> {
    if object.get(b"D").is_none() {
        return Ok(false);
    }
    let Some(destination) = goto(objects, links.source(), object)? else {
        return Ok(false);
    };
    Ok(matches!(aim(links, objects, destination)?, Some((_, true))))
}

/// A new catalog of the document of `objects` and `source`, whose catalog is `catalog`: its page
/// tree `pages` and the carried entries; `MarkInfo` goes with the structure tree
/// (ISO 32000-2:2020, 7.7.2, 14.7.1).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn carried(
    objects: Objects<'_>,
    source: &Overlay,
    catalog: &Object,
    pages: Object,
) -> Result<Dictionary, PdfError> {
    let mut entries = vec![
        (b"Type".to_vec(), Object::Name(b"Catalog".to_vec())),
        (b"Pages".to_vec(), pages),
    ];
    let tagged = !matches!(
        source.entry(objects, catalog, b"StructTreeRoot")?,
        Object::Null
    );
    for key in CARRIED {
        if let Some(value) = catalog.get(key)
            && !(key == b"MarkInfo" && tagged)
        {
            entries.push((key.to_vec(), value));
        }
    }
    Ok(entries)
}

/// `object` without references to pages, page tree nodes, form fields and widgets not kept, nor an
/// `IRT` or `Popup` to their annotations; one to a reference to a widget is one to the widget.
///
/// A `GoTo` action to a page outside it is its next action, or null without one
/// (ISO 32000-2:2020, 12.5.6.2, 12.6.2, 12.6.4.2).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn clean(
    links: &dyn Links,
    objects: Objects<'_>,
    object: Object,
) -> Result<Object, PdfError> {
    Ok(match object {
        Object::Reference(given) => {
            let id = links.led(given);
            if links.outside(id.number) || links.gone(id.number) {
                Object::Null
            } else {
                Object::Reference(id)
            }
        }
        Object::Array(items) => Object::Array(
            items
                .into_iter()
                .map(|item| clean(links, objects, item))
                .collect::<Result<_, _>>()?,
        ),
        Object::Dictionary(_) if astray_goto(links, objects, &object)? => {
            // An action is a dictionary (Table 166, 194): of several next, the first, the
            // rest lost as allowed.
            let next = match object.take(b"Next") {
                Some(Object::Array(items)) => items.into_iter().next(),
                other => other,
            };
            clean(links, objects, next.unwrap_or(Object::Null))?
        }
        Object::Dictionary(entries) => Object::Dictionary(cleaned(links, objects, entries)?),
        Object::Stream(entries, data) => Object::Stream(cleaned(links, objects, entries)?, data),
        other @ (Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::String(_)) => other,
    })
}

/// `entries`, links rewritten, values cleaned.
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn cleaned(
    links: &dyn Links,
    objects: Objects<'_>,
    entries: Dictionary,
) -> Result<Dictionary, PdfError> {
    let rewritten = if entries
        .iter()
        .any(|entry| matches!(entry.0.as_slice(), b"A" | b"D" | b"Dest" | b"Subtype"))
    {
        link(links, objects, entries)?
    } else {
        entries
    };
    rewritten
        .into_iter()
        .map(|(key, value)| Ok((key, clean(links, objects, value)?)))
        .collect()
}

/// The `Dests` of `catalog` of the document of `objects` and `source`, kept in `kept` once read
/// (ISO 32000-2:2020, 12.3.2.4).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn dests(
    objects: Objects<'_>,
    (source, catalog): (&Overlay, &Object),
    kept: &Mutex<Option<Arc<Named>>>,
) -> Result<Arc<Named>, PdfError> {
    let held = kept.lock().unwrap_or_else(PoisonError::into_inner).clone();
    if let Some(found) = held {
        return Ok(found);
    }
    let entries = match source.entry(objects, catalog, b"Dests")? {
        Object::Dictionary(entries) => entries,
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => Dictionary::new(),
    };
    let made = Arc::new(Named::new(entries));
    *kept.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&made));
    Ok(made)
}

/// Whether `key` of `object` refers to an annotation only pages not kept list.
fn foreign(links: &dyn Links, object: &Object, key: &[u8]) -> bool {
    matches!(object.get(key), Some(Object::Reference(id)) if links.foreign(id.number))
}

/// Adds to `gathered` the strings by which `page` and its annotations name destinations, as
/// [`names`] does (ISO 32000-2:2020, 12.3.2.4, 12.5.2).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn gather(
    links: &dyn Links,
    objects: Objects<'_>,
    page: &Object,
    (keys, seen): (&mut Vec<Vec<u8>>, &mut BTreeSet<u32>),
) -> Result<(), PdfError> {
    names(links, objects, page, (&mut *keys, &mut *seen))?;
    annotations(objects, links.source(), page, &mut |annotation| {
        names(links, objects, &annotation, (&mut *keys, &mut *seen))
    })
}

/// The destination of `object` of the document of `objects` and `overlay` when it is a `GoTo`
/// action (ISO 32000-2:2020, 7.3.10, 12.6.4.2).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn goto(
    objects: Objects<'_>,
    overlay: &Overlay,
    object: &Object,
) -> Result<Option<Object>, PdfError> {
    Ok(match overlay.entry(objects, object, b"S")? {
        Object::Name(kind) if kind == b"GoTo" => object.get(b"D"),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => None,
    })
}

/// Gives `visit` the destination of each `GoTo` action among `actions` and the actions after
/// them, in order, until it returns true; whether it did.
///
/// Each action object is read once by `seen` (ISO 32000-2:2020, 12.6.2, 12.6.4.2).
///
/// # Errors
///
/// What `visit` fails with; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn gotos(
    links: &dyn Links,
    objects: Objects<'_>,
    mut actions: Vec<Object>,
    seen: &mut BTreeSet<u32>,
    visit: &mut dyn FnMut(Object) -> Result<bool, PdfError>,
) -> Result<bool, PdfError> {
    let source = links.source();
    actions.reverse();
    while let Some(held) = actions.pop() {
        if let Object::Reference(id) = held
            && !seen.insert(id.number)
        {
            continue;
        }
        match source.direct(objects, held)? {
            Object::Array(more) => actions.extend(more.into_iter().rev()),
            action @ Object::Dictionary(_) => {
                if let Some(destination) = goto(objects, source, &action)?
                    && visit(destination)?
                {
                    return Ok(true);
                }
                actions.extend(action.get(b"Next"));
            }
            Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => {}
        }
    }
    Ok(false)
}

/// Whether `object` is a widget annotation (ISO 32000-2:2020, 12.5.6.19).
fn is_widget(object: &Object) -> bool {
    matches!(object.get(b"Subtype"), Some(Object::Name(kind)) if kind == b"Widget")
}

/// The kid of `kids` whose `Limits` hold `key`, searched by them, and its last key; the
/// `Limits` read kept in `limits` (ISO 32000-2:2020, 7.9.6).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn kid(
    source: &Overlay,
    objects: Objects<'_>,
    (kids, limits): (&[Object], &mut [Bounds]),
    key: &[u8],
) -> Result<Option<(Object, Vec<u8>)>, PdfError> {
    let (mut low, mut high) = (0, kids.len());
    while low < high {
        let middle =
            low.saturating_add(high.saturating_sub(low).checked_div(2).unwrap_or_default());
        let Some(slot) = limits.get_mut(middle) else {
            return Ok(None);
        };
        let kid = || kids.get(middle).cloned().unwrap_or(Object::Null);
        if matches!(slot, Bounds::Unread) {
            let child = source.direct(objects, kid())?;
            *slot = match source.entry(objects, &child, b"Limits")? {
                Object::Array(pair) => {
                    let mut bounds = pair.into_iter();
                    match (bounds.next(), bounds.next()) {
                        (Some(Object::String(first)), Some(Object::String(last))) => {
                            Bounds::Held(first, last)
                        }
                        _ => Bounds::Missing,
                    }
                }
                Object::Boolean(_)
                | Object::Dictionary(_)
                | Object::Integer(_)
                | Object::Name(_)
                | Object::Null
                | Object::Real(_)
                | Object::Reference(_)
                | Object::Stream(..)
                | Object::String(_) => Bounds::Missing,
            };
        }
        // Taken and put back, so neither key is copied but on a match.
        let Bounds::Held(first, last) = mem::replace(slot, Bounds::Missing) else {
            return Ok(None);
        };
        let found = if key < first.as_slice() {
            high = middle;
            None
        } else if key > last.as_slice() {
            low = middle.saturating_add(1);
            None
        } else {
            Some(last.clone())
        };
        *slot = Bounds::Held(first, last);
        if let Some(held) = found {
            return Ok(Some((kid(), held)));
        }
    }
    Ok(None)
}

/// Whether kid `id` of the document of `objects` and `overlay` is a page tree node, else a page,
/// and whether a page has annotations or actions (ISO 32000-2:2020, 7.7.3).
///
/// Read without its kids; none where [`tree::kid`] skips it.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] under strict for a kid skipped; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn kind(
    objects: Objects<'_>,
    overlay: &Overlay,
    id: ObjectId,
) -> Result<Option<(bool, bool)>, PdfError> {
    Ok(
        match tree::kid(objects, overlay, id, &[b"Kids", b"Annots", b"AA"])? {
            Some((tree::Read::Held(object), node)) => Some((
                node,
                object.get(b"Annots").is_some() || object.get(b"AA").is_some(),
            )),
            Some((tree::Read::Stored(dictionary), node)) => Some((
                node,
                objects.get(dictionary, b"Annots")?.is_some()
                    || objects.get(dictionary, b"AA")?.is_some(),
            )),
            None => None,
        },
    )
}

/// `entries` with a destination named or to a page kept made explicit, a link to one
/// outside it without `Dest` and `A`, a widget without its field, which one kept is given after.
///
/// An `IRT` to an annotation of a page not kept goes with `RT`, a `Popup` to one alone
/// (ISO 32000-2:2020, 12.3.2, 12.5.6.2, 12.5.6.5, 12.6.4.2, 12.7.4.1).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn link(
    links: &dyn Links,
    objects: Objects<'_>,
    entries: Dictionary,
) -> Result<Dictionary, PdfError> {
    let mut object = Object::Dictionary(entries);
    if let Some(destination) = goto(objects, links.source(), &object)?
        && let Some((explicit, false)) = aim(links, objects, destination)?
    {
        object.set(b"D", Some(explicit));
    }
    let lost = lost(links, objects, &object)? || unnamed(links, objects, &object)?;
    if lost {
        object.set(b"Dest", None);
        object.set(b"A", None);
    }
    if !lost
        && let Some(destination) = object.get(b"Dest")
        && let Some((explicit, _)) = aim(links, objects, destination)?
    {
        object.set(b"Dest", Some(explicit));
    }
    if is_widget(&object) {
        object.set(b"Parent", None);
    }
    if foreign(links, &object, b"IRT") {
        object.set(b"IRT", None);
        object.set(b"RT", None);
    }
    if foreign(links, &object, b"Popup") {
        object.set(b"Popup", None);
    }
    let Object::Dictionary(kept) = object else {
        return Ok(Dictionary::new());
    };
    Ok(kept)
}

/// Whether `object`, an annotation, links to a page not kept by its `Dest` or a
/// `GoTo` action (ISO 32000-2:2020, 12.5.6.5, 12.6.4.2).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn lost(
    links: &dyn Links,
    objects: Objects<'_>,
    object: &Object,
) -> Result<bool, PdfError> {
    if let Some(destination) = object.get(b"Dest")
        && let Some((_, true)) = aim(links, objects, destination)?
    {
        return Ok(true);
    }
    let action = links.source().entry(objects, object, b"A")?;
    let Some(destination) = goto(objects, links.source(), &action)? else {
        return Ok(false);
    };
    Ok(matches!(aim(links, objects, destination)?, Some((_, true))))
}

/// The destination `name` names, by the catalog's `Dests` for a name and, for a string
/// [`Part::prepare`] gathered, its `Dests` name tree; null when none (ISO 32000-2:2020,
/// 7.9.6, 12.3.2.4).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn named(
    links: &dyn Links,
    objects: Objects<'_>,
    name: Object,
) -> Result<Object, PdfError> {
    let found = match name {
        Object::Name(key) => links.dests(objects)?.find(&key),
        Object::String(key) => links.resolved().and_then(|held| held.find(&key)),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..) => None,
    };
    links
        .source()
        .direct(objects, found.unwrap_or(Object::Null))
}

/// Adds to `keys` the strings by which `holder`, an annotation or a page, names destinations.
///
/// Those of its `Dest` and of the `GoTo` actions of its `A` and `AA`, as [`actions`] adds them
/// (ISO 32000-2:2020, 12.3.2.4, 12.6.2, 12.6.3).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn names(
    links: &dyn Links,
    objects: Objects<'_>,
    holder: &Object,
    gathered: (&mut Vec<Vec<u8>>, &mut BTreeSet<u32>),
) -> Result<(), PdfError> {
    let source = links.source();
    if let Some(Object::String(key)) = holder
        .get(b"Dest")
        .map(|found| source.direct(objects, found))
        .transpose()?
    {
        gathered.0.push(key);
    }
    actions(
        links,
        objects,
        triggered(objects, source, holder)?,
        gathered,
    )
}

/// Whether `value`, of the document of `objects` and `source`, is other than null, followed through references (ISO 32000-2:2020, 7.3.9).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn present(
    objects: Objects<'_>,
    source: &Overlay,
    value: &Object,
) -> Result<bool, PdfError> {
    Ok(match *value {
        Object::Null => false,
        Object::Reference(id) => {
            !matches!(source.direct(objects, Object::Reference(id))?, Object::Null)
        }
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Real(_)
        | Object::Stream(..)
        | Object::String(_) => true,
    })
}

/// A reference to object `number`, generation 0.
const fn reference(number: u32) -> Object {
    Object::Reference(ObjectId {
        generation: 0,
        number,
    })
}

/// Fails with [`ErrorCode::LossRefused`] when a part of the document of `objects` and `overlay`
/// would lose its encryption, unless that is a `part`, or an entry of its catalog.
///
/// Those entries: an XFA form or, unless `fields` are kept, form fields, a structure tree,
/// bookmarks, name trees but destinations, threads, associated files, document actions, an open
/// action other than a destination or a `GoTo` action without a next one, or any other entry a part
/// neither keeps nor rewrites (ISO 32000-2:2020, 7.6, 7.7.2, 7.7.4, 12.3.3, 12.4.3, 12.6.2, 12.6.3,
/// 12.7, 14.7, 14.13). When `copies`, pages copied within that document, which keeps them, not its
/// encryption, bookmarks, document actions, open action, or embedded file and JavaScript name
/// trees.
///
/// # Errors
///
/// [`ErrorCode::LossRefused`] as above, [`ErrorCode::Malformed`] for a catalog no dictionary; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn refuse(
    objects: Objects<'_>,
    overlay: &Overlay,
    (part, copies, fields): (bool, bool, bool),
) -> Result<(), PdfError> {
    let held = |object: &Object, key: &[u8]| {
        overlay
            .entry(objects, object, key)
            .map(|found| !matches!(found, Object::Null))
    };
    let Object::Dictionary(catalog) = overlay.catalog(objects)?.1 else {
        return Err(objects.malformed());
    };
    let mut lost = objects.security().is_some() && !part && !copies;
    for (key, value) in catalog {
        if copies && matches!(key.as_slice(), b"AA" | b"OpenAction" | b"Outlines") {
            continue;
        }
        lost |= match key.as_slice() {
            b"Dests" | b"PageLabels" | b"Pages" | b"Type" => false,
            b"OpenAction" => match overlay.direct(objects, value)? {
                action @ Object::Dictionary(_) => alone(objects, overlay, &action)?.is_none(),
                Object::Array(_)
                | Object::Boolean(_)
                | Object::Integer(_)
                | Object::Name(_)
                | Object::Null
                | Object::Real(_)
                | Object::Reference(_)
                | Object::Stream(..)
                | Object::String(_) => false,
            },
            b"AcroForm" => {
                let form = overlay.direct(objects, value)?;
                let filled = matches!(
                    overlay.entry(objects, &form, b"Fields")?,
                    Object::Array(items) if !items.is_empty()
                );
                // Beside fields, an XFA form that cannot be read is lost too.
                filled && !fields
                    || held(&form, b"XFA")
                        .or_else(|error| if filled { Ok(true) } else { Err(error) })?
            }
            b"Names" => match overlay.direct(objects, value)? {
                Object::Dictionary(trees) => {
                    let mut other = false;
                    for (tree, root) in trees {
                        let kept = matches!(tree.as_slice(), b"EmbeddedFiles" | b"JavaScript");
                        other |= tree != b"Dests"
                            && !(copies && kept)
                            && !matches!(overlay.direct(objects, root)?, Object::Null);
                    }
                    other
                }
                Object::Array(_)
                | Object::Boolean(_)
                | Object::Integer(_)
                | Object::Name(_)
                | Object::Null
                | Object::Real(_)
                | Object::Reference(_)
                | Object::Stream(..)
                | Object::String(_) => false,
            },
            b"Outlines" => held(&overlay.direct(objects, value)?, b"First")?,
            other if CARRIED.contains(&other) => false,
            _ => !matches!(overlay.direct(objects, value)?, Object::Null),
        };
    }
    if lost {
        return Err(PdfError::new(ErrorCode::LossRefused, objects.operation()));
    }
    Ok(())
}

/// Fails with [`ErrorCode::LossRefused`] when a `GoTo` action of `page` or a link or `GoTo`
/// action of one of its annotations leads to a page not kept, or its `IRT` or `Popup` to that
/// page's annotation.
///
/// Each action object is read once by `seen` (ISO 32000-2:2020, 12.5.6.2, 12.5.6.5, 12.6.3,
/// 12.6.4.2).
///
/// # Errors
///
/// [`ErrorCode::LossRefused`] as above; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn refuse_links(
    links: &dyn Links,
    objects: Objects<'_>,
    page: &Object,
    seen: &mut BTreeSet<u32>,
) -> Result<(), PdfError> {
    let refused = || PdfError::new(ErrorCode::LossRefused, objects.operation());
    if astray(links, objects, page, seen)? {
        return Err(refused());
    }
    annotations(objects, links.source(), page, &mut |annotation| {
        if foreign(links, &annotation, b"IRT")
            || foreign(links, &annotation, b"Popup")
            || lost(links, objects, &annotation)?
            || astray(links, objects, &annotation, seen)?
        {
            return Err(refused());
        }
        Ok(())
    })
}

/// The destinations `keys`, sorted and each once, name in the `Dests` name tree of `catalog` of
/// the document of `objects` and `source`, null when none.
///
/// Read in one pass: each node once, only those whose `Limits` hold a key, a kid's `Limits`
/// read at most twice per key; a node reached twice is malformed (ISO 32000-2:2020, 7.9.6,
/// 12.3.2.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a node reached twice, [`ErrorCode::LimitExceeded`] for a tree deeper than the depth limit; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn resolve(
    objects: Objects<'_>,
    (source, catalog): (&Overlay, &Object),
    mut keys: Vec<Vec<u8>>,
) -> Result<Named, PdfError> {
    keys.sort_unstable();
    keys.dedup();
    if keys.is_empty() {
        return Ok(Named::new(Vec::new()));
    }
    let malformed = || objects.malformed();
    let mut values = vec![Object::Null; keys.len()];
    let mut filled = vec![false; keys.len()];
    let names = source.entry(objects, catalog, b"Names")?;
    let root = names.get(b"Dests").unwrap_or(Object::Null);
    let mut stack = vec![(root, 0..keys.len(), 0_u32)];
    let mut seen = BTreeSet::new();
    while let Some((held, range, depth)) = stack.pop() {
        if depth > objects.depth_limit() {
            return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
        }
        let (node, reached) = source.ended(objects, held)?;
        if reached.is_some_and(|id| !seen.insert(id.number)) {
            return Err(malformed());
        }
        let wanted = keys.get(range.clone()).unwrap_or_default();
        if let Object::Array(pairs) = source.entry(objects, &node, b"Names")? {
            let mut items = pairs.into_iter();
            while let (Some(name), Some(value)) = (items.next(), items.next()) {
                let Object::String(key) = source.direct(objects, name)? else {
                    continue;
                };
                let Ok(offset) = wanted.binary_search(&key) else {
                    continue;
                };
                let at = range.start.saturating_add(offset);
                if let (Some(slot), Some(done)) = (values.get_mut(at), filled.get_mut(at))
                    && !*done
                {
                    *slot = value;
                    *done = true;
                }
            }
            continue;
        }
        let Object::Array(kids) = source.entry(objects, &node, b"Kids")? else {
            continue;
        };
        let mut limits = vec![Bounds::Unread; kids.len()];
        let mut at = range.start;
        while let Some(key) = keys.get(at).filter(|_| at < range.end) {
            let Some((kid, last)) = kid(source, objects, (&kids, &mut limits), key)? else {
                at = at.saturating_add(1);
                continue;
            };
            let rest = keys.get(at..range.end).unwrap_or_default();
            let end = at.saturating_add(rest.partition_point(|other| *other <= last));
            stack.push((kid, at..end, depth.saturating_add(1)));
            at = end;
        }
    }
    Ok(Named::new(keys.into_iter().zip(values).collect()))
}

/// The entry of `index` for object `number`.
fn slot(index: &mut [u32], number: u32) -> Option<&mut u32> {
    index.get_mut(usize::try_from(number).ok()?)
}

/// The object `value` refers to, when a reference.
const fn target(value: &Object) -> Option<ObjectId> {
    if let &Object::Reference(id) = value {
        Some(id)
    } else {
        None
    }
}

/// The actions `holder`, an annotation or a page, of the document of `objects` and `overlay` runs:
/// its `A` and the values of its `AA` (ISO 32000-2:2020, 12.6.2, 12.6.3).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn triggered(
    objects: Objects<'_>,
    overlay: &Overlay,
    holder: &Object,
) -> Result<Vec<Object>, PdfError> {
    let mut actions: Vec<Object> = holder.get(b"A").into_iter().collect();
    if let Object::Dictionary(triggers) = overlay.entry(objects, holder, b"AA")? {
        actions.extend(triggers.into_iter().map(|entry| entry.1));
    }
    Ok(actions)
}

/// Whether `object`, an annotation, names by its `Dest` or a `GoTo` action a destination the
/// document does not define, which would else name one of another (ISO 32000-2:2020, 12.3.2.4).
///
/// # Errors
///
/// As [`named`].
fn unnamed(links: &dyn Links, objects: Objects<'_>, object: &Object) -> Result<bool, PdfError> {
    let action = links.source().entry(objects, object, b"A")?;
    let destinations = [object.get(b"Dest"), goto(objects, links.source(), &action)?];
    for destination in destinations.into_iter().flatten() {
        let found = links.source().direct(objects, destination)?;
        if matches!(found, Object::Name(_) | Object::String(_))
            && matches!(named(links, objects, found)?, Object::Null)
        {
            return Ok(true);
        }
    }
    Ok(false)
}
