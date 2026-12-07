//! Shadings turned grey: their colours read through their function and space where the renderer
//! reads them, and fitted, or for a function of two inputs by a grid (ISO 32000-2:2020, 7.10.2,
//! 7.10.4, 8.7.4.5).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};
use core::mem::take;
use core::slice::Iter;

use crate::crypto::sha2::sha256;
use crate::document::Optimization;
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object};
use crate::render::colour::{self, Intent, Space, Spaces};
use crate::render::data::{self, Resolved, Scope};
use crate::render::fixed::{Fixed, byte, quotient, saturated};
use crate::render::function::calculator::token;
use crate::render::function::{self, Function, VALUES, elementary};
use crate::render::job::{Job, work_limit};
use crate::render::optimize::gray::{
    Behind, GRAY, Resources, background, chain_end, content_bytes, defaulted, drawn_on, grey, rank,
    readable, real, standing,
};
use crate::render::optimize::resample::deflated;
use crate::render::optimize::{counted, kept};
use crate::render::shading::{RAMP_LAST, fits, mesh_decode, ramp_input, widths};
use crate::store::CACHES;
use crate::writer::{ADDED, OBJECT, Rewrite, digest, digits, highest_first, since, size, unmade};
use crate::{ErrorCode, PdfError};

/// The bytes an object written once is charged in the table of places: its digest and place, in
/// tree nodes half full (the 64-bit size).
const ENTRY: u64 = 84;

/// The bytes the data of a stream in an object written once is charged beside its bytes: its slot
/// (the 64-bit size).
const DATA: u64 = 24;

/// The most samples a grid of a function of two inputs takes.
const GRID: u64 = 0x8_0000;

/// The most straight pieces stitched: past them, samples are smaller.
const LINES: usize = 256;

/// The places after the point most numbers are written to: millionths.
const MILLIONTHS: u32 = 6;

/// The most places after the point a number is written to: past them, 32 fraction bits tell no
/// more.
pub(super) const PLACES: u32 = 10;

/// How far rounding may move a value, in 32 fraction bits: a 16-bit step.
const ROUNDING: i64 = 1 << 16;

/// The bytes a slot of the list of objects written once takes: the boxes of its bytes and of its
/// streams' data (the 64-bit size).
const SLOT: u64 = 32;

/// The fewest steps of the last place written a domain takes (7.3.3).
const STEPS: i128 = 10_000;

/// Work entries of one dictionary share per byte of content of the objects they draw on first: of a
/// calculator function, the most an operator, two bytes at least, takes, at each of a ramp's 4,096
/// points (7.10.5, 8.7.4.5.3).
const BYTE_WORK: u64 = 196_608;

/// The most objects a save keeps [`content_bytes`] of: the largest counted.
const SIZES: usize = 1024;

/// How far, in 16-bit units, a grey may miss the source's: a quarter of an 8-bit step.
pub(super) const TOLERANCE: i64 = 64;

/// Work entries of one dictionary share: a render's most, and [`BYTE_WORK`] for each byte of
/// content of the objects they draw on first.
pub(super) struct Share<'save> {
    /// What is left of it.
    left: Cell<u64>,
    /// The digests of the objects they draw on, as [`drawn_on`] tells.
    seen: RefCell<BTreeSet<[u8; 32]>>,
    /// The save's [`Sizes`].
    sizes: &'save Sizes,
}

/// [`content_bytes`] of objects by number and generation, counted once a save, of the [`SIZES`]
/// largest objects.
pub(super) type Sizes = RefCell<BTreeMap<(u32, u16), u64>>;

/// The objects turning grey adds, each written once: the functions shadings take and the spaces
/// references stood for (7.3.10, 7.10.1).
#[derive(Default)]
pub(super) struct Written(RefCell<Made>);

/// What [`Written`] holds.
#[derive(Default)]
struct Made {
    /// The bytes the save holds beside them that give no way: the walk's.
    beside: u64,
    /// The bytes they take.
    held: u64,
    /// The bytes greys left in the object being made take, until the next is.
    left: u64,
    /// Each one's place, by its digest.
    places: BTreeMap<[u8; 32], u32>,
    /// Each one as written, packed: its bytes, and its streams' data in order.
    written: Vec<Packed>,
}

/// An object packed: its bytes, and its streams' data in order.
type Packed = (Box<[u8]>, Box<[Data]>);

/// The outputs' `Range`s of a calculator function whose grey may be a program.
type Ranges = Option<Vec<[Fixed; 2]>>;

/// Along each side of a grid, how far mixing it misses one twice as fine there past [`TOLERANCE`],
/// summed, and that grid.
type Sides = [Option<(u64, Vec<u16>)>; 2];

/// A grid of greys half as fine as another along a side, and that side.
type Halved<'grid> = (&'grid [u16], usize);

/// A grid of greys kept for the next step, as [`Halved`] tells it, where one is.
type Spare = Option<(Vec<u16>, usize)>;

/// A grid of greys: its pieces along each side, and its greys row by row.
type Tones = ([u32; 2], Vec<u16>);

/// A grey function of one shading.
#[derive(Clone)]
pub(super) struct Fit {
    /// Alike for each shading sharing its function.
    alike: bool,
    /// The function.
    made: Object,
    /// Over [0 1], its shading's `Domain` written so too.
    unit: bool,
}

/// How what turning grey makes is written: streams deflated, which PDF 1.2 allows, and objects
/// packed in object streams, which PDF 1.5 allows (7.4.4, 7.5.7).
#[derive(Clone, Copy, Default)]
pub(super) struct Packing {
    /// Streams deflated where smaller.
    flate: bool,
    /// Objects but streams packed, deflated, in object streams.
    objects: bool,
}

impl Packing {
    /// How `run` writes.
    pub(super) fn of(run: &Rewrite<'_>) -> Self {
        let objects = run.optimizations.contains(&Optimization::ObjectStreams);
        Self {
            flate: since(run.version, 2),
            objects: objects && since(run.version, 5),
        }
    }
}

impl Fit {
    /// One that tells only that a shading turns grey: its colours, read, fail only under strict
    /// (7.10.3, 7.10.5).
    const fn judged() -> Self {
        Self {
            alike: false,
            made: Object::Null,
            unit: false,
        }
    }
}

impl<'save> Share<'save> {
    /// Adds `units` to the work left in `job`.
    fn grant(job: &Job<'_>, units: u64) {
        job.work.set(job.work.get().saturating_add(units));
        let checkpoint = &job.pace.checkpoint;
        checkpoint.set(checkpoint.get().saturating_add(units));
    }

    /// A render's most work, as [`granted`] gives one task, in `job`, counting bytes in `sizes`.
    pub(super) fn new(job: &Job<'_>, sizes: &'save Sizes) -> Self {
        Self {
            left: Cell::new(work_limit(job.objects.decoded_limit(), u64::MAX)),
            seen: RefCell::default(),
            sizes,
        }
    }

    /// [`content_bytes`] of `id` in `job`, as counted before where kept.
    fn size(&self, job: &Job<'_>, id: ObjectId) -> Result<u64, PdfError> {
        let key = (id.number, id.generation);
        if let Some(&bytes) = self.sizes.borrow().get(&key) {
            return Ok(bytes);
        }
        let bytes = content_bytes(job, id)?;
        let mut sizes = self.sizes.borrow_mut();
        if sizes.len() >= SIZES {
            // The smallest gives way to a larger one.
            let smallest = sizes
                .iter()
                .filter(|entry| *entry.1 < bytes)
                .min_by_key(|entry| *entry.1)
                .map(|entry| *entry.0);
            let Some(gone) = smallest else {
                return Ok(bytes);
            };
            let _old = sizes.remove(&gone);
        }
        let _new = sizes.insert(key, bytes);
        Ok(bytes)
    }

    /// What `task` gives for the entry `value` with the work entries share left, grown first by
    /// [`BYTE_WORK`] for each byte `value` draws on first; past it, [`ErrorCode::LimitExceeded`].
    pub(super) fn taken<T, F>(&self, job: &Job<'_>, value: &Object, task: F) -> Result<T, PdfError>
    where
        F: FnOnce() -> Result<T, PdfError>,
    {
        if job.sharing.get() {
            return task();
        }
        let (before, checkpoint) = (job.work.get(), &job.pace.checkpoint);
        let given = self.left.get();
        job.work.set(given);
        checkpoint.set(
            checkpoint
                .get()
                .saturating_add(given)
                .saturating_sub(before),
        );
        job.sharing.set(true);
        let found = self.widen(job, value).and_then(|()| task());
        job.sharing.set(false);
        let after = job.work.get();
        self.left.set(after);
        job.work.set(before);
        checkpoint.set(
            checkpoint
                .get()
                .saturating_add(before)
                .saturating_sub(after),
        );
        found
    }

    /// Adds to the work left in `job` [`BYTE_WORK`] for each byte of content of the objects
    /// `value` draws on first, and of it where given directly; one whose references end where those
    /// of one before did draws on nothing new.
    fn widen(&self, job: &Job<'_>, value: &Object) -> Result<(), PdfError> {
        let end = chain_end(job, value)?;
        if end.is_some_and(|id| self.seen.borrow().contains(&digest(&Object::Reference(id)))) {
            return Ok(());
        }
        let mut bytes = if end.is_none() && !matches!(*value, Object::Reference(_)) {
            data::size(value)
        } else {
            0
        };
        for id in drawn_on(job, value, end)? {
            let key = digest(&Object::Reference(id));
            let mut seen = self.seen.borrow_mut();
            if seen.contains(&key) {
                continue;
            }
            counted(job.objects, seen.len())?;
            let _new: bool = seen.insert(key);
            drop(seen);
            bytes = bytes.saturating_add(self.size(job, id)?);
        }
        Self::grant(job, bytes.saturating_mul(BYTE_WORK));
        Ok(())
    }
}

impl Written {
    /// None yet, beside `beside` bytes the save holds that give no way.
    pub(super) fn beside(beside: u64) -> Self {
        Self(RefCell::new(Made {
            beside,
            ..Made::default()
        }))
    }

    /// How many it holds.
    pub(super) fn count(&self) -> usize {
        self.0.borrow().written.len()
    }

    /// Lets go of the greys left in the object made before: written by now.
    pub(super) fn free(&self, run: &Rewrite<'_>) {
        let left = take(&mut self.0.borrow_mut().left);
        if left > 0 {
            run.bounds
                .set_holding(run.bounds.holding.get().saturating_sub(left));
        }
    }

    /// Puts in the shading `made`, grey, for its function a reference to the one written by `run`
    /// for those alike, numbered from `first` by place (7.3.10, 7.10.1).
    pub(super) fn function(&self, run: &Rewrite<'_>, first: u32, made: &mut Dictionary) {
        for pair in made.iter_mut().filter(|pair| pair.0 == b"Function") {
            if let Some(found) = self.refer(run, (first, false), &pair.1) {
                pair.1 = found;
            }
        }
    }

    /// The object at `place`, as written.
    pub(super) fn get(&self, place: u32) -> Option<Object> {
        let at = usize::try_from(place).ok()?;
        let held = self.0.borrow();
        let found = held.written.get(at)?;
        let mut rest: &[u8] = &found.0;
        unpacked(&mut rest, &mut found.1.iter())
    }

    /// Counts the grey shading `entries`, written by `run`, as held where it is until the next object
    /// is made: within the decoded limit beside what gives no way, and with those written once within
    /// the caches too, else [`ErrorCode::LimitExceeded`].
    pub(super) fn left(&self, run: &Rewrite<'_>, entries: &Dictionary) -> Result<(), PdfError> {
        let streams = entries
            .iter()
            .filter(|pair| pair.0 == b"Function")
            .fold(0_u64, |total, pair| total.saturating_add(streamed(&pair.1)));
        let cost = data::sized(entries).saturating_add(streams);
        let mut held = self.0.borrow_mut();
        held.left = held.left.saturating_add(cost);
        run.bounds
            .set_holding(run.bounds.holding.get().saturating_add(cost));
        let room = run.objects.decoded_limit().saturating_sub(held.beside);
        // Alone within the limit, with those written once within the caches too.
        if held.left > room || held.held.saturating_add(held.left) > room.saturating_add(CACHES) {
            return Err(PdfError::new(
                ErrorCode::LimitExceeded,
                run.objects.operation(),
            ));
        }
        Ok(())
    }

    /// The place of `given`, written by `run`, noted where new: a sampled function, or an array,
    /// dictionary or name; none for another or past the decoded limit, where it stays. Its
    /// references of generation [`ADDED`] past the source's are nulled, but where `vouched` for as
    /// only to those written. What it holds counts with all the save holds (7.3.10).
    fn place(&self, run: &Rewrite<'_>, given: &Object, vouched: bool) -> Option<u32> {
        let bytes = match *given {
            Object::Stream(_, Data::Bytes(ref bytes)) => Some(bytes),
            Object::Array(_) | Object::Dictionary(_) | Object::Name(_) => None,
            Object::Boolean(_)
            | Object::Integer(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => return None,
        };
        let cleaned;
        let made = if vouched {
            given
        } else {
            let mut found = given.clone();
            unmade(run, &mut found, run.past());
            cleaned = found;
            &cleaned
        };
        let digest = digest(made);
        let mut held = self.0.borrow_mut();
        if let Some(&found) = held.places.get(&digest) {
            return Some(found);
        }
        let place = u32::try_from(held.written.len()).ok()?;
        let most = run.objects.decoded_limit().saturating_sub(held.beside);
        let used = held.held.saturating_add(held.left);
        // Full: not packed only to be refused.
        if used.saturating_add(ENTRY) > most {
            return None;
        }
        // One coded already stays so.
        let written = if let Object::Stream(ref entries, _) = *made
            && let Some(found) = bytes
            && !entries.iter().any(|pair| pair.0 == b"Filter")
        {
            flated(since(run.version, 2), entries.clone(), found)
        } else {
            made.clone()
        };
        let (mut packed, mut data) = (Vec::new(), Vec::new());
        pack(&written, &mut packed, &mut data);
        let streamed = data.iter().fold(0_u64, |total, found| match *found {
            Data::Bytes(ref shared) => total.saturating_add(size(shared.len())),
            Data::Produced(_) | Data::Stored(_) => total,
        });
        // The list grows twice as long where full.
        let count = held.written.len();
        let more = if count == held.written.capacity() {
            count.max(1)
        } else {
            0
        };
        let cost = size(packed.len())
            .saturating_add(DATA.saturating_mul(size(data.len())))
            .saturating_add(streamed)
            .saturating_add(ENTRY)
            .saturating_add(SLOT.saturating_mul(size(more)));
        // Within the decoded limit beside what gives no way, so that jobs keep their caches' room.
        if used.saturating_add(cost) > most || held.written.try_reserve_exact(more).is_err() {
            return None;
        }
        held.written
            .push((packed.into_boxed_slice(), data.into_boxed_slice()));
        let _new: Option<u32> = held.places.insert(digest, place);
        held.held = held.held.saturating_add(cost);
        run.bounds
            .set_holding(run.bounds.holding.get().saturating_add(cost));
        Some(place)
    }

    /// A reference to `made`, written by `run` once for those alike, numbered from `first` by
    /// place, where `vouched` for its references as [`Self::place`] tells; none where it has no
    /// place.
    pub(super) fn refer(
        &self,
        run: &Rewrite<'_>,
        (first, vouched): (u32, bool),
        made: &Object,
    ) -> Option<Object> {
        let number = first.checked_add(self.place(run, made, vouched)?)?;
        Some(Object::Reference(ObjectId {
            generation: ADDED,
            number,
        }))
    }

    /// Puts in `object`, written by `run`, for each sampled function a shading in it takes, a
    /// reference to the one written for those alike, numbered from `first` by place.
    pub(super) fn share(&self, run: &Rewrite<'_>, first: u32, object: &mut Object) {
        match *object {
            Object::Array(ref mut items) => {
                for item in items {
                    self.share(run, first, item);
                }
            }
            Object::Dictionary(ref mut entries) | Object::Stream(ref mut entries, _) => {
                self.shared(run, first, entries);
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

    /// [`Written::share`] for the dictionary `entries`.
    pub(super) fn shared(&self, run: &Rewrite<'_>, first: u32, entries: &mut Dictionary) {
        for pair in entries {
            let sampled = pair.0 == b"Function" && matches!(pair.1, Object::Stream(..));
            let referred = sampled
                .then(|| self.refer(run, (first, false), &pair.1))
                .flatten();
            if let Some(found) = referred {
                pair.1 = found;
            } else {
                self.share(run, first, &mut pair.1);
            }
        }
    }
}

/// The shading `entries`, drawn with `resources` and `intent`, grey, written as `packing` tells, its
/// function where `shared` with others alike for each where one holds, and whether it is; none for
/// one in `DeviceGray` that no default space stands for, a mesh without a function, or one that
/// cannot be read, paints nothing or the renderer refuses, but in `DeviceGray` in the
/// `DefaultGray` that stands for it there, which grey resources no longer hold (8.6.5.6, 8.6.6.4,
/// 8.7.4.3, 8.7.4.5).
pub(super) fn shading(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Resources, Intent),
    entries: &Dictionary,
    written: (Packing, bool),
) -> Result<Option<(Dictionary, bool)>, PdfError> {
    let (packing, shared) = written;
    let made = shaded(
        job,
        (spaces, resources, intent),
        entries,
        (packing, shared, false),
    )?;
    if made.is_some() || matches!(*resources.object, Object::Null) {
        return Ok(made);
    }
    let owner = Object::Dictionary(entries.clone());
    // A mesh without one is turned grey as its vertices are.
    let function = kept(data::entry(job, &owner, b"Function"))?;
    if function.is_none_or(|found| matches!(*found.value(), Object::Null)) {
        return Ok(None);
    }
    let family = data::entry(job, &owner, b"ColorSpace")?;
    let found = standing(job, resources, entries, data::name(family.value()))?;
    Ok(found.map(|turned| (turned, false)))
}

/// Whether the renderer paints the shading `owner` drawn with `resources`: of a type it draws, in
/// a space that marks, with a function that fits it where it has one, as types 1 to 3 must, a mesh
/// its data laid out as it reads it (8.6.6.4, 8.7.4.5).
pub(super) fn paints(
    job: &Job<'_>,
    (spaces, resources): (&mut Spaces, &Resources),
    owner: &Object,
) -> Result<bool, PdfError> {
    let kind = match *data::entry(job, owner, b"ShadingType")?.value() {
        Object::Integer(found @ 1..=7) => found,
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => return Ok(false),
    };
    let family = data::entry(job, owner, b"ColorSpace")?;
    let scope = resources.scope(job)?;
    let space = colour::resolve(job, spaces, &scope, &family)?;
    if !space.marks() {
        return Ok(false);
    }
    let Some(function) = kept(data::entry(job, owner, b"Function"))? else {
        return Ok(false);
    };
    let plain = matches!(*function.value(), Object::Null);
    if kind > 3 {
        let values = if plain { space.components() } else { 1 };
        let laid = widths(job, owner, kind)?.is_some_and(|found| found.holds(values));
        if !laid || !matches!(*owner, Object::Stream(..)) {
            return Ok(false);
        }
    }
    if plain {
        return Ok(kind > 3);
    }
    let inputs = if kind == 1 { 2 } else { 1 };
    Ok(kept(Function::read(job, &function))?.is_some_and(|read| fits(&read, inputs, &space)))
}

/// Whether the shading `entries`, drawn with `resources` and `intent`, stays as it is.
pub(super) fn stays(
    job: &Job<'_>,
    drawn: (&mut Spaces, &Resources, Intent),
    entries: &Dictionary,
) -> Result<bool, PdfError> {
    Ok(shaded(job, drawn, entries, (Packing::default(), false, true))?.is_none())
}

/// [`shading`], but none for one that stays in colour; where `judged`, only whether it does.
fn shaded(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Resources, Intent),
    entries: &Dictionary,
    (packing, shared, judged): (Packing, bool, bool),
) -> Result<Option<(Dictionary, bool)>, PdfError> {
    let owner = Object::Dictionary(entries.clone());
    let family = data::entry(job, &owner, b"ColorSpace")?;
    let scope = resources.scope(job)?;
    if data::name(family.value()) == Some(b"DeviceGray".as_slice())
        && !defaulted(job, &scope, &GRAY)?
    {
        return Ok(None);
    }
    let kind = match *data::entry(job, &owner, b"ShadingType")?.value() {
        Object::Integer(found @ 1..=7) => found,
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => return Ok(None),
    };
    // One that cannot be read stays.
    let Some(function) = kept(data::entry(job, &owner, b"Function"))? else {
        return Ok(None);
    };
    if matches!(*function.value(), Object::Null) {
        return Ok(None);
    }
    let Some(space) = readable(colour::resolve(job, spaces, &scope, &family))? else {
        return Ok(None);
    };
    if !space.marks() {
        return Ok(None);
    }
    let behind = match background(job, (&space, intent), &owner)? {
        Behind::Absent => None,
        Behind::Grey(found) => Some(found),
        Behind::Refused => return Ok(None),
    };
    // Of one function, space, `Domain` and `Decode` with these resources, read once.
    let key = alike(entries, (kind, intent), (packing, shared, judged));
    let known = resources
        .fit
        .borrow()
        .as_ref()
        .filter(|pair| pair.0 == key)
        .map(|pair| pair.1.clone());
    let tried = if known.is_some() {
        known
    } else if kind == 1 {
        let ranges = kept(programmable(job, (&function, &family, &*scope)))?.flatten();
        readable(gridded(
            job,
            (&function, &space, intent),
            &owner,
            (ranges, packing, judged),
        ))?
        .flatten()
    } else {
        let ranges = kept(programmable(job, (&function, &family, &*scope)))?.flatten();
        let found = readable(single(
            job,
            (&function, &space, intent),
            &owner,
            (kind, packing, ranges, (shared, judged)),
        ))?
        .flatten();
        if let Some(ref made) = found {
            *resources.fit.borrow_mut() = Some((key, made.clone()));
        }
        found
    };
    let Some(fit) = tried else {
        return Ok(None);
    };
    let mut changed: Dictionary = entries
        .iter()
        .filter(|pair| {
            let dropped = fit.unit && pair.0 == b"Domain";
            !dropped
                && !matches!(
                    pair.0.as_slice(),
                    b"Background" | b"ColorSpace" | b"Function"
                )
        })
        .cloned()
        .collect();
    changed.push((b"ColorSpace".to_vec(), Object::Name(b"DeviceGray".to_vec())));
    changed.push((b"Function".to_vec(), fit.made));
    if let Some(found) = behind {
        changed.push((b"Background".to_vec(), found));
    }
    Ok(Some((changed, fit.alike)))
}

/// The digest of what the grey function of the shading `entries` of `kind` drawn with `intent`
/// depends on beside its resources, written as `packing` tells, alike where `shared`, only judged
/// where `judged`: its space, function, `Domain` and `Decode` (8.7.4.5).
fn alike(
    entries: &Dictionary,
    (kind, intent): (i64, Intent),
    (packing, shared, judged): (Packing, bool, bool),
) -> [u8; 32] {
    let (flate, objects) = (packing.flate, packing.objects);
    let mut text = format!(
        "{kind} {} {flate} {objects} {shared} {judged}",
        rank(intent)
    );
    for key in [b"ColorSpace".as_slice(), b"Decode", b"Domain", b"Function"] {
        text.push(' ');
        let found = entries.iter().find(|pair| pair.0 == key);
        found
            .map_or(Object::Null, |pair| pair.1.clone())
            .syntax(&mut text);
    }
    sha256(text.as_bytes())
}

/// An exponential function over `over` of exponent `power` from grey `tones`' first at its start
/// to their second at its end; none where the power is not defined at an end. It raises the input
/// itself, so outside [0 1] `C0` and `C1` are its values at 0 and 1 (7.10.3).
fn exponential(over: [Fixed; 2], tones: [u16; 2], power: Object) -> Option<Object> {
    if over == [Fixed::default(), Fixed::from_i64(1)] {
        return Some(powered(over, tones.map(real), power));
    }
    let exponent = Fixed::from_object(&power)?;
    let raised = |value: Fixed| {
        if exponent == Fixed::from_i64(1) {
            Some(value)
        } else {
            elementary::power(value, exponent)
        }
    };
    let [low, high] = [raised(over[0])?, raised(over[1])?];
    // As written for [0 1], so that the ends come out as short.
    let [start, end] = tones.map(|tone| Fixed::from_object(&real(tone)).unwrap_or_default());
    let way = end.minus(start).over(high.minus(low)).unwrap_or_default();
    let first = start.minus(low.times(way));
    let ends = [first, first.plus(way)];
    // More places until rounding moves the value at neither end by more than ROUNDING, so that the
    // slope holds.
    let mut places = precision(over);
    loop {
        let written = ends.map(|value| number(value, places));
        let mut moved = ends;
        for (slot, made) in moved.iter_mut().zip(&written) {
            *slot =
                Fixed::from_object(made).map_or_else(Fixed::default, |found| found.minus(*slot));
        }
        let [nought, one] = moved;
        let held = [low, high].iter().all(|&at| {
            let off = nought.plus(at.times(one.minus(nought)));
            off.bits().saturating_abs() <= ROUNDING
        });
        if held || places >= PLACES {
            return Some(powered(over, written, power));
        }
        places = places.saturating_add(1);
    }
}

/// The stream `entries` and `bytes` as written: deflated where smaller and `flate`, which PDF 1.2
/// allows (7.4.4).
fn flated(flate: bool, mut entries: Dictionary, bytes: &Arc<[u8]>) -> Object {
    if flate && let Some(found) = deflated(bytes) {
        entries.push((b"Filter".to_vec(), Object::Name(b"FlateDecode".to_vec())));
        return Object::Stream(entries, Data::Bytes(Arc::from(found)));
    }
    Object::Stream(entries, Data::Bytes(Arc::clone(bytes)))
}

/// The input at `step` of `pieces` over `domain`.
fn at([low, high]: [Fixed; 2], step: u64, pieces: u64) -> Fixed {
    let span = i128::from(high.bits()).saturating_sub(i128::from(low.bits()));
    let part = quotient(span.saturating_mul(i128::from(step)), i128::from(pieces)).unwrap_or(0);
    Fixed::from_bits(saturated(i128::from(low.bits()).saturating_add(part)))
}

/// The words of the calculator program `source` inside its outermost braces, as the renderer reads
/// them, apart: no comments; none where it begins otherwise (7.10.5).
fn braced(source: &[u8]) -> Option<Vec<u8>> {
    let (first, mut rest) = token(source)?;
    if first != b"{" {
        return None;
    }
    let mut words = Vec::new();
    while let Some((word, after)) = token(rest) {
        words.push(word);
        rest = after;
    }
    // The last closes the first.
    let _closing: Option<&[u8]> = words.pop();
    Some(words.join(&b' '))
}

/// The fewest samples, 2^k + 1 over `given`, that meet `greys` at the ramp's points, else the
/// ramp's in 8 bits where they meet their own read back there, else, for an axial or radial
/// shading, over [0 1], its `Domain` too, with whether so, else where nothing else meets them; none
/// unless smaller written than `most`, the smallest other that does (7.10.2, 8.7.4.5.3).
fn fewest(
    job: &Job<'_>,
    (given, greys): ([Fixed; 2], &[u16]),
    (most, gradient): (Option<u64>, bool),
    packing: Packing,
) -> Result<Option<(Object, bool)>, PdfError> {
    let [low, high] = given;
    let mut rising = greys.to_vec();
    if high < low {
        rising.reverse();
    }
    // Written in full, so that its samples lie at the ramp's points.
    let span = Object::Array(ordered(low, high).map(|end| number(end, PLACES)).to_vec());
    let ramped = eights(span.clone(), &rising);
    let bound = written(&ramped, packing).min(most.unwrap_or(u64::MAX));
    for power in 0..=RAMP_LAST.ilog2() {
        let pieces = 1_i64 << power;
        let tones = (0..=pieces).map(|index| between(&rising, index, pieces));
        let count = vec![Object::Integer(pieces.saturating_add(1))];
        let made = sampled(span.clone(), count, tones);
        if written(&made, packing) >= bound {
            break;
        }
        if kept(holds(job, &made, points(given, greys)))? == Some(true) {
            return Ok(Some((made, false)));
        }
    }
    if most.is_some_and(|other| written(&ramped, packing) >= other) {
        return Ok(None);
    }
    // Each 8-bit sample in 16 bits: a domain too narrow mixes neighbours read back.
    let own: Vec<u16> = greys
        .iter()
        .map(|&tone| u16::from(byte(tone)).saturating_mul(0x101))
        .collect();
    if kept(holds(job, &ramped, points(given, &own)))? == Some(true) {
        return Ok(Some((ramped, false)));
    }
    // With the shading's `Domain` [0 1] too, each sample lies at its ramp point (8.7.4.5.3,
    // 8.7.4.5.4).
    if gradient {
        let unit = Object::Array(vec![Object::Integer(0), Object::Integer(1)]);
        return Ok(Some((eights(unit, greys), true)));
    }
    Ok(most.is_none().then_some((ramped, false)))
}

/// A grey function over `given` meeting `greys`, the greys at the renderer's ramp points over it:
/// of an exponential end to end, straight pieces and the fewest samples, as [`fewest`] tells, the
/// smallest written as `packing` tells that does (7.10.2 to 7.10.4, 8.7.4.5.3).
pub(super) fn fitted(
    job: &Job<'_>,
    (given, greys): ([Fixed; 2], &[u16]),
    packing: Packing,
) -> Result<Object, PdfError> {
    let [low, high] = given;
    let ends = if high < low {
        [greys.last(), greys.first()]
    } else {
        [greys.first(), greys.last()]
    }
    .map(|found| found.copied().unwrap_or_default());
    let line = exponential(ordered(low, high), ends, Object::Integer(1));
    let mut tried: Vec<(u64, Object)> = line
        .into_iter()
        .chain(lined(given, greys))
        .map(|made| (written(&made, packing), made))
        .collect();
    tried.sort_by_key(|pair| pair.0);
    let mut chosen = None;
    for (bytes, made) in tried {
        // One the room or work left cannot check is not taken.
        if kept(holds(job, &made, points(given, greys)))? == Some(true) {
            chosen = Some((bytes, made));
            break;
        }
    }
    let most = chosen.as_ref().map(|pair| pair.0);
    if let Some((made, _)) = fewest(job, (given, greys), (most, false), packing)? {
        return Ok(made);
    }
    Ok(chosen.map_or(Object::Null, |pair| pair.1))
}

/// A sampled function over `domain` giving `tones` in 8 bits, a ramp's (7.10.2).
fn eights(domain: Object, tones: &[u16]) -> Object {
    let entries = vec![
        (b"FunctionType".to_vec(), Object::Integer(0)),
        (b"Domain".to_vec(), domain),
        (
            b"Range".to_vec(),
            Object::Array(vec![Object::Integer(0), Object::Integer(1)]),
        ),
        (
            b"Size".to_vec(),
            Object::Array(vec![Object::Integer(RAMP_LAST.saturating_add(1))]),
        ),
        (b"BitsPerSample".to_vec(), Object::Integer(8)),
    ];
    let bytes: Vec<u8> = tones.iter().map(|&tone| byte(tone)).collect();
    Object::Stream(entries, Data::Bytes(Arc::from(bytes)))
}

/// What `task` gives, the work it takes in `job` beside the job's, up to the most a render gets, as
/// a render reading a whole ramp may take it; within work entries share, from that (8.7.4.5.3).
pub(super) fn granted<T, F>(job: &Job<'_>, task: F) -> Result<T, PdfError>
where
    F: FnOnce() -> Result<T, PdfError>,
{
    if job.sharing.get() {
        return task();
    }
    let grant = work_limit(job.objects.decoded_limit(), u64::MAX);
    let (before, checkpoint) = (job.work.get(), &job.pace.checkpoint);
    job.work.set(before.saturating_add(grant));
    checkpoint.set(checkpoint.get().saturating_add(grant));
    let found = task();
    // Past the grant, the job's; all it took counts toward progress.
    let left = job.work.get();
    job.work.set(left.min(before));
    checkpoint.set(checkpoint.get().saturating_sub(left.saturating_sub(before)));
    found
}

/// The grey of `function` in `space` with `intent` for the type 1 shading `owner`: the smaller exact
/// one, [`programmed`] or [`lattice`], else as [`refined`] samples it (7.10.2, 8.7.4.5.2).
fn gridded(
    job: &Job<'_>,
    (function, space, intent): (&Resolved, &Space, Intent),
    owner: &Object,
    (ranges, packing, judged): (Ranges, Packing, bool),
) -> Result<Option<Fit>, PdfError> {
    // One that cannot be read stays.
    let parsed = kept(Function::read(job, function))?;
    let Some(read) = parsed.filter(|each| fits(each, 2, space)) else {
        return Ok(None);
    };
    if judged && !job.objects.strict() {
        return Ok(Some(Fit::judged()));
    }
    let drawn = (&*read, space, intent);
    let program = match ranges {
        Some(found) => kept(programmed(job, (function, &found)))?.flatten(),
        None => None,
    };
    let exact = [program, readable(lattice(job, function, drawn))?.flatten()]
        .into_iter()
        .flatten()
        .min_by_key(|made| written(made, packing));
    if let Some(made) = exact {
        return Ok(Some(Fit {
            alike: true,
            made,
            unit: false,
        }));
    }
    let (none, one) = (Fixed::default(), Fixed::from_i64(1));
    let [left, right, bottom, top] =
        data::numbers(job, owner, b"Domain")?.unwrap_or([none, one, none, one]);
    // Sampled low to high: a function's domain may not run backwards (7.10.1).
    let domain = [ordered(left, right), ordered(bottom, top)];
    let (pieces, tones) = refined(job, drawn, domain)?;
    let ends = domain
        .iter()
        .flat_map(|&pair| pair.map(|end| number(end, precision(pair))))
        .collect();
    let sides = pieces
        .map(|side| Object::Integer(i64::from(side).saturating_add(1)))
        .to_vec();
    Ok(Some(Fit {
        alike: false,
        made: sampled(Object::Array(ends), sides, tones),
        unit: false,
    }))
}

/// `pieces` with side `axis` twice as many.
fn doubled(pieces: [u32; 2], axis: usize) -> [u32; 2] {
    let mut more = pieces;
    if let Some(side) = more.get_mut(axis) {
        *side = side.saturating_mul(2);
    }
    more
}

/// The greys of `drawn`, its space and intent, at the samples of `source`, a sampled function of
/// two inputs mixing them linearly over its own `Domain`, as samples over it, where mixed they meet
/// its greys halfway between along each side, as [`missed`] finds; none for another function or
/// where that is not found (7.10.2).
fn lattice(
    job: &Job<'_>,
    source: &Resolved,
    drawn: (&Function, &Space, Intent),
) -> Result<Option<Object>, PdfError> {
    let owner = source.value();
    if !typed(job, owner, 0)? {
        return Ok(None);
    }
    let linear = matches!(
        *data::entry(job, owner, b"Order")?.value(),
        Object::Integer(1) | Object::Null
    );
    let encoded = !matches!(*data::entry(job, owner, b"Encode")?.value(), Object::Null);
    if !linear || encoded || !matches!(*owner, Object::Stream(..)) {
        return Ok(None);
    }
    let Some([left, right, bottom, top]) = data::numbers(job, owner, b"Domain")? else {
        return Ok(None);
    };
    let &[columns, rows] = function::numbers(job, owner, b"Size")?.as_slice() else {
        return Ok(None);
    };
    let sides = [columns, rows].map(|side| {
        u32::try_from(side.floor().saturating_sub(1))
            .ok()
            .filter(|&found| found > 0)
    });
    let [Some(across), Some(down)] = sides else {
        return Ok(None);
    };
    let (domain, pieces) = ([[left, right], [bottom, top]], [across, down]);
    let Some((found, each)) = tones(job, drawn, domain, (pieces, 0, 0), [None, None])? else {
        return Ok(None);
    };
    let (misses, _) = missed(job, drawn, domain, (pieces, &found, each), &mut None)?;
    if !misses
        .iter()
        .all(|side| side.as_ref().is_some_and(|miss| miss.0 == 0))
    {
        return Ok(None);
    }
    let counts = pieces
        .map(|side| Object::Integer(i64::from(side).saturating_add(1)))
        .to_vec();
    let given = data::entry(job, owner, b"Domain")?.value().clone();
    Ok(Some(sampled(given, counts, found)))
}

/// Exponential pieces of exponent 1 between `greys`, the greys at the renderer's ramp points over
/// `given`, stitched, each as long as [`lines`] allows; none for one piece, more than [`LINES`] or
/// a domain too narrow for its points to differ (7.10.3, 7.10.4).
fn lined(given: [Fixed; 2], greys: &[u16]) -> Option<Object> {
    let [low, high] = given;
    let whole = ordered(low, high);
    let [first, last] = whole.map(|end| i128::from(end.bits()));
    if last.saturating_sub(first) < i128::from(RAMP_LAST) {
        return None;
    }
    let mut rising = greys.to_vec();
    if high < low {
        rising.reverse();
    }
    let knots: Vec<(u64, i64)> = (0_u64..)
        .zip(&rising)
        .map(|(place, &tone)| (place, i64::from(tone)))
        .collect();
    let ends = lines(&knots, 0, knots.len().saturating_sub(1));
    if ends.len() > LINES.saturating_add(1) {
        return None;
    }
    let unit = [Fixed::default(), Fixed::from_i64(1)];
    let (mut functions, mut bounds, mut encode) = (Vec::new(), Vec::new(), Vec::new());
    for pair in ends.windows(2) {
        let &[from, to] = pair else {
            continue;
        };
        if !functions.is_empty() {
            let at = ramp_input(whole, i64::try_from(from).unwrap_or_default());
            bounds.push(number(at, PLACES));
        }
        let tones = [from, to].map(|index| real(rising.get(index).copied().unwrap_or_default()));
        functions.push(powered(unit, tones, Object::Integer(1)));
        encode.extend([Object::Integer(0), Object::Integer(1)]);
    }
    (functions.len() > 1).then(|| {
        Object::Dictionary(vec![
            (b"FunctionType".to_vec(), Object::Integer(3)),
            (
                b"Domain".to_vec(),
                Object::Array(whole.map(|end| number(end, PLACES)).to_vec()),
            ),
            (b"Functions".to_vec(), Object::Array(functions)),
            (b"Bounds".to_vec(), Object::Array(bounds)),
            (b"Encode".to_vec(), Object::Array(encode)),
        ])
    })
}

/// The ends, among `knots`, of straight pieces from `start` to `end` within [`TOLERANCE`] of the
/// knots they pass, each as long as it may be: the slopes those allow, as fractions, narrowed.
fn lines(knots: &[(u64, i64)], start: usize, end: usize) -> Vec<usize> {
    let mut ends = vec![start];
    let mut from = start;
    while let Some(&(origin, base)) = knots.get(from)
        && from < end
    {
        let mut to = from.saturating_add(1);
        let (mut low, mut high): (Option<[i128; 2]>, Option<[i128; 2]>) = (None, None);
        // Twice the rise, less or more the tolerance and a half, for rounding.
        let slack = i128::from(TOLERANCE).saturating_mul(2).saturating_add(1);
        while to < end {
            if let Some(&(place, found)) = knots.get(to) {
                let run = i128::from(place.saturating_sub(origin)).saturating_mul(2);
                let rise = i128::from(found.saturating_sub(base)).saturating_mul(2);
                let [least, most] = [rise.saturating_sub(slack), rise.saturating_add(slack)];
                low = Some(match low {
                    Some([over, under])
                        if over.saturating_mul(run) >= least.saturating_mul(under) =>
                    {
                        [over, under]
                    }
                    Some(_) | None => [least, run],
                });
                high = Some(match high {
                    Some([over, under])
                        if over.saturating_mul(run) <= most.saturating_mul(under) =>
                    {
                        [over, under]
                    }
                    Some(_) | None => [most, run],
                });
            }
            let Some(&(place, found)) = knots.get(to.saturating_add(1)) else {
                break;
            };
            let run = i128::from(place.saturating_sub(origin));
            let rise = i128::from(found.saturating_sub(base));
            let above = low
                .is_none_or(|[over, under]| rise.saturating_mul(under) >= over.saturating_mul(run));
            let below = high
                .is_none_or(|[over, under]| rise.saturating_mul(under) < over.saturating_mul(run));
            if !(above && below) {
                break;
            }
            to = to.saturating_add(1);
        }
        ends.push(to);
        from = to;
    }
    ends
}

/// Along each side of the grid `coarse` of `pieces` along each over `domain` of the greys of
/// `drawn`, a function of two inputs, its space and intent, how far mixing it there misses the grid
/// twice as fine along that side, as [`excess`] tells, and that grid, none where [`tones`] allows
/// none; and the most work a grey took, at least `each`. The greys of `spare`, the grid twice as
/// fine along the other side that the step before made along a side and left, are copied too; held,
/// it gives way where a grid does not fit beside it, so that none fits less than without it (7.10.2).
fn missed(
    job: &Job<'_>,
    drawn: (&Function, &Space, Intent),
    domain: [[Fixed; 2]; 2],
    (pieces, coarse, each): ([u32; 2], &[u16], u64),
    spare: &mut Spare,
) -> Result<(Sides, u64), PdfError> {
    let mut most = each;
    let mut found = [None, None];
    for (axis, slot) in found.iter_mut().enumerate() {
        let more = doubled(pieces, axis);
        let mut made = None;
        for kept in [true, false] {
            // Refused for room beside the spare: freed, and tried again without it.
            if !kept && (!within(job, more, most) || spare.take().is_none()) {
                break;
            }
            let left = spare
                .as_ref()
                .map(|&(ref grid, side)| (grid.as_slice(), side));
            let held = size(coarse.len())
                .saturating_add(left.map_or(0, |other| size(other.0.len())))
                .saturating_mul(2);
            let known = [Some((coarse, axis)), left.filter(|other| other.1 != axis)];
            made = tones(job, drawn, domain, (more, most, held), known)?;
            if made.is_some() {
                break;
            }
        }
        if let Some((fine, took)) = made {
            most = took;
            *slot = Some((excess(coarse, &fine, pieces, axis), fine));
        }
    }
    Ok((found, most))
}

/// How far `coarse`, a grid of `pieces` along each side, mixed between its samples along side
/// `axis`, misses the samples of `fine`, twice as fine along it, past [`TOLERANCE`], summed (7.10.2).
fn excess(coarse: &[u16], fine: &[u16], pieces: [u32; 2], axis: usize) -> u64 {
    let columns = pieces.first().map_or(usize::MAX, |&side| {
        usize::try_from(side)
            .unwrap_or(usize::MAX)
            .saturating_add(1)
    });
    let get = |column: usize, row: usize| {
        i64::from(
            coarse
                .get(row.saturating_mul(columns).saturating_add(column))
                .copied()
                .unwrap_or_default(),
        )
    };
    let across = axis == 0;
    let width = if across {
        columns.saturating_mul(2).saturating_sub(1)
    } else {
        columns
    };
    fine.iter().enumerate().fold(0_u64, |sum, (at, &tone)| {
        let row = at.checked_div(width).unwrap_or_default();
        let column = at.checked_rem(width).unwrap_or_default();
        let [first, second] = if across {
            [get(column >> 1_u32, row), get(column.div_ceil(2), row)]
        } else {
            [get(column, row >> 1_u32), get(column, row.div_ceil(2))]
        };
        let mixed = first.saturating_add(second).saturating_add(1) >> 1_u32;
        let off = i64::from(tone).saturating_sub(mixed).abs();
        sum.saturating_add(u64::try_from(off.saturating_sub(TOLERANCE)).unwrap_or(0))
    })
}

/// `value` as a number, to `places` after the point.
pub(super) fn number(value: Fixed, places: u32) -> Object {
    let scale = 10_i128.saturating_pow(places);
    let units = rounded(value, places);
    let whole = units.checked_div(scale).unwrap_or(0);
    let part = units.checked_rem(scale).unwrap_or(0);
    if part == 0 {
        return Object::Integer(i64::try_from(whole).unwrap_or_default());
    }
    let sign = if units < 0 { "-" } else { "" };
    let width = usize::try_from(places).unwrap_or_default();
    let text = format!(
        "{sign}{}.{:0width$}",
        whole.unsigned_abs(),
        part.unsigned_abs()
    );
    Object::Real(text.trim_end_matches('0').parse().unwrap_or_default())
}

/// `value` in steps of the last of `places` after the point, rounded.
fn rounded(value: Fixed, places: u32) -> i128 {
    let bits = i128::from(value.bits());
    quotient(
        bits.saturating_mul(10_i128.saturating_pow(places)),
        1_i128 << 32_u32,
    )
    .unwrap_or(0)
}

/// `one` and `other`, the lower first.
fn ordered(one: Fixed, other: Fixed) -> [Fixed; 2] {
    [one.min(other), one.max(other)]
}

/// The renderer's ramp points over `given` with `greys`, the grey at each, every sixteenth first so
/// that a miss shows soon (8.7.4.5.3).
fn points(given: [Fixed; 2], greys: &[u16]) -> impl Iterator<Item = (Fixed, i64)> + '_ {
    let rest = (0..=RAMP_LAST).filter(|step| step & 15 != 0);
    (0..=RAMP_LAST).step_by(16).chain(rest).map(move |step| {
        let at = usize::try_from(step)
            .ok()
            .and_then(|index| greys.get(index));
        (
            ramp_input(given, step),
            i64::from(at.copied().unwrap_or_default()),
        )
    })
}

/// The exponential function over `over` of exponent `power` from `ends`' first to their second,
/// `C0` and `C1` (7.10.3).
fn powered(over: [Fixed; 2], ends: [Object; 2], power: Object) -> Object {
    let places = precision(over);
    let [first, last] = ends;
    Object::Dictionary(vec![
        (b"FunctionType".to_vec(), Object::Integer(2)),
        (
            b"Domain".to_vec(),
            Object::Array(over.map(|end| number(end, places)).to_vec()),
        ),
        (b"C0".to_vec(), Object::Array(vec![first])),
        (b"C1".to_vec(), Object::Array(vec![last])),
        (b"N".to_vec(), power),
    ])
}

/// The places after the point numbers over `domain` are written to: millionths, or more, to
/// [`PLACES`], so that its span takes [`STEPS`] steps of the last (7.3.3).
fn precision([low, high]: [Fixed; 2]) -> u32 {
    let span = i128::from(high.bits())
        .saturating_sub(i128::from(low.bits()))
        .saturating_abs();
    let mut places = MILLIONTHS;
    // Steps of the last place: the span, in 32 fraction bits, times its scale.
    while places < PLACES
        && span.saturating_mul(10_i128.saturating_pow(places))
            < STEPS.saturating_mul(1_i128 << 32_u32)
    {
        places = places.saturating_add(1);
    }
    places
}

/// The `Range` of each output of the calculator function `function` in `family`, `DeviceRGB` or
/// `DeviceCMYK` that none of `scope`'s default spaces stands for, whose grey may be a program: its
/// `Domain` numbers, and failing, it gives the low ends of its `Range` and the program 0, alike in
/// `DeviceRGB` where none is above 0; none for another (7.10.5, 8.6.4.3, 8.6.4.4).
fn programmable(
    job: &Job<'_>,
    (function, family, scope): (&Resolved, &Resolved, &Scope),
) -> Result<Ranges, PdfError> {
    let owner = function.value();
    if !typed(job, owner, 4)? {
        return Ok(None);
    }
    let (count, default): (usize, &[u8]) = match data::name(family.value()) {
        Some(b"DeviceRGB") => (3, b"DefaultRGB"),
        Some(b"DeviceCMYK") => (4, b"DefaultCMYK"),
        Some(_) | None => return Ok(None),
    };
    if numbered(job, owner, b"Domain")?.is_none() || defaulted(job, scope, &[default])? {
        return Ok(None);
    }
    let range = function::numbers(job, owner, b"Range")?;
    let (pairs, &[]) = range.as_chunks::<2>() else {
        return Ok(None);
    };
    let lit = count == 3 && pairs.iter().any(|&[low, _]| low > Fixed::default());
    if pairs.len() != count || lit {
        return Ok(None);
    }
    Ok(Some(pairs.to_vec()))
}

/// The grey of the calculator function `function` whose outputs' `Range`s are `ranges`, as
/// [`programmable`] tells, as a program: its own, no deeper, then its outputs clipped and greyed as
/// the renderer does (8.6.4.3, 8.6.4.4, 10.4.2.2); none where it cannot be read so (7.10.5).
fn programmed(
    job: &Job<'_>,
    (function, ranges): (&Resolved, &[[Fixed; 2]]),
) -> Result<Option<Object>, PdfError> {
    let Some(domain) = numbered(job, function.value(), b"Domain")? else {
        return Ok(None);
    };
    let (source, ended) = data::start(job, function, u64::MAX)?;
    let Some(inner) = ended.then(|| braced(&source)).flatten() else {
        return Ok(None);
    };
    let (none, one) = (Fixed::default(), Fixed::from_i64(1));
    // Within [0 1] too, as the renderer clamps each component.
    let clipped = |ends: [Fixed; 2]| {
        let [least, most] = ends.map(|end| {
            let mut text = String::new();
            number(end.clamp(none, one), MILLIONTHS).syntax(&mut text);
            text
        });
        format!(" dup {least} lt{{pop {least}}}if dup {most} gt{{pop {most}}}if")
    };
    let unit = clipped([none, one]);
    let weighed = match *ranges {
        [red, green, blue] => {
            let lit = |[_, high]: [Fixed; 2]| clipped([none, high]);
            format!(
                "{} 0.11 mul exch{} 0.59 mul add exch{} 0.3 mul add",
                lit(blue),
                lit(green),
                lit(red)
            )
        }
        [cyan, magenta, yellow, black] => format!(
            "{} 4 1 roll{} 3 index add 1 exch sub{unit} 0.11 mul exch{} 3 index add 1 exch \
             sub{unit} 0.59 mul add exch{} 2 index add 1 exch sub{unit} 0.3 mul add exch pop",
            clipped(black),
            clipped(yellow),
            clipped(magenta),
            clipped(cyan)
        ),
        _ => return Ok(None),
    };
    let mut program = b"{".to_vec();
    program.extend_from_slice(&inner);
    program.push(b' ');
    program.extend_from_slice(weighed.as_bytes());
    program.push(b'}');
    let entries = vec![
        (b"FunctionType".to_vec(), Object::Integer(4)),
        (b"Domain".to_vec(), Object::Array(domain)),
        (
            b"Range".to_vec(),
            Object::Array(vec![Object::Integer(0), Object::Integer(1)]),
        ),
    ];
    let candidate = Object::Stream(entries, Data::Bytes(Arc::from(program)));
    // As the renderer reads it.
    let parsed = Function::read(job, &data::made(job, candidate.clone(), None)?)?;
    Ok((parsed.outputs() == 1).then_some(candidate))
}

/// The grey of `drawn`, a function, its space and intent, at each of the renderer's ramp points
/// from one of `ends` to the other (8.7.4.5.3).
fn ramp(
    job: &Job<'_>,
    drawn: (&Function, &Space, Intent),
    ends: [Fixed; 2],
) -> Result<Vec<u16>, PdfError> {
    (0..=RAMP_LAST)
        .map(|step| tone(job, drawn, &[ramp_input(ends, step)]))
        .collect()
}

/// The pieces along each side of a grid over `domain` of the greys of `drawn`, a function of two
/// inputs, its space and intent, and those greys row by row: from 1, doubled, one side at a time,
/// along the side where mixing them misses the grid twice as fine along it most for each of its
/// samples, past [`TOLERANCE`], as far as [`tones`] allows (7.10.2).
fn refined(
    job: &Job<'_>,
    drawn: (&Function, &Space, Intent),
    domain: [[Fixed; 2]; 2],
) -> Result<Tones, PdfError> {
    let mut pieces = [1_u32; 2];
    let (mut coarse, mut each) =
        tones(job, drawn, domain, (pieces, 0, 0), [None, None])?.ok_or_else(|| job.limit())?;
    // The grid twice as fine along the side not doubled, and the side doubled.
    let mut spare: Spare = None;
    loop {
        let (sides, most) = missed(job, drawn, domain, (pieces, &coarse, each), &mut spare)?;
        each = most;
        // Each side's miss for each sample, as a fraction: its sum over its samples.
        let shares = sides.each_ref().map(|side| {
            side.as_ref()
                .filter(|found| found.0 > 0)
                .map(|found| (u128::from(found.0), u128::from(size(found.1.len()))))
        });
        let down = match shares {
            [None, None] => return Ok((pieces, coarse)),
            [Some(_), None] => false,
            [None, Some(_)] => true,
            [Some((one, many)), Some((other, more))] => {
                other.saturating_mul(many) > one.saturating_mul(more)
            }
        };
        let axis = usize::from(down);
        let [across, along] = sides;
        let (chosen, other) = if down {
            (along, across)
        } else {
            (across, along)
        };
        let Some((_, fine)) = chosen else {
            return Ok((pieces, coarse));
        };
        spare = other.map(|(_, grid)| (grid, axis));
        (pieces, coarse) = (doubled(pieces, axis), fine);
    }
}

/// A sampled function over `domain` of `size` samples a side giving `tones` in 16 bits (7.10.2).
fn sampled(domain: Object, size: Vec<Object>, tones: impl IntoIterator<Item = u16>) -> Object {
    let mut samples = Vec::new();
    for tone in tones {
        highest_first(&mut samples, u64::from(tone), 2);
    }
    let entries = vec![
        (b"FunctionType".to_vec(), Object::Integer(0)),
        (b"Domain".to_vec(), domain),
        (
            b"Range".to_vec(),
            Object::Array(vec![Object::Integer(0), Object::Integer(1)]),
        ),
        (b"Size".to_vec(), Object::Array(size)),
        (b"BitsPerSample".to_vec(), Object::Integer(16)),
    ];
    Object::Stream(entries, Data::Bytes(Arc::from(samples)))
}

/// The grey of `function` in `space` with `intent` for the shading `owner` of type `kind` above 1: a
/// program, else the smallest written holding at the ramp's points, alike where `shared` (8.7.4.5).
fn single(
    job: &Job<'_>,
    (function, space, intent): (&Resolved, &Space, Intent),
    owner: &Object,
    (kind, packing, ranges, (shared, judged)): (i64, Packing, Ranges, (bool, bool)),
) -> Result<Option<Fit>, PdfError> {
    // Axial and radial shadings take `Domain`; meshes, the pair of `Decode` after the points'.
    let given = if kind < 4 {
        let unit = [Fixed::default(), Fixed::from_i64(1)];
        data::numbers(job, owner, b"Domain")?.unwrap_or(unit)
    } else {
        let pairs = mesh_decode(job, owner, 3)?;
        *pairs.get(2).ok_or_else(|| job.objects.malformed())?
    };
    // One that cannot be read stays.
    let parsed = kept(Function::read(job, function))?;
    let Some(read) = parsed.filter(|each| fits(each, 1, space)) else {
        return Ok(None);
    };
    if judged && !job.objects.strict() {
        return Ok(Some(Fit::judged()));
    }
    let program = match ranges {
        Some(found) => kept(programmed(job, (function, &found)))?.flatten(),
        None => None,
    };
    // Exact wherever drawn, as for a function of two inputs: no ramp read.
    if let Some(made) = program {
        return Ok(Some(Fit {
            alike: true,
            made,
            unit: false,
        }));
    }
    let drawn = (&*read, space, intent);
    let greys = granted(job, || ramp(job, drawn, given))?;
    let source = function.value();
    // A function clips its input to its own domain: past it, alike (7.10.1).
    let own = if data::items(source).is_none() {
        readable(data::numbers(job, source, b"Domain"))?.flatten()
    } else {
        None
    };
    let [low, high] = given;
    let whole = ordered(low, high);
    let ends = if high < low {
        [greys.last(), greys.first()]
    } else {
        [greys.first(), greys.last()]
    }
    .map(|found| found.copied().unwrap_or_default());
    let power = readable(exponent(job, source))?.flatten();
    // Each with whether alike for each shading sharing the function.
    let mut tried = Vec::new();
    if let Some(over) = own.filter(|found| *found != whole)
        && let Some(found) = power.clone()
    {
        let tones = [tone(job, drawn, &[over[0]])?, tone(job, drawn, &[over[1]])?];
        tried.extend(exponential(over, tones, found).map(|made| (made, true)));
    }
    let line = exponential(whole, ends, power.unwrap_or(Object::Integer(1)));
    tried.extend(line.map(|made| (made, own == Some(whole))));
    tried.extend(lined(given, &greys).map(|made| (made, own == Some(whole))));
    let sources = [
        readable(pieced(job, (function, space, intent)))?.flatten(),
        readable(grid(job, function, (space, intent)))?.flatten(),
    ];
    tried.extend(sources.into_iter().flatten().map(|made| (made, true)));
    let mut order: Vec<(u64, usize)> = tried
        .iter()
        .enumerate()
        .map(|(index, found)| (written(&found.0, packing), index))
        .collect();
    order.sort_unstable();
    // The smallest that holds and, where shared, the smallest alike that does.
    let (mut best, mut alike) = (None, None);
    for &(bytes, index) in &order {
        if best.is_some() && (alike.is_some() || !shared) {
            break;
        }
        let Some(&(ref made, same)) = tried.get(index) else {
            continue;
        };
        if best.is_some() && !same {
            continue;
        }
        // One the room or work left cannot check is not taken.
        if kept(holds(job, made, points(given, &greys)))? == Some(true) {
            best = best.or(Some((bytes, index)));
            if same {
                alike = alike.or(Some((bytes, index)));
            }
        }
    }
    let chosen = if shared { alike.or(best) } else { best };
    // Over its own domain, samples are alike too.
    let sampled = own == Some(whole);
    let most = match chosen {
        Some(_) if shared && alike.is_some() && !sampled => Some(0),
        found => found.map(|pair| pair.0),
    };
    if let Some((made, unit)) = fewest(job, (given, &greys), (most, kind < 4), packing)? {
        return Ok(Some(Fit {
            alike: sampled && !unit,
            made,
            unit,
        }));
    }
    let found = chosen.and_then(|(_, index)| tried.into_iter().nth(index));
    Ok(found.map(|(made, same)| Fit {
        alike: same,
        made,
        unit: false,
    }))
}

/// The exponent of the exponential function `owner`; none for another (7.10.3).
fn exponent(job: &Job<'_>, owner: &Object) -> Result<Option<Object>, PdfError> {
    if !matches!(*owner, Object::Dictionary(_)) || !typed(job, owner, 2)? {
        return Ok(None);
    }
    let found = data::entry(job, owner, b"N")?;
    Ok((!matches!(*found.value(), Object::Null)).then(|| found.value().clone()))
}

/// Whether the `FunctionType` of `owner`, resolved, is `kind` (7.3.10, 7.10.1).
fn typed(job: &Job<'_>, owner: &Object, kind: i64) -> Result<bool, PdfError> {
    let found = data::entry(job, owner, b"FunctionType")?;
    Ok(matches!(*found.value(), Object::Integer(given) if given == kind))
}

/// The items of the array `key` of `owner`, each resolved; none where it is no array of
/// numbers (7.3.10).
fn numbered(job: &Job<'_>, owner: &Object, key: &[u8]) -> Result<Option<Vec<Object>>, PdfError> {
    let found = data::entry(job, owner, key)?;
    let Some(items) = data::items(found.value()) else {
        return Ok(None);
    };
    let mut numbers = Vec::new();
    for item in items {
        let read = data::resolve(job, item)?;
        if !matches!(*read.value(), Object::Integer(_) | Object::Real(_)) {
            return Ok(None);
        }
        numbers.push(read.value().clone());
    }
    Ok(Some(numbers))
}

/// The grey of the stitching function `source` of exponential pieces or stitchings of them in
/// `space` with `intent`: its `Domain`, `Bounds` and `Encode`, stitching each piece's grey; none
/// for another function (7.10.3, 7.10.4).
fn pieced(
    job: &Job<'_>,
    (source, space, intent): (&Resolved, &Space, Intent),
) -> Result<Option<Object>, PdfError> {
    let owner = source.value();
    if !typed(job, owner, 3)? {
        return Ok(None);
    }
    let mut made = vec![(b"FunctionType".to_vec(), Object::Integer(3))];
    for key in [b"Domain".as_slice(), b"Bounds", b"Encode"] {
        let Some(numbers) = numbered(job, owner, key)? else {
            return Ok(None);
        };
        made.push((key.to_vec(), Object::Array(numbers)));
    }
    let listed = data::entry(job, owner, b"Functions")?;
    let Some(items) = data::items(listed.value()) else {
        return Ok(None);
    };
    let mut pieces = Vec::new();
    for item in items {
        let piece = data::resolve(job, item)?;
        // No deeper than the source, which the renderer has read.
        if typed(job, piece.value(), 3)? {
            let Some(turned) = pieced(job, (&piece, space, intent))? else {
                return Ok(None);
            };
            pieces.push(turned);
            continue;
        }
        let (Some(power), Some(over)) = (
            exponent(job, piece.value())?,
            data::numbers(job, piece.value(), b"Domain")?,
        ) else {
            return Ok(None);
        };
        let read = Function::read(job, &piece)?;
        let drawn = (&*read, space, intent);
        let tones = [tone(job, drawn, &[over[0]])?, tone(job, drawn, &[over[1]])?];
        let Some(turned) = exponential(over, tones, power) else {
            return Ok(None);
        };
        pieces.push(turned);
    }
    made.insert(2, (b"Functions".to_vec(), Object::Array(pieces)));
    Ok(Some(Object::Dictionary(made)))
}

/// The bytes of the streams' data in `made`, which [`data::size`] leaves out.
fn streamed(made: &Object) -> u64 {
    match *made {
        Object::Array(ref items) => items
            .iter()
            .fold(0_u64, |total, item| total.saturating_add(streamed(item))),
        Object::Dictionary(ref entries) => entries
            .iter()
            .fold(0_u64, |total, pair| total.saturating_add(streamed(&pair.1))),
        Object::Stream(_, Data::Bytes(ref bytes)) => size(bytes.len()),
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => 0,
    }
}

/// The grey of the colour `function` gives at `input` in `space` with `intent`.
fn tone(
    job: &Job<'_>,
    (function, space, intent): (&Function, &Space, Intent),
    input: &[Fixed],
) -> Result<u16, PdfError> {
    let mut outputs = [Fixed::default(); VALUES];
    function.evaluate(job, input, &mut outputs)?;
    let found = outputs.get(..space.components()).unwrap_or_default();
    Ok(grey(space.rgb(job, found, intent)?))
}

/// Whether a grid of `pieces` along each side is at most [`GRID`] samples, at `each` a grey within
/// half the work left.
fn within(job: &Job<'_>, pieces: [u32; 2], each: u64) -> bool {
    let [columns, rows] = pieces.map(u64::from);
    let count = columns
        .saturating_add(1)
        .saturating_mul(rows.saturating_add(1));
    count <= GRID && count.saturating_mul(each) <= job.work.get() >> 1_u32
}

/// The greys of `drawn`, a function of two inputs, its space and intent, on a grid of `pieces`
/// along each side over `domain`, row by row, those of `known`, grids each half as fine along a side,
/// copied, and the most work one took, at least `each`; none past [`GRID`] samples, half the work
/// left at `each` a grey, or the room beside `held` bytes.
fn tones(
    job: &Job<'_>,
    drawn: (&Function, &Space, Intent),
    [across, down]: [[Fixed; 2]; 2],
    (pieces, each, held): ([u32; 2], u64, u64),
    known: [Option<Halved<'_>>; 2],
) -> Result<Option<(Vec<u16>, u64)>, PdfError> {
    let [columns, rows] = pieces.map(u64::from);
    let count = columns
        .saturating_add(1)
        .saturating_mul(rows.saturating_add(1));
    if !within(job, pieces, each) {
        return Ok(None);
    }
    if let Err(error) = job.fits(count.saturating_mul(2).saturating_add(held)) {
        if error.code() == ErrorCode::LimitExceeded {
            return Ok(None);
        }
        return Err(error);
    }
    // The grey at a sample the grid half as fine has, the same input.
    let copied = |column: u64, row: u64| {
        known.iter().flatten().find_map(|&(coarse, axis)| {
            let (place, other, wide) = if axis == 0 {
                (column, row, columns >> 1_u32)
            } else {
                (row, column, columns)
            };
            if place & 1 != 0 {
                return None;
            }
            let (left, line) = if axis == 0 {
                (place >> 1_u32, other)
            } else {
                (other, place >> 1_u32)
            };
            let index = line
                .saturating_mul(wide.saturating_add(1))
                .saturating_add(left);
            coarse.get(usize::try_from(index).ok()?).copied()
        })
    };
    let before = job.work.get();
    let mut found = Vec::with_capacity(usize::try_from(count).unwrap_or_default());
    let mut read = 0_u64;
    for row in 0..=rows {
        for column in 0..=columns {
            if let Some(tone) = copied(column, row) {
                found.push(tone);
                continue;
            }
            let input = [at(across, column, columns), at(down, row, rows)];
            found.push(tone(job, drawn, &input)?);
            read = read.saturating_add(1);
        }
    }
    let spent = before.saturating_sub(job.work.get());
    let took = spent.checked_div(read).unwrap_or_default();
    Ok(Some((found, each.max(took))))
}

/// The bytes `made` takes written as `packing` tells: a dictionary in place, deflated in an object
/// stream with others, or a stream as an object of its own, with its `Length`, which the syntax of
/// a stream leaves out (7.3.8, 7.3.10, 7.5.7).
pub(super) fn written(made: &Object, packing: Packing) -> u64 {
    let stored = if let Object::Stream(ref entries, Data::Bytes(ref bytes)) = *made {
        flated(packing.flate, entries.clone(), bytes)
    } else {
        made.clone()
    };
    let mut text = String::new();
    stored.clone().syntax(&mut text);
    let Object::Stream(_, Data::Bytes(ref bytes)) = stored else {
        // Deflated alone, about as with others.
        let packed = packing.objects.then(|| deflated(text.as_bytes())).flatten();
        return size(packed.map_or(text.len(), |found| found.len()));
    };
    let length = size(bytes.len());
    size(text.len())
        .saturating_add(length)
        .saturating_add(size(b"/Length ".len()))
        .saturating_add(digits(length))
        .saturating_add(OBJECT)
}

/// The greys in `space` with `intent` of the samples of `source`, a sampled function of one input
/// mixing them linearly, as many as a ramp's at most, as samples over its own `Domain` and
/// `Encode`; none for another function (7.10.2).
fn grid(
    job: &Job<'_>,
    source: &Resolved,
    (space, intent): (&Space, Intent),
) -> Result<Option<Object>, PdfError> {
    let owner = source.value();
    if !typed(job, owner, 0)? {
        return Ok(None);
    }
    let linear = matches!(
        *data::entry(job, owner, b"Order")?.value(),
        Object::Integer(1) | Object::Null
    );
    let Object::Stream(ref listed, ref stored) = *owner else {
        return Ok(None);
    };
    if !linear || data::numbers::<2>(job, owner, b"Domain")?.is_none() {
        return Ok(None);
    }
    let &[size] = function::numbers(job, owner, b"Size")?.as_slice() else {
        return Ok(None);
    };
    let count = size.floor();
    if !(2..=RAMP_LAST.saturating_add(1)).contains(&count) {
        return Ok(None);
    }
    // Read at each sample itself: its `Domain` that of its samples, its `Encode` dropped (7.10.2).
    let last = Object::Integer(count.saturating_sub(1));
    let mut own: Dictionary = listed
        .iter()
        .filter(|pair| !matches!(pair.0.as_slice(), b"Domain" | b"Encode"))
        .cloned()
        .collect();
    own.push((
        b"Domain".to_vec(),
        Object::Array(vec![Object::Integer(0), last]),
    ));
    let copy = data::made(job, Object::Stream(own, stored.clone()), None);
    // One the room left cannot read is not taken.
    let Some(samples) = kept(copy.and_then(|found| Function::read(job, &found)))? else {
        return Ok(None);
    };
    let mut tones = Vec::new();
    for index in 0..count {
        tones.push(tone(
            job,
            (&samples, space, intent),
            &[Fixed::from_i64(index)],
        )?);
    }
    let given = |key: &[u8]| data::entry(job, owner, key).map(|found| found.value().clone());
    let mut made = sampled(given(b"Domain")?, vec![Object::Integer(count)], tones);
    if let Object::Stream(ref mut entries, _) = made
        && !matches!(*data::entry(job, owner, b"Encode")?.value(), Object::Null)
    {
        entries.push((b"Encode".to_vec(), given(b"Encode")?));
    }
    Ok(Some(made))
}

/// Whether the function `made` gives the grey of each of `points` at its input within
/// [`TOLERANCE`].
fn holds<P>(job: &Job<'_>, made: &Object, points: P) -> Result<bool, PdfError>
where
    P: IntoIterator<Item = (Fixed, i64)>,
{
    let read = Function::read(job, &data::made(job, made.clone(), None)?)?;
    let mut outputs = [Fixed::default(); VALUES];
    for (input, tone) in points {
        read.evaluate(job, &[input], &mut outputs)?;
        let found = i64::from(outputs.first().copied().unwrap_or_default().unit());
        if found.saturating_sub(tone).abs() > TOLERANCE {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The grey `index` of `pieces` of the way along `rising`, greys at even points, mixed linearly
/// between the two nearest.
fn between(rising: &[u16], index: i64, pieces: i64) -> u16 {
    let last = i64::try_from(rising.len().saturating_sub(1)).unwrap_or_default();
    let way = index.saturating_mul(last);
    let (whole, part) = (
        way.checked_div(pieces).unwrap_or_default(),
        way.checked_rem(pieces).unwrap_or_default(),
    );
    let tone = |at: i64| {
        usize::try_from(at)
            .ok()
            .and_then(|found| rising.get(found))
            .map_or(0, |&found| i128::from(found))
    };
    let (first, next) = (tone(whole), tone(whole.saturating_add(1)));
    let rise = next.saturating_sub(first).saturating_mul(i128::from(part));
    let found = first.saturating_add(quotient(rise, i128::from(pieces)).unwrap_or(0));
    u16::try_from(found).unwrap_or_default()
}

/// Appends `object` packed to `bytes`, a tag and its parts, and its streams' data to `data` (7.3).
fn pack(object: &Object, bytes: &mut Vec<u8>, data: &mut Vec<Data>) {
    match *object {
        Object::Array(ref items) => {
            bytes.push(b'[');
            grouped(bytes, size(items.len()));
            for item in items {
                pack(item, bytes, data);
            }
        }
        Object::Boolean(flag) => bytes.push(if flag { b't' } else { b'f' }),
        Object::Dictionary(ref entries) => {
            bytes.push(b'<');
            pack_pairs(entries, bytes, data);
        }
        Object::Integer(number) => {
            bytes.push(if number < 0 { b'-' } else { b'i' });
            grouped(bytes, number.unsigned_abs());
        }
        Object::Name(ref name) => {
            bytes.push(b'/');
            grouped(bytes, size(name.len()));
            bytes.extend_from_slice(name);
        }
        Object::Null => bytes.push(b'n'),
        Object::Real(number) => {
            bytes.push(b'r');
            highest_first(bytes, number.to_bits(), 8);
        }
        Object::Reference(id) => {
            bytes.push(b'R');
            grouped(bytes, u64::from(id.generation));
            grouped(bytes, u64::from(id.number));
        }
        Object::Stream(ref entries, ref found) => {
            bytes.push(b's');
            data.push(found.clone());
            pack_pairs(entries, bytes, data);
        }
        Object::String(ref text) => {
            bytes.push(b'(');
            grouped(bytes, size(text.len()));
            bytes.extend_from_slice(text);
        }
    }
}

/// Appends the dictionary `entries` packed to `bytes`, as [`pack`] packs.
fn pack_pairs(entries: &Dictionary, bytes: &mut Vec<u8>, data: &mut Vec<Data>) {
    grouped(bytes, size(entries.len()));
    for pair in entries {
        grouped(bytes, size(pair.0.len()));
        bytes.extend_from_slice(&pair.0);
        pack(&pair.1, bytes, data);
    }
}

/// Appends `value` in groups of 7 bits, the lowest first, each but the last with its high bit set.
fn grouped(bytes: &mut Vec<u8>, value: u64) {
    let mut rest = value;
    while rest >= 0x80 {
        bytes.push(u8::try_from(rest & 0x7F).unwrap_or_default() | 0x80);
        rest >>= 7_u32;
    }
    bytes.push(u8::try_from(rest).unwrap_or_default());
}

/// The run of bytes, its length first, at the start of `bytes`, which it moves past; none where
/// cut short.
fn taken(bytes: &mut &[u8]) -> Option<Vec<u8>> {
    let length = usize::try_from(ungrouped(bytes)?).ok()?;
    let (found, rest) = bytes.split_at_checked(length)?;
    *bytes = rest;
    Some(found.to_vec())
}

/// The value [`grouped`] appended at the start of `bytes`, which it moves past; none where cut
/// short.
fn ungrouped(bytes: &mut &[u8]) -> Option<u64> {
    let mut value = 0_u64;
    let mut shift = 0_u32;
    loop {
        let (&head, rest) = bytes.split_first()?;
        *bytes = rest;
        value |= u64::from(head & 0x7F).checked_shl(shift)?;
        if head & 0x80 == 0 {
            return Some(value);
        }
        shift = shift.saturating_add(7);
    }
}

/// The object [`pack`] packed at the start of `bytes`, which it moves past, each stream's data
/// the next of `data`; none where cut short.
fn unpacked(bytes: &mut &[u8], data: &mut Iter<'_, Data>) -> Option<Object> {
    let (&tag, rest) = bytes.split_first()?;
    *bytes = rest;
    Some(match tag {
        b'[' => {
            let mut items = Vec::new();
            for _ in 0..ungrouped(bytes)? {
                items.push(unpacked(bytes, data)?);
            }
            Object::Array(items)
        }
        b't' | b'f' => Object::Boolean(tag == b't'),
        b'<' => Object::Dictionary(unpacked_pairs(bytes, data)?),
        b'i' => Object::Integer(i64::try_from(ungrouped(bytes)?).ok()?),
        b'-' => Object::Integer(0_i64.checked_sub_unsigned(ungrouped(bytes)?)?),
        b'/' => Object::Name(taken(bytes)?),
        b'n' => Object::Null,
        b'r' => {
            let (bits, after) = bytes.split_first_chunk::<8>()?;
            *bytes = after;
            let value = bits
                .iter()
                .fold(0_u64, |sum, &part| sum.wrapping_shl(8) | u64::from(part));
            Object::Real(f64::from_bits(value))
        }
        b'R' => Object::Reference(ObjectId {
            generation: u16::try_from(ungrouped(bytes)?).ok()?,
            number: u32::try_from(ungrouped(bytes)?).ok()?,
        }),
        b's' => {
            let found = data.next()?.clone();
            Object::Stream(unpacked_pairs(bytes, data)?, found)
        }
        b'(' => Object::String(taken(bytes)?),
        _ => return None,
    })
}

/// The dictionary [`pack_pairs`] packed at the start of `bytes`, as [`unpacked`] reads.
fn unpacked_pairs(bytes: &mut &[u8], data: &mut Iter<'_, Data>) -> Option<Dictionary> {
    let mut entries = Vec::new();
    for _ in 0..ungrouped(bytes)? {
        let key = taken(bytes)?;
        entries.push((key, unpacked(bytes, data)?));
    }
    Some(entries)
}
