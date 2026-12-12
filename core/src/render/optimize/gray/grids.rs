//! Grey functions of two inputs sampled on a grid, made as fine along each side as the greys mixed
//! need to hold.
//!
//! Also those of one input refined from a sampled function's grid (ISO 32000-2:2020, 7.10.2,
//! 8.7.4.5.2).

use crate::overlay::{Dictionary, Object};
use crate::render::allocate;
use crate::render::colour::{Intent, Space};
use crate::render::data::{self, Resolved};
use crate::render::fixed::Fixed;
use crate::render::function::{self, Function};
use crate::render::job::Job;
use crate::render::optimize::gray::budget::{Checking, Checks, checked};
use crate::render::optimize::gray::fitting::{Fit, at, holds, number, precision, quantized};
use crate::render::optimize::gray::readable;
use crate::render::optimize::gray::shade::{
    Greying, PLACES, PROGRAMMED, TOLERANCE, ordered, sampled, tone, typed, within,
};
use crate::render::optimize::kept;
use crate::render::shading::{RAMP_LAST, fits};
use crate::writer::size;
use crate::{ErrorCode, PdfError};

/// The pieces along each side of the grid a cheap program of two inputs in `DeviceCMYK`, which may
/// fail, is sampled from and checked on.
const CHECKS: u32 = 64;

/// The most samples a grid of a function of two inputs takes.
pub(super) const GRID: u64 = 0x8_0000;

/// A grid of greys half as fine as another along a side, and that side.
type Halved<'grid> = (&'grid [u16], usize);

/// A grid over a domain: that domain, its pieces along each side and the domain as written.
type Lattice = ([[Fixed; 2]; 2], [u32; 2], Object);

/// Along each side of a grid, how far mixing it misses one twice as fine there past [`TOLERANCE`],
/// summed, and that grid.
type Sides = [Option<(u64, Vec<u16>)>; 2];

/// A grid of greys kept for the next step, as [`Halved`] tells it, where one is.
type Spare = Option<(Vec<u16>, usize)>;

/// A grid of greys: its pieces along each side, and its greys row by row.
type Tones = ([u32; 2], Vec<u16>);

/// `pieces` with side `axis` twice as many.
fn doubled(pieces: [u32; 2], axis: usize) -> [u32; 2] {
    let mut more = pieces;
    if let Some(side) = more.get_mut(axis) {
        *side = side.saturating_mul(2);
    }
    more
}

/// How far `coarse`, a grid of `pieces` along each side, mixed between its samples along side
/// `axis`, misses the samples of `fine`, twice as fine along it, past [`TOLERANCE`], summed (7.10.2).
fn excess(coarse: &[u16], fine: &[u16], pieces: [u32; 2], axis: usize) -> u64 {
    let columns = pieces.first().map_or(usize::MAX, |&side| {
        usize::try_from(side)
            .unwrap_or(usize::MAX)
            .saturating_add(1)
    });
    // A row of `coarse`, empty past its end.
    let line = |row: usize| -> &[u16] {
        coarse
            .get(row.saturating_mul(columns)..)
            .unwrap_or_default()
    };
    let get = |samples: &[u16], column: usize| {
        i64::from(samples.get(column).copied().unwrap_or_default())
    };
    let across = axis == 0;
    let width = if across {
        columns.saturating_mul(2).saturating_sub(1)
    } else {
        columns
    };
    let mut sum = 0_u64;
    for (row, tones) in fine.chunks(width.max(1)).enumerate() {
        let (upper, lower) = if across {
            (line(row), line(row))
        } else {
            (line(row >> 1_u32), line(row.div_ceil(2)))
        };
        for (column, &tone) in tones.iter().enumerate() {
            let [first, second] = if across {
                [get(upper, column >> 1_u32), get(lower, column.div_ceil(2))]
            } else {
                [get(upper, column), get(lower, column)]
            };
            let mixed = first.saturating_add(second).saturating_add(1) >> 1_u32;
            let off = i64::from(tone).saturating_sub(mixed).abs();
            sum = sum.saturating_add(u64::try_from(off.saturating_sub(TOLERANCE)).unwrap_or(0));
        }
    }
    sum
}

/// The greys in `space` with `intent` of `source`, a sampled function of one input mixing its
/// samples linearly, at its samples and evenly between them.
///
/// Each piece in 2^k, k from 0, as many as a ramp's at most: for each k, samples over its own
/// `Domain` and `Encode` in 16 bits, and in the fewest bits that meet the greys within
/// [`TOLERANCE`] where fewer; none for another function (7.10.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
/// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
/// [`ErrorCode::StaleHandle`] as progress is checked.
pub(super) fn grid(
    job: &Job<'_>,
    source: &Resolved,
    (space, intent): (&Space, Intent),
) -> Result<Option<Vec<Object>>, PdfError> {
    let owner = source.value();
    let Some(linear) = linear(job, owner)? else {
        return Ok(None);
    };
    let Object::Stream(ref listed, ref stored) = *owner else {
        return Ok(None);
    };
    if !linear || data::numbers::<2>(job, owner, b"Domain")?.is_none() {
        return Ok(None);
    }
    let &[size] = function::numbers(job, owner, b"Size")?.as_slice() else {
        return Ok(None);
    };
    let count = size.floor();
    if !(2..=RAMP_LAST.saturating_add(1)).contains(&count) {
        return Ok(None);
    }
    let last = count.saturating_sub(1);
    // Each piece in 2^most, within a ramp's points.
    let most = RAMP_LAST.checked_div(last).map_or(0, |parts| parts.ilog2());
    let pieces = u64::try_from(last).unwrap_or_default() << most;
    // Read between its samples themselves: its `Domain` that of its samples, its `Encode`
    // dropped (7.10.2).
    let mut own: Dictionary = listed
        .iter()
        .filter(|pair| !matches!(pair.0.as_slice(), b"Domain" | b"Encode"))
        .cloned()
        .collect();
    own.push((
        b"Domain".to_vec(),
        Object::Array(vec![Object::Integer(0), Object::Integer(last)]),
    ));
    let copy = data::made(job, Object::Stream(own, stored.clone()), None);
    // One the room left cannot read is not taken.
    let Some(samples) = kept(copy.and_then(|found| Function::read(job, &found)))? else {
        return Ok(None);
    };
    let span = [Fixed::default(), Fixed::from_i64(last)];
    let mut finest = Vec::new();
    for step in 0..=pieces {
        let input = at(span, step, pieces);
        finest.push(tone(job, (&samples, space, intent), &[input])?);
    }
    let domain = data::entry(job, owner, b"Domain")?.value().clone();
    let encode = data::numbers::<2>(job, owner, b"Encode")?;
    let mut made = Vec::new();
    for power in 0..=most {
        let apart = 1_usize << most.saturating_sub(power);
        let tones: Vec<u16> = finest.iter().step_by(apart).copied().collect();
        let sides = vec![Object::Integer((last << power).saturating_add(1))];
        let fewest = [1, 2, 4, 8].into_iter().find(|&bits| {
            tones
                .iter()
                .all(|&tone| quantized(tone, bits).1 <= TOLERANCE)
        });
        for bits in fewest.into_iter().chain([16]) {
            let mut found = sampled(domain.clone(), sides.clone(), tones.iter().copied(), bits);
            if let Object::Stream(ref mut entries, _) = found
                && let Some(ends) = encode
            {
                let scaled = ends.map(|end| {
                    number(
                        Fixed::from_bits(end.bits().saturating_mul(1 << power)),
                        PLACES,
                    )
                });
                entries.push((b"Encode".to_vec(), Object::Array(scaled.to_vec())));
            }
            made.push(found);
        }
    }
    Ok(Some(made))
}

/// The grey of `function` in `space` with `intent` for the type 1 shading `owner`.
///
/// A program where `greying` makes one in `DeviceRGB`, or in `DeviceCMYK` where
/// [`total`](super::shade::total) finds it never fails, else as [`refined`] samples it from the
/// grid of a sampled function, [`lattice`], or from one piece over the shading's `Domain`; one in
/// `DeviceCMYK` that may fail where it gives the greys sampled, beside a costly one sampled within
/// the work `checking` has left, past which it is taken (7.10.2, 7.10.5, 8.7.4.5.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
/// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
/// [`ErrorCode::StaleHandle`] as progress is checked.
pub(super) fn gridded(
    job: &Job<'_>,
    (function, space, intent): (&Resolved, &Space, Intent),
    owner: &Object,
    (greying, judged): (Option<Greying>, bool),
    checking: Checking<'_>,
) -> Result<Option<Fit>, PdfError> {
    // One that cannot be read stays.
    let parsed = kept(checking.read(job, function))?;
    let Some(read) = parsed.filter(|each| fits(each, 2, space)) else {
        return Ok(None);
    };
    if judged && !job.objects.strict() {
        return Ok(Some(Fit::judged()));
    }
    // Unchecked: one in `DeviceCMYK` only where it never fails, as where it fails its grey is not 0;
    // none in `CalRGB`, which costs a render more than the source (7.10.5).
    let program = match greying {
        Some(ref found @ (Greying::Cmyk | Greying::Rgb)) => {
            kept(checking.programmed(job, function, found))?.flatten()
        }
        Some(Greying::Calibrated(_)) | None => None,
    };
    let taken = |made: Object| {
        Some(Fit {
            alike: true,
            made,
            unit: false,
        })
    };
    // Another, in `DeviceCMYK`, where it gives the greys sampled, and whether costly.
    let checking_program = match program {
        Some((made, _, exact)) if exact || matches!(greying, Some(Greying::Rgb)) => {
            return Ok(taken(made));
        }
        Some((made, bytes, _)) => Some((made, bytes > PROGRAMMED)),
        None => None,
    };
    let drawn = (&*read, space, intent);
    let (none, one) = (Fixed::default(), Fixed::from_i64(1));
    let [left, right, bottom, top] =
        data::numbers(job, owner, b"Domain")?.unwrap_or([none, one, none, one]);
    // Sampled low to high: a function's domain may not run backwards (7.10.1).
    let whole = [ordered(left, right), ordered(bottom, top)];
    let (alike, (domain, start, ends)) = readable(lattice(job, function))?
        .flatten()
        .filter(|found| within(job, found.1, 0))
        .map_or_else(
            || {
                let ends = whole
                    .iter()
                    .flat_map(|&pair| pair.map(|end| number(end, precision(pair))))
                    .collect();
                (false, (whole, [1, 1], Object::Array(ends)))
            },
            |found| (true, found),
        );
    // A cheap program that may fail is sampled from a grid of [`CHECKS`] pieces a side, so that it
    // is checked there too.
    let first = if matches!(checking_program, Some((_, false))) {
        [CHECKS; 2]
    } else {
        start
    };
    let sample = || -> Result<(Tones, bool), PdfError> {
        // Where that grid does not fit, from `start`: limits first.
        let found = match refined(job, drawn, domain, first) {
            Err(error) if error.code() == ErrorCode::LimitExceeded && first != start => {
                refined(job, drawn, domain, start)?
            }
            other => other?,
        };
        let held = match checking_program {
            Some((ref made, _)) => {
                kept(matched((job, checking), made, domain, &found))? == Some(true)
            }
            None => false,
        };
        Ok((found, held))
    };
    // Beside a costly program, sampled within the work `checking` has left; past it, the program.
    let ((pieces, tones), held) = match checking_program {
        Some((ref made, true)) => match kept(checked(job, checking, sample))? {
            Some(found) => found,
            None => return Ok(taken(made.clone())),
        },
        Some((_, false)) | None => sample()?,
    };
    if held && let Some((made, _)) = checking_program {
        return Ok(taken(made));
    }
    let sides = pieces
        .map(|side| Object::Integer(i64::from(side).saturating_add(1)))
        .to_vec();
    Ok(Some(Fit {
        alike,
        made: sampled(ends, sides, tones, 16),
        unit: false,
    }))
}

/// The grid of `source`, a sampled function of two inputs mixing its samples linearly over its own
/// `Domain`.
///
/// That `Domain`, its pieces along each side and its `Domain` as given; none for another function
/// (7.10.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
/// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
/// [`ErrorCode::StaleHandle`] as progress is checked.
fn lattice(job: &Job<'_>, source: &Resolved) -> Result<Option<Lattice>, PdfError> {
    let owner = source.value();
    let Some(linear) = linear(job, owner)? else {
        return Ok(None);
    };
    let encoded = !matches!(*data::entry(job, owner, b"Encode")?.value(), Object::Null);
    if !linear || encoded || !matches!(*owner, Object::Stream(..)) {
        return Ok(None);
    }
    let Some([left, right, bottom, top]) = data::numbers(job, owner, b"Domain")? else {
        return Ok(None);
    };
    let &[columns, rows] = function::numbers(job, owner, b"Size")?.as_slice() else {
        return Ok(None);
    };
    let sides = [columns, rows].map(|side| {
        u32::try_from(side.floor().saturating_sub(1))
            .ok()
            .filter(|&found| found > 0)
    });
    let [Some(across), Some(down)] = sides else {
        return Ok(None);
    };
    let given = data::entry(job, owner, b"Domain")?.value().clone();
    Ok(Some((
        [[left, right], [bottom, top]],
        [across, down],
        given,
    )))
}

/// Whether the sampled function `owner` mixes its samples linearly; none for another function
/// (7.10.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read,
/// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::Cancelled`] or
/// [`ErrorCode::StaleHandle`] as progress is checked.
fn linear(job: &Job<'_>, owner: &Object) -> Result<Option<bool>, PdfError> {
    if !typed(job, owner, 0)? {
        return Ok(None);
    }
    let order = data::entry(job, owner, b"Order")?;
    Ok(Some(matches!(
        *order.value(),
        Object::Integer(1) | Object::Null
    )))
}

/// Whether `made`, a function of two inputs, gives each of the greys of a grid, as [`Tones`] tells,
/// over `domain`, within [`TOLERANCE`].
///
/// # Errors
///
/// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for what cannot be read or fails,
/// [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as progress is checked.
fn matched(
    (job, checks): (&Job<'_>, &Checks),
    made: &Object,
    [across, down]: [[Fixed; 2]; 2],
    &(pieces, ref tones): &Tones,
) -> Result<bool, PdfError> {
    let [columns, rows] = pieces.map(u64::from);
    let inputs = (0..=rows).flat_map(|row| {
        (0..=columns).map(move |column| [at(across, column, columns), at(down, row, rows)])
    });
    holds(
        (job, Some(checks)),
        made,
        inputs.zip(tones.iter().map(|&tone| i64::from(tone))),
    )
}

/// Along each side of the grid `coarse`, how far mixing it misses the grid twice as fine along that
/// side, and that grid; and the most work a grey took, at least `each`.
///
/// `coarse` has `pieces` along each side over `domain` of the greys of `drawn`, a function of two
/// inputs, its space and intent; the miss is as [`excess`] tells, the grid none where [`tones`]
/// allows none. The greys of `spare`, the grid twice as
/// fine along the other side that the step before made along a side and left, are copied too; held,
/// it gives way where a grid does not fit beside it, so that none fits less than without it (7.10.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] where the function fails, [`ErrorCode::LimitExceeded`] past the work,
/// [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] or
/// [`ErrorCode::StaleHandle`] as progress is checked.
fn missed(
    job: &Job<'_>,
    drawn: (&Function, &Space, Intent),
    domain: [[Fixed; 2]; 2],
    (pieces, coarse, each): ([u32; 2], &[u16], u64),
    spare: &mut Spare,
) -> Result<(Sides, u64), PdfError> {
    let mut most = each;
    let mut found = [None, None];
    for (axis, slot) in found.iter_mut().enumerate() {
        let more = doubled(pieces, axis);
        let mut made = None;
        for kept in [true, false] {
            // Refused for room beside the spare: freed, and tried again without it.
            if !kept && (!within(job, more, most) || spare.take().is_none()) {
                break;
            }
            let left = spare
                .as_ref()
                .map(|&(ref grid, side)| (grid.as_slice(), side));
            let held = size(coarse.len())
                .saturating_add(left.map_or(0, |other| size(other.0.len())))
                .saturating_mul(2);
            let known = [Some((coarse, axis)), left.filter(|other| other.1 != axis)];
            made = tones(job, drawn, domain, (more, most, held), known)?;
            if made.is_some() {
                break;
            }
        }
        if let Some((fine, took)) = made {
            most = took;
            *slot = Some((excess(coarse, &fine, pieces, axis), fine));
        }
    }
    Ok((found, most))
}

/// The pieces along each side of a grid over `domain` of the greys of `drawn`, a function of two
/// inputs, its space and intent, and those greys row by row.
///
/// From `start`, doubled, one side at a time, along the side where mixing them misses the grid
/// twice as fine along it most for each of its samples, past [`TOLERANCE`], as far as [`tones`]
/// allows (7.10.2).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] where the grid at `start` does not fit or past the work,
/// [`ErrorCode::Malformed`] where the function fails, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Cancelled`] or [`ErrorCode::StaleHandle`] as progress is checked.
fn refined(
    job: &Job<'_>,
    drawn: (&Function, &Space, Intent),
    domain: [[Fixed; 2]; 2],
    start: [u32; 2],
) -> Result<Tones, PdfError> {
    let mut pieces = start;
    let (mut coarse, mut each) =
        tones(job, drawn, domain, (pieces, 0, 0), [None, None])?.ok_or_else(|| job.limit())?;
    // The grid twice as fine along the side not doubled, and the side doubled.
    let mut spare: Spare = None;
    loop {
        let (sides, most) = missed(job, drawn, domain, (pieces, &coarse, each), &mut spare)?;
        each = most;
        // Each side's miss for each sample, as a fraction: its sum over its samples.
        let shares = sides.each_ref().map(|side| {
            side.as_ref()
                .filter(|found| found.0 > 0)
                .map(|found| (u128::from(found.0), u128::from(size(found.1.len()))))
        });
        let down = match shares {
            [None, None] => return Ok((pieces, coarse)),
            [Some(_), None] => false,
            [None, Some(_)] => true,
            [Some((one, many)), Some((other, more))] => {
                other.saturating_mul(many) > one.saturating_mul(more)
            }
        };
        let axis = usize::from(down);
        let [across, along] = sides;
        let (chosen, other) = if down {
            (along, across)
        } else {
            (across, along)
        };
        let Some((_, fine)) = chosen else {
            return Ok((pieces, coarse));
        };
        spare = other.map(|(_, grid)| (grid, axis));
        (pieces, coarse) = (doubled(pieces, axis), fine);
    }
}

/// The greys of `drawn`, a function of two inputs, its space and intent, on a grid of `pieces`
/// along each side over `domain`, row by row.
///
/// Those of `known`, grids each half as fine along a side, copied; and the most work one took, at
/// least `each`; none past [`GRID`] samples, half the work
/// left at `each` a grey, or the room beside `held` bytes.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] where the function fails, [`ErrorCode::LimitExceeded`] past the work,
/// [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] or
/// [`ErrorCode::StaleHandle`] as progress is checked.
fn tones(
    job: &Job<'_>,
    drawn: (&Function, &Space, Intent),
    [across, down]: [[Fixed; 2]; 2],
    (pieces, each, held): ([u32; 2], u64, u64),
    known: [Option<Halved<'_>>; 2],
) -> Result<Option<(Vec<u16>, u64)>, PdfError> {
    let [columns, rows] = pieces.map(u64::from);
    let count = columns
        .saturating_add(1)
        .saturating_mul(rows.saturating_add(1));
    if !within(job, pieces, each) {
        return Ok(None);
    }
    if let Err(error) = job.fits(count.saturating_mul(2).saturating_add(held)) {
        if error.code() == ErrorCode::LimitExceeded {
            return Ok(None);
        }
        return Err(error);
    }
    let before = job.work.get();
    let mut found = Vec::new();
    allocate::reserve(
        &mut found,
        usize::try_from(count).unwrap_or_default(),
        job.objects.operation(),
    )?;
    let mut read = 0_u64;
    let width = usize::try_from(columns).unwrap_or(usize::MAX);
    for row in 0..=rows {
        // Of each grid half as fine, the greys of this row it has, and whether only every other
        // column's: none where it has none.
        let lines = known.map(|grid| {
            let (coarse, axis) = grid?;
            let (line, wide, halved) = if axis == 0 {
                (row, columns >> 1_u32, true)
            } else if row & 1 == 0 {
                (row >> 1_u32, columns, false)
            } else {
                return None;
            };
            let start = line.saturating_mul(wide.saturating_add(1));
            Some((coarse.get(usize::try_from(start).ok()?..)?, halved))
        });
        // The whole row, where the first grid has it.
        if let [Some((line, false)), _] = lines
            && let Some(whole) = line.get(..=width)
        {
            found.extend_from_slice(whole);
            continue;
        }
        let input = at(down, row, rows);
        for (column, place) in (0..=columns).zip(0_usize..) {
            let copied = lines.iter().flatten().find_map(|&(line, halved)| {
                if halved {
                    (place & 1 == 0)
                        .then(|| line.get(place >> 1_u32))
                        .flatten()
                        .copied()
                } else {
                    line.get(place).copied()
                }
            });
            if let Some(tone) = copied {
                found.push(tone);
                continue;
            }
            found.push(tone(job, drawn, &[at(across, column, columns), input])?);
            read = read.saturating_add(1);
        }
    }
    let spent = before.saturating_sub(job.work.get());
    let took = spent.checked_div(read).unwrap_or_default();
    Ok(Some((found, each.max(took))))
}
