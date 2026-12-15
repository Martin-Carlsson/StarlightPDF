//! Grey functions of one input fitted to greys within a tolerance: exponential, stitched straight
//! pieces or samples, the fewest bytes written that hold (ISO 32000-2:2020, 7.10.2, 7.10.3,
//! 7.10.4).

use crate::PdfError;
use crate::overlay::Object;
use crate::render::fixed::{Fixed, byte, quotient, saturated};
use crate::render::function::{VALUES, elementary};
use crate::render::job::Job;
use crate::render::optimize::gray::budget::Checks;
use crate::render::optimize::gray::real;
use crate::render::optimize::gray::shade::{
    MILLIONTHS, PLACES, Packing, TOLERANCE, ordered, read, sampled, written,
};
use crate::render::optimize::kept;
use crate::render::shading::{RAMP_LAST, ramp_input};

/// The most straight pieces stitched: past them, samples are smaller.
const LINES: usize = 256;

/// How far rounding may move a value, in 32 fraction bits: a 16-bit step.
const ROUNDING: i64 = 1 << 16;

/// The fewest steps of the last place written a domain takes (7.3.3).
const STEPS: i128 = 10_000;

/// A grey function of one shading.
#[derive(Clone)]
pub(super) struct Fit {
    /// Alike for each shading sharing its function.
    pub alike: bool,
    /// The function.
    pub made: Object,
    /// Over [0 1], its shading's `Domain` written so too.
    pub unit: bool,
}

impl Fit {
    /// One that tells only that a shading turns grey: its colours, read, fail only under strict
    /// (7.10.3, 7.10.5).
    pub(super) const fn judged() -> Self {
        Self {
            alike: false,
            made: Object::Null,
            unit: false,
        }
    }
}

/// The input at `step` of `pieces` over `domain`.
pub(super) fn at([low, high]: [Fixed; 2], step: u64, pieces: u64) -> Fixed {
    let span = i128::from(high.bits()).saturating_sub(i128::from(low.bits()));
    let part = quotient(span.saturating_mul(i128::from(step)), i128::from(pieces)).unwrap_or(0);
    Fixed::from_bits(saturated(i128::from(low.bits()).saturating_add(part)))
}

/// The grey `index` of `pieces` of the way along `rising`, greys at even points, mixed linearly
/// between the two nearest.
fn between(rising: &[u16], index: i64, pieces: i64) -> u16 {
    let last = i64::try_from(rising.len().saturating_sub(1)).unwrap_or_default();
    let way = index.saturating_mul(last);
    let (whole, part) = (
        way.checked_div(pieces).unwrap_or_default(),
        way.checked_rem(pieces).unwrap_or_default(),
    );
    let tone = |at: i64| {
        usize::try_from(at)
            .ok()
            .and_then(|found| rising.get(found))
            .map_or(0, |&found| i128::from(found))
    };
    let (first, next) = (tone(whole), tone(whole.saturating_add(1)));
    let rise = next.saturating_sub(first).saturating_mul(i128::from(part));
    let found = first.saturating_add(quotient(rise, i128::from(pieces)).unwrap_or(0));
    u16::try_from(found).unwrap_or_default()
}

/// A sampled function over `domain` giving `tones` in 8 bits, a ramp's (7.10.2).
fn eights(domain: Object, tones: &[u16]) -> Object {
    let size = vec![Object::Integer(RAMP_LAST.saturating_add(1))];
    sampled(domain, size, tones.iter().copied(), 8)
}

/// An exponential function over `over` of exponent `power` from grey `tones`' first at its start
/// to their second at its end; none where the power is not defined at an end.
///
/// It raises the input itself, so outside [0 1] `C0` and `C1` are its values at 0 and 1 (7.10.3).
pub(super) fn exponential(over: [Fixed; 2], tones: [u16; 2], power: Object) -> Option<Object> {
    if over == [Fixed::default(), Fixed::from_i64(1)] {
        return Some(powered(over, tones.map(real), power));
    }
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
    let ends = [first, first.plus(way)];
    // More places until rounding moves the value at neither end by more than ROUNDING, so that the
    // slope holds.
    let mut places = precision(over);
    loop {
        let written = ends.map(|value| number(value, places));
        let mut moved = ends;
        for (slot, made) in moved.iter_mut().zip(&written) {
            *slot =
                Fixed::from_object(made).map_or_else(Fixed::default, |found| found.minus(*slot));
        }
        let [nought, one] = moved;
        let held = [low, high].iter().all(|&at| {
            let off = nought.plus(at.times(one.minus(nought)));
            off.bits().saturating_abs() <= ROUNDING
        });
        if held || places >= PLACES {
            return Some(powered(over, written, power));
        }
        places = places.saturating_add(1);
    }
}

/// The fewest samples, 2^k + 1 over `given`, that meet `greys` at the ramp's points.
///
/// Else the ramp's in 8 bits where they meet their own read back there, else, for an axial or
/// radial shading, over [0 1], its `Domain` too, with whether so, else where nothing else meets
/// them; none unless smaller written than `most`, the smallest other that does (7.10.2,
/// 8.7.4.5.3).
///
/// # Errors
///
/// Those of [`holds`] but [`ErrorCode::Malformed`](crate::ErrorCode::Malformed),
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) and
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), which rule a function out:
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(super) fn fewest(
    job: &Job<'_>,
    (given, greys): ([Fixed; 2], &[u16]),
    (most, gradient): (Option<u64>, bool),
    packing: Packing,
) -> Result<Option<(Object, bool)>, PdfError> {
    let [low, high] = given;
    let mut rising = greys.to_vec();
    if high < low {
        rising.reverse();
    }
    // Written in full, so that its samples lie at the ramp's points.
    let span = Object::Array(ordered(low, high).map(|end| number(end, PLACES)).to_vec());
    let ramped = eights(span.clone(), &rising);
    let eight = written(&ramped, packing);
    let bound = eight.min(most.unwrap_or(u64::MAX));
    for power in 0..=RAMP_LAST.ilog2() {
        let pieces = 1_i64 << power;
        let tones = (0..=pieces).map(|index| between(&rising, index, pieces));
        let count = vec![Object::Integer(pieces.saturating_add(1))];
        let made = sampled(span.clone(), count, tones, 16);
        if written(&made, packing) >= bound {
            break;
        }
        if kept(holds((job, None), &made, points(given, greys)))? == Some(true) {
            return Ok(Some((made, false)));
        }
    }
    if most.is_some_and(|other| eight >= other) {
        return Ok(None);
    }
    // Each 8-bit sample in 16 bits: a domain too narrow mixes neighbours read back.
    let own: Vec<u16> = greys
        .iter()
        .map(|&tone| u16::from(byte(tone)).saturating_mul(0x101))
        .collect();
    if kept(holds((job, None), &ramped, points(given, &own)))? == Some(true) {
        return Ok(Some((ramped, false)));
    }
    // With the shading's `Domain` [0 1] too, each sample lies at its ramp point (8.7.4.5.3,
    // 8.7.4.5.4).
    if gradient {
        let unit = Object::Array(vec![Object::Integer(0), Object::Integer(1)]);
        return Ok(Some((eights(unit, greys), true)));
    }
    Ok(most.is_none().then_some((ramped, false)))
}

/// A grey function over `given` meeting `greys`, the greys at the renderer's ramp points over it.
///
/// Of an exponential end to end, straight pieces and the fewest samples, as [`fewest`] tells, the
/// smallest written as `packing` tells that does (7.10.2 to 7.10.4, 8.7.4.5.3).
///
/// # Errors
///
/// As [`smallest`] and [`fewest`]: [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded)
/// when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled),
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(super) fn fitted(
    job: &Job<'_>,
    (given, greys): ([Fixed; 2], &[u16]),
    packing: Packing,
) -> Result<Option<Object>, PdfError> {
    let [low, high] = given;
    let ends = if high < low {
        [greys.last(), greys.first()]
    } else {
        [greys.first(), greys.last()]
    }
    .map(|found| found.copied().unwrap_or_default());
    let line = exponential(ordered(low, high), ends, Object::Integer(1));
    let tried: Vec<(Object, bool)> = line
        .into_iter()
        .chain(lined(given, greys))
        .map(|made| (made, false))
        .collect();
    let [chosen, _] = smallest((job, None), (given, greys), &tried, (packing, false))?;
    let most = chosen.map(|pair| pair.0);
    let fewer = fewest(job, (given, greys), (most, false), packing)?;
    let found = || {
        let (_, index) = chosen?;
        tried.into_iter().nth(index).map(|pair| pair.0)
    };
    Ok(fewer.map(|pair| pair.0).or_else(found))
}

/// Whether the function `made` gives the grey of each of `points` at its input within
/// [`TOLERANCE`].
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a function the renderer cannot read or
/// a point it does not take, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a
/// limit or the work, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory
/// runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(super) fn holds<P, const N: usize>(
    (job, checks): (&Job<'_>, Option<&Checks>),
    made: &Object,
    points: P,
) -> Result<bool, PdfError>
where
    P: IntoIterator<Item = ([Fixed; N], i64)>,
{
    let read = match checks {
        Some(found) => found.reread(job, made)?,
        None => read(job, made)?,
    };
    let mut outputs = [Fixed::default(); VALUES];
    for (input, tone) in points {
        read.evaluate(job, &input, &mut outputs)?;
        let found = i64::from(outputs.first().copied().unwrap_or_default().unit());
        if found.saturating_sub(tone).abs() > TOLERANCE {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Exponential pieces of exponent 1 between `greys`, the greys at the renderer's ramp points over
/// `given`, stitched, each as long as [`lines`] allows.
///
/// None for one piece, more than [`LINES`] or a domain too narrow for its points to differ (7.10.3,
/// 7.10.4).
pub(super) fn lined(given: [Fixed; 2], greys: &[u16]) -> Option<Object> {
    let [low, high] = given;
    let whole = ordered(low, high);
    let [first, last] = whole.map(|end| i128::from(end.bits()));
    if last.saturating_sub(first) < i128::from(RAMP_LAST) {
        return None;
    }
    let mut rising = greys.to_vec();
    if high < low {
        rising.reverse();
    }
    let knots: Vec<(u64, i64)> = (0_u64..)
        .zip(&rising)
        .map(|(place, &tone)| (place, i64::from(tone)))
        .collect();
    let ends = lines(&knots, 0, knots.len().saturating_sub(1));
    if ends.len() > LINES.saturating_add(1) {
        return None;
    }
    let unit = [Fixed::default(), Fixed::from_i64(1)];
    let (mut functions, mut bounds, mut encode) = (Vec::new(), Vec::new(), Vec::new());
    for pair in ends.windows(2) {
        let &[from, to] = pair else {
            continue;
        };
        if !functions.is_empty() {
            let at = ramp_input(whole, i64::try_from(from).unwrap_or_default());
            bounds.push(number(at, PLACES));
        }
        let tones = [from, to].map(|index| real(rising.get(index).copied().unwrap_or_default()));
        functions.push(powered(unit, tones, Object::Integer(1)));
        encode.extend([Object::Integer(0), Object::Integer(1)]);
    }
    (functions.len() > 1).then(|| {
        Object::Dictionary(vec![
            (b"FunctionType".to_vec(), Object::Integer(3)),
            (
                b"Domain".to_vec(),
                Object::Array(whole.map(|end| number(end, PLACES)).to_vec()),
            ),
            (b"Functions".to_vec(), Object::Array(functions)),
            (b"Bounds".to_vec(), Object::Array(bounds)),
            (b"Encode".to_vec(), Object::Array(encode)),
        ])
    })
}

/// The ends, among `knots`, of straight pieces from `start` to `end` within [`TOLERANCE`] of the
/// knots they pass, each as long as it may be: the slopes those allow, as fractions, narrowed.
fn lines(knots: &[(u64, i64)], start: usize, end: usize) -> Vec<usize> {
    let mut ends = vec![start];
    let mut from = start;
    while let Some(&(origin, base)) = knots.get(from)
        && from < end
    {
        let mut to = from.saturating_add(1);
        let (mut low, mut high): (Option<[i128; 2]>, Option<[i128; 2]>) = (None, None);
        // Twice the rise, less or more the tolerance and a half, for rounding.
        let slack = i128::from(TOLERANCE).saturating_mul(2).saturating_add(1);
        while to < end {
            if let Some(&(place, found)) = knots.get(to) {
                let run = i128::from(place.saturating_sub(origin)).saturating_mul(2);
                let rise = i128::from(found.saturating_sub(base)).saturating_mul(2);
                let [least, most] = [rise.saturating_sub(slack), rise.saturating_add(slack)];
                low = Some(match low {
                    Some([over, under])
                        if over.saturating_mul(run) >= least.saturating_mul(under) =>
                    {
                        [over, under]
                    }
                    Some(_) | None => [least, run],
                });
                high = Some(match high {
                    Some([over, under])
                        if over.saturating_mul(run) <= most.saturating_mul(under) =>
                    {
                        [over, under]
                    }
                    Some(_) | None => [most, run],
                });
            }
            let Some(&(place, found)) = knots.get(to.saturating_add(1)) else {
                break;
            };
            let run = i128::from(place.saturating_sub(origin));
            let rise = i128::from(found.saturating_sub(base));
            let above = low
                .is_none_or(|[over, under]| rise.saturating_mul(under) >= over.saturating_mul(run));
            let below = high
                .is_none_or(|[over, under]| rise.saturating_mul(under) < over.saturating_mul(run));
            if !(above && below) {
                break;
            }
            to = to.saturating_add(1);
        }
        ends.push(to);
        from = to;
    }
    ends
}

/// `value` as a number, to `places` after the point.
pub(super) fn number(value: Fixed, places: u32) -> Object {
    let scale = 10_i128.saturating_pow(places);
    let units = rounded(value, places);
    let whole = units.checked_div(scale).unwrap_or(0);
    let part = units.checked_rem(scale).unwrap_or(0);
    if part == 0 {
        return Object::Integer(i64::try_from(whole).unwrap_or_default());
    }
    let sign = if units < 0 { "-" } else { "" };
    let width = usize::try_from(places).unwrap_or_default();
    let text = format!(
        "{sign}{}.{:0width$}",
        whole.unsigned_abs(),
        part.unsigned_abs()
    );
    Object::Real(text.trim_end_matches('0').parse().unwrap_or_default())
}

/// The renderer's ramp points over `given` with `greys`, the grey at each, every sixteenth first so
/// that a miss shows soon (8.7.4.5.3).
fn points(given: [Fixed; 2], greys: &[u16]) -> impl Iterator<Item = ([Fixed; 1], i64)> + '_ {
    let rest = (0..=RAMP_LAST).filter(|step| step & 15 != 0);
    (0..=RAMP_LAST).step_by(16).chain(rest).map(move |step| {
        let at = usize::try_from(step)
            .ok()
            .and_then(|index| greys.get(index));
        (
            [ramp_input(given, step)],
            i64::from(at.copied().unwrap_or_default()),
        )
    })
}

/// The exponential function over `over` of exponent `power` from `ends`' first to their second,
/// `C0` and `C1` (7.10.3).
pub(super) fn powered(over: [Fixed; 2], ends: [Object; 2], power: Object) -> Object {
    let places = precision(over);
    let [first, last] = ends;
    Object::Dictionary(vec![
        (b"FunctionType".to_vec(), Object::Integer(2)),
        (
            b"Domain".to_vec(),
            Object::Array(over.map(|end| number(end, places)).to_vec()),
        ),
        (b"C0".to_vec(), Object::Array(vec![first])),
        (b"C1".to_vec(), Object::Array(vec![last])),
        (b"N".to_vec(), power),
    ])
}

/// The places after the point numbers over `domain` are written to: millionths, or more, to
/// [`PLACES`], so that its span takes [`STEPS`] steps of the last (7.3.3).
pub(super) fn precision([low, high]: [Fixed; 2]) -> u32 {
    let span = i128::from(high.bits())
        .saturating_sub(i128::from(low.bits()))
        .saturating_abs();
    let mut places = MILLIONTHS;
    // Steps of the last place: the span, in 32 fraction bits, times its scale.
    while places < PLACES
        && span.saturating_mul(10_i128.saturating_pow(places))
            < STEPS.saturating_mul(1_i128 << 32_u32)
    {
        places = places.saturating_add(1);
    }
    places
}

/// `tone` in `bits`, rounded, and how far that is from it in 16-bit units.
pub(super) fn quantized(tone: u16, bits: u32) -> (u64, i64) {
    let top = (1_i128 << bits).saturating_sub(1);
    let level = quotient(i128::from(tone).saturating_mul(top), 0xFFFF).unwrap_or(0);
    let back = quotient(level.saturating_mul(0xFFFF), top).unwrap_or(0);
    (
        u64::try_from(level).unwrap_or_default(),
        i64::try_from(back.saturating_sub(i128::from(tone)).abs()).unwrap_or(i64::MAX),
    )
}

/// `value` in steps of the last of `places` after the point, rounded.
fn rounded(value: Fixed, places: u32) -> i128 {
    let bits = i128::from(value.bits());
    quotient(
        bits.saturating_mul(10_i128.saturating_pow(places)),
        1_i128 << 32_u32,
    )
    .unwrap_or(0)
}

/// Of `tried`, each with whether alike for each shading sharing its function, the smallest written
/// as `packing` tells that holds at the renderer's ramp points over `given`.
///
/// `greys` the greys there, and, where `shared`, the smallest alike that does: each its bytes and
/// index.
///
/// # Errors
///
/// Those of [`holds`] but [`ErrorCode::Malformed`](crate::ErrorCode::Malformed),
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) and
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), which rule a function out:
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(super) fn smallest(
    (job, checks): (&Job<'_>, Option<&Checks>),
    (given, greys): ([Fixed; 2], &[u16]),
    tried: &[(Object, bool)],
    (packing, shared): (Packing, bool),
) -> Result<[Option<(u64, usize)>; 2], PdfError> {
    let mut order: Vec<(u64, usize)> = tried
        .iter()
        .enumerate()
        .map(|(index, found)| (written(&found.0, packing), index))
        .collect();
    order.sort_unstable();
    let (mut best, mut alike) = (None, None);
    for &(bytes, index) in &order {
        if best.is_some() && (alike.is_some() || !shared) {
            break;
        }
        let Some(&(ref made, same)) = tried.get(index) else {
            continue;
        };
        if best.is_some() && !same {
            continue;
        }
        // One the room or work left cannot check is not taken.
        if kept(holds((job, checks), made, points(given, greys)))? == Some(true) {
            best = best.or(Some((bytes, index)));
            if same {
                alike = alike.or(Some((bytes, index)));
            }
        }
    }
    Ok([best, alike])
}
