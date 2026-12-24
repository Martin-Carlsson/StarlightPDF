//! A rewrite of the objects reachable from the trailer, renumbered from 1 in the order reached
//! (ISO 32000-2:2020, 7.5).

mod compress;
mod dedup;
mod objstm;
mod update;
mod xref_stream;

pub(crate) use compress::RATIO;
pub(crate) use update::append;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::io;
use std::sync::{Mutex, PoisonError};

use crate::annotations;
use crate::crypto::md5::Md5;
use crate::crypto::sha2::sha256;
use crate::decryption::{Encryptor, Handler, Protected, embedded_files, stored, typed};
use crate::document::Optimization;
use crate::limits::{Charge, mapped, reserved};
use crate::metadata::text;
use crate::object_stream::Sequences;
use crate::objects::ObjectId;
use crate::output::{Append, AppendSinkOptions, Sink};
use crate::overlay::{Data, Dictionary, Object, Overlay, stored_generation};
use crate::page;
use crate::progress::Progress;
use crate::pull::Pull as _;
use crate::store::{Bounds, Meter, Objects, signature, without_crypt};
use crate::stream;
use crate::syntax::{Value, is_regular, write_real};
use crate::writer::dedup::Merged;
use crate::{ErrorCode, PdfError, Version};

/// The generation of references to the objects changes make: no source object past its numbers
/// is of it (ISO 32000-2:2020, 7.3.10).
pub(crate) const ADDED: u16 = u16::MAX;

/// Bytes gathered before they go to the sink, or read at a time.
pub(crate) const CHUNK: usize = 0x1_0000;

/// The mark of a slot holding an object stream's offset.
const DONE: u64 = 1 << 38;

/// `/Filter /FlateDecode` as written.
pub(crate) const FLATE: u64 = 20;

/// The mark in [`Numbers::new`] of an object whose generation is not 0.
const LATER: u32 = 1 << 31;

/// At most, beside its dictionary and data, what an object adds written: its reference, `obj`,
/// `stream`, `endstream`, `endobj` and its cross-reference entry (7.3.8, 7.3.10, 7.5.4).
#[cfg(feature = "rendering")]
pub(crate) const OBJECT: u64 = 77;

/// The largest offset a cross-reference table entry holds: ten digits (ISO 32000-2:2020, 7.5.4).
const OFFSET_LIMIT: u64 = 9_999_999_999;

/// The operation errors name.
pub(crate) const OPERATION: &str = "Document::save";

/// The mark of a slot holding a member's object stream number, shifted 8, and index.
const PACKED: u64 = 1 << 39;

/// Objects written between progress reports.
pub(crate) const STEP: usize = 1024;

/// A progress told nothing is done, of a pass before the one told of.
struct Before<'run>(&'run dyn Progress);

impl Progress for Before<'_> {
    fn update(&self, _done: u64, total: u64) -> bool {
        self.0.update(0, total)
    }
}

/// A stream's data as written.
pub(crate) enum Body<'run> {
    /// As the overlay gives it.
    Kept(Data),
    /// Made while written, its length counted first.
    Made(u64, Box<dyn Make + 'run>),
}

/// A change to streams as they are written, beside the writer's own; a stream held in what it
/// gives is written as a new object, and so is each object it makes, once, where referred to.
pub(crate) trait Change {
    /// Stream `olds`, the one written then those merged into it, `entries` and `data`, changed;
    /// none: as it is.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object or data, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for a filter it cannot undo, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn change<'run>(
        &self,
        run: &Rewrite<'run>,
        olds: &[u32],
        entries: &Dictionary,
        data: &Data,
    ) -> Result<Option<(Dictionary, Body<'run>)>, PdfError>;

    /// Told, once duplicates are found, the number of the object kept for each one merged.
    ///
    /// # Errors
    ///
    /// None: neither this nor an implementation fails.
    fn merged(&self, _kept: &dyn Fn(u32) -> Option<u32>) -> Result<(), PdfError> {
        Ok(())
    }

    /// Object `old`, no stream, changed; none: as it is. Past [`Rewrite::past`], `object`
    /// null: the one it makes for references of generation [`ADDED`], with no such reference
    /// from there on but to one it makes, as [`unmade`] leaves it; none: those are null.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn object(
        &self,
        run: &Rewrite<'_>,
        old: u32,
        object: &Object,
    ) -> Result<Option<Object>, PdfError>;
}

/// Hashes what is appended.
#[derive(Default)]
struct Hashed(Mutex<Md5>);

impl Append for Hashed {
    fn append(&self, bytes: &[u8]) -> io::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .update(bytes);
        Ok(())
    }
}

/// Stream data made while written: twice, first only counted, the same bytes each time.
pub(crate) trait Make {
    /// Writes the data in pieces to `out`.
    ///
    /// # Errors
    ///
    /// What `out` fails with, and reading what it makes from: [`ErrorCode::Malformed`] for a damaged object or data, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for a filter it cannot undo, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn write(&self, out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>) -> Result<(), PdfError>;
}

/// The numbers objects are written under: a rewrite's, or their own in an update.
trait Numbering {
    /// The objects written as others.
    fn merged(&self) -> &Merged;

    /// Stream `entries` as a new protection of `run` writes them (ISO 32000-2:2020, 7.6).
    ///
    /// # Errors
    ///
    /// As [`uncrypted`]: [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn protected(&mut self, run: &Rewrite<'_>, entries: Dictionary)
    -> Result<Dictionary, PdfError>;

    /// The reference `id` is written as; `None`: null (ISO 32000-2:2020, 7.3.10).
    ///
    /// # Errors
    ///
    /// As [`Numbers::number`]: [`ErrorCode::Malformed`] for a damaged object or one past the table, [`ErrorCode::LimitExceeded`] past a limit, the object numbers or the policy's objects, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn reference(&mut self, id: ObjectId) -> Result<Option<ObjectId>, PdfError>;

    /// The number of `stream`, held in an object, written as an object of its own next (7.3.8).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the object numbers or the policy's objects, or when the bookkeeping cannot grow, [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn stream(&mut self, stream: Object) -> Result<u32, PdfError>;
}

/// The new number of each source or overlay object reached, and, per new number, the old number
/// until written, then its offset: 9 bytes per object, or for a small part per object reached.
struct Numbers<'run> {
    /// Streams a change adds, and a direct `Info`, by new number, until written after the object
    /// that holds them.
    added: Vec<(u32, Object)>,
    /// What the tables are charged.
    charge: Charge<'run>,
    /// What bounds the work of [`uncrypted`]'s reads: many streams may share what they read.
    crypts: Bounds,
    /// Of those in [`Self::added`], the place by the digest of their dictionary and data.
    digests: BTreeMap<[u8; 32], usize>,
    /// New numbers of the objects changes make, by old number.
    made: BTreeMap<u32, u32>,
    /// The objects written as others.
    merged: Merged,
    /// New numbers by old number, [`LATER`] marking a generation not 0.
    new: Table,
    /// References [`uncrypted`] found to lead to no `Crypt` filter: number, generation and whether
    /// first in an array.
    others: BTreeSet<(u32, u16, bool)>,
    /// What is written.
    run: &'run Rewrite<'run>,
    /// Per new number from 1: the old number, then, once written, the offset, 40 bits each.
    slots: Vec<[u8; 5]>,
}

impl Numbers<'_> {
    /// The new number of `id`, given when first reached; `None` for a reference that is null: to
    /// a number no object has, or of another generation than the object's (ISO 32000-2:2020,
    /// 7.3.10).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object or one past the table, [`ErrorCode::LimitExceeded`] past a limit, the object numbers or the policy's objects, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn number(&mut self, id: ObjectId) -> Result<Option<u32>, PdfError> {
        let run = self.run;
        let current = || run.generation(id.number);
        if id.number == 0 {
            return Ok(None);
        }
        // One a change makes, past the table.
        if id.number >= self.new.size && id.generation == ADDED {
            if let Some(&found) = self.made.get(&id.number) {
                return Ok(Some(found));
            }
            if let Some(changes) = run.changes
                && changes
                    .object(&run.bounded(), id.number, &Object::Null)?
                    .is_some()
            {
                let number = self.reserve(u64::from(id.number))?;
                self.charge.take(mapped::<u32, u32>(1), OPERATION)?;
                let _new: Option<u32> = self.made.insert(id.number, number);
                return Ok(Some(number));
            }
        }
        let Some(reached) = self.new.get(id.number) else {
            // An object past the table would be lost.
            return match current()? {
                Some(_) => Err(PdfError::new(ErrorCode::Malformed, OPERATION)),
                None => Ok(None),
            };
        };
        if reached != 0 {
            let valid = match (reached & LATER != 0, id.generation) {
                (false, 0) => true,
                (false, _) | (true, 0) => false,
                (true, generation) => current()? == Some(generation),
            };
            return Ok(valid.then_some(reached & !LATER));
        }
        let generation = current()?;
        if generation != Some(id.generation) {
            return Ok(None);
        }
        let kept = match self.merged.kept(id.number) {
            Some(first) => match run.generation(first)? {
                Some(kept) => self.number(ObjectId {
                    generation: kept,
                    number: first,
                })?,
                None => None,
            },
            None => None,
        };
        let number = match kept {
            Some(found) => found,
            None => self.reserve(u64::from(id.number))?,
        };
        if self.new.sparse.is_some() {
            self.charge.take(mapped::<u32, u32>(1), OPERATION)?;
        }
        self.new.set(
            id.number,
            if id.generation == 0 {
                number
            } else {
                number | LATER
            },
        );
        Ok(Some(number))
    }

    /// The next new number, its slot `slot`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the object numbers or the policy's objects, or when the slots cannot grow, [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn reserve(&mut self, slot: u64) -> Result<u32, PdfError> {
        let number = u32::try_from(self.slots.len().saturating_add(1))
            .ok()
            .filter(|number| number & LATER == 0)
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, OPERATION))?;
        let _size: usize = self.run.objects.slots(number.saturating_add(1))?;
        self.charge
            .reserve_or(&mut self.slots, 1, (OPERATION, ErrorCode::LimitExceeded))?;
        self.slots.push(pack(slot));
        Ok(number)
    }

    /// Sets the slot of new number `number`.
    fn set(&mut self, number: u32, slot: u64) {
        if let Some(found) = usize::try_from(number)
            .ok()
            .and_then(|new| new.checked_sub(1))
            .and_then(|at| self.slots.get_mut(at))
        {
            *found = pack(slot);
        }
    }
}

impl Numbering for Numbers<'_> {
    fn merged(&self) -> &Merged {
        &self.merged
    }

    fn protected(
        &mut self,
        run: &Rewrite<'_>,
        entries: Dictionary,
    ) -> Result<Dictionary, PdfError> {
        uncrypted(run, self, entries)
    }

    fn reference(&mut self, id: ObjectId) -> Result<Option<ObjectId>, PdfError> {
        Ok(self.number(id)?.map(renumbered))
    }

    // A stream a change adds: the one written for it where an object holds it again.
    fn stream(&mut self, stream: Object) -> Result<u32, PdfError> {
        // Of one held in memory only.
        let key = matches!(stream, Object::Stream(_, Data::Bytes(_))).then(|| digest(&stream));
        let again = key
            .and_then(|found| self.digests.get(&found))
            .and_then(|&at| self.added.get(at))
            .filter(|pair| same(&pair.1, &stream));
        if let Some(&(found, _)) = again {
            return Ok(found);
        }
        let number = self.reserve(DONE)?;
        if let Some(found) = key {
            let _before: Option<usize> = self.digests.insert(found, self.added.len());
        }
        self.added.push((number, stream));
        Ok(number)
    }
}

/// A progress told no less done than before: a pass that starts over repeats what was told.
pub(crate) struct Onward<'run> {
    /// Done, as last told.
    done: AtomicU64,
    /// The progress told.
    inner: &'run dyn Progress,
    /// Whether it was told.
    told: AtomicBool,
    /// The total, as last told.
    total: AtomicU64,
}

impl<'run> Onward<'run> {
    /// Telling `inner`.
    pub(crate) const fn new(inner: &'run dyn Progress) -> Self {
        Self {
            done: AtomicU64::new(0),
            inner,
            told: AtomicBool::new(false),
            total: AtomicU64::new(0),
        }
    }
}

impl Progress for Onward<'_> {
    fn update(&self, done: u64, total: u64) -> bool {
        let most = self.done.load(Ordering::Relaxed);
        if self.told.swap(true, Ordering::Relaxed) && done <= most {
            return self.inner.update(most, self.total.load(Ordering::Relaxed));
        }
        self.done.store(done, Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
        self.inner.update(done, total)
    }
}

/// The output, counted, hashed until the trailer (ISO 32000-2:2020, 14.4).
struct Out<'sink> {
    /// Bytes not yet given to the sink.
    buffer: Vec<u8>,
    /// The streams encrypted as embedded files though untyped, by old number.
    embedded: &'sink BTreeSet<u32>,
    /// The handler encrypting what is written; none when it is not.
    handler: Option<&'sink Handler>,
    /// The hash of the bytes given so far, until taken.
    hash: Option<Md5>,
    /// Random bytes for the handler's IVs.
    ivs: &'sink RefCell<Vec<u8>>,
    /// The sink.
    sink: &'sink Sink,
    /// Bytes given to the sink.
    written: u64,
}

impl Out<'_> {
    /// The offset of the next byte.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past [`OFFSET_LIMIT`].
    fn at(&self) -> Result<u64, PdfError> {
        Some(self.position())
            .filter(|offset| *offset <= OFFSET_LIMIT)
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, OPERATION))
    }

    /// Gives the gathered bytes to the sink.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] if the sink fails.
    fn flush(&mut self) -> Result<(), PdfError> {
        if let Some(hash) = self.hash.as_mut() {
            hash.update(&self.buffer);
        }
        self.sink.write(&self.buffer, OPERATION)?;
        self.written = self.written.saturating_add(size(self.buffer.len()));
        self.buffer.clear();
        Ok(())
    }

    /// The offset of the next byte.
    fn position(&self) -> u64 {
        self.written.saturating_add(size(self.buffer.len()))
    }

    /// Appends `bytes`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] if the sink fails.
    fn put(&mut self, bytes: &[u8]) -> Result<(), PdfError> {
        self.buffer.extend_from_slice(bytes);
        if self.buffer.len() >= CHUNK {
            self.flush()?;
        }
        Ok(())
    }
}

/// What a rewrite needs and gives.
pub(crate) struct Rewrite<'run> {
    /// What bounds the reads of finding duplicates and of changes, beside the writer's.
    pub bounds: &'run Bounds,
    /// Changes to streams beside the optimizations.
    pub changes: Option<&'run dyn Change>,
    /// Whether to keep the source's encryption (ISO 32000-2:2020, 7.6).
    pub encrypt: bool,
    /// The source's objects.
    pub objects: Objects<'run>,
    /// The optimizations.
    pub optimizations: &'run [Optimization],
    /// The changes.
    pub overlay: &'run Overlay,
    /// Per object, by old number, what its change depends on beside it: objects of other keys
    /// are not merged.
    pub owner: Option<&'run dyn Fn(u32) -> Option<u64>>,
    /// A new file: no identifier element kept (ISO 32000-2:2020, 14.4).
    pub part: bool,
    /// Told of progress, and may cancel.
    pub progress: Option<&'run dyn Progress>,
    /// The new protection, instead of the source's (ISO 32000-2:2020, 7.6.4).
    pub protection: Option<&'run Protected>,
    /// Few of the objects are reached: the table holds only those.
    pub sparse: bool,
    /// The version: the header's, or the catalog's when later (7.5.2, 7.7.2).
    pub version: Version,
}

impl Rewrite<'_> {
    /// It, its objects read under [`Self::bounds`].
    pub(crate) const fn bounded(&self) -> Self {
        Self {
            objects: self.objects.within(self.bounds),
            ..*self
        }
    }

    /// The generation of object `number`, as [`Overlay::generation`] gives it, entries looked up
    /// under [`Self::bounds`] (ISO 32000-2:2020, 7.5.8).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object or table, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
    pub(crate) fn generation(&self, number: u32) -> Result<Option<u16>, PdfError> {
        self.overlay
            .generation(self.objects.within(self.bounds), number)
    }

    /// The first old number of the objects changes make: past every source and overlay object.
    pub(crate) fn past(&self) -> u32 {
        self.overlay.next().max(self.objects.size())
    }
}

/// New numbers by old number below a size; 0 when not reached.
struct Table {
    /// One per old number, unless sparse.
    dense: Vec<u32>,
    /// The old numbers below which there are entries.
    size: u32,
    /// Those reached, when sparse.
    sparse: Option<BTreeMap<u32, u32>>,
}

impl Table {
    /// The entry of `number`; `None` past the size.
    fn get(&self, number: u32) -> Option<u32> {
        if number >= self.size {
            return None;
        }
        Some(self.sparse.as_ref().map_or_else(
            || {
                usize::try_from(number)
                    .ok()
                    .and_then(|at| self.dense.get(at))
                    .copied()
                    .unwrap_or_default()
            },
            |reached| reached.get(&number).copied().unwrap_or_default(),
        ))
    }

    /// Sets the entry of `number`, below the size.
    fn set(&mut self, number: u32, value: u32) {
        if let Some(reached) = self.sparse.as_mut() {
            let _old = reached.insert(number, value);
        } else if let Some(found) = usize::try_from(number)
            .ok()
            .and_then(|at| self.dense.get_mut(at))
        {
            *found = value;
        } else {
            // Past the size: `get` gave `None`, so nothing is set.
        }
    }
}

/// Objects as written: the overlay's, else the source's, members of object streams read on in
/// each.
#[derive(Default)]
pub(crate) struct Written<'run> {
    /// Objects [`Written::read`] read.
    reads: usize,
    /// The source's object streams.
    sequence: Sequences<'run>,
    /// The view's object streams.
    viewed: Sequences<'run>,
}

impl<'run> Written<'run> {
    /// Object `number` of `run`, as written before changes; null with a warning unless strict
    /// where it cannot be parsed (ISO 32000-2:2020, 7.3.10).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object when strict, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
    fn get(&mut self, run: &Rewrite<'run>, number: u32) -> Result<Object, PdfError> {
        let read = match run
            .overlay
            .get_in(run.objects, number, None, &mut self.viewed)
        {
            Ok(Some((_, found))) => Ok(found),
            Ok(None) => source(run, number, &mut self.sequence),
            Err(error) => Err(error),
        };
        match read {
            Err(error)
                if error.code() == ErrorCode::Malformed
                    && error.object_number == Some(number)
                    && !run.objects.strict() =>
            {
                run.objects.within(run.bounds).deviation(
                    "7.3.10",
                    "unparsable object written as null",
                    Some(number),
                    error.offset,
                )?;
                Ok(Object::Null)
            }
            other => other,
        }
    }

    /// [`Written::get`], progress told every [`STEP`] reads.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once a part's source changed.
    pub(crate) fn read(&mut self, run: &Rewrite<'run>, number: u32) -> Result<Object, PdfError> {
        self.reads = self.reads.saturating_add(1);
        if self.reads.is_multiple_of(STEP) {
            let total = u64::from(run.overlay.next().saturating_sub(1));
            report(run.progress, 0, total)?;
        }
        self.get(run, number)
    }
}

/// Writes the streams changes added, each after the object that holds it (7.3.8).
///
/// # Errors
///
/// As [`write()`]: [`ErrorCode::Malformed`] for a damaged object or data, or data not as long as told, [`ErrorCode::LimitExceeded`] past a limit, the object numbers, the policy's objects or the offsets a file takes, [`ErrorCode::Io`] if the source or the output fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for a filter it cannot undo, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn added(out: &mut Out<'_>, run: &Rewrite<'_>, numbers: &mut Numbers<'_>) -> Result<(), PdfError> {
    numbers.digests.clear();
    while let Some((number, object)) = numbers.added.pop() {
        numbers.set(number, out.at()? | DONE);
        write(out, run, numbers, (renumbered(number), 0), object)?;
    }
    Ok(())
}

/// The objects a save reads `data` with.
///
/// A producer's that is [charged](crate::overlay::Produce::charged) are unbounded, taking work
/// from what [`produced`] gives.
///
/// # Errors
///
/// [`ErrorCode::Io`] if a source fails.
pub(crate) fn asking<'run>(run: &Rewrite<'run>, data: &Data) -> Result<Objects<'run>, PdfError> {
    if !matches!(*data, Data::Produced(ref producer) if producer.charged()) {
        return Ok(run.objects);
    }
    Ok(run.objects.worked(produced(run)?))
}

/// What bounds a save's reads beside the writer's: object streams kept decoded as far as read,
/// within the decoded limit, work only in a walk or job.
pub(crate) fn bounds(objects: Objects<'_>) -> Bounds {
    Bounds {
        kept: Some(usize::try_from(objects.decoded_limit()).unwrap_or(usize::MAX)),
        work: Cell::new(u64::MAX),
        ..Bounds::default()
    }
}

/// Fails unless the document of `objects` and `overlay` has pages and, unless `allowed`, no
/// signature a rewrite breaks; the names of the signature fields it breaks (ISO 32000-2:2020,
/// 7.7.3.2, 12.8).
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] without pages, [`ErrorCode::SignaturesWouldBreak`] for a signature broken unless `allowed`, [`ErrorCode::Malformed`] for a catalog missing, direct or not a dictionary, or a damaged object, [`ErrorCode::LimitExceeded`] past a limit or fields nested past the depth limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
pub(crate) fn check(
    objects: Objects<'_>,
    overlay: &Overlay,
    allowed: bool,
) -> Result<Vec<String>, PdfError> {
    // Written by reference (7.5.5).
    let (Some(_), catalog) = overlay.catalog(objects)? else {
        return Err(objects.malformed());
    };
    let tree = overlay.entry(objects, &catalog, b"Pages")?;
    // A positive Count is taken unless strict, as counting reads every page; otherwise Kids decide
    // (7.7.3.2).
    if (objects.strict()
        || !matches!(overlay.entry(objects, &tree, b"Count")?, Object::Integer(count) if count > 0))
        && page::tree::pages(objects, overlay)? == 0
    {
        return Err(PdfError::new(ErrorCode::InvalidArgument, OPERATION));
    }
    let broken = signed(objects, overlay, &catalog)?;
    if !broken.is_empty() && !allowed {
        return Err(PdfError::new(ErrorCode::SignaturesWouldBreak, OPERATION));
    }
    Ok(broken)
}

/// Appends to `bytes` the digest of the data of each stream in `object` held in memory.
fn data_digests(object: &Object, bytes: &mut Vec<u8>) {
    match *object {
        Object::Array(ref items) => {
            for item in items {
                data_digests(item, bytes);
            }
        }
        Object::Dictionary(ref entries) => {
            for pair in entries {
                data_digests(&pair.1, bytes);
            }
        }
        Object::Stream(ref entries, ref found) => {
            if let Data::Bytes(ref shared) = *found {
                bytes.extend_from_slice(&sha256(shared));
            }
            for pair in entries {
                data_digests(&pair.1, bytes);
            }
        }
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::String(_) => {}
    }
}

/// The digest of `value` as written, then of the data of each stream in it held in memory (7.3).
pub(crate) fn digest(value: &Object) -> [u8; 32] {
    let mut text = String::new();
    value.clone().syntax(&mut text);
    let mut joined = text.into_bytes();
    data_digests(value, &mut joined);
    sha256(&joined)
}

/// The decimal digits of `value`.
pub(crate) fn digits(value: u64) -> u64 {
    u64::from(value.checked_ilog10().unwrap_or_default()).saturating_add(1)
}

/// `object`, the `Encrypt` dictionary at `level` 2, its `CF` at 1 or a crypt filter at 0, made
/// direct as [`crate::decryption::open`] reads it.
///
/// Another entry given by reference it takes as [`stored`] reads it, left out where that gives no
/// boolean, number, name or string. So the dictionary is as a reader needs it before it decrypts
/// anything, never in an object stream (ISO 32000-2:2020, 7.3.10, 7.5.7, 7.6.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn direct(objects: Objects<'_>, object: Object, level: u8) -> Result<Object, PdfError> {
    let found = if let Object::Reference(id) = object {
        objects.owned(id)?
    } else {
        object
    };
    let Object::Dictionary(entries) = found else {
        return Ok(found);
    };
    let mut kept = Vec::new();
    for (key, item) in entries {
        let made = if level == 1 || (level == 2 && key == b"CF") {
            direct(objects, item, level.saturating_sub(1))?
        } else if let Object::Reference(id) = item {
            match stored(objects, id)? {
                Some(Value::Boolean(flag)) => Object::Boolean(flag),
                Some(Value::Integer(number)) => Object::Integer(number),
                Some(Value::Name(bytes)) => Object::Name(bytes),
                Some(Value::Real(number)) => Object::Real(number),
                Some(Value::String(bytes)) => Object::String(bytes),
                Some(
                    Value::Array(_) | Value::Dictionary(_) | Value::Null | Value::Reference(_),
                )
                | None => continue,
            }
        } else {
            item
        };
        if !matches!(made, Object::Reference(_)) {
            kept.push((key, made));
        }
    }
    Ok(Object::Dictionary(kept))
}

/// Whether `error` is what a part that stays as it is gives: it cannot be read or is past a
/// limit.
pub(crate) const fn doubtful(error: &PdfError) -> bool {
    matches!(
        error.code(),
        ErrorCode::LimitExceeded | ErrorCode::Malformed | ErrorCode::Unsupported
    )
}

/// The untyped streams encrypted as embedded files, by old number, charged to `charge`.
///
/// Only where `run` keeps an encryption whose `EFF` is not `StmF`; as the reader finds them in
/// what is written from `trailer` (ISO 32000-2:2020, 7.6.6, 7.11.4).
///
/// # Errors
///
/// As [`embedded_files`]: [`ErrorCode::LimitExceeded`] for a tree deeper than the depth limit or past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn embedded(
    run: &Rewrite<'_>,
    trailer: &Object,
    charge: &mut Charge<'_>,
) -> Result<BTreeSet<u32>, PdfError> {
    match run.objects.security() {
        Some(handler) if run.encrypt && handler.apart() => {
            let objects = run.bounded().objects;
            let root = trailer.get(b"Root").unwrap_or(Object::Null);
            let follow = |id| run.overlay.resolve(objects, id);
            embedded_files(objects, root, &follow, charge)
        }
        Some(_) | None => Ok(BTreeSet::new()),
    }
}

/// Appends to the trailer's `entries` the `Encrypt` dictionary of `run`'s new protection, or the
/// source's, made [`direct`], where `run` keeps it; the handler that then encrypts
/// (ISO 32000-2:2020, 7.6.2).
///
/// # Errors
///
/// As [`direct`]: [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] for a damaged trailer or object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn encryption<'run>(
    run: &Rewrite<'run>,
    entries: &mut Vec<u8>,
    numbers: &mut Numbers<'_>,
) -> Result<Option<&'run Handler>, PdfError> {
    if let Some(new) = run.protection {
        entries.extend_from_slice(b" /Encrypt ");
        value(entries, Object::Dictionary(new.dictionary.clone()), numbers)?;
        return Ok(Some(&new.handler));
    }
    let objects = run.objects;
    let Some(handler) = objects.security().filter(|_| run.encrypt) else {
        return Ok(None);
    };
    let encrypt = objects
        .owned_trailer()?
        .take(b"Encrypt")
        .unwrap_or(Object::Null);
    entries.extend_from_slice(b" /Encrypt ");
    value(entries, direct(objects, encrypt, 2)?, numbers)?;
    Ok(Some(handler))
}

/// Whether the stream `entries` of `objects` and `overlay` has its data elsewhere: an `F` not null,
/// or one that cannot be read, so that it stays as it is (7.3.7, 7.3.8.2).
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn external(
    objects: Objects<'_>,
    overlay: &Overlay,
    entries: &Dictionary,
) -> Result<bool, PdfError> {
    let Some(found) = entries.iter().find(|pair| pair.0 == b"F") else {
        return Ok(false);
    };
    match overlay.direct(objects, found.1.clone()) {
        Err(error) if doubtful(&error) => Ok(true),
        read => Ok(!matches!(read?, Object::Null)),
    }
}

/// Object `old` as `written` reads it, null from `past` on, as `run`'s changes make it, its
/// references to what they make null first.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn fetched<'run>(
    run: &Rewrite<'run>,
    (old, past): (u32, u32),
    written: &mut Written<'run>,
) -> Result<Object, PdfError> {
    let mut object = if old >= past {
        Object::Null
    } else {
        written.get(run, old)?
    };
    unmade(run, &mut object, past);
    match run.changes {
        Some(changes) if !matches!(object, Object::Stream(..)) => {
            let made = changes.object(&run.bounded(), old, &object)?;
            Ok(made.unwrap_or(object))
        }
        Some(_) | None => Ok(object),
    }
}

/// Writes the cross-reference table and the trailer, or, when `packed`, a cross-reference
/// stream, after `entries`, the trailer's entries written (ISO 32000-2:2020, 7.5.4, 7.5.5, 7.5.8).
///
/// The file identifier is as [`identify`] gives it (14.4).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past the object numbers, the policy's objects or the offsets a file takes, or past a limit reading the source's trailer, [`ErrorCode::Malformed`] for a damaged trailer, [`ErrorCode::Io`] if the source or the output fails, [`ErrorCode::BudgetExceeded`] when memory runs out.
fn finish(
    out: &mut Out<'_>,
    run: &Rewrite<'_>,
    numbers: &mut Numbers<'_>,
    (entries, packed): (&[u8], bool),
) -> Result<(), PdfError> {
    let table = out.at()?;
    if packed {
        let number = numbers.reserve(table)?;
        out.flush()?;
        let mut text = entries.to_vec();
        identify(out, run, &mut text)?;
        return xref_stream::write(out, &numbers.slots, number, &text, table);
    }
    let count = numbers.slots.len().saturating_add(1);
    out.put(format!("xref\n0 {count}\n0000000000 65535 f\r\n").as_bytes())?;
    for &slot in &numbers.slots {
        out.put(format!("{:010} 00000 n\r\n", unpack(slot) & !DONE).as_bytes())?;
    }
    out.flush()?;
    let mut text = format!("trailer\n<< /Size {count}").into_bytes();
    text.extend_from_slice(entries);
    identify(out, run, &mut text)?;
    text.extend_from_slice(format!(" >>\nstartxref\n{table}\n%%EOF\n").as_bytes());
    out.put(&text)?;
    out.flush()
}

/// Writes `bytes` as a hexadecimal string (ISO 32000-2:2020, 7.3.4.3).
fn hex(text: &mut Vec<u8>, bytes: &[u8]) {
    text.push(b'<');
    text.extend(bytes.iter().flat_map(|&byte| hex_digits(byte)));
    text.push(b'>');
}

/// The two hexadecimal digits of `byte`, lowercase, the high first.
pub(crate) fn hex_digits(byte: u8) -> [u8; 2] {
    [byte.wrapping_shr(4), byte & 0x0F].map(|nibble| {
        char::from_digit(u32::from(nibble), 16)
            .and_then(|digit| u8::try_from(digit).ok())
            .unwrap_or(b'0')
    })
}

/// Appends the `width` lowest bytes of `value`, highest first.
pub(crate) fn highest_first(out: &mut Vec<u8>, value: u64, width: usize) {
    for at in (0..u32::try_from(width).unwrap_or(u32::MAX)).rev() {
        let shifted = value.checked_shr(at.saturating_mul(8)).unwrap_or_default();
        out.push(u8::try_from(shifted & 0xFF).unwrap_or_default());
    }
}

/// The first element of the file identifier of what `run` writes with a new protection.
///
/// The source's, else the hash of what `run` writes neither protected, changed nor optimized, as
/// far as it can be read, so that it depends on the content alone (ISO 32000-2:2020, 14.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged trailer, [`ErrorCode::LimitExceeded`] past a limit reading it, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn identifier(run: &Rewrite<'_>) -> Result<Vec<u8>, PdfError> {
    if let Some(kept) = kept_identifier(run)?.filter(|kept| !kept.is_empty()) {
        return Ok(kept);
    }
    let hashed = Arc::new(Hashed::default());
    let append: Arc<dyn Append> = Arc::<Hashed>::clone(&hashed);
    let before = run.progress.map(Before);
    let plain = Rewrite {
        changes: None,
        encrypt: false,
        optimizations: &[],
        owner: None,
        progress: before.as_ref().map(|found| -> &dyn Progress { found }),
        protection: None,
        ..*run
    };
    // The save has the same work left as one without a new protection.
    let left = produced(run)?;
    let given = left.get();
    match rewrite(&plain, &Sink::from_append(&append, &AppendSinkOptions)?) {
        Err(error) if !doubtful(&error) => return Err(error),
        Ok(_) | Err(_) => left.set(given),
    }
    let hash = hashed.0.lock().unwrap_or_else(PoisonError::into_inner);
    Ok(hash.clone().finish().to_vec())
}

/// Appends `/ID` to `text`: the new protection's first element, else the source's unless `run`
/// writes a part, then the hash of the bytes written (ISO 32000-2:2020, 14.4).
///
/// For want of a first element, the hash, or an empty string where the key encrypting the file
/// depends on it (7.6.4.3.2).
///
/// # Errors
///
/// As [`kept_identifier`].
fn identify(out: &mut Out<'_>, run: &Rewrite<'_>, text: &mut Vec<u8>) -> Result<(), PdfError> {
    let digest = out.hash.take().map_or_default(Md5::finish);
    let kept = match run.protection {
        Some(new) => Some(new.id.clone()),
        None => kept_identifier(run)?,
    };
    let first = kept.unwrap_or_else(|| {
        if out.handler.is_some_and(Handler::identified) {
            Vec::new()
        } else {
            digest.to_vec()
        }
    });
    text.extend_from_slice(b" /ID [");
    hex(text, &first);
    text.push(b' ');
    hex(text, &digest);
    text.push(b']');
    Ok(())
}

/// The first element of the source's file identifier; none for a part (ISO 32000-2:2020, 14.4).
///
/// # Errors
///
/// Unless a part, reading the source's trailer: [`ErrorCode::Malformed`] for a damaged one, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out.
fn kept_identifier(run: &Rewrite<'_>) -> Result<Option<Vec<u8>>, PdfError> {
    if run.part {
        return Ok(None);
    }
    Ok(match run.objects.owned_trailer()?.take(b"ID") {
        Some(Object::Array(elements)) => match elements.into_iter().next() {
            Some(Object::String(element)) => Some(element),
            Some(_) | None => None,
        },
        Some(_) | None => None,
    })
}

/// The bytes `made` writes.
///
/// # Errors
///
/// As `made`'s [`Make::write`], reading what it makes: [`ErrorCode::Malformed`] for a damaged object or data, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for a filter it cannot undo, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn measure(made: &dyn Make) -> Result<u64, PdfError> {
    let mut total = 0_u64;
    made.write(&mut |bytes| {
        total = total.saturating_add(size(bytes.len()));
        Ok(())
    })?;
    Ok(total)
}

/// Writes name `bytes` after its `/`: `#xx` for bytes outside `!` to `~`, delimiters and `#`
/// (ISO 32000-2:2020, 7.3.5).
fn name(text: &mut Vec<u8>, bytes: &[u8]) {
    for &byte in bytes {
        if byte.is_ascii_graphic() && is_regular(byte) && byte != b'#' {
            text.push(byte);
        } else {
            text.push(b'#');
            text.extend(hex_digits(byte).map(|digit| digit.to_ascii_uppercase()));
        }
    }
}

/// Stream `old`, none for 0, then those `merged` into it, charged to `charge`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] past the memory budget.
fn olds(merged: &Merged, old: u32, charge: &mut Charge<'_>) -> Result<Vec<u32>, PdfError> {
    let mut found = Vec::new();
    if old != 0 {
        let more = merged.olds(old).count().saturating_add(1);
        charge.reserve(&mut found, more, OPERATION)?;
        found.push(old);
        found.extend(merged.olds(old));
    }
    Ok(found)
}

/// `value`'s low 40 bits.
fn pack(value: u64) -> [u8; 5] {
    [32_u32, 24, 16, 8, 0]
        .map(|shift| u8::try_from(value.wrapping_shr(shift) & 0xFF).unwrap_or_default())
}

/// The work reads of data a producer [charges](crate::overlay::Produce::charged) have left in
/// [`Bounds::produced`], at first the decoded limit and [`RATIO`], the most deflate decodes a byte
/// to, per byte of the files read.
///
/// # Errors
///
/// [`ErrorCode::Io`] if a source fails.
fn produced<'run>(run: &Rewrite<'run>) -> Result<&'run Cell<u64>, PdfError> {
    if let Some(found) = run.bounds.produced.get() {
        return Ok(found);
    }
    let given = run
        .objects
        .file_length()?
        .saturating_add(run.overlay.imported())
        .saturating_mul(RATIO)
        .saturating_add(run.objects.decoded_limit());
    Ok(run.bounds.produced.get_or_init(|| Cell::new(given)))
}

/// Object `number` of generation 0, as a rewrite numbers objects and an update those it adds
/// (ISO 32000-2:2020, 7.3.10).
const fn renumbered(number: u32) -> ObjectId {
    ObjectId {
        generation: 0,
        number,
    }
}

/// Tells `progress` of `done`, at most `total`, of `total`, which object streams, the
/// cross-reference stream and what changes add pass.
///
/// # Errors
///
/// [`ErrorCode::Cancelled`] when it cancels.
pub(crate) fn report(
    progress: Option<&dyn Progress>,
    done: u64,
    total: u64,
) -> Result<(), PdfError> {
    match progress {
        Some(found) if !found.update(done.min(total), total) => {
            Err(PdfError::new(ErrorCode::Cancelled, OPERATION))
        }
        Some(_) | None => Ok(()),
    }
}

/// Writes the document `run` describes, which [`check`] passed, to `sink`: header, objects,
/// table, trailer; the bytes written (ISO 32000-2:2020, 7.5, 14.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, trailer or data, or data not as long as told, [`ErrorCode::LimitExceeded`] past a limit, the object numbers, the policy's objects or the offsets a file takes, or when bookkeeping cannot grow, [`ErrorCode::Io`] if the source or the output fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for a filter it cannot undo, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn rewrite(run: &Rewrite<'_>, sink: &Sink) -> Result<u64, PdfError> {
    let (objects, overlay) = (run.objects, run.overlay);
    let next = run.past();
    let mut trailer = Object::Dictionary(overlay.trailer(objects)?);
    unmade(run, &mut trailer, next);
    let total = u64::from(overlay.next().saturating_sub(1));
    report(run.progress, 0, total)?;
    let count = objects.slots(next)?;
    let mut charge = objects.memory();
    let skipped = page::tree::skipped(objects, overlay, &mut charge)?;
    let embedded = embedded(run, &trailer, &mut charge)?;
    // Before the tables, so its bookkeeping is gone when they are made.
    let merged = if run.optimizations.contains(&Optimization::Deduplicate) {
        dedup::merged(run, (&trailer, &embedded), next, &mut charge)?
    } else {
        Merged::default()
    };
    if let Some(changes) = run.changes {
        changes.merged(&|old| merged.kept(old))?;
    }
    // Object and cross-reference streams are PDF 1.5 (7.5.7, 7.5.8).
    let packing = run.optimizations.contains(&Optimization::ObjectStreams) && since(run.version, 5);
    let (dense, slots) = tables(run, (count, packing), &mut charge)?;
    let mut numbers = Numbers {
        added: Vec::new(),
        charge,
        crypts: Bounds {
            work: Cell::new(overlay.walk_bytes(objects)?),
            ..Bounds::default()
        },
        digests: BTreeMap::new(),
        made: BTreeMap::new(),
        merged,
        new: Table {
            dense,
            size: next,
            sparse: run.sparse.then(BTreeMap::new),
        },
        others: BTreeSet::new(),
        run,
        slots,
    };
    let mut entries = roots(run, &trailer, &mut numbers)?;
    let mut out = Out {
        buffer: Vec::with_capacity(CHUNK),
        embedded: &embedded,
        handler: encryption(run, &mut entries, &mut numbers)?,
        hash: Some(Md5::default()),
        ivs: &RefCell::new(Vec::new()),
        sink,
        written: 0,
    };
    let mut header = format!("%PDF-{}.{}\n%", run.version.major, run.version.minor).into_bytes();
    header.extend_from_slice(&[0xE2, 0xE3, 0xCF, 0xD3, b'\n']);
    out.put(&header)?;
    let mut index = 0_usize;
    // Members of object streams are read on, each from the one before.
    let mut written = Written::default();
    let mut chunk = packing.then(objstm::Chunk::default);
    loop {
        added(&mut out, run, &mut numbers)?;
        let Some(&slot) = numbers.slots.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        if unpack(slot) & DONE != 0 {
            continue;
        }
        let old = u32::try_from(unpack(slot)).unwrap_or_default();
        let object = unskipped(run, &skipped, old, fetched(run, (old, next), &mut written)?)?;
        match chunk.as_mut() {
            Some(gathered) if !matches!(object, Object::Stream(..)) => {
                gathered.add(&mut out, &mut numbers, index, object)?;
            }
            Some(_) | None => {
                let offset = out.at()?;
                if let Some(held) = numbers.slots.get_mut(index.saturating_sub(1)) {
                    *held = pack(offset);
                }
                let new = renumbered(u32::try_from(index).unwrap_or_default());
                write(&mut out, run, &mut numbers, (new, old), object)?;
            }
        }
        if index.is_multiple_of(STEP) {
            report(run.progress, size(index), total)?;
        }
    }
    let packed = match chunk {
        Some(mut gathered) => gathered.finish(&mut out, &mut numbers)?,
        None => false,
    };
    finish(&mut out, run, &mut numbers, (&entries, packed))?;
    report(run.progress, total, total)?;
    Ok(out.written)
}

/// The `Root` and `Info` of `trailer` as written: under `run`'s new protection, a direct one as
/// an object of its own, or its strings would not be encrypted (ISO 32000-2:2020, 7.5.5, 7.6.2).
///
/// # Errors
///
/// As [`value`]: [`ErrorCode::Malformed`] for a damaged object or one past the table, [`ErrorCode::LimitExceeded`] past a limit, the object numbers or the policy's objects, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn roots(
    run: &Rewrite<'_>,
    trailer: &Object,
    numbers: &mut Numbers<'_>,
) -> Result<Vec<u8>, PdfError> {
    let mut entries = Vec::new();
    for key in [b"Root".as_slice(), b"Info"] {
        if let Some(found) = trailer.get(key) {
            entries.extend_from_slice(b" /");
            entries.extend_from_slice(key);
            entries.push(b' ');
            if run.protection.is_some() && !matches!(found, Object::Reference(_)) {
                let number = numbers.reserve(DONE)?;
                numbers.added.push((number, found));
                entries.extend_from_slice(format!("{number} 0 R").as_bytes());
            } else {
                value(&mut entries, found, numbers)?;
            }
        }
    }
    Ok(entries)
}

/// Whether `one` and `other` are streams a change adds alike: their data and dictionary, so that
/// one is written for both.
fn same(one: &Object, other: &Object) -> bool {
    let (
        &Object::Stream(ref first, Data::Bytes(ref data)),
        &Object::Stream(ref second, Data::Bytes(ref again)),
    ) = (one, other)
    else {
        return false;
    };
    (Arc::ptr_eq(data, again) || data == again)
        && first.len() == second.len()
        && first
            .iter()
            .zip(second)
            .all(|(left, right)| left.0 == right.0 && annotations::same(&left.1, &right.1))
}

/// Encrypts with `strings` each string in `object` but a signature's `Contents`, none in a stream
/// it holds, written as an object of its own (ISO 32000-2:2020, 7.6.2).
///
/// # Errors
///
/// [`ErrorCode::Io`] when the system's random number generator fails.
fn seal(strings: &Encryptor<'_>, object: &mut Object) -> Result<(), PdfError> {
    match *object {
        Object::Array(ref mut items) => {
            for item in items {
                seal(strings, item)?;
            }
        }
        Object::Dictionary(ref mut entries) => seal_entries(strings, entries)?,
        Object::String(ref mut bytes) => *bytes = strings.seal(bytes)?,
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..) => {}
    }
    Ok(())
}

/// [`seal`] of each of `entries`' values but a signature's `Contents` (ISO 32000-2:2020, 7.6.2).
///
/// # Errors
///
/// [`ErrorCode::Io`] when the system's random number generator fails.
fn seal_entries(strings: &Encryptor<'_>, entries: &mut Dictionary) -> Result<(), PdfError> {
    let signed = signature(entries);
    for entry in entries {
        if !signed || entry.0 != b"Contents" {
            seal(strings, &mut entry.1)?;
        }
    }
    Ok(())
}

/// The fully qualified names of the signed signature fields under `catalog`'s form, in order: a
/// field whose type, inherited, is `Sig` and that has a value (ISO 32000-2:2020, 12.7.4.1,
/// 12.7.5.5, 12.8).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or fields nested past the depth limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
fn signed(
    objects: Objects<'_>,
    overlay: &Overlay,
    catalog: &Object,
) -> Result<Vec<String>, PdfError> {
    let form = overlay.entry(objects, catalog, b"AcroForm")?;
    let mut found = Vec::new();
    if let Object::Array(fields) = overlay.entry(objects, &form, b"Fields")? {
        let (mut seen, mut charge) = (BTreeSet::new(), objects.memory());
        for field in fields {
            visit(
                objects,
                overlay,
                (field, "", None),
                objects.depth_limit(),
                (&mut seen, &mut charge, &mut found),
            )?;
        }
    }
    Ok(found)
}

/// Whether `version` is PDF 1.`minor` or later.
pub(crate) const fn since(version: Version, minor: u8) -> bool {
    version.major > 1 || version.minor >= minor
}

/// `count` as a `u64`.
pub(crate) fn size(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

/// Object `number` of `run`'s source, the generation its entry gives, looked up as
/// [`Rewrite::generation`] does; null when free or missing. A member of an object stream is read
/// on in `sequence`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or table, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter.
fn source<'store>(
    run: &Rewrite<'store>,
    number: u32,
    sequence: &mut Sequences<'store>,
) -> Result<Object, PdfError> {
    let Some(generation) = stored_generation(run.objects.within(run.bounds), number)? else {
        return Ok(Object::Null);
    };
    run.objects
        .owned_in(ObjectId { generation, number }, sequence, Some(run.bounds))
}

/// The table of new numbers and the slots of `count` objects, `packing` or not, charged to
/// `charge`: none where `run` is sparse.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::LimitExceeded`] when they
/// cannot be held.
fn tables(
    run: &Rewrite<'_>,
    (count, packing): (usize, bool),
    charge: &mut Charge<'_>,
) -> Result<(Vec<u32>, Vec<[u8; 5]>), PdfError> {
    let (mut dense, mut slots) = (Vec::new(), Vec::new());
    if run.sparse {
        return Ok((dense, slots));
    }
    let reserving = if packing { objstm::slots(count) } else { count };
    charge.take(
        reserved::<u32>(count).saturating_add(reserved::<[u8; 5]>(reserving)),
        OPERATION,
    )?;
    let limit = || PdfError::new(ErrorCode::LimitExceeded, OPERATION);
    // Reserved whole, so no growth holds two copies.
    dense.try_reserve_exact(count).map_err(|_error| limit())?;
    slots
        .try_reserve_exact(reserving)
        .map_err(|_error| limit())?;
    dense.resize(count, 0);
    Ok((dense, slots))
}

/// The stream `entries` and `data` as `run` writes it; one a change adds, of no `olds`, made
/// already and deflated where smaller.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or data, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for a filter it cannot undo, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn transform<'run>(
    run: &Rewrite<'run>,
    olds: &[u32],
    entries: Dictionary,
    data: Data,
) -> Result<(Dictionary, Body<'run>), PdfError> {
    // FlateDecode is PDF 1.2 (7.4.4).
    let flate = since(run.version, 2);
    if olds.is_empty() {
        return if flate {
            compress::compress(run, entries, data)
        } else {
            Ok((entries, Body::Kept(data)))
        };
    }
    let compress = flate && run.optimizations.contains(&Optimization::CompressStreams);
    if let Some(changes) = run.changes
        && let Some(changed) = changes.change(&run.bounded(), olds, &entries, &data)?
    {
        return match changed {
            (made, Body::Kept(kept)) if compress => compress::compress(run, made, kept),
            other => Ok(other),
        };
    }
    if compress {
        return compress::compress(run, entries, data);
    }
    Ok((entries, Body::Kept(data)))
}

/// Stream `entries` without the `Crypt` filter one of an unencrypted source may begin with.
///
/// A reader would take the data as not encrypted. The filters or the first may be a reference
/// (ISO 32000-2:2020, 7.4.10).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn uncrypted(
    run: &Rewrite<'_>,
    numbers: &mut Numbers<'_>,
    mut entries: Dictionary,
) -> Result<Dictionary, PdfError> {
    let objects = run.objects.within(&numbers.crypts);
    let direct = |object: &Object| match run.overlay.direct(objects, object.clone()) {
        Err(error) if doubtful(&error) && !objects.work().is_some_and(Meter::exhausted) => {
            Ok(object.clone())
        }
        found => found,
    };
    let opened = |object: &Object| {
        let mut found = direct(object)?;
        if let Object::Array(ref mut items) = found
            && let Some(first) = items.first_mut()
        {
            *first = direct(first)?;
        }
        Ok(found)
    };
    let is_crypt = |object: &Object| matches!(*object, Object::Name(ref name) if name == b"Crypt");
    let Some(filter) = entries.iter_mut().find(|entry| entry.0 == b"Filter") else {
        return Ok(entries);
    };
    let (first, referred) = if let Object::Array(ref items) = filter.1 {
        (true, items.first())
    } else {
        (false, Some(&filter.1))
    };
    let key = if let Some(&Object::Reference(id)) = referred {
        Some((id.number, id.generation, first))
    } else {
        None
    };
    if key.is_some_and(|known| numbers.others.contains(&known)) {
        return Ok(entries);
    }
    let found = opened(&filter.1)?;
    if !is_crypt(&found)
        && !matches!(found, Object::Array(ref items) if items.first().is_some_and(is_crypt))
    {
        if let Some(other) = key {
            numbers
                .charge
                .take(mapped::<(u32, u16, bool), ()>(1), OPERATION)?;
            let _new = numbers.others.insert(other);
        }
        return Ok(entries);
    }
    filter.1 = found;
    if let Some(parameters) = entries.iter_mut().find(|entry| entry.0 == b"DecodeParms") {
        parameters.1 = opened(&parameters.1)?;
    }
    Ok(without_crypt(entries))
}

/// Nulls in `object`, where `run` has changes, each reference of generation [`ADDED`] from
/// `past` on: none of the source or the overlay is to what those make (ISO 32000-2:2020, 7.3.10).
pub(crate) fn unmade(run: &Rewrite<'_>, object: &mut Object, past: u32) {
    if run.changes.is_none() {
        return;
    }
    match *object {
        Object::Array(ref mut items) => {
            for item in items {
                unmade(run, item, past);
            }
        }
        Object::Dictionary(ref mut entries) | Object::Stream(ref mut entries, _) => {
            for entry in entries {
                unmade(run, &mut entry.1, past);
            }
        }
        Object::Reference(id) if id.generation == ADDED && id.number >= past => {
            *object = Object::Null;
        }
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::String(_) => {}
    }
}

/// `value`'s 40 bits.
fn unpack(slot: [u8; 5]) -> u64 {
    slot.iter()
        .fold(0, |value, &byte| value.wrapping_shl(8) | u64::from(byte))
}

/// `object`, object `old`, where `skipped` lists it as a page tree node with a kid skipped under
/// it: its kids skipped left out and its `Count` the pages under it (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once the document changed.
fn unskipped(
    run: &Rewrite<'_>,
    skipped: &[(u32, u64)],
    old: u32,
    mut object: Object,
) -> Result<Object, PdfError> {
    let Some(&(_, pages)) = skipped
        .binary_search_by_key(&old, |node| node.0)
        .ok()
        .and_then(|at| skipped.get(at))
    else {
        return Ok(object);
    };
    let objects = run.objects.within(run.bounds);
    if let Object::Array(items) = run.overlay.entry(objects, &object, b"Kids")? {
        let mut kids = Vec::with_capacity(items.len());
        for item in items {
            if let Object::Reference(id) = item
                && page::tree::kid(objects, run.overlay, id, &[b"Kids"])?.is_none()
            {
                continue;
            }
            kids.push(item);
        }
        object.set(b"Kids", Some(Object::Array(kids)));
    }
    object.set(
        b"Count",
        Some(Object::Integer(i64::try_from(pages).unwrap_or(i64::MAX))),
    );
    Ok(object)
}

/// Writes `object` in PDF syntax, references as `numbers` gives them, a stream in it as a new
/// object written next (ISO 32000-2:2020, 7.3).
///
/// # Errors
///
/// As [`Numbering::reference`]: [`ErrorCode::Malformed`] for a damaged object or one past the table, [`ErrorCode::LimitExceeded`] past a limit, the object numbers or the policy's objects, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn value(text: &mut Vec<u8>, object: Object, numbers: &mut dyn Numbering) -> Result<(), PdfError> {
    match object {
        Object::Array(items) => {
            text.push(b'[');
            for (at, item) in items.into_iter().enumerate() {
                if at > 0 {
                    text.push(b' ');
                }
                value(text, item, numbers)?;
            }
            text.push(b']');
        }
        Object::Boolean(flag) => text.extend_from_slice(if flag { b"true" } else { b"false" }),
        Object::Dictionary(entries) => {
            text.extend_from_slice(b"<<");
            for (key, item) in entries {
                text.push(b'/');
                name(text, &key);
                text.push(b' ');
                value(text, item, numbers)?;
            }
            text.extend_from_slice(b">>");
        }
        Object::Integer(number) => text.extend_from_slice(number.to_string().as_bytes()),
        Object::Name(bytes) => {
            text.push(b'/');
            name(text, &bytes);
        }
        Object::Null => text.extend_from_slice(b"null"),
        // A new object where its reference goes (7.3.8, 7.3.10).
        stream @ Object::Stream(..) => {
            let number = numbers.stream(stream)?;
            text.extend_from_slice(format!("{number} 0 R").as_bytes());
        }
        Object::Real(number) => {
            let mut real = String::new();
            write_real(&mut real, number);
            text.extend_from_slice(real.as_bytes());
        }
        Object::Reference(id) => match numbers.reference(id)? {
            Some(found) => text
                .extend_from_slice(format!("{} {} R", found.number, found.generation).as_bytes()),
            None => text.extend_from_slice(b"null"),
        },
        Object::String(bytes) => {
            if bytes.iter().all(|byte| (0x20..=0x7E).contains(byte)) {
                text.push(b'(');
                for byte in bytes {
                    if matches!(byte, b'\\' | b'(' | b')') {
                        text.push(b'\\');
                    }
                    text.push(byte);
                }
                text.push(b')');
            } else {
                hex(text, &bytes);
            }
        }
    }
    Ok(())
}

/// Visits the field `node`, under its parent's fully qualified name and inherited type, and its
/// kids, at most `depth` deep, adding the signed ones to `found`; one in `seen`, charged to
/// `charge`, is skipped.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past `depth` or a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
fn visit(
    objects: Objects<'_>,
    overlay: &Overlay,
    node: (Object, &str, Option<Vec<u8>>),
    depth: u32,
    (seen, charge, found): (&mut BTreeSet<u32>, &mut Charge<'_>, &mut Vec<String>),
) -> Result<(), PdfError> {
    let (item, parent, inherited) = node;
    let below = depth
        .checked_sub(1)
        .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, OPERATION))?;
    if let Object::Reference(id) = item {
        if seen.contains(&id.number) {
            return Ok(());
        }
        charge.take(mapped::<u32, ()>(1), OPERATION)?;
        let _new = seen.insert(id.number);
    }
    let field = overlay.direct(objects, item)?;
    let partial = match overlay.entry(objects, &field, b"T")? {
        Object::String(bytes) => text(&bytes),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..) => String::new(),
    };
    let full = match (parent.is_empty(), partial.is_empty()) {
        (true, _) => partial,
        (false, true) => String::from(parent),
        (false, false) => format!("{parent}.{partial}"),
    };
    let kind = match field.get(b"FT") {
        Some(Object::Name(own)) => Some(own),
        Some(_) | None => inherited,
    };
    if kind.as_deref() == Some(b"Sig".as_slice())
        && field
            .get(b"V")
            .is_some_and(|signature| !matches!(signature, Object::Null))
    {
        found.push(full.clone());
    }
    if let Object::Array(kids) = overlay.entry(objects, &field, b"Kids")? {
        for kid in kids {
            visit(
                objects,
                overlay,
                (kid, &full, kind.clone()),
                below,
                (&mut *seen, &mut *charge, &mut *found),
            )?;
        }
    }
    Ok(())
}

/// Puts back first in a stream's `entries` the crypt filter `name` its read took out
/// (ISO 32000-2:2020, 7.4.10, 7.6.6).
fn with_crypt(entries: &mut Dictionary, name: Vec<u8>) {
    let mut taken = |key: &[u8]| {
        entries
            .iter()
            .position(|entry| entry.0 == key)
            .map(|at| entries.remove(at).1)
    };
    let mut filters = vec![Object::Name(b"Crypt".to_vec())];
    let mut parameters = vec![Object::Dictionary(vec![(
        b"Name".to_vec(),
        Object::Name(name),
    )])];
    let (found, given) = (taken(b"Filter"), taken(b"DecodeParms"));
    let count = match found {
        Some(Object::Array(items)) => {
            let count = items.len();
            filters.extend(items);
            count
        }
        Some(Object::Null) | None => 0,
        Some(
            other @ (Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_)),
        ) => {
            filters.push(other);
            1
        }
    };
    match given {
        Some(Object::Array(items)) => parameters.extend(items),
        Some(Object::Null) | None => parameters.resize(count.saturating_add(1), Object::Null),
        Some(
            other @ (Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_)),
        ) => parameters.push(other),
    }
    entries.push((b"Filter".to_vec(), Object::Array(filters)));
    entries.push((b"DecodeParms".to_vec(), Object::Array(parameters)));
}

/// Writes object `new`, `old` before, 0 for one a change adds: `object`, and a stream's data, as
/// `run` transforms it, with its `Length` (ISO 32000-2:2020, 7.3.8, 7.3.10).
///
/// Its strings and data are encrypted where `out` has a handler (7.6.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or data, or data not as long as told, [`ErrorCode::LimitExceeded`] past a limit, the object numbers or the policy's objects, [`ErrorCode::Io`] if the source or the output fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for a filter it cannot undo, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn write(
    out: &mut Out<'_>,
    run: &Rewrite<'_>,
    numbers: &mut dyn Numbering,
    (new, old): (ObjectId, u32),
    mut object: Object,
) -> Result<(), PdfError> {
    let mut text = format!("{} {} obj\n", new.number, new.generation).into_bytes();
    // Not a cross-reference stream's (7.5.8.2).
    let strings = match out.handler {
        Some(handler)
            if !matches!(object, Object::Dictionary(ref entries) | Object::Stream(ref entries, _)
                if typed(entries, b"XRef")) =>
        {
            handler.string_encryptor((new, out.ivs), OPERATION)?
        }
        Some(_) | None => None,
    };
    let Object::Stream(mut dictionary, data) = object else {
        if let Some(found) = strings.as_ref() {
            seal(found, &mut object)?;
        }
        value(&mut text, object, numbers)?;
        text.extend_from_slice(b"\nendobj\n");
        return out.put(&text);
    };
    dictionary.retain(|entry| entry.0 != b"Length");
    let mut charge = run.objects.memory();
    let olds = olds(numbers.merged(), old, &mut charge)?;
    let source = match data {
        Data::Stored(id) => Some(id),
        Data::Bytes(_) | Data::Produced(_) => None,
    };
    let (mut entries, body) = transform(run, &olds, dictionary, data)?;
    let malformed = || PdfError::new(ErrorCode::Malformed, OPERATION);
    let opened = |id| stream::stored_data(run.objects, id)?.ok_or_else(malformed);
    // The source's data, read once, and the crypt filter it names.
    let (mut stored, mut crypt) = (None, None);
    let length = match body {
        Body::Kept(Data::Bytes(ref bytes)) => size(bytes.len()),
        Body::Kept(ref produced @ Data::Produced(ref producer)) => {
            producer.length(asking(run, produced)?)?
        }
        Body::Made(length, _) => length,
        Body::Kept(Data::Stored(id)) => {
            let (pull, known, named) = opened(id)?;
            (stored, crypt) = (Some(pull), named);
            known.ok_or_else(malformed)?
        }
    };
    // Re-encoded, it keeps that filter too (7.6.6).
    if let (Some(id), true, None) = (source, run.encrypt, stored.as_ref()) {
        crypt = stream::crypt_filter(run.objects, id)?;
    }
    if run.protection.is_some() {
        (crypt, entries) = (None, numbers.protected(run, entries)?);
    }
    let mut cipher = None;
    if let Some(handler) = out.handler {
        let how = (crypt.as_deref(), out.embedded.contains(&old));
        cipher = handler.stream_encryptor(run.objects, (new, out.ivs), &entries, how)?;
        if let Some(name) = crypt {
            with_crypt(&mut entries, name);
        }
        if let Some(found) = strings.as_ref() {
            seal_entries(found, &mut entries)?;
        }
    }
    let written = cipher.as_ref().map_or(length, |found| found.length(length));
    entries.push((
        b"Length".to_vec(),
        Object::Integer(i64::try_from(written).map_err(|_error| malformed())?),
    ));
    value(&mut text, Object::Dictionary(entries), numbers)?;
    text.extend_from_slice(b"\nstream\n");
    out.put(&text)?;
    let mut given = 0_u64;
    let mut give = |target: &mut Out<'_>, bytes: &[u8]| {
        given = given.saturating_add(size(bytes.len()));
        match cipher.as_mut() {
            Some(found) => found.update(bytes, &mut |piece| target.put(piece)),
            None => target.put(bytes),
        }
    };
    match body {
        Body::Kept(Data::Bytes(bytes)) => give(out, &bytes)?,
        Body::Kept(ref produced @ Data::Produced(ref producer)) => {
            producer.write(asking(run, produced)?, &mut |bytes| give(out, bytes))?;
        }
        Body::Made(_, made) => made.write(&mut |bytes| give(out, bytes))?,
        Body::Kept(Data::Stored(_)) => {
            let mut pull = stored.take().ok_or_else(malformed)?;
            let mut buffer = vec![0; CHUNK];
            loop {
                let pulled = pull.pull(&mut buffer)?;
                let Some(bytes) = buffer.get(..pulled).filter(|bytes| !bytes.is_empty()) else {
                    break;
                };
                give(out, bytes)?;
            }
        }
    }
    if let Some(found) = cipher.as_mut() {
        found.finish(&mut |piece| out.put(piece))?;
    }
    if given != length {
        return Err(malformed());
    }
    out.put(b"\nendstream\nendobj\n")
}
