//! Resource policies.

use alloc::sync::{Arc, Weak};
use core::fmt::Debug;
use core::sync::atomic::{AtomicU64, Ordering};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use crate::overlay::Object;
use crate::{ErrorCode, PdfError};

/// Bytes one stream may decode to unless a policy sets it: 1 GiB.
const DEFAULT_DECODED_LIMIT: u64 = 0x4000_0000;

/// Nesting depth of arrays and dictionaries unless a policy sets one.
const DEFAULT_DEPTH_LIMIT: u32 = 256;

/// Bytes of held work unless a policy sets it: 1 GiB.
const DEFAULT_MEMORY_BUDGET: u64 = 0x4000_0000;

/// Objects per document unless a policy sets it: 16,777,216.
const DEFAULT_OBJECT_LIMIT: u64 = 0x0100_0000;

/// Warnings kept per document unless a policy sets it.
const DEFAULT_WARNING_LIMIT: u32 = 1_000;

/// The deepest nesting a policy may set: reading and writing recurse once per level, so more could
/// overflow a 2 MiB thread stack.
const MAX_DEPTH_LIMIT: u32 = 1024;

/// Bytes an object counts for but in the memory an edit is charged.
pub(crate) const OBJECT_COUNTED: usize = 2 * size_of::<Vec<u8>>();

/// Those of [`OBJECT_COUNTED`] beyond its size.
pub(crate) const OBJECT_SPARE: usize = OBJECT_COUNTED - size_of::<Object>();

/// Bytes a [`Ledger`] takes from the budget at least, where they fit, so that few reads take twice.
const STEP: u64 = 0x1_0000;

/// Bytes taken from a policy's memory budget, given back when dropped.
pub(crate) struct Charge<'policy> {
    /// Bytes taken.
    bytes: u64,
    /// The limits taken from.
    policy: &'policy Policy,
}

impl Charge<'_> {
    /// The memory budget it is charged to.
    pub(crate) fn budget(&self) -> u64 {
        self.policy.budget().0
    }

    /// Stops giving back `bytes` of those taken, for their holder to give back; returns them.
    pub(crate) const fn keep(&mut self, bytes: u64) -> u64 {
        let left = self.bytes.saturating_sub(bytes);
        let kept = self.bytes.saturating_sub(left);
        self.bytes = left;
        kept
    }

    /// Makes room for `more` items in `items`, taking first the bytes of the new capacity, at least
    /// twice the old, whose bytes are given back once it is freed.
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
        self.reserve_or(items, more, (operation, ErrorCode::BudgetExceeded))
    }

    /// As [`Self::reserve_or`], each item counted `spare` bytes larger.
    ///
    /// # Errors
    ///
    /// As [`Self::reserve_or`].
    pub(crate) fn reserve_as<T>(
        &mut self,
        items: &mut Vec<T>,
        more: usize,
        (spare, operation, failed): (usize, &'static str, ErrorCode),
    ) -> Result<(), PdfError> {
        let (length, old) = (items.len(), items.capacity());
        if old.saturating_sub(length) >= more {
            return Ok(());
        }
        let capacity = old.saturating_mul(2).max(length.saturating_add(more));
        let counted = |count: usize| {
            reserved::<T>(count).saturating_add(reserved::<u8>(count.saturating_mul(spare)))
        };
        self.take(counted(capacity), operation)?;
        items
            .try_reserve_exact(capacity.saturating_sub(length))
            .map_err(|_error| PdfError::new(failed, operation))?;
        let freed = self.keep(counted(old));
        self.policy.give(freed);
        Ok(())
    }

    /// As [`Self::reserve`], failing with `failed` where they cannot be allocated.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where they do not fit, `failed` where they cannot be
    /// allocated.
    pub(crate) fn reserve_or<T>(
        &mut self,
        items: &mut Vec<T>,
        more: usize,
        (operation, failed): (&'static str, ErrorCode),
    ) -> Result<(), PdfError> {
        self.reserve_as(items, more, (0, operation, failed))
    }

    /// Takes `bytes` more.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where they do not fit.
    pub(crate) fn take(&mut self, bytes: u64, operation: &'static str) -> Result<(), PdfError> {
        self.policy.take(bytes, operation)?;
        self.bytes = self.bytes.saturating_add(bytes);
        Ok(())
    }
}

impl Drop for Charge<'_> {
    fn drop(&mut self) {
        self.policy.give(self.bytes);
    }
}

/// What a read holds, taken from its policy's memory budget and given back when dropped.
#[derive(Debug)]
pub(crate) struct Ledger<'policy> {
    /// Bytes held until the read ends.
    held: u64,
    /// The limits of the document reading.
    policy: &'policy Policy,
    /// Bytes taken from the budget.
    taken: u64,
}

impl Ledger<'_> {
    /// Holds `bytes` more until the read ends; [`ErrorCode::BudgetExceeded`] past the budget.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the budget.
    pub(crate) fn hold(&mut self, bytes: u64, operation: &'static str) -> Result<(), PdfError> {
        self.held = self.held.saturating_add(bytes);
        self.need(0, operation)
    }

    /// Takes from the budget until `more` bytes fit beside those held;
    /// [`ErrorCode::BudgetExceeded`] where they do not.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where they do not fit.
    pub(crate) fn need(&mut self, more: u64, operation: &'static str) -> Result<(), PdfError> {
        let Some(least) = self
            .held
            .saturating_add(more)
            .checked_sub(self.taken)
            .filter(|&short| short > 0)
        else {
            return Ok(());
        };
        let mut got = 0;
        self.policy.claim(operation, |free| {
            got = free.min(least.max(STEP));
            (got >= least).then_some(got)
        })?;
        self.taken = self.taken.saturating_add(got);
        Ok(())
    }

    /// The bytes it may take beside those held: its own spare and the budget's free.
    pub(crate) fn room(&self) -> u64 {
        self.taken
            .saturating_sub(self.held)
            .saturating_add(self.policy.free())
    }
}

impl Drop for Ledger<'_> {
    fn drop(&mut self) {
        self.policy.give(self.taken);
    }
}

/// The limits of a policy.
#[derive(Debug)]
struct Limits {
    /// Bytes of held work.
    budget: u64,
    /// Bytes each document keeps between calls.
    cache: Option<u64>,
    /// Bytes one stream may decode to.
    decoded: u64,
    /// Nesting depth of arrays and dictionaries.
    depth: u32,
    /// Objects per document.
    objects: u64,
    /// Bytes of `budget` taken, by every document opened with the policy.
    taken: Taken,
    /// Warnings kept per document.
    warnings: u32,
    /// Work units an operation may take at most.
    #[cfg(feature = "work-count")]
    work: Option<u64>,
}

/// A document's limits: its resource policy's, else the defaults with a memory budget of its own.
#[derive(Debug)]
pub(crate) struct Policy {
    /// The resource policy it was opened with.
    given: Option<ResourcePolicy>,
    /// Bytes of the default budget taken, opened without one.
    taken: Taken,
}

impl Policy {
    /// The memory budget and the bytes taken of it.
    fn budget(&self) -> (u64, &Taken) {
        self.given
            .as_ref()
            .map_or((DEFAULT_MEMORY_BUDGET, &self.taken), |found| {
                (found.limits.budget, &found.limits.taken)
            })
    }

    /// Bytes kept between calls to save rereading, where set.
    pub(crate) fn cache_limit(&self) -> Option<u64> {
        self.given.as_ref()?.limits.cache
    }

    /// A charge to the memory budget, of nothing yet.
    pub(crate) const fn charge(&self) -> Charge<'_> {
        Charge {
            bytes: 0,
            policy: self,
        }
    }

    /// Takes from the memory budget what `wanted` asks for of the bytes free, what is kept while
    /// there is room giving way where that is none.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where it still is none.
    fn claim(
        &self,
        operation: &'static str,
        mut wanted: impl FnMut(u64) -> Option<u64>,
    ) -> Result<(), PdfError> {
        let (budget, used) = self.budget();
        let mut claimed = || {
            used.all
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |taken| {
                    wanted(budget.saturating_sub(taken)).map(|bytes| taken.saturating_add(bytes))
                })
                .is_ok()
        };
        if claimed() {
            return Ok(());
        }
        // Collected first: giving up locks what keeps it.
        let spares: Vec<_> = used.spares.get().map_or_else(Vec::new, |spares| {
            spares.kept().iter().filter_map(Weak::upgrade).collect()
        });
        for spare in spares {
            spare.give_up();
        }
        if claimed() {
            Ok(())
        } else {
            Err(PdfError::new(ErrorCode::BudgetExceeded, operation))
        }
    }

    /// Bytes one stream may decode to.
    pub(crate) fn decoded_limit(&self) -> u64 {
        self.given
            .as_ref()
            .map_or(DEFAULT_DECODED_LIMIT, |found| found.limits.decoded)
    }

    /// Nesting depth of arrays and dictionaries.
    pub(crate) fn depth_limit(&self) -> u32 {
        self.given
            .as_ref()
            .map_or(DEFAULT_DEPTH_LIMIT, |found| found.limits.depth)
    }

    /// Bytes of the memory budget not taken, or only while there is room.
    pub(crate) fn free(&self) -> u64 {
        let (budget, used) = self.budget();
        budget
            .saturating_sub(used.all.load(Ordering::Relaxed))
            .saturating_add(
                used.spares
                    .get()
                    .map_or(0, |spares| spares.bytes.load(Ordering::Relaxed)),
            )
    }

    /// Gives back `bytes` taken from the memory budget.
    pub(crate) fn give(&self, bytes: u64) {
        let _was = self.budget().1.all.fetch_sub(bytes, Ordering::Relaxed);
    }

    /// Gives back `bytes` taken by [`Self::take_spare`].
    #[cfg(feature = "rendering")]
    pub(crate) fn give_spare(&self, bytes: u64) {
        // Where there are none yet, none were taken.
        if let Some(spares) = self.budget().1.spares.get() {
            let _was = spares.bytes.fetch_sub(bytes, Ordering::Relaxed);
        }
        self.give(bytes);
    }

    /// A ledger of a read, charging the memory budget.
    pub(crate) const fn ledger(&self) -> Ledger<'_> {
        Ledger {
            held: 0,
            policy: self,
            taken: 0,
        }
    }

    /// The limits of a document opened with `given`.
    pub(crate) fn new(given: Option<&ResourcePolicy>) -> Self {
        Self {
            given: given.cloned(),
            taken: Taken::default(),
        }
    }

    /// Objects per document.
    pub(crate) fn object_limit(&self) -> u64 {
        self.given
            .as_ref()
            .map_or(DEFAULT_OBJECT_LIMIT, |found| found.limits.objects)
    }

    /// Has `spare` give way where a take does not fit, while it lives.
    #[cfg(feature = "rendering")]
    pub(crate) fn spare(&self, spare: Weak<dyn Spare>) {
        let mut kept = self.budget().1.spares.get_or_init(Box::default).kept();
        kept.retain(|one| one.strong_count() > 0);
        kept.push(spare);
    }

    /// Takes `bytes` from the memory budget until given back.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where they do not fit.
    pub(crate) fn take(&self, bytes: u64, operation: &'static str) -> Result<(), PdfError> {
        self.claim(operation, |free| (bytes <= free).then_some(bytes))
    }

    /// Takes `bytes` from the memory budget where they fit, for a [`Spare`] given to
    /// [`Self::spare`]; whether they do.
    #[cfg(feature = "rendering")]
    pub(crate) fn take_spare(&self, bytes: u64) -> bool {
        let (budget, used) = self.budget();
        let taken = used
            .all
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |taken| {
                taken.checked_add(bytes).filter(|&all| all <= budget)
            })
            .is_ok();
        if taken {
            let spares = used.spares.get_or_init(Box::default);
            let _was = spares.bytes.fetch_add(bytes, Ordering::Relaxed);
        }
        taken
    }

    /// Warnings kept per document.
    pub(crate) fn warning_limit(&self) -> u32 {
        self.given
            .as_ref()
            .map_or(DEFAULT_WARNING_LIMIT, |found| found.limits.warnings)
    }

    /// Work units an operation may take at most, beside its own limit.
    #[cfg(feature = "work-count")]
    pub(crate) fn work_limit(&self) -> u64 {
        self.given
            .as_ref()
            .and_then(|found| found.limits.work)
            .unwrap_or(u64::MAX)
    }
}

/// Limits shared by the documents opened with it.
#[derive(Clone, Debug)]
pub struct ResourcePolicy {
    /// The limits.
    limits: Arc<Limits>,
}

impl ResourcePolicy {
    /// A policy; documents opened with it share its budget.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`]; [`ErrorCode::InvalidArgument`] for a limit of 0 or a
    /// `depth_limit` over 1,024.
    pub fn new(options: &ResourcePolicyOptions) -> Result<Self, PdfError> {
        /// The operation.
        const NEW: &str = "ResourcePolicy::new";
        if options.concurrency.is_some()
            || options.temporary_directory.is_some()
            || options.temporary_quota.is_some()
        {
            return Err(PdfError::new(ErrorCode::NotImplemented, NEW));
        }
        if [
            options.cache_limit,
            options.decoded_limit,
            options.depth_limit.map(u64::from),
            options.memory_budget,
            options.object_limit,
            #[cfg(feature = "work-count")]
            options.work_limit,
        ]
        .contains(&Some(0))
            || options
                .depth_limit
                .is_some_and(|depth| depth > MAX_DEPTH_LIMIT)
        {
            return Err(PdfError::new(ErrorCode::InvalidArgument, NEW));
        }
        Ok(Self {
            limits: Arc::new(Limits {
                budget: options.memory_budget.unwrap_or(DEFAULT_MEMORY_BUDGET),
                cache: options.cache_limit,
                decoded: options.decoded_limit.unwrap_or(DEFAULT_DECODED_LIMIT),
                depth: options.depth_limit.unwrap_or(DEFAULT_DEPTH_LIMIT),
                objects: options.object_limit.unwrap_or(DEFAULT_OBJECT_LIMIT),
                taken: Taken::default(),
                warnings: options.warning_limit.unwrap_or(DEFAULT_WARNING_LIMIT),
                #[cfg(feature = "work-count")]
                work: options.work_limit,
            }),
        })
    }
}

/// Options for [`ResourcePolicy::new`]; `None` means a safe library default.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct ResourcePolicyOptions {
    /// Bytes each document keeps between calls to save rereading: decoded object streams, at most
    /// 4 MiB, and what form fields share, at most 32 MiB; `None`: those limits alone.
    pub cache_limit: Option<u64>,
    /// Threads one operation may use.
    ///
    /// Not implemented: [`ResourcePolicy::new`] fails with [`ErrorCode::NotImplemented`] when set.
    pub concurrency: Option<u32>,
    /// Bytes one stream may decode to; `None`: 1 GiB.
    pub decoded_limit: Option<u64>,
    /// Nesting depth of objects, at most 1,024; `None`: 256.
    pub depth_limit: Option<u32>,
    /// Bytes of held work (overlay, bookkeeping, buffers) before spilling or failing; `None`:
    /// 1 GiB. So far, per-object bookkeeping and object reads outside saves, renders, page lookups
    /// and form fields count. What form fields share is kept beside it, per document at most a
    /// quarter of it, 32 MiB and, between calls, `cache_limit`.
    pub memory_budget: Option<u64>,
    /// Objects in use per document; `None`: 16,777,216.
    pub object_limit: Option<u64>,
    /// The directory for temporary storage; `None`: none.
    ///
    /// Not implemented: [`ResourcePolicy::new`] fails with [`ErrorCode::NotImplemented`] when set.
    pub temporary_directory: Option<PathBuf>,
    /// Bytes the temporary directory may hold.
    ///
    /// Not implemented: [`ResourcePolicy::new`] fails with [`ErrorCode::NotImplemented`] when set.
    pub temporary_quota: Option<u64>,
    /// Warnings recorded per document; `None`: 1,000.
    pub warning_limit: Option<u32>,
    /// Work units each operation with a work limit may take at most, beside that limit; `None`:
    /// no more bound. For tests only; outside semver.
    #[cfg(feature = "work-count")]
    pub work_limit: Option<u64>,
}

/// What is kept only while the memory budget has room: it gives way to what is asked for.
pub(crate) trait Spare: Debug + Send + Sync {
    /// Gives up what it keeps, and its bytes.
    fn give_up(&self);
}

/// What gives way where a take does not fit.
#[derive(Debug, Default)]
struct Spares {
    /// The bytes they hold.
    bytes: AtomicU64,
    /// Each, while it lives.
    kept: Mutex<Vec<Weak<dyn Spare>>>,
}

impl Spares {
    /// Each, locked.
    fn kept(&self) -> MutexGuard<'_, Vec<Weak<dyn Spare>>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The bytes taken from a memory budget.
#[derive(Debug, Default)]
struct Taken {
    /// Those taken, `spares`' too.
    all: AtomicU64,
    /// What gives way, once there is any; boxed, so that a document without holds little.
    spares: OnceLock<Box<Spares>>,
}

/// Bytes `count` entries of a `BTreeMap<K, V>`, or of a `BTreeSet<K>` for `V` `()`, take at most.
///
/// Every node but the root, of a 12-byte header and 11 keys and values, holds at least 5, and at
/// most one in 6 adds 12 edges of 8 bytes, 16 a node; the root's spare room is left out.
pub(crate) fn mapped<K, V>(count: usize) -> u64 {
    let node = size_of::<[K; 11]>()
        .saturating_add(size_of::<[V; 11]>())
        .saturating_add(12)
        .next_multiple_of(align_of::<(K, V)>().max(8))
        .saturating_add(16);
    u64::try_from(node.div_ceil(5).saturating_mul(count)).unwrap_or(u64::MAX)
}

/// Bytes `capacity` items of `T` reserve.
pub(crate) fn reserved<T>(capacity: usize) -> u64 {
    u64::try_from(capacity.saturating_mul(size_of::<T>())).unwrap_or(u64::MAX)
}
