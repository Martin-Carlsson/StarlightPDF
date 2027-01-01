//! What a redaction or an edit changes, held until all of it is known, then set at once.

use alloc::borrow::Cow;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;

use crate::PdfError;
use crate::objects::ObjectId;
use crate::overlay::{Data, Embed, Object, Overlay, Reading};
use crate::render::data;
use crate::render::job::Job;
use crate::store::Held;

/// The bytes held, and by number objects as they were, none where not staged.
type Past = (u64, BTreeMap<u32, Option<(u16, Object)>>);

/// Objects changed and added, not yet in the overlay.
#[derive(Default)]
pub(crate) struct Stage {
    /// About the bytes they hold.
    bytes: u64,
    /// Those bytes held of the memory budget until all is set, where they are.
    held: Option<Held>,
    /// The streams added, by dictionary and data, so that one made again is shared.
    made: BTreeMap<(String, Arc<[u8]>), ObjectId>,
    /// They, by number.
    objects: BTreeMap<u32, (u16, Object)>,
    /// What [`Self::undo`] sets: the bytes then, and by number each object set since, as it was.
    past: Option<Past>,
    /// How many numbers it took.
    reserved: u32,
}

impl Stage {
    /// Adds `object` under a new number, or gives that of the same stream added before.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when numbers run out or past the decoded limit, [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
    pub(crate) fn add(&mut self, job: &Job<'_>, object: Object) -> Result<ObjectId, PdfError> {
        let key = if let Object::Stream(ref entries, ref data) = object
            && let Data::Bytes(ref bytes) = **data
        {
            let mut text = String::new();
            Object::Dictionary(entries.clone()).syntax(&mut text);
            let found = (text, Arc::clone(bytes));
            if let Some(&id) = self.made.get(&found) {
                return Ok(id);
            }
            Some(found)
        } else {
            None
        };
        let id = self.reserve(job)?;
        self.set(job, id, object)?;
        if let Some(found) = key {
            if let Some(ref mut held) = self.held {
                held.take(data::wide(found.0.capacity()), job.objects.operation())?;
            }
            let _old: Option<ObjectId> = self.made.insert(found, id);
        }
        Ok(id)
    }

    /// One that holds what it keeps of `held`'s memory budget until it sets it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out.
    pub(crate) fn budgeted(held: &Held, operation: &'static str) -> Result<Self, PdfError> {
        Ok(Self {
            held: Some(held.hold(0, operation)?),
            ..Self::default()
        })
    }

    /// Sets them all in `reading`'s overlay at once, `how` as [`Reading::commit`] takes it.
    ///
    /// # Errors
    ///
    /// As [`Reading::commit`].
    pub(crate) fn commit(
        self,
        reading: &Reading,
        how: (bool, bool, &Embed<'_>),
        operation: &'static str,
    ) -> Result<(), PdfError> {
        // Given back, as the overlay then pays for them.
        drop(self.held);
        reading.commit(self.objects, how, operation)
    }

    /// Object `id` as staged, else as `overlay` has it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
    pub(crate) fn get(&self, job: &Job<'_>, id: ObjectId) -> Result<Object, PdfError> {
        self.look(job, id).map(Cow::into_owned)
    }

    /// Whether nothing is staged.
    pub(crate) const fn is_empty(&self) -> bool {
        self.objects.is_empty()
    }

    /// [`Self::undo`] is not needed any more.
    pub(crate) fn keep(&mut self) {
        self.past = None;
    }

    /// [`Self::get`], borrowed where staged, so that a large one is not copied.
    ///
    /// # Errors
    ///
    /// As [`Self::get`].
    pub(crate) fn look(&self, job: &Job<'_>, id: ObjectId) -> Result<Cow<'_, Object>, PdfError> {
        let overlay: &Overlay = &job.overlay;
        match self.objects.get(&id.number) {
            Some(&(generation, ref object)) if generation == id.generation => {
                Ok(Cow::Borrowed(object))
            }
            Some(_) | None => overlay.resolve(job.objects, id).map(Cow::Owned),
        }
    }

    /// A new number, for an object added or made as it is committed.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when numbers run out.
    pub(crate) fn reserve(&mut self, job: &Job<'_>) -> Result<ObjectId, PdfError> {
        let id = job.overlay.reserve()?;
        self.reserved = self.reserved.saturating_add(1);
        Ok(id)
    }

    /// How many numbers it took.
    pub(crate) const fn reserved(&self) -> u32 {
        self.reserved
    }

    /// The bytes more that fit within the decoded limit.
    pub(crate) fn room(&self, job: &Job<'_>) -> u64 {
        job.objects.decoded_limit().saturating_sub(self.bytes)
    }

    /// Stages `object` as object `id`, all staged within the decoded limit; not where its number
    /// holds another generation, which `id` does not name (7.3.10).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past the decoded limit, [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) reading its generation.
    pub(crate) fn set(
        &mut self,
        job: &Job<'_>,
        id: ObjectId,
        object: Object,
    ) -> Result<(), PdfError> {
        let generation = match self.objects.get(&id.number) {
            Some(&(found, _)) => Some(found),
            None => job.overlay.generation(job.objects, id.number)?,
        };
        if generation.is_some_and(|found| found != id.generation) {
            return Ok(());
        }
        // One staged again counts as it is now.
        let before = self
            .objects
            .get(&id.number)
            .map_or(0, |entry| held(&entry.1));
        let bytes = self
            .bytes
            .saturating_sub(before)
            .saturating_add(held(&object));
        if bytes > job.objects.decoded_limit() {
            return Err(job.limit());
        }
        self.bytes = bytes;
        if let Some(ref mut paid) = self.held {
            let old = self.objects.get(&id.number).map(|entry| entry.1.held());
            paid.take(object.held(), job.objects.operation())?;
            paid.give(old.unwrap_or_default());
        }
        let old = self.objects.insert(id.number, (id.generation, object));
        if let Some((_, ref mut past)) = self.past {
            let _first: &mut Option<(u16, Object)> = past.entry(id.number).or_insert(old);
        }
        Ok(())
    }

    /// [`Self::undo`] goes back to here.
    pub(crate) fn start(&mut self) {
        self.past = Some((self.bytes, BTreeMap::new()));
    }

    /// Nothing was staged since [`Self::start`].
    pub(crate) fn undo(&mut self) {
        let Some((bytes, past)) = self.past.take() else {
            return;
        };
        self.bytes = bytes;
        for (number, old) in past {
            if let Some(entry) = old {
                drop(self.objects.insert(number, entry));
            } else {
                drop(self.objects.remove(&number));
            }
        }
        let objects = &self.objects;
        self.made.retain(|_, id| objects.contains_key(&id.number));
    }
}

/// About the bytes `object` holds.
fn held(object: &Object) -> u64 {
    let data = match *object {
        Object::Stream(_, ref found) => match **found {
            Data::Bytes(ref bytes) => u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            Data::Produced(_) | Data::Stored(_) => 0,
        },
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::String(_) => 0,
    };
    data.saturating_add(data::size(object))
}
