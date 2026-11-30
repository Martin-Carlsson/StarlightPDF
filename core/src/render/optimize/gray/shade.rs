//! Shadings turned grey: their colours sampled through their function and space, and fitted by
//! straight pieces, or for a function of two inputs by a grid (ISO 32000-2:2020, 7.10.2, 7.10.4,
//! 8.7.4.5).

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use core::cell::RefCell;

use crate::PdfError;
use crate::crypto::sha2::sha256;
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object};
use crate::render::colour::{self, Intent, Space, Spaces};
use crate::render::data::{self, Resolved};
use crate::render::fixed::{Fixed, quotient, saturated};
use crate::render::function::{Function, VALUES, elementary};
use crate::render::job::Job;
use crate::render::optimize::gray::{
    Behind, GRAY, background, defaulted, grey, readable, real, scoped, standing,
};
use crate::render::optimize::resample::deflated;
use crate::render::shading::{fits, mesh_decode};
use crate::writer::{ADDED, OBJECT, Rewrite, digits, highest_first, since, size};

/// The most pieces a side of a function of two inputs is sampled in.
const GRID: u32 = 128;

/// The most pieces the domain is sampled in.
const SAMPLES: u32 = 256;

/// How far, in 16-bit units, a straight piece may miss a sample: a quarter of an 8-bit step.
const TOLERANCE: i64 = 64;

/// The bytes an object written once is charged beside its text: its slot (the 64-bit size), its
/// digest and its place.
const ENTRY: u64 = 84;

/// The objects turning grey adds, each written once: the sampled functions shadings take, and
/// the spaces references stood for (7.3.10, 7.10.2).
#[derive(Default)]
pub(super) struct Written(RefCell<Made>);

/// What [`Written`] holds.
#[derive(Default)]
struct Made {
    /// The bytes they take.
    held: u64,
    /// Each one's place, by its digest.
    places: BTreeMap<[u8; 32], u32>,
    /// Each one as written.
    written: Vec<Object>,
}

impl Written {
    /// How many it holds.
    pub(super) fn count(&self) -> usize {
        self.0.borrow().written.len()
    }

    /// The object at `place`, as written.
    pub(super) fn get(&self, place: u32) -> Option<Object> {
        let at = usize::try_from(place).ok()?;
        self.0.borrow().written.get(at).cloned()
    }

    /// The place of `made`, written by `run`, noted where new: a sampled function, or an array,
    /// dictionary or name; none for another or past the decoded limit, where it stays.
    fn place(&self, run: &Rewrite<'_>, made: &Object) -> Option<u32> {
        let (mut text, bytes) = match *made {
            Object::Stream(_, Data::Bytes(ref bytes)) => (bytes.len().to_string(), Some(bytes)),
            Object::Array(_) | Object::Dictionary(_) | Object::Name(_) => (String::new(), None),
            Object::Boolean(_)
            | Object::Integer(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => return None,
        };
        made.clone().syntax(&mut text);
        let mut joined = text.into_bytes();
        joined.extend_from_slice(bytes.map_or(&[][..], |found| found));
        let digest = sha256(&joined);
        let mut held = self.0.borrow_mut();
        if let Some(&found) = held.places.get(&digest) {
            return Some(found);
        }
        let place = u32::try_from(held.written.len()).ok()?;
        let cost = size(joined.len()).saturating_add(ENTRY);
        let total = held.held.saturating_add(cost);
        if total > run.objects.decoded_limit() || held.written.try_reserve(1).is_err() {
            return None;
        }
        let written = if let Object::Stream(ref entries, _) = *made
            && let Some(found) = bytes
        {
            flated(run, entries.clone(), found)
        } else {
            made.clone()
        };
        held.written.push(written);
        let _new: Option<u32> = held.places.insert(digest, place);
        held.held = total;
        Some(place)
    }

    /// A reference to `made`, written by `run` once for those alike, numbered from `first` by
    /// place; none where it has no place.
    pub(super) fn refer(&self, run: &Rewrite<'_>, first: u32, made: &Object) -> Option<Object> {
        let number = first.checked_add(self.place(run, made)?)?;
        Some(Object::Reference(ObjectId {
            generation: ADDED,
            number,
        }))
    }

    /// Puts in `object`, written by `run`, for each sampled function a shading in it takes, a
    /// reference to the one written for those alike, numbered from `first` by place.
    pub(super) fn share(&self, run: &Rewrite<'_>, first: u32, object: &mut Object) {
        match *object {
            Object::Array(ref mut items) => {
                for item in items {
                    self.share(run, first, item);
                }
            }
            Object::Dictionary(ref mut entries) | Object::Stream(ref mut entries, _) => {
                self.shared(run, first, entries);
            }
            Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::String(_) => {}
        }
    }

    /// [`Written::share`] for the dictionary `entries`.
    pub(super) fn shared(&self, run: &Rewrite<'_>, first: u32, entries: &mut Dictionary) {
        for pair in entries {
            let referred = (pair.0 == b"Function" && matches!(pair.1, Object::Stream(..)))
                .then(|| self.refer(run, first, &pair.1))
                .flatten();
            if let Some(found) = referred {
                pair.1 = found;
            } else {
                self.share(run, first, &mut pair.1);
            }
        }
    }
}

/// The shading `entries`, drawn with `resources` and `intent`, grey; none for one in `DeviceGray`
/// that no default space stands for, a mesh without a function, or one that cannot be read,
/// paints nothing or the renderer refuses, but in `DeviceGray` in the `DefaultGray` that stands
/// for it there, which grey resources no longer hold (8.6.5.6, 8.6.6.4, 8.7.4.3, 8.7.4.5).
pub(super) fn shading(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Object, Intent),
    entries: &Dictionary,
) -> Result<Option<Dictionary>, PdfError> {
    let made = shaded(job, (spaces, resources, intent), entries)?;
    if made.is_some() || matches!(*resources, Object::Null) {
        return Ok(made);
    }
    let owner = Object::Dictionary(entries.clone());
    // A mesh without one is turned grey as its vertices are.
    let function = readable(data::entry(job, &owner, b"Function"))?;
    if function.is_none_or(|found| matches!(*found.value(), Object::Null)) {
        return Ok(None);
    }
    let family = data::entry(job, &owner, b"ColorSpace")?;
    standing(job, resources, entries, data::name(family.value()))
}

/// Whether the renderer paints the shading `owner` drawn with `resources`: of a type it draws, in
/// a space that marks, with a function that fits it where it has one, as types 1 to 3 must
/// (8.6.6.4, 8.7.4.5).
pub(super) fn paints(job: &Job<'_>, resources: &Object, owner: &Object) -> Result<bool, PdfError> {
    let kind = match *data::entry(job, owner, b"ShadingType")?.value() {
        Object::Integer(found @ 1..=7) => found,
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => return Ok(false),
    };
    let family = data::entry(job, owner, b"ColorSpace")?;
    let scope = scoped(job, resources)?;
    let space = colour::resolve(job, &mut Spaces::default(), &scope, &family)?;
    if !space.marks() {
        return Ok(false);
    }
    let function = data::entry(job, owner, b"Function")?;
    if matches!(*function.value(), Object::Null) {
        return Ok(kind > 3);
    }
    let inputs = if kind == 1 { 2 } else { 1 };
    let read = Function::read(job, &function)?;
    Ok(fits(&read, inputs, &space))
}

/// Whether the shading `entries`, drawn with `resources` and `intent`, stays as it is.
pub(super) fn stays(
    job: &Job<'_>,
    drawn: (&mut Spaces, &Object, Intent),
    entries: &Dictionary,
) -> Result<bool, PdfError> {
    Ok(shaded(job, drawn, entries)?.is_none())
}

/// [`shading`], but none for one that stays in colour.
fn shaded(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Object, Intent),
    entries: &Dictionary,
) -> Result<Option<Dictionary>, PdfError> {
    let owner = Object::Dictionary(entries.clone());
    let family = data::entry(job, &owner, b"ColorSpace")?;
    let scope = scoped(job, resources)?;
    if data::name(family.value()) == Some(b"DeviceGray".as_slice())
        && !defaulted(job, &scope, &GRAY)?
    {
        return Ok(None);
    }
    let kind = match *data::entry(job, &owner, b"ShadingType")?.value() {
        Object::Integer(found @ 1..=7) => found,
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => return Ok(None),
    };
    let function = data::entry(job, &owner, b"Function")?;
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
    let tried = if kind == 1 {
        readable(gridded(job, (&function, &space, intent), &owner))?
    } else {
        readable(single(job, (&function, &space, intent), &owner, kind))?
    };
    let Some(made) = tried.flatten() else {
        return Ok(None);
    };
    let mut changed: Dictionary = entries
        .iter()
        .filter(|pair| {
            !matches!(
                pair.0.as_slice(),
                b"Background" | b"ColorSpace" | b"Function"
            )
        })
        .cloned()
        .collect();
    changed.push((b"ColorSpace".to_vec(), Object::Name(b"DeviceGray".to_vec())));
    changed.push((b"Function".to_vec(), made));
    if let Some(found) = behind {
        changed.push((b"Background".to_vec(), found));
    }
    Ok(Some(changed))
}

/// An exponential function over `over` of exponent `power` from grey `tones`' first at its start
/// to their second at its end; none where the power is not defined at an end. It raises the input
/// itself, so outside [0 1] `C0` and `C1` are its values at 0 and 1 (7.10.3).
fn exponential(over: [Fixed; 2], tones: [u16; 2], power: Object) -> Option<Object> {
    let ends = if over == [Fixed::default(), Fixed::from_i64(1)] {
        tones.map(real)
    } else {
        let exponent = Fixed::from_object(&power)?;
        let raised = |value: Fixed| {
            if exponent == Fixed::from_i64(1) {
                Some(value)
            } else {
                elementary::power(value, exponent)
            }
        };
        let [low, high] = [raised(over[0])?, raised(over[1])?];
        // As written for [0 1], so that the ends come out as short.
        let [start, end] = tones.map(|tone| Fixed::from_object(&real(tone)).unwrap_or_default());
        let way = end.minus(start).over(high.minus(low)).unwrap_or_default();
        let first = start.minus(low.times(way));
        [number(first), number(first.plus(way))]
    };
    let [first, last] = ends;
    Some(Object::Dictionary(vec![
        (b"FunctionType".to_vec(), Object::Integer(2)),
        (b"Domain".to_vec(), Object::Array(over.map(number).to_vec())),
        (b"C0".to_vec(), Object::Array(vec![first])),
        (b"C1".to_vec(), Object::Array(vec![last])),
        (b"N".to_vec(), power),
    ]))
}

/// The sampled function `entries` and `bytes` as `run` writes it: deflated where smaller, from
/// PDF 1.2 (7.4.4).
fn flated(run: &Rewrite<'_>, mut entries: Dictionary, bytes: &Arc<[u8]>) -> Object {
    if since(run.version, 2)
        && let Some(packed) = deflated(bytes)
    {
        entries.push((b"Filter".to_vec(), Object::Name(b"FlateDecode".to_vec())));
        return Object::Stream(entries, Data::Bytes(Arc::from(packed)));
    }
    Object::Stream(entries, Data::Bytes(Arc::clone(bytes)))
}

/// The input at sample `step` of `pieces` over `domain`.
fn at([low, high]: [Fixed; 2], step: u32, pieces: u32) -> Fixed {
    let span = i128::from(high.bits()).saturating_sub(i128::from(low.bits()));
    let part = quotient(span.saturating_mul(i128::from(step)), i128::from(pieces)).unwrap_or(0);
    Fixed::from_bits(saturated(i128::from(low.bits()).saturating_add(part)))
}

/// A function of one input over `domain` giving the grey of `function`'s colour in `space` with
/// `intent`: exponential pieces of exponent 1, stitched, or where shorter the fewest samples that
/// meet it (7.10.2 to 7.10.4).
fn fitted(
    job: &Job<'_>,
    (function, space, intent): (&Function, &Space, Intent),
    exponent: Option<Object>,
    domain: [Fixed; 2],
) -> Result<Object, PdfError> {
    let mut tones = Vec::new();
    let mut outputs = [Fixed::default(); VALUES];
    for step in 0..=SAMPLES {
        function.evaluate(job, &[at(domain, step, SAMPLES)], &mut outputs)?;
        let found = outputs.get(..space.components()).unwrap_or_default();
        tones.push(i64::from(grey(space.rgb(job, found, intent)?)));
    }
    let mut ends = vec![0_u32];
    let mut start = 0_u32;
    while start < SAMPLES {
        let mut end = start.saturating_add(1);
        while end < SAMPLES && straight(&tones, start, end.saturating_add(1)) {
            end = end.saturating_add(1);
        }
        ends.push(end);
        start = end;
    }
    let tone = |index: u32| {
        let found = usize::try_from(index)
            .ok()
            .and_then(|place| tones.get(place))
            .copied()
            .unwrap_or_default();
        u16::try_from(found).unwrap_or_default()
    };
    let unit = [Fixed::default(), Fixed::from_i64(1)];
    let line = |from: u32, to: u32, over: [Fixed; 2]| {
        exponential(over, [tone(from), tone(to)], Object::Integer(1))
    };
    let whole = Object::Array(domain.map(number).to_vec());
    if let Some(power) = exponent
        && let Some(tried) = exponential(domain, [tone(0), tone(SAMPLES)], power)
        && traced(job, &tried, domain, &tones)?
    {
        return Ok(tried);
    }
    // Over another domain than [0 1], `C0` and `C1` lie outside it, rounded: checked.
    if let [first, last] = *ends.as_slice()
        && let Some(made) = line(first, last, domain)
        && (domain == unit || traced(job, &made, domain, &tones)?)
    {
        return Ok(made);
    }
    let mut pieces = Vec::new();
    let mut encode = Vec::new();
    for pair in ends.windows(2) {
        if let [from, to] = *pair {
            pieces.extend(line(from, to, unit));
            encode.extend([Object::Integer(0), Object::Integer(1)]);
        }
    }
    let bounds = ends
        .get(1..ends.len().saturating_sub(1))
        .unwrap_or_default()
        .iter()
        .map(|&end| number(at(domain, end, SAMPLES)))
        .collect();
    let stitched = Object::Dictionary(vec![
        (b"FunctionType".to_vec(), Object::Integer(3)),
        (b"Domain".to_vec(), whole.clone()),
        (b"Functions".to_vec(), Object::Array(pieces)),
        (b"Bounds".to_vec(), Object::Array(bounds)),
        (b"Encode".to_vec(), Object::Array(encode)),
    ]);
    let mut text = String::new();
    stitched.clone().syntax(&mut text);
    let spans = spaced(&tones);
    let step = SAMPLES.checked_div(spans).unwrap_or(1);
    let kept = (0..=spans).map(|index| {
        usize::try_from(index.saturating_mul(step))
            .ok()
            .and_then(|place| tones.get(place))
            .and_then(|&found| u16::try_from(found).ok())
            .unwrap_or_default()
    });
    let count = i64::from(spans).saturating_add(1);
    let made = sampled(whole, vec![Object::Integer(count)], kept);
    let mut head = String::new();
    made.clone().syntax(&mut head);
    // Two bytes a sample, and its `Length`, which the syntax of a stream leaves out.
    let length = count.unsigned_abs().saturating_mul(2);
    let cost = size(head.len())
        .saturating_add(length)
        .saturating_add(size(b"/Length ".len()))
        .saturating_add(digits(length))
        .saturating_add(OBJECT);
    if size(text.len()) <= cost {
        return Ok(stitched);
    }
    Ok(made)
}

/// A sampled function over the domain of the type 1 shading `owner` giving the grey of
/// `function`'s colour in `space` with `intent`, on a grid whose pieces a side double from 1
/// until mixing it meets a grid twice as fine within [`TOLERANCE`], or reach [`GRID`]; none for
/// a function the renderer refuses there (7.10.2, 8.7.4.5.2).
fn gridded(
    job: &Job<'_>,
    (function, space, intent): (&Resolved, &Space, Intent),
    owner: &Object,
) -> Result<Option<Object>, PdfError> {
    let read = Function::read(job, function)?;
    if !fits(&read, 2, space) {
        return Ok(None);
    }
    let (none, one) = (Fixed::default(), Fixed::from_i64(1));
    let [left, right, bottom, top] =
        data::numbers(job, owner, b"Domain")?.unwrap_or([none, one, none, one]);
    // Sampled low to high: a function's domain may not run backwards (7.10.1).
    let domain = [ordered(left, right), ordered(bottom, top)];
    let mut pieces = 1_u32;
    let mut coarse = tones(job, (&read, space, intent), domain, pieces)?;
    while pieces < GRID {
        let fine = tones(
            job,
            (&read, space, intent),
            domain,
            pieces.saturating_mul(2),
        )?;
        if meets(&coarse, &fine, pieces) {
            break;
        }
        coarse = fine;
        pieces = pieces.saturating_mul(2);
    }
    let side = Object::Integer(i64::from(pieces).saturating_add(1));
    let ends = domain.iter().flatten().map(|&end| number(end)).collect();
    Ok(Some(sampled(
        Object::Array(ends),
        vec![side.clone(), side],
        coarse,
    )))
}

/// Whether mixing the grid `coarse` of `pieces` a side between its samples meets each sample of
/// `fine`, twice as fine, within [`TOLERANCE`] (7.10.2).
fn meets(coarse: &[u16], fine: &[u16], pieces: u32) -> bool {
    let side = usize::try_from(pieces)
        .unwrap_or(usize::MAX)
        .saturating_add(1);
    let finer = side.saturating_mul(2).saturating_sub(1);
    let get = |column: usize, row: usize| {
        i64::from(
            coarse
                .get(row.saturating_mul(side).saturating_add(column))
                .copied()
                .unwrap_or_default(),
        )
    };
    fine.iter().enumerate().all(|(at, &tone)| {
        let row = at.checked_div(finer).unwrap_or_default();
        let column = at.checked_rem(finer).unwrap_or_default();
        let (left, right) = (column >> 1_u32, column.div_ceil(2));
        let (low, high) = (row >> 1_u32, row.div_ceil(2));
        let sum = get(left, low)
            .saturating_add(get(right, low))
            .saturating_add(get(left, high))
            .saturating_add(get(right, high));
        let mixed = sum.saturating_add(2) >> 2_u32;
        i64::from(tone).saturating_sub(mixed).abs() <= TOLERANCE
    })
}

/// `value` as a number, to millionths.
pub(super) fn number(value: Fixed) -> Object {
    let bits = i128::from(value.bits());
    let millionths = quotient(bits.saturating_mul(1_000_000), 1_i128 << 32_u32).unwrap_or(0);
    let whole = millionths.checked_div(1_000_000).unwrap_or(0);
    let part = millionths.checked_rem(1_000_000).unwrap_or(0);
    if part == 0 {
        return Object::Integer(i64::try_from(whole).unwrap_or_default());
    }
    let sign = if millionths < 0 { "-" } else { "" };
    let text = format!("{sign}{}.{:06}", whole.unsigned_abs(), part.unsigned_abs());
    Object::Real(text.trim_end_matches('0').parse().unwrap_or_default())
}

/// `one` and `other`, the lower first.
fn ordered(one: Fixed, other: Fixed) -> [Fixed; 2] {
    [one.min(other), one.max(other)]
}

/// A sampled function over `domain` of `size` samples a side giving `tones` in 16 bits (7.10.2).
fn sampled(domain: Object, size: Vec<Object>, tones: impl IntoIterator<Item = u16>) -> Object {
    let mut samples = Vec::new();
    for tone in tones {
        highest_first(&mut samples, u64::from(tone), 2);
    }
    let entries = vec![
        (b"FunctionType".to_vec(), Object::Integer(0)),
        (b"Domain".to_vec(), domain),
        (
            b"Range".to_vec(),
            Object::Array(vec![Object::Integer(0), Object::Integer(1)]),
        ),
        (b"Size".to_vec(), Object::Array(size)),
        (b"BitsPerSample".to_vec(), Object::Integer(16)),
    ];
    Object::Stream(entries, Data::Bytes(Arc::from(samples)))
}

/// The grey function of the axial, radial or mesh shading `owner` of type `kind`, its colour
/// `function`'s in `space` with `intent`; none for a function the renderer refuses there
/// (8.7.4.5.3 to 8.7.4.5.8).
fn single(
    job: &Job<'_>,
    (function, space, intent): (&Resolved, &Space, Intent),
    owner: &Object,
    kind: i64,
) -> Result<Option<Object>, PdfError> {
    // Axial and radial shadings take `Domain`; meshes, the pair of `Decode` after the points'.
    let [low, high] = if kind < 4 {
        let unit = [Fixed::default(), Fixed::from_i64(1)];
        data::numbers(job, owner, b"Domain")?.unwrap_or(unit)
    } else {
        let pairs = mesh_decode(job, owner, 3)?;
        *pairs.get(2).ok_or_else(|| job.objects.malformed())?
    };
    // Sampled low to high: a function's domain may not run backwards (7.10.1).
    let domain = ordered(low, high);
    let read = Function::read(job, function)?;
    if !fits(&read, 1, space) {
        return Ok(None);
    }
    // An exponential function's exponent is tried first: grey of a linear space keeps it (7.10.3).
    let exponent = match *function.value() {
        Object::Dictionary(ref own)
            if own
                .iter()
                .any(|pair| pair.0 == b"FunctionType" && matches!(pair.1, Object::Integer(2))) =>
        {
            own.iter()
                .find(|pair| pair.0 == b"N")
                .map(|pair| pair.1.clone())
        }
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => None,
    };
    fitted(job, (&read, space, intent), exponent, domain).map(Some)
}

/// The fewest pieces, a power of two to [`SAMPLES`], each `straight` over `tones`.
fn spaced(tones: &[i64]) -> u32 {
    let mut pieces = 1_u32;
    while pieces < SAMPLES {
        let step = SAMPLES.checked_div(pieces).unwrap_or(1);
        let fits = (0..pieces).all(|piece| {
            let start = piece.saturating_mul(step);
            straight(tones, start, start.saturating_add(step))
        });
        if fits {
            break;
        }
        pieces = pieces.saturating_mul(2);
    }
    pieces
}

/// Whether the samples `start` to `end` of `tones` lie within [`TOLERANCE`] of the line between
/// those two.
fn straight(tones: &[i64], start: u32, end: u32) -> bool {
    let get = |index: u32| {
        usize::try_from(index)
            .ok()
            .and_then(|place| tones.get(place))
            .copied()
            .unwrap_or_default()
    };
    let (first, last) = (get(start), get(end));
    let span = i128::from(end.saturating_sub(start));
    (start.saturating_add(1)..end).all(|index| {
        let along = i128::from(index.saturating_sub(start));
        let rise = i128::from(last.saturating_sub(first)).saturating_mul(along);
        let expected = i128::from(first).saturating_add(quotient(rise, span).unwrap_or(0));
        i128::from(get(index)).saturating_sub(expected).abs() <= i128::from(TOLERANCE)
    })
}

/// The grey of `function`'s colour in `space` with `intent` at each point of a grid of `pieces` a
/// side over `domain`, the first input's points in a row.
fn tones(
    job: &Job<'_>,
    (function, space, intent): (&Function, &Space, Intent),
    [across, down]: [[Fixed; 2]; 2],
    pieces: u32,
) -> Result<Vec<u16>, PdfError> {
    let mut outputs = [Fixed::default(); VALUES];
    let side = usize::try_from(pieces)
        .unwrap_or(usize::MAX)
        .saturating_add(1);
    let mut found = Vec::with_capacity(side.saturating_mul(side));
    for row in 0..=pieces {
        for column in 0..=pieces {
            let input = [at(across, column, pieces), at(down, row, pieces)];
            function.evaluate(job, &input, &mut outputs)?;
            let colour = outputs.get(..space.components()).unwrap_or_default();
            found.push(grey(space.rgb(job, colour, intent)?));
        }
    }
    Ok(found)
}

/// Whether the function `made` over `domain` meets each of `tones` within [`TOLERANCE`].
fn traced(
    job: &Job<'_>,
    made: &Object,
    domain: [Fixed; 2],
    tones: &[i64],
) -> Result<bool, PdfError> {
    let read = Function::read(job, &data::made(job, made.clone(), None)?)?;
    let mut outputs = [Fixed::default(); VALUES];
    for (step, &tone) in (0..=SAMPLES).zip(tones) {
        read.evaluate(job, &[at(domain, step, SAMPLES)], &mut outputs)?;
        let found = i64::from(outputs.first().copied().unwrap_or_default().unit());
        if found.saturating_sub(tone).abs() > TOLERANCE {
            return Ok(false);
        }
    }
    Ok(true)
}
