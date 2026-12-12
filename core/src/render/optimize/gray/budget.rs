//! The work a save's shadings and meshes may take beside a render's.
//!
//! What entries of one dictionary share, and what a save has left to check costly programs and
//! convert meshes' colours, with the functions and programs it keeps for reuse (ISO 32000-2:2020,
//! 7.10.5, 8.7.4.5).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::{Rc, Weak};
use core::cell::{Cell, RefCell};

use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::render::data::{self, Resolved};
use crate::render::function::Function;
use crate::render::job::{Job, work_limit};
use crate::render::lent::Yield;
use crate::render::optimize::counted;
use crate::render::optimize::gray::shade::{
    Greying, Program, plain, programmed, read, same, streamed,
};
use crate::render::optimize::gray::{chain_end, content_bytes, drawn_on};
use crate::store::{Bounds, Objects};
use crate::writer::{digest, size};
use crate::{ErrorCode, PdfError};

/// Work entries of one dictionary share per byte of content of the objects they draw on first.
///
/// Of a calculator function, the most an operator, two bytes at least, takes, at each of a ramp's
/// 4,096 points (7.10.5, 8.7.4.5.3).
const BYTE_WORK: u64 = 196_608;

/// A render's base work.
///
/// The work a save has to check costly programs in `DeviceCMYK` that may fail and convert the
/// colours of meshes, whatever its shadings and functions, and as much again to convert meshes' own
/// colours past it.
const CHECKING: u64 = 0x100_0000;

/// The most objects a save keeps [`content_bytes`] of: the largest counted.
const SIZES: usize = 1024;

/// The most bytes a read holds of a calculator's source beside what it keeps: 64 KiB, grown to
/// twice as it is read (7.10.5).
const SOURCE: u64 = 0x2_0000;

/// The work a read took and the room it asks at most: the bytes it keeps, and what it holds
/// beside them as it reads, as far as told.
pub(super) type Again = (u64, u64);

/// [`Checks`], as a check takes it.
pub(super) type Checking<'checks> = &'checks Checks;

/// The work a save has left to check costly programs in `DeviceCMYK` that may fail and to convert
/// the colours of meshes: [`CHECKING`] at first, shared by every shading of the save; and what
/// [`Kept`] keeps.
pub(super) struct Checks {
    /// What is kept.
    kept: Rc<Kept>,
    /// The work left.
    left: Cell<u64>,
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
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
    /// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when
    /// memory runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
    /// [`ErrorCode::StaleHandle`] as progress is checked.
    pub(super) fn programmed(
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
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
    /// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when
    /// memory runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
    /// [`ErrorCode::StaleHandle`] as progress is checked.
    pub(super) fn read(
        &self,
        job: &Job<'_>,
        function: &Resolved,
    ) -> Result<Rc<Function>, PdfError> {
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

    /// `made` read as [`holds`](super::shade::holds) reads it in `job`: where it is the grey
    /// program made last, as read then.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
    /// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when
    /// memory runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as progress is
    /// checked.
    pub(super) fn reread(&self, job: &Job<'_>, made: &Object) -> Result<Rc<Function>, PdfError> {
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

impl Default for Checks {
    fn default() -> Self {
        Self {
            kept: Rc::default(),
            left: Cell::new(CHECKING),
        }
    }
}

/// The function and grey program read last, each holding no reference and of no stream decoded
/// through a filter, read again without the reading where room allows, its work charged again.
///
/// Counted as what the save's changes hold, and given way to any job of the save short of room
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
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] once the work runs out, [`ErrorCode::Cancelled`] or
    /// [`ErrorCode::StaleHandle`] as progress is checked.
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

/// The grey program [`programmed`] made of the function of an id, holding no reference, as
/// `Greying` greys it, read as [`holds`](super::shade::holds) reads it, each as [`Again`] tells.
type Programmed = (
    (ObjectId, Greying),
    Option<(Program, Rc<Function>, Again)>,
    Again,
);

/// A function holding no reference, by the id it was reached by, read, as [`Again`] tells.
type Read = (ObjectId, Rc<Function>, Again);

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
            left: Cell::new(work_limit(job.objects, u64::MAX)),
            seen: RefCell::default(),
            sizes,
        }
    }

    /// [`content_bytes`] of `id` in `job`, as counted before where kept.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when
    /// memory runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
    /// [`ErrorCode::StaleHandle`] as progress is checked.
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
    ///
    /// # Errors
    ///
    /// Those of `task`; as [`Self::widen`], [`ErrorCode::LimitExceeded`] past a limit or the work,
    /// [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] when the source fails,
    /// [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as progress is checked.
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
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when
    /// memory runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
    /// [`ErrorCode::StaleHandle`] as progress is checked.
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

/// [`content_bytes`] of objects by number and generation, counted once a save, of the [`SIZES`]
/// largest objects.
pub(super) type Sizes = RefCell<BTreeMap<(u32, u16), u64>>;

/// What `task` gives in `job` with at most the work `checks` has left, which it takes from both;
/// past it, [`ErrorCode::LimitExceeded`].
///
/// # Errors
///
/// Those of `task`, [`ErrorCode::LimitExceeded`] where it takes more work than `checks` has left.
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

/// What `task` gives, the work it takes in `job` beside the job's.
///
/// That work is up to the most a render gets, as a render reading a whole ramp may take it, and to
/// what the save's pool has left, taken from it first and what is left given back; within work
/// entries share, from that (8.7.4.5.3).
///
/// # Errors
///
/// Those of `task`.
pub(super) fn granted<T, F>(job: &Job<'_>, task: F) -> Result<T, PdfError>
where
    F: FnOnce() -> Result<T, PdfError>,
{
    if job.sharing.get() {
        return task();
    }
    let most = work_limit(job.objects, u64::MAX);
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
