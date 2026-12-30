//! Shadings turned grey (ISO 32000-2:2020, 7.10.2, 7.10.4, 8.7.4.5).
//!
//! Their colours read through their function and space where the renderer reads them, and fitted,
//! or for a function of two inputs by a grid.

use alloc::rc::Rc;
use alloc::sync::Arc;

use crate::PdfError;
use crate::crypto::sha2::sha256;
use crate::document::Optimization;
use crate::overlay::{Data, Dictionary, Object};
use crate::predictor::MAX_COLUMNS;
use crate::render::colour::{self, CalRgb, Intent, Space, Spaces};
use crate::render::data::{self, Resolved, Scope};
use crate::render::fixed::{Fixed, quotient, saturated};
use crate::render::function::calculator::{STACK, token};
use crate::render::function::{self, Function, VALUES};
use crate::render::job::Job;
use crate::render::optimize::gray::budget::{Again, Checking};
pub(super) use crate::render::optimize::gray::budget::{
    Checks, Share, Sizes, checked, draw, give, granted, pooled,
};
pub(super) use crate::render::optimize::gray::fitting::{
    Fit, exponential, fewest, fitted, holds, lined, number, powered, quantized, smallest,
};
pub(super) use crate::render::optimize::gray::grids::{GRID, grid, gridded};
pub(super) use crate::render::optimize::gray::stored::Written;
use crate::render::optimize::gray::{
    Behind, GRAY, Resources, background, defaulted, grey, rank, readable, standing,
};
use crate::render::optimize::kept;
use crate::render::optimize::resample::deflated;
use crate::render::shading::{RAMP_LAST, fits, mesh_decode, ramp_input, widths};
use crate::writer::{OBJECT, Rewrite, digits, highest_first, since, size};

/// The places after the point most numbers are written to: millionths.
pub(super) const MILLIONTHS: u32 = 6;

/// The most places after the point a number is written to: past them, 32 fraction bits tell no
/// more.
pub(super) const PLACES: u32 = 10;

/// The most bytes of a calculator function whose ramp is read beside its grey program: 256 at each
/// of the ramp's 4,096 points is about a render's base work; past them, the program is taken.
pub(super) const PROGRAMMED: usize = 256;

/// The ramp points apart a costly program in `DeviceCMYK`, which may fail, is checked at first.
const SPARSE: usize = 64;

/// How far, in 16-bit units, a grey may miss the source's: a quarter of an 8-bit step.
pub(super) const TOLERANCE: i64 = 64;

/// How a space's colours turn grey where a program tells it: `DeviceRGB` or `DeviceCMYK` that no
/// default space stands for, or `CalRGB` (8.6.4.3, 8.6.4.4, 8.6.5.3).
#[derive(Clone, PartialEq, Eq)]
pub(super) enum Greying {
    /// `CalRGB`, as [`colour::calibration`] reads it.
    Calibrated(CalRgb),
    /// `DeviceCMYK`.
    Cmyk,
    /// `DeviceRGB`.
    Rgb,
}

/// How what turning grey makes is written: streams deflated, which PDF 1.2 allows, and objects
/// packed in object streams, which PDF 1.5 allows (7.4.4, 7.5.7).
#[derive(Clone, Copy, Default)]
pub(super) struct Packing {
    /// Streams deflated where smaller.
    flate: bool,
    /// Objects but streams packed, deflated, in object streams.
    objects: bool,
}

impl Packing {
    /// How `run` writes.
    pub(super) fn of(run: &Rewrite<'_>) -> Self {
        let objects = run.optimizations.contains(&Optimization::ObjectStreams);
        Self {
            flate: since(run.version, 2),
            objects: objects && since(run.version, 5),
        }
    }
}

/// A grey program, the bytes of its source, and whether [`total`] finds that the source never fails.
pub(super) type Program = (Object, usize, bool);

/// The digest of what the grey function of the shading `entries` of `kind` drawn with `intent`
/// depends on beside its resources.
///
/// That function written as `packing` tells, alike where `shared`, only judged where `judged`: its
/// space, function, `Domain` and `Decode` (8.7.4.5).
fn alike(
    entries: &Dictionary,
    (kind, intent): (i64, Intent),
    (packing, shared, judged): (Packing, bool, bool),
) -> [u8; 32] {
    let (flate, objects) = (packing.flate, packing.objects);
    let mut text = format!(
        "{kind} {} {flate} {objects} {shared} {judged}",
        rank(intent)
    );
    for key in [b"ColorSpace".as_slice(), b"Decode", b"Domain", b"Function"] {
        text.push(' ');
        let found = entries.iter().find(|pair| pair.0 == key);
        found
            .map_or(Object::Null, |pair| pair.1.clone())
            .syntax(&mut text);
    }
    sha256(text.as_bytes())
}

/// The words of the calculator program `source` inside its outermost braces, as the renderer reads
/// them: no comments; none where it begins otherwise (7.10.5).
fn braced(source: &[u8]) -> Option<Vec<&[u8]>> {
    let (first, mut rest) = token(source)?;
    if first != b"{" {
        return None;
    }
    let mut words = Vec::new();
    while let Some((word, after)) = token(rest) {
        words.push(word);
        rest = after;
    }
    // The last closes the first.
    let _closing: Option<&[u8]> = words.pop();
    Some(words)
}

/// The calculator program of `words`, then `rest` (7.10.5).
fn enclosed(words: &[&[u8]], rest: &str) -> Vec<u8> {
    let mut program = b"{".to_vec();
    program.extend_from_slice(&words.join(&b' '));
    program.push(b' ');
    program.extend_from_slice(rest.as_bytes());
    program.push(b'}');
    program
}

/// The exponent of the exponential function `owner`; none for another (7.10.3).
///
/// # Errors
///
/// As [`data::entry`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported),
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io),
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn exponent(job: &Job<'_>, owner: &Object) -> Result<Option<Object>, PdfError> {
    if !matches!(*owner, Object::Dictionary(_)) || !typed(job, owner, 2)? {
        return Ok(None);
    }
    let found = data::entry(job, owner, b"N")?;
    Ok((!matches!(*found.value(), Object::Null)).then(|| found.value().clone()))
}

/// The stream `entries` and `bytes` as written.
///
/// Deflated where smaller and `flate`, which PDF 1.2 allows, the samples of 8 or 16 bits of a
/// sampled function in one row after the PNG Sub predictor where smaller still (7.4.4).
pub(super) fn flated(flate: bool, mut entries: Dictionary, bytes: &Arc<[u8]>) -> Object {
    let Some(found) = flate.then(|| deflated(bytes)).flatten() else {
        return Object::Stream(entries, Box::new(Data::Bytes(Arc::clone(bytes))));
    };
    entries.push((b"Filter".to_vec(), Object::Name(b"FlateDecode".to_vec())));
    let sampled = |bits: i64| {
        entries.iter().any(|pair| {
            pair.0 == b"BitsPerSample" && matches!(pair.1, Object::Integer(given) if given == bits)
        })
    };
    // The bytes of a sample, of 8 or 16 bits.
    let apart: usize = if sampled(16) {
        2
    } else {
        usize::from(sampled(8))
    };
    let columns = bytes.len().checked_div(apart).map(size);
    if let Some(wide) = columns.filter(|&count| count <= MAX_COLUMNS) {
        // The row's tag, then each byte less the one a sample before.
        let mut row = vec![1_u8];
        row.extend(bytes.iter().enumerate().map(|(at, &byte)| {
            let before = at.checked_sub(apart).and_then(|back| bytes.get(back));
            byte.wrapping_sub(before.copied().unwrap_or(0))
        }));
        let mut listed = vec![(b"Predictor".to_vec(), Object::Integer(11))];
        if apart == 2 {
            listed.push((b"BitsPerComponent".to_vec(), Object::Integer(16)));
        }
        let count = i64::try_from(wide).unwrap_or(i64::MAX);
        listed.push((b"Columns".to_vec(), Object::Integer(count)));
        let parameters = Object::Dictionary(listed);
        let mut text = String::new();
        parameters.syntax(&mut text);
        // `/DecodeParms ` and the dictionary.
        let beside = size(text.len()).saturating_add(13);
        if let Some(coded) = deflated(&row)
            && size(coded.len()).saturating_add(beside) < size(found.len())
        {
            entries.push((b"DecodeParms".to_vec(), parameters));
            return Object::Stream(entries, Box::new(Data::Bytes(Arc::from(coded))));
        }
    }
    Object::Stream(entries, Box::new(Data::Bytes(Arc::from(found))))
}

/// The grey of the exponential function `source`, where `greying` greys colours as a sum of their
/// values.
///
/// One of its `Domain` and `N` from the grey of its `C0` to that of its `C1`, unclipped, for
/// `DeviceGray` to clip, exact where no value clips or all clip alike, as in a neutral colour;
/// none for another function or space (7.10.3, 8.6.4.3, 8.6.4.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or a `Domain`, `C0`
/// or `C1` not numbers, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit
/// or the work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported),
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io),
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn greyed(job: &Job<'_>, source: &Object, greying: &Greying) -> Result<Option<Object>, PdfError> {
    let Some(power) = exponent(job, source)? else {
        return Ok(None);
    };
    let Some(over) = data::numbers::<2>(job, source, b"Domain")? else {
        return Ok(None);
    };
    let mut ends = Vec::new();
    for key in [b"C0".as_slice(), b"C1"] {
        let Some(found) = summed(greying, &function::numbers(job, source, key)?) else {
            return Ok(None);
        };
        ends.push(number(found, MILLIONTHS));
    }
    let Ok(pair) = <[Object; 2]>::try_from(ends) else {
        return Ok(None);
    };
    Ok(Some(powered(over, pair, power)))
}

/// How the colours of `family` turn grey where a program tells it, as [`Greying`] tells; none for
/// another space or one a default space of `scope` stands for (8.6.5.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or a `CalRGB` without
/// its dictionary, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or
/// the work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported),
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io),
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(super) fn greying(
    job: &Job<'_>,
    family: &Resolved,
    scope: &Scope,
) -> Result<Option<Greying>, PdfError> {
    // Named, or first in an array, as the renderer reads it.
    let items = data::items(family.value()).unwrap_or_default();
    let first = items
        .first()
        .map(|item| data::resolve(job, item))
        .transpose()?;
    let named = first
        .as_ref()
        .map_or_else(|| family.value(), Resolved::value);
    let (made, default): (Greying, &[u8]) = match data::name(named) {
        Some(b"DeviceRGB") => (Greying::Rgb, b"DefaultRGB"),
        Some(b"DeviceCMYK") => (Greying::Cmyk, b"DefaultCMYK"),
        Some(b"CalRGB") => {
            let second = items.get(1).ok_or_else(|| job.objects.malformed())?;
            let owner = data::resolve(job, second)?;
            let found = colour::calibration(job, owner.value())?;
            return Ok(Some(Greying::Calibrated(found)));
        }
        Some(_) | None => return Ok(None),
    };
    Ok((!defaulted(job, scope, &[default])?).then_some(made))
}

/// `stack`, of whether each value is a boolean, after the calculator words `words`, as [`total`]
/// tells; none where they may fail or it does not tell.
fn kinds(words: &[&[u8]], stack: &mut Vec<bool>) -> Option<()> {
    let mut rest = words;
    while let Some((&word, after)) = rest.split_first() {
        rest = after;
        let room = stack.len() < STACK;
        match word {
            b"{" => {
                // An arm holding a block ends at that block's close, so is not told.
                let close = |within: &[&[u8]]| within.iter().position(|&found| found == b"}");
                let (yes, then) = rest.split_at_checked(close(rest)?)?;
                let opened = then.strip_prefix(&[b"}".as_slice(), b"{"])?;
                let (no, last) = opened.split_at_checked(close(opened)?)?;
                rest = last.strip_prefix(&[b"}".as_slice(), b"ifelse"])?;
                stack.pop()?.then_some(())?;
                let mut other = stack.clone();
                kinds(yes, stack)?;
                kinds(no, &mut other)?;
                (*stack == other).then_some(())?;
            }
            b"dup" if room => stack.push(*stack.last()?),
            b"exch" => {
                let top = stack.pop()?;
                let below = stack.pop()?;
                stack.extend([top, below]);
            }
            b"pop" => {
                let _top: bool = stack.pop()?;
            }
            b"add" | b"sub" | b"mul" | b"ge" | b"gt" | b"le" | b"lt" | b"and" | b"or" => {
                // Of two numbers, or for `and` and `or` two booleans; a number of arithmetic.
                let logic = matches!(word, b"and" | b"or");
                ([stack.pop()?, stack.pop()?] == [logic; 2]).then_some(())?;
                stack.push(!matches!(word, b"add" | b"sub" | b"mul"));
            }
            b"cos" | b"sin" => {
                stack
                    .last()
                    .is_some_and(|&boolean| !boolean)
                    .then_some(())?;
            }
            _ if room && rest.first() == Some(&b"index".as_slice()) => {
                let back: usize = str::from_utf8(word).ok()?.parse().ok()?;
                let at = stack.len().checked_sub(1)?.checked_sub(back)?;
                stack.push(*stack.get(at)?);
                rest = rest.get(1..)?;
            }
            _ if room
                && word
                    .iter()
                    .all(|byte| byte.is_ascii_digit() || b"+-.".contains(byte)) =>
            {
                stack.push(false);
            }
            _ => return None,
        }
    }
    Some(())
}

/// The items of the array `key` of `owner`, each resolved; none where it is no array of
/// numbers (7.3.10).
///
/// # Errors
///
/// As [`data::entry`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported),
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io),
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn numbered(job: &Job<'_>, owner: &Object, key: &[u8]) -> Result<Option<Vec<Object>>, PdfError> {
    let found = data::entry(job, owner, key)?;
    let Some(items) = data::items(found.value()) else {
        return Ok(None);
    };
    let mut numbers = Vec::new();
    for item in items {
        let read = data::resolve(job, item)?;
        if !matches!(*read.value(), Object::Integer(_) | Object::Real(_)) {
            return Ok(None);
        }
        numbers.push(read.value().clone());
    }
    Ok(Some(numbers))
}

/// `one` and `other`, the lower first.
pub(super) fn ordered(one: Fixed, other: Fixed) -> [Fixed; 2] {
    [one.min(other), one.max(other)]
}

/// The greys of `function` in `space` with `intent` alike for each shading sharing it: `program`
/// but in `CalRGB`, those [`greyed`] and [`pieced`] make where `greying` allows, and [`grid`]'s.
///
/// # Errors
///
/// Those [`readable`] passes on reading them:
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io),
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn owned(
    job: &Job<'_>,
    (function, space, intent): (&Resolved, &Space, Intent),
    greying: Option<&Greying>,
    program: Option<Object>,
) -> Result<Vec<Object>, PdfError> {
    let mut made = Vec::new();
    if let Some(found) = greying {
        if !matches!(*found, Greying::Calibrated(_)) {
            made.extend(program);
        }
        made.extend(readable(greyed(job, function.value(), found))?.flatten());
        made.extend(readable(pieced(job, function, found))?.flatten());
    }
    made.extend(
        readable(grid(job, function, (space, intent)))?
            .flatten()
            .unwrap_or_default(),
    );
    Ok(made)
}

/// Whether the renderer paints the shading `owner` drawn with `resources`.
///
/// Of a type it draws, in a space that marks, with a function that fits it where it has one, as
/// types 1 to 3 must, a mesh its data laid out as it reads it (8.6.6.4, 8.7.4.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or space,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported),
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io),
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(super) fn paints(
    job: &Job<'_>,
    (spaces, resources, checks): (&mut Spaces, &Resources, &Checks),
    owner: &Object,
) -> Result<bool, PdfError> {
    let Object::Integer(kind @ 1..=7) = *data::entry(job, owner, b"ShadingType")?.value() else {
        return Ok(false);
    };
    let family = data::entry(job, owner, b"ColorSpace")?;
    let scope = resources.scope(job)?;
    let space = colour::resolve(job, spaces, &scope, &family)?;
    if !space.marks() {
        return Ok(false);
    }
    let Some(function) = kept(data::entry(job, owner, b"Function"))? else {
        return Ok(false);
    };
    let plain = matches!(*function.value(), Object::Null);
    if kind > 3 {
        let values = if plain { space.components() } else { 1 };
        let laid = widths(job, owner, kind)?.is_some_and(|found| found.holds(values));
        if !laid || !matches!(*owner, Object::Stream(..)) {
            return Ok(false);
        }
    }
    if plain {
        return Ok(kind > 3);
    }
    let inputs = if kind == 1 { 2 } else { 1 };
    Ok(kept(checks.read(job, &function))?.is_some_and(|read| fits(&read, inputs, &space)))
}

/// The grey of the stitching function `source` of exponential pieces or stitchings of them, which
/// `greying` greys.
///
/// Its `Domain`, `Bounds` and `Encode`, stitching each piece's grey as [`greyed`] tells; none for
/// another function (7.10.3, 7.10.4).
///
/// # Errors
///
/// As [`greyed`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or a
/// piece's `Domain`, `C0` or `C1` not numbers, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded)
/// past a limit or the work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported),
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io),
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn pieced(job: &Job<'_>, source: &Resolved, greying: &Greying) -> Result<Option<Object>, PdfError> {
    let owner = source.value();
    if !typed(job, owner, 3)? {
        return Ok(None);
    }
    let mut made = vec![(b"FunctionType".to_vec(), Object::Integer(3))];
    for key in [b"Domain".as_slice(), b"Bounds", b"Encode"] {
        let Some(numbers) = numbered(job, owner, key)? else {
            return Ok(None);
        };
        made.push((key.to_vec(), Object::Array(numbers)));
    }
    let listed = data::entry(job, owner, b"Functions")?;
    let Some(items) = data::items(listed.value()) else {
        return Ok(None);
    };
    let mut pieces = Vec::new();
    for item in items {
        let piece = data::resolve(job, item)?;
        // No deeper than the source, which the renderer has read.
        let turned = if typed(job, piece.value(), 3)? {
            pieced(job, &piece, greying)?
        } else {
            greyed(job, piece.value(), greying)?
        };
        let Some(found) = turned else {
            return Ok(None);
        };
        pieces.push(found);
    }
    made.insert(2, (b"Functions".to_vec(), Object::Array(pieces)));
    Ok(Some(Object::Dictionary(made)))
}

/// Whether `value` holds no reference and, a stream, has its data in memory or the file and no
/// filter, so that reading it takes alike wherever it is read and holds nothing beside its data
/// (7.3.8, 7.3.10).
pub(super) fn plain(value: &Object) -> bool {
    let filtered = match *value {
        Object::Stream(ref entries, ref data) => {
            matches!(**data, Data::Produced(_))
                || entries
                    .iter()
                    .any(|pair| pair.0 == b"Filter" && !matches!(pair.1, Object::Null))
        }
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::String(_) => false,
    };
    !filtered && unreferring(value)
}

/// The grey of the calculator function `function` in a space that `greying` greys, as a program.
///
/// Its own, no deeper, then its outputs clipped to their `Range`s and greyed as the renderer does,
/// as [`Program`] tells; none for another function, one that cannot be read so, or one in
/// `DeviceRGB` or `CalRGB` with a `Range` low end above 0, which, failing, it would give where the
/// program gives 0. In `DeviceCMYK` it gives 0 where the source gives its low ends' grey. With it,
/// it read and the work that took (7.10.5, 8.6.4.3, 8.6.4.4, 8.6.5.3, 10.4.2.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or stream or a
/// program the renderer cannot read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded)
/// past a limit or the work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported),
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io),
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(super) fn programmed(
    job: &Job<'_>,
    function: &Resolved,
    greying: &Greying,
) -> Result<Option<(Program, Rc<Function>, Again)>, PdfError> {
    let owner = function.value();
    if !typed(job, owner, 4)? {
        return Ok(None);
    }
    let Some(domain) = numbered(job, owner, b"Domain")? else {
        return Ok(None);
    };
    let range = function::numbers(job, owner, b"Range")?;
    let (ranges, &[]) = range.as_chunks::<2>() else {
        return Ok(None);
    };
    let (none, one) = (Fixed::default(), Fixed::from_i64(1));
    let above = ranges.iter().any(|&[low, _]| low > none);
    if above && !matches!(*greying, Greying::Cmyk) {
        return Ok(None);
    }
    let (source, ended) = data::start(job, function, u64::MAX)?;
    let Some(words) = ended.then(|| braced(&source)).flatten() else {
        return Ok(None);
    };
    let exact = total(&words, domain.len() >> 1_u32, ranges.len());
    let text = |value: Fixed| {
        let mut made = String::new();
        number(value, MILLIONTHS).syntax(&mut made);
        made
    };
    // Within [0 1] too, as the renderer clamps each component.
    let clipped = |ends: [Fixed; 2]| {
        let [least, most] = ends.map(|end| text(end.clamp(none, one)));
        format!(" dup {least} lt{{pop {least}}}if dup {most} gt{{pop {most}}}if")
    };
    let unit = clipped([none, one]);
    let weighed =
        match (greying, ranges) {
            (&Greying::Rgb, &[red, green, blue]) => {
                let lit = |[_, high]: [Fixed; 2]| clipped([none, high]);
                format!(
                    "{} 0.11 mul exch{} 0.59 mul add exch{} 0.3 mul add",
                    lit(blue),
                    lit(green),
                    lit(red)
                )
            }
            (&Greying::Cmyk, &[cyan, magenta, yellow, black]) => format!(
                "{} 4 1 roll{} 3 index add 1 exch sub{unit} 0.11 mul exch{} 3 index add 1 exch \
             sub{unit} 0.59 mul add exch{} 2 index add 1 exch sub{unit} 0.3 mul add exch pop",
                clipped(black),
                clipped(yellow),
                clipped(magenta),
                clipped(cyan)
            ),
            (&Greying::Calibrated((gammas, rows)), &[red, green, blue]) => {
                // Each component raised to its gamma, in place, the last first.
                let raised = [blue, green, red].into_iter().zip(gammas.iter().rev()).map(
                    |(ends, &gamma)| {
                        let power = if gamma == one {
                            String::new()
                        } else {
                            format!(" {} exp", text(gamma))
                        };
                        format!("{}{power} 3 1 roll", clipped(ends))
                    },
                );
                // Each of linear sRGB, clipped, encoded and weighed below them (IEC 61966-2-1).
                let encoded = rows
                    .iter()
                    .zip(["0.3", "0.59", "0.11"])
                    .map(|(row, weight)| {
                        let [first, second, third] = row.map(text);
                        format!(
                            " 2 index {first} mul 2 index {second} mul add 1 index {third} mul \
                     add{unit} dup 0.0031308 le{{12.92 mul}}{{0.41666667 exp 1.055 mul 0.055 \
                     sub}}ifelse {weight} mul 4 1 roll"
                        )
                    });
                let mut made: String = raised.chain(encoded).collect();
                made.push_str(" pop pop pop add add");
                made
            }
            _ => return Ok(None),
        };
    let program = enclosed(&words, weighed.trim_start());
    // Freed before the program is read, which takes as much again.
    drop(words);
    let length = source.len();
    drop(source);
    let entries = vec![
        (b"FunctionType".to_vec(), Object::Integer(4)),
        (b"Domain".to_vec(), Object::Array(domain)),
        (
            b"Range".to_vec(),
            Object::Array(vec![Object::Integer(0), Object::Integer(1)]),
        ),
    ];
    let candidate = Object::Stream(entries, Box::new(Data::Bytes(Arc::from(program))));
    // As the renderer reads it.
    let before = job.work.get();
    let parsed = read(job, &candidate)?;
    let work = before.saturating_sub(job.work.get());
    // The program with its entries, as read, and read.
    let room = streamed(&candidate)
        .saturating_mul(2)
        .saturating_add(data::size(&candidate))
        .saturating_add(parsed.bytes());
    Ok((parsed.outputs() == 1).then_some(((candidate, length, exact), parsed, (work, room))))
}

/// The grey of `drawn`, a function, its space and intent, at each of the renderer's ramp points
/// from one of `ends` to the other (8.7.4.5.3).
///
/// # Errors
///
/// As [`tone`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for values the function or
/// space does not take, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) once the work
/// runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn ramp(
    job: &Job<'_>,
    drawn: (&Function, &Space, Intent),
    ends: [Fixed; 2],
) -> Result<Vec<u16>, PdfError> {
    (0..=RAMP_LAST)
        .map(|step| tone(job, drawn, &[ramp_input(ends, step)]))
        .collect()
}

/// The greys at the renderer's ramp points of `drawn`, a function, its space and intent, over
/// `given`.
///
/// None where [`unread`] takes `program`, or where it is costly, in `DeviceCMYK`, where `cmyk`, and
/// may fail, and the work `checking` has left cannot read them (8.7.4.5.3).
///
/// # Errors
///
/// As [`ramp`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for values the function or
/// space does not take, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) once the work
/// runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle);
/// and as [`unread`].
fn ramped(
    job: &Job<'_>,
    (drawn, given): ((&Function, &Space, Intent), [Fixed; 2]),
    program: Option<&Program>,
    (cmyk, checking): (bool, Checking<'_>),
) -> Result<Option<Vec<u16>>, PdfError> {
    if let Some(found) = program
        && unread(job, (drawn, given), found, (cmyk, checking))?
    {
        return Ok(None);
    }
    if program.is_some_and(|found| cmyk && !found.2 && found.1 > PROGRAMMED) {
        return kept(checked(job, checking, || ramp(job, drawn, given)));
    }
    granted(job, || ramp(job, drawn, given)).map(Some)
}

/// `made` as the renderer reads it in `job`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a function the renderer cannot read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(super) fn read(job: &Job<'_>, made: &Object) -> Result<Rc<Function>, PdfError> {
    Function::read(job, &data::made(job, made.clone(), None)?)
}

/// Whether `one` and `other` are a stream of the same data and alike entries.
pub(super) fn same(one: &Object, other: &Object) -> bool {
    if let Object::Stream(ref first, ref one_data) = *one
        && let Object::Stream(ref second, ref other_data) = *other
        && let Data::Bytes(ref data) = **one_data
        && let Data::Bytes(ref again) = **other_data
    {
        let text = |entries: &Dictionary| {
            let mut made = String::new();
            Object::Dictionary(entries.clone()).syntax(&mut made);
            made
        };
        Arc::ptr_eq(data, again) && text(first) == text(second)
    } else {
        false
    }
}

/// A sampled function over `domain` of `size` samples a side giving `tones` in `bits`, 1, 2, 4, 8
/// or 16, each rounded (7.10.2).
pub(super) fn sampled(
    domain: Object,
    size: Vec<Object>,
    tones: impl IntoIterator<Item = u16>,
    bits: u32,
) -> Object {
    let (mut samples, mut held, mut filled) = (Vec::new(), 0_u64, 0_u32);
    for tone in tones {
        held = ((held << bits) | quantized(tone, bits).0) & 0xFF_FFFF;
        filled = filled.saturating_add(bits);
        while filled >= 8 {
            filled = filled.saturating_sub(8);
            highest_first(&mut samples, held >> filled, 1);
        }
    }
    // The last byte filled with zeros.
    if filled > 0 {
        highest_first(&mut samples, held << 8_u32.saturating_sub(filled), 1);
    }
    let entries = vec![
        (b"FunctionType".to_vec(), Object::Integer(0)),
        (b"Domain".to_vec(), domain),
        (
            b"Range".to_vec(),
            Object::Array(vec![Object::Integer(0), Object::Integer(1)]),
        ),
        (b"Size".to_vec(), Object::Array(size)),
        (b"BitsPerSample".to_vec(), Object::Integer(i64::from(bits))),
    ];
    Object::Stream(entries, Box::new(Data::Bytes(Arc::from(samples))))
}

/// [`shading`], but none for one that stays in colour; where `judged`, only whether it does.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported),
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io),
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn shaded(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Resources, Intent),
    entries: &Dictionary,
    (packing, shared, judged, checks): (Packing, bool, bool, &Checks),
) -> Result<Option<(Dictionary, bool)>, PdfError> {
    let owner = Object::Dictionary(entries.clone());
    let family = data::entry(job, &owner, b"ColorSpace")?;
    let scope = resources.scope(job)?;
    if data::name(family.value()) == Some(b"DeviceGray".as_slice())
        && !defaulted(job, &scope, &GRAY)?
    {
        return Ok(None);
    }
    let Object::Integer(kind @ 1..=7) = *data::entry(job, &owner, b"ShadingType")?.value() else {
        return Ok(None);
    };
    // One that cannot be read stays.
    let Some(function) = kept(data::entry(job, &owner, b"Function"))? else {
        return Ok(None);
    };
    if matches!(*function.value(), Object::Null) {
        return Ok(None);
    }
    let Some(space) = readable(colour::resolve(job, spaces, &scope, &family))? else {
        return Ok(None);
    };
    if !space.marks() {
        return Ok(None);
    }
    let behind = match background(job, (&space, intent), &owner)? {
        Behind::Absent => None,
        Behind::Grey(found) => Some(found),
        Behind::Refused => return Ok(None),
    };
    // Of one function, space, `Domain` and `Decode` with these resources, read once.
    let key = alike(entries, (kind, intent), (packing, shared, judged));
    let known = resources
        .fit
        .borrow()
        .as_ref()
        .filter(|pair| pair.0 == key)
        .map(|pair| pair.1.clone());
    let tried = if known.is_some() {
        known
    } else if kind == 1 {
        let greying = kept(greying(job, &family, &scope))?.flatten();
        readable(gridded(
            job,
            (&function, &space, intent),
            &owner,
            (greying, judged),
            checks,
        ))?
        .flatten()
    } else {
        let greying = kept(greying(job, &family, &scope))?.flatten();
        let found = readable(single(
            job,
            (&function, &space, intent),
            &owner,
            (kind, packing, greying, (shared, judged)),
            checks,
        ))?
        .flatten();
        if let Some(ref made) = found {
            *resources.fit.borrow_mut() = Some((key, made.clone()));
        }
        found
    };
    let Some(fit) = tried else {
        return Ok(None);
    };
    let mut changed: Dictionary = entries
        .iter()
        .filter(|pair| {
            let dropped = fit.unit && pair.0 == b"Domain";
            !dropped
                && !matches!(
                    pair.0.as_slice(),
                    b"Background" | b"ColorSpace" | b"Function"
                )
        })
        .cloned()
        .collect();
    changed.push((b"ColorSpace".to_vec(), Object::Name(b"DeviceGray".to_vec())));
    changed.push((b"Function".to_vec(), fit.made));
    if let Some(found) = behind {
        changed.push((b"Background".to_vec(), found));
    }
    Ok(Some((changed, fit.alike)))
}

/// The shading `entries`, drawn with `resources` and `intent`, grey, written as `packing` tells.
///
/// Its function where `shared` with others alike for each where one holds, and whether it is; none
/// for one in `DeviceGray` that no default space stands for, a mesh without a function, or one that
/// cannot be read, paints nothing or the renderer refuses, but in `DeviceGray` in the
/// `DefaultGray` that stands for it there, which grey resources no longer hold (8.6.5.6, 8.6.6.4,
/// 8.7.4.3, 8.7.4.5).
///
/// # Errors
///
/// As [`shaded`] and [`standing`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a
/// damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the
/// work, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported),
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io),
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(super) fn shading(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Resources, Intent),
    entries: &Dictionary,
    (packing, shared, checks): (Packing, bool, &Checks),
) -> Result<Option<(Dictionary, bool)>, PdfError> {
    let made = shaded(
        job,
        (spaces, resources, intent),
        entries,
        (packing, shared, false, checks),
    )?;
    if made.is_some() || matches!(*resources.object, Object::Null) {
        return Ok(made);
    }
    let owner = Object::Dictionary(entries.clone());
    // A mesh without one is turned grey as its vertices are.
    let function = kept(data::entry(job, &owner, b"Function"))?;
    if function.is_none_or(|found| matches!(*found.value(), Object::Null)) {
        return Ok(None);
    }
    let family = data::entry(job, &owner, b"ColorSpace")?;
    let found = standing(job, resources, entries, data::name(family.value()))?;
    Ok(found.map(|turned| (turned, false)))
}

/// The grey of `function` in `space` with `intent` for the shading `owner` of type `kind` above 1.
///
/// A program `greying` makes where [`unread`] takes it, or where one in `DeviceCMYK` that may fail
/// is costly and `checking` has no work left to read the ramp; else the smallest written holding
/// at the ramp's points, alike where `shared` (7.10.5, 8.7.4.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, a `Domain` or
/// `Decode` it cannot take or values the function or space does not take,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported),
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io),
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn single(
    job: &Job<'_>,
    (function, space, intent): (&Resolved, &Space, Intent),
    owner: &Object,
    (kind, packing, greying, (shared, judged)): (i64, Packing, Option<Greying>, (bool, bool)),
    checking: Checking<'_>,
) -> Result<Option<Fit>, PdfError> {
    // Axial and radial shadings take `Domain`; meshes, the pair of `Decode` after the points'.
    let given = if kind < 4 {
        let unit = [Fixed::default(), Fixed::from_i64(1)];
        data::numbers(job, owner, b"Domain")?.unwrap_or(unit)
    } else {
        let pairs = mesh_decode(job, owner, 3)?;
        *pairs.get(2).ok_or_else(|| job.objects.malformed())?
    };
    // One that cannot be read stays.
    let parsed = kept(checking.read(job, function))?;
    let Some(read) = parsed.filter(|each| fits(each, 1, space)) else {
        return Ok(None);
    };
    if judged && !job.objects.strict() {
        return Ok(Some(Fit::judged()));
    }
    let program = match greying {
        Some(ref found) => kept(checking.programmed(job, function, found))?.flatten(),
        None => None,
    };
    let drawn = (&*read, space, intent);
    let cmyk = matches!(greying, Some(Greying::Cmyk));
    let Some(greys) = ramped(job, (drawn, given), program.as_ref(), (cmyk, checking))? else {
        return Ok(program.map(|found| Fit {
            alike: true,
            made: found.0,
            unit: false,
        }));
    };
    let source = function.value();
    // A function clips its input to its own domain: past it, alike (7.10.1).
    let own = if data::items(source).is_none() {
        readable(data::numbers(job, source, b"Domain"))?.flatten()
    } else {
        None
    };
    let [low, high] = given;
    let whole = ordered(low, high);
    let ends = if high < low {
        [greys.last(), greys.first()]
    } else {
        [greys.first(), greys.last()]
    }
    .map(|found| found.copied().unwrap_or_default());
    let power = readable(exponent(job, source))?.flatten();
    // Each with whether alike for each shading sharing the function.
    let mut tried: Vec<(Object, bool)> = owned(
        job,
        (function, space, intent),
        greying.as_ref(),
        program.map(|pair| pair.0),
    )?
    .into_iter()
    .map(|made| (made, true))
    .collect();
    let line = exponential(whole, ends, power.unwrap_or(Object::Integer(1)));
    tried.extend(line.map(|made| (made, own == Some(whole))));
    tried.extend(lined(given, &greys).map(|made| (made, own == Some(whole))));
    let [best, alike] = smallest(
        (job, Some(checking)),
        (given, &greys),
        &tried,
        (packing, shared),
    )?;
    let chosen = if shared { alike.or(best) } else { best };
    // Over its own domain, samples are alike too.
    let sampled = own == Some(whole);
    let most = match chosen {
        Some(_) if shared && alike.is_some() && !sampled => Some(0),
        found => found.map(|pair| pair.0),
    };
    if let Some((made, unit)) = fewest(job, (given, &greys), (most, kind < 4), packing)? {
        return Ok(Some(Fit {
            alike: sampled && !unit,
            made,
            unit,
        }));
    }
    let found = chosen.and_then(|(_, index)| tried.into_iter().nth(index));
    Ok(found.map(|(made, same)| Fit {
        alike: same,
        made,
        unit: false,
    }))
}

/// Whether the shading `entries`, drawn with `resources` and `intent`, stays as it is, its checks
/// taken from `checks`.
///
/// # Errors
///
/// As [`shaded`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported),
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io),
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(super) fn stays(
    job: &Job<'_>,
    drawn: (&mut Spaces, &Resources, Intent),
    (entries, checks): (&Dictionary, &Checks),
) -> Result<bool, PdfError> {
    let given = (Packing::default(), false, true, checks);
    Ok(shaded(job, drawn, entries, given)?.is_none())
}

/// The bytes of the streams' data in `made`, which [`data::size`] leaves out.
pub(super) fn streamed(made: &Object) -> u64 {
    match *made {
        Object::Array(ref items) => items
            .iter()
            .fold(0_u64, |total, item| total.saturating_add(streamed(item))),
        Object::Dictionary(ref entries) => entries
            .iter()
            .fold(0_u64, |total, pair| total.saturating_add(streamed(&pair.1))),
        Object::Stream(_, ref data) => match **data {
            Data::Bytes(ref bytes) => size(bytes.len()),
            Data::Produced(_) | Data::Stored(_) => 0,
        },
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::String(_) => 0,
    }
}

/// The grey of the colour `values` where `greying` greys colours as a sum of their values,
/// unclipped; none for `CalRGB` or values not one for each component (8.6.4.3, 8.6.4.4).
fn summed(greying: &Greying, values: &[Fixed]) -> Option<Fixed> {
    let weighed = |parts: &[Fixed]| {
        parts
            .iter()
            .zip([30, 59, 11])
            .fold(0_i128, |sum, (part, weight)| {
                sum.saturating_add(i128::from(part.bits()).saturating_mul(weight))
            })
    };
    let hundredths = match (greying, values) {
        (&Greying::Rgb, &[_, _, _]) => weighed(values),
        (&Greying::Cmyk, &[cyan, magenta, yellow, black]) => {
            let inked = weighed(&[cyan, magenta, yellow])
                .saturating_add(i128::from(black.bits()).saturating_mul(100));
            i128::from(Fixed::from_i64(1).bits())
                .saturating_mul(100)
                .saturating_sub(inked)
        }
        _ => return None,
    };
    Some(Fixed::from_bits(saturated(quotient(hundredths, 100)?)))
}

/// The grey of the colour `function` gives at `input` in `space` with `intent`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for values the function or space does not
/// take, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) once the work runs out,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(super) fn tone(
    job: &Job<'_>,
    (function, space, intent): (&Function, &Space, Intent),
    input: &[Fixed],
) -> Result<u16, PdfError> {
    let mut outputs = [Fixed::default(); VALUES];
    function.evaluate(job, input, &mut outputs)?;
    let found = outputs.get(..space.components()).unwrap_or_default();
    Ok(grey(space.rgb(job, found, intent)?))
}

/// Whether the calculator words `words` take `inputs` numbers to `outputs` numbers failing at none,
/// as far as told.
///
/// Of numbers, `add`, `sub`, `mul`, `sin`, `cos`, `dup`, `exch`, `pop`, `index` of a whole number,
/// comparisons, `and`, `or` and `ifelse` of arms holding no block that leave alike, each on what it
/// takes, within the stack (7.10.5).
pub(super) fn total(words: &[&[u8]], inputs: usize, outputs: usize) -> bool {
    let mut stack = vec![false; inputs];
    kinds(words, &mut stack).is_some() && stack == vec![false; outputs]
}

/// Whether the `FunctionType` of `owner`, resolved, is `kind` (7.3.10, 7.10.1).
///
/// # Errors
///
/// As [`data::entry`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported),
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io),
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(super) fn typed(job: &Job<'_>, owner: &Object, kind: i64) -> Result<bool, PdfError> {
    let found = data::entry(job, owner, b"FunctionType")?;
    Ok(matches!(*found.value(), Object::Integer(given) if given == kind))
}

/// Whether `program`, the grey of `drawn`, a function, its space and intent, over `given`, is taken
/// without reading the ramp.
///
/// One that cannot fail where costly; one in `DeviceRGB` or `CalRGB` that may fail; one in
/// `DeviceCMYK`, where `cmyk`, that may fail where costly and it holds at every [`SPARSE`]th ramp
/// point and the last, or `checking` has no work left to tell (7.10.5).
///
/// # Errors
///
/// Those of the check but [`ErrorCode::Malformed`](crate::ErrorCode::Malformed),
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) and
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), which take it:
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn unread(
    job: &Job<'_>,
    (drawn, given): ((&Function, &Space, Intent), [Fixed; 2]),
    &(ref made, bytes, exact): &Program,
    (cmyk, checking): (bool, Checking<'_>),
) -> Result<bool, PdfError> {
    let costly = bytes > PROGRAMMED;
    if exact || !cmyk {
        return Ok(costly || !exact);
    }
    if !costly {
        return Ok(false);
    }
    let held = kept(checked(job, checking, || {
        let mut few = Vec::new();
        for step in (0..RAMP_LAST).step_by(SPARSE).chain([RAMP_LAST]) {
            let at = ramp_input(given, step);
            few.push(([at], i64::from(tone(job, drawn, &[at])?)));
        }
        holds((job, Some(checking)), made, few)
    }))?;
    Ok(held != Some(false))
}

/// Whether `value` holds no reference, so that reading it takes alike wherever it is read (7.3.10).
fn unreferring(value: &Object) -> bool {
    match *value {
        Object::Array(ref items) => items.iter().all(unreferring),
        Object::Dictionary(ref entries) | Object::Stream(ref entries, _) => {
            entries.iter().all(|pair| unreferring(&pair.1))
        }
        Object::Reference(_) => false,
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::String(_) => true,
    }
}

/// Whether a grid of `pieces` along each side is at most [`GRID`] samples, at `each` a grey within
/// half the work left.
pub(super) fn within(job: &Job<'_>, pieces: [u32; 2], each: u64) -> bool {
    let [columns, rows] = pieces.map(u64::from);
    let count = columns
        .saturating_add(1)
        .saturating_mul(rows.saturating_add(1));
    count <= GRID && count.saturating_mul(each) <= job.work.get() >> 1_u32
}

/// The bytes `made` takes written as `packing` tells.
///
/// A dictionary in place, deflated in an object stream with others, or a stream as an object of its
/// own, with its `Length`, which the syntax of a stream leaves out (7.3.8, 7.3.10, 7.5.7).
pub(super) fn written(made: &Object, packing: Packing) -> u64 {
    let stored = if let Object::Stream(ref entries, ref data) = *made
        && let Data::Bytes(ref bytes) = **data
    {
        flated(packing.flate, entries.clone(), bytes)
    } else {
        made.clone()
    };
    let mut text = String::new();
    stored.syntax(&mut text);
    let held = if let Object::Stream(_, ref data) = stored
        && let Data::Bytes(ref bytes) = **data
    {
        Some(size(bytes.len()))
    } else {
        None
    };
    let Some(length) = held else {
        // Deflated alone, about as with others.
        let packed = packing.objects.then(|| deflated(text.as_bytes())).flatten();
        return size(packed.map_or(text.len(), |found| found.len()));
    };
    size(text.len())
        .saturating_add(length)
        .saturating_add(size(b"/Length ".len()))
        .saturating_add(digits(length))
        .saturating_add(OBJECT)
}
