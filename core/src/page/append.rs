//! Appending a drawing to a page (ISO 32000-2:2020, 7.8.2, 7.8.3, 8.4.2).

mod open;

use alloc::collections::BTreeMap;

use open::Closed;

use super::Page;
use super::display::{decimal, display, inherited, streams};
use crate::drawing::BlendMode;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::store::{Bounds, Objects, allowed, work_limit};
use crate::{ErrorCode, PdfError};

/// The start of a content stream made here, which leaves the graphics state as the page began it.
const DRAWN: &str = "%drawn\n";

/// A resource a drawing names.
pub(super) struct Resource<'making> {
    /// Its category.
    pub category: &'static [u8],
    /// The most objects `make` adds.
    pub count: usize,
    /// Gives it, adding the objects it refers to.
    pub make: &'making dyn Fn() -> Result<Object, PdfError>,
    /// The start of its name.
    pub prefix: &'static str,
    /// Whether an object, direct or added or changed here, serves as it, where one may.
    pub same: Option<Serves<'making>>,
}

/// Whether an object serves as a resource.
type Serves<'making> = &'making dyn Fn(&Object) -> bool;

/// Appends to `page` the operators `before`, the name of `resource` where given, and `after`,
/// painting with `opacity` and `blend`.
///
/// Their user space is in points on the page as displayed, from its top-left corner, y down, and
/// their graphics state otherwise initial, whatever the page's content leaves. A failure leaves
/// the page unchanged.
///
/// # Errors
///
/// `resource`'s; [`ErrorCode::Malformed`] for a damaged page, resources or object, a page tree node its own ancestor under strict, content that ends in an array, dictionary, string or inline image, or other damaged content under strict, [`ErrorCode::LimitExceeded`] past a limit, out of work or object numbers, or for content that leaves too much open, [`ErrorCode::Unsupported`] for content or an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(super) fn append(
    page: &Page,
    operation: &'static str,
    (opacity, blend): (f64, BlendMode),
    (before, after): (&str, &str),
    resource: Option<&Resource<'_>>,
) -> Result<(), PdfError> {
    let objects = page.store.objects(operation);
    let overlay = &*page.overlay;
    let numbered = |error: PdfError| error.in_object(page.id.number);
    let mut dictionary = overlay.resolve(objects, page.id).map_err(numbered)?;
    if !matches!(dictionary, Object::Dictionary(_)) {
        return Err(numbered(objects.malformed()));
    }
    let matrix = display(objects, overlay, &dictionary)
        .map_err(numbered)?
        .matrix;
    let state = (opacity < 1.0_f64 || blend != BlendMode::Normal).then(|| state(opacity, blend));
    let mut resources = if state.is_some() || resource.is_some() {
        let found = inherited(objects, overlay, &dictionary, b"Resources").map_err(numbered)?;
        dictionary_entries(objects, overlay, found).map_err(numbered)?
    } else {
        Dictionary::new()
    };
    let equal = |found: &Object| gives(found, opacity, blend);
    let free =
        |category, prefix, same| named(objects, overlay, &resources, (category, prefix, same));
    let state_listed = state
        .is_some()
        .then(|| free(b"ExtGState", "GS", Some(&equal)))
        .transpose()?;
    let listed = resource
        .map(|given| free(given.category, given.prefix, given.same))
        .transpose()?;
    let mut existing = streams(objects, overlay, dictionary.get(b"Contents"))?;
    let open = left(objects, overlay, &existing)?;
    let wrapped = open.is_some();
    let (copies, closing) = open.unwrap_or_default();
    let mut operators = format!("{DRAWN}{closing}q");
    for number in matrix {
        operators.push(' ');
        operators.push_str(&decimal(number));
    }
    operators.push_str(" cm\n");
    if let Some((_, ref label)) = state_listed {
        operators.push('/');
        operators.push_str(label);
        operators.push_str(" gs\n");
    }
    operators.push_str(before);
    if let Some((_, ref label)) = listed {
        operators.push_str(label);
    }
    operators.push_str(after);
    operators.push_str(" Q\n");
    // The page and two streams beside, paid first, so that a failure changes nothing.
    let count = resource.map_or(0, |given| given.count);
    overlay.room(
        copies.len().saturating_add(count).saturating_add(3),
        operation,
    )?;
    overlay.share(copies, &mut existing, operation)?;
    let content = |bytes: Vec<u8>| {
        overlay
            .add(
                Object::Stream(Vec::new(), Data::Bytes(bytes.into())),
                operation,
            )
            .map(Object::Reference)
    };
    let mut list = |category: &[u8], (mut entries, label): (Dictionary, String), value| {
        entries.push((label.into_bytes(), value));
        resources.retain(|entry| entry.0 != category);
        resources.push((category.to_vec(), Object::Dictionary(entries)));
    };
    let new =
        |place: &(Dictionary, String)| place.0.iter().all(|entry| entry.0 != place.1.as_bytes());
    if let (Some(given), Some(place)) = (resource, listed)
        && new(&place)
    {
        list(given.category, place, (given.make)()?);
    }
    if let (Some(value), Some(place)) = (state, state_listed)
        && new(&place)
    {
        list(b"ExtGState", place, value);
    }
    if !resources.is_empty() {
        dictionary.set(b"Resources", Some(Object::Dictionary(resources)));
    }
    let own = content(operators.into_bytes())?;
    let contents = if existing.is_empty() {
        own
    } else {
        let mut items = Vec::new();
        if wrapped {
            items.push(content(b"q\n".to_vec())?);
        }
        items.extend(existing);
        items.push(own);
        Object::Array(items)
    };
    dictionary.set(b"Contents", Some(contents));
    overlay.set(page.id, dictionary, operation)
}

/// The entries of the dictionary `value`; none when null.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for other than null or a dictionary or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn dictionary_entries(
    objects: Objects<'_>,
    overlay: &Overlay,
    value: Object,
) -> Result<Dictionary, PdfError> {
    match overlay.direct(objects, value)? {
        Object::Null => Ok(Vec::new()),
        Object::Dictionary(entries) => Ok(entries),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => Err(objects.malformed()),
    }
}

/// Whether `found` is as [`state`] gives it.
fn gives(found: &Object, opacity: f64, blend: BlendMode) -> bool {
    let number = |key: &[u8]| matches!(found.get(key), Some(Object::Real(value)) if value.to_bits() == opacity.to_bits());
    matches!(*found, Object::Dictionary(ref entries) if entries.len() == 3)
        && number(b"ca")
        && number(b"CA")
        && matches!(found.get(b"BM"), Some(Object::Name(name)) if name == blend.name().as_bytes())
}

/// What [`open::closed`] gives for the page's content streams `existing`, then the `Q` of a `q`
/// before them; none without any, or where the last was made here.
///
/// # Errors
///
/// As [`open::closed`].
fn left(
    objects: Objects<'_>,
    overlay: &Overlay,
    existing: &[Object],
) -> Result<Option<Closed>, PdfError> {
    let drawn = match existing.last() {
        Some(&Object::Reference(id)) => matches!(
            overlay.get(objects, id.number)?,
            Some((_, Object::Stream(_, Data::Bytes(bytes)))) if bytes.starts_with(DRAWN.as_bytes())
        ),
        Some(_) => false,
        None => true,
    };
    if drawn {
        return Ok(None);
    }
    let bounds = Bounds::default();
    // Content may be read twice: scanned, then copied.
    let decoded = objects.decoded_limit();
    bounds.work.set(allowed(
        objects,
        work_limit(objects, 0).saturating_add(decoded.saturating_mul(2)),
    ));
    let (copies, mut closing) = open::closed(objects.within(&bounds), overlay, existing)?;
    closing.push_str("Q\n");
    Ok(Some((copies, closing)))
}

/// The entries of `category` in `resources`, and a name starting with `prefix` none has, or that
/// of an object which is `same`.
///
/// # Errors
///
/// As [`dictionary_entries`].
fn named(
    objects: Objects<'_>,
    overlay: &Overlay,
    resources: &Dictionary,
    (category, prefix, same): (&[u8], &str, Option<Serves<'_>>),
) -> Result<(Dictionary, String), PdfError> {
    let held = resources
        .iter()
        .find(|entry| entry.0 == category)
        .map_or(Object::Null, |entry| entry.1.clone());
    let entries = dictionary_entries(objects, overlay, held)?;
    let taken: BTreeMap<&[u8], &Object> = entries
        .iter()
        .map(|entry| (entry.0.as_slice(), &entry.1))
        .collect();
    let label = (1_usize..=entries.len().saturating_add(1))
        .map(|number| {
            let label = format!("{prefix}{number}");
            let usable = match (taken.get(label.as_bytes()), same) {
                (None, _) => true,
                (Some(&&Object::Reference(id)), Some(serves)) => overlay
                    .get(objects, id.number)?
                    .is_some_and(|found| found.0 == id.generation && serves(&found.1)),
                (Some(&found), Some(serves)) => serves(found),
                (Some(_), None) => false,
            };
            Ok(usable.then_some(label))
        })
        .find_map(Result::transpose)
        .transpose()?
        .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, objects.operation()))?;
    Ok((entries, label))
}

/// The opacity `given`, 1 by default.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] outside 0 to 1.
pub(crate) fn opacity(given: Option<f64>, operation: &'static str) -> Result<f64, PdfError> {
    let value = given.unwrap_or(1.0_f64);
    if (0.0_f64..=1.0_f64).contains(&value) {
        Ok(value)
    } else {
        Err(PdfError::new(ErrorCode::InvalidArgument, operation))
    }
}

/// The graphics state parameters of `opacity` and `blend` (ISO 32000-2:2020, 8.4.5).
pub(crate) fn state(opacity: f64, blend: BlendMode) -> Object {
    Object::Dictionary(vec![
        (b"BM".to_vec(), Object::Name(blend.name().into())),
        (b"CA".to_vec(), Object::Real(opacity)),
        (b"ca".to_vec(), Object::Real(opacity)),
    ])
}
