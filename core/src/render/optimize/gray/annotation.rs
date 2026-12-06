//! Colours viewers take from annotation and interactive form dictionaries, grey (ISO 32000-2:2020,
//! 10.4.2.2, 12.5.2, 12.5.6.19, 12.7.4.3).

use core::str;

use crate::overlay::{Dictionary, Object};
use crate::render::fixed::Fixed;
use crate::render::optimize::gray::{decimal, grey, real};
use crate::syntax::{is_regular, is_white_space};

/// Whether `entries` are an annotation's: with its required `Rect` and `Subtype` (12.5.2).
fn annotated(entries: &Dictionary) -> bool {
    [b"Rect".as_slice(), b"Subtype"]
        .iter()
        .all(|key| entries.iter().any(|pair| pair.0 == *key))
}

/// The default appearance string `value` with each `rg`, `RG`, `k` and `K` of numbers made `g`
/// or `G` of their grey; none where none (12.7.4.3).
fn appearance(value: &Object) -> Option<Object> {
    let Object::String(ref text) = *value else {
        return None;
    };
    let mut made = Vec::new();
    // Where the bytes not yet copied begin, and the last numbers read, each with where it begins.
    let (mut copied, mut numbers) = (0, Vec::new());
    let mut at = 0;
    while let Some(&byte) = text.get(at) {
        let start = at;
        at = ended(text, at);
        if is_white_space(byte) || byte == b'%' {
            continue;
        }
        let token = text.get(start..at).unwrap_or_default();
        let (count, operator) = match token {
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
        match number(token) {
            Some(found) => numbers.push((start, found)),
            None => numbers.clear(),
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

/// Where the token at `start` of `text` ends: a string or comment whole, white-space or another
/// delimiter alone; at the end for one not closed (7.2.3, 7.3.4).
fn ended(text: &[u8], start: usize) -> usize {
    let rest = text.get(start..).unwrap_or_default();
    let run = |from: usize| {
        let tail = rest.get(from..).unwrap_or_default();
        let regular = tail.iter().position(|byte| !is_regular(*byte));
        from.saturating_add(regular.unwrap_or(tail.len()))
    };
    let length = match *rest {
        [b'(', ..] => {
            let (mut depth, mut escaped) = (0_usize, false);
            let closed = rest.iter().position(|&byte| {
                match byte {
                    _ if escaped => escaped = false,
                    b'\\' => escaped = true,
                    b'(' => depth = depth.saturating_add(1),
                    b')' => {
                        depth = depth.saturating_sub(1);
                        return depth == 0;
                    }
                    _ => {}
                }
                false
            });
            closed.map_or(rest.len(), |found| found.saturating_add(1))
        }
        [b'%', ..] => rest
            .iter()
            .position(|byte| matches!(*byte, b'\r' | b'\n'))
            .unwrap_or(rest.len()),
        [b'<', b'<', ..] | [b'>', b'>', ..] => 2,
        [b'<', ..] => rest
            .iter()
            .position(|byte| *byte == b'>')
            .map_or(rest.len(), |found| found.saturating_add(1)),
        [b'/', ..] => run(1),
        [byte, ..] if is_regular(byte) => run(0),
        _ => 1,
    };
    start.saturating_add(length.max(1))
}

/// `object` with the colours viewers take from it grey: of a dictionary, an annotation's `C` and
/// `IC`, an outline item's `C`, the `BG` and `BC` of appearance characteristics, those `DA` sets,
/// and so in `MK`, `AcroForm` and annotations given directly in `Annots`; of an array, each
/// annotation given directly; none where none changes (12.3.3, 12.5.2, 12.5.6.19, 12.7.3,
/// 12.7.4.3).
pub(super) fn greyed(object: &Object) -> Option<Object> {
    if let Object::Array(ref items) = *object {
        return listed(items);
    }
    let Object::Dictionary(ref entries) = *object else {
        return None;
    };
    let has = |key: &[u8]| entries.iter().any(|pair| pair.0 == key);
    let outline = has(b"Title") && has(b"Parent");
    // A soft mask's backdrop is greyed as drawn (11.6.5.2).
    let (annotation, masked) = (annotated(entries), has(b"S"));
    let mut changed = false;
    let made = entries
        .iter()
        .map(|pair| {
            let found = match pair.0.as_slice() {
                b"C" | b"IC" if annotation => array(&pair.1, 1),
                // In DeviceRGB (12.3.3).
                b"C" if outline => array(&pair.1, 3),
                b"BC" | b"BG" if !masked => array(&pair.1, 1),
                b"DA" => appearance(&pair.1),
                b"AcroForm" | b"Annots" | b"MK" => greyed(&pair.1),
                _ => None,
            };
            changed |= found.is_some();
            found.map_or_else(|| pair.clone(), |turned| (pair.0.clone(), turned))
        })
        .collect();
    changed.then_some(Object::Dictionary(made))
}

/// `items` with each annotation given directly grey as [`greyed`] makes it; none where none
/// changes (12.5.2).
fn listed(items: &[Object]) -> Option<Object> {
    let mut changed = false;
    let made = items
        .iter()
        .map(|item| {
            let annotation = matches!(*item, Object::Dictionary(ref entries) if annotated(entries));
            let found = annotation.then(|| greyed(item)).flatten();
            changed |= found.is_some();
            found.unwrap_or_else(|| item.clone())
        })
        .collect();
    changed.then_some(Object::Array(made))
}

/// The number `token` is; none for another token (7.3.3).
fn number(token: &[u8]) -> Option<Fixed> {
    let digits = token
        .strip_prefix(b"+")
        .or_else(|| token.strip_prefix(b"-"))
        .unwrap_or(token);
    let point = |byte: &u8| *byte == b'.';
    let plain = digits
        .iter()
        .all(|byte| byte.is_ascii_digit() || point(byte));
    let once = digits.iter().position(point) == digits.iter().rposition(point);
    if !plain || !once || !digits.iter().any(u8::is_ascii_digit) {
        return None;
    }
    let read: f64 = str::from_utf8(token).ok()?.parse().ok()?;
    Some(Fixed::from_f64(read))
}
