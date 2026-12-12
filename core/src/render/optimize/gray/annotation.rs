//! Colours viewers take from annotation, outline item and interactive form dictionaries, grey
//! (ISO 32000-2:2020, 10.4.2.2, 12.3.3, 12.5.2, 12.5.6.19, 12.7.4.3).

use alloc::borrow::Cow;

use crate::objects::ObjectId;
use crate::overlay::{Dictionary, Object};
use crate::render::fixed::Fixed;
use crate::render::optimize::gray::{decimal, grey, real};
use crate::stream::Feeder;
use crate::syntax::{Keyword, Reader, Token};

/// Whether `entries` are an annotation's: with its required `Rect` and `Subtype` (12.5.2).
fn annotated(entries: &Dictionary) -> bool {
    [b"Rect".as_slice(), b"Subtype"]
        .iter()
        .all(|key| entries.iter().any(|pair| pair.0 == *key))
}

/// The default appearance string `value` with each `rg`, `RG`, `k` and `K` of numbers made `g`
/// or `G` of their grey; none where none (7.2, 12.7.4.3).
fn appearance(value: &Object) -> Option<Object> {
    let Object::String(ref text) = *value else {
        return None;
    };
    let mut reader = Reader::new(Feeder::new(Box::new(text.as_slice())), 0, "save");
    reader.set_content();
    let mut made = Vec::new();
    // Where the bytes not yet copied begin, and the last numbers read, each with where it begins.
    let (mut copied, mut numbers) = (0, Vec::new());
    while reader.skip_space().is_ok() {
        let start = usize::try_from(reader.position()).unwrap_or(usize::MAX);
        let Ok(Some(token)) = reader.next_token() else {
            break;
        };
        let at = usize::try_from(reader.position()).unwrap_or(usize::MAX);
        let word = if token == Token::Keyword(Keyword::Other) {
            reader.word()
        } else {
            b""
        };
        let (count, operator) = match word {
            b"rg" => (3, "g"),
            b"RG" => (3, "G"),
            b"k" => (4, "g"),
            b"K" => (4, "G"),
            _ => (0, ""),
        };
        if let Some(first) = numbers.len().checked_sub(count).filter(|_| count > 0)
            && let Some(operands) = numbers.get(first..)
            && let Some(&(begin, _)) = operands.first()
        {
            let values: Vec<Fixed> = operands.iter().map(|pair| pair.1).collect();
            if let Some(colour) = device(&values) {
                made.extend_from_slice(text.get(copied..begin).unwrap_or_default());
                made.extend_from_slice(format!("{} {operator}", decimal(grey(colour))).as_bytes());
                copied = at;
            }
        }
        if let Token::Integer(found) = token {
            numbers.push((start, Fixed::from_i64(found)));
        } else if let Token::Real(found) = token {
            numbers.push((start, Fixed::from_f64(found)));
        } else {
            numbers.clear();
        }
        if numbers.len() > 4 {
            numbers.rotate_left(1);
            numbers.truncate(4);
        }
    }
    if made.is_empty() {
        return None;
    }
    made.extend_from_slice(text.get(copied..).unwrap_or_default());
    Some(Object::String(made))
}

/// The colour array `value` of 3 or 4 numbers as its grey `copies` times; none for another
/// (12.3.3, 12.5.2).
fn array(value: &Object, copies: usize) -> Option<Object> {
    let Object::Array(ref items) = *value else {
        return None;
    };
    let values = items
        .iter()
        .map(Fixed::from_object)
        .collect::<Option<Vec<_>>>()?;
    device(&values).map(|colour| Object::Array(vec![real(grey(colour)); copies]))
}

/// `items` with each that `turn` changes changed, copied from the first change; none where none
/// changes.
fn changed<T>(items: &[T], mut turn: impl FnMut(&T) -> Option<T>) -> Option<Vec<T>>
where
    T: Clone,
{
    let (first, found) = items
        .iter()
        .enumerate()
        .find_map(|(index, item)| Some((index, turn(item)?)))?;
    let mut made = items.get(..first)?.to_vec();
    made.push(found);
    for item in items.get(first.saturating_add(1)..)? {
        made.push(turn(item).unwrap_or_else(|| item.clone()));
    }
    Some(made)
}

/// The colour `values`, in `DeviceRGB` or `DeviceCMYK` by their count, in RGB as the renderer
/// shows it; none for another count (8.6.4).
fn device(values: &[Fixed]) -> Option<[u16; 3]> {
    let one = Fixed::from_i64(1);
    let unit = |value: Fixed| value.clamp(Fixed::default(), one);
    match *values {
        [red, green, blue] => Some([red, green, blue].map(Fixed::unit)),
        [cyan, magenta, yellow, black] => {
            Some([cyan, magenta, yellow].map(|ink| one.minus(unit(ink).plus(unit(black))).unit()))
        }
        _ => None,
    }
}

/// `value`, read with `read` where a reference; none where it cannot be read (7.3.10).
fn direct<'value>(
    value: &'value Object,
    read: &dyn Fn(ObjectId) -> Option<Object>,
) -> Option<Cow<'value, Object>> {
    if let Object::Reference(id) = *value {
        return read(id).map(Cow::Owned);
    }
    Some(Cow::Borrowed(value))
}

/// `object` with the colours viewers take from it grey.
///
/// Of a dictionary, an annotation's `C` and `IC`, an outline item's `C`, the `BG` and `BC` of
/// appearance characteristics, those `DA` sets, each given by reference read with `read` and
/// written in place, and so in `MK`, `AcroForm` and annotations given directly in `Annots`; of an
/// array, each annotation given directly; none where none changes (7.3.10, 12.3.3, 12.5.2,
/// 12.5.6.19, 12.7.3, 12.7.4.3).
pub(super) fn greyed(object: &Object, read: &dyn Fn(ObjectId) -> Option<Object>) -> Option<Object> {
    if let Object::Array(ref items) = *object {
        let annotation = |item: &Object| {
            matches!(*item, Object::Dictionary(ref entries) if annotated(entries))
                .then(|| greyed(item, read))
                .flatten()
        };
        return changed(items, annotation).map(Object::Array);
    }
    let Object::Dictionary(ref entries) = *object else {
        return None;
    };
    let has = |key: &[u8]| entries.iter().any(|pair| pair.0 == key);
    let outline = has(b"Title") && has(b"Parent");
    // A soft mask's backdrop is greyed as drawn (11.6.5.2).
    let (annotation, masked) = (annotated(entries), has(b"S"));
    changed(entries, |pair| {
        // Read only for a key it greys.
        let value = || direct(&pair.1, read);
        match pair.0.as_slice() {
            b"C" | b"IC" if annotation => array(value()?.as_ref(), 1),
            // In DeviceRGB (12.3.3).
            b"C" if outline => array(value()?.as_ref(), 3),
            b"BC" | b"BG" if !masked => array(value()?.as_ref(), 1),
            b"DA" => appearance(value()?.as_ref()),
            b"AcroForm" | b"Annots" | b"MK" => greyed(&pair.1, read),
            _ => None,
        }
        .map(|turned| (pair.0.clone(), turned))
    })
    .map(Object::Dictionary)
}
