//! Typed entries, resources and stream data (ISO 32000-2:2020, 7.3, 7.4, 7.8.3).

mod object;
mod resources;
mod stream;

pub(crate) use object::{
    Known, compact, copy, followed, made, reference, resolve, resolved, sharing, size, sized,
};
pub(crate) use resources::{Category, Scope, listed, named, space};
pub(crate) use stream::{
    Bytes, Chunked, Chunks, Reopen, Streams, all, chunked, coded, content, kept, open, shared,
    start, whole,
};

use alloc::rc::Rc;

use crate::PdfError;
use crate::objects::ObjectId;
use crate::overlay::{Dictionary, Object};
use crate::render::fixed::Fixed;
use crate::render::geometry::Matrix;
use crate::render::job::Job;

/// The bytes of an object resolved past which it counts against the decoded limit while alive.
pub(super) const LENT: u64 = 0x1000;

/// What is missing.
const NULL: Object = Object::Null;

/// An object resolved and the id it was reached by: shared, and counted against the decoded
/// limit while alive when larger than [`LENT`]. Only [`Resolved::small`] copies it out.
#[derive(Clone)]
pub(crate) struct Resolved {
    /// About the bytes it holds.
    bytes: u64,
    /// Its id; none when direct.
    id: Option<ObjectId>,
    /// The object.
    value: Rc<Object>,
}

impl Resolved {
    /// Its id; none when direct.
    pub(crate) const fn id(&self) -> Option<ObjectId> {
        self.id
    }

    /// Whether it is `value`.
    pub(crate) fn is(&self, value: &Rc<Object>) -> bool {
        Rc::ptr_eq(&self.value, value)
    }

    /// Whether the job that read it counts it while alive: one of more than [`LENT`] bytes.
    pub(crate) const fn lent(&self) -> bool {
        self.bytes > LENT
    }

    /// Whether it is `other`: the same object read, or reached by the same reference.
    pub(crate) fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.value, &other.value) || (self.id.is_some() && self.id == other.id)
    }

    /// The object, shared.
    pub(crate) fn shared(&self) -> Rc<Object> {
        Rc::clone(&self.value)
    }

    /// A copy of it, which counts nowhere: so only of one of at most [`LENT`] bytes; a larger one
    /// is past a cap, as [`Job::capped`] tells.
    ///
    /// # Errors
    ///
    /// Past [`LENT`] bytes, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed).
    pub(crate) fn small(&self, job: &Job<'_>) -> Result<Object, PdfError> {
        if self.bytes > LENT {
            return Err(job.capped());
        }
        Ok(Object::clone(&self.value))
    }

    /// The object.
    pub(crate) fn value(&self) -> &Object {
        &self.value
    }
}

/// The resolved items of the array `key` of `owner`, at most `most` of them, each checked beside
/// those before; none when null; another object, or more items, is malformed.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for another object or more items, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) if they do not fit, else as [`resolve`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(crate) fn array(
    job: &Job<'_>,
    owner: &Object,
    key: &[u8],
    most: usize,
) -> Result<Vec<Resolved>, PdfError> {
    let listed = entry(job, owner, key)?;
    if matches!(*listed.value, Object::Null) {
        return Ok(Vec::new());
    }
    let items = items(&listed.value).ok_or_else(|| job.objects.malformed())?;
    if items.len() > most {
        return Err(job.objects.malformed());
    }
    let mut found = Vec::new();
    let mut total = 0_u64;
    for item in items {
        let one = resolve(job, item)?;
        total = total
            .saturating_add(one.bytes)
            .saturating_add(wide(size_of::<Resolved>()));
        job.fits(total)?;
        found.push(one);
    }
    Ok(found)
}

/// The value of `key` of `owner`, resolved; null when missing.
///
/// # Errors
///
/// As [`resolve`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object stream in an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(crate) fn entry(job: &Job<'_>, owner: &Object, key: &[u8]) -> Result<Resolved, PdfError> {
    let listed = pairs(owner).map_or(&[][..], Vec::as_slice);
    job.spend(wide(listed.len()))?;
    listed
        .iter()
        .find(|pair| pair.0 == key)
        .map_or_else(|| resolved(job, Object::Null), |pair| resolve(job, &pair.1))
}

/// The items of `value` when it is an array, borrowed.
pub(crate) fn items(value: &Object) -> Option<&[Object]> {
    match *value {
        Object::Array(ref items) => Some(items),
        Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => None,
    }
}

/// The matrix `key` of `owner`; the identity when missing.
///
/// # Errors
///
/// As [`numbers`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for other than six numbers, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`resolve`].
pub(crate) fn matrix(job: &Job<'_>, owner: &Object, key: &[u8]) -> Result<Matrix, PdfError> {
    Ok(numbers(job, owner, key)?.map_or_else(Matrix::identity, |terms| Matrix { terms }))
}

/// The name `value` is, borrowed.
pub(crate) fn name(value: &Object) -> Option<&[u8]> {
    match *value {
        Object::Name(ref bytes) => Some(bytes),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => None,
    }
}

/// The `COUNT` numbers of the array `key` of `owner`; `None` when null.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for other than `COUNT` numbers, else as [`resolve`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(crate) fn numbers<const COUNT: usize>(
    job: &Job<'_>,
    owner: &Object,
    key: &[u8],
) -> Result<Option<[Fixed; COUNT]>, PdfError> {
    let listed = entry(job, owner, key)?;
    if matches!(*listed.value, Object::Null) {
        return Ok(None);
    }
    let items = items(&listed.value)
        .filter(|items| items.len() == COUNT)
        .ok_or_else(|| job.objects.malformed())?;
    let mut found = [Fixed::default(); COUNT];
    for (slot, item) in found.iter_mut().zip(items) {
        *slot = Fixed::from_object(&resolve(job, item)?.value)
            .ok_or_else(|| job.objects.malformed())?;
    }
    Ok(Some(found))
}

/// The entries of `value` when it is a dictionary or stream, borrowed.
pub(crate) const fn pairs(value: &Object) -> Option<&Dictionary> {
    match *value {
        Object::Dictionary(ref listed) | Object::Stream(ref listed, _) => Some(listed),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::String(_) => None,
    }
}

/// The value of `key` of `owner` as it is stored, unresolved; null when missing.
pub(crate) fn stored<'owner>(owner: &'owner Object, key: &[u8]) -> &'owner Object {
    let listed = pairs(owner).map_or(&[][..], Vec::as_slice);
    listed
        .iter()
        .find(|pair| pair.0 == key)
        .map_or(&NULL, |pair| &pair.1)
}

/// The string `value` is, borrowed.
pub(crate) fn text(value: &Object) -> Option<&[u8]> {
    match *value {
        Object::String(ref bytes) => Some(bytes),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..) => None,
    }
}

/// A count of bytes as the decoded limit counts them.
pub(crate) fn wide(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}
