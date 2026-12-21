//! Content rewritten grey: each operation that sets or paints colour, or names a resource named
//! again, written anew, the rest copied as read (ISO 32000-2:2020, 7.8.2, 8.6.8).

use alloc::rc::Rc;
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};
use core::mem;
use core::ops::ControlFlow;

use crate::PdfError;
use crate::crypto::sha2::sha256;
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::progress::Progress;
use crate::pull::Pull;
use crate::render::allocate;
use crate::render::colour::Intent;
use crate::render::data::{self, Category, Resolved, Scope};
use crate::render::fixed::Fixed;
use crate::render::geometry::{Area, Matrix};
use crate::render::interpret::content::{self, Ending, Joined, Operations, Track};
use crate::render::interpret::state::{self, Fill, Selected, State};
use crate::render::interpret::{self, Run, name_operand, paint, takes};
use crate::render::job::{self, Job};
use crate::render::optimize::counted;
use crate::render::optimize::gray::content::{
    Colours, Context, ENDED, Fate, Glyphs, Recall, Renaming, SHOWN, Saved,
};
use crate::render::optimize::gray::picture::{self, Inline};
use crate::render::optimize::gray::{chain_end, decimal, grey, readable, run_with};
use crate::render::optimize::resample::{Coding, Packed, SPOOL};
use crate::render::optimize::walk::{Begun, GLYPH_WORK, LONGEST, begins, procedural, stated};
use crate::store::Objects;
use crate::stream::{self, as_stored, staged};
use crate::syntax::{is_regular, is_white_space, write_name};
use crate::writer::{Body, CHUNK, Make, Rewrite, external, since, size};

/// The colour operators (8.6.8).
const COLOURING: [&[u8]; 12] = [
    b"cs", b"CS", b"g", b"G", b"k", b"K", b"rg", b"RG", b"sc", b"SC", b"scn", b"SCN",
];

/// The bytes read and not let go past which the oldest are, given or not: an operation of
/// [`LONGEST`] bytes and what the reader reads ahead of it.
const HELD: usize = 0x1_0400;

/// The bytes of the window kept before what was given is let go.
const KEPT: usize = 0x1_0000;

/// How inline images may be coded: deflated, the JPEG quality asked, and the rendering intent the
/// resources turn their named spaces grey with, where they do.
type Codings = (bool, Option<u8>, Option<Intent>);

/// What is written, a grey set held back with the white space after it until what follows tells
/// whether it is set again at once, and so dropped (8.6.8).
struct Greys<'out> {
    /// The grey held, stroking where so, and one white-space byte after it where any.
    held: RefCell<Option<(bool, Vec<u8>)>>,
    /// What is written next sets a grey, stroking where so.
    next: Cell<Option<bool>>,
    /// Where it goes.
    out: RefCell<Out<'out>>,
}

impl<'out> Greys<'out> {
    /// Writes what is held.
    ///
    /// # Errors
    ///
    /// Those of the writer it was made with.
    fn flush(&self) -> Result<(), PdfError> {
        match self.held.borrow_mut().take() {
            Some((_, kept)) => (*self.out.borrow_mut())(&kept),
            None => Ok(()),
        }
    }

    /// Writing to `out`.
    fn new(out: Out<'out>) -> Self {
        Self {
            held: RefCell::new(None),
            next: Cell::new(None),
            out: RefCell::new(out),
        }
    }

    /// Writes `bytes`, a grey set where [`Self::next`] tells.
    ///
    /// # Errors
    ///
    /// Those of the writer it was made with.
    fn put(&self, bytes: &[u8]) -> Result<(), PdfError> {
        let grey = self.next.take();
        let mut held = self.held.borrow_mut();
        if grey.is_none()
            && bytes.iter().copied().all(is_white_space)
            && let Some(&mut (_, ref mut kept)) = held.as_mut()
        {
            // One parts it as well as more (7.2.3).
            if !kept.last().copied().is_some_and(is_white_space) {
                kept.extend(bytes.first());
            }
            return Ok(());
        }
        let mut out = self.out.borrow_mut();
        match held.take() {
            Some((stroking, _)) if grey == Some(stroking) => {}
            Some((_, kept)) => (*out)(&kept)?,
            None => {}
        }
        match grey {
            Some(stroking) => *held = Some((stroking, bytes.to_vec())),
            None => (*out)(bytes)?,
        }
        Ok(())
    }
}

/// What sets the colours a content stream begins with that is still to come (8.6.5.6).
#[derive(Clone, Copy, Eq, PartialEq)]
enum Opening {
    /// Its caller, which they are converted as before its first operation, unwritten.
    Caller,
    /// Nothing.
    Done,
    /// What is written before its first operation but `d0` or `d1`.
    Written,
}

/// Where what is written goes.
type Out<'out> = &'out mut dyn FnMut(&[u8]) -> Result<(), PdfError>;

/// What turning a content stream grey gives.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Outcome {
    /// None of its data decodes: it stays as stored.
    Broken,
    /// Other content.
    Changed,
    /// The same content.
    Same,
}

/// Of the colours, the fill's then the stroke's, those the stream set itself as they are, and
/// those of the states it saved, the last last; those it begins with are its caller's (8.4.2).
#[derive(Default)]
struct Own {
    /// The greys an intent changes are written only before what paints with them, as in a page's
    /// only stream, which no other continues (7.8.2, 8.6.5.8).
    lazy: bool,
    /// Now.
    now: [bool; 2],
    /// Of the states saved.
    saved: Vec<[bool; 2]>,
    /// Those last written, where an intent since changed their grey.
    written: Option<[Fill; 2]>,
}

impl Own {
    /// The grey, as written, of the colour `state` strokes with where `stroking`, else fills
    /// with; none for no colour (8.6.8).
    fn painted(&self, state: &State, stroking: bool) -> Option<String> {
        let [fill, stroke] = match self.written {
            Some([ref fill, ref stroke]) => [fill, stroke],
            None => [&state.fill, &state.stroke],
        };
        solid(if stroking { stroke } else { fill })
    }

    /// A colour operator of `state` set the stroke's colour where `stroking`, else the fill's.
    fn set(&mut self, state: &State, stroking: bool) {
        let now = if stroking { &state.stroke } else { &state.fill };
        if let Some(slot) = self
            .written
            .as_mut()
            .and_then(|written| written.get_mut(usize::from(stroking)))
        {
            slot.clone_from(now);
        }
    }

    /// What sets the colours of `run` whose grey differs from that written; none where none
    /// (8.6.8).
    ///
    /// # Errors
    ///
    /// As [`regreyed`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn unwritten(&mut self, run: &Run<'_, '_>) -> Result<Option<Vec<u8>>, PdfError> {
        self.written
            .take()
            .map_or(Ok(None), |written| regreyed(run, &written))
    }
}

/// A content stream turned grey, the same bytes each time.
struct Recoloured<'run> {
    /// How its data is coded.
    coding: Coding,
    /// How it is drawn.
    context: Context,
    /// The data as stored.
    data: Data,
    /// Inline images may be deflated (7.4.4).
    deflates: bool,
    /// The filters undone.
    filters: Vec<(Vec<u8>, Object)>,
    /// The source's objects.
    objects: Objects<'run>,
    /// The changes.
    overlay: Arc<Overlay>,
    /// Told of progress, and may cancel.
    progress: Option<&'run dyn Progress>,
}

impl Recoloured<'_> {
    /// Writes it to `out`; what that gives.
    ///
    /// # Errors
    ///
    /// Those of `out`, else as [`joined`] and [`rewrite`](fn@rewrite): [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation under strict or for damaged data, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, the policy's objects or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn emit(
        &self,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<Outcome, PdfError> {
        let start = &self.context.start;
        if start.page.is_some() && start.fate != Fate::Rewritten {
            return Ok(if start.fate == Fate::Kept {
                Outcome::Same
            } else {
                Outcome::Changed
            });
        }
        let recalled = &self.context.recalled;
        let given = (self.objects, &self.overlay, self.progress);
        recalled.within(given, |job| {
            let scope = recalled.scope(job, &self.context.resources)?;
            recalled.spaced(|spaces| {
                run_with(job, scope, spaces, |run| {
                    let mut saved = Stack {
                        own: Vec::new(),
                        recall: Recall::new(
                            job,
                            &self.overlay,
                            (&self.context.recalled, self.context.font),
                        ),
                        under: start.saved.clone(),
                    };
                    saved
                        .recall
                        .colours(run, &start.colours)?
                        .onto(&mut run.state);
                    (run.depth, run.locked_color) = (start.depth, start.locked);
                    let codings = (self.deflates, self.context.quality, self.context.named);
                    let renames = &*self.context.renames;
                    if let Some(begun) = start.page.as_ref() {
                        return joined(run, (&mut saved, begun), out, (codings, renames));
                    }
                    let Some(opened) = readable(self.open(job))? else {
                        return Ok(Outcome::Broken);
                    };
                    rewrite(
                        run,
                        (&mut saved, start.form, start.glyph),
                        opened,
                        out,
                        (codings, renames),
                    )
                })
            })
        })
    }

    /// Its data, decoded.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged stream or filter parameters, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for a filter it cannot decode, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) through the job's paced objects.
    fn open<'job>(&self, job: &Job<'job>) -> Result<Box<dyn Pull + 'job>, PdfError> {
        let objects = job.objects;
        let stored = as_stored(objects, &self.data)?;
        Ok(staged(objects, &job.overlay, stored, self.filters.clone(), None)?.0)
    }
}

impl Make for Recoloured<'_> {
    fn write(&self, out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>) -> Result<(), PdfError> {
        if self.coding == Coding::Plain {
            return self.emit(out).map(|_outcome| ());
        }
        let mut packed = Packed::thorough(self.coding, out);
        let _outcome: Outcome = self.emit(&mut |bytes| packed.write(bytes))?;
        packed.finish()
    }
}

/// What replaces an operation.
enum Replaced {
    /// It, between these.
    Around(Vec<u8>, Vec<u8>),
    /// An inline image grey.
    Image(Box<Inline>),
    /// This content.
    Text(Vec<u8>),
}

/// A content stream rewritten grey: what lasts as long as it.
struct Rewriting<'rewrite, 'job, 'out> {
    /// How its inline images may be coded.
    codings: Codings,
    /// Where the operation read last begins.
    from: u64,
    /// It is a Type 3 glyph's, which begins with `d0` or `d1` (9.6.4).
    glyph: bool,
    /// What was read of Type 3 glyphs.
    glyphs: Glyphs,
    /// Where it goes.
    greys: &'rewrite Greys<'out>,
    /// What sets the colours it begins with that is still to come.
    opening: Opening,
    /// The operation read sets the colours content begins with before it.
    opens: bool,
    /// The place among the operations of the one read next.
    ordinal: usize,
    /// What that gives.
    outcome: Outcome,
    /// The colours its own operations set.
    own: Own,
    /// It is a page's, which an operation passed over changes where it lies in it.
    page: bool,
    /// How the resources are named again.
    renames: &'rewrite [Renaming],
    /// The saved states.
    saved: &'rewrite mut Stack<'job>,
    /// Where the stream's data begins and ends and the next begins.
    span: &'rewrite dyn Fn() -> [u64; 3],
    /// What was read.
    window: &'rewrite RefCell<Window>,
}

impl content::Walker for Rewriting<'_, '_, '_> {
    /// Whether it changes.
    type Stepped = Result<bool, PdfError>;

    fn operation(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut Operations<'_>,
        (name, operands): (&[u8], &[Object]),
    ) -> Self::Stepped {
        // After `d1`, which takes a glyph's colours away, its caller sets them (9.6.4).
        if self.glyph && name == b"d1" && operands.len() >= 6 {
            run.locked_color = true;
        }
        let ordinal = self.ordinal;
        let given = (
            name,
            operands,
            self.from,
            [ordinal, ordinal | SHOWN].map(|at| renamed(self.renames, at)),
        );
        self.ordinal = ordinal.saturating_add(1);
        let greys = self.greys;
        let reading = (&mut *operations, self.window, greys);
        let state = (
            &mut *self.saved,
            &mut self.glyphs,
            &mut self.own,
            self.codings,
            mem::take(&mut self.opens),
        );
        let mut put = |bytes: &[u8]| greys.put(bytes);
        operate(run, state, reading, given, self.span, &mut put)
    }

    fn read(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut Operations<'_>,
        read: content::Read,
    ) -> Result<ControlFlow<()>, PdfError> {
        let job = run.job;
        let Some(next) = job.tolerate(read, "7.8.2", content::UNREAD)? else {
            let [start, end, _] = (self.span)();
            let (at, to) = (operations.begun(), operations.input().position());
            let greys = self.greys;
            self.window
                .borrow_mut()
                .pass((at, to), [start, end], &mut |bytes| greys.put(bytes))?;
            // Left out where it lies in the page's stream.
            if self.page && at < end && start < to {
                self.outcome = Outcome::Changed;
            }
            return Ok(if to >= end {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            });
        };
        let Some(name) = next else {
            return Ok(ControlFlow::Break(()));
        };
        if self.opening == Opening::Caller {
            self.opening = Opening::Done;
            let _set: Option<Option<Vec<u8>>> =
                job.tolerate(opening(run), "8.6.5.6", content::UNRUN)?;
        }
        self.from = begins(operations, name.bytes());
        let [_, ending, _] = (self.span)();
        if self.from >= ending {
            return Ok(ControlFlow::Break(()));
        }
        // A glyph's colours are set after `d0` or `d1` (9.6.4).
        let metrics = self.glyph && matches!(name.bytes(), b"d0" | b"d1");
        self.opens = !metrics && self.opening == Opening::Written;
        if self.opens {
            self.opening = Opening::Done;
        }
        Ok(ControlFlow::Continue(()))
    }

    fn stepped(
        &mut self,
        _run: &mut Run<'_, '_>,
        operations: &mut Operations<'_>,
        _name: &[u8],
        stepped: Self::Stepped,
    ) -> Result<ControlFlow<()>, PdfError> {
        if stepped? {
            self.outcome = Outcome::Changed;
        }
        let [_, ended, _] = (self.span)();
        Ok(if operations.input().position() >= ended {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    }
}

/// A [`Tee`] shared, so that its data can be read on past the operations.
struct Shared<'run, 'doc, 'data>(Rc<RefCell<Tee<'run, 'doc, 'data>>>);

impl Pull for Shared<'_, '_, '_> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        self.0.borrow_mut().pull(buf)
    }
}

/// The states a rewrite saved, over those saved before it, which uses hold (8.4.2).
struct Stack<'job> {
    /// Those it saved, the last last.
    own: Vec<Colours>,
    /// What reads again those before.
    recall: Recall<'job>,
    /// Those before.
    under: Option<Rc<Saved>>,
}

impl Stack<'_> {
    /// The states saved.
    fn depth(&self) -> usize {
        self.own
            .len()
            .saturating_add(Saved::depth(self.under.as_ref()))
    }

    /// The colours saved last, taken off, read again on `run` where saved before the rewrite.
    ///
    /// # Errors
    ///
    /// As [`Recall::colours`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation or damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, the policy's objects or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn pop(&mut self, run: &mut Run<'_, '_>) -> Result<Option<Colours>, PdfError> {
        if let Some(found) = self.own.pop() {
            return Ok(Some(found));
        }
        match Saved::pop(&mut self.under) {
            Some(chosen) => self.recall.colours(run, &chosen).map(Some),
            None => Ok(None),
        }
    }
}

/// A stream's data read on, kept from where it was last given.
struct Tee<'run, 'doc, 'data> {
    /// The data.
    data: Box<dyn Pull + 'data>,
    /// Counts what is held whole.
    job: &'run Job<'doc>,
    /// What was read.
    window: Rc<RefCell<Window>>,
}

impl Pull for Tee<'_, '_, '_> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let count = self.data.pull(buf)?;
        self.window
            .borrow_mut()
            .take(self.job, buf.get(..count).unwrap_or_default())?;
        Ok(count)
    }
}

/// Bytes read and not yet given or let go.
#[derive(Default)]
struct Window {
    /// The bytes.
    bytes: Vec<u8>,
    /// The offset of the first byte neither given nor passed; where before `start`, those
    /// between were let go unread.
    given: u64,
    /// The last byte given is a regular character, which one written next would join (7.2.3).
    joined: bool,
    /// Counts the room of `bytes` held whole, till it shrinks again.
    lent: Option<Rc<()>>,
    /// The offset of the first of `bytes`.
    start: u64,
    /// Every byte read is held: an inline image's.
    whole: bool,
}

impl Window {
    /// Whether no byte was read.
    const fn empty(&self) -> bool {
        self.start == 0 && self.bytes.is_empty()
    }

    /// Gives the bytes not given up to offset `to` that lie in `span` to `out`, or where some
    /// before them were let go unread a line end for them, and lets them go.
    ///
    /// # Errors
    ///
    /// Those of `out`.
    fn give(
        &mut self,
        to: u64,
        span: [u64; 2],
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        let [first, end] = span;
        let (low, high) = (self.given.max(first), to.min(end).min(self.read()));
        if low < high {
            if self.given < self.start {
                // White space and comments, the renderer passes over (7.2.3, 7.2.4).
                out(b"\n")?;
                self.joined = false;
            } else {
                let bytes = self
                    .bytes
                    .get(self.place(low)..self.place(high))
                    .unwrap_or_default();
                out(bytes)?;
                self.joined = bytes.last().copied().is_some_and(is_regular);
            }
        }
        self.skip(to);
        Ok(())
    }

    /// Writes white space to `out` where what is written next would join the last byte given
    /// (7.2.3).
    ///
    /// # Errors
    ///
    /// Those of `out`.
    fn part(&mut self, out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>) -> Result<(), PdfError> {
        if mem::take(&mut self.joined) {
            out(b" ")?;
        }
        Ok(())
    }

    /// Leaves out the operation from offset `at` up to `to`, which the renderer passes over as
    /// malformed, giving what is before it in `span` (7.8.2).
    ///
    /// # Errors
    ///
    /// Those of `out`.
    fn pass(
        &mut self,
        (at, to): (u64, u64),
        span: [u64; 2],
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        self.give(at, span, out)?;
        // What follows its operator is no regular character, which joins nothing.
        self.skip(to);
        Ok(())
    }

    /// Where in `bytes` offset `at` is.
    fn place(&self, at: u64) -> usize {
        usize::try_from(at.saturating_sub(self.start))
            .unwrap_or(usize::MAX)
            .min(self.bytes.len())
    }

    /// The offset after the last byte read.
    fn read(&self) -> u64 {
        self.start.saturating_add(size(self.bytes.len()))
    }

    /// Writes with `write` to `out` what replaces an operation; what is written next joins it
    /// where it ends in a regular character (7.2.3).
    ///
    /// # Errors
    ///
    /// Those of `write`, which passes on those of `out`.
    fn replace<F>(
        &mut self,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
        write: F,
    ) -> Result<(), PdfError>
    where
        F: FnOnce(&mut dyn FnMut(&[u8]) -> Result<(), PdfError>) -> Result<(), PdfError>,
    {
        let mut last = None;
        let written = write(&mut |bytes: &[u8]| {
            if let Some(&byte) = bytes.last() {
                last = Some(byte);
            }
            out(bytes)
        });
        if let Some(byte) = last {
            self.joined = is_regular(byte);
        }
        written
    }

    /// Lets the bytes up to offset `to` go, not given.
    fn skip(&mut self, to: u64) {
        self.given = self.given.max(to.min(self.read()));
        let end = self.place(self.given);
        if end >= KEPT {
            drop(self.bytes.drain(..end));
            self.start = self.start.saturating_add(size(end));
        }
    }

    /// Takes in `fresh`, held whole and counted in `job` while [`Self::whole`], else the oldest
    /// let go past [`HELD`] bytes.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past the decoded limit or out of work, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn take(&mut self, job: &Job<'_>, fresh: &[u8]) -> Result<(), PdfError> {
        let length = self.bytes.len().saturating_add(fresh.len());
        if self.whole {
            job.reserve(size(length))?;
            let room = self.bytes.capacity();
            if length > room {
                // Counted, beside as much again the image's reader holds of it.
                let most = usize::try_from(job.objects.decoded_limit()).unwrap_or(usize::MAX);
                let grown = room.saturating_add(room >> 1).min(most).max(length);
                job.fits(size(grown).saturating_mul(2))?;
                let token = Rc::new(());
                job.lend(&token, size(grown))?;
                let extra = grown.saturating_sub(self.bytes.len());
                allocate::reserve(&mut self.bytes, extra, job.objects.operation())?;
                self.lent = Some(token);
            }
        }
        self.bytes.extend_from_slice(fresh);
        if !self.whole {
            if length > HELD.saturating_mul(2) {
                let cut = length.saturating_sub(HELD);
                drop(self.bytes.drain(..cut));
                self.start = self.start.saturating_add(size(cut));
            }
            if self.lent.take().is_some() {
                self.bytes.shrink_to(HELD.saturating_mul(2));
            }
        }
        Ok(())
    }
}

/// What replaces the colour operator `name` the stream runs, as `replaced`, stroking where
/// `stroking`, the grey it painted with `before` (8.4.2, 8.6.8).
///
/// Nothing for a grey written that the stream set and still paints with, which `own` tells and is
/// told of.
fn again(
    run: &Run<'_, '_>,
    (own, stroking): (&mut Own, bool),
    (name, before): (&[u8], Option<String>),
    replaced: Option<Replaced>,
) -> Option<Replaced> {
    let written = matches!(replaced, Some(Replaced::Text(ref text)) if !text.is_empty());
    // As it is, it sets the grey.
    let kept = replaced.is_none() && !run.locked_color && matches!(name, b"g" | b"G");
    let Some(slot) = own.now.get_mut(usize::from(stroking)) else {
        return replaced;
    };
    let set = mem::replace(slot, *slot || written || kept);
    let now = if stroking {
        &run.state.stroke
    } else {
        &run.state.fill
    };
    if set && written && before.is_some() && before == solid(now) {
        return Some(Replaced::Text(Vec::new()));
    }
    replaced
}

/// Writes the operation `name` of `operands` to `out` anew, as the renderer keeps it: no
/// comment, and of its operands those it keeps (7.2.4, 7.8.2).
///
/// # Errors
///
/// Those of `out`.
fn anew(
    operands: &[Object],
    name: &[u8],
    out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
) -> Result<(), PdfError> {
    let mut text = String::new();
    for operand in operands {
        operand.syntax(&mut text);
        text.push(' ');
    }
    if !text.is_empty() {
        out(text.as_bytes())?;
    }
    out(name)
}

/// What `work` makes on `run` from a state anew, with the resources of `scope` and colour not
/// locked; `run` is as before after (8.4.1).
///
/// # Errors
///
/// Those of `work`.
pub(super) fn aside<T, F>(run: &mut Run<'_, '_>, scope: Rc<Scope>, work: F) -> Result<T, PdfError>
where
    F: FnOnce(&mut Run<'_, '_>) -> Result<T, PdfError>,
{
    let fresh = State::new(Matrix::identity(), Area::default());
    let state = mem::replace(&mut run.state, fresh);
    let caller = mem::replace(&mut run.scope, scope);
    let locked = mem::replace(&mut run.locked_color, false);
    let made = work(run);
    (run.state, run.scope, run.locked_color) = (state, caller, locked);
    made
}

/// The content stream `entries` and `data` of `run` and `overlay` drawn in `context`, grey,
/// `changed` its entries grey; none where neither changes.
///
/// Deflated where smaller, from PDF 1.2, else coded with LZW where smaller (7.4.4).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(in crate::render::optimize::gray) fn change<'run>(
    run: &Rewrite<'run>,
    overlay: &Arc<Overlay>,
    (entries, changed): (&Dictionary, Option<Dictionary>),
    data: &Data,
    context: Context,
) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
    let keep = |found: Option<Dictionary>| Ok(found.map(|made| (made, Body::Kept(data.clone()))));
    // FlateDecode is PDF 1.2 (7.4.4).
    let allowed = since(run.version, 2);
    let given = (run.objects, run.progress, allowed);
    let Some(mut made) = made(given, overlay, (entries, data), context)? else {
        return keep(changed);
    };
    let coding = if allowed { Coding::Flate } else { Coding::Lzw };
    let objects = run.objects;
    let room = usize::try_from(objects.decoded_limit()).map_or(SPOOL, |limit| limit.min(SPOOL));
    let (mut plain, mut coded) = (0_u64, 0_u64);
    // Both held while they fit `room` together, the plain let go first.
    let bare = RefCell::new(Some(Vec::new()));
    let held = RefCell::new(Some(Vec::new()));
    let filled = |found: &RefCell<Option<Vec<u8>>>| found.borrow().as_ref().map_or(0, Vec::len);
    let fits = |more: usize| more <= room && objects.fits_room(size(more)).is_ok();
    let mut counted = |bytes: &[u8]| {
        coded = coded.saturating_add(size(bytes.len()));
        let more = filled(&held).saturating_add(bytes.len());
        if !fits(more.saturating_add(filled(&bare))) {
            *bare.borrow_mut() = None;
        }
        let mut kept = held.borrow_mut();
        *kept = kept.take().filter(|_| fits(more)).map(|mut found| {
            found.extend_from_slice(bytes);
            found
        });
        Ok(())
    };
    let mut packed = Packed::thorough(coding, &mut counted);
    let measured = made.emit(&mut |bytes| {
        plain = plain.saturating_add(size(bytes.len()));
        let more = filled(&bare).saturating_add(bytes.len());
        let mut kept = bare.borrow_mut();
        *kept = kept
            .take()
            .filter(|_| fits(more.saturating_add(filled(&held))))
            .map(|mut found| {
                found.extend_from_slice(bytes);
                found
            });
        drop(kept);
        packed.write(bytes)
    });
    if readable(measured)?.is_none_or(|outcome| outcome != Outcome::Changed) {
        return keep(changed);
    }
    packed.finish()?;
    drop(packed);
    if coded.saturating_add(coding.beside(0, (1, 8))) < plain {
        made.coding = coding;
    }
    let own = changed.unwrap_or_else(|| entries.clone());
    let mut written: Dictionary = own
        .into_iter()
        .filter(|pair| !matches!(pair.0.as_slice(), b"DL" | b"DecodeParms" | b"Filter"))
        .collect();
    if let Some(name) = made.coding.filter() {
        written.push((b"Filter".to_vec(), Object::Name(name.to_vec())));
    }
    let (kept, length) = if made.coding == Coding::Plain {
        (bare.into_inner(), plain)
    } else {
        (held.into_inner(), coded)
    };
    let body = kept.map_or_else(
        || Body::Made(length, Box::new(made)),
        |bytes| Body::Kept(Data::Bytes(Arc::from(bytes))),
    );
    Ok(Some((written, body)))
}

/// A colour operator `name` of `operands` run; what replaces it.
///
/// That is `g` or `G` of the grey of the colour set, for an uncoloured pattern its grey and name,
/// or in a space that paints nothing, which turns one of one component, one operand; nothing for
/// `sc`, `SC`, `scn` or `SCN` that the renderer refuses, whose operands a grey space might take;
/// none where it stays (8.6.6.4, 8.6.8, 8.7.3.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation or damaged object (for `sc`, `SC`, `scn` and `SCN` only under strict), [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(super) fn colour(
    run: &mut Run<'_, '_>,
    name: &[u8],
    operands: &[Object],
) -> Result<Option<Vec<u8>>, PdfError> {
    // Ignored where colour may not be given (8.7.3.3, 9.6.4).
    if run.locked_color {
        return Ok(None);
    }
    let set = paint::color(run, name, operands);
    if matches!(name, b"sc" | b"SC" | b"scn" | b"SCN") {
        let message = "an operator or its objects are malformed";
        if run.job.tolerate(set, "8.6.8", message)?.is_none() {
            return Ok(Some(Vec::new()));
        }
    } else {
        set?;
    }
    // `g` stays unless a default space maps it (8.6.5.6).
    if matches!(name, b"g" | b"G")
        && data::named(run.job, &run.scope, Category::ColorSpace, b"DefaultGray")?.is_none()
    {
        return Ok(None);
    }
    let stroking = side(name).unwrap_or_default();
    let state: &State = &run.state;
    let (fill, selected) = if stroking {
        (&state.stroke, &state.stroke_space)
    } else {
        (&state.fill, &state.fill_space)
    };
    let setting = if stroking { "G" } else { "g" };
    if matches!(*selected, Selected::Pattern(_)) && matches!(name, b"cs" | b"CS") {
        return Ok(None);
    }
    Ok(match *fill {
        Fill::Solid(found) => Some(format!("{} {setting}", decimal(grey(found))).into_bytes()),
        Fill::Pattern(ref found) => {
            let key = operands.last().and_then(data::name);
            match (found.color, key, operands.len() > 1) {
                (Some(tint), Some(pattern), true) => {
                    let mut text = decimal(grey(tint));
                    text.push(' ');
                    write_name(&mut text, pattern);
                    text.push(' ');
                    text.push_str(if stroking { "SCN" } else { "scn" });
                    Some(text.into_bytes())
                }
                _ => None,
            }
        }
        Fill::None
            if matches!(*selected, Selected::Space(_))
                && matches!(name, b"sc" | b"SC" | b"scn" | b"SCN") =>
        {
            let mut text = b"0 ".to_vec();
            text.extend_from_slice(name);
            Some(text)
        }
        Fill::None => None,
    })
}

/// The digest of what the content stream `entries` and `data` of `objects` and `overlay`
/// drawn in `context` becomes grey: of its data as stored where it stays.
///
/// It fails where references it meets never end (7.3.10). `progress` may cancel.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) for references that never end, past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(in crate::render::optimize::gray) fn digest(
    (objects, progress): (Objects<'_>, Option<&dyn Progress>),
    overlay: &Arc<Overlay>,
    (entries, data): (&Dictionary, &Data),
    context: Context,
) -> Result<[u8; 32], PdfError> {
    // Inline images plain, alike where deflated ones are.
    let Some(made) = made(
        (objects, progress, false),
        overlay,
        (entries, data),
        context,
    )?
    else {
        return Ok([0; 32]);
    };
    // Each block's digest chained, so that little is held.
    let (mut chained, mut block) = ([0_u8; 32], Vec::new());
    let fold = |gathered: &mut Vec<u8>, state: &mut [u8; 32]| {
        let mut joined = state.to_vec();
        joined.extend_from_slice(&sha256(gathered));
        *state = sha256(&joined);
        gathered.clear();
    };
    let emitted = made.emit(&mut |bytes| {
        block.extend_from_slice(bytes);
        if block.len() >= CHUNK {
            fold(&mut block, &mut chained);
        }
        Ok(())
    });
    let outcome = match emitted {
        Err(error) if error.is_unended() => return Err(error),
        other => readable(other)?,
    };
    match outcome {
        None | Some(Outcome::Broken) => return Ok([0; 32]),
        // Alike wherever it stays.
        Some(Outcome::Same) => return Ok([0xFF; 32]),
        Some(Outcome::Changed) => {}
    }
    fold(&mut block, &mut chained);
    Ok(chained)
}

/// [`Scope::chained`] of `pairs`.
///
/// # Errors
///
/// As [`chain_end`]: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn ends(job: &Job<'_>, pairs: &[(Vec<u8>, Object)]) -> Result<Vec<(ObjectId, usize)>, PdfError> {
    job.fits(size(pairs.len()).saturating_mul(ENDED))?;
    let mut found = Vec::with_capacity(pairs.len());
    for (at, pair) in pairs.iter().enumerate() {
        if let Some(end) = chain_end(job, &pair.1)? {
            found.push((end, at));
        }
    }
    // Held as counted.
    found.shrink_to_fit();
    let direct = |&(end, at): &(ObjectId, usize)| {
        let first = pairs.get(at).map(|pair| &pair.1);
        matches!(first, Some(&Object::Reference(given)) if given == end)
    };
    found.sort_unstable_by_key(|entry| {
        let (end, at) = *entry;
        (end.number, end.generation, !direct(entry), at)
    });
    Ok(found)
}

/// `Do` of `operands`, written with `written`, a state saved where `room`.
///
/// For a form whose resources give the colours still initial another grey, what sets that grey for
/// it alone: `q`, the `g` or `G` of each, the operation and `Q`; none where none does (8.6.5.6,
/// 8.10.1).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation or damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(in crate::render::optimize::gray) fn form(
    run: &mut Run<'_, '_>,
    (operands, written): (&[Object], &[Object]),
    room: bool,
) -> Result<Option<Vec<u8>>, PdfError> {
    let job = run.job;
    let initial = [&run.state.fill_space, &run.state.stroke_space]
        .map(|space| matches!(*space, Selected::Initial));
    if !room || initial == [false; 2] {
        return Ok(None);
    }
    let key = name_operand(job, operands, 0)?;
    let Some(found) = data::named(job, &run.scope, Category::XObject, key)? else {
        return Ok(None);
    };
    let kind = data::entry(job, found.value(), b"Subtype")?;
    let resources = data::entry(job, found.value(), b"Resources")?;
    if data::name(kind.value()) != Some(b"Form".as_slice())
        || matches!(*resources.value(), Object::Null)
        || resources.same(&run.scope.resources)
    {
        return Ok(None);
    }
    // Converted as the form begins, which changes only those initial.
    let caller = (run.state.clone(), Rc::clone(&run.scope));
    run.scope = Rc::new(Scope::new(resources));
    let set = opening(run);
    (run.state, run.scope) = caller;
    let Some(text) = set? else {
        return Ok(None);
    };
    let mut made = b"q\n".to_vec();
    made.extend_from_slice(&text);
    anew(written, b"Do", &mut |bytes| {
        made.extend_from_slice(bytes);
        Ok(())
    })?;
    made.extend_from_slice(b"\nQ");
    Ok(Some(made))
}

/// `gs` or `ri` of `operands` run as far as colour needs: the rendering intent it sets, which
/// converts the colours again (8.4.5, 8.6.5.8).
///
/// What follows it: the `g`, `G`, `scn` or `SCN` of each colour whose grey that changes, none where
/// none; and the colours before.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation or damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(in crate::render::optimize::gray) fn intent(
    run: &mut Run<'_, '_>,
    name: &[u8],
    operands: &[Object],
) -> Result<(Option<Vec<u8>>, [Fill; 2]), PdfError> {
    regreying(run, |set| {
        if name != b"gs" {
            return state::operator(set, &mut Vec::new(), name, operands);
        }
        let job = set.job;
        let key = name_operand(job, operands, 0)?;
        if let Some(found) = data::named(job, &set.scope, Category::ExtGState, key)? {
            // As the walk sets it.
            let font = stated(set, found.id(), data::stored(found.value(), b"Font"));
            let message = "a graphics state parameter is malformed";
            let _set: Option<()> = job.tolerate(font, "8.4.5", message)?;
            state::parameter(set, found.id(), b"RI", data::stored(found.value(), b"RI"))?;
        }
        Ok(())
    })
}

/// Runs a page's content from and up to where `begun` tells on `run`, its saved states in
/// `saved`, giving the stream `begun` places grey to `out`; what that gives.
///
/// Its inline images are coded as `codings` allow, the resources named again as `renames` tells.
/// The content is read as the renderer reads it, the stream's part of each operation copied, or
/// the replacement where it begins; where the content stops, the rest stays, so that it stops
/// there again (7.8.2).
///
/// # Errors
///
/// Those of `out`, else as [`operate`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation under strict or for damaged data, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, the policy's objects or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn joined(
    run: &mut Run<'_, '_>,
    (saved, begun): (&mut Stack<'_>, &Begun),
    out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    (codings, renames): (Codings, &[Renaming]),
) -> Result<Outcome, PdfError> {
    let job = run.job;
    let track = RefCell::new(Track::default());
    let count = begun.items.len();
    let reach = begun.through.map_or(count, |last| {
        last.max(begun.index).saturating_add(1).min(count)
    });
    let items = begun.items.get(begun.from..reach).unwrap_or_default();
    let parts = Box::new(Joined::tracked(job, (items, begun.skip), &track));
    let place = begun.index.saturating_sub(begun.from);
    let span = || {
        let read = track.borrow();
        let [start, end] = read.span(place);
        let [next, _] = read.span(place.saturating_add(1));
        [start, end, next]
    };
    let window = Rc::new(RefCell::new(Window::default()));
    let tee = Rc::new(RefCell::new(Tee {
        data: Box::new(Ending::new(job, parts)),
        job,
        window: Rc::clone(&window),
    }));
    // Boxed: the stack is small on WebAssembly.
    let mut operations = Box::new(Operations::new(Box::new(Shared(Rc::clone(&tee)))));
    let own = Own {
        lazy: begun.items.len() == 1,
        ..Own::default()
    };
    let greys = Greys::new(out);
    let mut rewriting = Rewriting {
        codings,
        from: 0,
        glyph: false,
        glyphs: Glyphs::new(),
        greys: &greys,
        opening: if begun.initial {
            Opening::Written
        } else {
            Opening::Done
        },
        opens: false,
        ordinal: begun.ops,
        outcome: Outcome::Same,
        own,
        page: true,
        renames,
        saved,
        span: &span,
        window: &window,
    };
    content::drive(run, &mut operations, &mut rewriting)?;
    let [start, end, _] = span();
    window
        .borrow_mut()
        .give(u64::MAX, [start, end], &mut |bytes| greys.put(bytes))?;
    greys.flush()?;
    Ok(rewriting.outcome)
}

/// The name the resources of `run` give `pattern` by: the first referring to it directly, else the
/// first whose references end at it; none where none does (7.3.10, 7.8.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn keyed(run: &Run<'_, '_>, pattern: &Resolved) -> Result<Option<Vec<u8>>, PdfError> {
    let Some(id) = pattern.id() else {
        return Ok(None);
    };
    let job = run.job;
    let listed = data::listed(job, &run.scope, Category::Pattern)?;
    let pairs = data::pairs(listed.value()).map_or(&[][..], Vec::as_slice);
    let ends = if let Some(known) = run.scope.chained.get() {
        known
    } else {
        let found = ends(job, pairs)?;
        run.scope.chained.get_or_init(|| found)
    };
    let key = |end: ObjectId| (end.number, end.generation);
    let at = ends.partition_point(|entry| key(entry.0) < key(id));
    Ok(ends
        .get(at)
        .filter(|entry| entry.0 == id)
        .and_then(|entry| pairs.get(entry.1))
        .map(|pair| pair.0.clone()))
}

/// The content stream `entries` and `data` of `objects` and `overlay` drawn in `context`, to
/// be turned grey, its inline images deflated where `deflates`.
///
/// None where its data is external or its filters cannot be read, and so stays (7.3.8.2).
/// `progress` may cancel.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn made<'run>(
    (objects, progress, deflates): (Objects<'run>, Option<&'run dyn Progress>, bool),
    overlay: &Arc<Overlay>,
    (entries, data): (&Dictionary, &Data),
    context: Context,
) -> Result<Option<Recoloured<'run>>, PdfError> {
    if external(objects, overlay, entries)? {
        return Ok(None);
    }
    let Some(filters) = readable(stream::filters(objects, overlay, entries))? else {
        return Ok(None);
    };
    Ok(Some(Recoloured {
        coding: Coding::Plain,
        context,
        data: data.clone(),
        deflates,
        filters,
        objects,
        overlay: Arc::clone(overlay),
        progress,
    }))
}

/// `replaced`, what replaces the operation `name`; where none, it written with `written`, where
/// given, as it names a resource again.
///
/// # Errors
///
/// Never: it writes only to memory.
fn named(
    replaced: Option<Replaced>,
    (name, written): (&[u8], Option<&[Object]>),
) -> Result<Option<Replaced>, PdfError> {
    let (None, Some(again)) = (replaced.as_ref(), written) else {
        return Ok(replaced);
    };
    let mut text = Vec::new();
    anew(again, name, &mut |bytes| {
        text.extend_from_slice(bytes);
        Ok(())
    })?;
    Ok(Some(Replaced::Text(text)))
}

/// `operands` of `name` with the resource they name named `key`: the last of `scn` and `SCN`, else
/// the first taken (7.8.3, 8.6.8).
fn named_again(name: &[u8], operands: &[Object], key: &[u8]) -> Vec<Object> {
    let mut made = operands.to_vec();
    let at = if matches!(name, b"scn" | b"SCN") {
        made.len().checked_sub(1)
    } else {
        interpret::arity(name).and_then(|count| made.len().checked_sub(count))
    };
    if let Some(slot) = at.and_then(|found| made.get_mut(found))
        && matches!(*slot, Object::Name(_))
    {
        *slot = Object::Name(key.to_vec());
    }
    made
}

/// `value` written as a number that reads back as it (7.3.3).
fn number(value: Fixed) -> String {
    // Ten places tell apart values 2 to the -32 apart.
    const PLACES: u128 = 10_000_000_000;
    let bits = value.bits();
    let scaled = u128::from(bits.unsigned_abs())
        .saturating_mul(PLACES)
        .saturating_add(0x8000_0000)
        >> 32_u32;
    let whole = scaled.checked_div(PLACES).unwrap_or_default();
    let part = scaled.checked_rem(PLACES).unwrap_or_default();
    let sign = if bits < 0 { "-" } else { "" };
    let text = format!("{sign}{whole}.{part:010}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// Content begins: its colours converted again, as the renderer converts them there, which a
/// default space may change (8.6.5.6); the `g` or `G` of each whose grey that changes, none
/// where none.
///
/// # Errors
///
/// As [`paint::retint`] and [`regreyed`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation or damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(in crate::render::optimize::gray) fn opening(
    run: &mut Run<'_, '_>,
) -> Result<Option<Vec<u8>>, PdfError> {
    regreying(run, paint::retint).map(|(text, _before)| text)
}

/// Runs the operation `name` of `operands`, begun at offset `from`, read by `operations`; whether
/// that changes it.
///
/// It is given grey to `out` from `window` as far as it lies in the stream `span` gives where its
/// data begins and ends and the next begins, the resource it names by `renamed` where given, its
/// inline images coded as `codings` allow, the colours content begins with set before it where
/// `first`, what was read of Type 3 glyphs in `glyphs`. One longer than [`LONGEST`] is written
/// anew (7.8.2).
///
/// # Errors
///
/// Those of `out`, else as [`step`] and writing an inline image: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation under strict or for damaged data, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, the policy's objects or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn operate(
    run: &mut Run<'_, '_>,
    (saved, glyphs, own, codings, first): (&mut Stack<'_>, &mut Glyphs, &mut Own, Codings, bool),
    (operations, window, greys): (&mut Operations<'_>, &RefCell<Window>, &Greys<'_>),
    (name, operands, from, renamed): (&[u8], &[Object], u64, [Option<&Renaming>; 2]),
    span: &dyn Fn() -> [u64; 3],
    out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
) -> Result<bool, PdfError> {
    let job = run.job;
    let message = content::UNRUN;
    let mut set = if first {
        job.tolerate(opening(run), "8.6.5.6", message)?.flatten()
    } else {
        None
    };
    let unwritten = if uses(name) {
        own.unwritten(run)
    } else {
        Ok(None)
    };
    if let Some(text) = job.tolerate(unwritten, "8.6.5.8", message)?.flatten() {
        set.get_or_insert_default().extend_from_slice(&text);
    }
    let inline = name == b"BI";
    // It may stay as it is.
    window.borrow_mut().whole = inline;
    let stroking = side(name);
    let painted = stroking.and_then(|found| own.painted(&run.state, found));
    let [listed, shown] = renamed;
    let written = listed.map(|found| named_again(name, operands, &found.name));
    let stepped = step(
        run,
        (saved, glyphs, own, codings),
        operations,
        (name, operands, written.as_deref()),
    );
    // As the renderer takes it: one short of operands it passes over (7.8.2).
    let ran = stepped.is_ok() && takes(name, operands).is_some();
    let tolerated = job.tolerate(stepped, "7.8.2", message)?.flatten();
    let after = operations.input().position();
    let [start, end, next] = span();
    let mut held = window.borrow_mut();
    held.whole = false;
    let mine = (start..end).contains(&from);
    let painting = match stroking {
        Some(found) if mine && ran => again(run, (own, found), (name, painted), tolerated),
        Some(_) | None => tolerated,
    };
    let named = named(painting, (name, written.as_deref().filter(|_| ran)))?;
    let replaced = refont(named, shown.filter(|_| ran));
    held.give(from, [start, end], out)?;
    if mine && let Some(text) = set.as_ref() {
        held.part(out)?;
        held.replace(out, |put| put(text))?;
    }
    // An inline image across streams stays as it is.
    let within = start <= from && after <= next;
    let made = replaced.filter(|found| within || !matches!(*found, Replaced::Image(_)));
    let short = after.saturating_sub(from) <= LONGEST;
    if made.is_none() && (inline || short) {
        // A grey it sets, copied.
        let sets = mine && ran && after <= end && !run.locked_color;
        let grey = sets && name.eq_ignore_ascii_case(b"g");
        greys.next.set(grey.then_some(name == b"G"));
        held.give(after, [start, end], out)?;
        greys.next.set(None);
        return Ok(mine && set.is_some());
    }
    if let Some(Replaced::Around(before, behind)) = made {
        if mine {
            held.part(out)?;
            held.replace(out, |put| put(&before))?;
        }
        if within && short {
            held.give(after, [start, end], out)?;
        } else {
            if mine {
                held.part(out)?;
                held.replace(out, |put| anew(operands, name, put))?;
            }
            held.skip(after);
        }
        if mine {
            held.replace(out, |put| put(&behind))?;
        }
        return Ok(from < end && start < after);
    }
    // Written anew, it changes the stream only where it crosses an end.
    let crossing = made.is_some() || from < start || after > end;
    let changes = (mine && set.is_some()) || (from < end && start < after && crossing);
    if mine {
        // Nothing written needs no white space before it.
        if !matches!(made, Some(Replaced::Text(ref text)) if text.is_empty()) {
            held.part(out)?;
        }
        match made {
            Some(Replaced::Image(image)) => held.replace(out, |put| image.write(run, put))?,
            Some(Replaced::Text(text)) => {
                let last = text.last().copied();
                let sets = COLOURING.contains(&name) && matches!(last, Some(b'g' | b'G'));
                greys.next.set(sets.then_some(last == Some(b'G')));
                held.replace(out, |put| put(&text))?;
                greys.next.set(None);
            }
            Some(Replaced::Around(..)) | None => {
                held.replace(out, |put| anew(operands, name, put))?;
            }
        }
    }
    held.skip(after);
    Ok(changes)
}

/// `replaced` between setting the font `shown` names again and its own, at the size it shows at
/// (9.3.1, 9.6.4).
fn refont(replaced: Option<Replaced>, shown: Option<&Renaming>) -> Option<Replaced> {
    let Some(found) = shown else {
        return replaced;
    };
    let size = number(found.size);
    let set = |font: &[u8]| {
        let mut text = String::from("\n");
        write_name(&mut text, font);
        text.push(' ');
        text.push_str(&size);
        text.push_str(" Tf\n");
        text.into_bytes()
    };
    let (mut before, mut behind) = (set(&found.name), set(&found.own));
    match replaced {
        Some(Replaced::Around(ahead, back)) => {
            before.extend_from_slice(&ahead);
            let mut after = back;
            after.append(&mut behind);
            Some(Replaced::Around(before, after))
        }
        Some(Replaced::Text(text)) => {
            before.extend_from_slice(&text);
            before.append(&mut behind);
            Some(Replaced::Text(before))
        }
        None => Some(Replaced::Around(before, behind)),
        other @ Some(Replaced::Image(_)) => other,
    }
}

/// What sets the colours of `run` that paint another grey than `before`, the fill's and the
/// stroke's (8.6.8, 8.7.3.3).
///
/// That is `g` or `G`, for an uncoloured pattern its grey and name and `scn` or `SCN`; none where
/// none does.
///
/// # Errors
///
/// As [`keyed`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn regreyed(run: &Run<'_, '_>, before: &[Fill; 2]) -> Result<Option<Vec<u8>>, PdfError> {
    let state = &run.state;
    let mut text = String::new();
    let current = [(&state.fill, false), (&state.stroke, true)];
    for (earlier, (now, stroking)) in before.iter().zip(current) {
        let tone = toned(now).map(decimal);
        if tone == toned(earlier).map(decimal) {
            continue;
        }
        let Some(found) = tone else {
            continue;
        };
        let setting = match *now {
            Fill::Pattern(ref paint) => {
                let Some(key) = keyed(run, &paint.pattern)? else {
                    continue;
                };
                let mut named = String::new();
                write_name(&mut named, &key);
                format!("{named} {}", if stroking { "SCN" } else { "scn" })
            }
            Fill::None | Fill::Solid(_) => String::from(if stroking { "G" } else { "g" }),
        };
        text.push_str(&found);
        text.push(' ');
        text.push_str(&setting);
        text.push('\n');
    }
    Ok((!text.is_empty()).then(|| text.into_bytes()))
}

/// What `work` on `run` changes of its colours' greys, as [`regreyed`] tells, and the colours
/// before.
///
/// # Errors
///
/// Those of `work`, else as [`regreyed`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn regreying<F>(run: &mut Run<'_, '_>, work: F) -> Result<(Option<Vec<u8>>, [Fill; 2]), PdfError>
where
    F: FnOnce(&mut Run<'_, '_>) -> Result<(), PdfError>,
{
    let before = [run.state.fill.clone(), run.state.stroke.clone()];
    work(run)?;
    Ok((regreyed(run, &before)?, before))
}

/// The resource name `renames` gives the operation `ordinal` in turn; none where it keeps its own.
fn renamed(renames: &[Renaming], ordinal: usize) -> Option<&Renaming> {
    let at = renames
        .binary_search_by_key(&ordinal, |entry| entry.ordinal)
        .ok()?;
    renames.get(at)
}

/// `text`, which sets the pattern `old` by the colour operator `name`, setting `new` (8.6.8).
fn repatterned(text: Vec<u8>, (old, new): (&[u8], &[u8]), name: &[u8]) -> Vec<u8> {
    let ending = |key: &[u8]| {
        let mut found = String::new();
        write_name(&mut found, key);
        let mut bytes = found.into_bytes();
        bytes.push(b' ');
        bytes.extend_from_slice(name);
        bytes
    };
    let given = ending(old);
    let Some(kept) = text.strip_suffix(given.as_slice()) else {
        return text;
    };
    let mut made = kept.to_vec();
    made.extend_from_slice(&ending(new));
    made
}

/// Runs the content `data` on `run`, its saved states in `saved`, a form's where `form`, a
/// glyph's where `glyph`, giving it grey to `out`; what that gives.
///
/// Its inline images are coded as `codings` allow, the resources named again as `renames` tells,
/// without the operations the renderer passes over as malformed. Data that stops decoding ends
/// there, as the renderer ends it (7.8.2).
///
/// # Errors
///
/// Those of `out`, else as [`operate`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation under strict or for damaged data, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, the policy's objects or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn rewrite(
    run: &mut Run<'_, '_>,
    (saved, form, glyph): (&mut Stack<'_>, bool, bool),
    data: Box<dyn Pull + '_>,
    out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    (codings, renames): (Codings, &[Renaming]),
) -> Result<Outcome, PdfError> {
    let job = run.job;
    let earlier = job.damaged.replace(false);
    let window = Rc::new(RefCell::new(Window::default()));
    let tee = Tee {
        data: Box::new(Ending::new(job, data)),
        job,
        window: Rc::clone(&window),
    };
    // Boxed: the stack is small on WebAssembly.
    let mut operations = Box::new(Operations::new(Box::new(tee)));
    let whole = || [0, u64::MAX, u64::MAX];
    let greys = Greys::new(out);
    // A form's caller sets the colours it begins with, which are converted here unwritten.
    let mut rewriting = Rewriting {
        codings,
        from: 0,
        glyph,
        glyphs: Glyphs::new(),
        greys: &greys,
        opening: if form {
            Opening::Caller
        } else {
            Opening::Written
        },
        opens: false,
        ordinal: 0,
        outcome: Outcome::Same,
        own: Own::default(),
        page: false,
        renames,
        saved,
        span: &whole,
        window: &window,
    };
    content::drive(run, &mut operations, &mut rewriting)?;
    greys.flush()?;
    let mut held = window.borrow_mut();
    if job.damaged.replace(earlier) && held.empty() {
        return Ok(Outcome::Broken);
    }
    held.give(u64::MAX, [0, u64::MAX], &mut |bytes| greys.put(bytes))?;
    Ok(rewriting.outcome)
}

/// Whether `one` and `other` are the same object, or both none.
pub(in crate::render::optimize::gray) fn shared<T>(
    one: Option<&Rc<T>>,
    other: Option<&Rc<T>>,
) -> bool
where
    T: ?Sized,
{
    match (one, other) {
        (Some(left), Some(right)) => Rc::ptr_eq(left, right),
        (None, None) => true,
        (Some(_), None) | (None, Some(_)) => false,
    }
}

/// `name` of `operands` showing a `d1` glyph of a Type 3 font with resources of its own (9.6.4):
/// what sets its greys before it and `run`'s after, none where alike; `glyphs` holds those read.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation or damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, the policy's objects or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(in crate::render::optimize::gray) fn shown(
    run: &mut Run<'_, '_>,
    glyphs: &mut Glyphs,
    name: &[u8],
    operands: &[Object],
) -> Result<Option<[Vec<u8>; 2]>, PdfError> {
    let job = run.job;
    let Some(font) = run.state.text.font.as_ref().map(Rc::clone) else {
        return Ok(None);
    };
    let Some(procedures) = font.procedures() else {
        return Ok(None);
    };
    let Some(resources) = procedures
        .resources()
        .filter(|found| !found.same(&run.scope.resources))
        .cloned()
    else {
        return Ok(None);
    };
    // Converted as a glyph begins: only the colours still initial change (8.6.5.6).
    let before = [run.state.fill.clone(), run.state.stroke.clone()];
    let scope = mem::replace(&mut run.scope, Rc::new(Scope::new(resources)));
    let retinted = paint::retint(run);
    run.scope = scope;
    let set = retinted.and_then(|()| regreyed(run, &before));
    let [fill, stroke] = before;
    let after = [
        mem::replace(&mut run.state.fill, fill),
        mem::replace(&mut run.state.stroke, stroke),
    ];
    let Some(setting) = set? else {
        return Ok(None);
    };
    let strings: Vec<&[u8]> = if name == b"TJ" {
        operands
            .first()
            .and_then(data::items)
            .unwrap_or_default()
            .iter()
            .filter_map(data::text)
            .collect()
    } else {
        operands.last().and_then(data::text).into_iter().collect()
    };
    for bytes in strings {
        let mut rest = bytes;
        while !rest.is_empty() {
            job.spend(GLYPH_WORK)?;
            let Some(code) = font.next(job, rest)? else {
                break;
            };
            rest = rest.get(code.length.max(1)..).unwrap_or_default();
            if let Some(id) = procedures.stream(code.selector)
                && taken(run, glyphs, id)?
            {
                // On lines of their own, apart from what is around them.
                let mut ahead = b"\n".to_vec();
                ahead.extend_from_slice(&setting);
                let mut back = b"\n".to_vec();
                back.extend_from_slice(&regreyed(run, &after)?.unwrap_or_default());
                return Ok(Some([ahead, back]));
            }
        }
    }
    Ok(None)
}

/// Whether the colour operator `name` strokes; none for another operator (8.6.8).
pub(in crate::render::optimize::gray) fn side(name: &[u8]) -> Option<bool> {
    COLOURING
        .contains(&name)
        .then(|| name.first().is_some_and(u8::is_ascii_uppercase))
}

/// The grey, as written, of `paint` where a colour; none else (8.6.8).
fn solid(paint: &Fill) -> Option<String> {
    match *paint {
        Fill::Solid(found) => Some(decimal(grey(found))),
        Fill::None | Fill::Pattern(_) => None,
    }
}

/// Runs the operator `name` as far as colour needs; what replaces it, written with `written` for
/// `operands` where given, none where it stays.
///
/// The colours saved are in `saved`, what was read of Type 3 glyphs in `glyphs`; inline images are
/// coded as `codings` allow.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a malformed operation or damaged object, or past the states saved outside strict, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past them under strict, past a limit, the policy's objects or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for data it cannot decode, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn step(
    run: &mut Run<'_, '_>,
    (saved, glyphs, own, codings): (&mut Stack<'_>, &mut Glyphs, &mut Own, Codings),
    operations: &mut Operations<'_>,
    (name, operands, written): (&[u8], &[Object], Option<&[Object]>),
) -> Result<Option<Replaced>, PdfError> {
    let Some(given) = takes(name, operands) else {
        return Ok(None);
    };
    let from = operands.len().saturating_sub(given.len());
    let output = written.map_or(given, |found| found.get(from..).unwrap_or_default());
    match name {
        b"q" => {
            // As the renderer caps them (8.4.2).
            if saved.depth() >= job::SAVED >> run.depth.min(6) {
                return Err(run.job.capped());
            }
            saved.own.push(Colours::of(&run.state));
            own.saved.push(own.now);
            Ok(None)
        }
        b"Q" => {
            match saved.pop(run)? {
                Some(colours) => {
                    colours.onto(&mut run.state);
                    own.now = own.saved.pop().unwrap_or_default();
                    // Saved as written.
                    own.written = None;
                }
                None => run.job.warn("8.4.2", "Q without q")?,
            }
            Ok(None)
        }
        b"gs" | b"ri" => {
            let (set, before) = intent(run, name, given)?;
            let Some(after) = set else {
                return Ok(None);
            };
            if own.lazy {
                // What is written stays.
                if own.written.is_none() {
                    own.written = Some(before);
                }
                return Ok(None);
            }
            let mut text = Vec::new();
            anew(output, name, &mut |bytes| {
                text.extend_from_slice(bytes);
                Ok(())
            })?;
            text.push(b'\n');
            text.extend_from_slice(&after);
            Ok(Some(Replaced::Text(text)))
        }
        _ if let Some(stroking) = side(name) => {
            let made = colour(run, name, given)?.map(|text| {
                // A pattern named again.
                let key = |found: &[Object]| found.last().and_then(data::name).map(<[u8]>::to_vec);
                match (key(given), key(output)) {
                    (Some(old), Some(new)) if old != new => repatterned(text, (&old, &new), name),
                    _ => text,
                }
            });
            // Not where dropped.
            if made.as_ref().is_none_or(|text| !text.is_empty()) {
                own.set(&run.state, stroking);
            }
            Ok(made.map(Replaced::Text))
        }
        b"Do" => {
            let room = saved.depth() < job::SAVED >> run.depth.min(6);
            Ok(form(run, (given, output), room)?.map(Replaced::Text))
        }
        b"BI" => Ok(picture::inline(run, operations, codings)?
            .map(|found| Replaced::Image(Box::new(found)))),
        b"Tf" => {
            procedural(run, given)?;
            Ok(None)
        }
        b"'" | b"\"" | b"Tj" | b"TJ" => Ok(shown(run, glyphs, name, given)?
            .map(|[before, behind]| Replaced::Around(before, behind))),
        _ => Ok(None),
    }
}

/// Whether the glyph procedure `id` begins with `d1`, taking the colours away, as `glyphs`
/// holds once read; one that cannot be read does not (9.6.4).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, the policy's objects or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn taken(run: &mut Run<'_, '_>, glyphs: &mut Glyphs, id: ObjectId) -> Result<bool, PdfError> {
    if let Some(&known) = glyphs.get(&id.number) {
        return Ok(known);
    }
    let job = run.job;
    let read = data::resolved(job, Object::Reference(id)).and_then(|found| {
        if !matches!(*found.value(), Object::Stream(..)) {
            return Ok(false);
        }
        let opened = data::open(job, &mut run.caches.streams, &found)?;
        let first = content::read(job, opened).next(job, &mut Vec::new())?;
        Ok(first.is_some_and(|name| name.bytes() == b"d1"))
    });
    let begins = readable(read)?.unwrap_or(false);
    counted(job.objects, glyphs.len())?;
    let _before: Option<bool> = glyphs.insert(id.number, begins);
    Ok(begins)
}

/// The grey `fill` paints: for an uncoloured pattern its colour's; none for a coloured one, or
/// none.
fn toned(fill: &Fill) -> Option<u16> {
    match *fill {
        Fill::Pattern(ref paint) => paint.color.map(grey),
        Fill::Solid(found) => Some(grey(found)),
        Fill::None => None,
    }
}

/// Whether the colours must be set before the operator `name`, which may paint with them.
///
/// That is a path before it begins, as colour may not be set within it; `q`, which saves them (8.2,
/// 8.4.2, 8.9.6.2, 8.10.1, 9.3.6).
const fn uses(name: &[u8]) -> bool {
    matches!(
        name,
        b"m" | b"re" | b"BI" | b"Do" | b"Tj" | b"TJ" | b"'" | b"\"" | b"q"
    )
}
