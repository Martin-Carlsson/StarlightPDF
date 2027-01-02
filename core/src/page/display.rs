//! How a page is displayed: its boxes, `Rotate` and `UserUnit` (ISO 32000-2:2020, 7.7.3.3,
//! 14.11.2).
//!
//! Numbers are fixed point, [`SCALE`] units per point, exact to that unit.

use alloc::collections::BTreeSet;
use core::iter;

use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay};
use crate::sine::{BITS, sine};
use crate::store::Objects;
use crate::syntax::Value;
use crate::{ErrorCode, PdfError};

/// The deviation of a page tree node met again among its own ancestors.
pub(crate) const CYCLE: &str = "a page tree node is its own ancestor";

/// The deviation of a page tree deeper than read.
pub(crate) const DEEP: &str = "a page tree is deeper than this implementation reads";

/// Fraction digits of a fixed-point number.
pub(crate) const DIGITS: usize = 12;

/// Bytes of a page tree node worth keeping its values read, like a flat tree's root, at least.
const LARGE_NODE: u32 = 0x1000;

/// The media box of a page without one: US Letter, as [`Page::boundary`](super::Page::boundary)
/// gives it.
const LETTER: [i128; 4] = [0, 0, 612 * SCALE, 792 * SCALE];

/// Page tree nodes a walk up meets before it allocates.
const NEAR: usize = 32;

/// The deviation of a `Rotate` that is not 0, 90, 180 or 270 modulo 360.
pub(crate) const ROTATE: &str = "Rotate not an integer multiple of 90";

/// Fixed-point units per point: 10 to the [`DIGITS`].
pub(crate) const SCALE: i128 = 1_000_000_000_000;

/// An affine map in fixed point: x' = a·x + c·y + e, y' = b·x + d·y + f, as `cm` operands.
pub(crate) type Affine = [i128; 6];

/// A page as displayed.
pub(crate) struct Display {
    /// `Rotate` is not a multiple of 90 and counts as 0.
    pub bad_rotate: bool,
    /// `UserUnit` is not a positive number and counts as 1.
    pub bad_unit: bool,
    /// The map from the page as displayed, in points from its top-left corner, to default user
    /// space.
    pub matrix: Affine,
    /// `MediaBox` is missing and counts as US Letter.
    pub missing_media: bool,
    /// The displayed width and height, in units of default user space.
    pub size: [i128; 2],
    /// Points per unit of default user space.
    pub unit: i128,
    /// `size`, but 0 by 0 when the crop box is wholly outside the media box.
    pub visible: [i128; 2],
}

impl Display {
    /// What is wrong in the page's entries (ISO 32000-2:2020, 7.7.3.3).
    pub(crate) fn flaws(&self) -> impl Iterator<Item = &'static str> {
        [
            (self.missing_media, "MediaBox missing"),
            (self.bad_rotate, ROTATE),
            (self.bad_unit, "UserUnit not a positive number"),
        ]
        .into_iter()
        .filter_map(|(bad, message)| bad.then_some(message))
    }
}

/// The values of a page tree node's key and `Parent`, else what it is when not a dictionary:
/// another reference, or null when free, missing or another generation (ISO 32000-2:2020, 7.3.10).
type Entries = Result<(Option<Object>, Option<Object>), Object>;

/// A value as written, what it resolves to when a reference, and the node holding it when reached
/// by reference.
type Found = (Object, Option<Object>, Option<ObjectId>);

/// Page tree nodes met, the first [`NEAR`] in place: a walk up a tree of usual depth allocates
/// nothing.
#[derive(Default)]
struct Met {
    /// How many of `near` are met.
    count: usize,
    /// Those met after `near` filled.
    far: BTreeSet<(u32, u16)>,
    /// The first met.
    near: [ObjectId; NEAR],
}

impl Met {
    /// Whether `id` was not met before; now it is.
    fn insert(&mut self, id: ObjectId) -> bool {
        if self
            .near
            .get(..self.count)
            .unwrap_or_default()
            .contains(&id)
        {
            return false;
        }
        if let Some(slot) = self.near.get_mut(self.count) {
            *slot = id;
            self.count = self.count.saturating_add(1);
            return true;
        }
        self.far.insert((id.number, id.generation))
    }
}

/// The value of `key` in the page tree node `node`, a dictionary or a reference to one, or with
/// `inherit` in the nearest ancestor that has it, resolved; null when none has it, as [`nearest`]
/// walks.
///
/// # Errors
///
/// As [`nearest`]: [`ErrorCode::Malformed`] for a `Parent` neither null nor a dictionary, a damaged object or, under strict, a node its own ancestor, [`ErrorCode::LimitExceeded`] past a limit or out of work, under strict also for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn attribute(
    objects: Objects<'_>,
    overlay: &Overlay,
    node: &Object,
    key: &[u8],
    inherit: bool,
) -> Result<Object, PdfError> {
    Ok(match nearest(objects, overlay, node, key, inherit)? {
        Some((_, Some(resolved), _)) => resolved,
        Some((written, None, _)) => written,
        None => Object::Null,
    })
}

/// The box [`cropped`] gives, whether the crop box is wholly outside the media box: on an axis
/// beyond it, or only touching it with neither flat, and whether the media box is absent.
///
/// # Errors
///
/// As [`display`], or `bad`'s.
fn clipped(
    objects: Objects<'_>,
    overlay: &Overlay,
    dictionary: &Object,
    bad: impl Fn() -> Result<(), PdfError>,
) -> Result<([i128; 4], bool, bool), PdfError> {
    let boxed = |key: &[u8]| {
        rectangle(
            objects,
            overlay,
            inherited(objects, overlay, dictionary, key)?,
            &bad,
        )
    };
    let listed = boxed(b"MediaBox")?;
    let missing = listed.is_none();
    let media = listed.unwrap_or(LETTER);
    let [media_left, media_bottom, media_right, media_top] = media;
    let Some([crop_left, crop_bottom, crop_right, crop_top]) = boxed(b"CropBox")? else {
        return Ok((media, false, missing));
    };
    let low_x = crop_left.max(media_left);
    let low_y = crop_bottom.max(media_bottom);
    let apart = |low: i128, high: i128, start: i128, end: i128| {
        if low == high || start == end {
            high < start || low > end
        } else {
            high <= start || low >= end
        }
    };
    Ok((
        [
            low_x,
            low_y,
            crop_right.min(media_right).max(low_x),
            crop_top.min(media_top).max(low_y),
        ],
        apart(crop_left, crop_right, media_left, media_right)
            || apart(crop_bottom, crop_top, media_bottom, media_top),
        missing,
    ))
}

/// The crop box of the page `dictionary` clipped to its media box, else the media box, else US
/// Letter (ISO 32000-2:2020, 7.7.3.3, 14.11.2). A malformed box counts as absent once `bad`
/// succeeds.
///
/// # Errors
///
/// As [`display`], or `bad`'s.
pub(crate) fn cropped(
    objects: Objects<'_>,
    overlay: &Overlay,
    dictionary: &Object,
    bad: impl Fn() -> Result<(), PdfError>,
) -> Result<[i128; 4], PdfError> {
    Ok(clipped(objects, overlay, dictionary, bad)?.0)
}

/// `units` as the shortest decimal in points.
pub(crate) fn decimal(units: i128) -> String {
    let magnitude = units.unsigned_abs();
    let scale = SCALE.unsigned_abs();
    let whole = magnitude.checked_div(scale).unwrap_or_default();
    let fraction = magnitude.checked_rem(scale).unwrap_or_default();
    let mut text = if units < 0 {
        format!("-{whole}")
    } else {
        whole.to_string()
    };
    if fraction != 0 {
        text.push('.');
        text.push_str(format!("{fraction:0DIGITS$}").trim_end_matches('0'));
    }
    text
}

/// The page `dictionary` as displayed: through `Rotate`, the crop box clipped to the media box,
/// and `UserUnit` (ISO 32000-2:2020, 7.7.3.3, 14.11.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a box not four numbers, a `Parent` neither null nor a dictionary, a damaged object or, under strict, a node its own ancestor, [`ErrorCode::LimitExceeded`] past a limit or out of work, under strict also for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn display(
    objects: Objects<'_>,
    overlay: &Overlay,
    dictionary: &Object,
) -> Result<Display, PdfError> {
    let malformed = || objects.malformed();
    let ([left, bottom, right, top], outside, missing_media) =
        clipped(objects, overlay, dictionary, || Err(malformed()))?;
    let turned = rotation(objects, overlay, dictionary)?;
    let listed = overlay.entry(objects, dictionary, b"UserUnit")?;
    // One so large that a displayed point is no unit counts as wrong.
    let given = units(&listed)
        .filter(|unit| *unit > 0 && SCALE.saturating_mul(SCALE).checked_div(*unit) != Some(0));
    let unit = given.unwrap_or(SCALE);
    // A displayed point is 1 / UserUnit units, along an axis of user space.
    let step = SCALE
        .checked_mul(SCALE)
        .and_then(|square| square.checked_div(unit))
        .ok_or_else(malformed)?;
    let back = step.checked_neg().ok_or_else(malformed)?;
    // Saturating: a box too large to render still takes an image.
    let (across, down) = (right.saturating_sub(left), top.saturating_sub(bottom));
    let size = if matches!(turned.0, 90 | 270) {
        [down, across]
    } else {
        [across, down]
    };
    // `rendering` builds read it twice: `dropped_warnings` counts both.
    #[cfg(feature = "rendering")]
    drop(inherited(objects, overlay, dictionary, b"MediaBox")?);
    Ok(Display {
        bad_rotate: turned.1,
        bad_unit: given.is_none() && !matches!(listed, Object::Null),
        matrix: match turned.0 {
            90 => [0, step, step, 0, left, bottom],
            180 => [back, 0, 0, step, right, bottom],
            270 => [0, back, back, 0, right, top],
            _ => [step, 0, 0, back, left, top],
        },
        missing_media,
        size,
        unit,
        visible: if outside { [0, 0] } else { size },
    })
}

/// `value` in fixed point, its shortest decimal cut to [`DIGITS`] fraction digits; `None` when
/// not finite or too large.
pub(crate) fn fixed(value: f64) -> Option<i128> {
    let text = value.to_string();
    let magnitude = text.trim_start_matches('-');
    let (whole, fraction) = magnitude.split_once('.').unwrap_or((magnitude, ""));
    let digits: String = whole
        .chars()
        .chain(fraction.chars().chain(iter::repeat('0')).take(DIGITS))
        .collect();
    let units: i128 = digits.parse().ok()?;
    if text.starts_with('-') {
        units.checked_neg()
    } else {
        Some(units)
    }
}

/// The value of `key` in the page tree node `node`, a dictionary or a reference to one, or the
/// nearest ancestor that has it, resolved; null when none has it, as [`attribute`] walks.
///
/// # Errors
///
/// As [`nearest`]: [`ErrorCode::Malformed`] for a `Parent` neither null nor a dictionary, a damaged object or, under strict, a node its own ancestor, [`ErrorCode::LimitExceeded`] past a limit or out of work, under strict also for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn inherited(
    objects: Objects<'_>,
    overlay: &Overlay,
    node: &Object,
    key: &[u8],
) -> Result<Object, PdfError> {
    attribute(objects, overlay, node, key, true)
}

/// The value of `key` in the page tree node `node`, a dictionary or a reference to one, or with
/// `inherit` in the nearest ancestor that has it, as written and, when a reference, resolved.
///
/// None when none has it other than null; with the node that has it when reached by reference.
/// Each node is read for `key` and `Parent` only, in place where the overlay does not hold it. A
/// `Parent`, through references, neither null nor a dictionary is malformed; an ancestor met again
/// ends the walk with a warning, as does one deeper than the depth limit, which strict refuses
/// (ISO 32000-2:2020, 7.3.9, 7.3.10, 7.7.3.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a `Parent` neither null nor a dictionary, a damaged object or, under strict, a node its own ancestor, [`ErrorCode::LimitExceeded`] past a limit or out of work, under strict also for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn nearest(
    objects: Objects<'_>,
    overlay: &Overlay,
    node: &Object,
    key: &[u8],
    inherit: bool,
) -> Result<Option<Found>, PdfError> {
    let [found] = nearest_each(objects, overlay, node, ([key], inherit), |found| found)?;
    Ok(found)
}

/// [`nearest`] for each of `keys`, in one walk up that reads a node for all of them at once: a
/// split asks four of every parent of its pages. Each is held as what `keep` makes of it: resolved,
/// it may be large.
///
/// # Errors
///
/// As [`nearest`]: [`ErrorCode::Malformed`] for a `Parent` neither null nor a dictionary, a damaged object or, under strict, a node its own ancestor, [`ErrorCode::LimitExceeded`] past a limit or out of work, under strict also for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn nearest_each<Kept, const KEYS: usize>(
    objects: Objects<'_>,
    overlay: &Overlay,
    node: &Object,
    (keys, inherit): ([&[u8]; KEYS], bool),
    keep: impl Fn(Found) -> Kept,
) -> Result<[Option<Kept>; KEYS], PdfError> {
    let mut all = [const { None }; KEYS];
    let mut link = if let Object::Reference(id) = *node {
        Object::Reference(id)
    } else {
        for (key, found) in keys.into_iter().zip(&mut all) {
            let written = node.get(key).unwrap_or(Object::Null);
            *found = present(objects, overlay, written)?
                .map(|(value, resolved)| keep((value, resolved, None)));
        }
        if !inherit || all.iter().all(Option::is_some) {
            return Ok(all);
        }
        node.get(b"Parent").unwrap_or(Object::Null)
    };
    let mut visited = Met::default();
    // The object last read, which errors name.
    let mut number = None;
    let numbered = |error: PdfError, read: Option<u32>| match read {
        Some(at) => error.in_object(at),
        None => error,
    };
    'up: for _ in 0..=objects.depth_limit() {
        let holder = match link {
            Object::Null => return Ok(all),
            Object::Reference(id) => {
                // A tree has no cycle (7.7.3.4): an ancestor met again ends the walk.
                if !visited.insert(id) {
                    objects.deviation("7.7.3.4", CYCLE, Some(id.number), None)?;
                    return Ok(all);
                }
                number = Some(id.number);
                Some(id)
            }
            Object::Dictionary(_) => None,
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Real(_)
            | Object::Stream(..)
            | Object::String(_) => return Err(numbered(objects.malformed(), number)),
        };
        let mut above = Object::Null;
        for (key, found) in keys.into_iter().zip(&mut all) {
            if found.is_some() {
                continue;
            }
            let (value, parent) = if let Some(id) = holder {
                match node_entries(objects, overlay, id, key)? {
                    Ok(entries) => entries,
                    Err(next) => {
                        link = next;
                        continue 'up;
                    }
                }
            } else {
                (link.get(key), link.get(b"Parent"))
            };
            *found = present(objects, overlay, value.unwrap_or(Object::Null))
                .map_err(|error| numbered(error, number))?
                .map(|(written, resolved)| keep((written, resolved, holder)));
            above = parent.unwrap_or(Object::Null);
        }
        if !inherit || all.iter().all(Option::is_some) {
            return Ok(all);
        }
        link = above;
    }
    // Deeper than read: a cap of this implementation (7.7.3.4).
    if objects.strict() {
        return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
    }
    objects.deviation("7.7.3.4", DEEP, number, None)?;
    Ok(all)
}

/// [`Entries`] of `key` of object `id`, the overlay's or read in place; a node neither a
/// dictionary, a reference nor null is malformed.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a node neither a dictionary, a reference nor null or a damaged object, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn node_entries(
    objects: Objects<'_>,
    overlay: &Overlay,
    id: ObjectId,
    key: &[u8],
) -> Result<Entries, PdfError> {
    if let Some((generation, object)) =
        overlay.get_entries(objects, id.number, &[key, b"Parent"])?
    {
        if generation != id.generation {
            return Ok(Err(Object::Null));
        }
        return Ok(match object {
            Object::Dictionary(_) => Ok((object.get(key), object.get(b"Parent"))),
            Object::Null | Object::Reference(_) => Err(object),
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Real(_)
            | Object::Stream(..)
            | Object::String(_) => return Err(objects.malformed().in_object(id.number)),
        });
    }
    let rebuilt = objects.rebuilt();
    if !objects.past()
        && let Some(entries) = overlay.kept_node(rebuilt, id, key)
    {
        return Ok(Ok(entries));
    }
    Ok(match objects.resolve(id)? {
        Value::Dictionary(at) => {
            let entries = (
                objects.owned_entry(id, at, key)?,
                objects.owned_entry(id, at, b"Parent")?,
            );
            // Large values are read again rather than held twice; a small node is read again in
            // place for less than keeping it costs.
            if objects
                .last_length(at)
                .is_some_and(|length| length >= LARGE_NODE)
                && entries.0.as_ref().is_none_or(small)
                && entries.1.as_ref().is_none_or(small)
                && !objects.past()
            {
                overlay.keep_node(rebuilt, (id, key), entries.clone());
            }
            Ok(entries)
        }
        Value::Null => Err(Object::Null),
        Value::Reference(next) => Err(Object::Reference(next)),
        Value::Array(_)
        | Value::Boolean(_)
        | Value::Integer(_)
        | Value::Name(_)
        | Value::Real(_)
        | Value::String(_) => return Err(objects.malformed().in_object(id.number)),
    })
}

/// `written` and, when a reference, what it resolves to; none when that is null (ISO 32000-2:2020,
/// 7.3.9, 7.3.10).
///
/// # Errors
///
/// As [`Overlay::direct`]: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, for a chain of references longer than the depth limit or out of work, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn present(
    objects: Objects<'_>,
    overlay: &Overlay,
    written: Object,
) -> Result<Option<(Object, Option<Object>)>, PdfError> {
    Ok(match written {
        Object::Null => None,
        Object::Reference(_) => match overlay.direct(objects, written.clone())? {
            Object::Null => None,
            resolved @ (Object::Array(_)
            | Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_)) => Some((written, Some(resolved))),
        },
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Real(_)
        | Object::Stream(..)
        | Object::String(_) => Some((written, None)),
    })
}

/// The fixed-point product of `left` and `right`.
pub(crate) fn product(left: i128, right: i128) -> Option<i128> {
    left.checked_mul(right)?.checked_div(SCALE)
}

/// The rectangle `value`, normalized to `[left, bottom, right, top]`; `None` when null or, once
/// `bad` succeeds, malformed (ISO 32000-2:2020, 7.9.5).
///
/// # Errors
///
/// `bad`'s; [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn rectangle(
    objects: Objects<'_>,
    overlay: &Overlay,
    value: Object,
    bad: impl Fn() -> Result<(), PdfError>,
) -> Result<Option<[i128; 4]>, PdfError> {
    let items = match overlay.direct(objects, value)? {
        Object::Null => return Ok(None),
        Object::Array(items) if items.len() == 4 => items,
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => return bad().map(|()| None),
    };
    let mut numbers = [0_i128; 4];
    for (slot, item) in numbers.iter_mut().zip(items) {
        let Some(found) = units(&overlay.direct(objects, item)?) else {
            return bad().map(|()| None);
        };
        *slot = found;
    }
    let [x0, y0, x1, y1] = numbers;
    Ok(Some([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]))
}

/// The `Rotate` of the page `dictionary`, inherited, as 0, 90, 180 or 270, and whether it is
/// wrong (ISO 32000-2:2020, 7.7.3.3).
///
/// One not a multiple of 90 counts as 0, a real multiple of 90 as that integer, as viewers show it.
///
/// # Errors
///
/// As [`inherited`]: [`ErrorCode::Malformed`] for a `Parent` neither null nor a dictionary, a damaged object or, under strict, a node its own ancestor, [`ErrorCode::LimitExceeded`] past a limit or out of work, under strict also for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn rotation(
    objects: Objects<'_>,
    overlay: &Overlay,
    dictionary: &Object,
) -> Result<(i64, bool), PdfError> {
    let right = 90_i128.saturating_mul(SCALE);
    Ok(match inherited(objects, overlay, dictionary, b"Rotate")? {
        Object::Integer(degrees) if degrees.checked_rem(90) == Some(0) => {
            (degrees.checked_rem_euclid(360).unwrap_or_default(), false)
        }
        Object::Null => (0, false),
        real @ Object::Real(_) => {
            let quarters = units(&real)
                .filter(|found| found.checked_rem(right) == Some(0))
                .and_then(|found| found.checked_div(right));
            let turned = quarters
                .and_then(|found| found.checked_rem_euclid(4))
                .and_then(|found| i64::try_from(found).ok())
                .and_then(|found| found.checked_mul(90));
            (turned.unwrap_or_default(), true)
        }
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => (0, true),
    })
}

/// Whether `value` is a scalar, a short string, or an array or dictionary of a few scalars.
fn small(value: &Object) -> bool {
    /// The most items or bytes of a small value.
    const ITEMS: usize = 8;
    let scalar = |item: &Object| {
        matches!(
            *item,
            Object::Boolean(_)
                | Object::Integer(_)
                | Object::Name(_)
                | Object::Null
                | Object::Real(_)
                | Object::Reference(_)
        )
    };
    match *value {
        Object::Array(ref items) => items.len() <= ITEMS && items.iter().all(scalar),
        Object::Dictionary(ref entries) => {
            entries.len() <= ITEMS && entries.iter().all(|entry| scalar(&entry.1))
        }
        Object::String(ref bytes) => bytes.len() <= ITEMS.saturating_mul(32),
        Object::Stream(..) => false,
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_) => true,
    }
}

/// The content streams `contents` names, in order (ISO 32000-2:2020, 7.7.3.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for other than null, an array or a stream or a damaged object, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn streams(
    objects: Objects<'_>,
    overlay: &Overlay,
    contents: Option<Object>,
) -> Result<Vec<Object>, PdfError> {
    let Some(value) = contents else {
        return Ok(Vec::new());
    };
    match overlay.direct(objects, value.clone())? {
        Object::Null => Ok(Vec::new()),
        Object::Array(items) => Ok(items),
        Object::Stream(..) => Ok(vec![value]),
        Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Real(_)
        | Object::Reference(_)
        | Object::String(_) => Err(objects.malformed()),
    }
}

/// The sine and cosine of `degrees`, given in fixed point, with [`BITS`] fraction bits.
pub(super) fn turned(degrees: i128) -> Option<[i128; 2]> {
    let turn = SCALE.saturating_mul(360);
    let within = (degrees.checked_rem_euclid(turn)? << BITS).checked_div(SCALE)?;
    Some([sine(within), sine(within.saturating_add(90 << BITS))])
}

/// The number `value` in fixed point.
pub(crate) fn units(value: &Object) -> Option<i128> {
    match *value {
        Object::Integer(integer) => i128::from(integer).checked_mul(SCALE),
        Object::Real(real) => fixed(real),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Name(_)
        | Object::Null
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => None,
    }
}
