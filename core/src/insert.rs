//! Pages of one document inserted into another, copying nothing (ISO 32000-2:2020, 7.7.3).
//!
//! The source's objects are read through a snapshot of it, numbered after the target's, their
//! links rewritten as read.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use core::mem;
use std::sync::Mutex;

use crate::arrange::InsertPagesOptions;
use crate::carry::fit::{Copy, Fit, Names, Target};
use crate::carry::{self, Carried, Ends, Tree};
use crate::document::{Placed, place};
use crate::forms::{Fault, limited, outgrown};
use crate::limits::{Charge, mapped};
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object, Overlay, Produce, Reading, stored_generation};
use crate::page::tree;
use crate::part::{
    self, FANOUT, INHERITED, Leaves, Links, Named, Pages, clean, gather, present, refuse_links,
    resolve,
};
use crate::pull::{Pull, room};
use crate::store::{Held, Objects, Store};
use crate::stream;
use crate::writer::CHUNK;
use crate::{ErrorCode, PdfError};

/// US Letter, the media box of a page without one (ISO 32000-2:2020, 7.7.3.3).
const LETTER: [i64; 4] = [0, 0, 612, 792];

/// The operation.
const OPERATION: &str = "Document::insert_pages";

/// What an insert adds to the target: objects by number, the kids its node takes and, where changed,
/// its trailer.
type Added = (Vec<(ObjectId, Object)>, Vec<Object>, Option<Dictionary>);

/// The form fields of a document inserted, for the document that gets them.
struct Fields<'doc> {
    /// Leave out what cannot be kept.
    allow_loss: bool,
    /// Whether the document inserts into itself.
    itself: bool,
    /// Their names and those of the fonts their `DA`s name.
    names: Names<'doc>,
    /// The objects of the document that gets them.
    objects: Objects<'doc>,
    /// Its changes.
    overlay: &'doc Overlay,
    /// Its state.
    store: &'doc Arc<Store>,
    /// The fields.
    tree: Arc<Tree>,
}

impl<'doc> Fields<'doc> {
    /// Adds to the document's form what `copies`, one per mention of pages, keep of the fields of
    /// the source of `import`, later copies' objects numbered from `next`, each new or changed
    /// object into `added`, its growth taken from `charge`; gives `import` the first and returns
    /// the others (ISO 32000-2:2020, 12.7.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LossRefused`] without `allow_loss` for a form with `XFA`, [`ErrorCode::LimitExceeded`] past the last object number, [`ErrorCode::BudgetExceeded`] past the memory budget; as [`Target::read`], [`Fit::new`], [`Copy::rename`] and [`Import::written`].
    fn carry(
        self,
        (import, from): (&mut Import, Objects<'doc>),
        copies: Vec<Carried>,
        next: &mut u32,
        (added, charge): (&mut Added, &mut Charge<'_>),
    ) -> Result<Vec<Copy>, Fault> {
        let source = Arc::clone(&import.source);
        let mut target = if copies.first().is_some_and(|first| !first.is_empty()) {
            let own = self
                .itself
                .then_some((&*self.tree, self.names.fields.as_slice()));
            let reading = (self.objects, self.overlay);
            Some(Target::read(reading, own, self.allow_loss)?)
        } else {
            None
        };
        let (mut fit, fonts) = match target.as_mut().and_then(Target::fonts) {
            Some((form, taken)) => Fit::new(
                (from, &source, &self.tree),
                (self.objects, self.overlay, form),
                (self.names.fonts, taken),
                self.store,
            )?,
            None => (Fit::none(self.store, OPERATION)?, Dictionary::new()),
        };
        // Once, as each top-level field may take one (7.3.10).
        for default in fit
            .defaults()
            .filter(|value| !matches!(**value, Object::Integer(_)))
        {
            let id = fresh(next)?;
            let shared = import.moved(from, mem::replace(default, Object::Reference(id)))?;
            add(added, charge, (id, shared))?;
        }
        let (mut listed, mut order) = (Vec::new(), Vec::new());
        let (mut first, mut later) = (None, Vec::<Copy>::new());
        for carried in copies {
            let mut copy = Copy::new(carried, self.store, OPERATION)?;
            if let Some(form) = target.as_mut() {
                if let Some(before) = later.last().or(first.as_ref()) {
                    before.claim((from, &self.names.fields), form)?;
                }
                copy.rename((from, &self.names.fields), form)?;
            }
            if first.is_some() {
                copy.renumber(import.base, &mut || fresh(next), OPERATION)?;
            }
            for (items, all) in [
                (copy.carried.fields().collect(), &mut listed),
                (copy.carried.order(), &mut order),
            ] {
                let moved = repointed(import.shift(from, Object::Array(items))?, &|number| {
                    copy.numbers.get(&number).copied()
                });
                if let Object::Array(found) = moved {
                    charge.reserve(all, found.len(), OPERATION)?;
                    all.extend(found);
                }
            }
            if first.is_some() {
                charge.reserve(&mut later, 1, OPERATION)?;
                later.push(copy);
            } else {
                first = Some(copy);
            }
        }
        if let Some(links) = import.links.as_mut() {
            links.form = first.map(|copy| (copy, fit));
        }
        for at in 0..later.len() {
            import.swap(&mut later, at);
            import.fields(from, added, charge)?;
            import.swap(&mut later, at);
        }
        if let Some(form) = target {
            let own = import.moved(from, Object::Dictionary(self.tree.form()))?;
            let gained = import.moved(from, Object::Dictionary(fonts))?;
            let reading = (self.objects, self.overlay);
            let root = if let Some(found) = form.catalog.0 {
                found
            } else {
                // The trailer's own catalog becomes an object, as it shall be (7.5.5).
                let made = fresh(next)?;
                let mut trailer = self.overlay.trailer(self.objects)?;
                trailer.retain(|entry| entry.0 != b"Root");
                trailer.push((b"Root".to_vec(), Object::Reference(made)));
                added.2 = Some(trailer);
                made
            };
            let ids = (fresh(next)?, root);
            let changed = form.with(reading, &own, (gained, listed, order), ids)?;
            for object in changed {
                add(added, charge, object)?;
            }
        }
        Ok(later)
    }

    /// What each mention of the pages `indices`, `wanted` sorted and each once, keeps: the first
    /// mentions of all, the second of those with one, and so on. `pages` are those of the source,
    /// which `reading` reads, and `owners` a [`part::Owners`] of them.
    ///
    /// # Errors
    ///
    /// As [`carry::Source::new`] and [`carry::Source::carried`].
    fn copies(
        &self,
        reading: (Objects<'_>, &Overlay),
        (pages, owners): (&Pages, &[(u32, u32)]),
        (indices, wanted): (&[u32], &[u32]),
        charge: &mut Charge<'_>,
    ) -> Result<Vec<Carried>, PdfError> {
        let form = carry::Source::new(Arc::clone(&self.tree), reading, owners, self.store)?;
        let whole = u32::try_from(wanted.len()).is_ok_and(|count| count == pages.count());
        let (mut left, mut made) = (Vec::new(), Vec::new());
        charge.reserve(&mut left, wanted.len(), OPERATION)?;
        left.extend(wanted.iter().map(|&page| (page, 0_usize)));
        for index in indices {
            if let Some(page) = wanted
                .binary_search(index)
                .ok()
                .and_then(|at| left.get_mut(at))
            {
                page.1 = page.1.saturating_add(1);
            }
        }
        while !left.is_empty() {
            let runs = left.iter().map(|page| page.0..page.0.saturating_add(1));
            let flags = (whole && made.is_empty(), self.allow_loss);
            charge.reserve(&mut made, 1, OPERATION)?;
            made.push(form.carried(self.store, runs, flags, OPERATION)?);
            left.retain(|page| page.1 > made.len());
        }
        Ok(made)
    }

    /// What a document with all pages, which list the objects `listed` of the form, keeps.
    ///
    /// # Errors
    ///
    /// As [`Carried::new`].
    fn kept(&self, listed: &[u32]) -> Result<Carried, PdfError> {
        let flags = (true, self.allow_loss);
        Carried::new((&self.tree, self.store), listed, flags, OPERATION)
    }

    /// The form fields of the document of `from` and `source`, for that of `objects`, `overlay` and
    /// `store`, `itself` where the same; none without any.
    ///
    /// # Errors
    ///
    /// As [`Tree::read`].
    fn read(
        (from, source): (Objects<'doc>, &Overlay),
        (objects, overlay, store): (Objects<'doc>, &'doc Overlay, &'doc Arc<Store>),
        (allow_loss, itself): (bool, bool),
    ) -> Result<Option<Self>, PdfError> {
        let mut names = Names::new(from);
        let Some(tree) = Tree::read((from, source, store), Some(&mut names), allow_loss)? else {
            return Ok(None);
        };
        Ok(Some(Self {
            allow_loss,
            itself,
            names,
            objects,
            overlay,
            store,
            tree: Arc::new(tree),
        }))
    }

    /// The objects of the form that the pages of the document of `from` and `source` list as
    /// annotations, ascending, each once; each annotation is followed once.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::LimitExceeded`] out of work; as [`Leaves::next`].
    fn widgets(&self, from: Objects<'_>, source: &Overlay) -> Result<Vec<u32>, PdfError> {
        let (mut found, mut ends) = (BTreeSet::new(), Ends::new(self.objects));
        let mut charge = self.objects.memory();
        let mut leaves = Leaves::new(from, source)?;
        limited(from, |objects| {
            while let Some(id) = leaves.next(from, source)? {
                let page = source.resolve(from, id)?;
                let Object::Array(items) = source.entry(from, &page, b"Annots")? else {
                    continue;
                };
                for item in items {
                    if let Object::Reference(annotation) = item {
                        let reading = (from, objects, source);
                        let number = ends.lead(&self.tree, reading, annotation)?.number;
                        if self.tree.holds(number) && !found.contains(&number) {
                            charge.take(mapped::<u32, ()>(1), OPERATION)?;
                            let _new: bool = found.insert(number);
                        }
                    }
                }
            }
            Ok::<_, PdfError>(())
        })?;
        Ok(found.into_iter().collect())
    }
}

/// Another document's objects as a document its pages were inserted into numbers them.
///
/// Object `n` of it is `base + n` there, but the optional content groups `groups` lists, read
/// through a snapshot of it, its links as `links` keeps them.
#[derive(Debug)]
pub(crate) struct Import {
    /// The number of its object 0.
    base: u32,
    /// One past its highest number.
    end: u32,
    /// The optional content groups that keep their numbers, ascending, and what they hold of the
    /// budget: the document's own, where it inserts into itself (ISO 32000-2:2020, 8.11.4.2).
    groups: (Box<[u32]>, Held),
    /// Its links, rewritten as read, where some are.
    links: Option<Inserted>,
    /// Its changes, as when inserted.
    source: Arc<Overlay>,
    /// Its shared state.
    store: Arc<Store>,
}

impl Import {
    /// The number of its object 0.
    pub(crate) const fn base(&self) -> u32 {
        self.base
    }

    /// One past its highest number.
    pub(crate) const fn end(&self) -> u32 {
        self.end
    }

    /// Adds to `added` each field its links keep that no page lists as its widget, renumbered, its
    /// growth taken from `charge`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget; as [`Self::written`].
    fn fields(
        &self,
        from: Objects<'_>,
        added: &mut Added,
        charge: &mut Charge<'_>,
    ) -> Result<(), PdfError> {
        let form = self.links.as_ref().and_then(|links| links.form.as_ref());
        for (local, alone) in form.iter().flat_map(|kept| kept.0.carried.objects()) {
            if alone
                && let Some(made) = self.renumbered(self.base.saturating_add(local))
                && let Some((_, field)) = self.written(from, local)?
            {
                let moved = repointed(field, &|number| self.renumbered(number));
                add(added, charge, (made, moved))?;
            }
        }
        Ok(())
    }

    /// Its objects, read as `asking` reads.
    fn from<'view>(&'view self, asking: Objects<'view>) -> Objects<'view> {
        self.store.objects(OPERATION).charged(asking)
    }

    /// The generation of object `number`, read as `objects` reads; `None` when free or missing.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object or table, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn generation(
        &self,
        objects: Objects<'_>,
        number: u32,
    ) -> Result<Option<u16>, PdfError> {
        self.source
            .generation(self.from(objects), number.saturating_sub(self.base))
    }

    /// Whether it numbers object `number`.
    pub(crate) const fn holds(&self, number: u32) -> bool {
        self.base <= number && number < self.end
    }

    /// `object` of it as numbered here: its links rewritten, then each reference moved by the
    /// base, one past its numbers null but a kid, a stream's stored data read from it.
    ///
    /// # Errors
    ///
    /// As [`clean`] and [`stream::length`]: reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn moved(&self, from: Objects<'_>, object: Object) -> Result<Object, PdfError> {
        let cleaned = match self.links.as_ref() {
            Some(links) => clean(links, from, object)?,
            None => object,
        };
        self.shift(from, cleaned)
    }

    /// Object `number`, as numbered here, read as `objects` reads, and its generation; `None`
    /// when free or missing. An error of its read names it so numbered.
    ///
    /// # Errors
    ///
    /// As [`Self::generation`]: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn object(
        &self,
        objects: Objects<'_>,
        number: u32,
    ) -> Result<Option<(u16, Object)>, PdfError> {
        let from = self.from(objects);
        let local = number.saturating_sub(self.base);
        self.written(from, local).map_err(|mut error| {
            if error.object_number == Some(local) {
                error.object_number = Some(number);
            }
            error
        })
    }

    /// The new number of the field or widget numbered `number` here, where the form fields kept
    /// have some.
    fn renumbered(&self, number: u32) -> Option<ObjectId> {
        let form = self.links.as_ref()?.form.as_ref()?;
        form.0.numbers.get(&number).copied()
    }

    /// `object` with each reference moved by the base, one past its numbers null, one to a group
    /// of `groups` kept, a stream's stored data read from it (ISO 32000-2:2020, 7.3.10).
    ///
    /// # Errors
    ///
    /// As [`stream::length`]: [`ErrorCode::Malformed`] for a damaged object or one no stream, [`ErrorCode::Unsupported`] for a crypt filter it cannot use, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn shift(&self, from: Objects<'_>, object: Object) -> Result<Object, PdfError> {
        let size = self.end.saturating_sub(self.base);
        Ok(match object {
            Object::Reference(id) if id.number == 0 || id.number >= size => Object::Null,
            Object::Reference(id) if self.groups.0.binary_search(&id.number).is_ok() => {
                Object::Reference(id)
            }
            Object::Reference(id) => Object::Reference(ObjectId {
                generation: id.generation,
                number: self.base.saturating_add(id.number),
            }),
            Object::Array(items) => Object::Array(
                items
                    .into_iter()
                    .map(|item| self.shift(from, item))
                    .collect::<Result<_, _>>()?,
            ),
            Object::Dictionary(entries) => Object::Dictionary(self.shift_entries(from, entries)?),
            Object::Stream(entries, data) => {
                let kept = Box::new(match *data {
                    Data::Stored(id) => Data::Produced(Arc::new(Stored {
                        id,
                        length: stream::length(from, Data::Stored(id))?,
                        store: Arc::clone(&self.store),
                    })),
                    other @ (Data::Bytes(_) | Data::Produced(_)) => other,
                });
                Object::Stream(self.shift_entries(from, entries)?, kept)
            }
            other @ (Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::String(_)) => other,
        })
    }

    /// [`Self::shift`] of each value of `entries`, but a kid one past its numbers to its free object
    /// 0, so that it is skipped (ISO 32000-2:2020, 7.7.3.2).
    ///
    /// # Errors
    ///
    /// As [`Self::shift`].
    fn shift_entries(
        &self,
        from: Objects<'_>,
        entries: Dictionary,
    ) -> Result<Dictionary, PdfError> {
        let size = self.end.saturating_sub(self.base);
        let kid = |kid: Object| {
            if let Object::Reference(id) = kid
                && (id.number == 0 || id.number >= size)
            {
                return Ok(Object::Reference(ObjectId {
                    generation: id.generation,
                    number: self.base,
                }));
            }
            self.shift(from, kid)
        };
        entries
            .into_iter()
            .map(|(key, value)| {
                let moved = if key == b"Kids"
                    && let Object::Array(kids) = value
                {
                    Object::Array(kids.into_iter().map(kid).collect::<Result<_, _>>()?)
                } else {
                    self.shift(from, value)?
                };
                Ok((key, moved))
            })
            .collect()
    }

    /// Swaps the form fields its links keep with those of `later` at `at`, where any.
    fn swap(&mut self, later: &mut [Copy], at: usize) {
        if let Some(copy) = later.get_mut(at)
            && let Some(form) = self.links.as_mut().and_then(|links| links.form.as_mut())
        {
            mem::swap(copy, &mut form.0);
        }
    }

    /// Whether object `number`, as numbered here, is a form field it keeps that has no `Kids`: neither
    /// it nor one under it is signed.
    pub(crate) fn unsigned(&self, number: u32) -> bool {
        self.links
            .as_ref()
            .and_then(|links| links.form.as_ref())
            .is_some_and(|form| form.0.carried.is_merged(number.saturating_sub(self.base)))
    }

    /// Object `local` of it, as numbered here, and its generation; `None` when free or missing. A
    /// form field or widget it keeps is fitted to the target's form, under its parent
    /// (ISO 32000-2:2020, 12.7.4.1).
    ///
    /// # Errors
    ///
    /// As [`Self::object`].
    fn written(&self, from: Objects<'_>, local: u32) -> Result<Option<(u16, Object)>, PdfError> {
        let raw = || read(from, &self.source, local);
        let Some((links, form)) = self.links.as_ref().and_then(|links| {
            let form = links.form.as_ref()?;
            form.0.carried.keeps(local).then_some((links, form))
        }) else {
            return raw()?
                .map(|(generation, object)| Ok((generation, self.moved(from, object)?)))
                .transpose();
        };
        let reading = (from, &*self.source);
        let Some((generation, object)) = form.0.carried.object(reading, local, raw)? else {
            return Ok(None);
        };
        let missing = form.1.missing(reading, &form.0, (local, &object))?;
        let fitted = form.1.fitted(reading, &form.0, (local, object))?;
        let mut field = clean(links, from, fitted)?;
        form.0.carried.adopt(local, &mut field);
        let mut moved = self.shift(from, field)?;
        for (key, value) in missing {
            moved.set(&key, Some(value));
        }
        Ok(Some((generation, moved)))
    }
}

/// The links of a document whose pages another inserts.
#[derive(Debug)]
pub(crate) struct Inserted {
    /// The document's catalog.
    catalog: Object,
    /// Its `Dests`, once read.
    dests: Mutex<Option<Arc<Named>>>,
    /// The form fields it keeps, those of the first mention of its pages once inserted, and how
    /// they fit the target's form; none where it has none.
    form: Option<(Copy, Fit)>,
    /// Its page tree, when not all pages are inserted.
    kept: Option<Kept>,
    /// The destinations the strings its inserted pages name, once read.
    resolved: Option<Named>,
    /// Its changes, as when inserted.
    source: Arc<Overlay>,
}

impl Inserted {
    /// The links of the document of `source` and its catalog, `kept` its page tree when not all
    /// pages are inserted; the destinations the strings of the pages `pages` gives and their annotations
    /// name read (ISO 32000-2:2020, 12.3.2.4).
    ///
    /// # Errors
    ///
    /// What `pages` fails with; as [`resolve`], [`ErrorCode::Malformed`] for a name tree node reached twice, [`ErrorCode::LimitExceeded`] for a tree deeper than the depth limit; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    fn new(
        (from, source, catalog): (Objects<'_>, &Arc<Overlay>, Object),
        kept: Option<Kept>,
        pages: &mut dyn FnMut() -> Result<Option<ObjectId>, PdfError>,
    ) -> Result<Self, PdfError> {
        let mut links = Self {
            catalog,
            dests: Mutex::new(None),
            form: None,
            kept,
            resolved: None,
            source: Arc::clone(source),
        };
        let (mut keys, mut seen) = (Vec::new(), BTreeSet::new());
        while let Some(id) = pages()? {
            let page = source.resolve(from, id)?;
            gather(&links, from, &page, (&mut keys, &mut seen))?;
        }
        links.resolved = Some(resolve(from, (source, &links.catalog), keys)?);
        Ok(links)
    }
}

impl Links for Inserted {
    fn dests(&self, objects: Objects<'_>) -> Result<Arc<Named>, PdfError> {
        part::dests(objects, (&self.source, &self.catalog), &self.dests)
    }

    fn foreign(&self, number: u32) -> bool {
        self.kept
            .as_ref()
            .is_some_and(|kept| kept.foreign.binary_search(&number).is_ok())
    }

    fn gone(&self, number: u32) -> bool {
        self.form
            .as_ref()
            .is_some_and(|form| form.0.carried.gone(number))
    }

    fn is_page(&self, number: u32) -> bool {
        self.kept.as_ref().is_none_or(|kept| {
            kept.inserted.binary_search(&number).is_ok() || kept.left.binary_search(&number).is_ok()
        })
    }

    fn led(&self, id: ObjectId) -> ObjectId {
        self.form.as_ref().map_or(id, |form| form.0.carried.led(id))
    }

    fn outside(&self, number: u32) -> bool {
        self.kept.as_ref().is_some_and(|kept| {
            kept.left.binary_search(&number).is_ok() || kept.nodes.0.binary_search(&number).is_ok()
        })
    }

    fn resolved(&self) -> Option<&Named> {
        self.resolved.as_ref()
    }

    fn source(&self) -> &Overlay {
        &self.source
    }
}

/// The page tree of a document some of whose pages are inserted, by object number.
///
/// 4 bytes per page, node and annotation only pages not inserted list, none per other object
/// (ISO 32000-2:2020, 7.7.3.2, 12.5.2).
#[derive(Debug)]
struct Kept {
    /// The annotations only pages not inserted list, ascending.
    foreign: Box<[u32]>,
    /// The pages inserted, ascending.
    inserted: Box<[u32]>,
    /// The pages not inserted, ascending.
    left: Box<[u32]>,
    /// The page tree nodes, ascending, and what the four take of the budget of the document the
    /// pages are inserted into.
    nodes: (Box<[u32]>, Held),
}

impl Kept {
    /// The page tree of the document of `pages` but the pages at `wanted`, sorted, `ids` theirs, and
    /// the annotations of `owners`, a [`part::Owners`], only others list.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where they do not fit the budget of `store`'s document.
    fn new(
        (pages, owners): (&Pages, &[(u32, u32)]),
        (wanted, ids): (&[u32], &[Option<ObjectId>]),
        store: &Arc<Store>,
    ) -> Result<Self, PdfError> {
        let all = pages.others(wanted).count();
        let nodes = pages.others(wanted).filter(|other| other.1).count();
        let foreign = lone(owners, wanted).count();
        let held = store.hold(
            u64::try_from(
                all.saturating_add(ids.len())
                    .saturating_add(foreign)
                    .saturating_mul(size_of::<u32>()),
            )
            .unwrap_or(u64::MAX),
            OPERATION,
        )?;
        // Reserved whole, so no growth holds more than `held` charges.
        let (mut left, mut tree, mut inserted, mut alone) = (
            room(all.saturating_sub(nodes), OPERATION)?,
            room(nodes, OPERATION)?,
            room(ids.len(), OPERATION)?,
            room(foreign, OPERATION)?,
        );
        alone.extend(lone(owners, wanted));
        for (number, node) in pages.others(wanted) {
            if node {
                tree.push(number);
            } else {
                left.push(number);
            }
        }
        inserted.extend(ids.iter().flatten().map(|id| id.number));
        inserted.sort_unstable();
        Ok(Self {
            foreign: alone.into_boxed_slice(),
            inserted: inserted.into_boxed_slice(),
            left: left.into_boxed_slice(),
            nodes: (tree.into_boxed_slice(), held),
        })
    }
}

/// Where inserted pages go: the target's page tree nodes from the root down to their parent, the
/// pages under each and their place among its kids.
struct Place {
    /// New nodes, each over the next, the first a kid of the last node.
    chain: u32,
    /// The nodes, the root first.
    path: Vec<(ObjectId, Object)>,
    /// The place among the last node's kids.
    position: usize,
    /// The pages under each node.
    totals: Vec<u64>,
}

impl Place {
    /// The nodes an insert adds or changes: the new ones and those of the path.
    fn nodes(&self) -> usize {
        usize::try_from(self.chain)
            .unwrap_or(usize::MAX)
            .saturating_add(self.path.len())
    }
}

/// The stored bytes of a stream of another document, decrypted (ISO 32000-2:2020, 7.3.8, 7.6).
#[derive(Debug)]
struct Stored {
    /// The stream.
    id: ObjectId,
    /// Bytes it writes.
    length: u64,
    /// The document's state.
    store: Arc<Store>,
}

impl Produce for Stored {
    fn charged(&self) -> bool {
        false
    }

    #[cfg(feature = "rendering")]
    fn held(&self) -> u64 {
        0
    }

    fn length(&self, _asking: Objects<'_>) -> Result<u64, PdfError> {
        Ok(self.length)
    }

    fn reader<'asking>(
        &self,
        asking: Objects<'asking>,
    ) -> Result<Box<dyn Pull + 'asking>, PdfError> {
        let objects = self.store.objects(OPERATION).charged(asking);
        Ok(
            stream::stored_within(objects, self.id, (objects.input().clone(), asking.work()))?
                .ok_or_else(|| objects.malformed())?
                .0,
        )
    }

    fn write(
        &self,
        asking: Objects<'_>,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        let mut data = self.reader(asking)?;
        let mut buffer = vec![0; CHUNK];
        loop {
            let count = data.pull(&mut buffer)?;
            let Some(bytes) = buffer.get(..count).filter(|bytes| !bytes.is_empty()) else {
                return Ok(());
            };
            out(bytes)?;
        }
    }
}

/// Adds `object` to `added`, taken from `charge`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] past the memory budget.
fn add(
    added: &mut Added,
    charge: &mut Charge<'_>,
    object: (ObjectId, Object),
) -> Result<(), PdfError> {
    charge.reserve(&mut added.0, 1, OPERATION)?;
    charge.take(object.1.held(), OPERATION)?;
    added.0.push(object);
    Ok(())
}

/// The `Annots` of `page` of the source of `import` for `copy`, another copy of it, if an array.
///
/// An annotation is on one page only, so each is written anew, numbered from `next` into `added`,
/// its growth taken from `charge`, and refers to the copies of those beside it, as a pop-up to
/// its parent (ISO 32000-2:2020, 12.5.2, 12.5.6.14). A form field's widget has its number there.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past the last object number, [`ErrorCode::BudgetExceeded`] past the memory budget; as [`Import::moved`].
fn annotations(
    (import, from): (&Import, Objects<'_>),
    (page, copy): (&Object, ObjectId),
    next: &mut u32,
    (added, charge): (&mut Added, &mut Charge<'_>),
) -> Result<Option<Object>, PdfError> {
    let Object::Array(mut items) = import.source.entry(from, page, b"Annots")? else {
        return Ok(None);
    };
    if let Some(form) = import.links.as_ref().and_then(|links| links.form.as_ref()) {
        for item in &mut items {
            if let Object::Reference(ref mut id) = *item {
                *id = form.0.carried.lead(*id);
            }
        }
    }
    let mut renumbered = BTreeMap::new();
    for item in &items {
        if let Object::Reference(annotation) = *item {
            let number = import.base.saturating_add(annotation.number);
            let made = match import.renumbered(number) {
                Some(found) => found,
                None => fresh(next)?,
            };
            let _first = renumbered.insert(number, made);
        }
    }
    let mut list = Vec::new();
    for item in items {
        let (renamed, written) = if let Object::Reference(annotation) = item {
            (
                Some(
                    *renumbered
                        .get(&import.base.saturating_add(annotation.number))
                        .ok_or_else(|| from.malformed())?,
                ),
                import
                    .written(from, annotation.number)?
                    .filter(|found| found.0 == annotation.generation)
                    .map_or(Object::Null, |found| found.1),
            )
        } else {
            (None, import.moved(from, item)?)
        };
        let mut copied = repointed(written, &|number| {
            let made = renumbered.get(&number).copied();
            made.or_else(|| import.renumbered(number))
        });
        if copied.get(b"P").is_some() {
            copied.set(b"P", Some(Object::Reference(copy)));
        }
        match renamed {
            Some(made) => {
                charge.reserve(&mut added.0, 1, OPERATION)?;
                added.0.push((made, copied));
                list.push(Object::Reference(made));
            }
            None => list.push(copied),
        }
    }
    Ok(Some(Object::Array(list)))
}

/// Where pages appended go, so that appends cost the logarithm of the pages, and the new nodes
/// to make there (ISO 32000-2:2020, 7.7.3.2).
///
/// The last nodes from the root down, but an imported one, to the deepest with room, and their
/// place after its kids; under it as many new nodes as keep every page appended as deep as the
/// last, one more once every node is full.
///
/// # Errors
///
/// As [`kids`].
fn appended(
    objects: Objects<'_>,
    overlay: &Overlay,
    top: (ObjectId, Object),
) -> Result<(Placed, u32), PdfError> {
    let mut path = vec![top];
    let mut lengths = Vec::new();
    while let Some(last) = path.last() {
        let items = kids(objects, overlay, &last.1)?;
        lengths.push(items.len());
        let Some(&Object::Reference(id)) = items.last() else {
            break;
        };
        // After a kid skipped as after a page.
        if overlay.is_imported(id.number)
            || path.iter().any(|entry| entry.0 == id)
            || !matches!(
                tree::kid(objects, overlay, id, &[b"Kids"])?,
                Some((_, true))
            )
        {
            break;
        }
        path.push((id, overlay.resolve(objects, id)?));
    }
    let full = usize::try_from(FANOUT).unwrap_or(usize::MAX);
    let room = lengths.iter().rposition(|&length| length < full);
    let keep = room.map_or(1, |at| at.saturating_add(1));
    let made = path
        .len()
        .saturating_sub(keep)
        .saturating_add(usize::from(room.is_none()));
    path.truncate(keep);
    let position = lengths
        .get(keep.saturating_sub(1))
        .copied()
        .unwrap_or_default();
    let chain = u32::try_from(made).map_err(|_error| objects.malformed())?;
    Ok(((path, position), chain))
}

/// `kids` under `chain` new nodes numbered from `first`, each over the next, the first a kid of
/// `above`, each counting `pages` pages, added to `changed`: what takes the place of `kids`
/// (ISO 32000-2:2020, 7.7.3.2).
pub(crate) fn chained(
    mut kids: Vec<Object>,
    (first, chain, above): (u32, u32, ObjectId),
    pages: u64,
    changed: &mut Vec<(ObjectId, Object)>,
) -> Vec<Object> {
    let count = Object::Integer(i64::try_from(pages).unwrap_or(i64::MAX));
    let entry = |key: &[u8], value| (key.to_vec(), value);
    for at in (0..chain).rev() {
        let up = at
            .checked_sub(1)
            .map_or(above, |before| numbered(first, before));
        let node = Object::Dictionary(vec![
            entry(b"Type", Object::Name(b"Pages".to_vec())),
            entry(b"Parent", Object::Reference(up)),
            entry(b"Kids", Object::Array(kids)),
            entry(b"Count", count.clone()),
        ]);
        changed.push((numbered(first, at), node));
        kids = vec![Object::Reference(numbered(first, at))];
    }
    kids
}

/// The next new number from `next`, generation 0.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past the last object number.
fn fresh(next: &mut u32) -> Result<ObjectId, PdfError> {
    let number = *next;
    *next = number
        .checked_add(1)
        .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, OPERATION))?;
    Ok(ObjectId {
        generation: 0,
        number,
    })
}

/// The source's page tree grafted whole under `parent` in the target, its root as numbered there;
/// whether its every `Count` was found right.
///
/// Its form fields, `fields`, are carried. The root counts `total` pages and gives each inheritable
/// attribute of `given`, which the target's nodes above give, neutral where it gives none; named
/// destinations are made explicit (ISO 32000-2:2020, 7.7.3.4, 12.3.2.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a catalog without a `Pages` reference to a dictionary; as [`Inserted::new`] and [`Import::moved`].
fn grafted(
    (import, from, fields): (&mut Import, Objects<'_>, Option<Fields<'_>>),
    (total, given, parent): (u64, &[&[u8]], Object),
    (added, charge): (&mut Added, &mut Charge<'_>),
) -> Result<bool, PdfError> {
    let source = Arc::clone(&import.source);
    let catalog = source.catalog(from)?.1;
    let Some(Object::Reference(named)) = catalog.get(b"Pages") else {
        return Err(from.malformed());
    };
    let root = tree::top(from, &source, named)?;
    // Names the source does not define are dropped, not read in the target (12.3.2.4).
    let mut leaves = [b"Dests".as_slice(), b"Names"]
        .into_iter()
        .any(|key| {
            catalog
                .get(key)
                .is_some_and(|found| !matches!(found, Object::Null))
        })
        .then(|| Leaves::new(from, &source))
        .transpose()?;
    import.links = Some(Inserted::new((from, &source, catalog), None, &mut || {
        leaves
            .as_mut()
            .map_or(Ok(None), |found| found.next(from, &source))
    })?);
    if let Some(carried) = fields {
        let allow_loss = carried.allow_loss;
        let refused = |error: PdfError| Fault::from(error).refused(allow_loss);
        let mut kept = carried.kept(&[]).map_err(refused)?;
        if kept.partial() {
            let listed = carried.widgets(from, &source).map_err(refused)?;
            kept = carried.kept(&listed).map_err(refused)?;
        }
        let mut next = import.end;
        let _first = carried
            .carry((import, from), vec![kept], &mut next, (added, charge))
            .map_err(|fault| fault.refused(allow_loss))?;
    }
    // A dictionary, as counting its pages found.
    let mut node = source.resolve(from, root)?;
    for &key in given {
        if key != b"CropBox" && !present(from, &source, &node.get(key).unwrap_or(Object::Null))? {
            let value = neutral(key, &node);
            node.set(key, Some(value));
        }
    }
    let pages = i64::try_from(total).map_err(|_error| from.malformed())?;
    node.set(b"Count", Some(Object::Integer(pages)));
    let mut moved = import.moved(from, node)?;
    moved.set(b"Parent", Some(parent));
    let number = ObjectId {
        generation: root.generation,
        number: import.base.saturating_add(root.number),
    };
    added.0.push((number, moved));
    added.1.push(Object::Reference(number));
    let rebuilt = from.rebuilt();
    Ok(source
        .counted(rebuilt)
        .is_some_and(|_| source.wrong(rebuilt).is_none()))
}

/// The optional content groups the document of `from` and `source` lists, ascending, each once.
///
/// With what they hold of the budget of `store`'s document; none unless it inserts into `itself`,
/// whose copies then show and hide as its pages do (ISO 32000-2:2020, 8.11.4.2).
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] where they do not fit; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::StaleHandle`] once the document changed.
fn groups(
    (from, source): (Objects<'_>, &Overlay),
    (store, itself): (&Arc<Store>, bool),
) -> Result<(Box<[u32]>, Held), PdfError> {
    let mut listed = Vec::new();
    if itself {
        let properties = source.entry(from, &source.catalog(from)?.1, b"OCProperties")?;
        if let Object::Array(items) = source.entry(from, &properties, b"OCGs")? {
            listed = items;
        }
    }
    let held = store.hold(
        u64::try_from(listed.len().saturating_mul(size_of::<u32>())).unwrap_or(u64::MAX),
        OPERATION,
    )?;
    let mut numbers = room(listed.len(), OPERATION)?;
    for item in listed {
        if let Object::Reference(id) = item {
            numbers.push(id.number);
        }
    }
    numbers.sort_unstable();
    numbers.dedup();
    Ok((numbers.into_boxed_slice(), held))
}

/// `added` and the nodes of `placed` with its kids, which hold `count` pages.
///
/// The document is that of `objects` and `overlay`; the new nodes are numbered from `first`, the
/// first under `above`. Their growth is taken from `charge` (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] past the memory budget; as [`kids`].
fn grown(
    (objects, overlay): (Objects<'_>, &Overlay),
    (mut placed, count): (Place, u64),
    (first, above): (u32, ObjectId),
    (added, charge): (Added, &mut Charge<'_>),
) -> Result<Vec<(ObjectId, Object)>, PdfError> {
    let (mut changed, added_kids, _) = added;
    charge.reserve(&mut changed, placed.nodes(), OPERATION)?;
    let kids_added = chained(
        added_kids,
        (first, placed.chain, above),
        count,
        &mut changed,
    );
    if let Some(deepest) = placed.path.last_mut() {
        let mut items = kids(objects, overlay, &deepest.1)?;
        let at = placed.position.min(items.len());
        drop(items.splice(at..at, kids_added));
        deepest.1.set(b"Kids", Some(Object::Array(items)));
    }
    for ((id, mut node), under) in placed.path.into_iter().zip(placed.totals) {
        let pages = under
            .checked_add(count)
            .and_then(|pages| i64::try_from(pages).ok())
            .ok_or_else(|| objects.malformed())?;
        node.set(b"Count", Some(Object::Integer(pages)));
        changed.push((id, node));
    }
    Ok(changed)
}

/// Inserts pages of the document of `from` and `source`, a part of a split when `part`, into that
/// of `objects` and `overlay`, as [`Document::insert_pages`](crate::document::Document::insert_pages)
/// describes.
///
/// # Errors
///
/// As [`Document::insert_pages`](crate::document::Document::insert_pages).
pub(crate) fn insert(
    (store, overlay): (&Arc<Store>, &Arc<Overlay>),
    (from_store, from_overlay, part): (&Arc<Store>, &Arc<Overlay>, bool),
    options: &InsertPagesOptions,
) -> Result<(), PdfError> {
    overlay.ensure_open(OPERATION)?;
    from_overlay.ensure_open(OPERATION)?;
    let (_call, objects) = store.call(OPERATION);
    let reading = Reading::new(overlay);
    // Taken before this document changes, so a document inserts into itself as it was.
    let source = Arc::new(from_overlay.snapshot(store, OPERATION)?);
    let from = from_store.objects(OPERATION).charged(objects);
    let total = tree::pages(from, &source)?;
    let listed = options.pages.as_deref();
    if listed.is_some_and(|indices| indices.iter().any(|&index| u64::from(index) >= total)) {
        return Err(PdfError::new(ErrorCode::InvalidArgument, OPERATION));
    }
    let had = tree::pages(objects, overlay)?;
    let rebuilt = objects.rebuilt();
    // The pages, where a walk found every Count right, which this insert keeps so (7.7.3.2).
    let right = overlay
        .counted(rebuilt)
        .filter(|_| overlay.wrong(rebuilt).is_none());
    let placed = placed((objects, overlay), options.index, (had, right))?;
    let count = listed.map_or(total, |indices| {
        u64::try_from(indices.len()).unwrap_or(u64::MAX)
    });
    if count == 0 {
        return Ok(());
    }
    let itself = Arc::ptr_eq(overlay, from_overlay);
    if !options.allow_loss {
        part::refuse(from, &source, (part, itself, true))?;
    }
    let fields = Fields::read(
        (from, &source),
        (objects, overlay, store),
        (options.allow_loss, itself),
    )?;
    let formed = fields.is_some() && !options.allow_loss;
    joined(
        ((store, overlay), objects, &reading),
        (from_store, from, source),
        (options, fields, (part, itself)),
        (placed, (count, right, rebuilt)),
    )
    .map_err(|error| outgrown(error, formed))
}

/// The pages of the source at `indices` under `parent` in the target, in order, one per mention.
///
/// The first of each is as numbered there, the others new, each with its annotations; their
/// inheritable attributes are their own, those of `given`, which the target's nodes above give,
/// neutral where they have none, their resources cut to those they use unless the source is a
/// `part`, which did; links to pages not inserted, and an `IRT` or `Popup` to their annotations,
/// are lost, refused unless `allow_loss`, and named destinations made explicit
/// (ISO 32000-2:2020, 7.7.3.4, 7.8.3, 12.3.2, 12.5.2, 12.5.6.2).
///
/// # Errors
///
/// [`ErrorCode::LossRefused`] as above, [`ErrorCode::LimitExceeded`] past the last object number, [`ErrorCode::BudgetExceeded`] where the pages not inserted do not fit the budget of `store`'s document or what grows with the pages inserted does not fit `charge`; as [`Pages::read`], [`Inserted::new`], [`own`] and [`Import::moved`].
fn inserted(
    (import, from, store): (&mut Import, Objects<'_>, &Arc<Store>),
    (indices, given, parent): (&[u32], &[&[u8]], Object),
    (allow_loss, part, fields): (bool, bool, Option<Fields<'_>>),
    (added, charge): (&mut Added, &mut Charge<'_>),
) -> Result<(), PdfError> {
    let source = Arc::clone(&import.source);
    // Read for this insert only: it grows with the source (4 bytes per object).
    let pages = Pages::read(from, &source, store)?;
    let (wanted, ids) = wanted((from, &source), &pages, indices, charge)?;
    let annotated = pages.annotated();
    let owners = annotated
        .then(|| pages.owners(from, &source, store))
        .transpose()
        .map_err(|error| Fault::from(error).refused(allow_loss || fields.is_none()))?;
    let listed = owners.as_deref().map_or(&[][..], |found| &found.0);
    let kept = Kept::new((&pages, listed), (&wanted, &ids), store)?;
    let mut each = ids.iter().flatten().filter(|_| annotated);
    let links = Inserted::new(
        (from, &source, source.catalog(from)?.1),
        Some(kept),
        &mut || Ok(each.next().copied()),
    )?;
    if annotated && !allow_loss {
        let mut seen = BTreeSet::new();
        for &id in ids.iter().flatten() {
            refuse_links(&links, from, &source.resolve(from, id)?, &mut seen)?;
        }
    }
    import.links = Some(links);
    let mut next = import.end;
    let mut later = match fields {
        Some(carried) => carried
            .copies(
                (from, &source),
                (&pages, listed),
                (indices, &wanted),
                charge,
            )
            .map_err(Fault::from)
            .and_then(|copies| {
                let out = (&mut *added, &mut *charge);
                carried.carry((import, from), copies, &mut next, out)
            })
            .map_err(|fault| fault.refused(allow_loss))?,
        None => Vec::new(),
    };
    let mut placed = Vec::new();
    charge.reserve(&mut placed, wanted.len(), OPERATION)?;
    placed.resize(wanted.len(), 0_usize);
    charge.reserve(&mut added.0, indices.len(), OPERATION)?;
    charge.reserve(&mut added.1, indices.len(), OPERATION)?;
    let mut copies = BTreeMap::new();
    for index in indices {
        let at = wanted.binary_search(index).ok();
        let id = at
            .and_then(|found| ids.get(found).copied().flatten())
            .ok_or_else(|| from.malformed())?;
        // How many mentions of the page came before.
        let before = at
            .and_then(|found| placed.get_mut(found))
            .map_or(0, |count| mem::replace(count, count.saturating_add(1)));
        let earlier = before.checked_sub(1);
        if let Some(copy) = earlier {
            import.swap(&mut later, copy);
        }
        let (page, mut moved) = own(
            (import, from, &pages),
            (source.resolve(from, id)?, given, part),
            (indices.len(), &mut copies, &mut next),
            (&mut *added, &mut *charge),
        )?;
        let number = if earlier.is_none() {
            ObjectId {
                generation: id.generation,
                number: import.base.saturating_add(id.number),
            }
        } else {
            let copy = fresh(&mut next)?;
            moved = repointed(moved, &|number| import.renumbered(number));
            if let Some(list) = annotations(
                (import, from),
                (&page, copy),
                &mut next,
                (&mut *added, &mut *charge),
            )? {
                moved.set(b"Annots", Some(list));
            }
            copy
        };
        if let Some(copy) = earlier {
            import.swap(&mut later, copy);
        }
        moved.set(b"Parent", Some(parent.clone()));
        // Annotations may have taken the room.
        charge.reserve(&mut added.0, 1, OPERATION)?;
        added.0.push((number, moved));
        added.1.push(Object::Reference(number));
    }
    Ok(())
}

/// As [`insert`], of `count` pages at `placed` in the target of `objects`, which a walk of the file
/// as `rebuilt` counted where `right`, with the source's `fields`.
///
/// # Errors
///
/// As [`insert`].
fn joined(
    ((store, overlay), objects, reading): ((&Arc<Store>, &Arc<Overlay>), Objects<'_>, &Reading),
    (from_store, from, source): (&Arc<Store>, Objects<'_>, Arc<Overlay>),
    (options, fields, (part, itself)): (&InsertPagesOptions, Option<Fields<'_>>, (bool, bool)),
    (mut placed, (count, right, rebuilt)): (Place, (u64, Option<u64>, bool)),
) -> Result<(), PdfError> {
    let listed = options.pages.as_deref();
    // The new nodes first, then the source's objects.
    let made = overlay.next();
    let base = made
        .checked_add(placed.chain)
        .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, OPERATION))?;
    let length = (from.file_length()?, source.imported());
    let mut import = Import {
        base,
        end: base
            .checked_add(source.next().max(from.size()))
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, OPERATION))?,
        groups: groups((from, source.as_ref()), (store, itself))?,
        links: None,
        source,
        store: Arc::clone(from_store),
    };
    // Each key a node above them gives a value other than null (7.7.3.4).
    let given: Vec<&[u8]> = INHERITED
        .into_iter()
        .filter(|key| {
            placed.path.iter().any(|ancestor| {
                ancestor
                    .1
                    .get(key)
                    .is_some_and(|found| !matches!(found, Object::Null))
            })
        })
        .collect();
    let above = placed.path.last().ok_or_else(|| objects.malformed())?.0;
    let parent = Object::Reference(
        placed
            .chain
            .checked_sub(1)
            .map_or(above, |last| numbered(made, last)),
    );
    let mut added = (Vec::new(), Vec::new(), None);
    // What grows with the pages inserted, held until the overlay takes it.
    let mut charge = objects.memory();
    let counts_right = if let Some(indices) = listed {
        inserted(
            (&mut import, from, store),
            (indices, &given, parent),
            (options.allow_loss, part, fields),
            (&mut added, &mut charge),
        )?;
        true
    } else {
        if given.contains(&b"CropBox".as_slice()) {
            added
                .0
                .extend(lowered((objects, overlay), &mut placed.path)?);
        }
        grafted(
            (&mut import, from, fields),
            (count, &given, parent),
            (&mut added, &mut charge),
        )?
    };
    let trailer = added.2.take();
    let changed = grown(
        (objects, overlay),
        (placed, count),
        (made, above),
        (added, &mut charge),
    )?;
    let after = reading.import(Arc::new(import), length, (changed, trailer), OPERATION)?;
    if let Some(found) = right.filter(|_| counts_right) {
        overlay.keep_count((after, rebuilt), found.saturating_add(count));
    }
    Ok(())
}

/// The `Kids` of page tree node `node` of the document of `objects` and `overlay`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for `Kids` not an array; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn kids(objects: Objects<'_>, overlay: &Overlay, node: &Object) -> Result<Vec<Object>, PdfError> {
    match overlay.entry(objects, node, b"Kids")? {
        Object::Array(items) => Ok(items),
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

/// The annotations of `owners`, a [`part::Owners`], that only pages not at `wanted`, sorted, list.
fn lone<'owners>(
    owners: &'owners [(u32, u32)],
    wanted: &'owners [u32],
) -> impl Iterator<Item = u32> + 'owners {
    owners
        .chunk_by(|before, after| before.0 == after.0)
        .filter(|listing| {
            !listing
                .iter()
                .any(|owner| wanted.binary_search(&owner.1).is_ok())
        })
        .filter_map(|listing| listing.first().map(|owner| owner.0))
}

/// The kids changed moving the `CropBox` the nodes of `path` give down to their kids that have
/// none, so that the last node gives a kid added none (ISO 32000-2:2020, 7.7.3.4).
///
/// A node of `path` among them is changed there instead.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for `Kids` not an array of references; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn lowered(
    (objects, overlay): (Objects<'_>, &Overlay),
    path: &mut [(ObjectId, Object)],
) -> Result<Vec<(ObjectId, Object)>, PdfError> {
    let mut carried = None;
    let mut changed = Vec::new();
    for entry in path {
        if let Some(own) = entry
            .1
            .get(b"CropBox")
            .filter(|found| !matches!(found, Object::Null))
        {
            entry.1.set(b"CropBox", None);
            carried = Some(own);
        }
        let Some(value) = carried.as_ref() else {
            continue;
        };
        for kid in kids(objects, overlay, &entry.1)? {
            let Object::Reference(id) = kid else {
                return Err(objects.malformed());
            };
            if tree::kid(objects, overlay, id, &[b"Kids"])?.is_none() {
                continue;
            }
            let mut object = overlay.resolve(objects, id)?;
            if !present(
                objects,
                overlay,
                &object.get(b"CropBox").unwrap_or(Object::Null),
            )? {
                object.set(b"CropBox", Some(value.clone()));
                changed.push((id, object));
            }
        }
    }
    Ok(changed)
}

/// The value of inheritable `key` that a page without one, of `holder`, has: a missing media box
/// US Letter, a crop box its media box, no resources and no rotation (ISO 32000-2:2020, 7.7.3.3,
/// 7.7.3.4).
fn neutral(key: &[u8], holder: &Object) -> Object {
    let letter = || Object::Array(LETTER.into_iter().map(Object::Integer).collect());
    match key {
        b"CropBox" => holder.get(b"MediaBox").unwrap_or_else(letter),
        b"Resources" => Object::Dictionary(Dictionary::new()),
        b"Rotate" => Object::Integer(0),
        _ => letter(),
    }
}

/// New object `at` of those numbered from `first`, generation 0.
pub(crate) const fn numbered(first: u32, at: u32) -> ObjectId {
    ObjectId {
        generation: 0,
        number: first.saturating_add(at),
    }
}

/// Page `object` of the source of `import`, whose pages are `pages`, and it moved.
///
/// As [`Pages::own`] makes it, those of `given` it has none of neutral, its resources cut to those
/// it uses within the work of a render shared by `count` pages unless the source is a `part`. A
/// direct `Resources` it takes whole from a node is one object its pages share, numbered from
/// `next` into `added` and kept in `copies`, its growth taken from `charge` (ISO 32000-2:2020,
/// 7.7.3.3, 7.7.3.4, 7.8.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a page no dictionary, [`ErrorCode::LimitExceeded`] past the last object number, [`ErrorCode::BudgetExceeded`] past the memory budget; as [`Pages::own`], [`Pages::cut`] and [`Import::moved`].
fn own(
    (import, from, pages): (&Import, Objects<'_>, &Pages),
    (object, given, part): (Object, &[&[u8]], bool),
    (count, copies, next): (usize, &mut BTreeMap<u32, ObjectId>, &mut u32),
    (added, charge): (&mut Added, &mut Charge<'_>),
) -> Result<(Object, Object), PdfError> {
    let Object::Dictionary(entries) = object else {
        return Err(from.malformed());
    };
    let (kept, holder) = pages.own(from, &import.source, entries)?;
    let mut page = Object::Dictionary(kept);
    for &key in given {
        if page.get(key).is_none() {
            let value = neutral(key, &page);
            page.set(key, Some(value));
        }
    }
    let cut = !part && pages.cut(from, &import.source, &mut page, count)?;
    let mut moved = import.moved(from, page.clone())?;
    if let Some(node) = holder.filter(|_| !cut) {
        let copy = if let Some(&made) = copies.get(&node.number) {
            made
        } else {
            let made = fresh(next)?;
            charge.take(mapped::<u32, ObjectId>(1), OPERATION)?;
            let _new = copies.insert(node.number, made);
            let resources = page.get(b"Resources").unwrap_or(Object::Null);
            charge.reserve(&mut added.0, 1, OPERATION)?;
            added.0.push((made, import.moved(from, resources)?));
            made
        };
        moved.set(b"Resources", Some(Object::Reference(copy)));
    }
    Ok((page, moved))
}

/// Where pages inserted before the page at `index` of the document of `objects` and `overlay`
/// go, or after the last, under the root.
///
/// It has `had` pages, `right` where a walk found every `Count` right (ISO 32000-2:2020,
/// 7.7.3.2).
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for `index` past the last page; as [`place`] and [`tree::path_pages`].
fn placed(
    (objects, overlay): (Objects<'_>, &Overlay),
    index: Option<u32>,
    (had, right): (u64, Option<u64>),
) -> Result<Place, PdfError> {
    let invalid = || PdfError::new(ErrorCode::InvalidArgument, OPERATION);
    if index.is_some_and(|at| u64::from(at) > had) {
        return Err(invalid());
    }
    let Some(Object::Reference(named)) = overlay.catalog(objects)?.1.take(b"Pages") else {
        return Err(objects.malformed());
    };
    let top = tree::top(objects, overlay, named)?;
    let node = overlay.resolve(objects, top)?;
    let ((path, position), chain) = if let Some(at) = index.map(u64::from).filter(|&at| at < had) {
        let found = place(objects, overlay, (top, node), (at, right))?.ok_or_else(invalid)?;
        (found, 0)
    } else {
        appended(objects, overlay, (top, node))?
    };
    // Counted before the changes, which would count them again (7.7.3.2).
    let totals = if right.is_none() {
        let ids: Vec<ObjectId> = path.iter().map(|entry| entry.0).collect();
        tree::path_pages(objects, overlay, &ids)?
    } else {
        let mut found = Vec::new();
        for &(id, _) in &path {
            found.push(tree::under(objects, overlay, id)?);
        }
        found
    };
    Ok(Place {
        chain,
        path,
        position,
        totals,
    })
}

/// Object `number` of the document of `from` and `source` and its generation; `None` when free or
/// missing.
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn read(
    from: Objects<'_>,
    source: &Overlay,
    number: u32,
) -> Result<Option<(u16, Object)>, PdfError> {
    if let Some(found) = source.get(from, number)? {
        return Ok(Some(found));
    }
    let Some(generation) = stored_generation(from, number)? else {
        return Ok(None);
    };
    Ok(Some((
        generation,
        from.owned(ObjectId { generation, number })?,
    )))
}

/// `object` with each reference to an object `renumbered` gives another to that.
fn repointed(object: Object, renumbered: &dyn Fn(u32) -> Option<ObjectId>) -> Object {
    match object {
        Object::Reference(id) => Object::Reference(renumbered(id.number).unwrap_or(id)),
        Object::Array(items) => Object::Array(
            items
                .into_iter()
                .map(|item| repointed(item, renumbered))
                .collect(),
        ),
        Object::Dictionary(entries) => Object::Dictionary(
            entries
                .into_iter()
                .map(|(key, value)| (key, repointed(value, renumbered)))
                .collect(),
        ),
        other @ (Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Stream(..)
        | Object::String(_)) => other,
    }
}

/// `indices` ascending, each once, and the page at each, of the document of `from` and `source`
/// whose pages are `pages`; `None` where it has none. Both taken from `charge`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Malformed`] for a page free; as [`Overlay::generation`].
fn wanted(
    (from, source): (Objects<'_>, &Overlay),
    pages: &Pages,
    indices: &[u32],
    charge: &mut Charge<'_>,
) -> Result<(Vec<u32>, Vec<Option<ObjectId>>), PdfError> {
    let mut wanted = Vec::new();
    charge.reserve(&mut wanted, indices.len(), OPERATION)?;
    wanted.extend_from_slice(indices);
    wanted.sort_unstable();
    wanted.dedup();
    let mut ids = Vec::new();
    charge.reserve(&mut ids, wanted.len(), OPERATION)?;
    ids.resize(wanted.len(), None);
    for (at, number) in pages.numbers(&wanted) {
        let generation = source
            .generation(from, number)?
            .ok_or_else(|| from.malformed())?;
        if let Some(slot) = ids.get_mut(at) {
            *slot = Some(ObjectId { generation, number });
        }
    }
    Ok((wanted, ids))
}
