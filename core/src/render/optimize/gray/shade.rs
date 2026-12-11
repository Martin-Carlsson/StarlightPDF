//! Shadings turned grey: their colours read through their function and space where the renderer
//! reads them, and fitted, or for a function of two inputs by a grid (ISO 32000-2:2020, 7.10.2,
//! 7.10.4, 8.7.4.5).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::{Rc, Weak};
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};
use core::mem::take;
use core::slice::Iter;

use crate::crypto::sha2::sha256;
use crate::document::Optimization;
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object};
use crate::predictor::MAX_COLUMNS;
use crate::render::allocate;
use crate::render::colour::{self, CalRgb, Intent, Space, Spaces};
use crate::render::data::{self, Resolved, Scope};
use crate::render::fixed::{Fixed, byte, quotient, saturated};
use crate::render::function::calculator::{STACK, token};
use crate::render::function::{self, Function, VALUES, elementary};
use crate::render::job::{Job, work_limit};
use crate::render::lent::Yield;
use crate::render::optimize::gray::{
    Behind, GRAY, Resources, background, chain_end, content_bytes, defaulted, drawn_on, grey, rank,
    readable, real, standing,
};
use crate::render::optimize::resample::deflated;
use crate::render::optimize::{counted, kept};
use crate::render::shading::{RAMP_LAST, fits, mesh_decode, ramp_input, widths};
use crate::store::{Bounds, CACHES, Objects};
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

/// The most bytes a read holds of a calculator's source beside what it keeps: 64 KiB, grown to
/// twice as it is read (7.10.5).
const SOURCE: u64 = 0x2_0000;

/// The fewest steps of the last place written a domain takes (7.3.3).
const STEPS: i128 = 10_000;

/// Work entries of one dictionary share per byte of content of the objects they draw on first: of a
/// calculator function, the most an operator, two bytes at least, takes, at each of a ramp's 4,096
/// points (7.10.5, 8.7.4.5.3).
const BYTE_WORK: u64 = 196_608;

/// The work a save has to check costly programs in `DeviceCMYK` that may fail and convert the
/// colours of meshes, whatever its shadings and functions, and as much again to convert meshes' own
/// colours past it: a render's base work.
const CHECKING: u64 = 0x100_0000;

/// The pieces along each side of the grid a cheap program of two inputs in `DeviceCMYK`, which may
/// fail, is sampled from and checked on.
const CHECKS: u32 = 64;

/// The ramp points apart a costly program in `DeviceCMYK`, which may fail, is checked at first.
const SPARSE: usize = 64;

/// The most bytes of a calculator function whose ramp is read beside its grey program: 256 at each
/// of the ramp's 4,096 points is about a render's base work; past them, the program is taken.
const PROGRAMMED: usize = 256;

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

/// How a space's colours turn grey where a program tells it: `DeviceRGB` or `DeviceCMYK` that no
/// default space stands for, or `CalRGB` (8.6.4.3, 8.6.4.4, 8.6.5.3).
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Greying {
    /// `CalRGB`, as [`colour::calibration`] reads it.
    Calibrated(CalRgb),
    /// `DeviceCMYK`.
    Cmyk,
    /// `DeviceRGB`.
    Rgb,
}

/// Along each side of a grid, how far mixing it misses one twice as fine there past [`TOLERANCE`],
/// summed, and that grid.
type Sides = [Option<(u64, Vec<u16>)>; 2];

/// A grid of greys half as fine as another along a side, and that side.
type Halved<'grid> = (&'grid [u16], usize);

/// A grid of greys kept for the next step, as [`Halved`] tells it, where one is.
type Spare = Option<(Vec<u16>, usize)>;

/// A grid of greys: its pieces along each side, and its greys row by row.
type Tones = ([u32; 2], Vec<u16>);

/// The work a save has left to check costly programs in `DeviceCMYK` that may fail and to convert
/// the colours of meshes: [`CHECKING`] at first, shared by every shading of the save; and what
/// [`Kept`] keeps.
pub(super) struct Checks {
    /// What is kept.
    kept: Rc<Kept>,
    /// The work left.
    left: Cell<u64>,
}

/// The function and grey program read last, each holding no reference and of no stream decoded
/// through a filter, read again without the reading where room allows, its work charged again;
/// counted as what the save's changes hold, and given way to any job of the save short of room
/// where [`Checks::joined`] tells the save so.
#[derive(Default)]
struct Kept {
    /// What the save keeps beside it for reuse, which gives way with it.
    beside: Option<Weak<dyn Yield>>,
    /// The bytes counted.
    counted: Cell<u64>,
    /// The grey program made last, as [`Programmed`] tells.
    program: RefCell<Option<Programmed>>,
    /// The function read last, as [`Read`] tells.
    read: RefCell<Option<Read>>,
}

/// The work a read took and the room it asks at most: the bytes it keeps, and what it holds
/// beside them as it reads, as far as told.
type Again = (u64, u64);

/// A function holding no reference, by the id it was reached by, read, as [`Again`] tells.
type Read = (ObjectId, Rc<Function>, Again);

/// The grey program [`programmed`] made of the function of an id, holding no reference, as
/// `Greying` greys it, read as [`holds`] reads it, each as [`Again`] tells.
type Programmed = (
    (ObjectId, Greying),
    Option<(Program, Rc<Function>, Again)>,
    Again,
);

/// [`Checks`], as a check takes it.
type Checking<'checks> = &'checks Checks;

/// A grey program, the bytes of its source, and whether [`total`] finds that the source never fails.
type Program = (Object, usize, bool);

/// A grid over a domain: that domain, its pieces along each side and the domain as written.
type Lattice = ([[Fixed; 2]; 2], [u32; 2], Object);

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

impl Default for Checks {
    fn default() -> Self {
        Self {
            kept: Rc::default(),
            left: Cell::new(CHECKING),
        }
    }
}

impl Kept {
    /// Counts `bytes` as what it holds, in `objects`.
    fn count(&self, objects: Objects<'_>, bytes: u64) {
        let before = self.counted.replace(bytes);
        if let Some(bounds) = objects.bounds() {
            let held = bounds.holding.get().saturating_sub(before);
            bounds.set_holding(held.saturating_add(bytes));
        }
    }

    /// Recounts what it holds in `objects`: where past the decoded limit beside what the save's
    /// changes hold, or where not joined, the grey program gives way, then the function.
    fn recount(&self, objects: Objects<'_>) {
        let (Ok(mut read), Ok(mut program)) =
            (self.read.try_borrow_mut(), self.program.try_borrow_mut())
        else {
            return;
        };
        let beside = objects.holding().saturating_sub(self.counted.get());
        // None where no job of the save can have it give way.
        let room = if self.beside.is_some() {
            objects.decoded_limit().saturating_sub(beside)
        } else {
            0
        };
        let weight = |function: Option<&Read>, made: Option<&Programmed>| {
            let one = function.map_or(0, |found| found.1.bytes());
            let other = made.and_then(|found| found.1.as_ref()).map_or(0, |found| {
                streamed(&found.0.0).saturating_add(found.1.bytes())
            });
            one.saturating_add(other)
        };
        if weight(read.as_ref(), program.as_ref()) > room {
            *program = None;
        }
        if weight(read.as_ref(), program.as_ref()) > room {
            *read = None;
        }
        self.count(objects, weight(read.as_ref(), program.as_ref()));
    }

    /// Asks in `job` the room `again` tells of a read beside all held, then charges its work:
    /// none where short of either.
    fn reused(job: &Job<'_>, (work, room): Again) -> Result<bool, PdfError> {
        if job.work.get() < work {
            // The work left would stop a read part way: read, as it stops.
            return Ok(false);
        }
        match job.fits(room) {
            Ok(()) => {
                job.spend(work)?;
                Ok(true)
            }
            Err(error) if error.code() == ErrorCode::LimitExceeded => Ok(false),
            Err(error) => Err(error),
        }
    }
}

impl Yield for Kept {
    fn give_way(&self, job: &Job<'_>) {
        if let Some(beside) = self.beside.as_ref().and_then(Weak::upgrade) {
            beside.give_way(job);
        }
        if let (Ok(mut read), Ok(mut program)) =
            (self.read.try_borrow_mut(), self.program.try_borrow_mut())
        {
            *read = None;
            *program = None;
            self.count(job.objects, 0);
        }
    }
}

impl Checks {
    /// Whether `work` is within what it has left.
    pub(super) const fn holds(&self, work: u64) -> bool {
        work <= self.left.get()
    }

    /// Ones whose kept function and program give way, with what the save keeps beside, `beside`,
    /// to any job of the save of `bounds` short of room.
    pub(super) fn joined(bounds: &Bounds, beside: Weak<dyn Yield>) -> Self {
        let kept = Rc::new(Kept {
            beside: Some(beside),
            ..Kept::default()
        });
        let weak: Weak<Kept> = Rc::downgrade(&kept);
        let reused: Weak<dyn Yield> = weak;
        *bounds.reused.borrow_mut() = Some(reused);
        Self {
            kept,
            left: Cell::new(CHECKING),
        }
    }

    /// [`programmed`] of `function` as `greying` greys it, in `job`.
    fn programmed(
        &self,
        job: &Job<'_>,
        function: &Resolved,
        greying: &Greying,
    ) -> Result<Option<Program>, PdfError> {
        let Some(id) = function.id().filter(|_| plain(function.value())) else {
            return Ok(programmed(job, function, greying)?.map(|found| found.0));
        };
        let known = self
            .kept
            .program
            .borrow()
            .as_ref()
            .filter(|found| found.0.0 == id && found.0.1 == *greying)
            .map(|found| (found.1.as_ref().map(|made| made.0.clone()), found.2));
        if let Some((program, again)) = known
            && Kept::reused(job, again)?
        {
            return Ok(program);
        }
        let before = job.work.get();
        let found = programmed(job, function, greying)?;
        let work = before.saturating_sub(job.work.get());
        let program = found.as_ref().map(|made| made.0.clone());
        // Its source and the program, each with its entries and as read, and the program read.
        let room = found.as_ref().map_or(0, |made| {
            let source = size(made.0.1).saturating_mul(2);
            let read = streamed(&made.0.0).saturating_mul(2);
            let entries = data::size(function.value()).saturating_add(data::size(&made.0.0));
            source
                .saturating_add(read)
                .saturating_add(entries)
                .saturating_add(made.1.bytes())
        });
        let entry = ((id, greying.clone()), found, (work, room));
        if let Ok(mut slot) = self.kept.program.try_borrow_mut() {
            *slot = Some(entry);
        }
        self.kept.recount(job.objects);
        Ok(program)
    }

    /// [`Function::read`] of `function` in `job`.
    fn read(&self, job: &Job<'_>, function: &Resolved) -> Result<Rc<Function>, PdfError> {
        let Some(id) = function.id().filter(|_| plain(function.value())) else {
            return Function::read(job, function);
        };
        let known = self
            .kept
            .read
            .borrow()
            .as_ref()
            .filter(|found| found.0 == id)
            .map(|found| (Rc::clone(&found.1), found.2));
        if let Some((read, again)) = known
            && Kept::reused(job, again)?
        {
            return Ok(read);
        }
        let before = job.work.get();
        let read = Function::read(job, function)?;
        let work = before.saturating_sub(job.work.get());
        // What it keeps, as read, its entries and a calculator's source, the most read.
        let room = read
            .bytes()
            .saturating_mul(2)
            .saturating_add(data::size(function.value()))
            .saturating_add(SOURCE);
        if let Ok(mut slot) = self.kept.read.try_borrow_mut() {
            *slot = Some((id, Rc::clone(&read), (work, room)));
        }
        self.kept.recount(job.objects);
        Ok(read)
    }

    /// `made` read as [`holds`] reads it in `job`: where it is the grey program made last, as
    /// read then.
    fn reread(&self, job: &Job<'_>, made: &Object) -> Result<Rc<Function>, PdfError> {
        let known = self
            .kept
            .program
            .borrow()
            .as_ref()
            .and_then(|found| found.1.as_ref())
            .filter(|found| same(&found.0.0, made))
            .map(|found| (Rc::clone(&found.1), found.2));
        if let Some((read, again)) = known
            && Kept::reused(job, again)?
        {
            return Ok(read);
        }
        read(job, made)
    }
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
    /// [`BYTE_WORK`] for each byte `value` draws on first, as far as the save's pool gives it; past
    /// it, [`ErrorCode::LimitExceeded`].
    pub(super) fn taken<T, F>(&self, job: &Job<'_>, value: &Object, task: F) -> Result<T, PdfError>
    where
        F: FnOnce() -> Result<T, PdfError>,
    {
        if job.sharing.get() {
            return task();
        }
        let (before, checkpoint) = (job.work.get(), &job.pace.checkpoint);
        // What the pool cannot give stays for the entries after.
        let given = self.left.get();
        let drawn = Cell::new(pooled(job.objects).map_or(given, |left| left.min(given)));
        let hidden = Cell::new(given.saturating_sub(drawn.get()));
        draw(job.objects, drawn.get());
        job.work.set(drawn.get());
        checkpoint.set(
            checkpoint
                .get()
                .saturating_add(drawn.get())
                .saturating_sub(before),
        );
        job.sharing.set(true);
        let found = self.widen(job, value).and_then(|grown| {
            let more = pooled(job.objects).map_or(grown, |left| left.min(grown));
            draw(job.objects, more);
            drawn.set(drawn.get().saturating_add(more));
            hidden.set(hidden.get().saturating_add(grown.saturating_sub(more)));
            Self::grant(job, more);
            task()
        });
        job.sharing.set(false);
        let after = job.work.get();
        give(job.objects, after.min(drawn.get()));
        self.left.set(after.saturating_add(hidden.get()));
        job.work.set(before);
        checkpoint.set(
            checkpoint
                .get()
                .saturating_add(before)
                .saturating_sub(after),
        );
        found
    }

    /// [`BYTE_WORK`] for each byte of content of the objects `value` draws on first, and of it
    /// where given directly, read in `job`; one whose references end where those of one before did
    /// draws on nothing new.
    fn widen(&self, job: &Job<'_>, value: &Object) -> Result<u64, PdfError> {
        let end = chain_end(job, value)?;
        if end.is_some_and(|id| self.seen.borrow().contains(&digest(&Object::Reference(id)))) {
            return Ok(0);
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
        Ok(bytes.saturating_mul(BYTE_WORK))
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
        self.made(run, data::sized(entries).saturating_add(streams))
    }

    /// Counts `cost` more bytes, written by `run`, as [`Self::left`] does.
    pub(super) fn made(&self, run: &Rewrite<'_>, cost: u64) -> Result<(), PdfError> {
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
    /// dictionary, name or string; none for another or past the decoded limit, where it stays. Its
    /// references of generation [`ADDED`] past the source's are nulled, but where `vouched` for as
    /// only to those written. What it holds counts with all the save holds (7.3.10).
    fn place(&self, run: &Rewrite<'_>, given: &Object, vouched: bool) -> Option<u32> {
        let bytes = match *given {
            Object::Stream(_, Data::Bytes(ref bytes)) => Some(bytes),
            Object::Array(_) | Object::Dictionary(_) | Object::Name(_) | Object::String(_) => None,
            Object::Boolean(_)
            | Object::Integer(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..) => return None,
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
    (packing, shared, checks): (Packing, bool, &Checks),
) -> Result<Option<(Dictionary, bool)>, PdfError> {
    let made = shaded(
        job,
        (spaces, resources, intent),
        entries,
        (packing, shared, false, checks),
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
    (spaces, resources, checks): (&mut Spaces, &Resources, &Checks),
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
    Ok(kept(checks.read(job, &function))?.is_some_and(|read| fits(&read, inputs, &space)))
}

/// Whether the shading `entries`, drawn with `resources` and `intent`, stays as it is, its checks
/// taken from `checks`.
pub(super) fn stays(
    job: &Job<'_>,
    drawn: (&mut Spaces, &Resources, Intent),
    (entries, checks): (&Dictionary, &Checks),
) -> Result<bool, PdfError> {
    let given = (Packing::default(), false, true, checks);
    Ok(shaded(job, drawn, entries, given)?.is_none())
}

/// [`shading`], but none for one that stays in colour; where `judged`, only whether it does.
fn shaded(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Resources, Intent),
    entries: &Dictionary,
    (packing, shared, judged, checks): (Packing, bool, bool, &Checks),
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
        let greying = kept(greying(job, &family, &scope))?.flatten();
        readable(gridded(
            job,
            (&function, &space, intent),
            &owner,
            (greying, judged),
            checks,
        ))?
        .flatten()
    } else {
        let greying = kept(greying(job, &family, &scope))?.flatten();
        let found = readable(single(
            job,
            (&function, &space, intent),
            &owner,
            (kind, packing, greying, (shared, judged)),
            checks,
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
/// allows, the samples of 8 or 16 bits of a sampled function in one row after the PNG Sub
/// predictor where smaller still (7.4.4).
fn flated(flate: bool, mut entries: Dictionary, bytes: &Arc<[u8]>) -> Object {
    let Some(found) = flate.then(|| deflated(bytes)).flatten() else {
        return Object::Stream(entries, Data::Bytes(Arc::clone(bytes)));
    };
    entries.push((b"Filter".to_vec(), Object::Name(b"FlateDecode".to_vec())));
    let sampled = |bits: i64| {
        entries.iter().any(|pair| {
            pair.0 == b"BitsPerSample" && matches!(pair.1, Object::Integer(given) if given == bits)
        })
    };
    // The bytes of a sample, of 8 or 16 bits.
    let apart: usize = if sampled(16) {
        2
    } else {
        usize::from(sampled(8))
    };
    let columns = bytes.len().checked_div(apart).map(size);
    if let Some(wide) = columns.filter(|&count| count <= MAX_COLUMNS) {
        // The row's tag, then each byte less the one a sample before.
        let mut row = vec![1_u8];
        row.extend(bytes.iter().enumerate().map(|(at, &byte)| {
            let before = at.checked_sub(apart).and_then(|back| bytes.get(back));
            byte.wrapping_sub(before.copied().unwrap_or(0))
        }));
        let mut listed = vec![(b"Predictor".to_vec(), Object::Integer(11))];
        if apart == 2 {
            listed.push((b"BitsPerComponent".to_vec(), Object::Integer(16)));
        }
        let count = i64::try_from(wide).unwrap_or(i64::MAX);
        listed.push((b"Columns".to_vec(), Object::Integer(count)));
        let parameters = Object::Dictionary(listed);
        let mut text = String::new();
        parameters.syntax(&mut text);
        // `/DecodeParms ` and the dictionary.
        let beside = size(text.len()).saturating_add(13);
        if let Some(coded) = deflated(&row)
            && size(coded.len()).saturating_add(beside) < size(found.len())
        {
            entries.push((b"DecodeParms".to_vec(), parameters));
            return Object::Stream(entries, Data::Bytes(Arc::from(coded)));
        }
    }
    Object::Stream(entries, Data::Bytes(Arc::from(found)))
}

/// The input at `step` of `pieces` over `domain`.
fn at([low, high]: [Fixed; 2], step: u64, pieces: u64) -> Fixed {
    let span = i128::from(high.bits()).saturating_sub(i128::from(low.bits()));
    let part = quotient(span.saturating_mul(i128::from(step)), i128::from(pieces)).unwrap_or(0);
    Fixed::from_bits(saturated(i128::from(low.bits()).saturating_add(part)))
}

/// The words of the calculator program `source` inside its outermost braces, as the renderer reads
/// them: no comments; none where it begins otherwise (7.10.5).
fn braced(source: &[u8]) -> Option<Vec<&[u8]>> {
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
    Some(words)
}

/// `stack`, of whether each value is a boolean, after the calculator words `words`, as [`total`]
/// tells; none where they may fail or it does not tell.
fn kinds(words: &[&[u8]], stack: &mut Vec<bool>) -> Option<()> {
    let mut rest = words;
    while let Some((&word, after)) = rest.split_first() {
        rest = after;
        let room = stack.len() < STACK;
        match word {
            b"{" => {
                // An arm holding a block ends at that block's close, so is not told.
                let close = |within: &[&[u8]]| within.iter().position(|&found| found == b"}");
                let (yes, then) = rest.split_at_checked(close(rest)?)?;
                let opened = then.strip_prefix(&[b"}".as_slice(), b"{"])?;
                let (no, last) = opened.split_at_checked(close(opened)?)?;
                rest = last.strip_prefix(&[b"}".as_slice(), b"ifelse"])?;
                stack.pop()?.then_some(())?;
                let mut other = stack.clone();
                kinds(yes, stack)?;
                kinds(no, &mut other)?;
                (*stack == other).then_some(())?;
            }
            b"dup" if room => stack.push(*stack.last()?),
            b"exch" => {
                let top = stack.pop()?;
                let below = stack.pop()?;
                stack.extend([top, below]);
            }
            b"pop" => {
                let _top: bool = stack.pop()?;
            }
            b"add" | b"sub" | b"mul" | b"ge" | b"gt" | b"le" | b"lt" | b"and" | b"or" => {
                // Of two numbers, or for `and` and `or` two booleans; a number of arithmetic.
                let logic = matches!(word, b"and" | b"or");
                ([stack.pop()?, stack.pop()?] == [logic; 2]).then_some(())?;
                stack.push(!matches!(word, b"add" | b"sub" | b"mul"));
            }
            b"cos" | b"sin" => {
                stack
                    .last()
                    .is_some_and(|&boolean| !boolean)
                    .then_some(())?;
            }
            _ if room && rest.first() == Some(&b"index".as_slice()) => {
                let back: usize = str::from_utf8(word).ok()?.parse().ok()?;
                let at = stack.len().checked_sub(1)?.checked_sub(back)?;
                stack.push(*stack.get(at)?);
                rest = rest.get(1..)?;
            }
            _ if room
                && word
                    .iter()
                    .all(|byte| byte.is_ascii_digit() || b"+-.".contains(byte)) =>
            {
                stack.push(false);
            }
            _ => return None,
        }
    }
    Some(())
}

/// Whether the calculator words `words` take `inputs` numbers to `outputs` numbers failing at none,
/// as far as told: of numbers, `add`, `sub`, `mul`, `sin`, `cos`, `dup`, `exch`, `pop`, `index` of a
/// whole number, comparisons, `and`, `or` and `ifelse` of arms holding no block that leave alike,
/// each on what it takes, within the stack (7.10.5).
fn total(words: &[&[u8]], inputs: usize, outputs: usize) -> bool {
    let mut stack = vec![false; inputs];
    kinds(words, &mut stack).is_some() && stack == vec![false; outputs]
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
    let eight = written(&ramped, packing);
    let bound = eight.min(most.unwrap_or(u64::MAX));
    for power in 0..=RAMP_LAST.ilog2() {
        let pieces = 1_i64 << power;
        let tones = (0..=pieces).map(|index| between(&rising, index, pieces));
        let count = vec![Object::Integer(pieces.saturating_add(1))];
        let made = sampled(span.clone(), count, tones, 16);
        if written(&made, packing) >= bound {
            break;
        }
        if kept(holds((job, None), &made, points(given, greys)))? == Some(true) {
            return Ok(Some((made, false)));
        }
    }
    if most.is_some_and(|other| eight >= other) {
        return Ok(None);
    }
    // Each 8-bit sample in 16 bits: a domain too narrow mixes neighbours read back.
    let own: Vec<u16> = greys
        .iter()
        .map(|&tone| u16::from(byte(tone)).saturating_mul(0x101))
        .collect();
    if kept(holds((job, None), &ramped, points(given, &own)))? == Some(true) {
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
) -> Result<Option<Object>, PdfError> {
    let [low, high] = given;
    let ends = if high < low {
        [greys.last(), greys.first()]
    } else {
        [greys.first(), greys.last()]
    }
    .map(|found| found.copied().unwrap_or_default());
    let line = exponential(ordered(low, high), ends, Object::Integer(1));
    let tried: Vec<(Object, bool)> = line
        .into_iter()
        .chain(lined(given, greys))
        .map(|made| (made, false))
        .collect();
    let [chosen, _] = smallest((job, None), (given, greys), &tried, (packing, false))?;
    let most = chosen.map(|pair| pair.0);
    let fewer = fewest(job, (given, greys), (most, false), packing)?;
    let found = || {
        let (_, index) = chosen?;
        tried.into_iter().nth(index).map(|pair| pair.0)
    };
    Ok(fewer.map(|pair| pair.0).or_else(found))
}

/// Of `tried`, each with whether alike for each shading sharing its function, the smallest written
/// as `packing` tells that holds at the renderer's ramp points over `given`, `greys` the greys
/// there, and, where `shared`, the smallest alike that does: each its bytes and index.
fn smallest(
    (job, checks): (&Job<'_>, Option<&Checks>),
    (given, greys): ([Fixed; 2], &[u16]),
    tried: &[(Object, bool)],
    (packing, shared): (Packing, bool),
) -> Result<[Option<(u64, usize)>; 2], PdfError> {
    let mut order: Vec<(u64, usize)> = tried
        .iter()
        .enumerate()
        .map(|(index, found)| (written(&found.0, packing), index))
        .collect();
    order.sort_unstable();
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
        if kept(holds((job, checks), made, points(given, greys)))? == Some(true) {
            best = best.or(Some((bytes, index)));
            if same {
                alike = alike.or(Some((bytes, index)));
            }
        }
    }
    Ok([best, alike])
}

/// A sampled function over `domain` giving `tones` in 8 bits, a ramp's (7.10.2).
fn eights(domain: Object, tones: &[u16]) -> Object {
    let size = vec![Object::Integer(RAMP_LAST.saturating_add(1))];
    sampled(domain, size, tones.iter().copied(), 8)
}

/// What `task` gives, the work it takes in `job` beside the job's, up to the most a render gets, as
/// a render reading a whole ramp may take it, and to what the save's pool has left, taken from it
/// first and what is left given back; within work entries share, from that (8.7.4.5.3).
pub(super) fn granted<T, F>(job: &Job<'_>, task: F) -> Result<T, PdfError>
where
    F: FnOnce() -> Result<T, PdfError>,
{
    if job.sharing.get() {
        return task();
    }
    let most = work_limit(job.objects.decoded_limit(), u64::MAX);
    let grant = pooled(job.objects).map_or(most, |left| left.min(most));
    draw(job.objects, grant);
    let (before, checkpoint) = (job.work.get(), &job.pace.checkpoint);
    job.work.set(before.saturating_add(grant));
    checkpoint.set(checkpoint.get().saturating_add(grant));
    let found = task();
    // Past the grant, the job's; all it took counts toward progress.
    let left = job.work.get();
    job.work.set(left.min(before));
    checkpoint.set(checkpoint.get().saturating_sub(left.saturating_sub(before)));
    give(job.objects, left.saturating_sub(before).min(grant));
    found
}

/// The work the save's pool of `objects` has left; none where it has none.
pub(super) fn pooled(objects: Objects<'_>) -> Option<u64> {
    objects.bounds()?.pooled.get()
}

/// Takes `units` from the save's pool of `objects`, where it has one.
pub(super) fn draw(objects: Objects<'_>, units: u64) {
    if let Some(bounds) = objects.bounds()
        && let Some(left) = bounds.pooled.get()
    {
        bounds.pooled.set(Some(left.saturating_sub(units)));
    }
}

/// Gives `units` back to the save's pool of `objects`, where it has one.
pub(super) fn give(objects: Objects<'_>, units: u64) {
    if let Some(bounds) = objects.bounds()
        && let Some(left) = bounds.pooled.get()
    {
        bounds.pooled.set(Some(left.saturating_add(units)));
    }
}

/// The grey of `function` in `space` with `intent` for the type 1 shading `owner`: a program where
/// `greying` makes one in `DeviceRGB`, or in `DeviceCMYK` where [`total`] finds it never fails,
/// else as [`refined`] samples it from the grid of a sampled function, [`lattice`], or from one
/// piece over the shading's `Domain`; one in `DeviceCMYK` that may fail where it gives the greys
/// sampled, beside a costly one sampled within the work `checking` has left, past which it is taken
/// (7.10.2, 7.10.5, 8.7.4.5.2).
fn gridded(
    job: &Job<'_>,
    (function, space, intent): (&Resolved, &Space, Intent),
    owner: &Object,
    (greying, judged): (Option<Greying>, bool),
    checking: Checking<'_>,
) -> Result<Option<Fit>, PdfError> {
    // One that cannot be read stays.
    let parsed = kept(checking.read(job, function))?;
    let Some(read) = parsed.filter(|each| fits(each, 2, space)) else {
        return Ok(None);
    };
    if judged && !job.objects.strict() {
        return Ok(Some(Fit::judged()));
    }
    // Unchecked: one in `DeviceCMYK` only where it never fails, as where it fails its grey is not 0;
    // none in `CalRGB`, which costs a render more than the source (7.10.5).
    let program = match greying {
        Some(ref found @ (Greying::Cmyk | Greying::Rgb)) => {
            kept(checking.programmed(job, function, found))?.flatten()
        }
        Some(Greying::Calibrated(_)) | None => None,
    };
    let taken = |made: Object| {
        Some(Fit {
            alike: true,
            made,
            unit: false,
        })
    };
    // Another, in `DeviceCMYK`, where it gives the greys sampled, and whether costly.
    let checking_program = match program {
        Some((made, _, exact)) if exact || matches!(greying, Some(Greying::Rgb)) => {
            return Ok(taken(made));
        }
        Some((made, bytes, _)) => Some((made, bytes > PROGRAMMED)),
        None => None,
    };
    let drawn = (&*read, space, intent);
    let (none, one) = (Fixed::default(), Fixed::from_i64(1));
    let [left, right, bottom, top] =
        data::numbers(job, owner, b"Domain")?.unwrap_or([none, one, none, one]);
    // Sampled low to high: a function's domain may not run backwards (7.10.1).
    let whole = [ordered(left, right), ordered(bottom, top)];
    let (alike, (domain, start, ends)) = readable(lattice(job, function))?
        .flatten()
        .filter(|found| within(job, found.1, 0))
        .map_or_else(
            || {
                let ends = whole
                    .iter()
                    .flat_map(|&pair| pair.map(|end| number(end, precision(pair))))
                    .collect();
                (false, (whole, [1, 1], Object::Array(ends)))
            },
            |found| (true, found),
        );
    // A cheap program that may fail is sampled from a grid of [`CHECKS`] pieces a side, so that it
    // is checked there too.
    let first = if matches!(checking_program, Some((_, false))) {
        [CHECKS; 2]
    } else {
        start
    };
    let sample = || -> Result<(Tones, bool), PdfError> {
        // Where that grid does not fit, from `start`: limits first.
        let found = match refined(job, drawn, domain, first) {
            Err(error) if error.code() == ErrorCode::LimitExceeded && first != start => {
                refined(job, drawn, domain, start)?
            }
            other => other?,
        };
        let held = match checking_program {
            Some((ref made, _)) => {
                kept(matched((job, checking), made, domain, &found))? == Some(true)
            }
            None => false,
        };
        Ok((found, held))
    };
    // Beside a costly program, sampled within the work `checking` has left; past it, the program.
    let ((pieces, tones), held) = match checking_program {
        Some((ref made, true)) => match kept(checked(job, checking, sample))? {
            Some(found) => found,
            None => return Ok(taken(made.clone())),
        },
        Some((_, false)) | None => sample()?,
    };
    if held && let Some((made, _)) = checking_program {
        return Ok(taken(made));
    }
    let sides = pieces
        .map(|side| Object::Integer(i64::from(side).saturating_add(1)))
        .to_vec();
    Ok(Some(Fit {
        alike,
        made: sampled(ends, sides, tones, 16),
        unit: false,
    }))
}

/// Whether `made`, a function of two inputs, gives each of the greys of a grid, as [`Tones`] tells,
/// over `domain`, within [`TOLERANCE`].
fn matched(
    (job, checks): (&Job<'_>, &Checks),
    made: &Object,
    [across, down]: [[Fixed; 2]; 2],
    &(pieces, ref tones): &Tones,
) -> Result<bool, PdfError> {
    let [columns, rows] = pieces.map(u64::from);
    let inputs = (0..=rows).flat_map(|row| {
        (0..=columns).map(move |column| [at(across, column, columns), at(down, row, rows)])
    });
    holds(
        (job, Some(checks)),
        made,
        inputs.zip(tones.iter().map(|&tone| i64::from(tone))),
    )
}

/// `pieces` with side `axis` twice as many.
fn doubled(pieces: [u32; 2], axis: usize) -> [u32; 2] {
    let mut more = pieces;
    if let Some(side) = more.get_mut(axis) {
        *side = side.saturating_mul(2);
    }
    more
}

/// The grid of `source`, a sampled function of two inputs mixing its samples linearly over its own
/// `Domain`: that `Domain`, its pieces along each side and its `Domain` as given; none for another
/// function (7.10.2).
fn lattice(job: &Job<'_>, source: &Resolved) -> Result<Option<Lattice>, PdfError> {
    let owner = source.value();
    let Some(linear) = linear(job, owner)? else {
        return Ok(None);
    };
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
    let given = data::entry(job, owner, b"Domain")?.value().clone();
    Ok(Some((
        [[left, right], [bottom, top]],
        [across, down],
        given,
    )))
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
    // A row of `coarse`, empty past its end.
    let line = |row: usize| -> &[u16] {
        coarse
            .get(row.saturating_mul(columns)..)
            .unwrap_or_default()
    };
    let get = |samples: &[u16], column: usize| {
        i64::from(samples.get(column).copied().unwrap_or_default())
    };
    let across = axis == 0;
    let width = if across {
        columns.saturating_mul(2).saturating_sub(1)
    } else {
        columns
    };
    let mut sum = 0_u64;
    for (row, tones) in fine.chunks(width.max(1)).enumerate() {
        let (upper, lower) = if across {
            (line(row), line(row))
        } else {
            (line(row >> 1_u32), line(row.div_ceil(2)))
        };
        for (column, &tone) in tones.iter().enumerate() {
            let [first, second] = if across {
                [get(upper, column >> 1_u32), get(lower, column.div_ceil(2))]
            } else {
                [get(upper, column), get(lower, column)]
            };
            let mixed = first.saturating_add(second).saturating_add(1) >> 1_u32;
            let off = i64::from(tone).saturating_sub(mixed).abs();
            sum = sum.saturating_add(u64::try_from(off.saturating_sub(TOLERANCE)).unwrap_or(0));
        }
    }
    sum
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
fn points(given: [Fixed; 2], greys: &[u16]) -> impl Iterator<Item = ([Fixed; 1], i64)> + '_ {
    let rest = (0..=RAMP_LAST).filter(|step| step & 15 != 0);
    (0..=RAMP_LAST).step_by(16).chain(rest).map(move |step| {
        let at = usize::try_from(step)
            .ok()
            .and_then(|index| greys.get(index));
        (
            [ramp_input(given, step)],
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

/// How the colours of `family` turn grey where a program tells it, as [`Greying`] tells; none for
/// another space or one a default space of `scope` stands for (8.6.5.6).
pub(super) fn greying(
    job: &Job<'_>,
    family: &Resolved,
    scope: &Scope,
) -> Result<Option<Greying>, PdfError> {
    // Named, or first in an array, as the renderer reads it.
    let items = data::items(family.value()).unwrap_or_default();
    let first = items
        .first()
        .map(|item| data::resolve(job, item))
        .transpose()?;
    let named = first
        .as_ref()
        .map_or_else(|| family.value(), Resolved::value);
    let (made, default): (Greying, &[u8]) = match data::name(named) {
        Some(b"DeviceRGB") => (Greying::Rgb, b"DefaultRGB"),
        Some(b"DeviceCMYK") => (Greying::Cmyk, b"DefaultCMYK"),
        Some(b"CalRGB") => {
            let second = items.get(1).ok_or_else(|| job.objects.malformed())?;
            let owner = data::resolve(job, second)?;
            let found = colour::calibration(job, owner.value())?;
            return Ok(Some(Greying::Calibrated(found)));
        }
        Some(_) | None => return Ok(None),
    };
    Ok((!defaulted(job, scope, &[default])?).then_some(made))
}

/// The grey of the calculator function `function` in a space that `greying` greys, as a program:
/// its own, no deeper, then its outputs clipped to their `Range`s and greyed as the renderer does,
/// as [`Program`] tells; none for another function, one that cannot be read so, or one in
/// `DeviceRGB` or `CalRGB` with a `Range` low end above 0, which, failing, it would give where the
/// program gives 0. In `DeviceCMYK` it gives 0 where the source gives its low ends' grey. With it,
/// it read and the work that took (7.10.5, 8.6.4.3, 8.6.4.4, 8.6.5.3, 10.4.2.2).
fn programmed(
    job: &Job<'_>,
    function: &Resolved,
    greying: &Greying,
) -> Result<Option<(Program, Rc<Function>, Again)>, PdfError> {
    let owner = function.value();
    if !typed(job, owner, 4)? {
        return Ok(None);
    }
    let Some(domain) = numbered(job, owner, b"Domain")? else {
        return Ok(None);
    };
    let range = function::numbers(job, owner, b"Range")?;
    let (ranges, &[]) = range.as_chunks::<2>() else {
        return Ok(None);
    };
    let (none, one) = (Fixed::default(), Fixed::from_i64(1));
    let above = ranges.iter().any(|&[low, _]| low > none);
    if above && !matches!(*greying, Greying::Cmyk) {
        return Ok(None);
    }
    let (source, ended) = data::start(job, function, u64::MAX)?;
    let Some(words) = ended.then(|| braced(&source)).flatten() else {
        return Ok(None);
    };
    let exact = total(&words, domain.len() >> 1_u32, ranges.len());
    let text = |value: Fixed| {
        let mut made = String::new();
        number(value, MILLIONTHS).syntax(&mut made);
        made
    };
    // Within [0 1] too, as the renderer clamps each component.
    let clipped = |ends: [Fixed; 2]| {
        let [least, most] = ends.map(|end| text(end.clamp(none, one)));
        format!(" dup {least} lt{{pop {least}}}if dup {most} gt{{pop {most}}}if")
    };
    let unit = clipped([none, one]);
    let weighed =
        match (greying, ranges) {
            (&Greying::Rgb, &[red, green, blue]) => {
                let lit = |[_, high]: [Fixed; 2]| clipped([none, high]);
                format!(
                    "{} 0.11 mul exch{} 0.59 mul add exch{} 0.3 mul add",
                    lit(blue),
                    lit(green),
                    lit(red)
                )
            }
            (&Greying::Cmyk, &[cyan, magenta, yellow, black]) => format!(
                "{} 4 1 roll{} 3 index add 1 exch sub{unit} 0.11 mul exch{} 3 index add 1 exch \
             sub{unit} 0.59 mul add exch{} 2 index add 1 exch sub{unit} 0.3 mul add exch pop",
                clipped(black),
                clipped(yellow),
                clipped(magenta),
                clipped(cyan)
            ),
            (&Greying::Calibrated((gammas, rows)), &[red, green, blue]) => {
                // Each component raised to its gamma, in place, the last first.
                let raised = [blue, green, red].into_iter().zip(gammas.iter().rev()).map(
                    |(ends, &gamma)| {
                        let power = if gamma == one {
                            String::new()
                        } else {
                            format!(" {} exp", text(gamma))
                        };
                        format!("{}{power} 3 1 roll", clipped(ends))
                    },
                );
                // Each of linear sRGB, clipped, encoded and weighed below them (IEC 61966-2-1).
                let encoded = rows
                    .iter()
                    .zip(["0.3", "0.59", "0.11"])
                    .map(|(row, weight)| {
                        let [first, second, third] = row.map(text);
                        format!(
                            " 2 index {first} mul 2 index {second} mul add 1 index {third} mul \
                     add{unit} dup 0.0031308 le{{12.92 mul}}{{0.41666667 exp 1.055 mul 0.055 \
                     sub}}ifelse {weight} mul 4 1 roll"
                        )
                    });
                let mut made: String = raised.chain(encoded).collect();
                made.push_str(" pop pop pop add add");
                made
            }
            _ => return Ok(None),
        };
    let mut program = b"{".to_vec();
    program.extend_from_slice(&words.join(&b' '));
    program.push(b' ');
    program.extend_from_slice(weighed.trim_start().as_bytes());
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
    let before = job.work.get();
    let parsed = read(job, &candidate)?;
    let work = before.saturating_sub(job.work.get());
    // The program with its entries, as read, and read.
    let room = streamed(&candidate)
        .saturating_mul(2)
        .saturating_add(data::size(&candidate))
        .saturating_add(parsed.bytes());
    Ok((parsed.outputs() == 1).then_some(((candidate, source.len(), exact), parsed, (work, room))))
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
/// inputs, its space and intent, and those greys row by row: from `start`, doubled, one side at a
/// time, along the side where mixing them misses the grid twice as fine along it most for each of
/// its samples, past [`TOLERANCE`], as far as [`tones`] allows (7.10.2).
fn refined(
    job: &Job<'_>,
    drawn: (&Function, &Space, Intent),
    domain: [[Fixed; 2]; 2],
    start: [u32; 2],
) -> Result<Tones, PdfError> {
    let mut pieces = start;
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

/// A sampled function over `domain` of `size` samples a side giving `tones` in `bits`, 1, 2, 4, 8
/// or 16, each rounded (7.10.2).
fn sampled(
    domain: Object,
    size: Vec<Object>,
    tones: impl IntoIterator<Item = u16>,
    bits: u32,
) -> Object {
    let (mut samples, mut held, mut filled) = (Vec::new(), 0_u64, 0_u32);
    for tone in tones {
        held = ((held << bits) | quantized(tone, bits).0) & 0xFF_FFFF;
        filled = filled.saturating_add(bits);
        while filled >= 8 {
            filled = filled.saturating_sub(8);
            highest_first(&mut samples, held >> filled, 1);
        }
    }
    // The last byte filled with zeros.
    if filled > 0 {
        highest_first(&mut samples, held << 8_u32.saturating_sub(filled), 1);
    }
    let entries = vec![
        (b"FunctionType".to_vec(), Object::Integer(0)),
        (b"Domain".to_vec(), domain),
        (
            b"Range".to_vec(),
            Object::Array(vec![Object::Integer(0), Object::Integer(1)]),
        ),
        (b"Size".to_vec(), Object::Array(size)),
        (b"BitsPerSample".to_vec(), Object::Integer(i64::from(bits))),
    ];
    Object::Stream(entries, Data::Bytes(Arc::from(samples)))
}

/// Whether `program`, the grey of `drawn`, a function, its space and intent, over `given`, is taken
/// without reading the ramp: one that cannot fail where costly; one in `DeviceRGB` or `CalRGB` that
/// may fail; one in `DeviceCMYK`, where `cmyk`, that may fail where costly and it holds at every
/// [`SPARSE`]th ramp point and the last, or `checking` has no work left to tell (7.10.5).
fn unread(
    job: &Job<'_>,
    (drawn, given): ((&Function, &Space, Intent), [Fixed; 2]),
    &(ref made, bytes, exact): &Program,
    (cmyk, checking): (bool, Checking<'_>),
) -> Result<bool, PdfError> {
    let costly = bytes > PROGRAMMED;
    if exact || !cmyk {
        return Ok(costly || !exact);
    }
    if !costly {
        return Ok(false);
    }
    let held = kept(checked(job, checking, || {
        let mut few = Vec::new();
        for step in (0..RAMP_LAST).step_by(SPARSE).chain([RAMP_LAST]) {
            let at = ramp_input(given, step);
            few.push(([at], i64::from(tone(job, drawn, &[at])?)));
        }
        holds((job, Some(checking)), made, few)
    }))?;
    Ok(held != Some(false))
}

/// The greys at the renderer's ramp points of `drawn`, a function, its space and intent, over
/// `given`; none where [`unread`] takes `program`, or where it is costly, in `DeviceCMYK`, where
/// `cmyk`, and may fail, and the work `checking` has left cannot read them (8.7.4.5.3).
fn ramped(
    job: &Job<'_>,
    (drawn, given): ((&Function, &Space, Intent), [Fixed; 2]),
    program: Option<&Program>,
    (cmyk, checking): (bool, Checking<'_>),
) -> Result<Option<Vec<u16>>, PdfError> {
    if let Some(found) = program
        && unread(job, (drawn, given), found, (cmyk, checking))?
    {
        return Ok(None);
    }
    if program.is_some_and(|found| cmyk && !found.2 && found.1 > PROGRAMMED) {
        return kept(checked(job, checking, || ramp(job, drawn, given)));
    }
    granted(job, || ramp(job, drawn, given)).map(Some)
}

/// What `task` gives in `job` with at most the work `checks` has left, which it takes from both;
/// past it, [`ErrorCode::LimitExceeded`].
pub(super) fn checked<T, F>(job: &Job<'_>, checks: Checking<'_>, task: F) -> Result<T, PdfError>
where
    F: FnOnce() -> Result<T, PdfError>,
{
    let most = checks.left.get();
    let (before, checkpoint) = (job.work.get(), &job.pace.checkpoint);
    let (hidden, mark) = (before.saturating_sub(most), checkpoint.get());
    job.work.set(before.min(most));
    checkpoint.set(mark.saturating_sub(hidden));
    let found = task();
    let left = job.work.get();
    job.work.set(left.saturating_add(hidden));
    // No higher than it was, as hiding the work may stop at none.
    checkpoint.set(mark.min(checkpoint.get().saturating_add(hidden)));
    // Less than it has, where the job had less.
    let spent = before.min(most).saturating_sub(left);
    checks.left.set(most.saturating_sub(spent));
    found
}

/// The grey of `function` in `space` with `intent` for the shading `owner` of type `kind` above 1:
/// a program `greying` makes where [`unread`] takes it, or where one in `DeviceCMYK` that may fail
/// is costly and `checking` has no work left to read the ramp; else the smallest written holding
/// at the ramp's points, alike where `shared` (7.10.5, 8.7.4.5).
fn single(
    job: &Job<'_>,
    (function, space, intent): (&Resolved, &Space, Intent),
    owner: &Object,
    (kind, packing, greying, (shared, judged)): (i64, Packing, Option<Greying>, (bool, bool)),
    checking: Checking<'_>,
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
    let parsed = kept(checking.read(job, function))?;
    let Some(read) = parsed.filter(|each| fits(each, 1, space)) else {
        return Ok(None);
    };
    if judged && !job.objects.strict() {
        return Ok(Some(Fit::judged()));
    }
    let program = match greying {
        Some(ref found) => kept(checking.programmed(job, function, found))?.flatten(),
        None => None,
    };
    let drawn = (&*read, space, intent);
    let cmyk = matches!(greying, Some(Greying::Cmyk));
    let Some(greys) = ramped(job, (drawn, given), program.as_ref(), (cmyk, checking))? else {
        return Ok(program.map(|found| Fit {
            alike: true,
            made: found.0,
            unit: false,
        }));
    };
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
    let mut tried: Vec<(Object, bool)> = owned(
        job,
        (function, space, intent),
        greying.as_ref(),
        program.map(|pair| pair.0),
    )?
    .into_iter()
    .map(|made| (made, true))
    .collect();
    let line = exponential(whole, ends, power.unwrap_or(Object::Integer(1)));
    tried.extend(line.map(|made| (made, own == Some(whole))));
    tried.extend(lined(given, &greys).map(|made| (made, own == Some(whole))));
    let [best, alike] = smallest(
        (job, Some(checking)),
        (given, &greys),
        &tried,
        (packing, shared),
    )?;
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

/// Whether the sampled function `owner` mixes its samples linearly; none for another function
/// (7.10.2).
fn linear(job: &Job<'_>, owner: &Object) -> Result<Option<bool>, PdfError> {
    if !typed(job, owner, 0)? {
        return Ok(None);
    }
    let order = data::entry(job, owner, b"Order")?;
    Ok(Some(matches!(
        *order.value(),
        Object::Integer(1) | Object::Null
    )))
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

/// The greys of `function` in `space` with `intent` alike for each shading sharing it: `program`
/// but in `CalRGB`, those [`greyed`] and [`pieced`] make where `greying` allows, and [`grid`]'s.
fn owned(
    job: &Job<'_>,
    (function, space, intent): (&Resolved, &Space, Intent),
    greying: Option<&Greying>,
    program: Option<Object>,
) -> Result<Vec<Object>, PdfError> {
    let mut made = Vec::new();
    if let Some(found) = greying {
        if !matches!(*found, Greying::Calibrated(_)) {
            made.extend(program);
        }
        made.extend(readable(greyed(job, function.value(), found))?.flatten());
        made.extend(readable(pieced(job, function, found))?.flatten());
    }
    made.extend(
        readable(grid(job, function, (space, intent)))?
            .flatten()
            .unwrap_or_default(),
    );
    Ok(made)
}

/// The grey of the stitching function `source` of exponential pieces or stitchings of them, which
/// `greying` greys: its `Domain`, `Bounds` and `Encode`, stitching each piece's grey as [`greyed`]
/// tells; none for another function (7.10.3, 7.10.4).
fn pieced(job: &Job<'_>, source: &Resolved, greying: &Greying) -> Result<Option<Object>, PdfError> {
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
        let turned = if typed(job, piece.value(), 3)? {
            pieced(job, &piece, greying)?
        } else {
            greyed(job, piece.value(), greying)?
        };
        let Some(found) = turned else {
            return Ok(None);
        };
        pieces.push(found);
    }
    made.insert(2, (b"Functions".to_vec(), Object::Array(pieces)));
    Ok(Some(Object::Dictionary(made)))
}

/// The grey of the exponential function `source`, where `greying` greys colours as a sum of their
/// values: one of its `Domain` and `N` from the grey of its `C0` to that of its `C1`, unclipped,
/// for `DeviceGray` to clip, exact where no value clips or all clip alike, as in a neutral colour;
/// none for another function or space (7.10.3, 8.6.4.3, 8.6.4.4).
fn greyed(job: &Job<'_>, source: &Object, greying: &Greying) -> Result<Option<Object>, PdfError> {
    let Some(power) = exponent(job, source)? else {
        return Ok(None);
    };
    let Some(over) = data::numbers::<2>(job, source, b"Domain")? else {
        return Ok(None);
    };
    let mut ends = Vec::new();
    for key in [b"C0".as_slice(), b"C1"] {
        let Some(found) = summed(greying, &function::numbers(job, source, key)?) else {
            return Ok(None);
        };
        ends.push(number(found, MILLIONTHS));
    }
    let Ok(pair) = <[Object; 2]>::try_from(ends) else {
        return Ok(None);
    };
    Ok(Some(powered(over, pair, power)))
}

/// The grey of the colour `values` where `greying` greys colours as a sum of their values,
/// unclipped; none for `CalRGB` or values not one for each component (8.6.4.3, 8.6.4.4).
fn summed(greying: &Greying, values: &[Fixed]) -> Option<Fixed> {
    let weighed = |parts: &[Fixed]| {
        parts
            .iter()
            .zip([30, 59, 11])
            .fold(0_i128, |sum, (part, weight)| {
                sum.saturating_add(i128::from(part.bits()).saturating_mul(weight))
            })
    };
    let hundredths = match (greying, values) {
        (&Greying::Rgb, &[_, _, _]) => weighed(values),
        (&Greying::Cmyk, &[cyan, magenta, yellow, black]) => {
            let inked = weighed(&[cyan, magenta, yellow])
                .saturating_add(i128::from(black.bits()).saturating_mul(100));
            i128::from(Fixed::from_i64(1).bits())
                .saturating_mul(100)
                .saturating_sub(inked)
        }
        _ => return None,
    };
    Some(Fixed::from_bits(saturated(quotient(hundredths, 100)?)))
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
    let before = job.work.get();
    let mut found = Vec::new();
    allocate::reserve(
        &mut found,
        usize::try_from(count).unwrap_or_default(),
        job.objects.operation(),
    )?;
    let mut read = 0_u64;
    let width = usize::try_from(columns).unwrap_or(usize::MAX);
    for row in 0..=rows {
        // Of each grid half as fine, the greys of this row it has, and whether only every other
        // column's: none where it has none.
        let lines = known.map(|grid| {
            let (coarse, axis) = grid?;
            let (line, wide, halved) = if axis == 0 {
                (row, columns >> 1_u32, true)
            } else if row & 1 == 0 {
                (row >> 1_u32, columns, false)
            } else {
                return None;
            };
            let start = line.saturating_mul(wide.saturating_add(1));
            Some((coarse.get(usize::try_from(start).ok()?..)?, halved))
        });
        // The whole row, where the first grid has it.
        if let [Some((line, false)), _] = lines
            && let Some(whole) = line.get(..=width)
        {
            found.extend_from_slice(whole);
            continue;
        }
        let input = at(down, row, rows);
        for (column, place) in (0..=columns).zip(0_usize..) {
            let copied = lines.iter().flatten().find_map(|&(line, halved)| {
                if halved {
                    (place & 1 == 0)
                        .then(|| line.get(place >> 1_u32))
                        .flatten()
                        .copied()
                } else {
                    line.get(place).copied()
                }
            });
            if let Some(tone) = copied {
                found.push(tone);
                continue;
            }
            found.push(tone(job, drawn, &[at(across, column, columns), input])?);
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
    stored.syntax(&mut text);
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

/// The greys in `space` with `intent` of `source`, a sampled function of one input mixing its
/// samples linearly, at its samples and evenly between them, each piece in 2^k, k from 0, as many
/// as a ramp's at most: for each k, samples over its own `Domain` and `Encode` in 16 bits, and in
/// the fewest bits that meet the greys within [`TOLERANCE`] where fewer; none for another function
/// (7.10.2).
fn grid(
    job: &Job<'_>,
    source: &Resolved,
    (space, intent): (&Space, Intent),
) -> Result<Option<Vec<Object>>, PdfError> {
    let owner = source.value();
    let Some(linear) = linear(job, owner)? else {
        return Ok(None);
    };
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
    let last = count.saturating_sub(1);
    // Each piece in 2^most, within a ramp's points.
    let most = RAMP_LAST.checked_div(last).map_or(0, |parts| parts.ilog2());
    let pieces = u64::try_from(last).unwrap_or_default() << most;
    // Read between its samples themselves: its `Domain` that of its samples, its `Encode`
    // dropped (7.10.2).
    let mut own: Dictionary = listed
        .iter()
        .filter(|pair| !matches!(pair.0.as_slice(), b"Domain" | b"Encode"))
        .cloned()
        .collect();
    own.push((
        b"Domain".to_vec(),
        Object::Array(vec![Object::Integer(0), Object::Integer(last)]),
    ));
    let copy = data::made(job, Object::Stream(own, stored.clone()), None);
    // One the room left cannot read is not taken.
    let Some(samples) = kept(copy.and_then(|found| Function::read(job, &found)))? else {
        return Ok(None);
    };
    let span = [Fixed::default(), Fixed::from_i64(last)];
    let mut finest = Vec::new();
    for step in 0..=pieces {
        let input = at(span, step, pieces);
        finest.push(tone(job, (&samples, space, intent), &[input])?);
    }
    let domain = data::entry(job, owner, b"Domain")?.value().clone();
    let encode = data::numbers::<2>(job, owner, b"Encode")?;
    let mut made = Vec::new();
    for power in 0..=most {
        let apart = 1_usize << most.saturating_sub(power);
        let tones: Vec<u16> = finest.iter().step_by(apart).copied().collect();
        let sides = vec![Object::Integer((last << power).saturating_add(1))];
        let fewest = [1, 2, 4, 8].into_iter().find(|&bits| {
            tones
                .iter()
                .all(|&tone| quantized(tone, bits).1 <= TOLERANCE)
        });
        for bits in fewest.into_iter().chain([16]) {
            let mut found = sampled(domain.clone(), sides.clone(), tones.iter().copied(), bits);
            if let Object::Stream(ref mut entries, _) = found
                && let Some(ends) = encode
            {
                let scaled = ends.map(|end| {
                    number(
                        Fixed::from_bits(end.bits().saturating_mul(1 << power)),
                        PLACES,
                    )
                });
                entries.push((b"Encode".to_vec(), Object::Array(scaled.to_vec())));
            }
            made.push(found);
        }
    }
    Ok(Some(made))
}

/// `tone` in `bits`, rounded, and how far that is from it in 16-bit units.
fn quantized(tone: u16, bits: u32) -> (u64, i64) {
    let top = (1_i128 << bits).saturating_sub(1);
    let level = quotient(i128::from(tone).saturating_mul(top), 0xFFFF).unwrap_or(0);
    let back = quotient(level.saturating_mul(0xFFFF), top).unwrap_or(0);
    (
        u64::try_from(level).unwrap_or_default(),
        i64::try_from(back.saturating_sub(i128::from(tone)).abs()).unwrap_or(i64::MAX),
    )
}

/// Whether the function `made` gives the grey of each of `points` at its input within
/// [`TOLERANCE`].
fn holds<P, const N: usize>(
    (job, checks): (&Job<'_>, Option<&Checks>),
    made: &Object,
    points: P,
) -> Result<bool, PdfError>
where
    P: IntoIterator<Item = ([Fixed; N], i64)>,
{
    let read = match checks {
        Some(found) => found.reread(job, made)?,
        None => read(job, made)?,
    };
    let mut outputs = [Fixed::default(); VALUES];
    for (input, tone) in points {
        read.evaluate(job, &input, &mut outputs)?;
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

/// Whether `value` holds no reference, so that reading it takes alike wherever it is read (7.3.10).
fn unreferring(value: &Object) -> bool {
    match *value {
        Object::Array(ref items) => items.iter().all(unreferring),
        Object::Dictionary(ref entries) | Object::Stream(ref entries, _) => {
            entries.iter().all(|pair| unreferring(&pair.1))
        }
        Object::Reference(_) => false,
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::String(_) => true,
    }
}

/// Whether `value` holds no reference and, a stream, has its data in memory or the file and no
/// filter, so that reading it takes alike wherever it is read and holds nothing beside its data
/// (7.3.8, 7.3.10).
fn plain(value: &Object) -> bool {
    let filtered = match *value {
        Object::Stream(ref entries, ref data) => {
            matches!(*data, Data::Produced(_))
                || entries
                    .iter()
                    .any(|pair| pair.0 == b"Filter" && !matches!(pair.1, Object::Null))
        }
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::String(_) => false,
    };
    !filtered && unreferring(value)
}

/// Whether `one` and `other` are a stream of the same data and alike entries.
fn same(one: &Object, other: &Object) -> bool {
    let (
        &Object::Stream(ref first, Data::Bytes(ref data)),
        &Object::Stream(ref second, Data::Bytes(ref again)),
    ) = (one, other)
    else {
        return false;
    };
    let text = |entries: &Dictionary| {
        let mut made = String::new();
        Object::Dictionary(entries.clone()).syntax(&mut made);
        made
    };
    Arc::ptr_eq(data, again) && text(first) == text(second)
}

/// `made` as the renderer reads it in `job`.
fn read(job: &Job<'_>, made: &Object) -> Result<Rc<Function>, PdfError> {
    Function::read(job, &data::made(job, made.clone(), None)?)
}
