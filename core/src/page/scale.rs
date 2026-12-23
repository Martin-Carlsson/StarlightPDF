//! Scaling a page with its content and annotations (ISO 32000-2:2020, 8.3.2.3, 12.5.2, 14.11.2).
//!
//! Numbers are fixed point, [`SCALE`](super::display::SCALE) units per point.

use alloc::collections::BTreeSet;

use super::display::{decimal, fixed, inherited, product, streams};
use super::{LETTER, Page};
use crate::annotations::{number, numbers};
use crate::objects::ObjectId;
use crate::overlay::{Data, Object, Overlay};
use crate::store::Objects;
use crate::{ErrorCode, PdfError};

/// The annotation entries of numbers that scale with the page (ISO 32000-2:2020, 12.5.2, 12.5.6).
const POINTS: [&[u8]; 6] = [b"Rect", b"QuadPoints", b"L", b"Vertices", b"CL", b"RD"];

/// The operation errors name.
const SCALE_BY: &str = "Page::scale_by";

/// Scales `page`, its boundaries, content and annotations, by `by` about the origin of
/// default user space; `Rotate` and `UserUnit` stay (ISO 32000-2:2020, 7.7.3.3, 12.5.2, 14.11.2).
///
/// The page's own `MediaBox` is written, its `CropBox` where it has or inherits one, the others
/// where its own; the content is wrapped in `q` and `cm` … `Q`; each annotation in `Annots` is
/// scaled once, its appearance fitted to its `Rect`. A failure changes nothing.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a scale not above 0 or not finite, or a result that overflows or a box that loses its width or height, [`ErrorCode::Malformed`] for a damaged page, box, contents or object, [`ErrorCode::LimitExceeded`] past a limit or out of object numbers, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(super) fn by(page: &Page, by: f64) -> Result<(), PdfError> {
    page.overlay.ensure_open(SCALE_BY)?;
    let scale = fixed(by).filter(|units| *units > 0).ok_or_else(invalid)?;
    let objects = page.store.objects(SCALE_BY);
    let overlay = &*page.overlay;
    let numbered = |error: PdfError| error.in_object(page.id.number);
    let mut dictionary = overlay.resolve(objects, page.id).map_err(numbered)?;
    if !matches!(dictionary, Object::Dictionary(_)) {
        return Err(numbered(objects.malformed()));
    }
    let scaled = |value: Object| scaled_box(objects, overlay, value, scale).map_err(numbered);
    let media = if let Some(found) =
        scaled(inherited(objects, overlay, &dictionary, b"MediaBox").map_err(numbered)?)?
    {
        found
    } else {
        times(&LETTER.map(|value| fixed(value).unwrap_or_default()), scale)?
    };
    let mut boxes = vec![(b"MediaBox".as_slice(), media)];
    let crop = inherited(objects, overlay, &dictionary, b"CropBox").map_err(numbered)?;
    if let Some(found) = scaled(crop)? {
        boxes.push((b"CropBox", found));
    }
    for key in [b"BleedBox".as_slice(), b"TrimBox", b"ArtBox"] {
        if let Some(found) = scaled(dictionary.get(key).unwrap_or(Object::Null))? {
            boxes.push((key, found));
        }
    }
    let existing = streams(objects, overlay, dictionary.get(b"Contents")).map_err(numbered)?;
    let (listed, held) = overlay
        .ended(objects, dictionary.get(b"Annots").unwrap_or(Object::Null))
        .map_err(numbered)?;
    let mut annots = match listed {
        Object::Array(items) => Some(items),
        Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => None,
    };
    let mut seen: BTreeSet<(u32, u16)> = BTreeSet::new();
    let mut indirect: Vec<(ObjectId, Object)> = Vec::new();
    for item in annots.iter_mut().flatten() {
        let (found, id) = overlay.ended(objects, item.clone()).map_err(numbered)?;
        if !matches!(found, Object::Dictionary(_)) {
            continue;
        }
        match id {
            Some(at) if seen.insert((at.number, at.generation)) => indirect.push((
                at,
                scaled_annotation(objects, overlay, found, scale)
                    .map_err(|error| error.in_object(at.number))?,
            )),
            Some(_) => {}
            None => *item = scaled_annotation(objects, overlay, found, scale).map_err(numbered)?,
        }
    }
    let wrap = if existing.is_empty() {
        None
    } else {
        let factor = decimal(scale);
        Some(format!("q {factor} 0 0 {factor} 0 0 cm\n").into_bytes())
    };
    // Two content streams, the annotations, their array and the page, paid first, so that a
    // failure changes nothing.
    overlay.room(indirect.len().saturating_add(4), SCALE_BY)?;
    if let Some(first) = wrap {
        let content = |bytes: Vec<u8>| {
            overlay.add(
                Object::Stream(Vec::new(), Data::Bytes(bytes.into())),
                SCALE_BY,
            )
        };
        let mut items = vec![Object::Reference(content(first)?)];
        items.extend(existing);
        items.push(Object::Reference(content(b"Q\n".to_vec())?));
        dictionary.set(b"Contents", Some(Object::Array(items)));
    }
    for (id, changed) in indirect {
        overlay.set(id, changed, SCALE_BY)?;
    }
    if let Some(items) = annots {
        match held {
            Some(id) => overlay.set(id, Object::Array(items), SCALE_BY)?,
            None => dictionary.set(b"Annots", Some(Object::Array(items))),
        }
    }
    for (key, value) in boxes {
        dictionary.set(key, Some(value));
    }
    overlay.set(page.id, dictionary, SCALE_BY)
}

/// The error of a scale or result that cannot be written.
fn invalid() -> PdfError {
    PdfError::new(ErrorCode::InvalidArgument, SCALE_BY)
}

/// The annotation `annotation` with its points scaled by `scale`; entries not numbers as they are.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a number that overflows, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn scaled_annotation(
    objects: Objects<'_>,
    overlay: &Overlay,
    mut annotation: Object,
    scale: i128,
) -> Result<Object, PdfError> {
    for key in POINTS {
        if let Some(found) = numbers(objects, overlay, annotation.get(key))? {
            annotation.set(key, Some(times(&found, scale)?));
        }
    }
    if let Object::Array(paths) = overlay.entry(objects, &annotation, b"InkList")? {
        let mut ink = Vec::with_capacity(paths.len());
        for path in paths {
            let Some(found) = numbers(objects, overlay, Some(path))? else {
                return Ok(annotation);
            };
            ink.push(times(&found, scale)?);
        }
        annotation.set(b"InkList", Some(Object::Array(ink)));
    }
    Ok(annotation)
}

/// The box `value` times `scale`; none when null.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for one that overflows or loses its width or height, [`ErrorCode::Malformed`] for other than four numbers or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn scaled_box(
    objects: Objects<'_>,
    overlay: &Overlay,
    value: Object,
    scale: i128,
) -> Result<Option<Object>, PdfError> {
    if matches!(overlay.direct(objects, value.clone())?, Object::Null) {
        return Ok(None);
    }
    let Some([x0, y0, x1, y1]) =
        numbers(objects, overlay, Some(value))?.and_then(|found| <[i128; 4]>::try_from(found).ok())
    else {
        return Err(objects.malformed());
    };
    let scaled: Vec<i128> = [x0, y0, x1, y1]
        .iter()
        .map(|corner| product(*corner, scale))
        .collect::<Option<_>>()
        .ok_or_else(invalid)?;
    if let [left, bottom, right, top] = *scaled.as_slice()
        && ((x0 != x1 && left == right) || (y0 != y1 && bottom == top))
    {
        return Err(invalid());
    }
    Ok(Some(Object::Array(
        scaled.into_iter().map(number).collect(),
    )))
}

/// `values` times `scale`.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for one that overflows.
fn times(values: &[i128], scale: i128) -> Result<Object, PdfError> {
    values
        .iter()
        .map(|value| product(*value, scale).map(number).ok_or_else(invalid))
        .collect::<Result<_, _>>()
        .map(Object::Array)
}
