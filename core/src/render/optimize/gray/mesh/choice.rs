//! How a mesh's colours are written grey.
//!
//! Surveyed as greys mixed against colours mixed, refined by cuts or halves where they bend, and
//! settled on the smallest way that holds (ISO 32000-2:2020, 8.7.4.5.5 to 8.7.4.5.8).

use crate::overlay::Object;
use crate::render::function::VALUES;
use crate::render::optimize::gray::mesh::{
    Checked, Mesh, Stop, Survey, Way, beyond, packed, ramped, straight, strictly, within,
};
use crate::render::optimize::gray::readable;
use crate::render::optimize::gray::shade::{Checks, Packing, granted, written};
use crate::render::optimize::kept;
use crate::render::optimize::resample::smaller;
use crate::render::shading::top;
use crate::writer::{Rewrite, measure, since};
use crate::{ErrorCode, PdfError};

/// A mesh written along a line: its function, way, length, whether deflated, range and bits, and
/// length with the function.
type Lined = (Object, Way, u64, bool, [[u32; 2]; 2], u64);

/// Whether the greys [`ramped`] reads of `made` along `line`, held in `held`, are not
/// [`straight`]; as `ramps` tells where the last check read alike, which it then tells of this
/// one.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Io`], [`ErrorCode::Cancelled`],
/// [`ErrorCode::StaleHandle`], as [`ramped`].
fn bent(
    made: &Mesh<'_>,
    line: &([i64; VALUES], [i64; VALUES], usize),
    (held, ramps): (&mut Option<Vec<u16>>, &Checked),
) -> Result<bool, PdfError> {
    let key = match made.drawn(|job, _space| made.keyed(job, *line)) {
        Err(error) if error.code() == ErrorCode::LimitExceeded => None,
        other => readable(other)?,
    };
    if let (Some(found), Some((last, bends))) = (key, ramps.get())
        && found == last
    {
        return Ok(bends);
    }
    *held = ramped(made, line)?;
    let Some(ref greys) = *held else {
        return Ok(false);
    };
    let bends = !straight(greys);
    if let Some(found) = key {
        ramps.set(Some((found, bends)));
    }
    Ok(bends)
}

/// [`settled`] of `made`, written by `run`.
///
/// Past the work `checks` has left to convert, settled as the greys [`Mesh::anchors`] tell, which
/// it then writes only where converting its own colours takes, or at the grid's work for each would
/// take, more than the work `tries` has left, or a job's; none where it cannot be read.
///
/// # Errors
///
/// As [`packed`]: [`ErrorCode::Malformed`] for damaged data under strict,
/// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`], [`ErrorCode::Io`],
/// [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(super) fn chosen(
    run: &Rewrite<'_>,
    made: &mut Mesh<'_>,
    (ramps, [checks, tries]): (&Checked, [&Checks; 2]),
) -> Result<Option<(Option<Object>, u64)>, PdfError> {
    let Some(initial) = surveyed(run, made, checks)? else {
        return Ok(None);
    };
    if initial.stop != Some(Stop::Past) {
        return settled(run, made, initial, (ramps, checks));
    }
    let gridded = made.drawn(|job, space| granted(job, || made.anchored(job, space, &initial)));
    let Some(grid) = readable(gridded)? else {
        return Ok(None);
    };
    made.anchors = Some(grid);
    let Some(again) = surveyed(run, made, checks)? else {
        return Ok(None);
    };
    let colours = again.colours;
    let settles = settled(run, made, again, (ramps, checks))?;
    let Some((None, _length)) = settles else {
        return Ok(settles);
    };
    let anchors = made.anchors.take();
    // Its colours, each at the work the grid's took.
    let cost = anchors.as_ref().map_or(0, |held| {
        let points = u64::try_from(held.tones.len()).unwrap_or(u64::MAX);
        let all = u128::from(held.work).saturating_mul(u128::from(colours));
        u64::try_from(all.checked_div(u128::from(points)).unwrap_or(0)).unwrap_or(u64::MAX)
    });
    let fits = if tries.holds(cost) {
        readable(made.drawn(|job, space| made.convertible(job, space, tries)))?.flatten()
    } else {
        None
    };
    let own = if fits.is_some() {
        match packed(run, made) {
            Err(error) if error.code() == ErrorCode::LimitExceeded => None,
            other => Some(other?),
        }
    } else {
        None
    };
    let length = if let Some(length) = own {
        length
    } else {
        made.anchors = anchors;
        packed(run, made)?
    };
    Ok(length.map(|bytes| (None, bytes)))
}

/// `survey` of `made`, or, where they hold better so, a survey refined.
///
/// As then [`Mesh::cuts`] or [`Mesh::halving`] tell: the survey of its triangles cut where their
/// greys bend, or of its patches split in halves only, along u or else v, where none shares an edge
/// along one as one along the other, or of one that may fold, its colours as [`Mesh::projection`]
/// moves them, within the work `checks` has left (8.7.4.5.5, 8.7.4.5.7).
///
/// # Errors
///
/// As [`surveyed`]: [`ErrorCode::Malformed`] for damaged data under strict,
/// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Io`], [`ErrorCode::Cancelled`],
/// [`ErrorCode::StaleHandle`].
fn refined(
    run: &Rewrite<'_>,
    made: &mut Mesh<'_>,
    survey: Survey,
    checks: &Checks,
) -> Result<Survey, PdfError> {
    let again = |mesh: &Mesh<'_>| {
        let found = surveyed(run, mesh, checks)?;
        Ok(found.filter(|got| got.missed && got.stop.is_none()))
    };
    if !survey.off {
        return Ok(survey);
    }
    if made.layout.kind < 6 {
        // Cut where a split misses by more than two steps, or where at its checks it misses
        // nowhere, as bends may lie between them.
        if survey.missed && survey.stop != Some(Stop::Astray) {
            return Ok(survey);
        }
        made.cuts = match made.drawn(|job, space| made.cut(job, space, (&survey, checks))) {
            Err(error) if error.code() == ErrorCode::LimitExceeded => Vec::new(),
            other => readable(other)?.unwrap_or_default(),
        };
        if !made.cuts.is_empty()
            && let Some(found) = again(made)?
        {
            return Ok(found);
        }
        made.cuts.clear();
    } else if survey.missed {
        if survey.folded {
            // One that may fold, of a grey one place along a line carries, stays whole; else it
            // splits in quarters.
            made.projection = match made.drawn(|job, _space| made.projected(job)) {
                Err(error) if error.code() == ErrorCode::LimitExceeded => None,
                other => readable(other)?.flatten(),
            };
            if made.projection.is_some() {
                let found = match made.drawn(|job, space| made.surveyed(job, space, checks)) {
                    Err(error) if error.code() == ErrorCode::LimitExceeded => None,
                    other => readable(strictly(run.objects, other)?)?,
                };
                if let Some(lined) = found.filter(|on| !on.off && on.stop != Some(Stop::Past)) {
                    return Ok(lined);
                }
            }
            made.projection = None;
        } else if survey.shared & 0b1010 == 0 {
            // None shares an edge along u of the one before as one along v, nor the reverse.
            for axis in 0..2 {
                made.halving = Some(axis);
                if let Some(found) = again(made)? {
                    return Ok(found);
                }
            }
            made.halving = None;
        } else {
            // Its patches split in quarters, as each edge splits as its neighbour's does.
        }
    } else {
        // Its greys mixed meet.
    }
    Ok(survey)
}

/// Chooses how `made`, written by `run`, writes its colours, of `initial`, as [`Way`] tells,
/// deflated where smaller from PDF 1.2.
///
/// Where greys mixed miss, or the ramp along the line the colours lie on is not [`straight`], the
/// smaller as written of that line, with its grey function, and, where they miss, a split that
/// holds, else either, else, as past the work of a job, each its grey; that function and the
/// length; none where it cannot be read (7.4.4).
///
/// # Errors
///
/// As [`packed`]: [`ErrorCode::Malformed`] for damaged data under strict,
/// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`], [`ErrorCode::Io`],
/// [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn settled(
    run: &Rewrite<'_>,
    made: &mut Mesh<'_>,
    initial: Survey,
    (ramps, checks): (&Checked, &Checks),
) -> Result<Option<(Option<Object>, u64)>, PdfError> {
    let survey = refined(run, made, initial, checks)?;
    let packing = Packing::of(run);
    // Its function, way, length, whether deflated, range and length with the function.
    let mut lined: Option<Lined> = None;
    if let Some((first, next)) = survey.line() {
        let axis = made.axis(&first, &next);
        let used = survey.range(axis);
        let whole = [0, top(made.layout.component)];
        let line = (first, next, axis);
        // Where greys mixed meet at the checks, per vertex while the ramp over the values used
        // lies straight, as between them a render converts each pixel.
        made.range = used;
        let mut held = None;
        let bends = survey.missed || !made.affine(line) && bent(made, &line, (&mut held, ramps))?;
        // Over its whole `Decode` or the values used, the smaller as written.
        for range in [Some(whole), (used != whole).then_some(used)]
            .into_iter()
            .flatten()
            .filter(|_range| bends)
        {
            made.range = range;
            let mut greys = if range == used { held.take() } else { None };
            if greys.is_none() {
                greys = ramped(made, &line)?;
            }
            let Some(read) = greys else {
                continue;
            };
            let fit = match made.drawn(|job, _space| made.line(job, (&read, axis), (packing, used)))
            {
                Err(error) if error.code() == ErrorCode::LimitExceeded => None,
                other => readable(other)?.flatten(),
            };
            if let Some(function) = fit {
                made.way = Way::Line(axis);
                if let Some(length) = packed(run, made)? {
                    let total = length.saturating_add(written(&function, packing));
                    if lined.as_ref().is_none_or(|found| total < found.5) {
                        let laid = [range, made.bits];
                        lined = Some((function, made.way, length, made.flate, laid, total));
                    }
                }
            }
        }
    }
    // One whose colours [`Mesh::projection`] moves stays whole, as split its parts may paint out
    // of order (8.7.4.5.7).
    if made.projection.is_none() && survey.missed && (lined.is_none() || survey.stop.is_none()) {
        made.beyond = beyond(&survey, made.layout.coordinate);
        let least = if lined.is_some() { survey.depth } else { 0 };
        let limit = run.objects.decoded_limit();
        if made.stretched().is_some()
            && let Some(length) = split(run, made, (least, survey.depth, survey.count), limit)?
            && lined.as_ref().is_none_or(|found| length < found.5)
        {
            return Ok(Some((None, length)));
        }
        made.beyond = [[0; 2]; 2];
    }
    if let Some((function, way, length, flate, [range, bits], _)) = lined {
        (made.way, made.flate, made.range, made.bits) = (way, flate, range, bits);
        return Ok(Some((Some(function), length)));
    }
    made.way = Way::Each;
    Ok(packed(run, made)?.map(|length| (None, length)))
}

/// Splits each of the `count` parts of `made`, its triangles cut as [`Mesh::cuts`] tell, `depth`
/// times, or fewer, down to `least`.
///
/// The most within [`POINTS`](super::POINTS) whose data, plain, is within the work of a job and
/// `limit`: its length as `run` writes it, as [`measured`](super::measured) tells; none, it
/// unsplit, where none is.
///
/// # Errors
///
/// Writing it, [`ErrorCode::Malformed`] for damaged data under strict,
/// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Io`], [`ErrorCode::Cancelled`],
/// [`ErrorCode::StaleHandle`].
fn split(
    run: &Rewrite<'_>,
    made: &mut Mesh<'_>,
    (least, depth, count): (u32, u32, u64),
    limit: u64,
) -> Result<Option<u64>, PdfError> {
    // Cut, it may be written unsplit.
    let fewest = u32::from(made.cuts.is_empty());
    for times in (least.max(fewest)..=depth).rev() {
        if !within(count, made.points(), (times, made.per())) {
            continue;
        }
        made.way = Way::Split(times);
        made.flate = since(run.version, 2);
        let measured = strictly(made.objects, measure(&*made))?;
        let plain = made.plain.get();
        if let Some(length) = kept(measured)?.filter(|_length| plain <= limit) {
            made.bits = [made.layout.coordinate, made.along()];
            made.flate = made.flate && smaller(plain, length);
            return Ok(Some(if made.flate { length } else { plain }));
        }
    }
    made.way = Way::Each;
    Ok(None)
}

/// What [`Mesh::surveyed`] tells of `made` within the work `checks` has left; the default past a
/// job's work; none where it cannot be read.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged data under strict, [`ErrorCode::BudgetExceeded`],
/// [`ErrorCode::Io`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn surveyed(
    run: &Rewrite<'_>,
    made: &Mesh<'_>,
    checks: &Checks,
) -> Result<Option<Survey>, PdfError> {
    match made.drawn(|job, space| made.surveyed(job, space, checks)) {
        Err(error) if error.code() == ErrorCode::LimitExceeded => Ok(Some(Survey::default())),
        other => readable(strictly(run.objects, other)?),
    }
}
