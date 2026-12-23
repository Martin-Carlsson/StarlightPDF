//! Scaling a page with its content and annotations (ISO 32000-2:2020, 8.3.2.3, 12.5.2, 14.11.2).
//!
//! Numbers are fixed point, [`SCALE`](super::display::SCALE) units per point.

use alloc::collections::{BTreeMap, BTreeSet};

use super::display::{decimal, fixed, inherited, product, streams, units};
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

/// An object's number and generation.
type Key = (u32, u16);

/// What an object reached through references was, as first read.
enum Met {
    /// An array of paths, each of numbers, scaled, and the arrays of numbers it refers to.
    Ink(Object, Vec<Key>),
    /// A reference, to the object at the end of its chain.
    Link(Key),
    /// A number, in fixed point.
    Number(i128),
    /// Anything else, an annotation too.
    Other,
    /// An array of numbers, scaled.
    Points(Object),
}

/// The objects the annotations reach through references, each read once, and the arrays of them to
/// write scaled (ISO 32000-2:2020, 7.3.10).
struct Reached<'view> {
    /// What each object reached was.
    met: BTreeMap<Key, Met>,
    /// The objects read.
    objects: Objects<'view>,
    /// Their changes.
    overlay: &'view Overlay,
    /// The scale, in fixed point.
    scale: i128,
    /// The arrays an annotation keeps, to write scaled.
    written: BTreeSet<Key>,
}

impl Reached<'_> {
    /// `annotation` with its points scaled; entries not numbers as they are (ISO 32000-2:2020,
    /// 12.5.2, 12.5.6).
    ///
    /// # Errors
    ///
    /// As [`Self::points`].
    fn annotation(&mut self, mut annotation: Object) -> Result<Object, PdfError> {
        for key in POINTS {
            let value = annotation.get(key).unwrap_or(Object::Null);
            if let Some((scaled, keys)) = self.points(&value)? {
                annotation.set(key, Some(scaled));
                self.written.extend(keys);
            }
        }
        let value = annotation.get(b"InkList").unwrap_or(Object::Null);
        if let Some((scaled, keys)) = self.ink(&value)? {
            annotation.set(b"InkList", Some(scaled));
            self.written.extend(keys);
        }
        Ok(annotation)
    }

    /// Scales the annotations `items` lists on page `page`, a direct one in place, each once; the
    /// indirect ones and the arrays they keep scaled, by id.
    ///
    /// # Errors
    ///
    /// As [`Self::points`].
    fn annotations(
        mut self,
        items: &mut [Object],
        page: u32,
    ) -> Result<Vec<(ObjectId, Object)>, PdfError> {
        let numbered = |error: PdfError| error.in_object(page);
        let mut changed = Vec::new();
        for item in items {
            let (found, read) = match self.follow(item).map_err(numbered)? {
                None => (item.clone(), None),
                Some((_, None)) => continue,
                Some((key, Some(found))) => {
                    let _new = self.met.insert(key, Met::Other);
                    (found, Some(id_of(key)))
                }
            };
            if !matches!(found, Object::Dictionary(_)) {
                continue;
            }
            match read {
                Some(id) => {
                    let scaled = self
                        .annotation(found)
                        .map_err(|error| error.in_object(id.number))?;
                    changed.push((id, scaled));
                }
                None => *item = self.annotation(found).map_err(numbered)?,
            }
        }
        // The arrays of numbers that arrays of paths written refer to are written too.
        let inked: Vec<Key> = self
            .written
            .iter()
            .filter_map(|key| self.met.get(key))
            .filter_map(|met| match *met {
                Met::Ink(_, ref paths) => Some(paths.iter().copied()),
                Met::Link(_) | Met::Number(_) | Met::Other | Met::Points(_) => None,
            })
            .flatten()
            .collect();
        self.written.extend(inked);
        for key in self.written {
            if let Some(Met::Ink(array, _) | Met::Points(array)) = self.met.remove(&key) {
                changed.push((id_of(key), array));
            }
        }
        Ok(changed)
    }

    /// The object the references of `value` lead to, stopping at one met before, and the object
    /// when read now; none for a direct value. The references on the way lead there next time.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] for a cycle, a chain longer than the depth limit or past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    fn follow(&mut self, value: &Object) -> Result<Option<(Key, Option<Object>)>, PdfError> {
        let Object::Reference(mut at) = *value else {
            return Ok(None);
        };
        let mut links = Vec::new();
        for _ in 0..=self.objects.depth_limit() {
            let key = (at.number, at.generation);
            let read = match self.met.get(&key) {
                Some(&Met::Link(end)) => {
                    at = id_of(end);
                    continue;
                }
                Some(&(Met::Ink(..) | Met::Number(_) | Met::Other | Met::Points(_))) => None,
                None => {
                    let found = self.overlay.resolve(self.objects, at)?;
                    if let Object::Reference(next) = found {
                        links.push(key);
                        at = next;
                        continue;
                    }
                    Some(found)
                }
            };
            for link in links {
                let _new = self.met.insert(link, Met::Link(key));
            }
            return Ok(Some((key, read)));
        }
        Err(PdfError::unended(self.objects.operation()))
    }

    /// `value`, an array of paths, each of numbers, or references to one, scaled, as
    /// [`Self::points`].
    ///
    /// # Errors
    ///
    /// As [`Self::points`].
    fn ink(&mut self, value: &Object) -> Result<Option<(Object, Vec<Key>)>, PdfError> {
        Ok(match self.follow(value)? {
            None => {
                if let Object::Array(ref paths) = *value {
                    self.paths(paths)?
                } else {
                    None
                }
            }
            Some((key, None)) => matches!(self.met.get(&key), Some(&Met::Ink(..)))
                .then(|| (value.clone(), vec![key])),
            Some((key, Some(found))) => {
                let ink = if let Object::Array(ref paths) = found {
                    self.paths(paths)?
                        .map_or(Met::Other, |(scaled, keys)| Met::Ink(scaled, keys))
                } else {
                    met(&found)
                };
                let inked = matches!(ink, Met::Ink(..));
                let _new = self.met.insert(key, ink);
                inked.then(|| (value.clone(), vec![key]))
            }
        })
    }

    /// The number `value` or the references to it lead to, in fixed point.
    ///
    /// # Errors
    ///
    /// As [`Self::follow`].
    fn number(&mut self, value: &Object) -> Result<Option<i128>, PdfError> {
        Ok(match self.follow(value)? {
            None => units(value),
            Some((key, None)) => match self.met.get(&key) {
                Some(&Met::Number(found)) => Some(found),
                Some(&(Met::Ink(..) | Met::Link(_) | Met::Other | Met::Points(_))) | None => None,
            },
            Some((key, Some(found))) => {
                let number = units(&found);
                let _new = self.met.insert(key, number.map_or(Met::Other, Met::Number));
                number
            }
        })
    }

    /// `items` scaled, when each is a number.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::InvalidArgument`] for a number that overflows; as [`Self::follow`].
    fn numbers(&mut self, items: &[Object]) -> Result<Option<Object>, PdfError> {
        let mut found = Vec::with_capacity(items.len());
        for item in items {
            let Some(number) = self.number(item)? else {
                return Ok(None);
            };
            found.push(number);
        }
        times(&found, self.scale).map(Some)
    }

    /// `paths`, each an array of numbers or references to one, scaled, as [`Self::points`].
    ///
    /// # Errors
    ///
    /// As [`Self::points`].
    fn paths(&mut self, paths: &[Object]) -> Result<Option<(Object, Vec<Key>)>, PdfError> {
        let (mut scaled, mut keys) = (Vec::with_capacity(paths.len()), Vec::new());
        for path in paths {
            let Some((value, more)) = self.points(path)? else {
                return Ok(None);
            };
            scaled.push(value);
            keys.extend(more);
        }
        Ok(Some((Object::Array(scaled), keys)))
    }

    /// `value`, an array of numbers or references to one, scaled: what takes its place, the
    /// references themselves where they lead to one, and the arrays they lead to, to write; none for
    /// anything else.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::InvalidArgument`] for a number that overflows; as [`Self::follow`].
    fn points(&mut self, value: &Object) -> Result<Option<(Object, Vec<Key>)>, PdfError> {
        Ok(match self.follow(value)? {
            None => {
                if let Object::Array(ref items) = *value {
                    self.numbers(items)?.map(|scaled| (scaled, Vec::new()))
                } else {
                    None
                }
            }
            Some((key, None)) => matches!(self.met.get(&key), Some(&Met::Points(_)))
                .then(|| (value.clone(), vec![key])),
            Some((key, Some(found))) => {
                let points = if let Object::Array(ref items) = found {
                    self.numbers(items)?.map_or(Met::Other, Met::Points)
                } else {
                    met(&found)
                };
                let kept = matches!(points, Met::Points(_));
                let _new = self.met.insert(key, points);
                kept.then(|| (value.clone(), vec![key]))
            }
        })
    }
}

/// Scales `page`, its boundaries, content and annotations, by `by` about the origin of
/// default user space; `Rotate` and `UserUnit` stay (ISO 32000-2:2020, 7.7.3.3, 12.5.2, 14.11.2).
///
/// The page's own `MediaBox` is written, its `CropBox` where it has or inherits one, the others
/// where its own; the content is wrapped in `q` and `cm` … `Q`; each annotation in `Annots` is
/// scaled once, its appearance fitted to its `Rect`, and each array of numbers it reaches through
/// references once, in place. A failure changes nothing.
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
    let reached = Reached {
        met: BTreeMap::new(),
        objects,
        overlay,
        scale,
        written: BTreeSet::new(),
    };
    let changed = reached.annotations(annots.as_deref_mut().unwrap_or_default(), page.id.number)?;
    let wrap = if existing.is_empty() {
        None
    } else {
        let factor = decimal(scale);
        Some(format!("q {factor} 0 0 {factor} 0 0 cm\n").into_bytes())
    };
    // Two content streams, the annotations and arrays changed, their array and the page, paid first,
    // so that a failure changes nothing.
    overlay.room(changed.len().saturating_add(4), SCALE_BY)?;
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
    for (id, object) in changed {
        overlay.set(id, object, SCALE_BY)?;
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

/// The id of the object `key`.
const fn id_of(key: Key) -> ObjectId {
    ObjectId {
        generation: key.1,
        number: key.0,
    }
}

/// The error of a scale or result that cannot be written.
fn invalid() -> PdfError {
    PdfError::new(ErrorCode::InvalidArgument, SCALE_BY)
}

/// What a number or anything but an array, `found`, is.
fn met(found: &Object) -> Met {
    units(found).map_or(Met::Other, Met::Number)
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
