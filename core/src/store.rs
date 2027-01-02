//! A document's shared state, and its objects read through it (ISO 32000-2:2020, 7.3.8, 7.3.10
//! and 7.5).

use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use alloc::rc::Rc;
use alloc::rc::Weak;
use alloc::sync::{self, Arc};
use core::cell::{Cell, OnceCell, RefCell};
use core::cmp::Ordering;
use core::fmt::{self, Debug, Formatter};
use core::marker::PhantomData;
use core::mem::take;
use core::ptr;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering as Atomic};
use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard, PoisonError, RwLock};

use crate::compliance::Deviation;
use crate::decryption::{self, Handler};
use crate::input::{self, BytesSourceOptions, Reads, Source};
#[cfg(feature = "rendering")]
use crate::limits::Spare;
use crate::limits::{Charge, Ledger, Policy, ResourcePolicy, mapped, reserved};
use crate::object_stream::{self, Sequences};
use crate::objects::{ObjectId, XrefEntry, XrefKind};
use crate::overlay::{Data, Object};
use crate::pull::Pull;
#[cfg(feature = "rendering")]
use crate::render::lent::Yield;
use crate::repair;
use crate::security::{Cipher, Encryption};
use crate::stream::{Feeder, decoder};
use crate::syntax::{At, Input, Keyword, Located, Reader, Token, Value, is_white_space};
#[cfg(feature = "work-count")]
use crate::work;
use crate::xref::{self, Damaged, TrailerAt};
use crate::xref_stream::Section;
use crate::{ErrorCode, PdfError, Version, parse_header};

std::thread_local! {
    /// How many [`Call`]s run on this thread, and the live caches with a limit they
    /// read.
    static CALLS: RefCell<(usize, Vec<sync::Weak<Cache>>)> = const { RefCell::new((0, Vec::new())) };
}

/// Bytes past a place where an object stream is read that what the store keeps of it must hold,
/// short of its end, for the read to use it: more than an object's reader fills at once.
const AHEAD: u64 = 0x1000;

/// Bytes caches may hold beyond the decoded limit, so that small entries do not count.
pub(crate) const CACHES: u64 = 0x20_0000;

/// The most bytes of one object stream a render keeps decoded.
const CONTAINER: usize = 0x10_0000;

/// The most bytes of object streams a render keeps decoded, and of what page lookups keep in the
/// store.
const CONTAINERS: usize = 0x40_0000;

/// Bytes charged for a held decoder of an object stream with one Flate filter or none: its window
/// and buffers.
const DECODER: usize = 0xC000;

/// The keyword after a stream's data (ISO 32000-2:2020, 7.3.8.1).
const ENDSTREAM: &[u8] = b"endstream";

/// The most entries of a dictionary whose keys are compared each with each.
const FEW: usize = 16;

/// Bytes charged for an entry of [`Bounds::ends`]: more than the 64-bit size of its key and value
/// in tree nodes partly full.
#[cfg(feature = "rendering")]
const FOLLOWED: u64 = 96;

/// Bytes in which the header must start (ISO 32000-2:2020, 7.5.2).
const HEADER_SEARCH: usize = 0x10_0000;

/// Bytes from its start a header is judged on, read past each step.
const HEADER_SPAN: usize = 1024;

/// Header starts judged per read.
const HEADER_STEP: usize = 0x1_0000;

/// Keys of the dictionary [`Store`] keeps, at most.
const KEYS: usize = 12;

/// Bytes of each key of the dictionary [`Store`] keeps, at most.
const KEY_BYTES: usize = 16;

/// The most object streams a render reads as outside renders it records.
const LAZY: usize = 4096;

/// The least of [`Objects::lookups_most`] within the decoded limit.
const LOOKUPS_LEAST: usize = 0x1_0000;

/// Bytes charged for an object read, beside its parts: the 64-bit size, in every language.
pub(crate) const OBJECT: u64 = 48;

/// The operation of [`Store::open`].
const OPEN: &str = "Document::open";

/// Bytes of each piece of an object stream kept decoded but the last.
const PIECE: usize = 0x1_0000;

/// Slots of the entries looked up.
const RECENT: usize = 4096;

/// Bytes scanned at a time for [`ENDSTREAM`].
const SCAN: usize = 4096;

/// Bytes charged for a slot holding bytes: the 64-bit size.
pub(crate) const SLOT: usize = 24;

/// Work of a token of an object read while work is bounded, beside its bytes'.
const TOKEN_WORK: u64 = 10;

/// The most object streams the store keeps decoded for page lookups.
const UNPACKED_STREAMS: usize = 64;

/// The most bytes the store keeps of an object stream from a member on, its members' places
/// included: each is decoded from the stream's start.
const WINDOW: usize = 0x4_0000;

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

/// What follows what the store keeps of an object stream.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum After {
    /// The end of the data decoded.
    End,
    /// A decoding failure.
    Failed,
    /// A failure past the decoded limit.
    Limit,
    /// More data.
    More,
}

/// What another read of an object stream does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Again {
    /// It raises no deviation.
    Silent,
    /// It may raise one.
    Warns,
}

/// What bounds one operation: its work, and each deviation recorded once.
#[derive(Default)]
pub(crate) struct Bounds {
    /// Object streams kept decoded: each read would decode them again from their start.
    pub containers: RefCell<Decoded>,
    /// In a save, the bytes the jobs around the one running hold, which its room leaves.
    #[cfg(feature = "rendering")]
    pub enclosing: Cell<u64>,
    /// In a save, where each reference followed leads; given up with the object streams kept
    /// (7.3.10).
    #[cfg(feature = "rendering")]
    pub ends: RefCell<BTreeMap<(u32, u16), Lead>>,
    /// The entries looked up, absent ones too, one a slot by number, where a lookup walked more
    /// than one section or decoded one: bands look them up again.
    pub entries: RefCell<Vec<Recent>>,
    /// Whether an object stream or a cross-reference section raised a deviation when read: kept,
    /// it raises none, read again it does.
    pub frayed: Cell<bool>,
    /// The bytes the object being read may still take.
    pub held: Cell<u64>,
    /// In a save, the bytes its changes hold from their walk to its end, beside what reads hold:
    /// the object streams kept and a job's room leave them.
    pub holding: Cell<u64>,
    /// In a save, the most bytes of object streams kept decoded, each as far as read; while a job
    /// counts its room, [`CACHES`] more in all, as a render's job keeps. A render's are
    /// [`CONTAINER`] and [`CONTAINERS`].
    pub kept: Option<usize>,
    /// The most bytes an object read took.
    #[cfg(feature = "rendering")]
    pub largest: Cell<u64>,
    /// Whether a [`Leads`] gives back what [`Self::ends`] holds, which is then charged to the
    /// memory budget.
    #[cfg(feature = "rendering")]
    pub leads: Cell<bool>,
    /// What it reckons while it looks a page's index up, as [`Objects::looking`].
    pub look: Cell<Option<Look>>,
    /// Where the store keeps the deviations this operation kept, in its warnings.
    pub noted: RefCell<Vec<usize>>,
    /// In a Gray save, the work its walk and conversions may still take beside their own; none
    /// elsewhere.
    #[cfg(feature = "rendering")]
    pub pooled: Cell<Option<u64>>,
    /// In a save, the work its reads of data a producer
    /// [charges](crate::overlay::Produce::charged) may still take, given at the first.
    pub produced: OnceCell<Cell<u64>>,
    /// The deviations raised, repeats too.
    pub raised: Cell<u64>,
    /// In page lookups, the object stream read last and the place read in it: what the store
    /// keeps of one too long to keep whole starts there.
    pub read: Cell<Option<(u32, u64)>>,
    /// In a save, what its changes keep for reuse, which gives way to any of its jobs short of
    /// room.
    #[cfg(feature = "rendering")]
    pub reused: RefCell<Option<Weak<dyn Yield>>>,
    /// The bytes free beside what the operation holds, where it counts them; see
    /// [`Objects::allow`].
    pub room: Cell<Option<u64>>,
    /// Whether reads are page lookups: they use what the store keeps decoded for them, and keep
    /// there the streams they read whole, as each would read them again.
    pub unpacking: bool,
    /// The deviations recorded.
    pub warned: RefCell<HashSet<Warned>>,
    /// The work left, which reads and decoding take from.
    pub work: Cell<u64>,
}

impl Bounds {
    /// The bytes [`Self::ends`] is charged as what the save's changes hold.
    #[cfg(feature = "rendering")]
    pub(crate) fn ends_bytes(&self) -> u64 {
        let count = self.ends.try_borrow().map_or(0, |ends| ends.len());
        u64::try_from(count)
            .unwrap_or(u64::MAX)
            .saturating_mul(FOLLOWED)
    }

    /// What the object being read under a decoded limit of `limit` may take more once the object
    /// streams kept, with the `lookups` bytes the store keeps, give way, with the room then free;
    /// none where they free nothing it may take.
    fn freeable(&self, limit: u64, lookups: impl FnOnce() -> usize) -> Option<(u64, u64)> {
        let room = self.room.get()?;
        let kept = self.containers.try_borrow().ok()?;
        let freed = kept.freeable().saturating_add(lookups());
        drop(kept);
        let grown = room.saturating_add(u64::try_from(freed).unwrap_or(u64::MAX));
        let more = share(limit, Some(grown)).saturating_sub(share(limit, Some(room)));
        (more > 0).then_some((more, grown))
    }

    /// The bounds of page lookups: unlimited work, unpacking.
    pub(crate) fn lookups() -> Self {
        Self {
            unpacking: true,
            work: Cell::new(u64::MAX),
            ..Self::default()
        }
    }

    /// The most bytes of object streams kept decoded in all: in a save, beside what its changes
    /// hold.
    fn most_kept(&self) -> usize {
        self.kept.map_or(CONTAINERS, |most| {
            let free =
                most.saturating_sub(usize::try_from(self.holding.get()).unwrap_or(usize::MAX));
            if self.room.get().is_some() {
                free.saturating_add(usize::try_from(CACHES).unwrap_or(usize::MAX))
            } else {
                free
            }
        })
    }

    /// Keeps the room, and what the object being read under a decoded limit of `limit` may still
    /// take, in step with the object streams kept, which went from `before` to `after` bytes.
    fn moved(&self, (before, after): (usize, usize), limit: u64) {
        let Some(room) = self.room.get() else {
            return;
        };
        let bytes = |count: usize| u64::try_from(count).unwrap_or(u64::MAX);
        let now = room
            .saturating_add(bytes(before))
            .saturating_sub(bytes(after));
        let (was, is) = (share(limit, Some(room)), share(limit, Some(now)));
        self.held
            .set(self.held.get().saturating_add(is).saturating_sub(was));
        self.room.set(Some(now));
    }

    /// Counts `bytes` as what the save's changes hold from now on: the room follows, and the
    /// object streams kept give way beyond what may then be kept.
    #[cfg(feature = "rendering")]
    pub(crate) fn set_holding(&self, bytes: u64) {
        let before = self.holding.replace(bytes);
        if let Some(room) = self.room.get() {
            self.room
                .set(Some(room.saturating_add(before).saturating_sub(bytes)));
        }
        self.settle();
    }

    /// Has the object streams kept give way beyond what may be kept now, the room gaining what
    /// they free.
    #[cfg(feature = "rendering")]
    fn settle(&self) {
        let Ok(mut kept) = self.containers.try_borrow_mut() else {
            return;
        };
        let before = kept.bytes;
        kept.evict(None, self.most_kept());
        let freed = before.saturating_sub(kept.bytes);
        drop(kept);
        if let Some(room) = self.room.get() {
            self.room.set(Some(
                room.saturating_add(u64::try_from(freed).unwrap_or(u64::MAX)),
            ));
        }
    }
}

/// What the store keeps between calls to save rereading, and what counts against its limit.
#[derive(Debug)]
struct Cache {
    /// The threads whose [`Call`] reads it, where it has a limit: until none does, it keeps as much
    /// as without one.
    calls: AtomicUsize,
    /// Bytes of what form fields share, as [`Counted`] counts them.
    fields: AtomicUsize,
    /// The policy's cache limit.
    limit: Option<usize>,
    /// The object streams page lookups read, the last used last, as [`Objects::keep_unpacked`]
    /// keeps them: each would decode them again.
    streams: Mutex<VecDeque<Arc<Unpacked>>>,
}

impl Cache {
    /// Has the [`Call`] running on this thread, if one does, read it.
    fn enter(self: &Arc<Self>) {
        if self.limit.is_none() {
            return;
        }
        // Fails only while the thread ends: kept within the limit then.
        let _entered = CALLS.try_with(|calls| {
            let (running, ref mut caches) = *calls.borrow_mut();
            let known = |cache: &sync::Weak<Self>| ptr::eq(cache.as_ptr(), Arc::as_ptr(self));
            if running > 0 && !caches.iter().any(known) {
                let _before = self.calls.fetch_add(1, Atomic::Relaxed);
                caches.retain(|cache| cache.strong_count() > 0);
                caches.push(Arc::downgrade(self));
            }
        });
    }

    /// Has the object streams give way, the first used first, until they fit in `most` bytes,
    /// [`Self::room`] and [`UNPACKED_STREAMS`] streams.
    fn fit(&self, most: usize) {
        let mut streams = self.streams();
        let room = most.min(self.room());
        let mut total = unpacked_sum(&streams);
        while total > room || streams.len() > UNPACKED_STREAMS {
            let Some(gone) = streams.pop_front() else {
                break;
            };
            total = total.saturating_sub(unpacked_bytes(gone.data.len(), gone.members.len()));
        }
        drop(streams);
    }

    /// Nothing, under `policy`'s cache limit.
    fn new(policy: &Policy) -> Arc<Self> {
        Arc::new(Self {
            calls: AtomicUsize::new(0),
            fields: AtomicUsize::new(0),
            limit: policy
                .cache_limit()
                .map(|limit| usize::try_from(limit).unwrap_or(usize::MAX)),
            streams: Mutex::default(),
        })
    }

    /// The bytes its limit leaves object streams now.
    fn room(&self) -> usize {
        match self.limit {
            Some(limit) if self.calls.load(Atomic::Relaxed) == 0 => {
                limit.saturating_sub(self.fields.load(Atomic::Relaxed))
            }
            Some(_) | None => usize::MAX,
        }
    }

    /// The object streams, locked.
    fn streams(&self) -> MutexGuard<'_, VecDeque<Arc<Unpacked>>> {
        self.streams.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A call running on this thread: once the outermost is dropped, the caches read keep what their
/// limits allow.
pub(crate) struct Call(PhantomData<*const ()>);

impl Default for Call {
    fn default() -> Self {
        let _begun = CALLS.try_with(|calls| {
            let running = &mut calls.borrow_mut().0;
            *running = running.saturating_add(1);
        });
        Self(PhantomData)
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        let ended = CALLS.try_with(|calls| {
            let (ref mut running, ref mut caches) = *calls.borrow_mut();
            *running = running.saturating_sub(1);
            if *running == 0 {
                take(caches)
            } else {
                Vec::new()
            }
        });
        for cache in ended
            .unwrap_or_default()
            .iter()
            .filter_map(sync::Weak::upgrade)
        {
            if cache.calls.fetch_sub(1, Atomic::Relaxed) == 1 {
                cache.fit(usize::MAX);
            }
        }
    }
}

/// An object stream kept decoded.
struct Container {
    /// Whether reading it raised no deviation.
    clean: bool,
    /// `First` and `N`, once read.
    counts: Option<(u64, u64)>,
    /// Its data decoded, in a save only as far as read.
    data: Rc<RefCell<Pieces>>,
    /// Where it is.
    extent: Extent,
    /// Its members' numbers and where their objects start, after `First`, once one was read.
    members: Option<Listing>,
    /// Whether a decoder of it is held, counted in its bytes.
    resumed: bool,
}

impl Container {
    /// The bytes it holds.
    fn bytes(&self) -> usize {
        let members = match self.members {
            Some(Listing::Listed(_, ref listed)) => listed.len(),
            Some(Listing::Unlisted) | None => 0,
        };
        let decoder = if self.resumed { DECODER } else { 0 };
        self.data
            .borrow()
            .bytes()
            .saturating_add(members.saturating_mul(size_of::<(u32, u64)>()))
            .saturating_add(decoder)
    }

    /// The one at `extent`, its data decoded so far `data`, read `clean` or not.
    const fn new(data: Rc<RefCell<Pieces>>, extent: Extent, clean: bool) -> Self {
        Self {
            clean,
            counts: None,
            data,
            extent,
            members: None,
            resumed: false,
        }
    }
}

/// Bytes of what form fields share, counted against the cache limit while this lives.
#[derive(Debug)]
pub(crate) struct Counted {
    /// The bytes.
    bytes: usize,
    /// What they count in.
    cache: Arc<Cache>,
}

impl Drop for Counted {
    fn drop(&mut self) {
        let _before = self.cache.fields.fetch_sub(self.bytes, Atomic::Relaxed);
    }
}

/// What an operation keeps decoded.
#[derive(Default)]
pub(crate) struct Decoded {
    /// The call the operation is part of.
    _call: Call,
    /// The bytes of `streams`.
    bytes: usize,
    /// Whether an object stream was refused for room since last asked.
    crowded: bool,
    /// The decoders held, each counted in `bytes` until dropped.
    decoders: usize,
    /// The object streams evicted, at most [`LAZY`]: a save does not keep them again.
    evicted: BTreeSet<u32>,
    /// How often an object stream was given up or not kept: lists of decoders held purge when it
    /// moved.
    given_up: u64,
    /// The object streams not kept, too long or damaged, whose members are read as outside
    /// renders; at most [`LAZY`].
    lazy: BTreeSet<u32>,
    /// The numbers of `streams`, the first kept first.
    order: VecDeque<u32>,
    /// Whether the store was rebuilt when `streams` and `lazy` were read.
    rebuilt: bool,
    /// Object streams refused once for room; refused again, they are not kept.
    starved: BTreeSet<u32>,
    /// The object streams kept, by number.
    streams: BTreeMap<u32, Container>,
}

impl Decoded {
    /// Gives up the object streams kept.
    fn clear(&mut self) {
        self.given_up = self
            .given_up
            .saturating_add(u64::try_from(self.streams.len()).unwrap_or(u64::MAX));
        self.streams.clear();
        self.order.clear();
        self.bytes = self.decoders.saturating_mul(DECODER);
    }

    /// Drops the first kept but `keep` until all fit in `most` bytes, recording each dropped.
    fn evict(&mut self, keep: Option<u32>, most: usize) {
        let mut turns = self.order.len();
        while self.bytes > most && turns > 0 {
            turns = turns.saturating_sub(1);
            let Some(number) = self.order.pop_front() else {
                break;
            };
            if Some(number) == keep {
                self.order.push_back(number);
                continue;
            }
            if let Some(gone) = self.streams.remove(&number) {
                self.gone(&gone);
                if self.evicted.len() >= LAZY {
                    self.evicted.clear();
                }
                let _new = self.evicted.insert(number);
            }
        }
    }

    /// Drops object stream `number` where `data` is what is kept of it.
    fn forget(&mut self, number: u32, data: &Rc<RefCell<Pieces>>) {
        if self
            .streams
            .get(&number)
            .is_some_and(|found| Rc::ptr_eq(&found.data, data))
            && let Some(gone) = self.streams.remove(&number)
        {
            self.gone(&gone);
            self.order.retain(|&kept| kept != number);
        }
    }

    /// The bytes giving up the object streams kept frees now.
    const fn freeable(&self) -> usize {
        self.bytes
            .saturating_sub(self.decoders.saturating_mul(DECODER))
    }

    /// Counts `gone` given up: a decoder held of it stays counted until dropped.
    fn gone(&mut self, gone: &Container) {
        let held = if gone.resumed { DECODER } else { 0 };
        self.bytes = self.bytes.saturating_sub(gone.bytes().saturating_sub(held));
        self.given_up = self.given_up.saturating_add(1);
    }

    /// Object stream `number`, where kept as `data` with a decoder held.
    fn held(&mut self, number: u32, data: &Weak<RefCell<Pieces>>) -> Option<&mut Container> {
        self.streams
            .get_mut(&number)
            .filter(|found| found.resumed && ptr::eq(Rc::as_ptr(&found.data), data.as_ptr()))
    }

    /// Reads object stream `number`'s members as outside renders from now on.
    fn not_kept(&mut self, number: u32) {
        if self.lazy.len() >= LAZY {
            self.lazy.clear();
        }
        let _new = self.lazy.insert(number);
        self.given_up = self.given_up.saturating_add(1);
    }

    /// Gives up the object streams kept and those read as outside renders, when the store was
    /// rebuilt since: they were read at old places.
    fn renew(&mut self, rebuilt: bool) {
        if rebuilt != self.rebuilt {
            self.clear();
            self.evicted.clear();
            self.lazy.clear();
            self.starved.clear();
            self.rebuilt = rebuilt;
        }
    }
}

/// Decoders of the object streams a save keeps, so that a member read past what is kept decodes
/// on, not again from its stream's start.
#[derive(Default)]
pub(crate) struct Decoders<'store> {
    /// [`Decoded::given_up`] when last purged.
    purged: u64,
    /// The decoders.
    resumes: Vec<Resume<'store>>,
}

/// Per node a page lookup read, from the root: node, `Kids`, stop's start, pages before, index
/// (ISO 32000-2:2020, 7.7.3.2).
pub(crate) type Descent = Vec<(At, At, u64, u32, u32)>;

/// The embedded files' streams, once walked; boxed, so that a document not walked holds little.
type Embedded = Option<Box<BTreeSet<u32>>>;

/// Where an object stream is.
#[derive(Clone, Copy, Debug)]
struct Extent {
    /// Where its dictionary is.
    dictionary: At,
    /// Its id.
    id: ObjectId,
    /// The bytes of its data as stored.
    length: u64,
    /// Where its data starts.
    start: u64,
}

/// Bytes a document holds while this lives, taken from its memory budget.
#[derive(Debug)]
pub(crate) struct Held {
    /// The bytes.
    bytes: u64,
    /// The document's state.
    store: Arc<Store>,
}

impl Held {
    /// Holds what `other`, of the same document, holds, which then holds nothing.
    pub(crate) fn absorb(&mut self, other: &mut Self) {
        self.bytes = self.bytes.saturating_add(take(&mut other.bytes));
    }

    /// Gives back `bytes` of those held.
    pub(crate) fn give(&mut self, bytes: u64) {
        let given = self.bytes.min(bytes);
        self.bytes = self.bytes.saturating_sub(given);
        self.store.policy.give(given);
    }

    /// `bytes` held of the same document while the result lives.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where they do not fit.
    #[cfg(feature = "rendering")]
    pub(crate) fn hold(&self, bytes: u64, operation: &'static str) -> Result<Self, PdfError> {
        self.store.hold(bytes, operation)
    }

    /// Holds `bytes` of `charge`, taken from this document's memory budget, while this lives.
    pub(crate) const fn keep(&mut self, charge: &mut Charge<'_>, bytes: u64) {
        self.bytes = self.bytes.saturating_add(charge.keep(bytes));
    }

    /// Makes room for `more` items in `items`, whose capacity this holds, as [`Charge::reserve`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where they do not fit or cannot be allocated.
    pub(crate) fn reserve<T>(
        &mut self,
        items: &mut Vec<T>,
        more: usize,
        operation: &'static str,
    ) -> Result<(), PdfError> {
        let mut charge = self.store.policy.charge();
        charge.reserve(items, more, operation)?;
        self.bytes = self
            .bytes
            .saturating_add(charge.keep(reserved::<T>(items.capacity())));
        Ok(())
    }

    /// [`Objects::size`] of the document.
    pub(crate) fn size(&self) -> u32 {
        self.store.objects("Held::size").size()
    }

    /// None yet held of the same document while there is room.
    #[cfg(feature = "rendering")]
    pub(crate) fn spared(&self) -> Spared {
        Spared {
            bytes: 0,
            store: Arc::clone(&self.store),
        }
    }

    /// Holds `bytes` more.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where they do not fit.
    pub(crate) fn take(&mut self, bytes: u64, operation: &'static str) -> Result<(), PdfError> {
        self.store.policy.take(bytes, operation)?;
        self.bytes = self.bytes.saturating_add(bytes);
        Ok(())
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.store.policy.give(self.bytes);
    }
}

/// A dictionary's keys and their values.
#[derive(Clone, Debug)]
struct Indexed {
    /// Where the dictionary starts.
    at: At,
    /// Whether `keys` holds all its keys short enough to look up.
    complete: bool,
    /// Its keys, each once, in the order first found.
    keys: [Option<Key>; KEYS],
    /// Its bytes, at most [`u32::MAX`].
    length: u32,
}

impl Indexed {
    /// Adds key `name` with `value`, which starts at `start`; a key longer than [`KEY_BYTES`] is
    /// left out. False when there are too many keys.
    fn add(&mut self, name: &[u8], start: u64, value: &Value) -> bool {
        let mut bytes = [0; KEY_BYTES];
        let Some(prefix) = bytes.get_mut(..name.len()) else {
            return true;
        };
        prefix.copy_from_slice(name);
        let Some(slot) = self.keys.iter_mut().find(|slot| {
            slot.as_ref()
                .is_none_or(|found| found.name.get(..usize::from(found.length)) == Some(name))
        }) else {
            return false;
        };
        *slot = Some(Key {
            length: u8::try_from(name.len()).unwrap_or_default(),
            name: bytes,
            value: match *value {
                Value::Array(at) => Kept::Array(at),
                Value::Boolean(flag) => Kept::Boolean(flag),
                Value::Dictionary(at) => Kept::Dictionary(at),
                Value::Integer(number) => Kept::Integer(number),
                Value::Name(_) | Value::String(_) => Kept::At(start),
                Value::Null => Kept::Null,
                Value::Real(number) => Kept::Real(number),
                Value::Reference(id) => Kept::Reference(id),
            },
        });
        true
    }

    /// The value of `key` when this is the whole dictionary at `at`, [`Kept::Absent`] when it has
    /// none; `None` for a key too long to be kept.
    fn find(&self, at: At, key: &[u8]) -> Option<Kept> {
        (self.at == at && self.complete && key.len() <= KEY_BYTES).then(|| {
            self.keys
                .iter()
                .flatten()
                .find(|found| found.name.get(..usize::from(found.length)) == Some(key))
                .map_or(Kept::Absent, |found| found.value)
        })
    }
}

/// A value kept, or, for one holding bytes, where it starts.
#[derive(Clone, Copy, Debug)]
enum Kept {
    /// No such key.
    Absent,
    /// An array.
    Array(At),
    /// A name or string at this offset, read again.
    At(u64),
    /// A boolean.
    Boolean(bool),
    /// A dictionary.
    Dictionary(At),
    /// An integer.
    Integer(i64),
    /// The null object.
    Null,
    /// A real.
    Real(f64),
    /// An indirect reference.
    Reference(ObjectId),
}

/// A key of a dictionary and its value.
#[derive(Clone, Debug)]
struct Key {
    /// The key's length.
    length: u8,
    /// The key's bytes, then zeros.
    name: [u8; KEY_BYTES],
    /// Its last value.
    value: Kept,
}

/// Where references lead from an id: an id they reach, how many lead there and whether they end
/// there (ISO 32000-2:2020, 7.3.10).
#[cfg(feature = "rendering")]
pub(crate) type Lead = (ObjectId, u32, bool);

/// Gives back, dropped, what the save of its objects keeps in [`Bounds::ends`].
#[cfg(feature = "rendering")]
pub(crate) struct Leads<'store>(Objects<'store>);

#[cfg(feature = "rendering")]
impl<'store> Leads<'store> {
    /// Charges what `objects` keep in [`Bounds::ends`] to the memory budget until dropped.
    pub(crate) fn new(objects: Objects<'store>) -> Self {
        if let Some(bounds) = objects.bounds {
            bounds.leads.set(true);
        }
        Self(objects)
    }
}

#[cfg(feature = "rendering")]
impl Drop for Leads<'_> {
    fn drop(&mut self) {
        self.0
            .policy
            .give(self.0.bounds.map_or(0, Bounds::ends_bytes));
    }
}

/// Where a stream's `Length` may be (ISO 32000-2:2020, 7.3.8.2, 7.5.7).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lengths {
    /// In an object stream too.
    Any,
    /// In the file body: an object stream's own.
    Body,
    /// Direct only.
    Direct,
}

/// An object stream's members' numbers and offsets, or that they are read as outside renders.
enum Listing {
    /// `First` and each member's number and offset after it.
    Listed(u64, Vec<(u32, u64)>),
    /// Too many to list, or damaged.
    Unlisted,
}

/// A page index lookup, which leaves out what it read before, and reckons the work of reading all
/// again.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Look {
    /// Whether reading all again would have run out of work.
    past: bool,
    /// The work of the reads left out and then made; none where none was left out yet.
    since: Option<u64>,
    /// The work of the reads left out.
    tally: u64,
}

/// A reader of a kept object stream's data at where a member's object starts, and that place.
type Member<'store> = (Piecewise<'store>, u64);

/// The work left, where it is bounded, and what reports progress as it is taken.
#[derive(Clone, Copy)]
pub(crate) struct Meter<'store> {
    /// The work left.
    left: &'store Cell<u64>,
    /// What reports progress and staleness.
    pace: Option<&'store dyn Pacing>,
}

impl Meter<'_> {
    /// Whether no work is left.
    pub(crate) const fn exhausted(self) -> bool {
        self.left() == 0
    }

    /// The work left.
    pub(crate) const fn left(self) -> u64 {
        self.left.get()
    }

    /// Takes `units`, failing past the work left as `operation`, and reports progress when due.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the work left; as [`Pacing::pace`], [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn take(self, units: u64, operation: &'static str) -> Result<(), PdfError> {
        let had = self.left.get();
        #[cfg(feature = "work-count")]
        work::charge(units.min(had));
        let left = had.checked_sub(units);
        self.left.set(left.unwrap_or(0));
        if left.is_none() {
            return Err(PdfError::new(ErrorCode::LimitExceeded, operation));
        }
        self.pace.map_or(Ok(()), Pacing::pace)
    }
}

impl Debug for Meter<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("Meter")
            .field("left", &self.left.get())
            .finish_non_exhaustive()
    }
}

/// An object stream's decoded data, its failures carrying that stream's number.
struct Numbered<'store> {
    /// The data.
    data: Box<dyn Pull + 'store>,
    /// The object stream's number.
    number: u32,
}

impl Pull for Numbered<'_> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        self.data
            .pull(buf)
            .map_err(|error| error.in_object(self.number))
    }
}

/// A document's objects, read for one operation.
#[derive(Clone, Copy)]
pub(crate) struct Objects<'store> {
    /// The work of the document asking, where it reads another's objects and bounds it.
    asked: Option<Meter<'store>>,
    /// What bounds the operation, where something does.
    bounds: Option<&'store Bounds>,
    /// Whether each object read is held to what one may take, under bounds.
    checked: bool,
    /// The operation errors name.
    operation: &'static str,
    /// Its pace, where reads report progress.
    pace: Option<&'store dyn Pacing>,
    /// The memory budget its reads are charged to: the store's, or that of the document asking.
    policy: &'store Policy,
    /// Entries found by scanning the file, read in place of the store's, sorted by number.
    scanned: Option<&'store [XrefEntry]>,
    /// The state.
    store: &'store Store,
}

impl<'store> Objects<'store> {
    /// Lets the object to be read take a quarter of the decoded limit, and of the room free beside
    /// what the operation holds, under bounds: growing its lists and strings may take three times
    /// what they hold.
    fn allow(self) {
        if let Some(bounds) = self.holds() {
            bounds
                .held
                .set(share(self.decoded_limit(), bounds.room.get()));
        }
    }

    /// Has `reader`, of the object stream at `extent`, read on alone from where it is, decoding
    /// that stream again from its start: it is no longer kept as `reader` reads it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object stream, [`ErrorCode::Unsupported`] for one in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn alone(self, reader: &mut Piecewise<'store>, extent: Extent) -> Result<(), PdfError> {
        let mut data = self.unpack(extent)?;
        let mut scratch = [0_u8; 4096];
        let mut at = 0_usize;
        while at < reader.position {
            let wanted = reader.position.saturating_sub(at).min(scratch.len());
            let count = data.pull(scratch.get_mut(..wanted).unwrap_or_default())?;
            if count == 0 {
                break;
            }
            at = at.saturating_add(count);
        }
        reader.decoder = Some((data, at));
        reader.alone = true;
        reader.data = Rc::default();
        Ok(())
    }

    /// Keeps a reader's strings and names within what an object may take, under bounds, else
    /// within the room left in the memory budget, so that one fails while it grows.
    pub(crate) fn bound<I>(self, reader: &mut Reader<I>)
    where
        I: Input,
    {
        match (self.holds(), self.bounds) {
            (Some(_), _) => {
                let most = self.decoded_limit() >> 2_u32;
                reader.set_keep_limit(usize::try_from(most).unwrap_or(usize::MAX));
            }
            (None, None) => reader.set_budget(self.policy.free()),
            (None, Some(_)) => {}
        }
    }

    /// What bounds the operation, where something does.
    #[cfg(feature = "rendering")]
    pub(crate) const fn bounds(self) -> Option<&'store Bounds> {
        self.bounds
    }

    /// The catalog's id (ISO 32000-2:2020, 7.5.5 and 7.7.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for no trailer nor catalog found, a `Root` no reference to a dictionary or a damaged object, [`ErrorCode::Unsupported`] for an object or cross-reference stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn catalog(self) -> Result<ObjectId, PdfError> {
        let root = self.root()?;
        let id = root
            .as_ref()
            .and_then(Value::reference)
            .ok_or_else(|| self.malformed())?;
        let _catalog = self.dictionary(root)?;
        Ok(id)
    }

    /// Takes the work of the tokens `reader` read since last asked, where work is bounded.
    ///
    /// # Errors
    ///
    /// As [`Meter::take`]: [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn charge<I>(self, reader: &mut Reader<I>) -> Result<(), PdfError>
    where
        I: Input,
    {
        let tokens = reader.tokens();
        self.work().map_or(Ok(()), |work| {
            work.take(tokens.saturating_mul(TOKEN_WORK), self.operation)
        })
    }

    /// These objects read as `asking` reads: its operation, work and memory budget, as when
    /// another document reads them (ISO 32000-2:2020, 7.3.10).
    pub(crate) const fn charged<'view>(self, asking: Objects<'view>) -> Objects<'view>
    where
        'store: 'view,
    {
        Objects {
            asked: asking.work(),
            bounds: self.bounds,
            checked: self.checked,
            operation: asking.operation,
            pace: self.pace,
            policy: asking.policy,
            scanned: self.scanned,
            store: self.store,
        }
    }

    /// `found`, the entry of object `number` and whether the table gave it after a rebuild, then
    /// in use: with a reader after its header, else the rebuilt entry where none is at its offset
    /// (ISO 32000-2:2020, 7.3.10, 7.5.4).
    ///
    /// # Errors
    ///
    /// As [`Self::direct`] but [`ErrorCode::Malformed`].
    fn checked(
        self,
        number: u32,
        (found, table): (Option<XrefEntry>, bool),
    ) -> Result<(Option<XrefEntry>, Option<Reader<Reads<'store>>>), PdfError> {
        let Some(entry) = found.filter(|entry| table && entry.kind == XrefKind::InUse) else {
            return Ok((found, None));
        };
        let id = ObjectId {
            generation: entry.generation,
            number,
        };
        match self.direct(entry.offset, id) {
            Ok(reader) => Ok((found, Some(reader))),
            Err(error) if error.code() == ErrorCode::Malformed => {
                Ok((self.rebuilt_entry(number), None))
            }
            Err(error) => Err(error),
        }
    }

    /// The `CMap` file supplied as `name`.
    #[cfg(feature = "rendering")]
    pub(crate) fn cmap(self, name: &[u8]) -> Option<&'store Source> {
        self.store.cmaps.get(name)
    }

    /// The data of object stream `number` and where it is (ISO 32000-2:2020, 7.5.7).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for an object stream missing or damaged, [`ErrorCode::Unsupported`] for an object or cross-reference stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn container(self, number: u32) -> Result<(Box<dyn Pull + 'store>, Extent), PdfError> {
        self.fraying(|| self.container_unnumbered(number))
            .map_err(|error| error.in_container().in_object(number))
    }

    /// [`Self::container`], its errors without the object number.
    ///
    /// # Errors
    ///
    /// As [`Self::container`].
    fn container_unnumbered(
        self,
        number: u32,
    ) -> Result<(Box<dyn Pull + 'store>, Extent), PdfError> {
        let raised = self.raises();
        // Only what is kept to its end: past a window, a member read anew moves it there.
        if let Some(found) = self
            .unpacked(number)
            .filter(|found| found.holds(0) && found.after != After::More)
        {
            let extent = found.extent;
            return Ok((self.windowed(found, 0), extent));
        }
        if let Some(bounds) = self.bounds {
            let mut kept = bounds.containers.borrow_mut();
            kept.renew(self.store.is_rebuilt());
            if let Some(found) = kept.streams.get(&number) {
                let data: Box<dyn Pull + 'store> = Box::new(Piecewise {
                    alone: false,
                    data: Rc::clone(&found.data),
                    decoder: None,
                    more: bounds.kept.map(|_| (self, number, found.extent)),
                    position: 0,
                    resumes: None,
                });
                return Ok((data, found.extent));
            }
        }
        let generation = self
            .entry(number)?
            .ok_or_else(|| self.malformed())?
            .generation;
        let id = ObjectId { generation, number };
        let mut reader = self.located(id)?.ok_or_else(|| self.malformed())?;
        let dictionary = reader
            .value(self.depth_limit())?
            .dictionary()
            .ok_or_else(|| self.malformed())?;
        let (start, length) = self.extent(&mut reader, dictionary, Lengths::Body, Some(number))?;
        let extent = Extent {
            dictionary,
            id,
            length,
            start,
        };
        let mut data = self.unpack(extent)?;
        // A render keeps what fits, beside what it holds, for the members read after.
        let Some(bounds) = self.bounds else {
            return Ok((data, extent));
        };
        if bounds.containers.borrow().lazy.contains(&number) {
            return Ok((data, extent));
        }
        if bounds.kept.is_some() {
            return Ok((self.partly(bounds, number, extent, data), extent));
        }
        match self.whole(bounds, &mut *data, number) {
            Ok(Whole::Crowded) => {
                // No room: the caches give way first, and it is refused only when that was
                // not enough.
                let mut kept = bounds.containers.borrow_mut();
                if kept.starved.insert(number) {
                    kept.crowded = true;
                    kept.given_up = kept.given_up.saturating_add(1);
                } else {
                    kept.not_kept(number);
                }
                drop(kept);
                data = self.unpack(extent)?;
                return Ok((data, extent));
            }
            Ok(Whole::Held(pieces)) => {
                let bytes = pieces.bytes();
                let held = Rc::new(RefCell::new(pieces));
                let mut kept = bounds.containers.borrow_mut();
                kept.bytes = kept.bytes.saturating_add(bytes);
                kept.order.push_back(number);
                let _replaced = kept.streams.insert(
                    number,
                    Container::new(Rc::clone(&held), extent, self.raises() == raised),
                );
                kept.evict(Some(number), CONTAINERS);
                return Ok((
                    Box::new(Piecewise {
                        alone: false,
                        data: held,
                        decoder: None,
                        more: None,
                        position: 0,
                        resumes: None,
                    }),
                    extent,
                ));
            }
            Ok(Whole::Long) => {}
            // Damaged: its members before the damage are read as outside renders.
            Err(error) if error.code() == ErrorCode::Malformed => {}
            // Past the decoded limit: a page lookup reads as far as its member.
            Err(error) if bounds.unpacking && error.code() == ErrorCode::LimitExceeded => {}
            Err(error) => return Err(error),
        }
        // Longer than is kept, no room, or damaged: read anew, as each time after.
        bounds.containers.borrow_mut().not_kept(number);
        data = self.unpack(extent)?;
        Ok((data, extent))
    }

    /// The bytes of the object streams an operation keeps and of the sections and object streams
    /// the store keeps.
    #[cfg(feature = "rendering")]
    pub(crate) fn containers(self) -> u64 {
        let store = self.section_bytes().saturating_add(self.unpacked_total());
        let total = self.bounds.map_or(store, |bounds| {
            let kept = bounds.containers.borrow();
            store.saturating_add(kept.bytes)
        });
        u64::try_from(total).unwrap_or(u64::MAX)
    }

    /// Gives up the entry looked up and the dictionary read last.
    #[cfg(feature = "rendering")]
    pub(crate) fn cool(self) {
        *self
            .store
            .recent
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        *self
            .store
            .dictionary
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// `bytes` of what form fields share, to be kept between calls, counted against the cache limit
    /// while the result lives; none past it.
    pub(crate) fn counted(self, bytes: u64) -> Option<Counted> {
        let cache = &self.store.cache;
        let held = usize::try_from(bytes).unwrap_or(usize::MAX);
        cache.limit.is_none_or(|limit| held <= limit).then(|| {
            cache.enter();
            let _before = cache.fields.fetch_add(held, Atomic::Relaxed);
            Counted {
                bytes: held,
                cache: Arc::clone(cache),
            }
        })
    }

    /// `First` and `N` of object stream `number`, whose dictionary is at `dictionary`, read once
    /// while it is kept: each member would read its dictionary again.
    ///
    /// # Errors
    ///
    /// As [`object_stream::counts`]: [`ErrorCode::Malformed`] for a damaged dictionary or a `First` or `N` missing or negative, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn counts(self, number: u32, dictionary: At) -> Result<(u64, u64), PdfError> {
        let kept = |bounds: &Bounds| {
            bounds
                .containers
                .borrow()
                .streams
                .get(&number)
                .and_then(|found| found.counts)
        };
        if let Some(found) = self.bounds.and_then(kept) {
            return Ok(found);
        }
        let counts = object_stream::counts(self, dictionary)?;
        if let Some(bounds) = self.bounds
            && let Some(found) = bounds.containers.borrow_mut().streams.get_mut(&number)
        {
            found.counts = Some(counts);
        }
        Ok(counts)
    }

    /// The cross-reference stream at `offset` that failed to load, where kept.
    pub(crate) fn damaged(self, offset: u64) -> Option<Damaged> {
        self.store
            .sections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .damaged
            .get(&offset)
            .copied()
    }

    /// Bytes one stream may decode to.
    pub(crate) fn decoded_limit(self) -> u64 {
        self.store.policy.decoded_limit()
    }

    /// Nesting depth of arrays and dictionaries.
    pub(crate) fn depth_limit(self) -> u32 {
        self.store.policy.depth_limit()
    }

    /// Whether the store is rebuilt, and where the last page lookup kept stopped, with the page
    /// tree root's id where indirect, unless the store was rebuilt since.
    pub(crate) fn descent(self) -> (bool, Option<ObjectId>, Descent) {
        let rebuilt = self.store.is_rebuilt();
        let kept = self
            .store
            .descent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|kept| kept.0 == rebuilt)
            .map(|kept| {
                let root = (kept.2 != 0).then_some(ObjectId {
                    generation: kept.1,
                    number: kept.2,
                });
                (root, kept.3.clone())
            });
        let (root, descent) = kept.unwrap_or_default();
        (rebuilt, root, descent)
    }

    /// Records a deviation from `clause` of ISO 32000-2:2020 in object `object_number` at
    /// `offset`, where known, or fails with [`ErrorCode::Malformed`] when strict.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] when strict.
    pub(crate) fn deviation(
        self,
        clause: &'static str,
        message: &'static str,
        object_number: Option<u32>,
        offset: Option<u64>,
    ) -> Result<(), PdfError> {
        if self.store.strict {
            return Err(PdfError {
                message: String::from(message),
                object_number,
                offset,
                ..self.malformed()
            });
        }
        let limit = usize::try_from(self.store.policy.warning_limit()).unwrap_or(usize::MAX);
        // A render reads again for every band, whose count is not the document's.
        if let Some(bounds) = self.bounds {
            bounds.raised.set(bounds.raised.get().saturating_add(1));
            if self.past() {
                return Ok(());
            }
            let mut warned = bounds.warned.borrow_mut();
            // Past as many as the limit, each clause and message counts once.
            let object = object_number.filter(|_| warned.len() < limit);
            if !warned.insert((clause, message, object)) {
                return Ok(());
            }
        } else {
            let _before = self.store.raised.fetch_add(1, Atomic::Relaxed);
        }
        let mut held = self
            .store
            .warnings
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let warnings = held.get_or_insert_default();
        let named = object_number.map(|number| (number, message));
        // A repeat of one kept that names an object is not.
        if named.is_some_and(|key| warnings.named.contains(&key)) {
            return Ok(());
        }
        if warnings.kept.len() < limit {
            if let Some(bounds) = self.bounds {
                bounds.noted.borrow_mut().push(warnings.kept.len());
            }
            warnings.named.extend(named);
            warnings.kept.push(Deviation {
                clause: format!("ISO 32000-2:2020, {clause}"),
                message: String::from(message),
                object_number,
                offset,
                page: None,
            });
        } else {
            warnings.dropped = warnings.dropped.saturating_add(1);
        }
        drop(held);
        Ok(())
    }

    /// The dictionary `value` is or refers to; anything else is [`ErrorCode::Malformed`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for no dictionary or a damaged object, [`ErrorCode::Unsupported`] for an object or cross-reference stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn dictionary(self, value: Option<Value>) -> Result<At, PdfError> {
        match value {
            Some(Value::Reference(id)) => self.resolve(id)?.dictionary(),
            Some(found) => found.dictionary(),
            None => None,
        }
        .ok_or_else(|| self.malformed())
    }

    /// A reader after the header `id.number id.generation obj` at `offset`
    /// (ISO 32000-2:2020, 7.3.10); another header is [`ErrorCode::Malformed`] at `offset`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for another or a damaged header, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn direct(
        self,
        offset: u64,
        id: ObjectId,
    ) -> Result<Reader<Reads<'store>>, PdfError> {
        let mut reader = Reader::new(self.source(), offset, self.operation);
        self.bound(&mut reader);
        if xref::object_header(&mut reader, self).map_err(|error| error.in_object(id.number))?
            != Some((i64::from(id.number), i64::from(id.generation)))
        {
            return Err(PdfError {
                object_number: Some(id.number),
                offset: Some(offset),
                ..self.malformed()
            });
        }
        Ok(reader)
    }

    /// Gives up the object streams a render keeps, and those the store keeps for page lookups, so
    /// that what needs the room has it.
    #[cfg(feature = "rendering")]
    pub(crate) fn drop_containers(self) {
        self.drop_lookups();
        if let Some(bounds) = self.bounds {
            bounds.containers.borrow_mut().clear();
            let freed = bounds.ends_bytes();
            if let Ok(mut ends) = bounds.ends.try_borrow_mut() {
                ends.clear();
                drop(ends);
                if bounds.leads.get() {
                    self.policy.give(freed);
                }
                bounds.set_holding(bounds.holding.get().saturating_sub(freed));
            }
        }
    }

    /// Gives up the object streams the store keeps for page lookups.
    fn drop_lookups(self) {
        self.store.cache.streams().clear();
    }

    /// Whether stream `number` is one [`decryption::embedded_files`] finds, walked once, and again
    /// after a rebuild, even one the walk made; not paced, as the lock is held (ISO
    /// 32000-2:2020, 7.5.4, 7.11.4).
    ///
    /// # Errors
    ///
    /// As [`decryption::embedded_files`]: [`ErrorCode::LimitExceeded`] for a tree deeper than the depth limit, past a limit or out of work, also at once once a walk failed past the policy's, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Io`] if the source fails, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn embedded(self, number: u32) -> Result<bool, PdfError> {
        let objects = Self { pace: None, ..self };
        let mut held = self
            .store
            .embedded
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // A store is rebuilt at most once, so at most two walks.
        loop {
            let rebuilt = self.store.is_rebuilt();
            if held.2 != rebuilt {
                let stale = held.0.take().map_or(0, |found| found.len());
                self.store.policy.give(mapped::<u32, ()>(stale));
                *held = (None, false, rebuilt);
            }
            if let Some(found) = held.0.as_ref() {
                return Ok(found.contains(&number));
            }
            if held.1 {
                return Err(PdfError::new(ErrorCode::LimitExceeded, self.operation));
            }
            let root = match objects.catalog() {
                Err(error) if decryption::unreadable(&error) => Object::Null,
                id => Object::Reference(id?),
            };
            let follow = |id| objects.owned(id);
            let mut charge = self.store.policy.charge();
            let found = match decryption::embedded_files(objects, root, &follow, &mut charge) {
                Err(_) if self.store.is_rebuilt() != held.2 => continue,
                found => found.inspect_err(|error| {
                    // Past a policy limit, not the operation's own work or room: fails again.
                    held.1 = error.code() == ErrorCode::LimitExceeded
                        && self.bounds.is_none()
                        && !self.work().is_some_and(Meter::exhausted);
                })?,
            };
            // Given back when the store drops.
            let _kept = charge.keep(mapped::<u32, ()>(found.len()));
            held.0 = Some(Box::new(found));
        }
    }

    /// The bytes the jobs around the one running hold, where it counts them.
    #[cfg(feature = "rendering")]
    pub(crate) fn enclosing(self) -> u64 {
        self.bounds.map_or(0, |bounds| bounds.enclosing.get())
    }

    /// Where the references of `id` lead, as a save keeps it (7.3.10).
    #[cfg(feature = "rendering")]
    pub(crate) fn ended(self, id: ObjectId) -> Option<Lead> {
        let ends = self.bounds?.ends.try_borrow().ok()?;
        ends.get(&(id.number, id.generation)).copied()
    }

    /// How many ends [`Self::keep_end`] keeps, at most.
    #[cfg(feature = "rendering")]
    pub(crate) fn ends_most(self) -> usize {
        let most = self.bounds.map_or(0, |_| {
            (self.decoded_limit() >> 2_u32)
                .checked_div(FOLLOWED)
                .unwrap_or_default()
        });
        usize::try_from(most).unwrap_or(usize::MAX)
    }

    /// Checks, before a lock held across reads, that this thread is not inside a read of the
    /// source, where the lock may be held.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Busy`] inside one.
    pub(crate) fn ensure_free(self) -> Result<(), PdfError> {
        self.store.source.ensure_free(self.operation)
    }

    /// The entry of object `number`, the newest; a malformed table rebuilds it. Once rebuilt, the
    /// table's still, but the rebuilt one where the table cannot give it or, in use, no header
    /// of that object is at its offset, or past the numbers it declares (ISO 32000-2:2020, 7.5.4,
    /// 7.5.6 and 7.5.8).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged table when strict, [`ErrorCode::Unsupported`] for a cross-reference stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn entry(self, number: u32) -> Result<Option<XrefEntry>, PdfError> {
        self.checked(number, self.looked(number)?)
            .map(|(found, _)| found)
    }

    /// The offset and length of the data of the stream in object `number`, where known, whose
    /// dictionary `reader` has just read, its `Length` where `lengths` allows. A wrong or missing
    /// `Length` is a deviation: the data then ends before `endstream`, or with none at the end of
    /// the file (ISO 32000-2:2020, 7.3.8).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged syntax, no `stream` or no end of line after it, or when strict for a `Length` wrong or missing, `endstream` missing or `stream` followed by spaces or tabs or ended by CR alone, [`ErrorCode::Unsupported`] for an object or cross-reference stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn extent<I>(
        self,
        reader: &mut Reader<I>,
        dictionary: At,
        lengths: Lengths,
        number: Option<u32>,
    ) -> Result<(u64, u64), PdfError>
    where
        I: Input,
    {
        let (start, deviation) = reader.stream_start()?;
        if let Some(message) = deviation {
            self.deviation("7.3.8.1", message, number, Some(start))?;
        }
        let length = match self.get(dictionary, b"Length")? {
            Some(Value::Integer(value)) => u64::try_from(value).ok(),
            Some(Value::Reference(id)) if lengths != Lengths::Direct => {
                self.length(id, lengths == Lengths::Any)?
            }
            Some(_) | None => None,
        };
        let size = self.source().size(self.operation)?;
        if let Some((end, endstream)) = self.length_end(self.source(), start, length, size)? {
            if !endstream {
                let (clause, message) = if self.strict() {
                    ("7.3.8.2", "stream Length wrong or missing")
                } else {
                    ("7.3.8.1", "stream endstream missing")
                };
                self.deviation(clause, message, number, Some(start))?;
            }
            return Ok((start, end.saturating_sub(start)));
        }
        self.deviation(
            "7.3.8.2",
            "stream Length wrong or missing",
            number,
            Some(start),
        )?;
        let end = match self.find_endstream(start, size) {
            Err(error) if error.code() == ErrorCode::Malformed => size,
            found => found?,
        };
        Ok((start, end.saturating_sub(start)))
    }

    /// The file's length in bytes; 0 when created.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] if the source fails.
    pub(crate) fn file_length(self) -> Result<u64, PdfError> {
        self.store.source.size(self.operation)
    }

    /// The end of the data before the first `endstream` from `start`, an end-of-line marker
    /// before it left out; none is [`ErrorCode::Malformed`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for no `endstream`, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn find_endstream(self, start: u64, size: u64) -> Result<u64, PdfError> {
        let last = *self
            .store
            .endstream
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // A search from before `start` that found none before its result found that result.
        let keyword = match last {
            Some((from, found)) if from <= start && found.is_none_or(|at| start <= at) => found,
            Some(_) | None => {
                let found = self.search_endstream(start, size)?;
                *self
                    .store
                    .endstream
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some((start, found));
                found
            }
        };
        let at = keyword.ok_or_else(|| self.malformed())?;
        let from = at.saturating_sub(2).max(start);
        let mut buffer = [0; 2];
        let count = self.source().read(
            from,
            buffer
                .get_mut(..usize::try_from(at.saturating_sub(from)).unwrap_or_default())
                .unwrap_or_default(),
            self.operation,
        )?;
        let before = buffer.get(..count).unwrap_or_default();
        let eol = if before.ends_with(b"\r\n") {
            2
        } else {
            u64::from(
                before
                    .last()
                    .is_some_and(|byte| matches!(byte, b'\r' | b'\n')),
            )
        };
        Ok(at.saturating_sub(eol))
    }

    /// Has the object streams the store keeps for page lookups give way, the first used first,
    /// until they fit in [`Self::lookups_most`] and [`UNPACKED_STREAMS`] streams.
    fn fit_unpacked(self) {
        self.store.cache.fit(self.lookups_most());
    }

    /// Fails [`ErrorCode::LimitExceeded`] where `bytes` more are past the room free beside what
    /// the operation holds, where it counts it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the room.
    pub(crate) fn fits_room(self, bytes: u64) -> Result<(), PdfError> {
        match self.bounds.and_then(|bounds| bounds.room.get()) {
            Some(room) if bytes > room => {
                Err(PdfError::new(ErrorCode::LimitExceeded, self.operation))
            }
            Some(_) | None => Ok(()),
        }
    }

    /// What `read` gives, [`Bounds::frayed`] set where it raised a deviation.
    fn fraying<T>(self, read: impl FnOnce() -> T) -> T {
        let before = self.raises();
        let found = read();
        if let Some(bounds) = self.bounds
            && bounds.raised.get() != before
        {
            bounds.frayed.set(true);
        }
        found
    }

    /// The value of key `key` of the dictionary at `dictionary`, the last if repeated, reading the
    /// whole dictionary (ISO 32000-2:2020, 7.3.7).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged dictionary or object stream holding it, [`ErrorCode::Unsupported`] for an object or cross-reference stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn get(self, dictionary: At, key: &[u8]) -> Result<Option<Value>, PdfError> {
        let kept = self
            .store
            .dictionary
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|indexed| indexed.find(dictionary, key));
        if let Some(found) = kept {
            return Ok(Some(match found {
                Kept::Absent => return Ok(None),
                Kept::Array(at) => Value::Array(at),
                Kept::At(offset) => {
                    let mut reader = self.reader(At::new(offset, dictionary.packed()))?;
                    reader.set_keep(true);
                    let value = reader.value(self.inner_depth())?;
                    self.charge(&mut reader)?;
                    value
                }
                Kept::Boolean(flag) => Value::Boolean(flag),
                Kept::Dictionary(at) => Value::Dictionary(at),
                Kept::Integer(number) => Value::Integer(number),
                Kept::Null => Value::Null,
                Kept::Real(number) => Value::Real(number),
                Kept::Reference(id) => Value::Reference(id),
            }));
        }
        self.index(dictionary, key, self.salvaged(dictionary))
    }

    /// [`Self::get`], the dictionary read as its first `kept` entries where given
    /// (ISO 32000-2:2020, 7.5.5).
    ///
    /// # Errors
    ///
    /// As [`Self::get`].
    pub(crate) fn get_kept(
        self,
        dictionary: At,
        key: &[u8],
        kept: Option<u32>,
    ) -> Result<Option<Value>, PdfError> {
        match kept {
            Some(_) => self.index(dictionary, key, kept),
            None => self.get(dictionary, key),
        }
    }

    /// Decodes more of object stream `number` at `extent` for `reader`, which reads `wanted`
    /// bytes past what is kept of it: on to twice what is kept, at least [`PIECE`] bytes, as far
    /// as one is kept and the room allows. Where it is no longer kept, does not fit, or is damaged
    /// or past the decoded limit, `reader` reads on alone (ISO 32000-2:2020, 7.5.7).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object stream, [`ErrorCode::Unsupported`] for one in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn grow(
        self,
        reader: &mut Piecewise<'store>,
        number: u32,
        extent: Extent,
        wanted: usize,
    ) -> Result<(), PdfError> {
        let Some(bounds) = self
            .bounds
            .filter(|_| self.still_kept(number, &reader.data))
        else {
            return self.alone(reader, extent);
        };
        let all = self.most_kept(bounds);
        let one = bounds.kept.map_or(CONTAINER, |most| most.min(all));
        let needed = reader.position.saturating_add(wanted);
        let ahead = reader.data.borrow().length.saturating_mul(2).max(PIECE);
        let target = needed.max(ahead.min(one));
        // One decoder at most: the one held, as far as what is kept, else the reader's own.
        let own = reader.decoder.take();
        let mut resume = reader.resumed();
        let (mut data, mut at) = match resume
            .as_mut()
            .and_then(|found| found.decoder.take())
            .or(own)
        {
            Some(found) => found,
            None => (self.unpack(extent)?, 0),
        };
        let mut buffer = [0_u8; 4096];
        let bytes = |count: usize| u64::try_from(count).unwrap_or(u64::MAX);
        loop {
            let length = reader.data.borrow().length;
            if length >= target
                || (length >= needed && self.fits_room(bytes(buffer.len())).is_err())
            {
                break;
            }
            let count = match data.pull(&mut buffer) {
                Ok(count) => count,
                // Failing at the same byte for any reads: kept as far as that.
                Err(error)
                    if error.code() == ErrorCode::Malformed
                        && self.plain(extent.dictionary)?.is_some() =>
                {
                    reader.data.borrow_mut().failed =
                        Some((error.code(), error.operation(), error.object_number()));
                    break;
                }
                // Damaged, or past the decoded limit: read anew, as each time after.
                Err(error)
                    if error.code() == ErrorCode::Malformed
                        || (error.code() == ErrorCode::LimitExceeded
                            && !self.work().is_some_and(Meter::exhausted)) =>
                {
                    return self.unkept((bounds, reader), (number, extent), false);
                }
                Err(error) => return Err(error),
            };
            if count == 0 {
                reader.data.borrow_mut().complete = true;
                break;
            }
            // Decoded again as far as is kept.
            let skip = length.saturating_sub(at).min(count);
            at = at.saturating_add(count);
            let Some(new) = buffer.get(skip..count).filter(|new| !new.is_empty()) else {
                continue;
            };
            let grown = length.saturating_add(new.len());
            // The room leaves out all kept.
            let crowded = self.fits_room(bytes(new.len())).is_err();
            if crowded || grown > one {
                return self.unkept((bounds, reader), (number, extent), crowded);
            }
            let mut kept = bounds.containers.borrow_mut();
            let before = kept.bytes;
            kept.evict(Some(number), all.saturating_sub(new.len()));
            let mut held = reader.data.borrow_mut();
            let start = held.bytes();
            held.extend(new, self.operation)?;
            let added = held.bytes().saturating_sub(start);
            drop(held);
            kept.bytes = kept.bytes.saturating_add(added);
            let after = kept.bytes;
            drop(kept);
            bounds.moved((before, after), self.decoded_limit());
        }
        self.hold_decoder((bounds, reader), (number, extent), (data, at), resume)?;
        self.purge(reader.resumes.as_ref());
        Ok(())
    }

    /// The section of the cross-reference stream at `offset`, where held.
    pub(crate) fn held(self, offset: u64) -> Option<Arc<Section>> {
        self.store
            .sections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .held
            .get(&offset)
            .cloned()
    }

    /// Counts an object and `payload` more bytes of the object being read, under bounds, else
    /// in `ledger` outside them.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past what the object may take under bounds, [`ErrorCode::BudgetExceeded`] past the memory budget outside them.
    fn hold(self, ledger: &mut Ledger<'_>, payload: usize) -> Result<(), PdfError> {
        let bytes = u64::try_from(payload)
            .unwrap_or(u64::MAX)
            .saturating_add(OBJECT);
        let Some(bounds) = self.holds() else {
            return match self.bounds {
                Some(_) => Ok(()),
                None => ledger.hold(bytes, self.operation),
            };
        };
        let mut held = bounds.held.get();
        // Short only for the streams kept: they give way (7.5.7, 7.5.8).
        if held < bytes
            && let Some((more, grown)) =
                bounds.freeable(self.decoded_limit(), || self.unpacked_total())
            && held.saturating_add(more) >= bytes
            && let Ok(mut kept) = bounds.containers.try_borrow_mut()
        {
            kept.clear();
            drop(kept);
            self.drop_lookups();
            bounds.room.set(Some(grown));
            held = held.saturating_add(more);
        }
        let left = held
            .checked_sub(bytes)
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, self.operation))?;
        bounds.held.set(left);
        #[cfg(feature = "rendering")]
        {
            let taken = share(self.decoded_limit(), bounds.room.get()).saturating_sub(left);
            bounds.largest.set(bounds.largest.get().max(taken));
        }
        Ok(())
    }

    /// Holds `decoder` of object stream `number` at `extent`, which `reader` read on, where more
    /// is to decode: in `held`, or a new [`Resume`] where it fits, else in `reader`. Done, `held`
    /// gives back what it counted.
    ///
    /// # Errors
    ///
    /// As [`Self::plain`].
    fn hold_decoder(
        self,
        (bounds, reader): (&'store Bounds, &mut Piecewise<'store>),
        (number, extent): (u32, Extent),
        decoder: (Box<dyn Pull + 'store>, usize),
        held: Option<Resume<'store>>,
    ) -> Result<(), PdfError> {
        if reader.data.borrow().complete || reader.data.borrow().failed.is_some() {
            return Ok(());
        }
        if let Some(resumes) = reader.resumes.as_ref()
            // Only one Flate filter's state, or none's, is known, so counted.
            && matches!(self.plain(extent.dictionary)?, Some(0 | 1))
            && (held.is_some() || self.resumed(bounds, number, &reader.data))
        {
            let mut resume = held.unwrap_or_else(|| Resume {
                bounds,
                data: Rc::downgrade(&reader.data),
                decoder: None,
                limit: self.decoded_limit(),
                number,
            });
            resume.decoder = Some(decoder);
            resumes.borrow_mut().resumes.push(resume);
        } else {
            reader.decoder = Some(decoder);
        }
        Ok(())
    }

    /// Waits until no other thread repairs or decodes a cross-reference stream's rows; this one
    /// decodes them until the guard drops.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Busy`] inside a read of the source.
    pub(crate) fn hold_rows(self) -> Result<MutexGuard<'store, (bool, bool)>, PdfError> {
        self.ensure_free()?;
        Ok(self
            .store
            .repairing
            .lock()
            .unwrap_or_else(PoisonError::into_inner))
    }

    /// The bytes the save's changes hold beside reads, where it counts them.
    #[cfg(feature = "rendering")]
    pub(crate) fn holding(self) -> u64 {
        self.bounds.map_or(0, |bounds| bounds.holding.get())
    }

    /// What bounds each object read, where something does and it is checked.
    const fn holds(self) -> Option<&'store Bounds> {
        if self.checked { self.bounds } else { None }
    }

    /// The value of key `key` of the dictionary at `dictionary`, reading it whole and keeping its
    /// keys, or its first `left` entries where given (ISO 32000-2:2020, 7.3.7).
    ///
    /// # Errors
    ///
    /// As [`Self::get`].
    fn index(
        self,
        dictionary: At,
        key: &[u8],
        mut left: Option<u32>,
    ) -> Result<Option<Value>, PdfError> {
        let inner = self.inner_depth();
        let rebuilt = self.store.is_rebuilt();
        let mut reader = self.reader(dictionary)?;
        let _start = reader.token()?;
        let mut indexed = Indexed {
            at: dictionary,
            complete: true,
            keys: Default::default(),
            length: 0,
        };
        let (mut found, whole) = (None, left.is_none());
        loop {
            let token = if left == Some(0) {
                Token::DictionaryEnd
            } else {
                reader.token()?
            };
            left = left.map(|count| count.saturating_sub(1));
            match token {
                Token::DictionaryEnd => {
                    indexed.length =
                        u32::try_from(reader.position().saturating_sub(dictionary.offset()))
                            .unwrap_or(u32::MAX);
                    // Not kept when partial, or when the entries were rebuilt meanwhile:
                    // `dictionary` may then be another; locks taken in `set_rebuilt`'s order.
                    let current = self
                        .store
                        .rebuilt
                        .read()
                        .unwrap_or_else(PoisonError::into_inner);
                    if current.is_some() == rebuilt && whole {
                        *self
                            .store
                            .dictionary
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner) = Some(indexed);
                    }
                    drop(current);
                    return Ok(found);
                }
                Token::Name(name) => {
                    let start = reader.position();
                    let matches = name == key;
                    reader.set_keep(matches);
                    let value = reader.value(inner)?;
                    reader.set_keep(false);
                    self.charge(&mut reader)?;
                    if indexed.complete && !indexed.add(&name, start, &value) {
                        indexed.complete = false;
                    }
                    if matches {
                        found = Some(value);
                    }
                }
                Token::ArrayEnd
                | Token::ArrayStart
                | Token::DictionaryStart
                | Token::Integer(_)
                | Token::Keyword(_)
                | Token::Real(_)
                | Token::Reference(_)
                | Token::String(_) => return Err(self.malformed()),
            }
        }
    }

    /// Nesting depth of a dictionary's values.
    fn inner_depth(self) -> u32 {
        self.depth_limit().saturating_sub(1).max(1)
    }

    /// The input.
    pub(crate) const fn input(self) -> &'store Source {
        &self.store.source
    }

    /// Keeps `damaged`, the cross-reference stream at `offset` that failed to load
    /// (ISO 32000-2:2020, 7.5.8).
    pub(crate) fn keep_damaged(self, offset: u64, damaged: Damaged) {
        let mut sections = self
            .store
            .sections
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if sections.damaged.insert(offset, damaged).is_none() {
            sections.bytes = sections.bytes.saturating_add(size_of::<(u64, Damaged)>());
        }
        drop(sections);
    }

    /// Keeps where a page lookup stopped, begun when [`Self::rebuilt`] was `rebuilt`, with the page
    /// tree root's id where indirect, unless these reads recorded a deviation, as reading the kids
    /// before again would record it again, or the store was rebuilt since, as it may then lead
    /// elsewhere.
    pub(crate) fn keep_descent(self, rebuilt: bool, root: Option<ObjectId>, descent: Descent) {
        if self
            .bounds
            .is_some_and(|bounds| bounds.warned.borrow().is_empty())
        {
            // Locks taken in `set_rebuilt`'s order.
            let current = self
                .store
                .rebuilt
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            if current.is_some() == rebuilt {
                *self
                    .store
                    .descent
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some((
                    rebuilt,
                    root.map_or(0, |id| id.generation),
                    root.map_or(0, |id| id.number),
                    descent,
                ));
            }
            drop(current);
        }
    }

    /// Keeps `found`, where the references of `id` lead, in a save, as what its changes hold,
    /// within the room, a quarter of the decoded limit and, under a [`Leads`], the memory budget
    /// (7.3.10).
    #[cfg(feature = "rendering")]
    pub(crate) fn keep_end(self, id: ObjectId, found: Lead) {
        let Some(bounds) = self.bounds else {
            return;
        };
        let most = self.decoded_limit() >> 2_u32;
        if FOLLOWED > most || bounds.room.get().is_some_and(|room| room < FOLLOWED) {
            return;
        }
        let held = bounds.ends_bytes();
        let Ok(mut ends) = bounds.ends.try_borrow_mut() else {
            return;
        };
        let key = (id.number, id.generation);
        if !ends.contains_key(&key)
            && (held.saturating_add(FOLLOWED) > most
                || (bounds.leads.get() && self.policy.take(FOLLOWED, self.operation).is_err()))
        {
            return;
        }
        if ends.insert(key, found).is_none() {
            drop(ends);
            bounds.set_holding(bounds.holding.get().saturating_add(FOLLOWED));
        }
    }

    /// Holds `section`, that at `offset`, unless held or [`Self::past`]: the store's object streams
    /// for page lookups give way, and the room of the operation shrinks (ISO 32000-2:2020, 7.5.4 and
    /// 7.5.8).
    pub(crate) fn keep_section(self, offset: u64, section: Section) -> Arc<Section> {
        if self.past() {
            return Arc::new(section);
        }
        let mut sections = self
            .store
            .sections
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(held) = sections.held.get(&offset) {
            return Arc::clone(held);
        }
        let bytes = section.bytes();
        let held = Arc::new(section);
        let _new = sections.held.insert(offset, Arc::clone(&held));
        sections.bytes = sections.bytes.saturating_add(bytes);
        drop(sections);
        if let Some(bounds) = self.bounds {
            // Short of room, the object streams kept give way.
            if bounds
                .room
                .get()
                .is_some_and(|room| room < u64::try_from(bytes).unwrap_or(u64::MAX))
                && let Ok(mut kept) = bounds.containers.try_borrow_mut()
            {
                let freed = kept.freeable().saturating_add(self.unpacked_total());
                kept.clear();
                drop(kept);
                self.drop_lookups();
                bounds.moved((freed, 0), self.decoded_limit());
            }
            bounds.moved((0, bytes), self.decoded_limit());
        }
        self.fit_unpacked();
        held
    }

    /// Keeps in the store the object streams these reads' bounds kept decoded, whole and listed,
    /// where they keep there what they read, the last last, as [`Self::fit_unpacked`] fits them
    /// (ISO 32000-2:2020, 7.5.7).
    pub(crate) fn keep_unpacked(self) {
        let Some(bounds) = self.bounds.filter(|found| found.unpacking) else {
            return;
        };
        let most = self.lookups_most();
        let kept = bounds.containers.borrow();
        for number in &kept.order {
            let Some(found) = kept.streams.get(number) else {
                continue;
            };
            let Some(Listing::Listed(first, ref members)) = found.members else {
                continue;
            };
            let pieces = found.data.borrow();
            let listed = unpacked_bytes(0, members.len());
            let held = self.unpacked(*number);
            if !pieces.complete || listed >= most || held.as_ref().is_some_and(|old| old.whole()) {
                continue;
            }
            // Too long to keep whole: from the member before where it was read last, as far as
            // fits, or, read before what was kept, half of that before it.
            let places = members
                .iter()
                .map(|&(_, offset)| first.saturating_add(offset));
            let (start, beside) = if unpacked_bytes(pieces.length, members.len()) > most {
                match bounds.read.get() {
                    Some((read, place)) if read == *number => (
                        place,
                        (
                            places.clone().filter(|&at| at < place).max(),
                            places.filter(|&at| at > place).min(),
                        ),
                    ),
                    Some(_) | None => continue,
                }
            } else {
                (0, (None, None))
            };
            // Kept, its members all listed.
            if held.as_ref().is_some_and(|old| {
                old.holds(start) && old.from == 0 && old.members.len() == members.len()
            }) {
                continue;
            }
            let last = usize::try_from(start)
                .unwrap_or(usize::MAX)
                .min(pieces.length);
            let room = most.saturating_sub(listed);
            let byte = |place: u64| usize::try_from(place).unwrap_or(usize::MAX);
            // Read before what was kept, as the read that placed that: the walk runs toward the
            // stream's start.
            let back = held
                .as_ref()
                .is_some_and(|old| old.start != u64::MAX && start < old.start);
            let backward = back && held.as_ref().is_some_and(|old| old.back);
            let until = match beside {
                (_, next) if backward => byte(next.unwrap_or(start).saturating_add(AHEAD))
                    .max(last.saturating_add(room >> 1_u32))
                    .min(last.saturating_add(room))
                    .max(room),
                (Some(before), _) if last.saturating_sub(byte(before)) <= room >> 1_u32 => {
                    byte(before).saturating_add(room)
                }
                _ => last.saturating_add(room),
            }
            .min(pieces.length);
            // Room bytes, where the stream is that long.
            let from = until.saturating_sub(room);
            let mut data = Vec::new();
            if data.try_reserve_exact(until.saturating_sub(from)).is_err() {
                continue;
            }
            for (piece, at) in pieces.parts.iter().zip((0_usize..).step_by(PIECE)) {
                let begin = from.saturating_sub(at).min(piece.len());
                let end = until.saturating_sub(at).min(piece.len());
                data.extend_from_slice(piece.get(begin..end).unwrap_or_default());
            }
            let unpacked = Arc::new(Unpacked {
                after: if until == pieces.length {
                    After::End
                } else {
                    After::More
                },
                again: if found.clean {
                    Again::Silent
                } else {
                    Again::Warns
                },
                back,
                data: data.into(),
                extent: found.extent,
                first,
                from: 0,
                lazy: false,
                members: members.clone(),
                number: *number,
                rebuilt: kept.rebuilt,
                start: u64::try_from(from).unwrap_or(u64::MAX),
            });
            drop(pieces);
            let mut store = self.store.cache.streams();
            store.retain(|old| old.number != *number || old.rebuilt != kept.rebuilt);
            store.push_back(unpacked);
            drop(store);
            self.fit_unpacked();
        }
    }

    /// Keeps `found` in the store in place of what it kept of that object stream, the last used,
    /// unless the store was rebuilt since it was read.
    fn keep_window(self, found: Arc<Unpacked>) {
        if found.rebuilt != self.store.is_rebuilt() {
            return;
        }
        let mut store = self.store.cache.streams();
        store.retain(|old| old.number != found.number || old.rebuilt != found.rebuilt);
        store.push_back(found);
        drop(store);
        self.fit_unpacked();
    }

    /// Whether reads keep object stream `number` decoded, or may: its members are then read there,
    /// not on in a sequence, which would hold it past its eviction.
    fn keeps(self, number: u32) -> bool {
        self.bounds.is_some_and(|bounds| {
            let mut kept = bounds.containers.borrow_mut();
            kept.renew(self.store.is_rebuilt());
            !kept.lazy.contains(&number)
        })
    }

    /// The bytes of the dictionary at `dictionary`, at most [`u32::MAX`], when [`Self::get`] read
    /// it last.
    pub(crate) fn last_length(self, dictionary: At) -> Option<u32> {
        self.store
            .dictionary
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .filter(|indexed| indexed.at == dictionary)
            .map(|indexed| indexed.length)
    }

    /// The integer `Length` of a stream in object `id`, in use, in an object stream only when
    /// `packed`; `None` when it is not (ISO 32000-2:2020, 7.3.8.2, 7.5.7).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`] for an object or cross-reference stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed; damage is `None`.
    fn length(self, id: ObjectId, packed: bool) -> Result<Option<u64>, PdfError> {
        let depth = self.depth_limit();
        let value = self.located(id).and_then(|found| match found {
            Some(mut reader) => reader.value(depth),
            None if packed => match self.entry(id.number)? {
                Some(entry) if entry.kind == XrefKind::Compressed && id.generation == 0 => {
                    self.packed(entry, id.number, None)?.value(depth)
                }
                Some(_) | None => Ok(Value::Null),
            },
            None => Ok(Value::Null),
        });
        match value {
            Ok(found) => Ok(found.integer().and_then(|bytes| u64::try_from(bytes).ok())),
            Err(error) if error.code() == ErrorCode::Malformed => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The end of `length` bytes of stream data from `start` when within `size` and `endstream`,
    /// or, none from `start` before it, `endobj` or `number generation obj`, follows in `input`,
    /// after white-space, and whether `endstream` does (ISO 32000-2:2020, 7.3.8.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn length_end<I>(
        self,
        input: I,
        start: u64,
        length: Option<u64>,
        size: u64,
    ) -> Result<Option<(u64, bool)>, PdfError>
    where
        I: Input,
    {
        let Some(end) = length
            .and_then(|bytes| start.checked_add(bytes))
            .filter(|end| *end <= size)
        else {
            return Ok(None);
        };
        let mut reader = Reader::new(input, end, self.operation);
        let mut ended = || -> Result<Option<bool>, PdfError> {
            Ok(match reader.next_token()? {
                Some(Token::Keyword(Keyword::EndStream)) => Some(true),
                Some(Token::Keyword(Keyword::EndObj)) => Some(false),
                Some(Token::Integer(_)) => {
                    (matches!(reader.next_token()?, Some(Token::Integer(_)))
                        && reader.next_token()? == Some(Token::Keyword(Keyword::Obj)))
                    .then_some(false)
                }
                Some(_) | None => None,
            })
        };
        let found = match ended() {
            Ok(found) => found,
            // Only damage means no `endstream`; the operation's end is not damage.
            Err(error) if error.code() == ErrorCode::Malformed => None,
            Err(error) => return Err(error),
        };
        if found == Some(false) && !self.strict() {
            // An `endstream` before `end` ends the data there.
            match self.find_endstream(start, size) {
                Ok(at) if at < end => return Ok(None),
                Ok(_) => {}
                Err(error) if error.code() == ErrorCode::Malformed => {}
                Err(error) => return Err(error),
            }
        }
        Ok(found.map(|endstream| (end, endstream)))
    }

    /// The members' places of the object stream at `extent` that `data` reads from its start,
    /// decoded as far as `First` first where kept in part; unlisted where too many or damaged
    /// (ISO 32000-2:2020, 7.5.7).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged dictionary, [`ErrorCode::Unsupported`] for an object stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn listing(self, mut data: Piecewise<'store>, extent: Extent) -> Result<Listing, PdfError> {
        if data.more.is_some() {
            // Its pairs end before `First`.
            let first = self
                .get(extent.dictionary, b"First")?
                .as_ref()
                .and_then(Value::integer)
                .and_then(|value| usize::try_from(value).ok())
                .unwrap_or_default();
            let mut scratch = [0_u8; 4096];
            while data.position < first && !data.alone {
                let wanted = first.saturating_sub(data.position).min(scratch.len());
                match data.pull(scratch.get_mut(..wanted).unwrap_or_default()) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(error) if error.code() == ErrorCode::Malformed => {
                        return Ok(Listing::Unlisted);
                    }
                    Err(error) => return Err(error),
                }
            }
            if data.alone {
                return Ok(Listing::Unlisted);
            }
        }
        let bytes = data.data.borrow().length;
        let kept = Box::new(Piecewise {
            alone: false,
            data: Rc::clone(&data.data),
            decoder: None,
            more: None,
            position: 0,
            resumes: None,
        });
        Ok(
            match object_stream::members(self, kept, extent.dictionary, bytes) {
                Ok(Some((first, members))) => Listing::Listed(first, members),
                // Too many, or damaged: read as outside renders.
                Ok(None) => Listing::Unlisted,
                Err(error) if error.code() == ErrorCode::Malformed => Listing::Unlisted,
                Err(error) => return Err(error),
            },
        )
    }

    /// A reader after the header of object `id`, in use in the file body; `None` when it is not.
    /// A header missing where the table puts it rebuilds the table (ISO 32000-2:2020, 7.3.10 and
    /// 7.5.4).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged header where the rebuilt entries put it, or damage when strict, [`ErrorCode::Unsupported`] for a cross-reference stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn located(self, id: ObjectId) -> Result<Option<Reader<Reads<'store>>>, PdfError> {
        if self.work().is_some_and(|work| work.left.get() == 0) {
            return Err(PdfError::new(ErrorCode::LimitExceeded, self.operation));
        }
        let _past = self.past_with(1);
        loop {
            let table = self.scanned.is_none() && !self.store.is_rebuilt();
            let (found, read) = self.checked(id.number, self.looked(id.number)?)?;
            let Some(entry) = found
                .filter(|kept| kept.kind == XrefKind::InUse && kept.generation == id.generation)
            else {
                return Ok(None);
            };
            if read.is_some() {
                return Ok(read);
            }
            match self.direct(entry.offset, id) {
                Ok(reader) => return Ok(Some(reader)),
                Err(error) if table && error.code() == ErrorCode::Malformed => {
                    self.repair(&error)?;
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// Whether the stored object `id` is an array of more than `most` items, counted without
    /// reading them into memory.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object or cross-reference stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    #[cfg(feature = "rendering")]
    pub(crate) fn longer(self, id: ObjectId, most: usize) -> Result<bool, PdfError> {
        let Value::Array(at) = self.resolve(id)? else {
            return Ok(false);
        };
        let mut reader = self.reader(at)?;
        drop(reader.token()?);
        for _ in 0..=most {
            let token = reader.item()?;
            if token == Token::ArrayEnd {
                return Ok(false);
            }
            drop(reader.complete(token, self.inner_depth(), true)?);
            self.charge(&mut reader)?;
        }
        Ok(true)
    }

    /// What `change` gives of what a page index lookup reckons, in one.
    fn look<T>(self, change: impl FnOnce(&mut Look) -> T) -> Option<T> {
        let kept = &self.bounds?.look;
        let mut look = kept.get()?;
        let found = change(&mut look);
        kept.set(Some(look));
        Some(found)
    }

    /// The entry of object `number` the table gives, and whether it gives it after a rebuild;
    /// the rebuilt one where the table is malformed, which rebuilds it, or past the numbers it
    /// declares (ISO 32000-2:2020, 7.5.4, 7.5.6 and 7.5.8).
    ///
    /// # Errors
    ///
    /// As [`Self::entry`].
    fn looked(self, number: u32) -> Result<(Option<XrefEntry>, bool), PdfError> {
        if self.scanned.is_some()
            || u64::from(number) >= self.store.declared && self.store.is_rebuilt()
        {
            return Ok((self.rebuilt_entry(number), false));
        }
        let table = || self.store.is_rebuilt();
        let looked = self.bounds.and_then(|bounds| {
            let held = bounds.entries.borrow();
            held.get(slot(number, held.len())).copied().flatten()
        });
        if let Some((held, found)) = looked
            && held == number
        {
            return Ok((found, table()));
        }
        let recent = || {
            self.store
                .recent
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        let hit = (*recent()).filter(|entry| entry.number == number);
        if hit.is_some() {
            return Ok((hit, table()));
        }
        let (found, further) = match self.fraying(|| xref::entry(self, self.store.newest, number)) {
            Err(error) if error.code() == ErrorCode::Malformed => {
                self.repair(&error)?;
                return Ok((self.rebuilt_entry(number), false));
            }
            other => other?,
        };
        if found.is_some() {
            *recent() = found;
        }
        if further {
            self.remember(number, found);
        }
        Ok((found, table()))
    }

    /// In a page index lookup, what the store keeps of object stream `number`, where reading it
    /// anew would raise no deviation.
    fn looked_at(self, number: u32) -> Option<Arc<Unpacked>> {
        let bounds = self.bounds.filter(|bounds| bounds.look.get().is_some())?;
        // Shorter than is kept whole, it is read to its end at once, which may raise one.
        let long = bounds.containers.borrow().lazy.contains(&number);
        let rebuilt = self.store.is_rebuilt();
        self.store
            .cache
            .streams()
            .iter()
            .find(|found| {
                found.number == number
                    && found.rebuilt == rebuilt
                    && found.again == Again::Silent
                    && (long || found.after == After::End)
            })
            .cloned()
    }

    /// What `read` gives as a page index lookup, which reads what the store keeps of object streams
    /// and keeps nothing there.
    #[cfg(feature = "rendering")]
    pub(crate) fn looking<T>(self, read: impl FnOnce() -> T) -> T {
        let set = |look| {
            if let Some(bounds) = self.bounds {
                bounds.look.set(look);
            }
        };
        set(Some(Look::default()));
        let found = read();
        set(None);
        found
    }

    /// The most bytes page lookups keep in the store: [`CONTAINERS`], a quarter of the decoded
    /// limit, at least [`LOOKUPS_LEAST`], and the decoded limit, less the sections held, and what
    /// the cache limit leaves.
    fn lookups_most(self) -> usize {
        let limit = usize::try_from(self.decoded_limit()).unwrap_or(usize::MAX);
        limit
            .min((limit >> 2_u32).max(LOOKUPS_LEAST))
            .min(CONTAINERS)
            .saturating_sub(self.section_bytes())
            .min(self.store.cache.room())
    }

    /// A [`ErrorCode::Malformed`] error.
    pub(crate) fn malformed(self) -> PdfError {
        PdfError::new(ErrorCode::Malformed, self.operation)
    }

    /// A reader at object `number`, at `entry`'s index in the object stream at `extent`, whose
    /// `First` and `N` are `counts` and whose data from its start is `data`, failing where
    /// [`object_stream::member`] does. The store keeps that data from the member before it on, with
    /// the places of those after, or, `backward`, half of it before the member, as
    /// [`window_start`] places it, [`WINDOW`] bytes at most, as far as [`Self::lookups_most`] leaves room, where it
    /// read the entries as when `rebuilt`, opening it `again` as given, and whether the member lay
    /// `back` before what was kept: each member read after would decode it again
    /// (ISO 32000-2:2020, 7.5.7).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for an index past `N`, damaged pairs or data, or a pair of another number, [`ErrorCode::Unsupported`] for an object stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn member_kept(
        self,
        data: Box<dyn Pull + 'store>,
        extent: Extent,
        (first, count): (u64, u64),
        (entry, number): (XrefEntry, u32),
        (rebuilt, back, backward): (bool, bool, bool),
        again: Again,
    ) -> Result<Reader<Feeder<'store>>, PdfError> {
        let raised = self.raises();
        let room = self.lookups_most().min(WINDOW);
        let index = u64::from(entry.index);
        let least = usize::try_from(AHEAD.saturating_mul(2)).unwrap_or(usize::MAX);
        if index >= count || room < least {
            return object_stream::member(self, data, (first, count), number, entry.index);
        }
        let mut teed = Teed {
            at: 0,
            copy: Vec::new(),
            data,
            failed: false,
            from: first,
            most: room,
            over: false,
        };
        // A quarter of the room for places, of 16 bytes each.
        let (from, mut members) =
            self.members_from(&mut teed, count, (entry, number), (room >> 6_u32, backward))?;
        let place = usize::try_from(entry.index)
            .ok()
            .and_then(|at| members.get(at.saturating_sub(from)))
            .and_then(|&(_, offset)| first.checked_add(offset))
            .ok_or_else(|| self.malformed())?;
        if teed.failed || teed.over {
            // Failed, or read past what can be kept: read anew, as without the store.
            let anew = self.unpack(extent)?;
            return object_stream::member(self, anew, (first, count), number, entry.index);
        }
        let most = room.saturating_sub(unpacked_bytes(0, members.len()));
        let begin = window_start(place, first, &members, (most, backward));
        let skip = usize::try_from(begin.saturating_sub(first)).unwrap_or(usize::MAX);
        drop(teed.copy.drain(..skip.min(teed.copy.len())));
        teed.from = begin;
        teed.most = most;
        let mut scratch = [0_u8; 4096];
        let after = loop {
            if teed.over {
                break After::More;
            }
            // Not past the decoded limit at once, so that what is kept ends where reads fail.
            let wanted = usize::try_from(self.decoded_limit().saturating_sub(teed.at))
                .unwrap_or(usize::MAX)
                .clamp(1, scratch.len());
            match teed.pull(scratch.get_mut(..wanted).unwrap_or_default()) {
                Ok(0) => break After::End,
                Ok(_) => {}
                // Past the decoded limit, decoded again when read past, so that it fails there;
                // elsewhere where reads fail depends on how much they read at once.
                Err(error) if error.code() == ErrorCode::LimitExceeded => break After::Limit,
                Err(_) => break After::Failed,
            }
        };
        if matches!(after, After::More | After::Failed) {
            let end = begin.saturating_add(u64::try_from(teed.copy.len()).unwrap_or(u64::MAX));
            members.retain(|&(_, offset)| first.saturating_add(offset) < end);
        }
        let found = Arc::new(Unpacked {
            after,
            again: if after == After::Failed || self.raises() != raised {
                Again::Warns
            } else {
                again
            },
            back,
            data: teed.copy.into(),
            extent,
            first,
            from,
            lazy: self.bounds.is_some(),
            members,
            number: entry.stream,
            rebuilt,
            start: begin,
        });
        if !found.holds(place) {
            // Damaged near the member: read anew, as without the store.
            drop(found);
            let anew = self.unpack(extent)?;
            return object_stream::member(self, anew, (first, count), number, entry.index);
        }
        self.keep_window(Arc::clone(&found));
        self.read_at(entry.stream, place);
        Ok(Reader::new(
            Feeder::at(self.windowed(found, place), place),
            place,
            self.operation,
        ))
    }

    /// A reader at object `number`, at the entry's index in a kept object stream, and where it
    /// starts in its data, its members' places read once, decoding on with the decoder `resumes`
    /// holds where given; none where it is not kept.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged dictionary or another number listed at the entry's index, [`ErrorCode::Unsupported`] for an object stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn member_start(
        self,
        entry: XrefEntry,
        number: u32,
        resumes: Option<&Resumes<'store>>,
    ) -> Result<Option<Member<'store>>, PdfError> {
        let Some(bounds) = self.bounds else {
            return Ok(None);
        };
        self.purge(resumes);
        let reader = |found: &Container, position| Piecewise {
            alone: false,
            data: Rc::clone(&found.data),
            decoder: None,
            more: bounds.kept.map(|_| (self, entry.stream, found.extent)),
            position,
            resumes: resumes.cloned(),
        };
        // Damaged, it is read from its start, as anew, so that it fails where that would.
        let sound = |found: &&Container| found.data.borrow().failed.is_none();
        let held = bounds
            .containers
            .borrow()
            .streams
            .get(&entry.stream)
            .filter(sound)
            .map(|found| (found.members.is_none(), reader(found, 0), found.extent));
        let Some((unlisted, data, extent)) = held else {
            return Ok(None);
        };
        if unlisted {
            let same = Rc::clone(&data.data);
            let listed = self.listing(data, extent)?;
            let mut kept = bounds.containers.borrow_mut();
            let Some(container) = kept
                .streams
                .get_mut(&entry.stream)
                .filter(|found| Rc::ptr_eq(&found.data, &same) && found.members.is_none())
            else {
                return Ok(None);
            };
            let before = container.bytes();
            container.members = Some(listed);
            let grown = container.bytes().saturating_sub(before);
            let was = kept.bytes;
            kept.bytes = kept.bytes.saturating_add(grown);
            kept.evict(Some(entry.stream), self.most_kept(bounds));
            let now = kept.bytes;
            drop(kept);
            bounds.moved((was, now), self.decoded_limit());
        }
        let kept = bounds.containers.borrow();
        let Some(listed) = kept.streams.get(&entry.stream).filter(sound) else {
            return Ok(None);
        };
        let Some(Listing::Listed(first, ref members)) = listed.members else {
            return Ok(None);
        };
        let index = usize::try_from(entry.index).unwrap_or(usize::MAX);
        match members.get(index) {
            Some(&(found, offset)) if found == number => {
                let start = first.checked_add(offset).ok_or_else(|| self.malformed())?;
                let at = usize::try_from(start).unwrap_or(usize::MAX);
                Ok(Some((reader(listed, at), start)))
            }
            Some(_) | None => Err(self.malformed()),
        }
    }

    /// The index of the first member listed and the places of those listed, at most `most`: all
    /// where that many, else from the one before member `number` at `entry`'s index on, or,
    /// `backward`, half of them before it; of the object stream of `count` members whose data from its
    /// start `teed` reads, failing where [`object_stream::member`] does; damaged after the member,
    /// those before the damage (ISO 32000-2:2020, 7.5.7).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for pairs or data damaged up to the member's pair or another number in it, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn members_from(
        self,
        teed: &mut Teed<'store>,
        count: u64,
        (entry, number): (XrefEntry, u32),
        (most, backward): (usize, bool),
    ) -> Result<(usize, Vec<(u32, u64)>), PdfError> {
        let index = u64::from(entry.index);
        let wide = u64::try_from(most).unwrap_or(u64::MAX);
        let mut from = if count <= wide {
            0
        } else if backward {
            index.saturating_add(1).saturating_sub(wide >> 1_u32)
        } else {
            index.saturating_sub(1)
        };
        let mut members = Vec::new();
        let mut reader = Reader::new(Feeder::new(Box::new(teed)), 0, self.operation);
        for position in 0..count {
            let pair = if position > index {
                if members.len() >= most {
                    break;
                }
                match (reader.token(), reader.token()) {
                    (Ok(Token::Integer(found)), Ok(Token::Integer(at))) => (found, at),
                    _ => break,
                }
            } else {
                let (Token::Integer(found), Token::Integer(at)) =
                    (reader.token()?, reader.token()?)
                else {
                    return Err(self.malformed());
                };
                (found, at)
            };
            let converted = (u32::try_from(pair.0), u64::try_from(pair.1));
            match position.cmp(&index) {
                Ordering::Equal => match converted {
                    (Ok(found), Ok(at)) if found == number => members.push((found, at)),
                    _ => return Err(self.malformed()),
                },
                Ordering::Greater => {
                    let (Ok(found), Ok(at)) = converted else {
                        break;
                    };
                    members.push((found, at));
                }
                Ordering::Less if position >= from => {
                    if let (Ok(found), Ok(at)) = converted {
                        members.push((found, at));
                    } else {
                        // Unlisted before the member: listed from it on.
                        members.clear();
                        from = index;
                    }
                }
                Ordering::Less => {}
            }
        }
        self.charge(&mut reader)?;
        Ok((usize::try_from(from).unwrap_or(usize::MAX), members))
    }

    /// A charge to the memory budget of the document asking.
    pub(crate) const fn memory(self) -> Charge<'store> {
        self.policy.charge()
    }

    /// The most bytes of object streams `bounds` keep decoded in all: in a save, less the sections
    /// held.
    fn most_kept(self, bounds: &Bounds) -> usize {
        let most = bounds.most_kept();
        if bounds.kept.is_some() {
            most.saturating_sub(self.section_bytes())
        } else {
            most
        }
    }

    /// The offset of the newest cross-reference section, as `startxref` gives it (ISO
    /// 32000-2:2020, 7.5.5).
    pub(crate) const fn newest(self) -> u64 {
        self.store.newest
    }

    /// Object `id` in canonical syntax, a stream's dictionary for a stream; `null` when free or
    /// missing (ISO 32000-2:2020, 7.3.10).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, a key the cipher does not take or, when strict, no `endobj`, [`ErrorCode::Unsupported`] for an object or cross-reference stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn object(self, id: ObjectId) -> Result<String, PdfError> {
        self.object_unnumbered(id)
            .map_err(|error| error.in_object(id.number))
    }

    /// [`Self::object`], its errors without the object number.
    ///
    /// # Errors
    ///
    /// As [`Self::object`].
    fn object_unnumbered(self, id: ObjectId) -> Result<String, PdfError> {
        let depth = self.depth_limit();
        if let Some(mut reader) = self.located(id)? {
            let handler = self.strings(&mut reader, id)?;
            let mut strings = |bytes: Vec<u8>| match handler {
                Some(found) => found.string(id, &bytes, self.operation),
                None => Ok(bytes),
            };
            let mut ledger = self.policy.ledger();
            let text = reader.write(
                depth,
                &mut strings,
                self.bounds.is_none().then_some(&mut ledger),
            )?;
            match reader.next_token()? {
                Some(Token::Keyword(Keyword::EndObj | Keyword::Stream)) => {}
                Some(_) | None => {
                    self.deviation(
                        "7.3.10",
                        "endobj missing",
                        Some(id.number),
                        Some(reader.position()),
                    )?;
                }
            }
            return Ok(text);
        }
        match self.entry(id.number)? {
            Some(entry) if entry.kind == XrefKind::Compressed && id.generation == 0 => {
                let mut ledger = self.policy.ledger();
                self.packed(entry, id.number, None)?.write(
                    depth,
                    &mut Ok,
                    self.bounds.is_none().then_some(&mut ledger),
                )
            }
            Some(_) | None => Ok(String::from("null")),
        }
    }

    /// The operation errors name.
    pub(crate) const fn operation(self) -> &'static str {
        self.operation
    }

    /// Object `id` read into memory, its strings decrypted, a stream's data left in the source,
    /// read decrypted, so without its own `Crypt` filter; null when free or missing
    /// (ISO 32000-2:2020, 7.3.10, 7.4.10, 7.6.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object or a key the cipher does not take, [`ErrorCode::Unsupported`] for an object or cross-reference stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn owned(self, id: ObjectId) -> Result<Object, PdfError> {
        self.owned_from(id, None)
    }

    /// Object `id`, as [`Self::owned_from_unnumbered`] reads it but a stream's `Filter` and
    /// `DecodeParms` as they are, and whether its strings are encrypted on their own.
    ///
    /// # Errors
    ///
    /// As [`Objects::owned`].
    fn owned_as_stored(
        self,
        id: ObjectId,
        resumes: Option<&Resumes<'store>>,
    ) -> Result<(Object, bool), PdfError> {
        self.allow();
        let depth = self.depth_limit();
        if let Some(mut reader) = self.located(id)? {
            let handler = self.strings(&mut reader, id)?;
            let mut strings = |bytes: Vec<u8>| match handler {
                Some(found) => found.string(id, &bytes, self.operation),
                None => Ok(bytes),
            };
            reader.set_keep(true);
            let token = reader.item()?;
            let object = self.read(
                &mut reader,
                token,
                depth,
                &mut strings,
                &mut self.policy.ledger(),
            )?;
            let read = match object {
                Object::Dictionary(mut entries)
                    if reader.next_token()? == Some(Token::Keyword(Keyword::Stream)) =>
                {
                    entries.retain(|entry| entry.0 != b"Length");
                    Object::Stream(entries, Box::new(Data::Stored(id)))
                }
                other @ (Object::Array(_)
                | Object::Boolean(_)
                | Object::Dictionary(_)
                | Object::Integer(_)
                | Object::Name(_)
                | Object::Null
                | Object::Real(_)
                | Object::Reference(_)
                | Object::Stream(..)
                | Object::String(_)) => other,
            };
            return Ok((read, handler.is_some()));
        }
        let object = match self.entry(id.number)? {
            Some(entry) if entry.kind == XrefKind::Compressed && id.generation == 0 => {
                let mut reader = self.packed(entry, id.number, resumes)?;
                reader.set_keep(true);
                let token = reader.item()?;
                self.read(
                    &mut reader,
                    token,
                    depth,
                    &mut Ok,
                    &mut self.policy.ledger(),
                )?
            }
            Some(_) | None => Object::Null,
        };
        Ok((object, false))
    }

    /// The entries `keys` of the dictionary at `dictionary` in object `id`, each as
    /// [`Objects::owned_entry`] reads it, those missing left out.
    ///
    /// # Errors
    ///
    /// As [`Objects::owned_entry`].
    #[cfg(feature = "rendering")]
    pub(crate) fn owned_entries(
        self,
        id: ObjectId,
        dictionary: At,
        keys: &[&[u8]],
    ) -> Result<Vec<(Vec<u8>, Object)>, PdfError> {
        let mut entries = Vec::new();
        for &key in keys {
            if let Some(found) = self.owned_entry(id, dictionary, key)? {
                entries.push((key.to_vec(), found));
            }
        }
        Ok(entries)
    }

    /// The value of `key` of the dictionary at `dictionary` in object `id`, read into memory as
    /// [`Objects::owned`] reads it; the other entries are passed over unread, so a large one takes no
    /// memory (ISO 32000-2:2020, 7.3.7).
    ///
    /// # Errors
    ///
    /// As [`Objects::owned`].
    pub(crate) fn owned_entry(
        self,
        id: ObjectId,
        dictionary: At,
        key: &[u8],
    ) -> Result<Option<Object>, PdfError> {
        let Some(value) = self.get(dictionary, key)? else {
            return Ok(None);
        };
        // Strings in an object stream are not encrypted on their own (7.5.7, 7.6.2).
        let handler = self
            .security()
            .filter(|found| found.encrypts(id) && dictionary.packed().is_none());
        let mut strings = |bytes: Vec<u8>| match handler {
            Some(found) => found.string(id, &bytes, self.operation),
            None => Ok(bytes),
        };
        let at = match value {
            Value::Array(at) | Value::Dictionary(at) => at,
            Value::Boolean(flag) => return Ok(Some(Object::Boolean(flag))),
            Value::Integer(number) => return Ok(Some(Object::Integer(number))),
            Value::Name(name) => return Ok(Some(Object::Name(name))),
            Value::Null => return Ok(Some(Object::Null)),
            Value::Real(number) => return Ok(Some(Object::Real(number))),
            Value::Reference(target) => return Ok(Some(Object::Reference(target))),
            Value::String(bytes) => return Ok(Some(Object::String(strings(bytes)?))),
        };
        self.allow();
        let mut reader = self.reader(at)?;
        reader.set_keep(true);
        let token = reader.item()?;
        self.read(
            &mut reader,
            token,
            self.depth_limit(),
            &mut strings,
            &mut self.policy.ledger(),
        )
        .map(Some)
    }

    /// Object `id`, as [`Objects::owned`] reads it; a member of an object stream kept decodes on
    /// with the decoder `resumes` holds, where given.
    ///
    /// # Errors
    ///
    /// As [`Objects::owned`].
    fn owned_from(
        self,
        id: ObjectId,
        resumes: Option<&Resumes<'store>>,
    ) -> Result<Object, PdfError> {
        self.owned_from_unnumbered(id, resumes)
            .map_err(|error| error.in_object(id.number))
    }

    /// [`Self::owned_from`], its errors without the object number.
    ///
    /// # Errors
    ///
    /// As [`Objects::owned`].
    fn owned_from_unnumbered(
        self,
        id: ObjectId,
        resumes: Option<&Resumes<'store>>,
    ) -> Result<Object, PdfError> {
        let (object, encrypted) = self.owned_as_stored(id, resumes)?;
        let Object::Stream(mut entries, data) = object else {
            return Ok(object);
        };
        if encrypted {
            // Made direct, so an indirect `Crypt` filter is found.
            for entry in &mut entries {
                if matches!(entry.0.as_slice(), b"Filter" | b"DecodeParms") {
                    for _ in 0..self.depth_limit() {
                        let Object::Reference(target) = entry.1 else {
                            break;
                        };
                        let (found, _) = self
                            .owned_as_stored(target, None)
                            .map_err(|error| error.in_object(target.number))?;
                        // Neither may be a stream, whose own could lead back here without end.
                        if matches!(found, Object::Stream(..)) {
                            break;
                        }
                        entry.1 = found;
                    }
                }
            }
            entries = without_crypt(entries);
        }
        Ok(Object::Stream(entries, data))
    }

    /// Object `id`, as [`Objects::owned`] reads it; a member of an object stream is read on in
    /// `sequences` from the member read before, where that gives what reading it alone gives, else,
    /// unless that failed, under `kept` where given, which keeps its object stream decoded as far as
    /// read and the entries looked up.
    ///
    /// # Errors
    ///
    /// As [`Objects::owned`].
    pub(crate) fn owned_in(
        self,
        id: ObjectId,
        sequences: &mut Sequences<'store>,
        kept: Option<&'store Bounds>,
    ) -> Result<Object, PdfError> {
        sequences.renew(self.store.is_rebuilt());
        if let Some(entry) = kept
            .map_or(self, |bounds| self.within(bounds))
            .entry(id.number)?
            && entry.kind == XrefKind::Compressed
            && id.generation == 0
        {
            if !sequences.refuses(entry.stream) && !self.keeps(entry.stream) {
                match self.sequenced(id, entry, sequences) {
                    Ok(Some(object)) => return Ok(object),
                    Ok(None) => {}
                    // Read alone, so that it fails or not as it would alone.
                    Err(_) => sequences.fail(entry.stream),
                }
            }
            // Passed or given way to others: decoded again from its start, unless kept; past a
            // limit there, read alone.
            if let Some(bounds) = kept.filter(|_| !sequences.fails(entry.stream)) {
                match self
                    .within(bounds)
                    .owned_from(id, Some(sequences.resumes()))
                {
                    Err(error) if error.code() == ErrorCode::LimitExceeded => {}
                    found => return found,
                }
            }
        }
        self.owned(id)
    }

    /// The trailer dictionary read into memory, a damaged one's entries before the damage; without
    /// one, `Root` and `Info` found by scanning (ISO 32000-2:2020, 7.5.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged trailer, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn owned_trailer(self) -> Result<Object, PdfError> {
        let at = match self.store.trailer {
            Trailer::Dictionary(at) => at,
            Trailer::Salvaged(offset, _) => At::new(offset, None),
            Trailer::Scanned(root, info) => {
                return Ok(Object::Dictionary(
                    [(b"Root", root), (b"Info", info)]
                        .into_iter()
                        .filter_map(|(key, id)| Some((key.to_vec(), Object::Reference(id?))))
                        .collect(),
                ));
            }
        };
        let mut reader = self.reader(at)?;
        reader.set_keep(true);
        self.allow();
        let mut ledger = self.policy.ledger();
        self.room(&mut reader, &ledger);
        let token = reader.item()?;
        let Some(kept) = self.salvaged(at) else {
            return self.read(&mut reader, token, self.depth_limit(), &mut Ok, &mut ledger);
        };
        let mut entries = Vec::new();
        for _ in 0..kept {
            let Token::Name(key) = reader.item()? else {
                return Err(self.malformed());
            };
            self.hold(&mut ledger, key.len())?;
            self.room(&mut reader, &ledger);
            let item = reader.item()?;
            let value = self.read(&mut reader, item, self.inner_depth(), &mut Ok, &mut ledger)?;
            entries.push((key, value));
        }
        Ok(Object::Dictionary(last_values(entries)))
    }

    /// These objects, reporting progress through `pace` as their reads take work.
    #[cfg(feature = "rendering")]
    pub(crate) const fn paced<'view>(self, pace: &'view dyn Pacing) -> Objects<'view>
    where
        'store: 'view,
    {
        Objects {
            asked: self.asked,
            bounds: self.bounds,
            checked: self.checked,
            operation: self.operation,
            pace: Some(pace),
            policy: self.policy,
            scanned: self.scanned,
            store: self.store,
        }
    }

    /// A reader at object `number` in the object stream `entry` names, at the entry's index, a kept
    /// one decoding on with the decoder `resumes` holds, where given; failing before it, the error
    /// carries the object stream's number (ISO 32000-2:2020, 7.5.7).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for an object stream missing or damaged, an index past its `N` or another number at it, [`ErrorCode::Unsupported`] for an object or cross-reference stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn packed(
        self,
        entry: XrefEntry,
        number: u32,
        resumes: Option<&Resumes<'store>>,
    ) -> Result<Reader<Feeder<'store>>, PdfError> {
        self.packed_unnumbered(entry, number, resumes)
            .map_err(|error| error.in_object(entry.stream))
    }

    /// [`Self::packed`], its errors without the object number.
    ///
    /// # Errors
    ///
    /// As [`Self::packed`].
    fn packed_unnumbered(
        self,
        entry: XrefEntry,
        number: u32,
        resumes: Option<&Resumes<'store>>,
    ) -> Result<Reader<Feeder<'store>>, PdfError> {
        let rebuilt = self.store.is_rebuilt();
        let stored = self.unpacked(entry.stream);
        if let Some(found) = stored.as_ref()
            && let Some(place) = found.place(entry.index, number)
        {
            let start = place.map_err(|()| self.malformed())?;
            self.read_at(entry.stream, start);
            if found.holds(start) {
                let data = self.windowed(Arc::clone(found), start);
                let mut reader = Reader::new(Feeder::at(data, start), start, self.operation);
                reader.set_place(Some(entry.stream));
                self.bound(&mut reader);
                return Ok(reader);
            }
        }
        // Read before by page lookups as outside renders: not decoded whole first.
        if let Some(bounds) = self
            .bounds
            .filter(|_| self.unpacking() && stored.as_ref().is_some_and(|found| found.lazy))
        {
            let mut kept = bounds.containers.borrow_mut();
            kept.renew(rebuilt);
            if !kept.streams.contains_key(&entry.stream) {
                kept.not_kept(entry.stream);
            }
        }
        let raised = self.raises();
        let (data, extent) = self.container(entry.stream)?;
        let repeat = if self.raises() == raised
            && stored
                .as_ref()
                .is_none_or(|found| found.again == Again::Silent)
        {
            Again::Silent
        } else {
            Again::Warns
        };
        if let Some((held, start)) = self.member_start(entry, number, resumes)? {
            // Its members' places are known: only its own object is read.
            drop(data);
            self.read_at(entry.stream, start);
            let mut reader = Reader::new(Feeder::at(Box::new(held), start), start, self.operation);
            reader.set_place(Some(entry.stream));
            self.bound(&mut reader);
            return Ok(reader);
        }
        let counts = self.counts(entry.stream, extent.dictionary)?;
        let unkept = self.unpacking() && (self.bounds.is_none() || !self.keeps(entry.stream));
        let index = usize::try_from(entry.index).unwrap_or(usize::MAX);
        // Before what was kept, or read last.
        let back = stored.as_ref().is_some_and(|found| {
            found.place(entry.index, number).map_or_else(
                || index < found.from,
                |place| place.is_ok_and(|at| at < found.start),
            )
        });
        // As the read that placed that: the walk runs toward the stream's start.
        let backward = back && stored.as_ref().is_some_and(|found| found.back);
        let again = stored.is_some_and(|found| found.start != u64::MAX || found.from != index);
        let mut reader = if unkept && again {
            // Another member read before: kept from here on for the reads after.
            self.member_kept(
                data,
                extent,
                counts,
                (entry, number),
                (rebuilt, back, backward),
                repeat,
            )?
        } else {
            if unkept {
                // Marked read at `index`, holding nothing: one member read is not kept.
                self.keep_window(Arc::new(Unpacked {
                    after: After::More,
                    again: repeat,
                    back: false,
                    data: Arc::from([]),
                    extent,
                    first: counts.0,
                    from: index,
                    lazy: self.bounds.is_some(),
                    members: Vec::new(),
                    number: entry.stream,
                    rebuilt,
                    start: u64::MAX,
                }));
            }
            object_stream::member(self, data, counts, number, entry.index)?
        };
        reader.set_place(Some(entry.stream));
        self.bound(&mut reader);
        Ok(reader)
    }

    /// `data`, decoded from the start of object stream `number` at `extent`, as a save reads it:
    /// kept as far as read, unless evicted before; read past that, it decodes on where its decoder
    /// is held, else again from its start.
    fn partly(
        self,
        bounds: &Bounds,
        number: u32,
        extent: Extent,
        data: Box<dyn Pull + 'store>,
    ) -> Box<dyn Pull + 'store> {
        let mut kept = bounds.containers.borrow_mut();
        if kept.evicted.contains(&number) {
            kept.not_kept(number);
            return data;
        }
        let held = Rc::new(RefCell::new(Pieces::default()));
        kept.order.push_back(number);
        let _replaced = kept
            .streams
            .insert(number, Container::new(Rc::clone(&held), extent, false));
        drop(kept);
        Box::new(Piecewise {
            alone: false,
            data: held,
            decoder: Some((data, 0)),
            more: Some((self, number, extent)),
            position: 0,
            resumes: None,
        })
    }

    /// Whether a page index lookup that read again all it left out would have run out of work, so
    /// that what it finds must change nothing for others.
    pub(crate) fn past(self) -> bool {
        self.past_with(0)
    }

    /// [`Self::past`], or would with `more` work.
    fn past_with(self, more: u64) -> bool {
        // Elsewhere what a read costs again depends on what is kept.
        if !self.single() {
            return false;
        }
        let left = self.work().map_or(u64::MAX, Meter::left);
        self.look(|look| {
            look.past |= look
                .since
                .is_some_and(|since| look.tally.saturating_sub(since).saturating_add(more) > left);
            look.past
        })
        .unwrap_or_default()
    }

    /// Its Flate filters where the stream whose dictionary is at `dictionary` has only Flate
    /// filters and no parameters, or no filter and no encryption: a failure in its data then falls
    /// at the same byte for any read sizes, short of the decoded limit.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged dictionary or `Filter` array, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn plain(self, dictionary: At) -> Result<Option<usize>, PdfError> {
        if self.get(dictionary, b"DecodeParms")?.is_some() {
            return Ok(None);
        }
        let flate = |value: &Value| value.is_name(b"FlateDecode").then_some(1);
        Ok(match self.get(dictionary, b"Filter")? {
            None => self.store.security.is_none().then_some(0),
            Some(Value::Array(at)) => {
                let mut items = self.reader(at)?;
                let mut any = 0_usize;
                let mut all = true;
                loop {
                    match items.token()? {
                        Token::ArrayStart => {}
                        Token::ArrayEnd => break,
                        Token::Name(name) => {
                            any = any.saturating_add(1);
                            all &= name.as_slice() == b"FlateDecode";
                        }
                        Token::DictionaryEnd
                        | Token::DictionaryStart
                        | Token::Integer(_)
                        | Token::Keyword(_)
                        | Token::Real(_)
                        | Token::Reference(_)
                        | Token::String(_) => return Ok(None),
                    }
                }
                (any > 0 && all).then_some(any)
            }
            Some(ref single) => flate(single),
        })
    }

    /// Drops the decoders `resumes` holds, where given, of object streams given up since it last
    /// purged: each gives back what it counted.
    fn purge(self, resumes: Option<&Resumes<'store>>) {
        let Some((bounds, Ok(mut held))) =
            self.bounds.zip(resumes.map(|found| found.try_borrow_mut()))
        else {
            return;
        };
        let Ok(given_up) = bounds.containers.try_borrow().map(|kept| kept.given_up) else {
            return;
        };
        if held.purged != given_up {
            held.purged = given_up;
            held.resumes.retain(|found| !found.stale());
        }
    }

    /// The deviations the operation raised; none where not counted or [`Bounds::frayed`], so that
    /// another operation may raise others.
    #[cfg(feature = "rendering")]
    pub(crate) fn raised(self) -> Option<u64> {
        self.bounds
            .filter(|bounds| !bounds.frayed.get())
            .map(|bounds| bounds.raised.get())
    }

    /// The deviations the operation raised, or those raised outside any.
    pub(crate) fn raises(self) -> u64 {
        self.bounds.map_or_else(
            || self.store.raised.load(Atomic::Relaxed),
            |bounds| bounds.raised.get(),
        )
    }

    /// The object that starts with `token`, read into memory, nesting at most `depth` deep, its
    /// strings through `strings`; a dictionary keeps a repeated key's last value
    /// (ISO 32000-2:2020, 7.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged syntax, [`ErrorCode::LimitExceeded`] nested past `depth`, past what the object may take or the keep limit, or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed, those of `strings`; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged decoded data, [`ErrorCode::LimitExceeded`] past the decoded limit.
    fn read<I>(
        self,
        reader: &mut Reader<I>,
        token: Token,
        depth: u32,
        strings: &mut dyn FnMut(Vec<u8>) -> Result<Vec<u8>, PdfError>,
        ledger: &mut Ledger<'_>,
    ) -> Result<Object, PdfError>
    where
        I: Input,
    {
        let inner = || {
            depth
                .checked_sub(1)
                .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, self.operation))
        };
        self.hold(ledger, 0)?;
        self.charge(reader)?;
        Ok(match token {
            Token::ArrayStart => {
                let below = inner()?;
                let mut items = Vec::new();
                loop {
                    self.room(reader, ledger);
                    let item = reader.item()?;
                    if item == Token::ArrayEnd {
                        break Object::Array(items);
                    }
                    items.push(self.read(reader, item, below, strings, ledger)?);
                }
            }
            Token::DictionaryStart => {
                let below = inner()?;
                let mut entries: Vec<(Vec<u8>, Object)> = Vec::new();
                // A signature dictionary's `Contents` is not encrypted (7.6.2).
                let mut stored = false;
                loop {
                    self.room(reader, ledger);
                    match reader.item()? {
                        Token::DictionaryEnd => {
                            if stored && !signature(&entries) {
                                for entry in &mut entries {
                                    if let (b"Contents", &mut Object::String(ref mut bytes)) =
                                        (entry.0.as_slice(), &mut entry.1)
                                    {
                                        *bytes = strings(take(bytes))?;
                                    }
                                }
                            }
                            break Object::Dictionary(last_values(entries));
                        }
                        Token::Name(key) => {
                            self.hold(ledger, key.len())?;
                            self.room(reader, ledger);
                            let item = reader.item()?;
                            let value = if key == b"Contents" && matches!(item, Token::String(_)) {
                                stored = true;
                                self.read(reader, item, below, &mut Ok, ledger)?
                            } else {
                                self.read(reader, item, below, strings, ledger)?
                            };
                            entries.push((key, value));
                        }
                        Token::ArrayEnd
                        | Token::ArrayStart
                        | Token::DictionaryStart
                        | Token::Integer(_)
                        | Token::Keyword(_)
                        | Token::Real(_)
                        | Token::Reference(_)
                        | Token::String(_) => return Err(reader.malformed()),
                    }
                }
            }
            Token::Integer(value) => Object::Integer(value),
            Token::Keyword(Keyword::False) => Object::Boolean(false),
            Token::Keyword(Keyword::Null) => Object::Null,
            Token::Keyword(Keyword::True) => Object::Boolean(true),
            Token::Name(name) => {
                self.hold(ledger, name.len())?;
                Object::Name(name)
            }
            Token::Real(value) => Object::Real(value),
            Token::Reference(id) => Object::Reference(id),
            Token::String(bytes) => {
                self.hold(ledger, bytes.len())?;
                Object::String(strings(bytes)?)
            }
            Token::ArrayEnd
            | Token::DictionaryEnd
            | Token::Keyword(
                Keyword::EndObj
                | Keyword::EndStream
                | Keyword::Obj
                | Keyword::Other
                | Keyword::Reference
                | Keyword::Stream
                | Keyword::Trailer,
            ) => return Err(reader.malformed()),
        })
    }

    /// Records, in page lookups, that object stream `number` is read at `place`.
    fn read_at(self, number: u32, place: u64) {
        if let Some(bounds) = self.bounds.filter(|found| found.unpacking) {
            bounds.read.set(Some((number, place)));
        }
    }

    /// A reader at `at`.
    ///
    /// # Errors
    ///
    /// For `at` in an object stream, as [`Self::container`].
    pub(crate) fn reader(self, at: At) -> Result<Reader<Located<'store>>, PdfError> {
        let packed = at
            .packed()
            .map(|number| {
                self.read_at(number, at.offset());
                self.unpacked(number)
                    .filter(|found| found.holds(at.offset()))
                    .map_or_else(
                        || self.container(number).map(|(data, _)| Feeder::new(data)),
                        // Read from `at` on.
                        |found| Ok(Feeder::at(self.windowed(found, at.offset()), at.offset())),
                    )
            })
            .transpose()?;
        let input = Located::new(self.source(), packed);
        let mut reader = Reader::new(input, at.offset(), self.operation);
        reader.set_place(at.packed());
        self.bound(&mut reader);
        Ok(reader)
    }

    /// Whether the entries were rebuilt.
    pub(crate) fn rebuilt(self) -> bool {
        self.store.is_rebuilt()
    }

    /// The rebuilt entry of object `number`.
    fn rebuilt_entry(self, number: u32) -> Option<XrefEntry> {
        let find = |entries: &[XrefEntry]| {
            entries
                .binary_search_by_key(&number, |entry| entry.number)
                .ok()
                .and_then(|at| entries.get(at))
                .copied()
        };
        self.scanned.map_or_else(
            || {
                self.store
                    .rebuilt
                    .read()
                    .unwrap_or_else(PoisonError::into_inner)
                    .as_deref()
                    .and_then(find)
            },
            find,
        )
    }

    /// Counts a read a page index lookup left out, of `cost` as [`Self::reckoning`] gives it.
    #[cfg(feature = "rendering")]
    pub(crate) fn reckon(self, cost: u64) {
        let _out = self.look(|look| {
            let _since = look.since.get_or_insert(0);
            look.tally = look.tally.saturating_add(cost);
        });
    }

    /// What `read` gives, and its work with that of the reads a page index lookup left out in it.
    #[cfg(feature = "rendering")]
    pub(crate) fn reckoning<T>(self, read: impl FnOnce() -> T) -> (T, u64) {
        let reckoned = || {
            let tally = self.look(|look| look.tally).unwrap_or_default();
            tally.wrapping_sub(self.work().map_or(u64::MAX, Meter::left))
        };
        let begun = reckoned();
        let found = read();
        (found, reckoned().wrapping_sub(begun))
    }

    /// Records that the cross-reference stream at `offset` failed with `room`, past it or the
    /// decoded limit.
    pub(crate) fn refuse_section(self, offset: u64, room: usize) {
        let mut sections = self
            .store
            .sections
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if sections.refused.len() >= LAZY {
            sections.refused.clear();
        }
        let most = sections.refused.entry(offset).or_default();
        *most = room.max(*most);
        drop(sections);
    }

    /// Whether the cross-reference stream at `offset` failed with as much room as `room` or more,
    /// so that it fails again.
    pub(crate) fn refused_section(self, offset: u64, room: usize) -> bool {
        self.store
            .sections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .refused
            .get(&offset)
            .is_some_and(|most| room <= *most)
    }

    /// Keeps what a lookup of object `number` found, where an operation keeps it, so that it is
    /// not looked up again.
    fn remember(self, number: u32, found: Option<XrefEntry>) {
        let Some(bounds) = self.bounds else {
            return;
        };
        let mut kept = bounds.entries.borrow_mut();
        if kept.is_empty() {
            kept.resize(RECENT, None);
        }
        let at = slot(number, kept.len());
        if let Some(place) = kept.get_mut(at) {
            *place = Some((number, found));
        }
    }

    /// Rebuilds the entries by scanning the file, once, keeping the trailer and security handler,
    /// for those the table cannot give, and records the deviation, where and in what object
    /// `cause` was found (ISO 32000-2:2020, 7.5.4).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] when strict, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn repair(self, cause: &PdfError) -> Result<(), PdfError> {
        // Reads charged to the operation, which repairs again if it ends first, the entries to
        // the store, whose they are; not paced, as the lock is held.
        let objects = Self { pace: None, ..self };
        self.ensure_free()?;
        let mut held = self
            .store
            .repairing
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.store.is_rebuilt() {
            return Ok(());
        }
        if held.1 {
            return Err(PdfError::new(ErrorCode::LimitExceeded, self.operation));
        }
        if self.past() {
            return Err(PdfError::new(ErrorCode::LimitExceeded, self.operation));
        }
        // Recorded before the scan, once, though a scan cut short is done again.
        if !held.0 {
            self.deviation(
                "7.5.4",
                "cross-reference table damaged or missing",
                cause.object_number(),
                cause.offset(),
            )?;
            held.0 = true;
        }
        let found = repair::scan(
            objects,
            self.store.policy.charge(),
            self.store.policy.object_limit(),
        )
        .and_then(|mut found| {
            let left = Cell::new(self.decoded_limit());
            objects.with_members(&mut found, (&left, &mut BTreeMap::new()))?;
            Ok(found)
        })
        .inspect_err(|error| {
            // Past a policy limit, not the operation's own work or room: fails again.
            held.1 = error.code() == ErrorCode::LimitExceeded
                && self.bounds.is_none()
                && !self.work().is_some_and(Meter::exhausted);
        })?;
        if self.past() {
            return Err(PdfError::new(ErrorCode::LimitExceeded, self.operation));
        }
        self.store.set_rebuilt(found);
        drop(held);
        Ok(())
    }

    /// Indirect object `id`; null when free or missing (ISO 32000-2:2020, 7.3.10).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object or cross-reference stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn resolve(self, id: ObjectId) -> Result<Value, PdfError> {
        self.resolve_unnumbered(id)
            .map_err(|error| error.in_object(id.number))
    }

    /// [`Self::resolve`], its errors without the object number.
    ///
    /// # Errors
    ///
    /// As [`Self::resolve`].
    fn resolve_unnumbered(self, id: ObjectId) -> Result<Value, PdfError> {
        let depth = self.depth_limit();
        if let Some(mut reader) = self.located(id)? {
            return reader.head(depth);
        }
        match self.entry(id.number)? {
            Some(entry) if entry.kind == XrefKind::Compressed && id.generation == 0 => {
                self.packed(entry, id.number, None)?.head(depth)
            }
            Some(_) | None => Ok(Value::Null),
        }
    }

    /// Counts a decoder of object stream `number`, kept as `data`, as held where none is and the
    /// room allows, the other object streams kept giving way: whether it is counted.
    fn resumed(self, bounds: &Bounds, number: u32, data: &Rc<RefCell<Pieces>>) -> bool {
        let mut kept = bounds.containers.borrow_mut();
        let Some(container) = kept
            .streams
            .get_mut(&number)
            .filter(|found| Rc::ptr_eq(&found.data, data) && !found.resumed)
        else {
            return false;
        };
        if self
            .fits_room(u64::try_from(DECODER).unwrap_or(u64::MAX))
            .is_err()
        {
            return false;
        }
        container.resumed = true;
        kept.decoders = kept.decoders.saturating_add(1);
        let before = kept.bytes;
        kept.bytes = before.saturating_add(DECODER);
        kept.evict(Some(number), self.most_kept(bounds));
        let after = kept.bytes;
        drop(kept);
        bounds.moved((before, after), self.decoded_limit());
        true
    }

    /// Keeps a reader's next string or name within the room left for the object being read, under
    /// bounds, else in the memory budget beside what `ledger` holds, so that it fails while it
    /// grows.
    fn room<I>(self, reader: &mut Reader<I>, ledger: &Ledger<'_>)
    where
        I: Input,
    {
        match (self.holds(), self.bounds) {
            (_, None) => reader.set_budget(ledger.room()),
            (Some(bounds), Some(_)) => {
                // Counting what the object streams kept would free: `hold` has them give way.
                let more = bounds
                    .freeable(self.decoded_limit(), || self.unpacked_total())
                    .map_or(0, |found| found.0);
                let left = bounds
                    .held
                    .get()
                    .saturating_add(more)
                    .saturating_sub(OBJECT);
                reader.set_keep_limit(usize::try_from(left).unwrap_or(usize::MAX));
            }
            (None, Some(_)) => {}
        }
    }

    /// The trailer's `Root`, or without a trailer the catalog found by scanning
    /// (ISO 32000-2:2020, 7.5.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for neither, or as [`Self::get`].
    pub(crate) fn root(self) -> Result<Option<Value>, PdfError> {
        match self.store.trailer {
            Trailer::Dictionary(trailer) => self.get(trailer, b"Root"),
            Trailer::Salvaged(offset, _) => self.get(At::new(offset, None), b"Root"),
            Trailer::Scanned(Some(id), _) => Ok(Some(Value::Reference(id))),
            Trailer::Scanned(None, _) => Err(self.malformed()),
        }
    }

    /// The entries before the damage of the trailer at `at`, none where undamaged
    /// (ISO 32000-2:2020, 7.5.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] where the damage is in `Encrypt`'s value, so the file never reads as unencrypted (7.6.1); reading, but for other damaged syntax: [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn salvage(self, at: At) -> Result<Option<u32>, PdfError> {
        let mut reader = self.reader(at)?;
        let _start = reader.token()?;
        let mut kept = 0_u32;
        loop {
            let mut encrypt = false;
            let read = reader.token().and_then(|token| match token {
                Token::DictionaryEnd => Ok(false),
                Token::Name(key) => {
                    encrypt = key == b"Encrypt";
                    reader.value(self.inner_depth()).map(|_| true)
                }
                Token::ArrayEnd
                | Token::ArrayStart
                | Token::DictionaryStart
                | Token::Integer(_)
                | Token::Keyword(_)
                | Token::Real(_)
                | Token::Reference(_)
                | Token::String(_) => Err(self.malformed()),
            });
            self.charge(&mut reader)?;
            match read {
                Ok(true) => kept = kept.saturating_add(1),
                Ok(false) => return Ok(None),
                Err(error) if error.code() == ErrorCode::Malformed && !encrypt => {
                    return Ok(Some(kept));
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// The entries the store's trailer holds where it is at `at` and damaged, as
    /// [`Self::salvage`] found them.
    pub(crate) fn salvaged(self, at: At) -> Option<u32> {
        match self.store.trailer {
            Trailer::Salvaged(offset, kept) if at == At::new(offset, None) => Some(kept),
            Trailer::Dictionary(_) | Trailer::Salvaged(..) | Trailer::Scanned(..) => None,
        }
    }

    /// Whether the newest trailer is damaged, read only up to the damage (ISO 32000-2:2020, 7.5.5).
    pub(crate) const fn salvaged_trailer(self) -> bool {
        matches!(self.store.trailer, Trailer::Salvaged(..))
    }

    /// Where the first `endstream` from `start` lies, if any.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn search_endstream(self, start: u64, size: u64) -> Result<Option<u64>, PdfError> {
        let mut buffer = vec![0; SCAN];
        let mut at = start;
        let step = u64::try_from(SCAN.saturating_sub(ENDSTREAM.len())).unwrap_or(1);
        while at < size {
            let count = self.source().read(at, &mut buffer, self.operation)?;
            if let Some(found) = buffer
                .get(..count)
                .unwrap_or_default()
                .windows(ENDSTREAM.len())
                .position(|window| window == ENDSTREAM)
            {
                return Ok(Some(
                    at.saturating_add(u64::try_from(found).unwrap_or_default()),
                ));
            }
            at = at.saturating_add(step);
        }
        Ok(None)
    }

    /// The bytes of the sections held.
    pub(crate) fn section_bytes(self) -> usize {
        self.store
            .sections
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .bytes
    }

    /// The bytes another section may hold: the decoded limit less those held, and in an operation
    /// that counts its room, at most that room once the object streams kept give way.
    pub(crate) fn section_room(self) -> usize {
        let limit = usize::try_from(self.decoded_limit())
            .unwrap_or(usize::MAX)
            .saturating_sub(self.section_bytes());
        self.bounds
            .and_then(|bounds| {
                let room = bounds.room.get()?;
                let kept = bounds.containers.try_borrow().map_or(0, |kept| kept.bytes);
                let freed = kept.saturating_add(self.unpacked_total());
                Some(room.saturating_add(u64::try_from(freed).unwrap_or(u64::MAX)))
            })
            .map_or(limit, |room| {
                limit.min(usize::try_from(room).unwrap_or(usize::MAX))
            })
    }

    /// The security handler, when encrypted.
    pub(crate) fn security(self) -> Option<&'store Handler> {
        self.store.security.as_deref()
    }

    /// Object `id`, at `entry` in an object stream whose data is only Flate or not filtered,
    /// read on in `sequences`; none where it must be read alone.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for an object stream missing, damaged or not only Flate or unfiltered, or a damaged member, [`ErrorCode::Unsupported`] for an object or cross-reference stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn sequenced(
        self,
        id: ObjectId,
        entry: XrefEntry,
        sequences: &mut Sequences<'store>,
    ) -> Result<Option<Object>, PdfError> {
        let open = sequences.of(entry.stream, || {
            let (pairs, extent) = self.container(entry.stream)?;
            let dictionary = extent.dictionary;
            if self.plain(dictionary)?.is_none() {
                return Err(self.malformed());
            }
            let (data, _) = self.container(entry.stream)?;
            object_stream::sequence(self, (pairs, data), dictionary, entry.stream)
        })?;
        let Some(mut reader) = open.member(self, id.number, entry.index)? else {
            return Ok(None);
        };
        self.allow();
        reader.set_place(Some(entry.stream));
        self.bound(&mut reader);
        reader.set_keep(true);
        let token = reader.item()?;
        self.read(
            &mut reader,
            token,
            self.depth_limit(),
            &mut Ok,
            &mut self.policy.ledger(),
        )
        .map(Some)
    }

    /// Sets the bytes free beside what the operation holds, where it is bounded.
    #[cfg(feature = "rendering")]
    pub(crate) fn set_room(self, room: u64) {
        if let Some(bounds) = self.bounds {
            bounds.room.set(Some(room));
        }
    }

    /// Whether every object stream read is kept, and every object read fits in the least room reads
    /// are told of, so that reading them again gives none up.
    #[cfg(feature = "rendering")]
    pub(crate) fn settled(self) -> bool {
        self.bounds.is_some_and(|bounds| {
            bounds.containers.borrow().given_up == 0
                && bounds.largest.get() <= share(self.decoded_limit(), Some(CACHES))
        })
    }

    /// Whether one cross-reference table places every object, and no update: a read then costs the
    /// same again after the same read.
    fn single(self) -> bool {
        self.store.single && !self.store.is_rebuilt()
    }

    /// One more than the highest object number the cross-reference sections declare or the
    /// rebuilt entries hold; a trailer's `Size` is not trusted (ISO 32000-2:2020, 7.5.4, 7.5.5,
    /// 7.5.8).
    pub(crate) fn size(self) -> u32 {
        let declared = u32::try_from(self.store.declared).unwrap_or(u32::MAX);
        let held = self
            .store
            .rebuilt
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|entries| entries.last())
            .map_or(0, |entry| entry.number.saturating_add(1));
        declared.max(held)
    }

    /// Entries of a table indexed by object number below `next`: [`ErrorCode::LimitExceeded`]
    /// past the policy's objects, whatever a trailer's `Size` declares (ISO 32000-2:2020, 7.5.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the policy's objects.
    pub(crate) fn slots(self, next: u32) -> Result<usize, PdfError> {
        let limit = || PdfError::new(ErrorCode::LimitExceeded, self.operation);
        if u64::from(next) > self.store.policy.object_limit().saturating_add(1) {
            return Err(limit());
        }
        usize::try_from(next).map_err(|_error| limit())
    }

    /// The source.
    pub(crate) const fn source(self) -> Reads<'store> {
        Reads::new(&self.store.source, self.work())
    }

    /// The room a job begins with, as it counts it: the decoded limit and the caches less the
    /// object streams kept, which give way as it fills, what the save's changes hold and what
    /// enclosing jobs hold.
    #[cfg(feature = "rendering")]
    pub(crate) fn spare(self) -> u64 {
        self.decoded_limit()
            .saturating_add(CACHES)
            .saturating_sub(self.containers())
            .saturating_sub(self.holding())
            .saturating_sub(self.enclosing())
    }

    /// Whether `data` is what is kept of object stream `number`, or that cannot be told now.
    fn still_kept(self, number: u32, data: &Rc<RefCell<Pieces>>) -> bool {
        self.bounds.is_none_or(|bounds| {
            bounds.containers.try_borrow().map_or(true, |kept| {
                kept.streams
                    .get(&number)
                    .is_some_and(|found| Rc::ptr_eq(&found.data, data))
            })
        })
    }

    /// Whether the first deviation fails.
    pub(crate) const fn strict(self) -> bool {
        self.store.strict
    }

    /// The handler decrypting the strings of object `id`, whose value `reader` is at: none when
    /// unencrypted, for the `Encrypt` dictionary and for a cross-reference stream
    /// (ISO 32000-2:2020, 7.5.8.2 and 7.6.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn strings(
        self,
        reader: &mut Reader<Reads<'store>>,
        id: ObjectId,
    ) -> Result<Option<&'store Handler>, PdfError> {
        let Some(handler) = self.security().filter(|found| found.encrypts(id)) else {
            return Ok(None);
        };
        let start = reader.position();
        let head = reader.head(self.depth_limit())?;
        reader.seek(start);
        let xref = match head.dictionary() {
            Some(at) => self
                .get(at, b"Type")?
                .is_some_and(|kind| kind.is_name(b"XRef")),
            None => false,
        };
        Ok((!xref).then_some(handler))
    }

    /// These objects, read through `entries`, sorted by number, in place of the store's.
    pub(crate) const fn through<'view>(self, entries: &'view [XrefEntry]) -> Objects<'view>
    where
        'store: 'view,
    {
        Objects {
            asked: self.asked,
            bounds: self.bounds,
            checked: self.checked,
            operation: self.operation,
            pace: self.pace,
            policy: self.policy,
            scanned: Some(entries),
            store: self.store,
        }
    }

    /// Where the trailer dictionary is, where there is one (ISO 32000-2:2020, 7.5.5).
    #[cfg(feature = "rendering")]
    pub(crate) const fn trailer_at(self) -> Option<At> {
        match self.store.trailer {
            Trailer::Dictionary(at) => Some(at),
            Trailer::Salvaged(offset, _) => Some(At::new(offset, None)),
            Trailer::Scanned(..) => None,
        }
    }

    /// These objects, each object read not held to what one may take, as a split part rebuilds its
    /// pages.
    pub(crate) const fn unchecked(self) -> Self {
        Self {
            checked: false,
            ..self
        }
    }

    /// Has `reader` of object stream `number` at `extent`, kept in `bounds`, read on alone, the
    /// stream no longer kept: refused once for room where `crowded`, else read as outside renders.
    ///
    /// # Errors
    ///
    /// As [`Self::alone`].
    fn unkept(
        self,
        (bounds, reader): (&Bounds, &mut Piecewise<'store>),
        (number, extent): (u32, Extent),
        crowded: bool,
    ) -> Result<(), PdfError> {
        let mut kept = bounds.containers.borrow_mut();
        let before = kept.bytes;
        kept.forget(number, &reader.data);
        // No room: the caches give way first, and it is refused only when that was not enough.
        if crowded && kept.starved.insert(number) {
            kept.crowded = true;
        } else {
            kept.not_kept(number);
        }
        let after = kept.bytes;
        drop(kept);
        bounds.moved((before, after), self.decoded_limit());
        self.alone(reader, extent)
    }

    /// These objects, reporting no progress, nor the document asking.
    pub(crate) const fn unpaced(self) -> Self {
        Self {
            asked: match self.asked {
                Some(meter) => Some(Meter {
                    pace: None,
                    ..meter
                }),
                None => None,
            },
            pace: None,
            ..self
        }
    }

    /// The decoded data of the object stream at `extent`, its failures carrying its number
    /// (ISO 32000-2:2020, 7.5.7).
    ///
    /// # Errors
    ///
    /// As [`decoder`]: [`ErrorCode::Unsupported`] for a filter it cannot decode, [`ErrorCode::Malformed`] for a damaged dictionary or filter parameters or a key the cipher does not take, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn unpack(self, extent: Extent) -> Result<Box<dyn Pull + 'store>, PdfError> {
        let number = extent.id.number;
        let data = decoder(
            self,
            Some(extent.id),
            extent.start,
            extent.length,
            extent.dictionary,
            false,
        )
        .map_err(|error| error.in_object(number))?;
        Ok(Box::new(Numbered { data, number }))
    }

    /// Object stream `number` as the store keeps it decoded, where [`Self::unpacking`], now the
    /// last used, else as [`Self::looked_at`].
    fn unpacked(self, number: u32) -> Option<Arc<Unpacked>> {
        if !self.unpacking() {
            return self.looked_at(number);
        }
        let rebuilt = self.store.is_rebuilt();
        self.store.cache.enter();
        let mut kept = self.store.cache.streams();
        let at = kept
            .iter()
            .position(|found| found.number == number && found.rebuilt == rebuilt)?;
        let found = kept.remove(at)?;
        kept.push_back(Arc::clone(&found));
        drop(kept);
        Some(found)
    }

    /// The bytes of the object streams the store keeps decoded for page lookups.
    fn unpacked_total(self) -> usize {
        unpacked_sum(&self.store.cache.streams())
    }

    /// Whether reads use and keep what the store keeps decoded of object streams: page lookups and
    /// reads outside operations, through the store's entries.
    fn unpacking(self) -> bool {
        self.scanned.is_none() && self.bounds.is_none_or(|bounds| bounds.unpacking)
    }

    /// What `read` gives, a read a page index lookup left out and counted, now made.
    #[cfg(feature = "rendering")]
    pub(crate) fn unreckoned<T>(self, read: impl FnOnce() -> T) -> T {
        // None meanwhile, as its work is counted twice until taken back.
        let since = self.look(|look| look.since.take()).flatten();
        let (found, cost) = self.reckoning(read);
        let _since = self.look(|look| look.since = since.map(|made| made.saturating_add(cost)));
        found
    }

    /// The header's version (ISO 32000-2:2020, 7.5.2).
    pub(crate) const fn version(self) -> Version {
        self.store.version
    }

    /// Whether an object stream was refused for room since last asked, so that the caches give
    /// way.
    #[cfg(feature = "rendering")]
    pub(crate) fn wants_room(self) -> bool {
        self.bounds.is_some_and(|bounds| {
            let mut kept = bounds.containers.borrow_mut();
            let wanted = kept.crowded;
            kept.crowded = false;
            wanted
        })
    }

    /// The object looked up and the dictionary read last, each read again for less; none where not
    /// [`Self::single`].
    #[cfg(feature = "rendering")]
    pub(crate) fn warmth(self) -> Warmth {
        if !self.single() {
            return (None, None);
        }
        let recent = self
            .store
            .recent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .map(|entry| entry.number);
        let dictionary = self
            .store
            .dictionary
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|indexed| indexed.at);
        (recent, dictionary)
    }

    /// Whether the operation recorded as many deviations as the warning limit: one it records again
    /// then counts, once for each clause and message.
    #[cfg(feature = "rendering")]
    pub(crate) fn warned_out(self) -> bool {
        let limit = usize::try_from(self.store.policy.warning_limit()).unwrap_or(usize::MAX);
        self.bounds
            .is_some_and(|bounds| bounds.warned.borrow().len() >= limit)
    }

    /// All of `data`, of object stream `number`, to be kept in a render's `bounds`, those kept
    /// first giving way as it grows, so that they and it fit.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where what is kept cannot grow; as `data`'s [`Pull::pull`], [`ErrorCode::Malformed`] for damaged data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn whole(self, bounds: &Bounds, data: &mut dyn Pull, number: u32) -> Result<Whole, PdfError> {
        let mut held = Pieces::default();
        let mut buffer = [0_u8; 4096];
        loop {
            let count = data.pull(&mut buffer)?;
            if count == 0 {
                held.complete = true;
                return Ok(Whole::Held(held));
            }
            let grown = held.length.saturating_add(count);
            if grown > CONTAINER {
                return Ok(Whole::Long);
            }
            if self
                .fits_room(u64::try_from(grown).unwrap_or(u64::MAX))
                .is_err()
            {
                return Ok(Whole::Crowded);
            }
            bounds
                .containers
                .borrow_mut()
                .evict(Some(number), CONTAINERS.saturating_sub(grown));
            held.extend(buffer.get(..count).unwrap_or_default(), self.operation)?;
        }
    }

    /// A reader of what the store keeps of an object stream, `found`, from `place` on.
    fn windowed(self, found: Arc<Unpacked>, place: u64) -> Box<dyn Pull + 'store> {
        Box::new(Windowed {
            decoder: None,
            found,
            objects: self,
            position: place,
        })
    }

    /// Adds to the entries `found` the objects of those object streams it found that its entries
    /// place where they are, up to the object limit, read through its entries, decoding at most
    /// `left` in all, how far kept in `marks` by offset (ISO 32000-2:2020, 7.5.7).
    ///
    /// # Errors
    ///
    /// As [`repair::Found::add_members`]: [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn with_members(
        self,
        found: &mut repair::Found<'_>,
        decoded: (&Cell<u64>, &mut BTreeMap<u64, u64>),
    ) -> Result<(), PdfError> {
        let entries = found.entries();
        let left = self
            .store
            .policy
            .object_limit()
            .saturating_sub(u64::try_from(entries.len()).unwrap_or(u64::MAX));
        let mut charge = self.memory();
        let mut newest = Vec::new();
        charge.reserve(&mut newest, found.streams().len(), self.operation)?;
        newest.extend(found.streams().iter().copied().filter(|&(offset, id)| {
            entries
                .binary_search_by_key(&id.number, |entry| entry.number)
                .ok()
                .and_then(|at| entries.get(at))
                .is_some_and(|entry| entry.offset == offset)
        }));
        found.add_members(self, &newest, left, decoded)
    }

    /// These objects, read and decoded within `bounds`.
    pub(crate) const fn within<'view>(self, bounds: &'view Bounds) -> Objects<'view>
    where
        'store: 'view,
    {
        Objects {
            asked: self.asked,
            bounds: Some(bounds),
            checked: self.checked,
            operation: self.operation,
            pace: self.pace,
            policy: self.policy,
            scanned: self.scanned,
            store: self.store,
        }
    }

    /// Fails once this thread was served more than `limit` bytes, as
    /// [`Overlay::walk_limit`](crate::overlay::Overlay::walk_limit) sets it for a page tree walk.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past `limit`.
    pub(crate) fn within_walk(self, limit: u64) -> Result<(), PdfError> {
        if input::served() > limit {
            Err(PdfError::new(ErrorCode::LimitExceeded, self.operation))
        } else {
            Ok(())
        }
    }

    /// The work left, where it is bounded.
    pub(crate) const fn work(self) -> Option<Meter<'store>> {
        match self.bounds {
            Some(bounds) => Some(Meter {
                left: &bounds.work,
                pace: self.pace,
            }),
            None => self.asked,
        }
    }

    /// Work units an operation may take at most, beside its own limit.
    #[cfg(feature = "work-count")]
    pub(crate) fn work_limit(self) -> u64 {
        self.store.policy.work_limit()
    }

    /// These objects, unbounded, their reads taking work from `left`.
    pub(crate) const fn worked<'view>(self, left: &'view Cell<u64>) -> Objects<'view>
    where
        'store: 'view,
    {
        Objects {
            asked: Some(Meter {
                left,
                pace: self.pace,
            }),
            bounds: None,
            checked: self.checked,
            operation: self.operation,
            pace: self.pace,
            policy: self.policy,
            scanned: self.scanned,
            store: self.store,
        }
    }
}

/// What reports progress and staleness as work is taken.
pub(crate) trait Pacing {
    /// Reports progress and checks staleness when due.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Cancelled`] when the caller cancels, [`ErrorCode::StaleHandle`] once the document
    /// changed.
    fn pace(&self) -> Result<(), PdfError>;
}

/// An object stream's data decoded, in pieces of [`PIECE`] bytes but the last, so that none is
/// copied as it grows.
#[derive(Default)]
struct Pieces {
    /// Whether it is all the data.
    complete: bool,
    /// The failure that ends it, its code, operation and object number: a read past its end
    /// fails so.
    failed: Option<(ErrorCode, &'static str, Option<u32>)>,
    /// Its bytes.
    length: usize,
    /// The pieces.
    parts: Vec<Vec<u8>>,
}

impl Pieces {
    /// The bytes it takes.
    fn bytes(&self) -> usize {
        self.parts
            .iter()
            .fold(self.parts.capacity().saturating_mul(SLOT), |sum, piece| {
                sum.saturating_add(piece.capacity())
            })
    }

    /// Appends `bytes`; [`ErrorCode::BudgetExceeded`] where it cannot grow.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where it cannot grow.
    fn extend(&mut self, mut bytes: &[u8], operation: &'static str) -> Result<(), PdfError> {
        let failed = || PdfError::new(ErrorCode::BudgetExceeded, operation);
        while !bytes.is_empty() {
            if self.parts.last().is_none_or(|last| last.len() >= PIECE) {
                // Each after the first is made whole at once.
                let mut piece = Vec::new();
                if !self.parts.is_empty() {
                    piece.try_reserve_exact(PIECE).map_err(|_error| failed())?;
                }
                self.parts.try_reserve(1).map_err(|_error| failed())?;
                self.parts.push(piece);
            }
            let Some(last) = self.parts.last_mut() else {
                break;
            };
            let (now, rest) = bytes
                .split_at_checked(PIECE.saturating_sub(last.len()).min(bytes.len()))
                .unwrap_or((bytes, &[]));
            // The first grows as it fills, to a piece at most.
            let wanted = last
                .len()
                .saturating_add(now.len())
                .max(last.capacity().saturating_mul(2))
                .min(PIECE);
            last.try_reserve_exact(wanted.saturating_sub(last.len()))
                .map_err(|_error| failed())?;
            last.extend_from_slice(now);
            self.length = self.length.saturating_add(now.len());
            bytes = rest;
        }
        Ok(())
    }
}

/// Reads [`Pieces`] from a byte on; in a save, it decodes more of an object stream kept in part
/// as it reads past what is kept.
struct Piecewise<'store> {
    /// Whether `decoder` reads on alone: the object stream is no longer kept.
    alone: bool,
    /// What it reads.
    data: Rc<RefCell<Pieces>>,
    /// A decoder of the object stream and the bytes it decoded, kept to resume.
    decoder: Option<(Box<dyn Pull + 'store>, usize)>,
    /// In a save, the objects that decode more, the object stream's number and where it is.
    more: Option<(Objects<'store>, u32, Extent)>,
    /// The next unread byte.
    position: usize,
    /// In a save, where decoders of the object streams kept are held between reads.
    resumes: Option<Resumes<'store>>,
}

impl<'store> Piecewise<'store> {
    /// Fills `buf` from what is kept; returns the count.
    ///
    /// # Errors
    ///
    /// None.
    fn copy(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let data = self.data.borrow();
        let mut count = 0_usize;
        while let Some(rest) = buf.get_mut(count..).filter(|rest| !rest.is_empty()) {
            let piece = self
                .position
                .checked_div(PIECE)
                .and_then(|at| data.parts.get(at));
            let from = self.position.checked_rem(PIECE).unwrap_or_default();
            let Some(mut held) = piece
                .and_then(|found| found.get(from..))
                .filter(|held| !held.is_empty())
            else {
                break;
            };
            let pulled = held.pull(rest)?;
            count = count.saturating_add(pulled);
            self.position = self.position.saturating_add(pulled);
        }
        Ok(count)
    }

    /// None at the end of what is kept, or the failure that ends it there.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] where decoding failed there.
    fn end(&self) -> Result<usize, PdfError> {
        self.data
            .borrow()
            .failed
            .map_or(Ok(0), |(code, operation, object_number)| {
                Err(PdfError {
                    object_number,
                    ..PdfError::new(code, operation)
                })
            })
    }

    /// The decoder held where what it reads ends, taken, where one is.
    fn resumed(&self) -> Option<Resume<'store>> {
        let mut held = self.resumes.as_ref()?.borrow_mut();
        let data = Rc::downgrade(&self.data);
        let at = held
            .resumes
            .iter()
            .position(|found| Weak::ptr_eq(&found.data, &data))?;
        Some(held.resumes.swap_remove(at))
    }
}

impl Pull for Piecewise<'_> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        if !self.alone {
            match self.more {
                // Given way while read: read on alone, so that what was kept is freed.
                Some((objects, number, extent)) if !objects.still_kept(number, &self.data) => {
                    objects.alone(self, extent)?;
                }
                more => {
                    let count = self.copy(buf)?;
                    if count > 0 || buf.is_empty() || self.data.borrow().complete {
                        return Ok(count);
                    }
                    let Some((objects, number, extent)) =
                        more.filter(|_| self.data.borrow().failed.is_none())
                    else {
                        return self.end();
                    };
                    objects.grow(self, number, extent, buf.len())?;
                    if !self.alone {
                        let copied = self.copy(buf)?;
                        return if copied > 0 { Ok(copied) } else { self.end() };
                    }
                }
            }
        }
        let count = self
            .decoder
            .as_mut()
            .map_or(Ok(0), |found| found.0.pull(buf))?;
        self.position = self.position.saturating_add(count);
        Ok(count)
    }
}

/// An entry looked up: its number and what was found.
type Recent = Option<(u32, Option<XrefEntry>)>;

/// A decoder of an object stream a save keeps, held where what is kept of it ends; dropped, it
/// gives back what it counted.
pub(crate) struct Resume<'store> {
    /// What counts it.
    bounds: &'store Bounds,
    /// What is kept of it.
    data: Weak<RefCell<Pieces>>,
    /// The decoder and the bytes it decoded, taken while it decodes on.
    decoder: Option<(Box<dyn Pull + 'store>, usize)>,
    /// The decoded limit.
    limit: u64,
    /// The object stream's number.
    number: u32,
}

impl Resume<'_> {
    /// Whether its object stream was given up.
    fn stale(&self) -> bool {
        self.bounds
            .containers
            .try_borrow_mut()
            .is_ok_and(|mut kept| kept.held(self.number, &self.data).is_none())
    }
}

impl Drop for Resume<'_> {
    fn drop(&mut self) {
        let Ok(mut kept) = self.bounds.containers.try_borrow_mut() else {
            return;
        };
        let before = kept.bytes;
        if let Some(container) = kept.held(self.number, &self.data) {
            container.resumed = false;
        }
        kept.decoders = kept.decoders.saturating_sub(1);
        kept.bytes = before.saturating_sub(DECODER);
        let after = kept.bytes;
        drop(kept);
        self.bounds.moved((before, after), self.limit);
    }
}

/// Where a save holds [`Decoders`].
pub(crate) type Resumes<'store> = Rc<RefCell<Decoders<'store>>>;

/// Cross-reference streams' sections held, and their bytes.
#[derive(Debug, Default)]
struct Sections {
    /// The bytes of `held` and `damaged`.
    bytes: usize,
    /// Sections that failed to load, by offset, as [`Objects::keep_damaged`] keeps them.
    damaged: BTreeMap<u64, Damaged>,
    /// The sections, by offset.
    held: BTreeMap<u64, Arc<Section>>,
    /// Sections past the room or the decoded limit, by offset, at most [`LAZY`]: the most room
    /// each failed with, so that no less decodes it again.
    refused: BTreeMap<u64, usize>,
}

/// Bytes a document holds for a [`Spare`], taken from its memory budget, given back when dropped.
#[cfg(feature = "rendering")]
#[derive(Debug)]
pub(crate) struct Spared {
    /// The bytes.
    bytes: u64,
    /// The document's state.
    store: Arc<Store>,
}

#[cfg(feature = "rendering")]
impl Spared {
    /// Gives back those held.
    pub(crate) fn clear(&mut self) {
        self.store.policy.give_spare(take(&mut self.bytes));
    }

    /// Has `spare`, which holds them, give way in the memory budget.
    pub(crate) fn offer(&self, spare: sync::Weak<dyn Spare>) {
        self.store.policy.spare(spare);
    }

    /// Holds `bytes` more where they fit; whether they do.
    pub(crate) fn take(&mut self, bytes: u64) -> bool {
        let taken = self.store.policy.take_spare(bytes);
        if taken {
            self.bytes = self.bytes.saturating_add(bytes);
        }
        taken
    }
}

#[cfg(feature = "rendering")]
impl Drop for Spared {
    fn drop(&mut self) {
        self.clear();
    }
}

/// A document's shared state: its source, limits, where its objects are and its warnings.
#[derive(Debug)]
pub(crate) struct Store {
    /// What it keeps between calls.
    cache: Arc<Cache>,
    /// The predefined `CMap` files supplied, by name.
    #[cfg(feature = "rendering")]
    cmaps: BTreeMap<Vec<u8>, Source>,
    /// One more than the highest object number the cross-reference sections declare.
    declared: u64,
    /// Where the last page lookup kept stopped, whether the store was rebuilt then and the page
    /// tree root's generation and number, 0 where direct: each lookup would read every kid before
    /// again.
    descent: Mutex<Option<(bool, u16, u32, Descent)>>,
    /// The small dictionary read last, by key, so reading another key of it needs no new parse.
    dictionary: Mutex<Option<Indexed>>,
    /// The streams [`Objects::embedded`] found, once walked, whether the walk failed past a
    /// policy limit and whether the store was rebuilt when it began; held while it walks.
    embedded: Mutex<(Embedded, bool, bool)>,
    /// The last search for `endstream`: where it started and where it found the keyword.
    endstream: Mutex<Option<(u64, Option<u64>)>>,
    /// The offset of the newest cross-reference section, read on demand unless `rebuilt`.
    newest: u64,
    /// Its limits, and the memory budget reads outside bounds are charged to.
    policy: Policy,
    /// The deviations raised outside operations with bounds.
    raised: AtomicU64,
    /// Entries rebuilt by scanning the file, sorted by object number; their capacity is taken from
    /// `policy`'s memory budget until dropped.
    rebuilt: RwLock<Option<Vec<XrefEntry>>>,
    /// The entry looked up last, so reading it again needs no new lookup.
    recent: Mutex<Option<XrefEntry>>,
    /// Held while [`Objects::repair`] runs or a cross-reference stream's rows are decoded, so that
    /// one thread does either at a time; whether it recorded the table damaged, and whether it
    /// failed past a policy limit.
    repairing: Mutex<(bool, bool)>,
    /// Cross-reference streams' sections held, as [`Objects::keep_section`] keeps them.
    sections: Mutex<Sections>,
    /// The security handler, when encrypted; boxed, so that a document without one holds little.
    security: Option<Box<Handler>>,
    /// Whether the newest cross-reference section is a table, and no other is linked.
    single: bool,
    /// The source.
    source: Source,
    /// Whether a deviation fails.
    strict: bool,
    /// The newest trailer dictionary, else the catalog and Info found by scanning.
    trailer: Trailer,
    /// The header's version.
    version: Version,
    /// The deviations tolerated, from the first.
    warnings: Mutex<Option<Box<Warnings>>>,
}

impl Store {
    /// The objects, read for `operation`, and the call reading them, which must live as long.
    pub(crate) fn call(&self, operation: &'static str) -> (Call, Objects<'_>) {
        (Call::default(), self.objects(operation))
    }

    /// Fails with [`ErrorCode::LimitExceeded`] when more than the policy's objects are in use.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the policy's objects; counting those in use, as [`xref::in_use`], [`ErrorCode::Malformed`] for a damaged section or trailer or a loop in the `Prev` chain, [`ErrorCode::Unsupported`] for a cross-reference stream in a filter it cannot decode, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn count(&self, declared: u64) -> Result<(), PdfError> {
        let limit = self.policy.object_limit();
        let rebuilt = self
            .rebuilt
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(Vec::len);
        let used = match rebuilt {
            Some(entries) => u64::try_from(entries).unwrap_or(u64::MAX),
            None if declared > limit => xref::in_use(self.objects(OPEN), self.newest)?,
            None => declared,
        };
        if used > limit {
            Err(PdfError::new(ErrorCode::LimitExceeded, OPEN))
        } else {
            Ok(())
        }
    }

    /// The state of a document with no source, of `version`, with `policy`'s limits.
    ///
    /// # Errors
    ///
    /// None.
    pub(crate) fn create(
        policy: Option<&ResourcePolicy>,
        version: Version,
        cmaps: BTreeMap<Vec<u8>, Source>,
    ) -> Result<Self, PdfError> {
        let limits = Policy::new(policy);
        #[cfg(not(feature = "rendering"))]
        drop(cmaps);
        Ok(Self {
            cache: Cache::new(&limits),
            #[cfg(feature = "rendering")]
            cmaps,
            declared: 0,
            descent: Mutex::default(),
            dictionary: Mutex::default(),
            embedded: Mutex::default(),
            endstream: Mutex::default(),
            newest: 0,
            policy: limits,
            raised: AtomicU64::default(),
            rebuilt: RwLock::new(Some(Vec::new())),
            recent: Mutex::default(),
            repairing: Mutex::default(),
            sections: Mutex::default(),
            security: None,
            single: false,
            source: Source::from_bytes(&BytesSourceOptions {
                bytes: Arc::new(Vec::new()),
            })?,
            strict: false,
            trailer: Trailer::Scanned(None, None),
            version,
            warnings: Mutex::default(),
        })
    }

    /// How many warnings the limit kept out.
    pub(crate) fn dropped_warnings(&self) -> u64 {
        self.warnings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map_or(0, |warnings| warnings.dropped)
    }

    /// How the document is protected.
    pub(crate) fn encryption(&self) -> Encryption {
        self.security.as_deref().map_or_else(
            || Encryption {
                certificate: false,
                cipher: Cipher::Unencrypted,
                restrictions: Vec::new(),
            },
            Handler::encryption,
        )
    }

    /// The header's version, tolerating bytes before it (ISO 32000-2:2020, 7.5.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] if the source fails, [`ErrorCode::InvalidHeader`] for no header starting in the first [`HEADER_SEARCH`] bytes, [`ErrorCode::Malformed`] when strict for bytes before it or no end-of-line marker after it.
    fn header(&self) -> Result<Version, PdfError> {
        let mut first = [0; HEADER_SPAN];
        let first_count = self.source.read(0, &mut first, OPEN)?;
        if let Ok(version) = parse_header(first.get(..first_count).unwrap_or_default(), OPEN) {
            return Ok(version);
        }
        let mut found = None;
        let mut buffer = vec![0; HEADER_STEP + HEADER_SPAN];
        for base in (0..HEADER_SEARCH).step_by(HEADER_STEP) {
            let count =
                self.source
                    .read(u64::try_from(base).unwrap_or(u64::MAX), &mut buffer, OPEN)?;
            let read = buffer.get(..count).unwrap_or_default();
            found = read
                .iter()
                .take(HEADER_STEP)
                .enumerate()
                .filter(|&(_, byte)| *byte == b'%')
                .find_map(|(start, _)| {
                    read.get(start..)
                        .map(|rest| rest.get(..HEADER_SPAN).unwrap_or(rest))
                        .and_then(loose_header)
                        .map(|(version, unended)| (base.saturating_add(start), version, unended))
                });
            if found.is_some() || count <= HEADER_STEP {
                break;
            }
        }
        let (start, version, unended) =
            found.ok_or_else(|| PdfError::new(ErrorCode::InvalidHeader, OPEN))?;
        let objects = self.objects(OPEN);
        let at = u64::try_from(start).ok();
        if start > 0 {
            objects.deviation("7.5.2", "bytes before the header", None, at)?;
        }
        if unended {
            objects.deviation(
                "7.5.2",
                "header not ended by an end-of-line marker",
                None,
                at,
            )?;
        }
        Ok(version)
    }

    /// `bytes` held while the result lives, taken from the memory budget.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where they do not fit.
    pub(crate) fn hold(
        self: &Arc<Self>,
        bytes: u64,
        operation: &'static str,
    ) -> Result<Held, PdfError> {
        self.policy.take(bytes, operation)?;
        Ok(Held {
            bytes,
            store: Arc::clone(self),
        })
    }

    /// Whether the entries were rebuilt.
    fn is_rebuilt(&self) -> bool {
        self.rebuilt
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// `read` of the objects, read for `operation` as page lookups read them: object streams kept
    /// decoded while read, the last in the store for later lookups, as each call would decode them
    /// again from their start (ISO 32000-2:2020, 7.5.7).
    pub(crate) fn looked_up<T>(
        &self,
        operation: &'static str,
        read: impl FnOnce(Objects<'_>) -> T,
    ) -> T {
        let bounds = Bounds::lookups();
        let objects = self.objects(operation).unchecked().within(&bounds);
        let found = read(objects);
        objects.keep_unpacked();
        found
    }

    /// The objects, read for `operation`, part of a [`Call`].
    pub(crate) const fn objects(&self, operation: &'static str) -> Objects<'_> {
        Objects {
            asked: None,
            bounds: None,
            checked: true,
            operation,
            pace: None,
            policy: &self.policy,
            scanned: None,
            store: self,
        }
    }

    /// Reads `source` with `policy`'s limits, rebuilding a damaged cross-reference table unless
    /// `strict`, and authenticates `password` when encrypted (ISO 32000-2:2020, 7.5 and 7.6).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::InvalidHeader`] for no header, [`ErrorCode::InvalidPassword`] for a wrong password, [`ErrorCode::Unsupported`] for another security handler, `V` or `R`, or an object or cross-reference stream in an unknown filter, [`ErrorCode::Malformed`] for a damaged `Encrypt` dictionary, or damage when strict, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
    pub(crate) fn open(
        source: &Source,
        policy: Option<&ResourcePolicy>,
        strict: bool,
        (password, cmaps): (&str, BTreeMap<Vec<u8>, Source>),
    ) -> Result<Self, PdfError> {
        let limits = Policy::new(policy);
        #[cfg(not(feature = "rendering"))]
        drop(cmaps);
        let mut store = Self {
            cache: Cache::new(&limits),
            #[cfg(feature = "rendering")]
            cmaps,
            declared: 0,
            descent: Mutex::default(),
            dictionary: Mutex::default(),
            embedded: Mutex::default(),
            endstream: Mutex::default(),
            newest: 0,
            policy: limits,
            raised: AtomicU64::default(),
            rebuilt: RwLock::default(),
            recent: Mutex::default(),
            repairing: Mutex::default(),
            sections: Mutex::default(),
            security: None,
            single: false,
            source: source.clone(),
            strict,
            trailer: Trailer::Scanned(None, None),
            version: Version::default(),
            warnings: Mutex::default(),
        };
        store.version = store.header()?;
        let counted = store
            .sections(password)
            .and_then(|declared| store.count(declared).map_err(|error| (false, error)));
        match counted {
            Ok(()) => {}
            Err((_, error)) if error.code() != ErrorCode::Malformed || strict => {
                return Err(error);
            }
            Err((at_startxref, _)) => store.rebuild(at_startxref, password)?,
        }
        Ok(store)
    }

    /// Gives the deviations `bounds` kept the page index `page`.
    #[cfg(feature = "rendering")]
    pub(crate) fn paged(&self, bounds: &Bounds, page: u32) {
        if let Some(warnings) = self
            .warnings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            for &at in bounds.noted.borrow().iter() {
                if let Some(found) = warnings.kept.get_mut(at) {
                    found.page = Some(page);
                }
            }
        }
    }

    /// Indexes the objects found by scanning the file, the newest of each number, and the last
    /// trailer, else the last catalog and information dictionary unless encrypted, authenticating `password` when encrypted; records the
    /// deviation, of `startxref` when `at_startxref` and the file has cross-reference data, else of
    /// the table, a damaged trailer and the catalog taken (ISO 32000-2:2020, 7.5.4 and 7.5.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] when strict; as [`decryption::open`], [`ErrorCode::InvalidPassword`] for a wrong password, [`ErrorCode::Unsupported`] for another handler, `V` or `R`, or an object stream in an unknown filter, [`ErrorCode::Malformed`] for a damaged object or `Encrypt` dictionary; [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn rebuild(&mut self, at_startxref: bool, password: &str) -> Result<(), PdfError> {
        self.declared = 0;
        self.trailer = Trailer::Scanned(None, None);
        let mut found = repair::scan(
            self.objects(OPEN),
            self.policy.charge(),
            self.policy.object_limit(),
        )?;
        let trailer = repair::trailer(
            self.objects(OPEN).through(found.entries()),
            found.trailers(),
        )?;
        self.trailer = trailer.map_or(Trailer::Scanned(None, None), Trailer::read);
        self.security = trailer
            .map(|(at, _)| {
                decryption::open(self.objects(OPEN).through(found.entries()), at, password)
            })
            .transpose()?
            .flatten()
            .map(Box::new);
        let (left, mut marks) = (Cell::new(self.policy.decoded_limit()), BTreeMap::new());
        self.objects(OPEN)
            .with_members(&mut found, (&left, &mut marks))?;
        if trailer.is_none() {
            let (catalog, info) = repair::catalog(
                self.objects(OPEN).through(found.entries()),
                found.entries(),
                (&left, &marks),
            )?;
            self.trailer = Trailer::Scanned(catalog, info);
        }
        let xref = found.xref();
        self.set_rebuilt(found);
        *self
            .sections
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner) = Sections::default();
        let (clause, message) = if at_startxref && xref {
            ("7.5.5", "startxref wrong or missing")
        } else {
            ("7.5.4", "cross-reference table damaged or missing")
        };
        self.objects(OPEN).deviation(clause, message, None, None)?;
        if let Some((at, Some(_))) = trailer {
            self.objects(OPEN)
                .deviation("7.5.5", "trailer damaged", None, Some(at.offset()))?;
        }
        if let Trailer::Scanned(Some(catalog), _) = self.trailer {
            self.objects(OPEN).deviation(
                "7.5.5",
                "no trailer; catalog found by scanning",
                Some(catalog.number),
                None,
            )?;
        }
        self.count(0)
    }

    /// Sets the entries found by scanning the file, the table's still read first, and returns
    /// the catalog and information dictionary found, as [`repair::catalog`] finds them
    /// (ISO 32000-2:2020, 7.5.4 and 7.5.5).
    ///
    /// # Errors
    ///
    /// As [`Self::rebuild`].
    fn scanned(&self) -> Result<(Option<ObjectId>, Option<ObjectId>), PdfError> {
        let mut found = repair::scan(
            self.objects(OPEN),
            self.policy.charge(),
            self.policy.object_limit(),
        )?;
        let (left, mut marks) = (Cell::new(self.policy.decoded_limit()), BTreeMap::new());
        self.objects(OPEN)
            .with_members(&mut found, (&left, &mut marks))?;
        let both = repair::catalog(
            self.objects(OPEN).through(found.entries()),
            found.entries(),
            (&left, &marks),
        )?;
        self.set_rebuilt(found);
        Ok(both)
    }

    /// Locates the cross-reference sections and checks that the catalog and its page tree root
    /// are dictionaries, leaving a limit or an unsupported feature met there to later reads, after
    /// authenticating `password` when encrypted; returns the entries the sections declare. A
    /// damaged newest trailer reads as its entries before the damage, the catalog found by
    /// scanning where `Root` is not one of them, and fails where neither `Prev` nor object 0's
    /// entry is. A failure tells whether `startxref` led nowhere
    /// (ISO 32000-2:2020, 7.5.5 to 7.5.8, 7.6, 7.7.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged `startxref`, section, trailer, catalog or page tree root or a loop in the `Prev` chain, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget; as [`decryption::open`], also [`ErrorCode::InvalidPassword`] for a wrong password, [`ErrorCode::Unsupported`] for another handler, `V` or `R`, or an object stream in an unknown filter, [`ErrorCode::Malformed`] for a damaged `Encrypt` dictionary.
    fn sections(&mut self, password: &str) -> Result<u64, (bool, PdfError)> {
        let objects = self.objects(OPEN);
        let newest = xref::startxref(objects).map_err(|error| (true, error))?;
        if !xref::is_section(objects, newest).map_err(|error| (true, error))? {
            return Err((true, objects.malformed()));
        }
        let ((trailer, kept), declared, size, single) =
            xref::walk(objects, newest).map_err(|error| (false, error))?;
        self.declared = size;
        self.newest = newest;
        self.single = single;
        self.trailer = Trailer::read((trailer, kept));
        let opened = self.objects(OPEN);
        if kept.is_some() {
            // `Prev` perhaps after the damage: an update, without object 0's entry, is rebuilt
            // (ISO 32000-2:2020, 7.5.4 and 7.5.6).
            let prev = opened
                .get(trailer, b"Prev")
                .map_err(|error| (false, error))?;
            if prev.is_none()
                && xref::entry(opened, newest, 0)
                    .map_err(|error| (false, error))?
                    .0
                    .is_none()
            {
                return Err((false, opened.malformed()));
            }
            opened
                .deviation("7.5.5", "trailer damaged", None, Some(trailer.offset()))
                .map_err(|error| (false, error))?;
        }
        self.security = decryption::open(opened, trailer, password)
            .map_err(|error| (false, error))?
            .map(Box::new);
        let rootless = kept.is_some()
            && self
                .objects(OPEN)
                .get(trailer, b"Root")
                .map_err(|error| (false, error))?
                .is_none();
        if rootless {
            let (catalog, info) = self.scanned().map_err(|error| (false, error))?;
            self.trailer = Trailer::Scanned(catalog, info);
        }
        let checked = self.objects(OPEN);
        match checked
            .root()
            .and_then(|root| checked.dictionary(root))
            .and_then(|catalog| checked.get(catalog, b"Pages"))
            .and_then(|pages| checked.dictionary(pages))
        {
            Err(error) if matches!(error.code(), ErrorCode::Io | ErrorCode::Malformed) => {
                Err((false, error))
            }
            Ok(_) | Err(_) => Ok(declared),
        }
    }

    /// Sets the rebuilt entries, those `found` with their charge, forgetting the dictionary read
    /// before.
    fn set_rebuilt(&self, found: repair::Found<'_>) {
        let (entries, mut charge) = found.into_entries();
        let _kept = charge.keep(reserved::<XrefEntry>(entries.capacity()));
        let mut rebuilt = self.rebuilt.write().unwrap_or_else(PoisonError::into_inner);
        *rebuilt = Some(entries);
        *self
            .dictionary
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        drop(rebuilt);
    }

    /// The deviations tolerated so far, up to the limit.
    pub(crate) fn warnings(&self) -> Vec<Deviation> {
        self.warnings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map_or_else(Vec::new, |warnings| warnings.kept.clone())
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        let rebuilt = self
            .rebuilt
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        let capacity = rebuilt.as_ref().map_or(0, Vec::capacity);
        self.policy.give(reserved::<XrefEntry>(capacity));
        let embedded = self
            .embedded
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .0
            .as_deref()
            .map_or(0, BTreeSet::len);
        self.policy.give(mapped::<u32, ()>(embedded));
    }
}

/// An object stream's decoded data, copying what it reads from a place on, up to a limit.
struct Teed<'store> {
    /// Where the next byte read is.
    at: u64,
    /// The copy, from `from` on.
    copy: Vec<u8>,
    /// The data.
    data: Box<dyn Pull + 'store>,
    /// Whether reading the data failed.
    failed: bool,
    /// Where the copy starts.
    from: u64,
    /// The most bytes copied.
    most: usize,
    /// Whether bytes past `most` were read.
    over: bool,
}

impl Pull for Teed<'_> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let count = self.data.pull(buf).inspect_err(|_| self.failed = true)?;
        let skip = usize::try_from(self.from.saturating_sub(self.at)).unwrap_or(usize::MAX);
        let read = buf.get(..count).unwrap_or_default();
        if let Some(copied) = read
            .get(skip..)
            .filter(|copied| !self.over && !copied.is_empty())
        {
            let room = self.most.saturating_sub(self.copy.len());
            let kept = copied.get(..room).unwrap_or(copied);
            if self.copy.try_reserve(kept.len()).is_ok() {
                self.copy.extend_from_slice(kept);
                self.over = kept.len() < copied.len();
            } else {
                self.over = true;
            }
        }
        self.at = self
            .at
            .saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
        Ok(count)
    }
}

/// A store's trailer.
#[derive(Debug)]
enum Trailer {
    /// Where the newest trailer dictionary is.
    Dictionary(At),
    /// Where a damaged one is and the entries before the damage, all it holds
    /// (ISO 32000-2:2020, 7.5.5).
    Salvaged(u64, u32),
    /// None: the catalog and document information dictionary found by scanning, if any
    /// (ISO 32000-2:2020, 7.5.5 and 14.3.3).
    Scanned(Option<ObjectId>, Option<ObjectId>),
}

impl Trailer {
    /// The trailer at `at`, damaged where it holds only its first `kept` entries.
    const fn read((at, kept): TrailerAt) -> Self {
        match kept {
            Some(count) => Self::Salvaged(at.offset(), count),
            None => Self::Dictionary(at),
        }
    }
}

/// An object stream the store keeps decoded, whole or from a place on, with its members' places
/// (ISO 32000-2:2020, 7.5.7).
#[derive(Debug)]
struct Unpacked {
    /// What follows `data`.
    after: After,
    /// What another read of it as far as kept does.
    again: Again,
    /// Whether the member whose read placed it lay before what was kept then: read before it
    /// too, the walk runs toward the stream's start.
    back: bool,
    /// Its data decoded from `start`.
    data: Arc<[u8]>,
    /// Where it is.
    extent: Extent,
    /// `First`.
    first: u64,
    /// The index of the first of `members`.
    from: usize,
    /// Whether page lookups read it as outside renders, too long or damaged to decode whole.
    lazy: bool,
    /// Each member's number and offset after `First`, from index `from` on.
    members: Vec<(u32, u64)>,
    /// Its object number.
    number: u32,
    /// Whether the store was rebuilt when it was read.
    rebuilt: bool,
    /// Where `data` starts in the data decoded; [`u64::MAX`] where only member `from` was read.
    start: u64,
}

impl Unpacked {
    /// Whether a read from `place` on is of what is kept: where that ends before the data does,
    /// [`AHEAD`] bytes at least; inside it where decoding fails after it.
    fn holds(&self, place: u64) -> bool {
        place.checked_sub(self.start).is_some_and(|at| {
            let length = u64::try_from(self.data.len()).unwrap_or(u64::MAX);
            match self.after {
                After::End | After::Limit => true,
                After::Failed => at < length,
                After::More => at.saturating_add(AHEAD) <= length,
            }
        })
    }

    /// The place of member `number` at `index`; none where not listed here, and malformed where
    /// another is listed there.
    fn place(&self, index: u32, number: u32) -> Option<Result<u64, ()>> {
        let at = usize::try_from(index).ok()?.checked_sub(self.from)?;
        let &(member, offset) = self.members.get(at)?;
        Some(
            (member == number)
                .then(|| self.first.checked_add(offset))
                .flatten()
                .ok_or(()),
        )
    }

    /// Whether it is all the data decoded.
    const fn whole(&self) -> bool {
        matches!(self.after, After::End) && self.start == 0
    }
}

/// The number of the object looked up last and the dictionary read last, where kept.
#[cfg(feature = "rendering")]
pub(crate) type Warmth = (Option<u32>, Option<At>);

/// A deviation recorded: its clause, message and object number.
type Warned = (&'static str, &'static str, Option<u32>);

/// Deviations tolerated.
#[derive(Debug, Default)]
struct Warnings {
    /// Those past the limit.
    dropped: u64,
    /// Those kept, in the order found.
    kept: Vec<Deviation>,
    /// The object number and message of those kept that name an object.
    named: HashSet<(u32, &'static str)>,
}

/// An object stream read whole, or why not.
enum Whole {
    /// Past the room free beside what the operation holds.
    Crowded,
    /// Its data.
    Held(Pieces),
    /// Longer than one is kept.
    Long,
}

/// An object stream's data from a place on, read from what the store keeps of it, then decoded
/// again from its start past that (ISO 32000-2:2020, 7.5.7).
struct Windowed<'store> {
    /// The decoder past what is kept, once read there.
    decoder: Option<Box<dyn Pull + 'store>>,
    /// What is kept.
    found: Arc<Unpacked>,
    /// The objects that decode it again.
    objects: Objects<'store>,
    /// The next unread byte of what is kept.
    position: u64,
}

impl Pull for Windowed<'_> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        if let Some(decoder) = self.decoder.as_mut() {
            return decoder.pull(buf);
        }
        let kept = self
            .position
            .checked_sub(self.found.start)
            .and_then(|at| usize::try_from(at).ok())
            .and_then(|at| self.found.data.get(at..))
            .unwrap_or_default();
        if !kept.is_empty() || self.found.after == After::End || buf.is_empty() {
            let mut held = kept;
            let count = held.pull(buf)?;
            self.position = self
                .position
                .saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
            return Ok(count);
        }
        // Past what is kept: decoded again as far as here.
        let mut decoder = self.objects.unpack(self.found.extent)?;
        let mut scratch = [0_u8; 4096];
        let mut at = 0_u64;
        while at < self.position {
            let wanted = usize::try_from(self.position.saturating_sub(at))
                .unwrap_or(usize::MAX)
                .min(scratch.len());
            let count = decoder.pull(scratch.get_mut(..wanted).unwrap_or_default())?;
            if count == 0 {
                return Ok(0);
            }
            at = at.saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
        }
        self.decoder.insert(decoder).pull(buf)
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

/// `entries` with each key once, at its last value's place and with that value
/// (ISO 32000-2:2020, 7.3.7).
fn last_values(entries: Vec<(Vec<u8>, Object)>) -> Vec<(Vec<u8>, Object)> {
    // Few are compared faster than sorted.
    let few = entries.len() <= FEW;
    if few
        && (1..).zip(&entries).all(|(next, entry)| {
            let mut later = entries.iter().skip(next);
            later.all(|other| other.0 != entry.0)
        })
    {
        return entries;
    }
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by(|&left, &right| {
        let key = |at: usize| entries.get(at).map(|entry| entry.0.as_slice());
        key(left).cmp(&key(right)).then(right.cmp(&left))
    });
    let mut kept = vec![false; entries.len()];
    let mut previous: Option<&[u8]> = None;
    for at in order {
        let key = entries.get(at).map(|entry| entry.0.as_slice());
        if key != previous
            && let Some(flag) = kept.get_mut(at)
        {
            *flag = true;
        }
        previous = key;
    }
    entries
        .into_iter()
        .zip(kept)
        .filter_map(|(entry, keep)| keep.then_some(entry))
        .collect()
}

/// The version of the header at the start of `bytes`, ended by an end-of-line marker, or, with
/// `true`, by white space before one, as viewers allow (ISO 32000-2:2020, 7.5.2).
fn loose_header(bytes: &[u8]) -> Option<(Version, bool)> {
    if let Ok(version) = parse_header(bytes, OPEN) {
        return Some((version, false));
    }
    let (start, after) = bytes.split_at_checked(8)?;
    let eol = |byte: &u8| matches!(byte, b'\r' | b'\n');
    let blank = after
        .iter()
        .take_while(|byte| is_white_space(**byte) && !eol(byte))
        .count();
    if blank == 0 || !after.get(blank).is_some_and(eol) {
        return None;
    }
    let mut header = start.to_vec();
    header.push(b'\n');
    parse_header(&header, OPEN)
        .ok()
        .map(|version| (version, true))
}

/// The bytes an object read may take under a decoded limit of `limit` where `room` is free beside
/// what the operation holds: a quarter of each.
fn share(limit: u64, room: Option<u64>) -> u64 {
    (limit >> 2_u32).min(room.map_or(u64::MAX, |free| free >> 2_u32))
}

/// Whether `entries` are a signature dictionary's: its `Type` `Sig` or `DocTimeStamp`, or with a
/// `ByteRange` (ISO 32000-2:2020, 12.8.1).
pub(crate) fn signature(entries: &[(Vec<u8>, Object)]) -> bool {
    entries.iter().any(|entry| match entry.0.as_slice() {
        b"ByteRange" => true,
        b"Type" => matches!(
            entry.1,
            Object::Name(ref name) if matches!(name.as_slice(), b"Sig" | b"DocTimeStamp")
        ),
        _ => false,
    })
}

/// The slot of object `number` among `slots`, a power of two.
fn slot(number: u32, slots: usize) -> usize {
    usize::try_from(number).unwrap_or(0) & slots.wrapping_sub(1)
}

/// The bytes an object stream of `length` bytes decoded and `members` members takes kept with its
/// members' places.
const fn unpacked_bytes(length: usize, members: usize) -> usize {
    length.saturating_add(members.saturating_mul(size_of::<(u32, u64)>()))
}

/// The bytes the object streams `held` take kept, as [`unpacked_bytes`] counts them.
fn unpacked_sum(held: &VecDeque<Arc<Unpacked>>) -> usize {
    held.iter().fold(0, |sum, found| {
        sum.saturating_add(unpacked_bytes(found.data.len(), found.members.len()))
    })
}

/// Where `most` bytes kept of an object stream start to hold the member at `place`
/// (ISO 32000-2:2020, 7.5.7).
///
/// Its `First` is `first` and its members listed `members`. Where the member lies in the first
/// half, at `First`; else, `backward`, at the first member listed from which they reach half that
/// past it and [`AHEAD`] past the one after it, so that those before are kept, none in part; else at
/// the one before it, so that it is kept too.
fn window_start(
    place: u64,
    first: u64,
    members: &[(u32, u64)],
    (most, backward): (usize, bool),
) -> u64 {
    let half = u64::try_from(most >> 1_u32).unwrap_or(u64::MAX);
    let places = members.iter().map(|pair| first.saturating_add(pair.1));
    if backward {
        let next = places
            .clone()
            .filter(|&at| at > place)
            .min()
            .unwrap_or(place);
        let earliest = next
            .saturating_add(AHEAD)
            .saturating_sub(u64::try_from(most).unwrap_or(u64::MAX))
            .max(place.saturating_sub(half));
        places
            .filter(|&at| at >= earliest && at <= place)
            .min()
            .unwrap_or(place)
    } else if place.saturating_sub(first) <= half {
        first
    } else {
        places
            .filter(|&at| at < place && place.saturating_sub(at) <= half)
            .max()
            .unwrap_or(place)
    }
}

/// A stream's `entries` without a leading `Crypt` filter and its parameters (ISO 32000-2:2020,
/// 7.4.10).
pub(crate) fn without_crypt(entries: Vec<(Vec<u8>, Object)>) -> Vec<(Vec<u8>, Object)> {
    let crypt =
        |object: Option<&Object>| matches!(object, Some(Object::Name(name)) if name == b"Crypt");
    let Some(filter) = entries
        .iter()
        .find(|entry| entry.0 == b"Filter")
        .map(|entry| &entry.1)
    else {
        return entries;
    };
    let alone = crypt(Some(filter));
    if !alone && !matches!(filter, Object::Array(items) if crypt(items.first())) {
        return entries;
    }
    entries
        .into_iter()
        .filter_map(|(key, value)| {
            if !matches!(key.as_slice(), b"Filter" | b"DecodeParms") {
                return Some((key, value));
            }
            match value {
                Object::Array(mut items) if !alone && !items.is_empty() => {
                    drop(items.remove(0));
                    (!items.is_empty()).then(|| (key, Object::Array(items)))
                }
                other @ (Object::Array(_)
                | Object::Boolean(_)
                | Object::Dictionary(_)
                | Object::Integer(_)
                | Object::Name(_)
                | Object::Null
                | Object::Real(_)
                | Object::Reference(_)
                | Object::Stream(..)
                | Object::String(_)) => (!alone).then_some((key, other)),
            }
        })
        .collect()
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
