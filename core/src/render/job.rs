//! What one render shares: its limits, work, warnings and cancellation.

use alloc::rc::Rc;
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};

use crate::overlay::{Overlay, Reading};
use crate::progress::Progress;
use crate::render::data::Known;
use crate::render::geometry::{Area, Matrix};
use crate::render::lent::Lent;
use crate::render::plane::Planes;
use crate::rendering::RenderUsage;
use crate::store::{Bounds, CACHES, Objects, Pacing};
#[cfg(feature = "work-count")]
use crate::work;
use crate::{ErrorCode, PdfError};

/// Bytes the planes of a band take.
pub(crate) const BAND: u64 = 0x50_0000;

/// The most rows of a band.
pub(crate) const BAND_ROWS: u64 = 1024;

/// The most lengths of a dash array, which each saved state may keep its own of.
pub(crate) const DASHES: usize = 64;

/// The deviation of a content or `CMap` string or name longer than [`OPERANDS_HELD`].
pub(crate) const LONG: &str = "a string or name is longer than this implementation keeps";

/// How deep content nests.
///
/// A form counts one; a tile, a soft mask and a Type 3 glyph two and a
/// pattern's soft mask three, by the stack they take, measured to fit WebAssembly's 1 MiB and
/// Python's 512 KiB threads.
pub(crate) const NESTING: u8 = 32;

/// Work of nested content opened or a tile replayed.
pub(crate) const NESTING_WORK: u64 = 1024;

/// The most operands before an operator.
pub(crate) const OPERANDS: usize = 64;

/// The most bytes of one operator's operands.
pub(crate) const OPERANDS_HELD: usize = 0x10_0000;

/// Work of an operator.
pub(crate) const OPERATOR_WORK: u64 = 64;

/// Work of each pixel output: cleared, laid over white and encoded.
pub(crate) const OUTPUT_WORK: u64 = 4;

/// Work of an object resolved.
pub(crate) const RESOLVE_WORK: u64 = 1024;

/// The most saved graphics states of one stream.
pub(crate) const SAVED: usize = 4096;

/// The most decoded bytes of a stream cached.
pub(crate) const STREAM: u64 = 0x1_0000;

/// The bytes the cache of streams holds.
pub(crate) const STREAMS: usize = 0x8_0000;

/// Work of a warning: looking it up among those recorded.
const WARN_WORK: u64 = 8;

/// Work a render gets whatever its size.
const WORK_BASE: u64 = 0x100_0000;

/// Work per byte of the decoded limit.
const WORK_FACTOR: u64 = 16;

/// The most work the decoded limit gives: about 3.4 s at 5 ns a unit.
const WORK_MOST: u64 = 0x2800_0000;

/// Work per pixel of the image: a turned scan of 25 megapixels in RGB takes up to 2.6 G.
const WORK_PIXEL: u64 = 80;

/// The most pixels that add work, so that a page's size does not lift the ceiling.
const WORK_PIXELS: u64 = 25_000_000;

/// Work between two checks of progress and staleness.
pub(crate) const WORK_STEP: u64 = 0x100_0000;

/// What one render shares.
pub(crate) struct Job<'doc> {
    /// The pixels of this pass: the page, then each band.
    pub area: Area,
    /// A content stream ended at damage since this was last cleared.
    pub damaged: Cell<bool>,
    /// The map from default user space to pixels.
    pub device: Matrix,
    /// The small objects resolved.
    pub known: RefCell<Known>,
    /// What caches lent, alive: all that is held counts against the decoded limit at once.
    pub lent: RefCell<Lent<'doc>>,
    /// The source's objects.
    pub objects: Objects<'doc>,
    /// The document as it was when the render began.
    pub overlay: Reading,
    /// How progress is reported, which reads of streams check too.
    pub pace: &'doc Pace<'doc>,
    /// The whole image's pixels.
    pub page: Area,
    /// The planes of this pass.
    pub planes: Planes,
    /// A warning failed the render, under strict; nothing tolerates that.
    pub refused: Cell<bool>,
    /// Whether work comes from a dictionary's shared pool, which no grant adds to.
    pub sharing: Cell<bool>,
    /// What the rendering is for.
    pub usage: RenderUsage,
    /// The work left, which the reads and decoding of objects and streams take from too.
    pub work: &'doc Cell<u64>,
}

impl Job<'_> {
    /// The error of a resource past a limit of this implementation: [`ErrorCode::LimitExceeded`]
    /// under strict, else [`ErrorCode::Malformed`], so that it is warned and skipped.
    pub(crate) fn capped(&self) -> PdfError {
        if self.objects.strict() {
            self.limit()
        } else {
            self.objects.malformed()
        }
    }

    /// Fails unless `bytes` more fit within the decoded limit beside all that is held; ask before
    /// allocating what is held whole.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] if `bytes` do not fit, else as [`Self::spend`]: [`ErrorCode::LimitExceeded`] once work runs out, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(crate) fn fits(&self, bytes: u64) -> Result<(), PdfError> {
        self.reserve(bytes)?;
        let before = self.room_bytes();
        let fitted = self.lent.borrow_mut().within(self, bytes, before.0);
        self.free(before)?;
        fitted
    }

    /// Tells reads the room beside all held: `most`, less what is alive, plus what the save's
    /// changes let go of since they held `held`.
    ///
    /// # Errors
    ///
    /// As [`Self::spend`]: [`ErrorCode::LimitExceeded`] once work runs out, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn free(&self, (most, held): (u64, u64)) -> Result<(), PdfError> {
        if self.objects.wants_room() {
            // An object stream was refused for room: what is kept for reuse gives way.
            self.lent.borrow_mut().give_way(self)?;
        }
        let limit = most.saturating_add(held.saturating_sub(self.objects.holding()));
        // Recounted when little seems free, so that what was given up is free again.
        let room = self.lent.borrow_mut().room(self, (CACHES, limit))?;
        self.objects.set_room(room);
        Ok(())
    }

    /// Has every cache kept for reuse give way, so that a read the free room stopped may be tried
    /// again.
    ///
    /// # Errors
    ///
    /// As [`Self::spend`]: [`ErrorCode::LimitExceeded`] once work runs out, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(crate) fn give_way(&self) -> Result<(), PdfError> {
        let before = self.room_bytes();
        self.lent.borrow_mut().give_way(self)?;
        self.free(before)
    }

    /// Counts `item` of `size` bytes as alive, with all else held, within the decoded limit and
    /// the caches.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] if `size` does not fit, else as [`Self::spend`]: [`ErrorCode::LimitExceeded`] once work runs out, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(crate) fn lend<T>(&self, item: &Rc<T>, size: u64) -> Result<(), PdfError>
    where
        T: ?Sized + 'static,
    {
        let before = self.room_bytes();
        let added = self.lent.borrow_mut().add(self, item, (size, before.0));
        self.free(before)?;
        added
    }

    /// An [`ErrorCode::LimitExceeded`] error.
    pub(crate) fn limit(&self) -> PdfError {
        PdfError::new(ErrorCode::LimitExceeded, self.objects.operation())
    }

    /// Recounts what is held, as something held was given up, and tells reads the room.
    ///
    /// # Errors
    ///
    /// As [`Self::spend`]: [`ErrorCode::LimitExceeded`] once work runs out, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(crate) fn recount(&self) -> Result<(), PdfError> {
        let before = self.room_bytes();
        self.lent.borrow_mut().recount(self)?;
        self.free(before)
    }

    /// Reports the rows finished, then checks that the document is unchanged.
    ///
    /// # Errors
    ///
    /// As [`Pace::report`]: [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(crate) fn report(&self) -> Result<(), PdfError> {
        self.pace.report()
    }

    /// Fails unless `bytes` are within the decoded limit; ask before each allocation the file
    /// sizes.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] if `bytes` pass the decoded limit.
    pub(crate) fn reserve(&self, bytes: u64) -> Result<(), PdfError> {
        if bytes > self.objects.decoded_limit() {
            Err(self.limit())
        } else {
            Ok(())
        }
    }

    /// What all held may take, as [`Objects::spare`] tells, and the save's holdings.
    fn room_bytes(&self) -> (u64, u64) {
        (self.objects.spare(), self.objects.holding())
    }

    /// Takes `units` of work, at intervals reporting progress and checking staleness.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] once work runs out, else as [`Pace::check`]: [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(crate) fn spend(&self, units: u64) -> Result<(), PdfError> {
        let left = self
            .work
            .get()
            .checked_sub(units)
            .ok_or_else(|| self.limit())?;
        self.work.set(left);
        #[cfg(feature = "work-count")]
        work::charge(units);
        self.pace.check()
    }

    /// The value of `result`; [`ErrorCode::Malformed`] is a warning and `None`, every other error
    /// is passed on, and so is a warning's under strict.
    ///
    /// # Errors
    ///
    /// `result`'s error, except [`ErrorCode::Malformed`] outside strict; when it warns, as [`Self::warn`]: [`ErrorCode::Malformed`] under strict, [`ErrorCode::LimitExceeded`] once work runs out, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(crate) fn tolerate<T>(
        &self,
        result: Result<T, PdfError>,
        clause: &'static str,
        message: &'static str,
    ) -> Result<Option<T>, PdfError> {
        match result {
            Ok(found) => Ok(Some(found)),
            Err(error) if error.code() == ErrorCode::Malformed && !self.refused.get() => {
                self.warn(clause, message)?;
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// An [`ErrorCode::Unsupported`] error.
    pub(crate) fn unsupported(&self) -> PdfError {
        PdfError::new(ErrorCode::Unsupported, self.objects.operation())
    }

    /// Records the deviation `message` once a render; under strict it fails the render.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] under strict, else as [`Self::spend`]: [`ErrorCode::LimitExceeded`] once work runs out, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(crate) fn warn(&self, clause: &'static str, message: &'static str) -> Result<(), PdfError> {
        // Looked up whether recorded or not.
        self.spend(WARN_WORK)?;
        self.objects
            .deviation(clause, message, None, None)
            .inspect_err(|_error| self.refused.set(true))
    }
}

/// Progress and staleness, checked as work is taken.
pub(crate) struct Pace<'doc> {
    /// The work left at which progress and staleness are next checked.
    pub checkpoint: Cell<u64>,
    /// The rows finished.
    pub done: Cell<u64>,
    /// The image's rows, once known.
    pub height: Cell<u64>,
    /// The operation that reads, which errors name.
    pub operation: &'static str,
    /// The document as it was when the render began.
    pub overlay: Reading,
    /// The caller's callback.
    pub progress: Option<&'doc dyn Progress>,
    /// The work left.
    pub work: &'doc Cell<u64>,
}

impl<'run> Pace<'run> {
    /// Reports when the work left passed the checkpoint.
    ///
    /// # Errors
    ///
    /// As [`Self::report`]: [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(crate) fn check(&self) -> Result<(), PdfError> {
        let left = self.work.get();
        if left < self.checkpoint.get() {
            self.checkpoint.set(left.saturating_sub(WORK_STEP));
            self.report()?;
        }
        Ok(())
    }

    /// The pace of `operation` reading `overlay`'s objects doing at most `work` in `bounds`, told
    /// to `progress`.
    pub(crate) fn new(
        bounds: &'run Bounds,
        overlay: &Arc<Overlay>,
        progress: Option<&'run dyn Progress>,
        (work, operation): (u64, &'static str),
    ) -> Self {
        bounds.work.set(work);
        Self {
            checkpoint: Cell::new(work.saturating_sub(WORK_STEP)),
            done: Cell::new(0),
            height: Cell::new(0),
            operation,
            overlay: Reading::new(overlay),
            progress,
            work: &bounds.work,
        }
    }

    /// Reports the rows finished, then checks that the document is unchanged.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Cancelled`] if the callback stops the render, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn report(&self) -> Result<(), PdfError> {
        // A total of 0 while the image's rows are not yet known.
        if let Some(callback) = self.progress
            && !callback.update(self.done.get(), self.height.get())
        {
            return Err(PdfError::new(ErrorCode::Cancelled, self.operation));
        }
        self.overlay.fresh(self.operation)
    }
}

impl Pacing for Pace<'_> {
    fn pace(&self) -> Result<(), PdfError> {
        self.check()
    }
}

/// `work`, at most what the policy `objects` were opened with allows an operation.
#[cfg(feature = "work-count")]
pub(crate) fn allowed(objects: Objects<'_>, work: u64) -> u64 {
    work.min(objects.work_limit())
}

/// `work`, at most what the policy `objects` were opened with allows an operation.
#[cfg(not(feature = "work-count"))]
pub(crate) const fn allowed(objects: Objects<'_>, work: u64) -> u64 {
    let _: Objects<'_> = objects;
    work
}

/// The work of a render of `pixels` reading `objects`, under their decoded limit.
pub(crate) fn work_limit(objects: Objects<'_>, pixels: u64) -> u64 {
    let decoded = objects.decoded_limit();
    allowed(
        objects,
        WORK_BASE
            .saturating_add(decoded.saturating_mul(WORK_FACTOR))
            .min(WORK_MOST)
            .saturating_add(pixels.min(WORK_PIXELS).saturating_mul(WORK_PIXEL)),
    )
}
