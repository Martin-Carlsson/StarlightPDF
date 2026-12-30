//! An incremental update: the source's bytes, then the changed and new objects, a
//! cross-reference section and a trailer (ISO 32000-2:2020, 7.5.6).

use alloc::collections::{BTreeMap, BTreeSet};
use core::cell::RefCell;
use core::iter;

use crate::crypto::md5::Md5;
use crate::limits::{Charge, OBJECT_SPARE, mapped};
use crate::object_stream::Sequences;
use crate::objects::{ObjectId, XrefKind};
use crate::output::Sink;
use crate::overlay::{Dictionary, Object, Overlay, stored_generation};
use crate::progress::Progress;
use crate::store::Objects;
use crate::writer::dedup::{Merged, Set};
use crate::writer::{
    CHUNK, Numbering, OPERATION, Out, Rewrite, STEP, bounds, embedded, identify, name, renumbered,
    report, size, source, value, write, xref_stream,
};
use crate::xref;
use crate::{ErrorCode, PdfError};

/// The trailer entries the update writes itself (ISO 32000-2:2020, 7.5.5, 7.5.6, 14.4).
const OWN: [&[u8]; 6] = [b"ID", b"Info", b"Prev", b"Root", b"Size", b"XRefStm"];

/// A cross-reference stream's entries beside the trailer's (ISO 32000-2:2020, 7.3.8.2, 7.5.8.2).
const STREAM: [&[u8]; 10] = [
    b"DL",
    b"DecodeParms",
    b"F",
    b"FDecodeParms",
    b"FFilter",
    b"Filter",
    b"Index",
    b"Length",
    b"Type",
    b"W",
];

/// An update's numbering: each object under its own number and generation, the imported objects
/// references reach queued to be written, a stream an object holds numbered past the others.
struct Own<'run> {
    /// Streams objects hold, by number, until written after them.
    added: Vec<(u32, Object)>,
    /// What the bookkeeping is charged.
    charge: Charge<'run>,
    /// None.
    merged: Merged,
    /// The number the next stream an object holds gets.
    next: u32,
    /// The entries, by number: offset or next free number, generation and whether in use; a
    /// free one is there before the objects are written.
    offsets: BTreeMap<u32, (u64, u16, bool)>,
    /// The changes.
    overlay: &'run Overlay,
    /// Imported objects reached, not yet written.
    queued: Vec<u32>,
    /// Imported objects reached.
    reached: BTreeSet<u32>,
}

impl Own<'_> {
    /// Writes object `id`, `object`, then the streams it holds (ISO 32000-2:2020, 7.3.10).
    ///
    /// # Errors
    ///
    /// As [`write()`]: [`ErrorCode::Malformed`] for a damaged object or data, or data not as long as told, [`ErrorCode::LimitExceeded`] past a limit, the object numbers or the offsets a file takes, [`ErrorCode::Io`] if the source or the output fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for a filter it cannot undo, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn put(
        &mut self,
        out: &mut Out<'_>,
        run: &Rewrite<'_>,
        id: ObjectId,
        object: Object,
    ) -> Result<(), PdfError> {
        let mut next = Some((id, object));
        while let Some((held, found)) = next {
            self.charge
                .take(mapped::<u32, (u64, u16, bool)>(1), OPERATION)?;
            let _old = self
                .offsets
                .insert(held.number, (out.at()?, held.generation, true));
            write(out, run, self, (held, held.number), found)?;
            next = self
                .added
                .pop()
                .map(|(number, stream)| (renumbered(number), stream));
        }
        Ok(())
    }
}

impl Numbering for Own<'_> {
    fn merged(&self) -> &Merged {
        &self.merged
    }

    // An update keeps the source's protection (ISO 32000-2:2020, 7.5.6).
    fn protected(
        &mut self,
        _run: &Rewrite<'_>,
        entries: Dictionary,
    ) -> Result<Dictionary, PdfError> {
        Ok(entries)
    }

    fn reference(&mut self, id: ObjectId) -> Result<Option<ObjectId>, PdfError> {
        if self.overlay.is_imported(id.number) && !self.reached.contains(&id.number) {
            self.charge.take(mapped::<u32, ()>(1), OPERATION)?;
            self.charge
                .reserve_or(&mut self.queued, 1, (OPERATION, ErrorCode::LimitExceeded))?;
            let _new = self.reached.insert(id.number);
            self.queued.push(id.number);
        }
        Ok(Some(id))
    }

    fn stream(&mut self, stream: Object) -> Result<u32, PdfError> {
        let number = self.next;
        self.next = number
            .checked_add(1)
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, OPERATION))?;
        self.charge.reserve_as(
            &mut self.added,
            1,
            (OBJECT_SPARE, OPERATION, ErrorCode::LimitExceeded),
        )?;
        self.added.push((number, stream));
        Ok(number)
    }
}

/// Writes the document of `objects` and `overlay` to `sink` as its source's bytes and an update
/// of its changes; the bytes written and the offset of object `marked` where written
/// (ISO 32000-2:2020, 7.5.6).
///
/// The update, where changed, holds the changed and new objects and the imported objects they
/// reach, under their own numbers and generations, encrypted where `encrypt`; `progress` is told
/// of the source's bytes copied.
///
/// # Errors
///
/// [`ErrorCode::IncrementalRefused`] where the table is found damaged meanwhile, [`ErrorCode::Malformed`] for a damaged object, trailer or data, data not as long as told or a source that ends early, [`ErrorCode::LimitExceeded`] past a limit, the object numbers or the offsets a file takes, [`ErrorCode::Io`] if the source or the output fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for a filter it cannot undo, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn append(
    objects: Objects<'_>,
    overlay: &Overlay,
    (encrypt, progress): (bool, Option<&dyn Progress>),
    (sink, marked): (&Sink, Option<u32>),
) -> Result<(u64, Option<u64>), PdfError> {
    let bounds = bounds(objects);
    let run = &Rewrite {
        bounds: &bounds,
        changes: None,
        encrypt,
        objects,
        optimizations: &[],
        overlay,
        owner: None,
        part: false,
        progress,
        protection: None,
        sparse: false,
        // Whether a stream an object holds is deflated (7.4.4).
        version: objects.version(),
    };
    let mut charge = objects.memory();
    let (mut files, mut update) = (BTreeSet::new(), None);
    // Read before the first byte is written.
    if overlay.is_changed() {
        let trailer = overlay.trailer(objects)?;
        files = embedded(run, &Object::Dictionary(trailer.clone()), &mut charge)?;
        let mut own = Own {
            added: Vec::new(),
            charge,
            merged: Merged::default(),
            next: run.past(),
            offsets: BTreeMap::new(),
            overlay,
            queued: Vec::new(),
            reached: BTreeSet::new(),
        };
        // The kind of the source's last section (7.5.8).
        let table = xref::is_table(objects, objects.newest())?;
        freed(run, &trailer, &mut own)?;
        let entries = carried(objects, trailer, table, &mut own)?;
        update = Some((own, table, entries));
    }
    // Its offsets would not hold.
    let refused = || PdfError::new(ErrorCode::IncrementalRefused, OPERATION);
    if objects.rebuilt() {
        return Err(refused());
    }
    let mut out = Out {
        buffer: Vec::with_capacity(CHUNK),
        embedded: &files,
        handler: objects.security().filter(|_| run.encrypt),
        hash: update.is_some().then(Md5::default),
        ivs: &RefCell::new(Vec::new()),
        sink,
        written: 0,
    };
    copy(&mut out, run, update.is_some())?;
    let offset = if let Some((own, table, entries)) = update {
        updated(&mut out, run, own, (table, entries, marked))?
    } else {
        None
    };
    out.flush()?;
    if objects.rebuilt() {
        return Err(refused());
    }
    Ok((out.written, offset))
}

/// The source's objects `run` reaches from `candidates` and `reached` does not, none through one
/// in `reached` (ISO 32000-2:2020, 7.3.10).
///
/// Charged to `charge`, `total` told to the progress callback.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged table or trailer, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn beyond(
    run: &Rewrite<'_>,
    (reached, candidates): (&Set, &BTreeSet<u32>),
    total: u64,
    charge: &mut Charge<'_>,
) -> Result<Set, PdfError> {
    let size = run.objects.size();
    // Numbers past the bytes are few.
    let mut free = Set::new(size, u64::from(size) > total, charge)?;
    let (mut held, mut pending, mut visits) = (Vec::new(), Vec::new(), 0_usize);
    let mut sequence = Sequences::default();
    for &candidate in candidates {
        if !reached.contains(candidate) {
            charge.reserve_or(&mut pending, 1, (OPERATION, ErrorCode::LimitExceeded))?;
            pending.push(candidate);
        }
        while let Some(number) = pending.pop() {
            if reached.contains(number) || !free.insert(number, charge)? {
                continue;
            }
            tick(run, &mut visits, total)?;
            // Its references unknown, none is freed through it.
            let object = match source(run, number, &mut sequence) {
                Err(error) if unparsed(&error, number) => Object::Null,
                other => other?,
            };
            held.clear();
            refer(&object, &mut held, charge)?;
            for &id in &held {
                if !reached.contains(id.number) && !free.contains(id.number) && stored(run, id)? {
                    charge.reserve_or(&mut pending, 1, (OPERATION, ErrorCode::LimitExceeded))?;
                    pending.push(id.number);
                }
            }
        }
    }
    Ok(free)
}

/// The update's trailer entries, written (ISO 32000-2:2020, 7.5.5, 7.5.6, 7.5.8.2).
///
/// `trailer`'s `Root` and `Info`, then the source's but those it writes itself and, after a
/// cross-reference stream, the stream's own.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged trailer, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn carried(
    objects: Objects<'_>,
    trailer: Dictionary,
    table: bool,
    own: &mut Own<'_>,
) -> Result<Vec<u8>, PdfError> {
    let mut source = match objects.owned_trailer()? {
        Object::Dictionary(entries) => entries,
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => Vec::new(),
    };
    source.retain(|entry| {
        let key = entry.0.as_slice();
        !OWN.contains(&key) && (table || !STREAM.contains(&key))
    });
    let mut text = Vec::new();
    for (key, item) in trailer.into_iter().chain(source) {
        text.extend_from_slice(b" /");
        name(&mut text, &key);
        text.push(b' ');
        value(&mut text, item, own)?;
    }
    Ok(text)
}

/// Copies `run`'s source to `out` in pieces, then, where an update `follows`, an end-of-line where
/// it ends without one (ISO 32000-2:2020, 7.5.1, 7.5.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a source that ends early, [`ErrorCode::Io`] if the source or the output fails, [`ErrorCode::Cancelled`] when the progress callback cancels.
fn copy(out: &mut Out<'_>, run: &Rewrite<'_>, follows: bool) -> Result<(), PdfError> {
    let objects = run.objects;
    let total = objects.file_length()?;
    let (mut buffer, mut done, mut last) = (vec![0; CHUNK], 0_u64, b'\n');
    while let Some(left) = total.checked_sub(done).filter(|&left| left > 0) {
        let wanted = usize::try_from(left).unwrap_or(CHUNK).min(CHUNK);
        let piece = buffer.get_mut(..wanted).unwrap_or_default();
        let count = objects.input().read(done, piece, OPERATION)?;
        let bytes = piece
            .get(..count)
            .filter(|read| !read.is_empty())
            .ok_or_else(|| objects.malformed())?;
        out.put(bytes)?;
        last = bytes.last().copied().unwrap_or(last);
        done = done.saturating_add(size(count));
        report(run.progress, done, total)?;
    }
    if follows && !matches!(last, b'\n' | b'\r') {
        out.put(b"\n")?;
    }
    Ok(())
}

/// The source's objects a changed object, or the changed trailer `trailer`, no longer refers to
/// though its source version, or the source's trailer `old`, did (ISO 32000-2:2020, 7.3.10, 7.5.5).
///
/// Charged to `charge`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged table or trailer, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn dropped(
    run: &Rewrite<'_>,
    (trailer, old): (&Dictionary, &Object),
    charge: &mut Charge<'_>,
) -> Result<BTreeSet<u32>, PdfError> {
    let (overlay, size) = (run.overlay, run.objects.size());
    let (mut held, mut kept, mut candidates) = (Vec::new(), Vec::new(), BTreeSet::new());
    let mut sequence = Sequences::default();
    let mut pair = overlay.edited_trailer().map(|_| {
        let roots = [b"Root".as_slice(), b"Info"];
        let before = roots.iter().filter_map(|key| old.get(key)).collect();
        (Object::Array(before), Object::Dictionary(trailer.clone()))
    });
    let mut from = Some(0);
    loop {
        let (before, after) = if let Some(found) = pair.take() {
            found
        } else if let Some(start) = from
            && let Some((number, _, object)) = overlay.edited_from(start)
            && number < size
        {
            from = number.checked_add(1);
            // Its references unknown, none is dropped.
            let before = match source(run, number, &mut sequence) {
                Err(error) if unparsed(&error, number) => Object::Null,
                other => other?,
            };
            (before, object)
        } else {
            break;
        };
        held.clear();
        kept.clear();
        refer(&before, &mut held, charge)?;
        refer(&after, &mut kept, charge)?;
        kept.sort_unstable_by_key(|id: &ObjectId| id.number);
        for &id in &held {
            if kept
                .binary_search_by_key(&id.number, |found| found.number)
                .is_err()
                && !candidates.contains(&id.number)
                && stored(run, id)?
            {
                charge.take(mapped::<u32, ()>(1), OPERATION)?;
                let _new = candidates.insert(id.number);
            }
        }
    }
    Ok(candidates)
}

/// Marks free in `own` each object the source reaches and the changed document does not, object 0
/// heading their list, ascending, on to the source's head (ISO 32000-2:2020, 7.5.4).
///
/// Only where a changed object, or the trailer `trailer` where changed, drops a reference its
/// source version held: the document is walked from the trailer until each object so dropped is
/// reached. Each it does not reach is freed, as are the objects that reaches in the source that it
/// does not; none where an object it reaches cannot be parsed.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged table or trailer, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn freed(run: &Rewrite<'_>, trailer: &Dictionary, own: &mut Own<'_>) -> Result<(), PdfError> {
    let objects = run.objects;
    let mut charge = objects.memory();
    let old = objects.owned_trailer()?;
    let candidates = dropped(run, (trailer, &old), &mut charge)?;
    if candidates.is_empty() {
        return Ok(());
    }
    // The update's trailer: its own entries and those it carries.
    let mut roots = Vec::new();
    refer(
        &Object::Dictionary(trailer.clone()),
        &mut roots,
        &mut charge,
    )?;
    if let Object::Dictionary(ref entries) = old {
        for entry in entries {
            if !matches!(entry.0.as_slice(), b"Root" | b"Info") {
                refer(&entry.1, &mut roots, &mut charge)?;
            }
        }
    }
    let total = objects.file_length()?;
    let Some(reached) = reach(run, (roots, &candidates), total, &mut charge)? else {
        return Ok(());
    };
    let free = beyond(run, (&reached, &candidates), total, &mut charge)?;
    let bounded = objects.within(run.bounds);
    // Where it names an object (7.5.4).
    let head = match bounded.entry(0)? {
        Some(entry) if entry.kind == XrefKind::Free && entry.offset < u64::from(objects.size()) => {
            entry.offset
        }
        Some(_) | None => 0,
    };
    let (mut last, mut generation, mut next) = (0, u16::MAX, Some(1));
    let mut link = |number: u32, entry: (u64, u16)| {
        own.charge
            .take(mapped::<u32, (u64, u16, bool)>(1), OPERATION)?;
        let _old = own.offsets.insert(number, (entry.0, entry.1, false));
        Ok::<(), PdfError>(())
    };
    while let Some(number) = next.and_then(|at| free.first_from(at)) {
        next = number.checked_add(1);
        link(last, (u64::from(number), generation))?;
        // 65535 is never reused.
        generation = stored_generation(bounded, number)?
            .unwrap_or_default()
            .saturating_add(1);
        last = number;
    }
    if last != 0 {
        link(last, (head, generation))?;
    }
    Ok(())
}

/// The objects `run`'s changed document reaches from `roots` (ISO 32000-2:2020, 7.3.10).
///
/// `None` once it reaches each of `candidates`, or an object it cannot parse; charged to
/// `charge`, `total` told to the progress callback.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged table or trailer, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn reach(
    run: &Rewrite<'_>,
    (roots, candidates): (Vec<ObjectId>, &BTreeSet<u32>),
    total: u64,
    charge: &mut Charge<'_>,
) -> Result<Option<Set>, PdfError> {
    let past = run.past();
    // Numbers past the bytes are few.
    let mut reached = Set::new(past, u64::from(past) > total, charge)?;
    let (mut held, mut pending, mut visits) = (roots, Vec::new(), 0_usize);
    let (mut left, mut sequence, mut viewed) =
        (candidates.len(), Sequences::default(), Sequences::default());
    loop {
        for &id in &held {
            if id.number != 0
                && id.number < past
                && !reached.contains(id.number)
                && run.generation(id.number)? == Some(id.generation)
            {
                charge.reserve_or(&mut pending, 1, (OPERATION, ErrorCode::LimitExceeded))?;
                pending.push(id.number);
            }
        }
        held.clear();
        let Some(number) = pending.pop() else {
            return Ok(Some(reached));
        };
        if !reached.insert(number, charge)? {
            continue;
        }
        tick(run, &mut visits, total)?;
        if candidates.contains(&number) {
            left = left.saturating_sub(1);
            if left == 0 {
                return Ok(None);
            }
        }
        let object = match run.overlay.get_in(run.objects, number, None, &mut viewed) {
            Ok(Some((_, found))) => Ok(found),
            Ok(None) => source(run, number, &mut sequence),
            Err(error) => Err(error),
        };
        match object {
            Ok(found) => refer(&found, &mut held, charge)?,
            Err(error) if unparsed(&error, number) => return Ok(None),
            Err(error) => return Err(error),
        }
    }
}

/// Appends the references `object` holds to `found`, charged to `charge` (ISO 32000-2:2020,
/// 7.3.10).
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::LimitExceeded`] when they
/// cannot be held.
fn refer(
    object: &Object,
    found: &mut Vec<ObjectId>,
    charge: &mut Charge<'_>,
) -> Result<(), PdfError> {
    match *object {
        Object::Array(ref items) => {
            for item in items {
                refer(item, found, charge)?;
            }
        }
        Object::Dictionary(ref entries) | Object::Stream(ref entries, _) => {
            for entry in entries {
                refer(&entry.1, found, charge)?;
            }
        }
        Object::Reference(id) => {
            charge.reserve_or(found, 1, (OPERATION, ErrorCode::LimitExceeded))?;
            found.push(id);
        }
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::String(_) => {}
    }
    Ok(())
}

/// The runs of consecutive numbers in `offsets`: the first and the count (ISO 32000-2:2020,
/// 7.5.4, 7.5.8.2).
fn runs(offsets: &BTreeMap<u32, (u64, u16, bool)>) -> impl Iterator<Item = (u32, usize)> + '_ {
    let mut from = offsets.keys().next().copied();
    iter::from_fn(move || {
        let first = from.take()?;
        let (mut last, mut count) = (first, 1_usize);
        for &number in offsets.range(first..).skip(1).map(|entry| entry.0) {
            if last.checked_add(1) != Some(number) {
                from = Some(number);
                break;
            }
            (last, count) = (number, count.saturating_add(1));
        }
        Some((first, count))
    })
}

/// Whether `id` refers to an object of `run`'s source (ISO 32000-2:2020, 7.3.10).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged table under strict, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for a cross-reference stream in an unknown filter, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn stored(run: &Rewrite<'_>, id: ObjectId) -> Result<bool, PdfError> {
    Ok(id.number != 0
        && id.number < run.objects.size()
        && stored_generation(run.objects.within(run.bounds), id.number)? == Some(id.generation))
}

/// Counts a visit in `visits`, telling the progress callback of none of `total` done every
/// [`STEP`].
///
/// # Errors
///
/// [`ErrorCode::Cancelled`] when it cancels.
fn tick(run: &Rewrite<'_>, visits: &mut usize, total: u64) -> Result<(), PdfError> {
    *visits = visits.wrapping_add(1);
    if visits.is_multiple_of(STEP) {
        report(run.progress, 0, total)?;
    }
    Ok(())
}

/// Whether `error` is object `number` failing to parse.
fn unparsed(error: &PdfError, number: u32) -> bool {
    error.code() == ErrorCode::Malformed && error.object_number == Some(number)
}

/// Writes the update after the source's bytes (ISO 32000-2:2020, 7.5.4, 7.5.5, 7.5.6, 7.5.8).
///
/// The objects `own` numbers, the overlay's, then the imported objects they reach; then a
/// cross-reference table, or a stream unless `table`, and the trailer of `entries`, with `Prev`
/// the source's last section; the offset of object `marked` where written.
///
/// # Errors
///
/// As [`Own::put`]: [`ErrorCode::Malformed`] for a damaged object, trailer or data, or data not as long as told, [`ErrorCode::LimitExceeded`] past a limit, the object numbers or the offsets a file takes, [`ErrorCode::Io`] if the source or the output fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for a filter it cannot undo, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn updated(
    out: &mut Out<'_>,
    run: &Rewrite<'_>,
    mut own: Own<'_>,
    (table, entries, marked): (bool, Vec<u8>, Option<u32>),
) -> Result<Option<u64>, PdfError> {
    let (objects, overlay) = (run.objects, run.overlay);
    let mut from = Some(0);
    while let Some(start) = from
        && let Some((number, generation, object)) = overlay.edited_from(start)
    {
        from = number.checked_add(1);
        // Freed.
        if own.offsets.contains_key(&number) {
            continue;
        }
        own.put(out, run, ObjectId { generation, number }, object)?;
    }
    let mut sequence = Sequences::default();
    while let Some(number) = own.queued.pop() {
        // Changed here: written already.
        if own.offsets.contains_key(&number) {
            continue;
        }
        if let Some((generation, object)) = overlay.get_in(objects, number, None, &mut sequence)? {
            own.put(out, run, ObjectId { generation, number }, object)?;
        }
    }
    let found = marked
        .and_then(|number| own.offsets.get(&number))
        .filter(|entry| entry.2)
        .map(|entry| entry.0);
    let at = out.at()?;
    let mut text = entries;
    text.extend_from_slice(format!(" /Prev {}", objects.newest()).as_bytes());
    if table {
        out.put(b"xref\n")?;
        let mut rows = own.offsets.values();
        for (first, count) in runs(&own.offsets) {
            out.put(format!("{first} {count}\n").as_bytes())?;
            for &(offset, generation, used) in rows.by_ref().take(count) {
                let kind = if used { 'n' } else { 'f' };
                out.put(format!("{offset:010} {generation:05} {kind}\r\n").as_bytes())?;
            }
        }
        out.flush()?;
        let mut trailer = format!("trailer\n<< /Size {}", own.next).into_bytes();
        trailer.extend_from_slice(&text);
        identify(out, run, &mut trailer)?;
        trailer.extend_from_slice(format!(" >>\nstartxref\n{at}\n%%EOF\n").as_bytes());
        return out.put(&trailer).map(|()| found);
    }
    // The stream itself, past the others (7.5.8.2).
    let number = own.next;
    own.charge
        .take(mapped::<u32, (u64, u16, bool)>(1), OPERATION)?;
    let _old = own.offsets.insert(number, (at, 0, true));
    let mut index = b" /Index [".to_vec();
    for (first, count) in runs(&own.offsets) {
        index.extend_from_slice(format!("{first} {count} ").as_bytes());
    }
    let _space = index.pop();
    index.push(b']');
    index.extend_from_slice(&text);
    out.flush()?;
    identify(out, run, &mut index)?;
    let rows = |give: &mut dyn FnMut([u64; 3]) -> Result<(), PdfError>| {
        for &(offset, generation, used) in own.offsets.values() {
            give([u64::from(used), offset, u64::from(generation)])?;
        }
        Ok(())
    };
    let most = u64::from(number).saturating_add(1);
    xref_stream::section(out, (&rows, own.offsets.len()), (number, most), &index, at)
        .map(|()| found)
}
