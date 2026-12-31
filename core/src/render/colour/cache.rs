//! What a render keeps of colour spaces, their curves, functions and profiles, bounded in bytes.

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use core::mem;

use crate::PdfError;
use crate::overlay::Object;
use crate::render::colour::{CACHE, PROFILE, SPACE_SIZE, Spaces, cie, icc, unusable};
use crate::render::data::{self, Resolved};
use crate::render::fixed::Fixed;
use crate::render::function::Function;
use crate::render::job::Job;
use crate::render::lent::{Clear, Yielding};

/// A count of bytes held.
#[derive(Default)]
pub(super) struct Held {
    /// All.
    bytes: u64,
    /// Of entries larger than [`CACHE`] alone, where those stay as smaller ones go.
    large: u64,
}

impl Clear for Held {
    fn clear(&mut self) {
        *self = Self::default();
    }
}

impl Spaces {
    /// Caches keeping as Gray's do, reading those `kept` first.
    pub(crate) fn beside(kept: &Rc<Self>) -> Self {
        Self {
            kept: Some(Rc::clone(kept)),
            ..Self::keeping()
        }
    }

    /// The bytes its caches hold.
    pub(crate) fn bytes(&self) -> u64 {
        self.held.entries().bytes
    }

    /// The curve of `gamma`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past the decoded limit beside all held or out of work, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
    pub(super) fn curve(
        &mut self,
        job: &Job<'_>,
        gamma: Fixed,
    ) -> Result<Rc<cie::Curve>, PdfError> {
        if let Some(found) =
            self.found(|spaces| spaces.curves.entries().get(&gamma.bits()).cloned())
        {
            return Ok(found);
        }
        let made = Rc::new(cie::Curve::power(job, gamma)?);
        let size = made.bytes().saturating_add(SPACE_SIZE);
        job.lend(&made, size)?;
        self.make_room(job, size);
        self.curves.offer(job);
        let _none: Option<Rc<cie::Curve>> = self
            .curves
            .entries_mut()
            .insert(gamma.bits(), Rc::clone(&made));
        Ok(made)
    }

    /// Drops the entries larger than [`CACHE`] where `large`, else the others, that nothing else
    /// holds.
    fn evict(&self, large: bool) {
        let curves = unheld(&mut self.curves.entries_mut(), large, |curve| {
            (curve_size(curve), Rc::strong_count(curve))
        });
        let tints = unheld(&mut self.functions.entries_mut(), large, |tint| {
            (tint.bytes(), Rc::strong_count(tint))
        });
        let profiles = unheld(&mut self.profiles.entries_mut(), large, |found| {
            (
                profile_size(found.as_ref()),
                found.as_ref().map_or(1, Rc::strong_count),
            )
        });
        let freed = curves.saturating_add(tints).saturating_add(profiles);
        let mut held = self.held.entries_mut();
        held.bytes = held.bytes.saturating_sub(freed);
        if large {
            held.large = held.large.saturating_sub(freed);
        }
    }

    /// What `get` finds in the caches kept, else in these.
    fn found<T, F>(&self, get: F) -> Option<T>
    where
        F: Fn(&Self) -> Option<T>,
    {
        self.kept.as_deref().and_then(&get).or_else(|| get(self))
    }

    /// The function `value`, kept as `key`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged function or, outside strict, one past this implementation's limits, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
    fn function(
        &mut self,
        job: &Job<'_>,
        value: &Resolved,
        key: Option<(u32, bool)>,
    ) -> Result<Rc<Function>, PdfError> {
        if let Some(found) = key
            .and_then(|known| self.found(|spaces| spaces.functions.entries().get(&known).cloned()))
        {
            return Ok(found);
        }
        let made = Function::read(job, value)?;
        job.lend(&made, made.bytes())?;
        if let Some(known) = key {
            self.make_room(job, made.bytes());
            self.functions.offer(job);
            let _none: Option<Rc<Function>> =
                self.functions.entries_mut().insert(known, Rc::clone(&made));
        }
        Ok(made)
    }

    /// Has the caches kept keep what these read but they hold, as their job ends: they count it
    /// from then.
    pub(crate) fn join(&mut self) {
        let Some(kept) = self.kept.take() else {
            return;
        };
        for (key, curve) in mem::take(&mut *self.curves.entries_mut()) {
            kept.take_in(&kept.curves, key, curve_size(&curve), curve);
        }
        for (key, tint) in mem::take(&mut *self.functions.entries_mut()) {
            kept.take_in(&kept.functions, key, tint.bytes(), tint);
        }
        for (key, found) in mem::take(&mut *self.profiles.entries_mut()) {
            kept.take_in(&kept.profiles, key, profile_size(found.as_ref()), found);
        }
    }

    /// Makes room for `size` as Gray's caches do: an entry larger than [`CACHE`] alone in place
    /// of the larger ones before, a smaller one in place of the smaller ones where they would pass
    /// it; what is held elsewhere stays.
    fn keep_room(&self, size: u64) {
        let large = size > CACHE;
        let (all, larger) = {
            let held = self.held.entries();
            (held.bytes, held.large)
        };
        let full = all.saturating_sub(larger).saturating_add(size) > CACHE;
        if (large && larger > 0) || (!large && full) {
            self.evict(large);
        }
        let mut held = self.held.entries_mut();
        held.bytes = held.bytes.saturating_add(size);
        if large {
            held.large = held.large.saturating_add(size);
        }
    }

    /// Caches keeping as Gray's do.
    pub(crate) fn keeping() -> Self {
        Self {
            keeping: true,
            ..Self::default()
        }
    }

    /// Whether, keeping, it or the caches kept hold what `found` finds.
    pub(super) fn keeps<F>(&self, found: F) -> bool
    where
        F: Fn(&Self) -> bool,
    {
        self.keeping && self.found(|spaces| found(spaces).then_some(())).is_some()
    }

    /// Makes room in the caches for `size`; one item alone may be larger.
    pub(super) fn make_room(&mut self, job: &Job<'_>, size: u64) {
        self.held.offer(job);
        if self.keeping {
            self.keep_room(size);
            return;
        }
        let mut held = self.held.entries_mut();
        if held.bytes.saturating_add(size) > CACHE {
            job.planes.uncounted();
            self.curves.entries_mut().clear();
            self.functions.entries_mut().clear();
            self.profiles.entries_mut().clear();
            self.resolved.entries_mut().clear();
            held.bytes = 0;
        }
        held.bytes = held.bytes.saturating_add(size);
    }

    /// The profile of `components` in `stream`; `None` when unusable, which is warned.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed, [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for an unusable profile under strict.
    pub(super) fn profile(
        &mut self,
        job: &Job<'_>,
        stream: &Resolved,
        components: usize,
    ) -> Result<Option<Rc<icc::Profile>>, PdfError> {
        let key = stream.id().map(|id| (id.number, components));
        if let Some(found) = key
            .and_then(|known| self.found(|spaces| spaces.profiles.entries().get(&known).cloned()))
        {
            return Ok(found);
        }
        let read = data::start(job, stream, PROFILE).and_then(|(bytes, ended)| {
            if ended {
                icc::Profile::read(job, &bytes, components)
            } else {
                Err(job.capped())
            }
        });
        let made = unusable(job, read)?.map(Rc::new);
        let size = made
            .as_ref()
            .map_or(0, |found| found.bytes())
            .saturating_add(SPACE_SIZE);
        if let Some(found) = made.as_ref() {
            job.lend(found, size)?;
        }
        if let Some(known) = key {
            self.make_room(job, size);
            self.profiles.offer(job);
            let _none: Option<Option<Rc<icc::Profile>>> =
                self.profiles.entries_mut().insert(known, made.clone());
        }
        Ok(made)
    }

    /// Whether [`Self::profile`] uses the profile.
    ///
    /// # Errors
    ///
    /// As [`Self::profile`]: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed, [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for an unusable profile under strict.
    pub(crate) fn profiled(
        &mut self,
        job: &Job<'_>,
        stream: &Resolved,
        components: usize,
    ) -> Result<bool, PdfError> {
        Ok(self.profile(job, stream, components)?.is_some())
    }

    /// Drops the entries nothing else holds.
    pub(crate) fn release(&self) {
        self.evict(true);
        self.evict(false);
    }

    /// The `Function` of the shading `shading`; none without one (8.7.4.5.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged function or, outside strict, one past this implementation's limits, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
    pub(crate) fn shading_function(
        &mut self,
        job: &Job<'_>,
        shading: &Resolved,
    ) -> Result<Option<Rc<Function>>, PdfError> {
        let value = data::entry(job, shading.value(), b"Function")?;
        if matches!(*value.value(), Object::Null) {
            return Ok(None);
        }
        let key = value
            .id()
            .map(|id| (id.number, false))
            .or_else(|| shading.id().map(|id| (id.number, true)));
        self.function(job, &value, key).map(Some)
    }

    /// Keeps `value` of `size` bytes as `key` of `entries`, of its caches, where they hold none.
    fn take_in<K, V>(&self, entries: &Yielding<BTreeMap<K, V>>, key: K, size: u64, value: V)
    where
        K: Ord,
    {
        if entries.entries().contains_key(&key) {
            return;
        }
        self.keep_room(size);
        let _none: Option<V> = entries.entries_mut().insert(key, value);
    }

    /// The tint transformation `value`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged function or, outside strict, one past this implementation's limits, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
    pub(super) fn tint(
        &mut self,
        job: &Job<'_>,
        value: &Resolved,
    ) -> Result<Rc<Function>, PdfError> {
        let key = value.id().map(|id| (id.number, false));
        self.function(job, value, key)
    }
}

/// The bytes a cache counts of `curve`.
fn curve_size(curve: &cie::Curve) -> u64 {
    curve.bytes().saturating_add(SPACE_SIZE)
}

/// The bytes a cache counts of a profile `found`, none where unusable.
fn profile_size(found: Option<&Rc<icc::Profile>>) -> u64 {
    found
        .map_or(0, |profile| profile.bytes())
        .saturating_add(SPACE_SIZE)
}

/// Drops from `entries` those larger than [`CACHE`] where `large`, else the others, that nothing
/// else holds, as `weigh` gives their bytes and holders; the bytes they held.
fn unheld<K, V, F>(entries: &mut BTreeMap<K, V>, large: bool, weigh: F) -> u64
where
    K: Ord,
    F: Fn(&V) -> (u64, usize),
{
    let mut freed = 0_u64;
    entries.retain(|_key, found| {
        let (bytes, holders) = weigh(found);
        let goes = holders == 1 && (bytes > CACHE) == large;
        if goes {
            freed = freed.saturating_add(bytes);
        }
        !goes
    });
    freed
}
