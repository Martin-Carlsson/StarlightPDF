//! Objects resolved, weighed and kept (ISO 32000-2:2020, 7.3.10).

use alloc::collections::BTreeMap;
use alloc::rc::{Rc, Weak};

use crate::objects::ObjectId;
use crate::overlay::{Dictionary, Object};
use crate::render::data::{LENT, Resolved, items, name, pairs, text, wide};
use crate::render::job::{self, Job};
use crate::store::OBJECT;
use crate::{ErrorCode, PdfError};

/// The most work of copying one object kept resolved.
const KNOWN: u64 = 4096;

/// The work of copying all that are kept.
const KNOWN_ALL: u64 = 0x1_0000;

/// Work of each part of an object copied.
const PART_WORK: u64 = 16;

/// A larger object resolved, while something holds it.
struct Alive {
    /// About the bytes it holds.
    bytes: u64,
    /// The id it was reached by.
    id: Option<ObjectId>,
    /// It.
    value: Weak<Object>,
    /// The work of copying it.
    work: u64,
}

/// Small objects resolved, so that a band replayed reads and decodes none again.
#[derive(Default)]
pub(crate) struct Known {
    /// Larger ones while something holds them, so that none is read twice at once, by the same.
    alive: BTreeMap<(u32, u16), Alive>,
    /// Them and the work of copying each, by the number and generation referred to.
    held: BTreeMap<(u32, u16), (Resolved, u64)>,
    /// The work of copying all.
    size: u64,
    /// How many larger ones there are when those gone are next dropped.
    sweep: usize,
}

impl Known {
    /// What `key` refers to and the work of copying it, when kept or still held elsewhere.
    fn find(&self, key: (u32, u16)) -> Option<(Resolved, u64)> {
        if let Some(found) = self.held.get(&key) {
            return Some(found.clone());
        }
        let entry = self.alive.get(&key)?;
        let value = entry.value.upgrade()?;
        Some((
            Resolved {
                bytes: entry.bytes,
                id: entry.id,
                value,
            },
            entry.work,
        ))
    }

    /// Keeps `found`, which `work` copies, as what `key` refers to: a small one held, a larger one
    /// while something else holds it.
    fn keep(&mut self, key: (u32, u16), found: &Resolved, work: u64) {
        if work > KNOWN {
            if self.alive.len() >= self.sweep {
                self.alive
                    .retain(|_key, entry| entry.value.strong_count() > 0);
                self.sweep = self.alive.len().saturating_mul(2).saturating_add(64);
            }
            let shared = Alive {
                bytes: found.bytes,
                id: found.id,
                value: Rc::downgrade(&found.value),
                work,
            };
            let _none: Option<Alive> = self.alive.insert(key, shared);
            return;
        }
        if self.size.saturating_add(work) > KNOWN_ALL {
            self.held.clear();
            self.size = 0;
        }
        self.size = self.size.saturating_add(work);
        let _none: Option<(Resolved, u64)> = self.held.insert(key, (found.clone(), work));
    }
}

/// What copying an object takes.
#[derive(Default)]
struct Weight {
    /// The bytes it holds.
    bytes: u64,
    /// The work.
    work: u64,
}

impl Weight {
    /// Counts `count` bytes of a string, name or key.
    fn add(&mut self, count: usize) {
        let bytes = u64::try_from(count).unwrap_or(u64::MAX);
        self.bytes = self.bytes.saturating_add(bytes);
        self.work = self.work.saturating_add(bytes >> 4_u32);
    }

    /// Counts one part.
    const fn part(&mut self) {
        self.bytes = self.bytes.saturating_add(OBJECT);
        self.work = self.work.saturating_add(PART_WORK);
    }
}

/// `value` with the room of each of its parts cut to what it holds, as [`size`] counts it.
pub(crate) fn compact(value: &mut Object) {
    match *value {
        Object::Array(ref mut items) => {
            items.shrink_to_fit();
            for item in items {
                compact(item);
            }
        }
        Object::Dictionary(ref mut entries) | Object::Stream(ref mut entries, _) => {
            entries.shrink_to_fit();
            for pair in entries {
                pair.0.shrink_to_fit();
                compact(&mut pair.1);
            }
        }
        Object::Name(ref mut bytes) | Object::String(ref mut bytes) => bytes.shrink_to_fit(),
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_) => {}
    }
}

/// `value`, just copied or read, its size taken as work, so a large object used often is bounded,
/// and checked against the decoded limit beside all that is held.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] if it does not fit or work runs out, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(super) fn copied(job: &Job<'_>, value: Object) -> Result<Object, PdfError> {
    let mut weight = Weight::default();
    let same = weighed(value, &mut weight);
    job.spend(weight.work)?;
    job.fits(weight.bytes)?;
    Ok(same)
}

/// The dictionary `entries`, copied once it fits beside all held, shared and counted as what is
/// resolved is.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] if it does not fit or work runs out, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn copy(job: &Job<'_>, entries: &Dictionary) -> Result<Resolved, PdfError> {
    job.fits(sized(entries))?;
    resolved(job, Object::Dictionary(entries.clone()))
}

/// What `found` refers to, when it is a reference; else it again.
///
/// # Errors
///
/// As [`resolved`]: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn followed(job: &Job<'_>, found: &Resolved) -> Result<Resolved, PdfError> {
    if let Object::Reference(id) = *found.value {
        resolved(job, Object::Reference(id))
    } else {
        Ok(found.clone())
    }
}

/// `value`, reached by `id`, and the work of copying it, which is taken; a large one counts
/// against the decoded limit while alive.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] if it does not fit or work runs out, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn held(job: &Job<'_>, value: Object, id: Option<ObjectId>) -> Result<(Resolved, u64), PdfError> {
    let mut weight = Weight::default();
    let shared = Rc::new(weighed(value, &mut weight));
    job.spend(weight.work)?;
    job.reserve(weight.bytes)?;
    if weight.bytes > LENT {
        job.lend(&shared, weight.bytes)?;
    }
    let found = Resolved {
        bytes: weight.bytes,
        id,
        value: shared,
    };
    Ok((found, weight.work))
}

/// `value`, reached by `id`, shared and counted as what is resolved is.
///
/// # Errors
///
/// As [`held`]: [`ErrorCode::LimitExceeded`] if it does not fit or work runs out, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn made(
    job: &Job<'_>,
    value: Object,
    id: Option<ObjectId>,
) -> Result<Resolved, PdfError> {
    held(job, value, id).map(|found| found.0)
}

/// What refers to `id`.
pub(crate) fn reference(id: ObjectId) -> Resolved {
    Resolved {
        bytes: OBJECT,
        id: Some(id),
        value: Rc::new(Object::Reference(id)),
    }
}

/// `value`, followed through references, which count as work; a direct one is checked against the
/// decoded limit before it is copied.
///
/// # Errors
///
/// As [`resolved`]: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn resolve(job: &Job<'_>, value: &Object) -> Result<Resolved, PdfError> {
    if let Object::Reference(id) = *value {
        return resolved(job, Object::Reference(id));
    }
    job.fits(size(value))?;
    resolved(job, value.clone())
}

/// `value`, followed through references, which count as work.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn resolved(job: &Job<'_>, value: Object) -> Result<Resolved, PdfError> {
    let Object::Reference(first) = value else {
        // Lent like one reached by reference.
        return held(job, value, None).map(|found| found.0);
    };
    let key = (first.number, first.generation);
    let kept = job.known.borrow().find(key);
    if let Some((found, work)) = kept {
        // Its user may copy it again.
        job.spend(work.saturating_add(PART_WORK))?;
        return Ok(found);
    }
    job.spend(job::RESOLVE_WORK)?;
    let (object, id) = match job.overlay.ended(job.objects, Object::Reference(first)) {
        // Past the room that what caches keep for reuse took: they give way, and it is read again.
        Err(error) if error.code() == ErrorCode::LimitExceeded && !error.is_unended() => {
            job.give_way()?;
            job.overlay.ended(job.objects, Object::Reference(first))?
        }
        read => read?,
    };
    let (found, work) = held(job, object, id)?;
    job.known.borrow_mut().keep(key, &found, work);
    Ok(found)
}

/// `value`, given directly, shared with what holds and counts it.
pub(crate) fn sharing(value: Rc<Object>) -> Resolved {
    Resolved {
        bytes: size(&value),
        id: None,
        value,
    }
}

/// About the bytes `value` holds, as copying it counts them; a stream's bytes are shared, not
/// copied.
pub(crate) fn size(value: &Object) -> u64 {
    // Allocated only for parts.
    let (mut pending, mut next) = (Vec::new(), Some(value));
    let mut total = 0_u64;
    while let Some(item) = next.take().or_else(|| pending.pop()) {
        total = total.saturating_add(OBJECT);
        if let Some(parts) = items(item) {
            pending.extend(parts);
        } else if let Some(listed) = pairs(item) {
            for pair in listed {
                total = total.saturating_add(wide(pair.0.len()));
                pending.push(&pair.1);
            }
        } else {
            let own = name(item).or_else(|| text(item)).map_or(0, <[u8]>::len);
            total = total.saturating_add(wide(own));
        }
    }
    total
}

/// About the bytes the dictionary `entries` holds, as [`size`] counts them.
pub(crate) fn sized(entries: &Dictionary) -> u64 {
    entries.iter().fold(OBJECT, |total, pair| {
        total
            .saturating_add(wide(pair.0.len()))
            .saturating_add(size(&pair.1))
    })
}

/// `value` again, the work and bytes of copying it added to `weight`; it nests as far as objects
/// are read.
fn weighed(value: Object, weight: &mut Weight) -> Object {
    weight.part();
    let pairs = |listed: Dictionary, total: &mut Weight| -> Dictionary {
        listed
            .into_iter()
            .map(|(key, item)| {
                total.add(key.capacity());
                (key, weighed(item, total))
            })
            .collect()
    };
    match value {
        Object::Array(items) => Object::Array(
            items
                .into_iter()
                .map(|item| weighed(item, weight))
                .collect(),
        ),
        Object::Dictionary(listed) => Object::Dictionary(pairs(listed, weight)),
        Object::Name(name) => {
            weight.add(name.capacity());
            Object::Name(name)
        }
        // A stream's bytes are shared, not copied.
        Object::Stream(listed, data) => Object::Stream(pairs(listed, weight), data),
        Object::String(text) => {
            weight.add(text.capacity());
            Object::String(text)
        }
        other @ (Object::Boolean(_)
        | Object::Integer(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)) => other,
    }
}
