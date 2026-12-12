//! The resources content sees (ISO 32000-2:2020, 7.8.3).

use alloc::rc::Rc;
use core::cell::{OnceCell, RefCell};

use crate::PdfError;
use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::render::data::{Resolved, entry, pairs, resolve, wide};
use crate::render::job::Job;
use crate::render::text::Font;

/// The most items of a colour space array: `DeviceN` has five.
pub(crate) const SPACE_ITEMS: usize = 5;

/// A category of resources (7.8.3).
#[derive(Clone, Copy)]
pub(crate) enum Category {
    /// `ColorSpace`.
    ColorSpace,
    /// `ExtGState`.
    ExtGState,
    /// `Font`.
    Font,
    /// `Pattern`.
    Pattern,
    /// `Properties`.
    Properties,
    /// `Shading`.
    Shading,
    /// `XObject`.
    XObject,
}

/// The resources content sees, each category read once.
pub(crate) struct Scope {
    /// The categories read, in [`Category`]'s order.
    pub categories: [OnceCell<Resolved>; 7],
    /// Of the `Pattern` entries that are references, the id each ends at and its place, by id,
    /// those referring to it directly first, then in order; once read (7.3.10).
    pub chained: OnceCell<Vec<(ObjectId, usize)>>,
    /// Fonts given directly, by name, so that each is read once.
    pub fonts: RefCell<Vec<(Vec<u8>, Rc<Font>)>>,
    /// The resource dictionary.
    pub resources: Resolved,
}

impl Scope {
    /// The resources `resources`.
    pub(crate) fn new(resources: Resolved) -> Self {
        Self {
            categories: <[OnceCell<Resolved>; 7]>::default(),
            chained: OnceCell::new(),
            fonts: RefCell::default(),
            resources,
        }
    }
}

/// The category `category` of the resources of `scope`, read once there (7.8.3).
///
/// # Errors
///
/// As [`entry`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(crate) fn listed<'scope>(
    job: &Job<'_>,
    scope: &'scope Scope,
    category: Category,
) -> Result<&'scope Resolved, PdfError> {
    let [
        spaces,
        states,
        fonts,
        patterns,
        properties,
        shadings,
        xobjects,
    ] = scope.categories.each_ref();
    let (cell, key): (&OnceCell<Resolved>, &[u8]) = match category {
        Category::ColorSpace => (spaces, b"ColorSpace"),
        Category::ExtGState => (states, b"ExtGState"),
        Category::Font => (fonts, b"Font"),
        Category::Pattern => (patterns, b"Pattern"),
        Category::Properties => (properties, b"Properties"),
        Category::Shading => (shadings, b"Shading"),
        Category::XObject => (xobjects, b"XObject"),
    };
    if let Some(found) = cell.get() {
        return Ok(found);
    }
    let found = entry(job, &scope.resources.value, key)?;
    Ok(cell.get_or_init(|| found))
}

/// The resource `name` of `category`; `None` when missing.
///
/// # Errors
///
/// As [`resolve`] and [`space`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(crate) fn named(
    job: &Job<'_>,
    scope: &Scope,
    category: Category,
    name: &[u8],
) -> Result<Option<Resolved>, PdfError> {
    let held = listed(job, scope, category)?;
    let entries = pairs(&held.value).map_or(&[][..], Vec::as_slice);
    job.spend(wide(entries.len()))?;
    let Some(listed) = entries.iter().find(|listed| listed.0 == name) else {
        return Ok(None);
    };
    let found = if matches!(category, Category::ColorSpace) {
        space(job, &listed.1)?
    } else {
        resolve(job, &listed.1)?
    };
    Ok((!matches!(*found.value, Object::Null)).then_some(found))
}

/// The colour space `value`, followed through references; a stored array too long for one is
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) before it is read (ISO 32000-2:2020,
/// 8.6.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for an array too long, else as [`resolve`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(crate) fn space(job: &Job<'_>, value: &Object) -> Result<Resolved, PdfError> {
    if let Object::Reference(id) = *value
        && !job.overlay.is_changed()
        && job.objects.longer(id, SPACE_ITEMS)?
    {
        return Err(job.objects.malformed());
    }
    resolve(job, value)
}
