//! Setting a page boundary (ISO 32000-2:2020, 7.7.3.3, 14.11.2).

use super::display::{attribute, decimal, fixed};
use super::{Boundary, LETTER, Page, SetBoundaryOptions, clip, held_rectangle};
use crate::overlay::Object;
use crate::{ErrorCode, PdfError};

/// The boxes kept within the media box (14.11.2).
const CLIPPED: [&[u8]; 4] = [b"ArtBox", b"BleedBox", b"CropBox", b"TrimBox"];

/// The operation errors name.
const SET: &str = "Page::set_boundary";

/// Whether `[left, bottom, right, top]` has an area.
const fn area(rectangle: [f64; 4]) -> bool {
    let [left, bottom, right, top] = rectangle;
    left < right && bottom < top
}

/// `rectangle` as a PDF array.
fn array(rectangle: [f64; 4]) -> Object {
    Object::Array(Vec::from(rectangle.map(Object::Real)))
}

/// Sets the boundary `options` give as the page's own (ISO 32000-2:2020, 7.7.3.4, 14.11.2).
///
/// Another box is clipped to the media box. A media box set keeps the page's own others within
/// it, removing one wholly outside, and overrides an inherited crop box wholly outside.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a width or height not above 0, a number not finite or out of range, or a box other than the media box sharing no area with it, [`ErrorCode::Malformed`] for a damaged page object, box or page tree, one not a dictionary, under strict a missing media box or a page tree node its own ancestor, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(super) fn set(page: &Page, options: &SetBoundaryOptions) -> Result<(), PdfError> {
    let invalid = || PdfError::new(ErrorCode::InvalidArgument, SET);
    // Exact in fixed point, so that the size reads back as given.
    let edges = |start: f64, length: f64| -> Option<[f64; 2]> {
        let low = fixed(start)?;
        let high = low.checked_add(fixed(length).filter(|units| *units > 0)?)?;
        Some([decimal(low).parse().ok()?, decimal(high).parse().ok()?])
    };
    let [left, right] = edges(options.x, options.width).ok_or_else(invalid)?;
    let [bottom, top] = edges(options.y, options.height).ok_or_else(invalid)?;
    let given = [left, bottom, right, top];
    let (_call, objects) = page.store.call(SET);
    let overlay = &*page.overlay;
    let number = page.id.number;
    let mut dictionary = overlay
        .resolve(objects, page.id)
        .map_err(|error| error.in_object(number))?;
    if !matches!(dictionary, Object::Dictionary(_)) {
        return Err(objects.malformed().in_object(number));
    }
    let boxed = |node: &Object, key: &[u8], inherit: bool| {
        let found = attribute(objects, overlay, node, key, inherit)?;
        if matches!(found, Object::Null) {
            return Ok(None);
        }
        held_rectangle(objects, overlay, found)
            .map(Some)
            .map_err(|error| error.in_object(number))
    };
    let key: &[u8] = match options.kind {
        Boundary::Art => b"ArtBox",
        Boundary::Bleed => b"BleedBox",
        Boundary::Crop => b"CropBox",
        Boundary::Media => b"MediaBox",
        Boundary::Trim => b"TrimBox",
    };
    let stored = if options.kind == Boundary::Media {
        for own_key in CLIPPED {
            if let Some(own) = boxed(&dictionary, own_key, false)? {
                let kept = clip(own, given);
                dictionary.set(own_key, area(kept).then(|| array(kept)));
            }
        }
        if boxed(&dictionary, b"CropBox", true)?.is_some_and(|crop| !area(clip(crop, given))) {
            dictionary.set(b"CropBox", Some(array(given)));
        }
        given
    } else {
        let media = if let Some(found) = boxed(&dictionary, b"MediaBox", true)? {
            found
        } else {
            objects.deviation("7.7.3.3", "MediaBox missing", Some(number), None)?;
            LETTER
        };
        let kept = clip(given, media);
        if !area(kept) {
            return Err(invalid());
        }
        kept
    };
    dictionary.set(key, Some(array(stored)));
    overlay.set_aside(page.id, dictionary, SET)
}
