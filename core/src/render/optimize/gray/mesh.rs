//! Meshes whose vertices hold colours, turned grey: each colour weighed into one component; where
//! greys mixed miss the grey of colours mixed, as the renderer mixes them, a place along the line all
//! lie on and a grey function, else every triangle, cut where its grey bends, and patch split
//! alike; of an `Indexed` space, its table; the rest copied (ISO 32000-2:2020, 8.6.6.3, 8.7.4.5.5
//! to 8.7.4.5.8).

use alloc::rc::Rc;
use alloc::sync::Arc;
use core::array::from_fn;
use core::cell::Cell;

use crate::crypto::sha2::sha256;
use crate::deflate::Deflate;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::progress::Progress;
use crate::pull::Pull;
use crate::render::colour::{self, Converter, Intent, Space, Spaces, srgb};
use crate::render::data::{self, Category};
use crate::render::fixed::{Fixed, quotient, saturated};
use crate::render::function::VALUES;
use crate::render::job::Job;
use crate::render::optimize::gray::shade::{
    Checks, Greying, PLACES, Packing, TOLERANCE, checked, fitted, granted, greying, number, written,
};
use crate::render::optimize::gray::{
    Behind, GRAY, Lazy, Resources, background, defaulted, depends, grey, listed, readable,
    space as greyed_space, standing,
};
use crate::render::optimize::kept;
use crate::render::optimize::resample::smaller;
use crate::render::shading::{self, NET, RAMP_LAST, STEP_WORK, ramp_input, widths};
use crate::store::Objects;
use crate::stream::{self, as_stored, staged};
use crate::writer::{Body, CHUNK, Make, Rewrite, measure, since, size};
use crate::{ErrorCode, PdfError};

/// The bits a place along a line is written in (8.7.4.5.5).
const ALONG: u32 = 16;

/// The most colours of a mesh converted past a save's work to convert, as [`Anchors`] spreads them.
const ANCHORS: usize = 64;

/// The steps the grey along a component is first read in, where it bends read again finer.
const COARSE: i64 = 64;

/// The steps a bend is found again in, between the steps of the last search beside it.
const FINE: i64 = 16;

/// The times a bend is found again, each time in [`FINE`] steps.
const FINER: u32 = 3;

/// The times each triangle or patch of a mesh is split in four at most.
const DEPTH: u32 = 3;

/// The most points a mesh split writes: past them, each part is split fewer times, as the work of
/// drawing it grows with them.
const POINTS: u64 = 0x1_0000;

/// The fewest bits a grey component is written in: those that hold each grey a pixel shows
/// (8.7.4.5.5, 10.4.2.2).
const LEAST: u32 = 8;

/// The bits a colour's raw value is held above, so that the mixes of splits are exact.
const MIXED: u32 = 24;

/// How far, in 16-bit units, the grey of a part of a triangle cut where its grey bends may miss: an
/// 8-bit step, so that with a render's rounding each pixel stays within two (10.4.2.2).
const STEP: i64 = 256;

/// Where each middle point of a patch, 4 to 8 as [`QUARTERS`] numbers them, is among [`quarters`]:
/// a quarter and its corner.
const MIDDLES: [(usize, usize); 5] = [(0, 1), (2, 2), (1, 2), (0, 3), (0, 2)];

/// Where the corners' colours are mixed to check a patch: weights in quarters of those at u and v
/// 0 0, 0 1, 1 1 and 1 0 (8.7.4.5.7).
const PATCH: [&[i64]; 5] = [
    &[2, 0, 0, 2],
    &[2, 2, 0, 0],
    &[0, 0, 2, 2],
    &[0, 2, 2, 0],
    &[1, 1, 1, 1],
];

/// The corners of each of [`quarters`] among a patch's nine points: its corners at u and v 0 0,
/// 0 1, 1 1 and 1 0, then at 0 1/2, 1/2 1, 1 1/2, 1/2 0 and 1/2 1/2.
const QUARTERS: [[usize; 4]; 4] = [[0, 4, 8, 7], [7, 8, 6, 3], [4, 1, 5, 8], [8, 5, 2, 6]];

/// The steps of a coordinate as read that a point is held in, so that a Coons patch's inner points
/// and the halves of splits are exact (8.7.4.5.7).
const PLACED: i128 = 9_i128 << DEPTH.saturating_mul(6);

/// Where the corners' colours are mixed to check a triangle: weights in quarters, the middles of its
/// sides and of its middle quarter's (8.7.4.5.5).
const TRIANGLE: [&[i64]; 6] = [
    &[2, 2, 0],
    &[0, 2, 2],
    &[2, 0, 2],
    &[1, 2, 1],
    &[1, 1, 2],
    &[2, 1, 1],
];

/// A corner of a part of a triangle [`Mesh::cuts`] make, and there the grey of its corners' greys
/// mixed.
type Point = (Corner, i64);

/// Past a save's work to convert, the greys of a mesh's colours at points spread across those it
/// reads, each colour's mixed from those around it, as [`Anchors::tone`] tells.
struct Anchors {
    /// Of each component, raw, the least and most read.
    ends: [[i64; 2]; VALUES],
    /// Of each component, the points across its ends; at 1, its middle alone.
    sizes: [usize; VALUES],
    /// The greys, those along the first component next to each other.
    tones: Vec<i64>,
    /// The work converting them took.
    work: u64,
}

/// Where a mesh's greys bend: across it, the sums, weighted, of what its components decode to,
/// cut there, each part's greys mixed meet the grey of its colours mixed (8.7.4.5.5).
struct Cut {
    /// The sums, least first.
    at: Vec<Fixed>,
    /// The weights.
    weights: [Fixed; VALUES],
}

/// A corner of a triangle: where it is, in steps of [`PLACED`], and its colour, raw, held as
/// [`MIXED`] tells.
#[derive(Clone, Copy, Default)]
struct Corner {
    /// Its colour.
    colour: [i64; VALUES],
    /// Where it is.
    place: [i128; 2],
}

/// The numbers a mesh's dictionary gives its data's layout.
#[derive(Clone, Copy)]
struct Layout {
    /// The bits of a component.
    component: u32,
    /// The bits of a coordinate.
    coordinate: u32,
    /// The bits of a flag; none in type 5.
    flag: u32,
    /// The type, 4 to 7.
    kind: i64,
    /// The vertices of a row in type 5.
    row: usize,
}

/// A mesh turned grey, the same bytes each time.
struct Mesh<'run> {
    /// Past the save's work to convert, its greys as these tell.
    anchors: Option<Anchors>,
    /// The spans of its coordinates' `Decode` added below and above, across and down, so that the
    /// points of split patches lie within it.
    beyond: [[i128; 2]; 2],
    /// The bits its coordinates, then its places along a line, are copied in: as [`fewest`] tells.
    bits: [u32; 2],
    /// The converter its passes share, so that each colour is converted once while it holds it.
    converter: Cell<Option<Converter>>,
    /// Where its triangles are cut, split, so that greys mixed meet.
    cuts: Vec<Cut>,
    /// The data as stored.
    data: Data,
    /// What each colour component decodes to.
    decode: Vec<[Fixed; 2]>,
    /// Whether its space is `DeviceRGB` or `DeviceCMYK` that no default space stands for
    /// (8.6.5.6).
    device: bool,
    /// What its coordinates decode to, across and down.
    extent: [[Fixed; 2]; 2],
    /// Its colour space.
    family: Object,
    /// The filters undone.
    filters: Vec<(Vec<u8>, Object)>,
    /// Deflated.
    flate: bool,
    /// The greatest common divisors of the coordinates last copied, and of their places along a
    /// line above the least of [`Self::range`].
    grid: Cell<[u64; 2]>,
    /// Where its patches split in halves only, at u where 0, else at v.
    halving: Option<usize>,
    /// The rendering intent it is drawn with.
    intent: Intent,
    /// The layout.
    layout: Layout,
    /// The source's objects.
    objects: Objects<'run>,
    /// The changes.
    overlay: Arc<Overlay>,
    /// Its length plain, as last written.
    plain: Cell<u64>,
    /// Told of progress, and may cancel.
    progress: Option<&'run dyn Progress>,
    /// Where each colour is read as the one of the same grey on the line between two read, as
    /// [`Mesh::projected`] tells.
    projection: Option<Projection>,
    /// The least and most values read of the component its places along a line are of.
    range: [u32; 2],
    /// The resources that draw it.
    resources: Resources,
    /// How its colours are written.
    way: Way,
}

/// Where written data goes.
type Out<'out> = &'out mut dyn FnMut(&[u8]) -> Result<(), PdfError>;

/// A mesh written along a line: its function, way, length, whether deflated, range and bits, and
/// length with the function.
type Lined = (Object, Way, u64, bool, [[u32; 2]; 2], u64);

/// Two colours read, raw, the least and most of the sums of the components a pair names, as
/// [`Mesh::summed`] tells.
type Projection = ([[i64; VALUES]; 2], [usize; 2]);

/// The ramp along a line checked last: the digest of what it depends on, and whether it lies
/// [`straight`].
pub(super) type Checked = Cell<Option<([u8; 32], bool)>>;

/// A patch: its points, in steps of [`PLACED`], as its net across u then v, and the colours at its
/// corners, as [`Corner`]'s, at u and v 0 0, 0 1, 1 1 and 1 0 (8.7.4.5.8).
#[derive(Clone, Copy)]
struct Patch {
    /// The colours.
    colours: [[i64; VALUES]; 4],
    /// The points.
    net: [[[i128; 2]; 4]; 4],
}

/// What a mesh's dictionary says of its data.
struct Read {
    /// Its background, grey.
    behind: Option<Object>,
    /// What each colour component decodes to.
    decode: Vec<[Fixed; 2]>,
    /// As [`Mesh::device`].
    device: bool,
    /// What its coordinates decode to, across and down.
    extent: [[Fixed; 2]; 2],
    /// Its colour space.
    family: Object,
    /// Its `Indexed` space grey; none for another.
    indexed: Option<Object>,
    /// The layout.
    layout: Layout,
    /// What its coordinates and colours decode to, the source's own numbers.
    places: Vec<Object>,
}

/// Bits read from the data, highest first.
struct Reading<'data> {
    /// How many colours it has read.
    colours: u64,
    /// How many bits are held.
    count: u32,
    /// The data.
    data: Box<dyn Pull + 'data>,
    /// The bits held.
    held: u64,
}

/// What a mesh's triangles or patches show.
#[derive(Default)]
struct Survey {
    /// How many colours its data holds.
    colours: u64,
    /// How many there are.
    count: u64,
    /// The fewest times each must be split so that in no part the greys mixed miss the grey of the
    /// colours mixed, as far as they may be.
    depth: u32,
    /// The first colour.
    first: Option<[i64; VALUES]>,
    /// Whether a patch may fold over itself, so that split its parts may paint out of order.
    folded: bool,
    /// The least of each component of the colours.
    least: [i64; VALUES],
    /// Whether in one the greys mixed miss the grey of the colours mixed.
    missed: bool,
    /// The most of each.
    most: [i64; VALUES],
    /// Whether a colour is off the line through the first and the next other.
    off: bool,
    /// The first colour other than the first, and its component that moves most from it.
    other: Option<([i64; VALUES], usize)>,
    /// The most of each coordinate of the patches' points, in steps of [`PLACED`].
    over: [i128; 2],
    /// The parts a split makes of each, as a power of two.
    per: u32,
    /// Each flag a patch shares an edge by, as a bit (8.7.4.5.7).
    shared: u8,
    /// Why it checks no more; none while it checks.
    stop: Option<Stop>,
    /// The least of each.
    under: [i128; 2],
}

/// Why a survey checks no more.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Stop {
    /// Split as far as they may be, a part misses by more than twice [`STEP`].
    Astray,
    /// Split as far as they may be, a part misses still, by twice [`STEP`] at most.
    Close,
    /// Past the save's work to convert.
    Past,
}

/// How a mesh's colours are written grey.
#[derive(Clone, Copy)]
enum Way {
    /// Each its grey.
    Each,
    /// Each its place along the line all lie on, its component at this place over the values it
    /// takes, in [`Mesh::bits`]; a grey function goes along it.
    Line(usize),
    /// Its triangles or patches each split this many times.
    Split(u32),
}

/// Bits written, highest first, then deflated.
struct Writing {
    /// How many bits are held.
    count: u32,
    /// The coder.
    deflate: Deflate,
    /// Deflated.
    flate: bool,
    /// The bits held.
    held: u64,
    /// The bytes of the item being written.
    item: Vec<u8>,
    /// Bytes deflated and not yet given.
    packed: Vec<u8>,
    /// The bytes of the items committed.
    plain: u64,
}

impl Anchors {
    /// The grey of `colour`, raw, of `count` components: the greys of the points around it mixed
    /// along each component in turn.
    fn tone(&self, colour: &[i64; VALUES], count: usize) -> i64 {
        // The first point around it, and of each component it is mixed along, how far apart its
        // points are held and the way between them, in 30 bits.
        let (mut first, mut apart) = (0_usize, 1_usize);
        let (mut ways, mut held) = ([(0_usize, 0_i128); VALUES], 0_usize);
        let given = self.ends.iter().zip(&self.sizes).zip(colour).take(count);
        for ((&[low, high], &size), &value) in given {
            if let Some(last) = size.checked_sub(2) {
                let span = i128::from(high).saturating_sub(i128::from(low));
                let steps = i128::try_from(last.saturating_add(1)).unwrap_or(0);
                let at = i128::from(value)
                    .saturating_sub(i128::from(low))
                    .saturating_mul(steps);
                let cell = at
                    .checked_div(span)
                    .unwrap_or(0)
                    .min(i128::try_from(last).unwrap_or(0));
                let rest = at.saturating_sub(cell.saturating_mul(span));
                let way = rest.wrapping_shl(30).checked_div(span).unwrap_or(0);
                let moved = usize::try_from(cell).unwrap_or(0).saturating_mul(apart);
                first = first.saturating_add(moved);
                if let Some(slot) = ways.get_mut(held) {
                    *slot = (apart, way);
                    held = held.saturating_add(1);
                }
            }
            apart = apart.saturating_mul(size);
        }
        let along = ways.get(..held).unwrap_or_default();
        let mut tones = [0_i128; ANCHORS];
        let mut places = [0_usize; ANCHORS];
        let mut length = 1_usize;
        if let Some(slot) = places.first_mut() {
            *slot = first;
        }
        for &(step, _way) in along {
            for at in 0..length {
                let place = places.get(at).copied().unwrap_or_default();
                if let Some(slot) = places.get_mut(at.saturating_add(length)) {
                    *slot = place.saturating_add(step);
                }
            }
            length = length.saturating_mul(2).min(ANCHORS);
        }
        for (slot, &place) in tones.iter_mut().zip(&places).take(length) {
            *slot = i128::from(self.tones.get(place).copied().unwrap_or_default());
        }
        for &(_step, way) in along.iter().rev() {
            let half = length >> 1_u32;
            for at in 0..half {
                let one = tones.get(at).copied().unwrap_or_default();
                let two = tones
                    .get(at.saturating_add(half))
                    .copied()
                    .unwrap_or_default();
                let moved = two.saturating_sub(one).saturating_mul(way);
                if let Some(slot) = tones.get_mut(at) {
                    *slot = one.saturating_add(moved.saturating_add(1 << 29_u32) >> 30_u32);
                }
            }
            length = half;
        }
        let found = tones.first().copied().unwrap_or_default();
        i64::try_from(found).unwrap_or_default()
    }
}

impl Make for Mesh<'_> {
    fn write(&self, out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>) -> Result<(), PdfError> {
        self.drawn(|job, space| self.written(job, space, out))
    }
}

impl Mesh<'_> {
    /// Whether grey is affine along the line through `first` and `other` along component `axis`
    /// where [`Self::ramp`] reads it: in a device space no default space stands for, each
    /// component within its range at the ramp's ends and, in `DeviceCMYK`, each ink with black
    /// at most 1 (8.6.4.3, 8.6.4.4, 10.4.2).
    fn affine(&self, (first, other, axis): ([i64; VALUES], [i64; VALUES], usize)) -> bool {
        let (from, to) = (self.decoded(&first), self.decoded(&other));
        let (Some(&start), Some(&end)) = (from.get(axis), to.get(axis)) else {
            return false;
        };
        let given = self.span(axis, self.range);
        let count = self.decode.len();
        let within = |value: Fixed| (Fixed::default()..=Fixed::from_i64(1)).contains(&value);
        self.device
            && [0, RAMP_LAST].into_iter().all(|step| {
                let Some(way) = ramp_input(given, step).minus(start).over(end.minus(start)) else {
                    return false;
                };
                let mut values = [Fixed::default(); VALUES];
                for ((slot, &low), &high) in values.iter_mut().zip(&from).zip(&to) {
                    *slot = low.plus(way.times(high.minus(low)));
                }
                let given_values = values.get(..count).unwrap_or_default();
                let black = given_values.get(3).copied().unwrap_or_default();
                given_values.iter().all(|&value| within(value))
                    && given_values
                        .iter()
                        .take(3)
                        .all(|&ink| within(ink.plus(black)))
            })
    }

    /// The bits a place along a line is written in: its component's where [`Self::range`] is all
    /// it holds, so that each place is its value, else [`ALONG`].
    const fn along(&self) -> u32 {
        let bits = self.layout.component;
        if self.range[0] == 0 && self.range[1] == top(bits) {
            bits
        } else {
            ALONG
        }
    }

    /// [`Anchors`] in `space`, in `job`, across the colours `survey` read: at most [`ANCHORS`] points
    /// and three for each part it found, more along the components whose points lie farther apart.
    fn anchored(
        &self,
        job: &Job<'_>,
        space: &Rc<Space>,
        survey: &Survey,
    ) -> Result<Anchors, PdfError> {
        let count = self.decode.len();
        let room = usize::try_from(survey.count.saturating_mul(3))
            .map_or(ANCHORS, |parts| parts.min(ANCHORS));
        let mut ends = [[0_i64; 2]; VALUES];
        for ((slot, &low), &high) in ends.iter_mut().zip(&survey.least).zip(&survey.most) {
            *slot = [low, high];
        }
        let span = |at: usize| {
            ends.get(at)
                .map_or(0, |&[low, high]| high.saturating_sub(low))
        };
        let mut sizes = [1_usize; VALUES];
        let total = |held: &[usize; VALUES]| {
            held.iter()
                .fold(1_usize, |all, &size| all.saturating_mul(size))
        };
        loop {
            let points = total(&sizes);
            let size = |at: usize| sizes.get(at).copied().unwrap_or(1);
            let next = (0..count)
                .filter(|&at| {
                    let grown = points
                        .checked_div(size(at))
                        .unwrap_or(0)
                        .saturating_mul(size(at).saturating_add(1));
                    span(at) > 0 && grown <= room
                })
                .max_by_key(|&at| span(at).checked_div(i64::try_from(size(at)).unwrap_or(1)));
            let Some(slot) = next.and_then(|at| sizes.get_mut(at)) else {
                break;
            };
            *slot = slot.saturating_add(1);
        }
        let mut converter = self.converter(job, space)?;
        let (mut tones, before) = (Vec::new(), job.work.get());
        for index in 0..total(&sizes) {
            let (mut colour, mut rest) = ([0_i64; VALUES], index);
            for ((slot, &[low, high]), &size) in colour.iter_mut().zip(&ends).zip(&sizes) {
                let step = rest.checked_rem(size).unwrap_or(0);
                rest = rest.checked_div(size).unwrap_or(0);
                let steps = i128::try_from(size.saturating_sub(1)).unwrap_or(0);
                let moved = i128::from(high.saturating_sub(low))
                    .saturating_mul(i128::try_from(step).unwrap_or(0))
                    .checked_div(steps);
                *slot = moved.map_or_else(
                    || low.midpoint(high),
                    |found| low.saturating_add(saturated(found)),
                );
            }
            tones.push(self.tone(job, &mut converter, &colour)?);
        }
        self.converter.set(Some(converter));
        let work = before.saturating_sub(job.work.get());
        Ok(Anchors {
            ends,
            sizes,
            tones,
            work,
        })
    }

    /// Of the line through `first` and `other`, colours raw, the component whose decoded values
    /// move most (8.7.4.5.5).
    fn axis(&self, first: &[i64; VALUES], other: &[i64; VALUES]) -> usize {
        let (from, to) = (self.decoded(first), self.decoded(other));
        let moved = |at: usize| {
            let [Some(&start), Some(&end)] = [from.get(at), to.get(at)] else {
                return (0, 0);
            };
            let raw = |colour: &[i64; VALUES]| colour.get(at).copied().unwrap_or_default();
            let decoded = i128::from(end.bits()).saturating_sub(i128::from(start.bits()));
            let read = i128::from(raw(other)).saturating_sub(i128::from(raw(first)));
            (decoded.saturating_abs(), read.saturating_abs())
        };
        (0..self.decode.len())
            .max_by_key(|&at| moved(at))
            .unwrap_or_default()
    }

    /// Does `check` within the work `checks` has left, which it takes; past it, the survey checks no
    /// more.
    fn charged<F>(
        (job, (converter, survey, checks)): (&Job<'_>, (&mut Converter, &mut Survey, &Checks)),
        check: F,
    ) -> Result<(), PdfError>
    where
        F: FnOnce(&mut Converter, &mut Survey) -> Result<(), PdfError>,
    {
        if survey.stop == Some(Stop::Past) {
            return Ok(());
        }
        match checked(job, checks, || check(converter, survey)) {
            Err(error) if error.code() == ErrorCode::LimitExceeded => {
                survey.stop = Some(Stop::Past);
                Ok(())
            }
            other => other,
        }
    }

    /// Copies the next colour, grey, or where it lies on a line, its place along it.
    fn colour(
        &self,
        job: &Job<'_>,
        converter: &mut Converter,
        reading: &mut Reading<'_>,
        writing: &mut Writing,
    ) -> Result<(), PdfError> {
        let width = self.layout.component;
        let colour = self.raw(reading)?.ok_or_else(|| job.objects.malformed())?;
        if let Way::Line(axis) = self.way {
            // Rounded, as one [`Self::onto`] moves may lie between.
            let found = colour
                .get(axis)
                .copied()
                .unwrap_or_default()
                .saturating_add(1_i64.wrapping_shl(MIXED.saturating_sub(1)))
                .wrapping_shr(MIXED);
            let [low, high] = self.range;
            let above = u32::try_from(found).unwrap_or_default().saturating_sub(low);
            self.note(1, above);
            let along = self.bits.get(1).copied().unwrap_or(ALONG);
            writing.put(rescaled(above, high.saturating_sub(low), along), along);
            return Ok(());
        }
        let wide = width.max(LEAST);
        writing.put(scaled(self.tone(job, converter, &colour)?, wide), wide);
        Ok(())
    }

    /// Its converter of colours in `space`: the one its passes share, else a new one.
    fn converter(&self, job: &Job<'_>, space: &Rc<Space>) -> Result<Converter, PdfError> {
        self.converter
            .take()
            .map_or_else(|| Converter::new(job, space, self.intent), Ok)
    }

    /// Some where its colours' greys, in `space`, take at most the work `checks` has left in `job`;
    /// none past it or where it cannot be read.
    fn convertible(
        &self,
        job: &Job<'_>,
        space: &Rc<Space>,
        checks: &Checks,
    ) -> Result<Option<()>, PdfError> {
        let mut reading = Reading {
            colours: 0,
            count: 0,
            data: self.open(job)?,
            held: 0,
        };
        let mut converter = self.converter(job, space)?;
        let drawing = &mut converter;
        let found = checked(job, checks, || {
            let drawn = if self.layout.kind < 6 {
                self.triangles(job, &mut reading, &mut |corners: &[Corner; 3]| {
                    for corner in corners {
                        let _grey: i64 = self.tone(job, drawing, &corner.colour)?;
                    }
                    Ok(())
                })
            } else {
                self.patches(&mut reading, &mut |patch: &Patch, _edge: usize| {
                    for colour in &patch.colours {
                        let _grey: i64 = self.tone(job, drawing, colour)?;
                    }
                    Ok(())
                })
            };
            readable(strictly(job.objects, drawn)?)
        });
        self.converter.set(Some(converter));
        match found {
            Err(error) if error.code() == ErrorCode::LimitExceeded => Ok(None),
            other => other,
        }
    }

    /// The next point and colour of `reading`, in their steps; none past the end.
    fn corner(&self, reading: &mut Reading<'_>) -> Result<Option<Corner>, PdfError> {
        let Some(place) = self.point(reading)? else {
            return Ok(None);
        };
        Ok(self.raw(reading)?.map(|colour| Corner { colour, place }))
    }

    /// Where the side between `ends` meets the sums `at`, of `weights`, in 64 fraction bits, which
    /// its ends lie on either side of; worked from the lesser end, so that a side two triangles
    /// share is cut alike.
    fn crossing(&self, ends: [&Point; 2], (weights, at): (&[Fixed; VALUES], i128)) -> Point {
        let [one, two] = ends;
        let [from, to] = if (one.0.place, one.0.colour) <= (two.0.place, two.0.colour) {
            [one, two]
        } else {
            [two, one]
        };
        let near = self.sum(weights, &from.0.colour).saturating_sub(at);
        let span = near.saturating_sub(self.sum(weights, &to.0.colour).saturating_sub(at));
        // Within 62 bits, so that the products below hold.
        let shift = 128_u32
            .saturating_sub(span.unsigned_abs().leading_zeros())
            .saturating_sub(62);
        let (part, whole) = (near.wrapping_shr(shift), span.wrapping_shr(shift));
        let mix = |start: i128, end: i128| {
            let moved = quotient(end.saturating_sub(start).saturating_mul(part), whole);
            start.saturating_add(moved.unwrap_or_default())
        };
        let mut made = Corner::default();
        for ((slot, &start), &end) in made.place.iter_mut().zip(&from.0.place).zip(&to.0.place) {
            *slot = mix(start, end);
        }
        let colours = made.colour.iter_mut().zip(&from.0.colour).zip(&to.0.colour);
        for ((slot, &start), &end) in colours.take(self.decode.len()) {
            *slot = saturated(mix(i128::from(start), i128::from(end)));
        }
        (made, saturated(mix(i128::from(from.1), i128::from(to.1))))
    }

    /// Where its greys in `space` bend over the colours `survey` found, as [`Cut`]s tell, within the
    /// work `checks` has left: in `DeviceCMYK`, where an ink with black reaches 0 or 1, in `CalRGB`
    /// of gamma 1, linear sRGB, or where its encoding bends, else where the grey along each
    /// component bends, the others at the middles of theirs (8.6.4, 8.6.5.3, 10.4.2.2).
    fn cut(
        &self,
        job: &Job<'_>,
        space: &Rc<Space>,
        (survey, checks): (&Survey, &Checks),
    ) -> Result<Vec<Cut>, PdfError> {
        let scope = self.resources.scope(job)?;
        let family = data::resolve(job, &self.family)?;
        let greying = kept(greying(job, &family, &scope))?.flatten();
        let count = self.decode.len();
        let (low, high) = (self.decoded(&survey.least), self.decoded(&survey.most));
        let mut ends = [[Fixed::default(); 2]; VALUES];
        for ((slot, &one), &two) in ends.iter_mut().zip(&low).zip(&high) {
            *slot = [one.min(two), one.max(two)];
        }
        let one = Fixed::from_i64(1);
        let clips = |weights: [Fixed; VALUES]| {
            let [least, most] = spanned(&ends, &weights);
            let at = [Fixed::default(), one];
            Cut {
                at: at
                    .into_iter()
                    .filter(|&end| least < end && end < most)
                    .collect(),
                weights,
            }
        };
        let mut converter = self.converter(job, space)?;
        let found = checked(job, checks, || {
            let mut made = Vec::new();
            if matches!(greying, Some(Greying::Cmyk)) && count == 4 {
                for ink in 0..3 {
                    made.push(clips(ones([ink, 3])));
                }
            } else if let Some(Greying::Calibrated((gammas, rows))) = greying
                && count == 3
                && gammas.iter().all(|&gamma| gamma == one)
            {
                for (row, weight) in rows.iter().zip([30_u32, 59, 11]) {
                    let mut weights = [Fixed::default(); VALUES];
                    for (slot, &value) in weights.iter_mut().zip(row) {
                        *slot = value;
                    }
                    let mut made_cut = clips(weights);
                    let lit = spanned(&ends, &weights).map(|end| end.clamp(Fixed::default(), one));
                    let mut sample = |value: Fixed| Ok(weighed(srgb(value), weight));
                    made_cut
                        .at
                        .extend(turns(lit, (COARSE, FINER), &mut sample)?);
                    made_cut.at.sort_unstable();
                    made.push(made_cut);
                }
            } else {
                let mut values = [Fixed::default(); VALUES];
                for (slot, &[least, most]) in values.iter_mut().zip(&ends) {
                    *slot = Fixed::from_bits(least.bits().midpoint(most.bits()));
                }
                for (component, &span) in ends.iter().enumerate().take(count) {
                    let mut sample = |value: Fixed| {
                        let mut moved = values;
                        if let Some(slot) = moved.get_mut(component) {
                            *slot = value;
                        }
                        let given = moved.get(..count).unwrap_or_default();
                        Ok(grey(converter.rgb(job, given)?))
                    };
                    made.push(Cut {
                        at: turns(span, (COARSE, FINER), &mut sample)?,
                        weights: ones([component; 2]),
                    });
                }
            }
            Ok(made)
        });
        self.converter.set(Some(converter));
        let mut made = found?;
        made.retain(|found_cut| !found_cut.at.is_empty());
        Ok(made)
    }

    /// The values `colour`, raw as [`MIXED`] tells, decodes to, as the renderer decodes them.
    fn decoded(&self, colour: &[i64; VALUES]) -> [Fixed; VALUES] {
        let width = self.layout.component;
        let most = i128::from(top(width)).wrapping_shl(MIXED);
        let mut values = [Fixed::default(); VALUES];
        for ((slot, &[low, high]), &raw) in values.iter_mut().zip(&self.decode).zip(colour) {
            let span = i128::from(high.bits()).saturating_sub(i128::from(low.bits()));
            let moved = quotient(span.saturating_mul(i128::from(raw)), most);
            *slot = Fixed::from_bits(saturated(
                i128::from(low.bits()).saturating_add(moved.unwrap_or(0)),
            ));
        }
        values
    }

    /// What `task` gives with its colour space, in a job of its own.
    fn drawn<T, F>(&self, task: F) -> Result<T, PdfError>
    where
        F: FnOnce(&Job<'_>, &Rc<Space>) -> Result<T, PdfError>,
    {
        let given = (self.objects, &self.overlay, self.progress);
        self.resources.within(given, |job| {
            let scope = self.resources.scope(job)?;
            let family = data::resolve(job, &self.family)?;
            // The caches of colour spaces keep what they read as the job ends.
            self.resources.recalled.spaced(|spaces| {
                let space = colour::resolve(job, spaces, &scope, &family)?;
                task(job, &space)
            })
        })
    }

    /// Copies the next vertex, or patch, its colours grey, its flag read as `free` tells, as
    /// [`follows`] does; `false` at the end of the data; malformed where the renderer stops, past
    /// which nothing is written.
    fn item(
        &self,
        (job, converter): (&Job<'_>, &mut Converter),
        reading: &mut Reading<'_>,
        writing: &mut Writing,
        free: &mut Option<u8>,
    ) -> Result<bool, PdfError> {
        let malformed = || job.objects.malformed();
        let Some(first) = reading.byte()? else {
            return Ok(false);
        };
        (reading.held, reading.count) = (u64::from(first), 8);
        let layout = self.layout;
        let mut flag = 0;
        if layout.kind != 5 {
            flag = reading.field(layout.flag)?.ok_or_else(malformed)?;
            let next = follows(layout.kind, flag, *free).ok_or_else(malformed)?;
            *free = Some(next);
            writing.put(flag, layout.flag);
        }
        let (points, colours) = if layout.kind < 6 {
            (1_u32, 1_u32)
        } else {
            let shared = if flag > 0 { 4 } else { 0 };
            let all = if layout.kind == 6 { 12_u32 } else { 16 };
            (all.saturating_sub(shared), if flag > 0 { 2 } else { 4 })
        };
        for _ in 0..points {
            for _ in 0_u8..2 {
                let coordinate = reading.field(layout.coordinate)?.ok_or_else(malformed)?;
                self.note(0, coordinate);
                let bits = self.bits.first().copied().unwrap_or(layout.coordinate);
                writing.put(rescaled(coordinate, top(layout.coordinate), bits), bits);
            }
            if layout.kind < 6 {
                self.colour(job, converter, reading, writing)?;
            }
        }
        if layout.kind >= 6 {
            for _ in 0..colours {
                self.colour(job, converter, reading, writing)?;
            }
        }
        reading.count = 0;
        writing.align();
        Ok(true)
    }

    /// What [`Self::ramp`] reads along the line through `first` and `other` along component
    /// `axis` depends on in `job`, digested: the default spaces and intent, its space, as named,
    /// what its colours there decode to and the span of [`Self::range`] (8.6.5.6, 8.7.4.5.5).
    fn keyed(
        &self,
        job: &Job<'_>,
        (first, other, axis): ([i64; VALUES], [i64; VALUES], usize),
    ) -> Result<[u8; 32], PdfError> {
        let scope = self.resources.scope(job)?;
        let mut text = String::new();
        self.family.clone().syntax(&mut text);
        text.push(' ');
        if let Some(name) = data::name(&self.family) {
            match readable(data::named(job, &scope, Category::ColorSpace, name))? {
                Some(Some(given)) => given
                    .id()
                    .map_or_else(|| given.value().clone(), Object::Reference)
                    .syntax(&mut text),
                Some(None) => text.push('-'),
                None => text.push('!'),
            }
        }
        let (from, to) = (self.decoded(&first), self.decoded(&other));
        let span = self.span(axis, self.range);
        for value in from.iter().chain(&to).chain(&span) {
            text.push(' ');
            text.push_str(&value.bits().to_string());
        }
        for part in [axis, self.decode.len()] {
            text.push(' ');
            text.push_str(&part.to_string());
        }
        let mut bytes = depends(job, &scope, self.intent)?.to_vec();
        bytes.extend_from_slice(text.as_bytes());
        Ok(sha256(&bytes))
    }

    /// [`Self::triangles`] of a type 5 mesh, its row held as the renderer holds it (8.7.4.5.6).
    fn lattice(
        &self,
        job: &Job<'_>,
        reading: &mut Reading<'_>,
        each: &mut dyn FnMut(&[Corner; 3]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        let (per_row, count) = (self.layout.row, self.decode.len());
        // Of each vertex its point, then its colour.
        let stride = count.saturating_add(2);
        let row = per_row.saturating_mul(stride);
        job.fits(size(row.saturating_mul(size_of::<i64>())))?;
        let mut held: Vec<i64> = Vec::new();
        held.try_reserve_exact(row).map_err(|_error| job.limit())?;
        let kept = |corner: &Corner| {
            let place = corner.place.map(saturated);
            place
                .into_iter()
                .chain(corner.colour.into_iter().take(count))
        };
        let (mut before, mut column, mut later) = (Corner::default(), 0_usize, false);
        while let Some(head) = reading.byte()? {
            (reading.held, reading.count) = (u64::from(head), 8);
            let next = self
                .corner(reading)?
                .ok_or_else(|| job.objects.malformed())?;
            reading.count = 0;
            let spot = |index: usize| {
                index.saturating_mul(stride)..index.saturating_add(1).saturating_mul(stride)
            };
            if later {
                let at = |index: usize| held.get(spot(index)).map(unkept);
                let above = at(column).unwrap_or_default();
                if let Some(found) = column.checked_sub(1).and_then(at) {
                    each(&[before, above, found])?;
                    each(&[above, found, next])?;
                }
                before = above;
                for (slot, value) in held
                    .get_mut(spot(column))
                    .into_iter()
                    .flatten()
                    .zip(kept(&next))
                {
                    *slot = value;
                }
            } else {
                held.extend(kept(&next));
            }
            column = column.saturating_add(1);
            if column >= per_row {
                (column, later) = (0, true);
            }
        }
        if column > 0 {
            return Err(job.objects.malformed());
        }
        Ok(())
    }

    /// The grey function over what component `axis` decodes to as [`Self::span`] tells of
    /// [`Self::range`] meeting `greys`, the ramp's there, fitted as `packing` tells; none where,
    /// over the values `used`, neighbouring ramp points miss by more than twice [`TOLERANCE`], as
    /// each pixel takes the nearer (8.7.4.5.3, 8.7.4.5.5).
    fn line(
        &self,
        job: &Job<'_>,
        (greys, axis): (&[u16], usize),
        (packing, used): (Packing, [u32; 2]),
    ) -> Result<Option<Object>, PdfError> {
        let given = self.span(axis, self.range);
        let [low, high] = self.span(axis, used);
        let (least, most) = (low.min(high), low.max(high));
        let coarse = self.range != used
            && greys.windows(2).zip(0_i64..).any(|(pair, step)| {
                let ends = [step, step.saturating_add(1)].map(|at| ramp_input(given, at));
                let [Some(&one), Some(&two)] = [pair.first(), pair.last()] else {
                    return false;
                };
                let missed = i64::from(one.abs_diff(two)) > TOLERANCE.saturating_mul(2);
                missed && ends.iter().max() >= Some(&least) && ends.iter().min() <= Some(&most)
            });
        if coarse {
            return Ok(None);
        }
        fitted(job, (given, greys), packing)
    }

    /// Whether each part of `patch` split `level` times meets in grey the colours mixed, as
    /// [`Self::misses`] tells.
    fn meets_patch(
        &self,
        (job, converter): (&Job<'_>, &mut Converter),
        patch: &Patch,
        level: u32,
    ) -> Result<bool, PdfError> {
        let Some(below) = level.checked_sub(1) else {
            return Ok(!self.misses((job, converter), &patch.colours, (&PATCH, TOLERANCE))?);
        };
        let (parts, count) = self.parts(patch);
        for part in parts.iter().take(count) {
            if !self.meets_patch((job, &mut *converter), part, below)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether each part of `corners` split `level` times meets in grey the colours mixed within
    /// `tolerance`, as [`Self::misses`] tells.
    fn meets_triangle(
        &self,
        (job, converter): (&Job<'_>, &mut Converter),
        corners: &[Corner; 3],
        (level, tolerance): (u32, i64),
    ) -> Result<bool, PdfError> {
        let Some(below) = level.checked_sub(1) else {
            let colours = corners.map(|corner| corner.colour);
            return Ok(!self.misses((job, converter), &colours, (&TRIANGLE, tolerance))?);
        };
        for part in &fourths(corners) {
            if !self.meets_triangle((job, &mut *converter), part, (below, tolerance))? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether at any of `points`, weights in quarters over `colours`, the grey of the colours mixed
    /// misses their greys mixed by more than `tolerance`.
    fn misses(
        &self,
        (job, converter): (&Job<'_>, &mut Converter),
        colours: &[[i64; VALUES]],
        (points, tolerance): (&[&[i64]], i64),
    ) -> Result<bool, PdfError> {
        // A patch's four corners at most.
        let mut tones = [0_i64; 4];
        for (slot, colour) in tones.iter_mut().zip(colours) {
            *slot = self.tone(job, converter, colour)?;
        }
        for &weights in points {
            let mut mixed = [0_i64; VALUES];
            let mut expected = 0_i64;
            for ((colour, &tone), &weight) in colours.iter().zip(&tones).zip(weights) {
                for (slot, &value) in mixed.iter_mut().zip(colour) {
                    *slot = slot.saturating_add(value.saturating_mul(weight));
                }
                expected = expected.saturating_add(tone.saturating_mul(weight));
            }
            for slot in &mut mixed {
                *slot = slot.wrapping_shr(2);
            }
            let found = self.tone(job, converter, &mixed)?.saturating_mul(4);
            if found.saturating_sub(expected).abs() > tolerance.saturating_mul(4) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Notes in [`Self::grid`] at `slot` the value `value` copied.
    fn note(&self, slot: usize, value: u32) {
        let mut grid = self.grid.get();
        if let Some(held) = grid.get_mut(slot) {
            *held = common(*held, u64::from(value));
        }
        self.grid.set(grid);
    }

    /// `colour`, raw, moved to where the sums of `line` are its, on the line between its colours.
    fn onto(&self, line: &Projection, colour: &[i64; VALUES]) -> [i64; VALUES] {
        let ([low, high], pair) = *line;
        let base = self.summed(pair, &low);
        let span = self.summed(pair, &high).saturating_sub(base);
        let whole = 1_i128.wrapping_shl(MIXED);
        let moved = self.summed(pair, colour).saturating_sub(base);
        let share = quotient(moved.saturating_mul(whole), span)
            .unwrap_or(0)
            .clamp(0, whole);
        let mut made = low;
        for ((slot, &from), &to) in made.iter_mut().zip(&low).zip(&high) {
            let step = i128::from(
                to.wrapping_shr(MIXED)
                    .saturating_sub(from.wrapping_shr(MIXED)),
            );
            *slot = saturated(i128::from(from).saturating_add(step.saturating_mul(share)));
        }
        made
    }

    /// Its data, decoded.
    fn open<'job>(&self, job: &Job<'job>) -> Result<Box<dyn Pull + 'job>, PdfError> {
        let objects = job.objects;
        let stored = as_stored(objects, &self.data)?;
        Ok(staged(objects, &job.overlay, stored, self.filters.clone())?.0)
    }

    /// `polygon` cut where the sums of `weights` meet `at`, as [`Self::crossing`] tells: its parts
    /// at and below them, and at and above.
    fn parted(&self, polygon: &[Point], cut: (&[Fixed; VALUES], i128)) -> [Vec<Point>; 2] {
        let (mut below, mut above) = (Vec::new(), Vec::new());
        let (weights, at) = cut;
        let side = |point: &Point| self.sum(weights, &point.0.colour).cmp(&at);
        let next = polygon.iter().skip(1).chain(polygon.first());
        for (point, after) in polygon.iter().zip(next) {
            let (here, there) = (side(point), side(after));
            if here.is_le() {
                below.push(*point);
            }
            if here.is_ge() {
                above.push(*point);
            }
            if here.is_ne() && there.is_ne() && here != there {
                let made = self.crossing([point, after], cut);
                below.push(made);
                above.push(made);
            }
        }
        [below, above]
    }

    /// The parts `patch` splits into once, and how many: halves as [`Self::halving`] tells, else
    /// quarters.
    fn parts(&self, patch: &Patch) -> ([Patch; 4], usize) {
        self.halving.map_or_else(
            || (quarters(patch), 4),
            |axis| {
                let [one, two] = halved(patch, axis);
                ([one, two, one, two], 2)
            },
        )
    }

    /// Gives `each` the patches of the data of `reading`, a type 6 or 7 mesh, as the renderer draws
    /// them, in its order, and their flags, to the end; malformed where it stops (8.7.4.5.7,
    /// 8.7.4.5.8).
    fn patches(
        &self,
        reading: &mut Reading<'_>,
        each: &mut dyn FnMut(&Patch, usize) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        let coons = self.layout.kind == 6;
        let given = if coons { 12 } else { 16 };
        let (mut points, mut colours) = ([[0_i128; 2]; 16], [[0_i64; VALUES]; 4]);
        let mut started = false;
        let malformed = || self.objects.malformed();
        while let Some(head) = reading.byte()? {
            (reading.held, reading.count) = (u64::from(head), 8);
            let flag = reading.field(self.layout.flag)?.ok_or_else(malformed)?;
            let edge = usize::try_from(flag).unwrap_or(usize::MAX);
            if edge > 3 || (edge > 0 && !started) {
                return Err(malformed());
            }
            started = true;
            let (known, coloured) = if edge > 0 { (4, 2) } else { (0, 0) };
            // The edge it shares becomes its first.
            let (old, hues) = (points, colours);
            for (offset, slot) in points.iter_mut().take(known).enumerate() {
                let at = edge
                    .saturating_mul(3)
                    .saturating_add(offset)
                    .checked_rem(12);
                *slot = at
                    .and_then(|found| old.get(found))
                    .copied()
                    .unwrap_or_default();
            }
            for (offset, slot) in colours.iter_mut().take(coloured).enumerate() {
                let at = edge.saturating_add(offset).checked_rem(4);
                *slot = at
                    .and_then(|found| hues.get(found))
                    .copied()
                    .unwrap_or_default();
            }
            for slot in points.iter_mut().take(given).skip(known) {
                *slot = self.point(reading)?.ok_or_else(malformed)?;
            }
            for slot in colours.iter_mut().skip(coloured) {
                *slot = self.raw(reading)?.ok_or_else(malformed)?;
            }
            reading.count = 0;
            if coons {
                raise(&mut points);
            }
            let mut net = [[[0_i128; 2]; 4]; 4];
            for (&point, &(across, down)) in points.iter().zip(&NET) {
                if let Some(slot) = net.get_mut(across).and_then(|line| line.get_mut(down)) {
                    *slot = point;
                }
            }
            each(&Patch { colours, net }, edge)?;
        }
        Ok(())
    }

    /// The parts a split makes of each of its parts, as a power of two: of a patch split in halves
    /// only, 1, else 2.
    const fn per(&self) -> u32 {
        if self.halving.is_some() { 1 } else { 2 }
    }

    /// The parts [`Self::cuts`] make of the triangle `corners`, of greys `tones`, each with the
    /// greys of those mixed at its corners, each cut taking work in `job` as a renderer's step of
    /// geometry; none past `room` of them.
    fn pieces(
        &self,
        job: &Job<'_>,
        (corners, tones): (&[Corner; 3], [i64; 3]),
        room: u64,
    ) -> Result<Option<Vec<[Point; 3]>>, PdfError> {
        // Of each point, its place and colour.
        let numbers = size(self.decode.len().saturating_add(2));
        let mut polygons = vec![corners.iter().copied().zip(tones).collect::<Vec<Point>>()];
        for cut in &self.cuts {
            let mut next = Vec::new();
            for polygon in polygons {
                let mut rest = polygon;
                for &at in &cut.at {
                    let sum = i128::from(at.bits()).wrapping_shl(32);
                    let [below, above] = self.parted(&rest, (&cut.weights, sum));
                    // Each point read, and each made.
                    let points = rest
                        .len()
                        .saturating_add(below.len())
                        .saturating_add(above.len());
                    let work = size(points)
                        .saturating_mul(numbers)
                        .saturating_mul(STEP_WORK);
                    job.spend(work)?;
                    if below.len() > 2 {
                        next.push(below);
                    }
                    rest = above;
                }
                if rest.len() > 2 {
                    next.push(rest);
                }
                if size(next.len()) > room {
                    return Ok(None);
                }
            }
            polygons = next;
        }
        let mut made = Vec::new();
        for polygon in &polygons {
            let Some((apex, others)) = polygon.split_first() else {
                continue;
            };
            for pair in others.windows(2) {
                if let [one, two] = *pair
                    && area([apex.0.place, one.0.place, two.0.place]) != 0
                {
                    made.push([*apex, one, two]);
                }
            }
        }
        Ok((size(made.len()) <= room).then_some(made))
    }

    /// `value`, a coordinate across where `axis` is 0, else down, in steps of [`PLACED`] of one
    /// read, as one of `bits` written split within its `Decode` stretched as [`Self::beyond`] tells,
    /// rounded (8.7.4.5.5).
    fn placed(&self, value: i128, axis: usize, bits: u32) -> u32 {
        let [below, above] = self.beyond.get(axis).copied().unwrap_or_default();
        let span = i128::from(top(self.layout.coordinate)).saturating_mul(PLACED);
        let spans = below.saturating_add(above).saturating_add(1);
        let most = top(bits);
        let moved = value.saturating_add(below.saturating_mul(span));
        let found = quotient(
            moved.saturating_mul(i128::from(most)),
            spans.saturating_mul(span),
        )
        .unwrap_or_default();
        u32::try_from(found).unwrap_or(if found < 0 { 0 } else { most })
    }

    /// The next point of `reading`, in steps of [`PLACED`] of its coordinates; none past the end.
    fn point(&self, reading: &mut Reading<'_>) -> Result<Option<[i128; 2]>, PdfError> {
        let mut place = [0_i128; 2];
        for slot in &mut place {
            let Some(raw) = reading.field(self.layout.coordinate)? else {
                return Ok(None);
            };
            *slot = i128::from(raw).saturating_mul(PLACED);
        }
        Ok(Some(place))
    }

    /// The points of each of its parts written split: a triangle's, or a patch's.
    const fn points(&self) -> u64 {
        match self.layout.kind {
            6 => 12,
            7 => 16,
            _ => 3,
        }
    }

    /// Where a render greys its colours by sums of the components, each ink with black in
    /// `DeviceCMYK`, each component in `DeviceRGB`, and those of its patches' colours lie on a line,
    /// so that its grey bends along one place, the colours of the least and most of the sum that
    /// spreads most, and that sum; else none (10.4.2.2).
    fn projected(&self, job: &Job<'_>) -> Result<Option<Projection>, PdfError> {
        let scope = self.resources.scope(job)?;
        let family = data::resolve(job, &self.family)?;
        let count = self.decode.len();
        let pairs: Vec<[usize; 2]> = match kept(greying(job, &family, &scope))?.flatten() {
            Some(Greying::Cmyk) if count == 4 => (0..3).map(|ink| [ink, 3]).collect(),
            Some(Greying::Rgb) if count == 3 => (0..3).map(|at| [at; 2]).collect(),
            _ => return Ok(None),
        };
        let mut reading = Reading {
            colours: 0,
            count: 0,
            data: self.open(job)?,
            held: 0,
        };
        let mut first: Option<Vec<i128>> = None;
        // The sums of the first colour whose sums differ, less the first's, and the one that moves
        // most.
        let mut other: Option<(Vec<i128>, usize)> = None;
        // Each sum's least and most, and their colours.
        let (mut lows, mut highs): (Vec<(i128, [i64; VALUES])>, Vec<_>) = (Vec::new(), Vec::new());
        let mut on = true;
        let mut each = |patch: &Patch, _edge: usize| {
            for colour in &patch.colours {
                let found: Vec<i128> = pairs
                    .iter()
                    .map(|&pair| self.summed(pair, colour))
                    .collect();
                if lows.is_empty() {
                    lows = found.iter().map(|&sum| (sum, *colour)).collect();
                    highs.clone_from(&lows);
                }
                for ((least, most), &sum) in lows.iter_mut().zip(&mut highs).zip(&found) {
                    if sum < least.0 {
                        *least = (sum, *colour);
                    }
                    if sum > most.0 {
                        *most = (sum, *colour);
                    }
                }
                if first.is_none() {
                    first = Some(found);
                    continue;
                }
                let start = first.as_deref().unwrap_or_default();
                let moved: Vec<i128> = found
                    .iter()
                    .zip(start)
                    .map(|(&one, &two)| one.saturating_sub(two))
                    .collect();
                if let Some(&(ref rise, axis)) = other.as_ref() {
                    let (Some(&across), Some(&run)) = (rise.get(axis), moved.get(axis)) else {
                        continue;
                    };
                    // On it where each sum moves as far for that one as for the other.
                    on = on
                        && moved.iter().zip(rise).all(|(&one, &two)| {
                            one.checked_mul(across)
                                .is_some_and(|left| run.checked_mul(two) == Some(left))
                        });
                } else {
                    let size = |at: usize| moved.get(at).map_or(0, |value| value.saturating_abs());
                    let farthest = (0..moved.len())
                        .max_by_key(|&at| size(at))
                        .filter(|&at| size(at) > 0);
                    if let Some(axis) = farthest {
                        other = Some((moved, axis));
                    }
                }
            }
            Ok(())
        };
        let drawn = self.patches(&mut reading, &mut each);
        if readable(strictly(job.objects, drawn)?)?.is_none() || !on || other.is_none() {
            return Ok(None);
        }
        let widest = lows
            .iter()
            .zip(&highs)
            .zip(pairs)
            .max_by_key(|&((least, most), _pair)| most.0.saturating_sub(least.0));
        Ok(widest.map(|((least, most), pair)| ([least.1, most.1], pair)))
    }

    /// Writes the patch `patch`, of greys `tones` at its corners, apart from those before, split
    /// in four `level` times, the parts by v and then u, so that each edge splits as its
    /// neighbour's does: of a Coons patch, Coons patches, whose inner points their edges imply as
    /// its own do (8.7.4.5.7, 8.7.4.5.8).
    fn put_patch(
        &self,
        (job, converter): (&Job<'_>, &mut Converter),
        (patch, tones, level): (&Patch, [i64; 4], u32),
        (writing, out): (&mut Writing, Out<'_>),
    ) -> Result<(), PdfError> {
        if let Some(below) = level.checked_sub(1) {
            if let Some(axis) = self.halving {
                for part in &halved(patch, axis) {
                    let mut greys = [0_i64; 4];
                    for (slot, colour) in greys.iter_mut().zip(&part.colours) {
                        *slot = self.tone(job, converter, colour)?;
                    }
                    let next = (part, greys, below);
                    self.put_patch((job, &mut *converter), next, (&mut *writing, &mut *out))?;
                }
                return Ok(());
            }
            let parts = quarters(patch);
            // Its corners' greys, then those of the middles of its edges and its centre, each found
            // once.
            let mut found = [0_i64; 9];
            for (slot, &tone) in found.iter_mut().zip(&tones) {
                *slot = tone;
            }
            for (slot, &(part, corner)) in found.iter_mut().skip(4).zip(&MIDDLES) {
                let colour = parts.get(part).and_then(|at| at.colours.get(corner));
                *slot = self.tone(job, converter, colour.unwrap_or(&[0; VALUES]))?;
            }
            for (part, places) in parts.iter().zip(&QUARTERS) {
                let greys = places.map(|place| found.get(place).copied().unwrap_or_default());
                let next = (part, greys, below);
                self.put_patch((job, &mut *converter), next, (&mut *writing, &mut *out))?;
            }
            return Ok(());
        }
        let bits = self.wide();
        writing.put(0, 8);
        let given = if self.layout.kind == 6 { 12 } else { 16 };
        for &(across, down) in NET.iter().take(given) {
            for (axis, value) in at(&patch.net, across, down).into_iter().enumerate() {
                writing.put(self.placed(value, axis, bits), bits);
            }
        }
        let wide = self.layout.component.max(LEAST);
        for tone in tones {
            writing.put(scaled(tone, wide), wide);
        }
        writing.align();
        writing.commit(out)
    }

    /// Writes the triangle `corners`, of greys `tones`, apart from those before, split in four
    /// `level` times, so that each side splits as its neighbour's does (8.7.4.5.5).
    fn put_triangle(
        &self,
        (job, converter): (&Job<'_>, &mut Converter),
        (corners, tones, level): (&[Corner; 3], [i64; 3], u32),
        (writing, out): (&mut Writing, Out<'_>),
    ) -> Result<(), PdfError> {
        if let Some(below) = level.checked_sub(1) {
            let parts = fourths(corners);
            // The greys at the middles of its sides, each found once: the last part's corners.
            let mut middles = [0_i64; 3];
            for (slot, corner) in middles.iter_mut().zip(parts.get(3).into_iter().flatten()) {
                *slot = self.tone(job, converter, &corner.colour)?;
            }
            let [one, two, three] = tones;
            let [near, far, back] = middles;
            let greys = [
                [one, near, back],
                [near, two, far],
                [back, far, three],
                [near, far, back],
            ];
            for (part, grey_tones) in parts.iter().zip(greys) {
                let next = (part, grey_tones, below);
                self.put_triangle((job, &mut *converter), next, (&mut *writing, &mut *out))?;
            }
            return Ok(());
        }
        let bits = self.wide();
        let wide = self.layout.component.max(LEAST);
        for (corner, &tone) in corners.iter().zip(&tones) {
            writing.put(0, 8);
            for (axis, &value) in corner.place.iter().enumerate() {
                writing.put(self.placed(value, axis, bits), bits);
            }
            writing.put(scaled(tone, wide), wide);
            writing.align();
        }
        writing.commit(out)
    }

    /// The greys of the line through `first` and `other` along component `axis`, colours raw, in
    /// `space`, at the renderer's ramp points over what that component decodes to as
    /// [`Self::span`] tells of [`Self::range`]; none where the line has no length there
    /// (8.7.4.5.3, 8.7.4.5.5).
    fn ramp(
        &self,
        job: &Job<'_>,
        space: &Rc<Space>,
        (first, other, axis): ([i64; VALUES], [i64; VALUES], usize),
    ) -> Result<Option<Vec<u16>>, PdfError> {
        let mut converter = self.converter(job, space)?;
        let (from, to) = (self.decoded(&first), self.decoded(&other));
        let (Some(&start), Some(&end)) = (from.get(axis), to.get(axis)) else {
            return Ok(None);
        };
        let given = self.span(axis, self.range);
        let count = self.decode.len();
        let mut greys = Vec::new();
        // As a render reads a whole ramp.
        let read = granted(job, || {
            for step in 0..=RAMP_LAST {
                let Some(way) = ramp_input(given, step).minus(start).over(end.minus(start)) else {
                    return Ok(false);
                };
                let mut values = [Fixed::default(); VALUES];
                for ((slot, &low_value), &high_value) in values.iter_mut().zip(&from).zip(&to) {
                    *slot = low_value.plus(way.times(high_value.minus(low_value)));
                }
                let given_values = values.get(..count).unwrap_or_default();
                greys.push(grey(converter.rgb(job, given_values)?));
            }
            Ok(true)
        })?;
        self.converter.set(Some(converter));
        Ok(read.then_some(greys))
    }

    /// The next colour of `reading`, raw, held as [`MIXED`] tells; none past the end.
    fn raw(&self, reading: &mut Reading<'_>) -> Result<Option<[i64; VALUES]>, PdfError> {
        let mut colour = [0_i64; VALUES];
        for slot in colour.iter_mut().take(self.decode.len()) {
            let Some(found) = reading.field(self.layout.component)? else {
                return Ok(None);
            };
            *slot = i64::from(found).wrapping_shl(MIXED);
        }
        reading.colours = reading.colours.saturating_add(1);
        Ok(Some(
            self.projection
                .as_ref()
                .map_or(colour, |line| self.onto(line, &colour)),
        ))
    }

    /// Notes in `survey` the parts [`Self::cuts`] make of the triangle `corners`, whether the grey at
    /// a corner of one misses the greys of `corners` mixed there, and how often each must be split
    /// so that its greys mixed meet, as [`Self::misses`] tells.
    fn sliced(
        &self,
        (job, converter): (&Job<'_>, &mut Converter),
        survey: &mut Survey,
        corners: &[Corner; 3],
    ) -> Result<(), PdfError> {
        if survey.stop.is_some() {
            return Ok(());
        }
        let points = self.points();
        let mut tones = [0_i64; 3];
        for (slot, corner) in tones.iter_mut().zip(corners) {
            *slot = self.tone(job, converter, &corner.colour)?;
        }
        let room = POINTS
            .checked_div(points)
            .unwrap_or_default()
            .saturating_sub(survey.count);
        let Some(parts) = self.pieces(job, (corners, tones), room)? else {
            (survey.stop, survey.missed) = (Some(Stop::Close), true);
            return Ok(());
        };
        for part in &parts {
            for &(corner, mixed) in part {
                let tone = self.tone(job, converter, &corner.colour)?;
                survey.missed |= tone.saturating_sub(mixed).abs() > STEP;
            }
            survey.count = survey.count.saturating_add(1);
            survey.fit(points);
            let three = part.map(|point| point.0);
            while survey.checks(points)
                && !self.meets_triangle((job, &mut *converter), &three, (survey.depth, STEP))?
            {
                survey.deepen(points);
            }
        }
        Ok(())
    }

    /// What component `axis` decodes to at the least and most values `range` (8.7.4.5.5).
    fn span(&self, axis: usize, range: [u32; 2]) -> [Fixed; 2] {
        range.map(|value| {
            let mut colour = [0_i64; VALUES];
            if let Some(slot) = colour.get_mut(axis) {
                *slot = i64::from(value).wrapping_shl(MIXED);
            }
            self.decoded(&colour).get(axis).copied().unwrap_or_default()
        })
    }

    /// The `Decode` of its coordinates written split, stretched as [`Self::beyond`] tells; none past
    /// the numbers the renderer holds (8.7.4.5.5).
    fn stretched(&self) -> Option<Vec<Object>> {
        let mut made = Vec::new();
        for (&[low, high], &[below, above]) in self.extent.iter().zip(&self.beyond) {
            let (from, to) = (i128::from(low.bits()), i128::from(high.bits()));
            let span = to.saturating_sub(from);
            let ends = [
                from.saturating_sub(span.saturating_mul(below)),
                to.saturating_add(span.saturating_mul(above)),
            ];
            for end in ends {
                made.push(number(Fixed::from_bits(i64::try_from(end).ok()?), PLACES));
            }
        }
        Some(made)
    }

    /// The sum of `weights` times what `colour`, raw, decodes to, in 64 fraction bits.
    fn sum(&self, weights: &[Fixed; VALUES], colour: &[i64; VALUES]) -> i128 {
        let values = self.decoded(colour);
        weights
            .iter()
            .zip(&values)
            .take(self.decode.len())
            .fold(0, |total, (weight, value)| {
                total.saturating_add(
                    i128::from(weight.bits()).saturating_mul(i128::from(value.bits())),
                )
            })
    }

    /// The sum of what the components `pair` names, each once, of `colour`, raw, decode to above
    /// their `Decode` low ends, times the most a component holds.
    fn summed(&self, pair: [usize; 2], colour: &[i64; VALUES]) -> i128 {
        let term = |at: usize| {
            let [low, high] = self.decode.get(at).copied().unwrap_or_default();
            let span = i128::from(high.bits()).saturating_sub(i128::from(low.bits()));
            let value = colour
                .get(at)
                .copied()
                .unwrap_or_default()
                .wrapping_shr(MIXED);
            span.saturating_mul(i128::from(value))
        };
        let [one, two] = pair;
        let other = if two == one { 0 } else { term(two) };
        term(one).saturating_add(other)
    }

    /// What its triangles or patches, in `space`, show in `job`, their greys converted within the
    /// work `checks` has left.
    fn surveyed(
        &self,
        job: &Job<'_>,
        space: &Rc<Space>,
        checks: &Checks,
    ) -> Result<Survey, PdfError> {
        let mut reading = Reading {
            colours: 0,
            count: 0,
            data: self.open(job)?,
            held: 0,
        };
        let mut survey = Survey {
            per: self.per(),
            ..Survey::default()
        };
        let count = self.decode.len();
        let mut converter = self.converter(job, space)?;
        let drawing = &mut converter;
        // To the end, or where the renderer stops.
        let points = self.points();
        let _read: Option<()> = if self.layout.kind < 6 {
            let mut each = |corners: &[Corner; 3]| {
                for corner in corners {
                    survey.see(&corner.colour, count);
                }
                if self.cuts.is_empty() {
                    survey.count = survey.count.saturating_add(1);
                    survey.fit(points);
                }
                let given = (&mut *drawing, &mut survey, checks);
                Self::charged((job, given), |shared, found| {
                    if !self.cuts.is_empty() {
                        return self.sliced((job, shared), found, corners);
                    }
                    let mut level = (found.depth, TOLERANCE);
                    while found.checks(points)
                        && !self.meets_triangle((job, &mut *shared), corners, level)?
                    {
                        found.deepen(points);
                        level.0 = found.depth;
                    }
                    level = (found.depth, STEP.saturating_mul(2));
                    if found.stop == Some(Stop::Close)
                        && !self.meets_triangle((job, &mut *shared), corners, level)?
                    {
                        found.stop = Some(Stop::Astray);
                    }
                    Ok(())
                })
            };
            let drawn = self.triangles(job, &mut reading, &mut each);
            readable(strictly(job.objects, drawn)?)?
        } else {
            let mut each = |patch: &Patch, edge: usize| {
                survey.count = survey.count.saturating_add(1);
                survey.shared |= 1_u8
                    .checked_shl(u32::try_from(edge).unwrap_or(0))
                    .unwrap_or(0);
                for colour in &patch.colours {
                    survey.see(colour, count);
                }
                survey.folded |= folds(&patch.net);
                for point in patch.net.iter().flatten() {
                    let bounds = survey.over.iter_mut().zip(&mut survey.under);
                    for ((over, under), &value) in bounds.zip(point) {
                        *over = (*over).max(value);
                        *under = (*under).min(value);
                    }
                }
                survey.fit(points);
                let given = (&mut *drawing, &mut survey, checks);
                Self::charged((job, given), |shared, found| {
                    while found.checks(points)
                        && !self.meets_patch((job, &mut *shared), patch, found.depth)?
                    {
                        found.deepen(points);
                    }
                    Ok(())
                })
            };
            let drawn = self.patches(&mut reading, &mut each);
            readable(strictly(job.objects, drawn)?)?
        };
        self.converter.set(Some(converter));
        survey.colours = reading.colours;
        Ok(survey)
    }

    /// The grey of `colour`, raw as [`MIXED`] tells.
    fn tone(
        &self,
        job: &Job<'_>,
        converter: &mut Converter,
        colour: &[i64; VALUES],
    ) -> Result<i64, PdfError> {
        if let Some(ref anchors) = self.anchors {
            return Ok(anchors.tone(colour, self.decode.len()));
        }
        let values = self.decoded(colour);
        let given = values.get(..self.decode.len()).unwrap_or_default();
        Ok(i64::from(grey(converter.rgb(job, given)?)))
    }

    /// Gives `each` the triangles of the data of `reading`, a type 4 or 5 mesh, as the renderer
    /// draws them, in its order, to the end; malformed where it stops (8.7.4.5.5, 8.7.4.5.6).
    fn triangles(
        &self,
        job: &Job<'_>,
        reading: &mut Reading<'_>,
        each: &mut dyn FnMut(&[Corner; 3]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        if self.layout.kind == 5 {
            return self.lattice(job, reading, each);
        }
        let malformed = || job.objects.malformed();
        let flag = self.layout.flag;
        let mut corners = [Corner::default(); 3];
        let mut started = false;
        while let Some(head) = reading.byte()? {
            (reading.held, reading.count) = (u64::from(head), 8);
            let kind = reading.field(flag)?.ok_or_else(malformed)?;
            let next = self.corner(reading)?.ok_or_else(malformed)?;
            reading.count = 0;
            let [first, second, third] = corners;
            corners = match kind {
                0 => {
                    let mut fresh = [next; 3];
                    for slot in fresh.iter_mut().skip(1) {
                        let found = match reading.field(flag)? {
                            Some(_) => self.corner(reading)?,
                            None => None,
                        };
                        *slot = found.ok_or_else(malformed)?;
                        reading.count = 0;
                    }
                    started = true;
                    fresh
                }
                1 if started => [second, third, next],
                2 if started => [first, third, next],
                _ => return Err(malformed()),
            };
            each(&corners)?;
        }
        Ok(())
    }

    /// The bits a coordinate is written in split: as [`widened`] tells, or where [`Self::beyond`]
    /// stretches its `Decode`, the fewest that hold its steps as finely.
    fn wide(&self) -> u32 {
        let spans = self.beyond.iter().fold(0_i128, |most, &[below, above]| {
            most.max(below.saturating_add(above))
        });
        let finer = 128_u32.saturating_sub(spans.leading_zeros());
        let wanted = self.layout.coordinate.saturating_add(finer);
        let least = widened(self.layout.coordinate);
        [least, 24, 32]
            .into_iter()
            .find(|&bits| bits >= least && bits >= wanted)
            .unwrap_or(32)
    }

    /// Writes it to `out`, its colours in `space` grey, in `job`.
    fn written(
        &self,
        job: &Job<'_>,
        space: &Rc<Space>,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        let mut converter = self.converter(job, space)?;
        let mut packed = Vec::new();
        let deflate = Deflate::new(&mut packed);
        // Its header is the deflated data's alone.
        if !self.flate {
            packed.clear();
        }
        let mut writing = Writing {
            count: 0,
            deflate,
            flate: self.flate,
            held: 0,
            item: Vec::new(),
            packed,
            plain: 0,
        };
        let mut reading = Reading {
            colours: 0,
            count: 0,
            data: self.open(job)?,
            held: 0,
        };
        if let Way::Split(depth) = self.way {
            let drawing = &mut converter;
            // To the end, or where the renderer stops.
            let _read: Option<()> = if self.layout.kind < 6 {
                let mut each = |corners: &[Corner; 3]| {
                    let mut tones = [0_i64; 3];
                    for (slot, corner) in tones.iter_mut().zip(corners) {
                        *slot = self.tone(job, drawing, &corner.colour)?;
                    }
                    if self.cuts.is_empty() {
                        let given = (job, &mut *drawing);
                        return self.put_triangle(
                            given,
                            (corners, tones, depth),
                            (&mut writing, &mut *out),
                        );
                    }
                    let parts = self.pieces(job, (corners, tones), POINTS)?;
                    for part in parts.ok_or_else(|| job.limit())? {
                        let three = part.map(|point| point.0);
                        let mut greys = [0_i64; 3];
                        for (slot, corner) in greys.iter_mut().zip(&three) {
                            *slot = self.tone(job, drawing, &corner.colour)?;
                        }
                        let given = (job, &mut *drawing);
                        let next = (&three, greys, depth);
                        self.put_triangle(given, next, (&mut writing, &mut *out))?;
                    }
                    Ok(())
                };
                let drawn = self.triangles(job, &mut reading, &mut each);
                readable(strictly(job.objects, drawn)?)?
            } else {
                let mut each = |patch: &Patch, _edge: usize| {
                    let mut tones = [0_i64; 4];
                    for (slot, colour) in tones.iter_mut().zip(&patch.colours) {
                        *slot = self.tone(job, drawing, colour)?;
                    }
                    let given = (job, &mut *drawing);
                    self.put_patch(given, (patch, tones, depth), (&mut writing, &mut *out))
                };
                let drawn = self.patches(&mut reading, &mut each);
                readable(strictly(job.objects, drawn)?)?
            };
            self.plain.set(writing.plain);
            self.converter.set(Some(converter));
            return writing.finish(out);
        }
        self.grid.set([0; 2]);
        // An item the data ends within is not drawn, nor written (8.7.4.5); its colours take the work
        // a render may take.
        granted(job, || {
            let (mut free, mut count) = (None, 0_usize);
            loop {
                let next = self.item((job, &mut converter), &mut reading, &mut writing, &mut free);
                if !readable(strictly(job.objects, next)?)?.is_some_and(|more| more) {
                    break;
                }
                writing.commit(out)?;
                count = count.saturating_add(1);
            }
            // Strict, a lattice's last row ends whole, as a render's must (8.7.4.5.6).
            let row = self.layout.row;
            if job.objects.strict() && self.layout.kind == 5 && count.checked_rem(row) != Some(0) {
                return Err(job.objects.malformed());
            }
            Ok(())
        })?;
        self.plain.set(writing.plain);
        self.converter.set(Some(converter));
        writing.finish(out)
    }
}

impl Survey {
    /// Whether a part of `points` is checked: none once one misses split as far as they may be;
    /// where they may not be split, only while the colours lie on a line, for it.
    fn checks(&self, points: u64) -> bool {
        self.stop.is_none() && (!self.off || within(self.count, points, (0, self.per)))
    }

    /// Splits each part once more, of `points`, or where they may be split no further, notes that a
    /// part misses still.
    fn deepen(&mut self, points: u64) {
        self.missed = true;
        let deeper = self.depth.saturating_add(1);
        if deeper <= DEPTH && within(self.count, points, (deeper, self.per)) {
            self.depth = deeper;
        } else {
            self.stop = self.stop.or(Some(Stop::Close));
        }
    }

    /// Splits each part, of `points`, as many times as all may be written split; fewer than it found
    /// they must be, noting that a part misses still.
    fn fit(&mut self, points: u64) {
        while self.depth > 0 && !within(self.count, points, (self.depth, self.per)) {
            self.depth = self.depth.saturating_sub(1);
            self.stop = self.stop.or(Some(Stop::Close));
        }
    }

    /// The colours `first` and `other` of the line all lie on, raw; none where they do not.
    const fn line(&self) -> Option<([i64; VALUES], [i64; VALUES])> {
        match (self.first, self.other, self.off) {
            (Some(first), Some((other, _)), false) => Some((first, other)),
            _ => None,
        }
    }

    /// The least and most values read of component `axis`.
    fn range(&self, axis: usize) -> [u32; 2] {
        [self.least, self.most].map(|ends| {
            let found = ends.get(axis).copied().unwrap_or_default();
            u32::try_from(found.wrapping_shr(MIXED)).unwrap_or_default()
        })
    }

    /// Notes `colour`, raw, of `count` components.
    fn see(&mut self, colour: &[i64; VALUES], count: usize) {
        let Some(first) = self.first else {
            (self.first, self.least, self.most) = (Some(*colour), *colour, *colour);
            return;
        };
        let ends = self.least.iter_mut().zip(&mut self.most);
        for ((least, most), &value) in ends.zip(colour) {
            (*least, *most) = ((*least).min(value), (*most).max(value));
        }
        if self.off {
            return;
        }
        let moved = |one: &[i64; VALUES], at: usize| {
            let [Some(&value), Some(&from)] = [one.get(at), first.get(at)] else {
                return 0;
            };
            i128::from(value.saturating_sub(from))
        };
        if let Some((other, axis)) = self.other {
            let (rise, run) = (moved(&other, axis), moved(colour, axis));
            // On it where each component moves as far for that one as for the other.
            self.off = (0..count).any(|at| {
                moved(colour, at).saturating_mul(rise) != run.saturating_mul(moved(&other, at))
            });
            return;
        }
        let farthest = (0..count)
            .map(|at| (moved(colour, at).saturating_abs(), at))
            .max_by_key(|pair| pair.0)
            .filter(|pair| pair.0 > 0);
        if let Some((_, axis)) = farthest {
            self.other = Some((*colour, axis));
        }
    }
}

impl Reading<'_> {
    /// The next byte; none at the end.
    fn byte(&mut self) -> Result<Option<u8>, PdfError> {
        let mut one = [0_u8];
        let count = self.data.pull(&mut one)?;
        Ok(one.first().copied().filter(|_byte| count > 0))
    }

    /// The next number of `width` bits, at most 32; none past the end.
    fn field(&mut self, width: u32) -> Result<Option<u32>, PdfError> {
        while self.count < width {
            let Some(next) = self.byte()? else {
                return Ok(None);
            };
            self.held = self.held.wrapping_shl(8) | u64::from(next);
            self.count = self.count.saturating_add(8);
        }
        self.count = self.count.saturating_sub(width);
        let mask = u64::from(top(width));
        Ok(u32::try_from(self.held.wrapping_shr(self.count) & mask).ok())
    }
}

impl Writing {
    /// Pads the item to a whole byte.
    fn align(&mut self) {
        if self.count > 0 {
            let shift = 8_u32.saturating_sub(self.count);
            self.item
                .push(u8::try_from(self.held.wrapping_shl(shift) & 0xFF).unwrap_or(0));
            (self.held, self.count) = (0, 0);
        }
    }

    /// Deflates the item, or when plain gathers it, giving what is gathered to `out`.
    fn commit(
        &mut self,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        self.plain = self.plain.saturating_add(size(self.item.len()));
        if self.flate {
            self.deflate.write(&self.item, &mut self.packed);
        } else {
            self.packed.extend_from_slice(&self.item);
        }
        self.item.clear();
        if self.packed.len() >= CHUNK {
            out(&self.packed)?;
            self.packed.clear();
        }
        Ok(())
    }

    /// Ends the data.
    fn finish(
        mut self,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        if self.flate {
            self.deflate.finish(&mut self.packed);
        }
        out(&self.packed)
    }

    /// Writes `value` in `width` bits.
    fn put(&mut self, value: u32, width: u32) {
        self.held = self.held.wrapping_shl(width) | u64::from(value);
        self.count = self.count.saturating_add(width);
        while self.count >= 8 {
            self.count = self.count.saturating_sub(8);
            self.item
                .push(u8::try_from(self.held.wrapping_shr(self.count) & 0xFF).unwrap_or(0));
        }
    }
}

/// The mesh `entries` and `data` of `run`, drawn with `resources` and `intent`, its colours in
/// its vertices grey, of 8 bits at least, or as [`Way`] tells, deflated where smaller from PDF 1.2,
/// or of an `Indexed` space, its table (7.4.4); none for one grey already or that cannot be read,
/// but in `DeviceGray` in the `DefaultGray` that stands for it there, which grey resources no
/// longer hold (8.6.5.6).
pub(super) fn change<'run>(
    run: &Rewrite<'run>,
    (overlay, ramps, checks): (&Arc<Overlay>, &Checked, [&Checks; 2]),
    (resources, intent, entries): (&Resources, Intent, &Dictionary),
    data: &Data,
) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
    // A null one is none (7.3.7); one that cannot be read stays.
    let function = kept(listed((run.objects, overlay), entries, b"Function"))?;
    if !matches!(function, Some(Object::Null)) {
        return Ok(None);
    }
    let made = greyed(
        run,
        (overlay, ramps, checks),
        (resources, intent, entries),
        data,
    )?;
    if made.is_some() || matches!(*resources.object, Object::Null) {
        return Ok(made);
    }
    let owner = Object::Dictionary(entries.clone());
    let stood = resources.within((run.objects, overlay, run.progress), |job| {
        let family = data::entry(job, &owner, b"ColorSpace")?;
        standing(job, resources, entries, data::name(family.value()))
    });
    Ok(readable(stood)?
        .flatten()
        .map(|found| (found, Body::Kept(data.clone()))))
}

/// [`settled`] of `made`, written by `run`; past the work `checks` has left to convert, settled as
/// the greys [`Mesh::anchors`] tell, which it then writes only where converting its own colours
/// takes, or at the grid's work for each would take, more than the work `tries` has left, or a
/// job's; none where it cannot be read.
fn chosen(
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

/// Chooses how `made`, written by `run`, writes its colours, of `initial`, as [`Way`] tells,
/// deflated where smaller from PDF 1.2: where greys mixed miss, or the ramp along the line the
/// colours lie on is not [`straight`], the smaller as written of that line, with its grey
/// function, and, where they miss, a split that holds, else either, else, as past the work of a
/// job, each its grey; that function and the length; none where it cannot be read (7.4.4).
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

/// `survey` of `made`, or where they hold better so, as then [`Mesh::cuts`] or [`Mesh::halving`]
/// tell, the survey of its triangles cut where their greys bend, or of its patches split in halves
/// only, along u or else v, where none shares an edge along one as one along the other, or of one
/// that may fold, its colours as [`Mesh::projection`] moves them, within the work `checks` has
/// left (8.7.4.5.5, 8.7.4.5.7).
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

/// What [`Mesh::surveyed`] tells of `made` within the work `checks` has left; the default past a
/// job's work; none where it cannot be read.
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

/// [`change`], but none for a mesh that stays in colour.
fn greyed<'run>(
    run: &Rewrite<'run>,
    (overlay, ramps, checks): (&Arc<Overlay>, &Checked, [&Checks; 2]),
    (resources, intent, entries): (&Resources, Intent, &Dictionary),
    data: &Data,
) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
    let objects = run.objects;
    let owner = Object::Dictionary(entries.clone());
    let Some(filters) = readable(stream::filters(objects, run.overlay, entries))? else {
        return Ok(None);
    };
    let Some(found) = resources.within((objects, overlay, run.progress), |job| {
        let recalled = &resources.recalled;
        recalled.spaced(|spaces| read(job, (spaces, resources, intent), &owner))
    })?
    else {
        return Ok(None);
    };
    if let Some(space) = found.indexed {
        // Its indices stay, so that each pixel rounds them as before (8.6.6.3).
        let mut changed: Dictionary = entries
            .iter()
            .filter(|pair| pair.0 != b"ColorSpace")
            .cloned()
            .collect();
        changed.push((b"ColorSpace".to_vec(), space));
        return Ok(Some((changed, Body::Kept(data.clone()))));
    }
    let mut made = Mesh {
        anchors: None,
        beyond: [[0; 2]; 2],
        bits: [0; 2],
        converter: Cell::new(None),
        cuts: Vec::new(),
        data: data.clone(),
        decode: found.decode,
        device: found.device,
        extent: found.extent,
        family: found.family,
        filters,
        flate: false,
        grid: Cell::new([0; 2]),
        halving: None,
        intent,
        layout: found.layout,
        objects,
        overlay: Arc::clone(overlay),
        plain: Cell::new(0),
        progress: run.progress,
        projection: None,
        range: [0; 2],
        resources: resources.clone(),
        way: Way::Each,
    };
    let Some((function, length)) = chosen(run, &mut made, (ramps, checks))? else {
        return Ok(None);
    };
    // Its last pass converts anew, holding no converter till then.
    drop(made.converter.take());
    let parted = matches!(made.way, Way::Split(_));
    let mut changed = uncoloured(entries, parted);
    let layout = made.layout;
    let stretched = made.beyond != [[0; 2]; 2];
    let mut bounds = made
        .stretched()
        .filter(|_found| stretched)
        .unwrap_or_else(|| found.places.iter().take(4).cloned().collect());
    let bits = if let Way::Line(axis) = made.way {
        bounds.extend(made.span(axis, made.range).map(|end| number(end, PLACES)));
        made.bits.get(1).copied().unwrap_or(ALONG)
    } else {
        bounds.extend([Object::Integer(0), Object::Integer(1)]);
        layout.component.max(LEAST)
    };
    if parted {
        let kind = if layout.kind < 6 { 4 } else { layout.kind };
        changed.extend([
            (b"ShadingType".to_vec(), Object::Integer(kind)),
            (b"BitsPerFlag".to_vec(), Object::Integer(8)),
        ]);
    }
    let placed = if parted {
        made.wide()
    } else {
        made.bits.first().copied().unwrap_or(layout.coordinate)
    };
    changed.extend([
        (
            b"BitsPerCoordinate".to_vec(),
            Object::Integer(i64::from(placed)),
        ),
        (
            b"BitsPerComponent".to_vec(),
            Object::Integer(i64::from(bits)),
        ),
        (b"ColorSpace".to_vec(), Object::Name(b"DeviceGray".to_vec())),
        (b"Decode".to_vec(), Object::Array(bounds)),
    ]);
    if let Some(grey_function) = function {
        changed.push((b"Function".to_vec(), grey_function));
    }
    if made.flate {
        changed.push((b"Filter".to_vec(), Object::Name(b"FlateDecode".to_vec())));
    }
    if let Some(behind) = found.behind {
        changed.push((b"Background".to_vec(), behind));
    }
    Ok(Some((changed, Body::Made(length, Box::new(made)))))
}

/// Whether the mesh dictionary `owner`, drawn with `resources` and `intent`, stays as it is.
pub(super) fn stays(
    job: &Job<'_>,
    drawing: (&mut Spaces, &Resources, Intent),
    owner: &Object,
) -> Result<bool, PdfError> {
    Ok(read(job, drawing, owner)?.is_none())
}

/// What the mesh dictionary `owner`, drawn with `resources` and `intent`, says of its data; none
/// where it cannot be read, paints nothing or the renderer refuses it, and so stays (8.6.6.4,
/// 8.7.4.3, 8.7.4.5.5 to 8.7.4.5.8).
fn read(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Resources, Intent),
    owner: &Object,
) -> Result<Option<Read>, PdfError> {
    let Object::Integer(kind @ 4..=7) = *data::entry(job, owner, b"ShadingType")?.value() else {
        return Ok(None);
    };
    let Some(laid) = widths(job, owner, kind)? else {
        return Ok(None);
    };
    let scope = resources.scope(job)?;
    let family = data::entry(job, owner, b"ColorSpace")?;
    if data::name(family.value()) == Some(b"DeviceGray".as_slice())
        && !defaulted(job, &scope, &GRAY)?
    {
        return Ok(None);
    }
    let Some(space) = readable(colour::resolve(job, spaces, &scope, &family))? else {
        return Ok(None);
    };
    let device = match data::name(family.value()) {
        Some(b"DeviceRGB") => !defaulted(job, &scope, &[b"DefaultRGB"])?,
        Some(b"DeviceCMYK") => !defaulted(job, &scope, &[b"DefaultCMYK"])?,
        Some(_) | None => false,
    };
    if !space.marks() {
        return Ok(None);
    }
    let behind = match background(job, (&space, intent), owner)? {
        Behind::Absent => None,
        Behind::Grey(found) => Some(found),
        Behind::Refused => return Ok(None),
    };
    let wanted = space.components();
    if !laid.holds(wanted) {
        return Ok(None);
    }
    let Some(pairs) = readable(shading::mesh_decode(job, owner, wanted.saturating_add(2)))? else {
        return Ok(None);
    };
    let indexed = if space.highest().is_some() {
        let lazy = Lazy::new(resources);
        let Some(found) = greyed_space(job, (spaces, &lazy, intent), family.value())? else {
            return Ok(None);
        };
        Some(found)
    } else {
        None
    };
    // As given, so that its points stay where they are.
    let listed = data::entry(job, owner, b"Decode")?;
    let mut places = Vec::new();
    for item in data::items(listed.value())
        .unwrap_or_default()
        .iter()
        .take(wanted.saturating_add(2).saturating_mul(2))
    {
        places.push(data::resolve(job, item)?.value().clone());
    }
    Ok(Some(Read {
        behind,
        decode: pairs.get(2..).unwrap_or_default().to_vec(),
        device,
        extent: from_fn(|axis| pairs.get(axis).copied().unwrap_or_default()),
        family: family.value().clone(),
        indexed,
        layout: Layout {
            component: laid.component,
            coordinate: laid.coordinate,
            flag: laid.flag,
            kind,
            row: laid.row,
        },
        places,
    }))
}

/// The point at `across` and `down` of `net`.
fn at(net: &[[[i128; 2]; 4]; 4], across: usize, down: usize) -> [i128; 2] {
    net.get(across)
        .and_then(|line| line.get(down))
        .copied()
        .unwrap_or_default()
}

/// The spans of the `Decode` of coordinates of `bits` to add below and above it, across and down,
/// so that the points `survey` found lie within it (8.7.4.5.5).
fn beyond(survey: &Survey, bits: u32) -> [[i128; 2]; 2] {
    let span = i128::from(top(bits)).saturating_mul(PLACED);
    let spans = |past: i128| {
        past.saturating_add(span.saturating_sub(1))
            .checked_div(span)
            .unwrap_or_default()
            .max(0)
    };
    from_fn(|axis| {
        let low = survey.under.get(axis).copied().unwrap_or_default();
        let high = survey.over.get(axis).copied().unwrap_or_default();
        [
            spans(low.saturating_neg()),
            spans(high.saturating_sub(span)),
        ]
    })
}

/// Of a type `kind` mesh, after an item of `flag` that follows those `free` tells, how many next
/// take any flag; `free` none before the first the renderer reads; none where it stops (8.7.4.5.5,
/// 8.7.4.5.7).
const fn follows(kind: i64, flag: u32, free: Option<u8>) -> Option<u8> {
    match (free, flag) {
        (Some(left @ 1..), _) => Some(left.saturating_sub(1)),
        (_, 0) => Some(if kind == 4 { 2 } else { 0 }),
        (Some(_), 1 | 2) => Some(0),
        (Some(_), 3) if kind > 4 => Some(0),
        _ => None,
    }
}

/// Whether the patch of `net` may fold over itself: the coefficients of its Jacobian, the cross
/// product of its derivatives along u and v, as a Bernstein polynomial of degree 5 in each, scaled,
/// take both signs (8.7.4.5.7).
fn folds(net: &[[[i128; 2]; 4]; 4]) -> bool {
    const SQUARE: [i128; 3] = [1, 2, 1];
    const CUBE: [i128; 4] = [1, 3, 3, 1];
    let step = |[one_across, one_down]: [i128; 2], [two_across, two_down]: [i128; 2]| {
        [
            two_across.saturating_sub(one_across),
            two_down.saturating_sub(one_down),
        ]
    };
    let mut signs = [false; 2];
    for across in 0..6_usize {
        for down in 0..6_usize {
            let mut total = 0_i128;
            for (wide, &wide_weight) in SQUARE.iter().enumerate() {
                for (tall, &tall_weight) in CUBE.iter().enumerate() {
                    let (Some(other_wide), Some(other_tall)) =
                        (across.checked_sub(wide), down.checked_sub(tall))
                    else {
                        continue;
                    };
                    let (Some(&other_wide_weight), Some(&other_tall_weight)) =
                        (CUBE.get(other_wide), SQUARE.get(other_tall))
                    else {
                        continue;
                    };
                    let [u_across, u_down] =
                        step(at(net, wide, tall), at(net, wide.saturating_add(1), tall));
                    let [v_across, v_down] = step(
                        at(net, other_wide, other_tall),
                        at(net, other_wide, other_tall.saturating_add(1)),
                    );
                    let cross = u_across
                        .saturating_mul(v_down)
                        .saturating_sub(u_down.saturating_mul(v_across));
                    let weight = wide_weight
                        .saturating_mul(tall_weight)
                        .saturating_mul(other_wide_weight)
                        .saturating_mul(other_tall_weight);
                    total = total.saturating_add(cross.saturating_mul(weight));
                }
            }
            if let Some(slot) = signs
                .get_mut(usize::from(total > 0))
                .filter(|_slot| total != 0)
            {
                *slot = true;
            }
        }
    }
    signs == [true; 2]
}

/// The four triangles the middles of the sides of `corners` split it into, the middle one last
/// (8.7.4.5.5).
fn fourths(corners: &[Corner; 3]) -> [[Corner; 3]; 4] {
    let [one, two, three] = *corners;
    let (near, far, back) = (
        middle(&one, &two),
        middle(&two, &three),
        middle(&three, &one),
    );
    [
        [one, near, back],
        [near, two, far],
        [back, far, three],
        [near, far, back],
    ]
}

/// The halves of the cubic of `points`, split at its middle (8.7.4.5.7).
fn halves(points: [[i128; 2]; 4]) -> [[[i128; 2]; 4]; 2] {
    let half = |one: [i128; 2], other: [i128; 2]| {
        let ([first, second], [third, fourth]) = (one, other);
        [
            first.saturating_add(third) >> 1_u32,
            second.saturating_add(fourth) >> 1_u32,
        ]
    };
    let [start, near, far, end] = points;
    let (one, two, three) = (half(start, near), half(near, far), half(far, end));
    let (four, five) = (half(one, two), half(two, three));
    let six = half(four, five);
    [[start, one, four, six], [six, five, three, end]]
}

/// The colour halfway from `one` to `other`.
fn mean(one: &[i64; VALUES], other: &[i64; VALUES]) -> [i64; VALUES] {
    let mut made = [0_i64; VALUES];
    for ((slot, &from), &to) in made.iter_mut().zip(one).zip(other) {
        *slot = from.saturating_add(to) >> 1_u32;
    }
    made
}

/// The middle of the side from `one` to `other`: where, and the colours mixed (8.7.4.5.5).
fn middle(one: &Corner, other: &Corner) -> Corner {
    let mut place = [0_i128; 2];
    for ((slot, &from), &to) in place.iter_mut().zip(&one.place).zip(&other.place) {
        *slot = from.saturating_add(to) >> 1_u32;
    }
    Corner {
        colour: mean(&one.colour, &other.colour),
        place,
    }
}

/// The corner held as `values`: its point, then its colour.
fn unkept(values: &[i64]) -> Corner {
    let mut made = Corner::default();
    for (slot, &value) in made.place.iter_mut().zip(values) {
        *slot = i128::from(value);
    }
    for (slot, &value) in made
        .colour
        .iter_mut()
        .zip(values.get(2..).unwrap_or_default())
    {
        *slot = value;
    }
    made
}

/// `patch` split at u and v one half, by v and then u (8.7.4.5.8).
fn quarters(patch: &Patch) -> [Patch; 4] {
    // Each line along u halved, then each half's along v.
    let mut sides = [[[[0_i128; 2]; 4]; 4]; 2];
    for down in 0..4 {
        let line = from_fn(|across| at(&patch.net, across, down));
        for (side, half) in sides.iter_mut().zip(halves(line)) {
            for (column, point) in side.iter_mut().zip(half) {
                if let Some(slot) = column.get_mut(down) {
                    *slot = point;
                }
            }
        }
    }
    let mut nets = [[[[0_i128; 2]; 4]; 4]; 4];
    for (left, side) in (0_usize..).zip(&sides) {
        for (across, &column) in side.iter().enumerate() {
            for (low, half) in (0_usize..).zip(halves(column)) {
                let place = low.saturating_mul(2).saturating_add(left);
                if let Some(slot) = nets.get_mut(place).and_then(|net| net.get_mut(across)) {
                    *slot = half;
                }
            }
        }
    }
    let [first, second, third, fourth] = patch.colours;
    let (before, above, after, below) = (
        mean(&first, &second),
        mean(&second, &third),
        mean(&third, &fourth),
        mean(&fourth, &first),
    );
    let centre = mean(&mean(&first, &third), &mean(&second, &fourth));
    let colours = [
        [first, before, centre, below],
        [below, centre, after, fourth],
        [before, second, above, centre],
        [centre, above, third, after],
    ];
    let [one, two, three, four] = nets;
    let [five, six, seven, eight] = colours;
    [
        Patch {
            colours: five,
            net: one,
        },
        Patch {
            colours: six,
            net: two,
        },
        Patch {
            colours: seven,
            net: three,
        },
        Patch {
            colours: eight,
            net: four,
        },
    ]
}

/// Of the mesh dictionary `entries`, those its data turned grey keeps: not those of its colours,
/// coordinates or filters, nor its null `Function`, nor, where it is `parted`, of its layout.
fn uncoloured(entries: &Dictionary, parted: bool) -> Dictionary {
    entries
        .iter()
        .filter(|pair| {
            let key = pair.0.as_slice();
            let laid = matches!(key, b"BitsPerFlag" | b"ShadingType" | b"VerticesPerRow");
            let dropped = matches!(
                key,
                b"Background"
                    | b"BitsPerComponent"
                    | b"BitsPerCoordinate"
                    | b"ColorSpace"
                    | b"DL"
                    | b"Decode"
                    | b"DecodeParms"
                    | b"Filter"
                    | b"Function"
            );
            !(dropped || (parted && laid))
        })
        .cloned()
        .collect()
}

/// Puts in `points`, a Coons patch's in the stream's order, the four inner ones its edges imply,
/// as the renderer does (8.7.4.5.7).
fn raise(points: &mut [[i128; 2]; 16]) {
    let edge = *points;
    for (corner, slot) in (0..12_usize).step_by(3).zip(points.iter_mut().skip(12)) {
        let on = |offset: usize| {
            corner
                .saturating_add(offset)
                .checked_rem(12)
                .and_then(|index| edge.get(index))
                .copied()
                .unwrap_or_default()
        };
        let terms = [
            (-4_i128, on(0)),
            (6, on(1)),
            (6, on(11)),
            (-2, on(3)),
            (-2, on(9)),
            (3, on(4)),
            (3, on(8)),
            (-1, on(6)),
        ];
        let mut sums = [0_i128; 2];
        for (weight, point) in terms {
            for (sum, value) in sums.iter_mut().zip(point) {
                *sum = sum.saturating_add(weight.saturating_mul(value));
            }
        }
        *slot = sums.map(|sum| quotient(sum, 9).unwrap_or_default());
    }
}

/// `tone`, a 16-bit grey, in `wide` bits, rounded.
fn scaled(tone: i64, wide: u32) -> u32 {
    let most = top(wide);
    let found = u64::try_from(tone)
        .unwrap_or_default()
        .saturating_mul(u64::from(most))
        .saturating_add(0x7FFF)
        .checked_div(0xFFFF)
        .unwrap_or(0);
    u32::try_from(found).unwrap_or(most)
}

/// Splits each of the `count` parts of `made`, its triangles cut as [`Mesh::cuts`] tell, `depth`
/// times, or fewer, down to `least`, the most within [`POINTS`] whose data, plain, is within the
/// work of a job and `limit`: its length as `run` writes it, as [`measured`] tells; none, it
/// unsplit, where none is.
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

/// Whether the greys [`ramped`] reads of `made` along `line`, held in `held`, are not
/// [`straight`]; as `ramps` tells where the last check read alike, which it then tells of this
/// one.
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

/// The greys [`Mesh::ramp`] reads of `made` along `line`; none where it reads none or runs out
/// of a job's work.
fn ramped(
    made: &Mesh<'_>,
    line: &([i64; VALUES], [i64; VALUES], usize),
) -> Result<Option<Vec<u16>>, PdfError> {
    match made.drawn(|job, space| made.ramp(job, space, *line)) {
        Err(error) if error.code() == ErrorCode::LimitExceeded => Ok(None),
        other => Ok(readable(other)?.flatten()),
    }
}

/// Whether `greys`, evenly spaced, lie within [`TOLERANCE`] of the straight line through the first
/// and last, so that greys mixed per vertex meet them (8.7.4.5.5).
fn straight(greys: &[u16]) -> bool {
    let (Some(&start), Some(&end)) = (greys.first(), greys.last()) else {
        return true;
    };
    let steps = i64::try_from(greys.len().saturating_sub(1)).unwrap_or(i64::MAX);
    let rise = i64::from(end).saturating_sub(i64::from(start));
    greys.iter().zip(0_i64..).all(|(&grey, step)| {
        let found = i64::from(grey)
            .saturating_sub(i64::from(start))
            .saturating_mul(steps);
        let expected = rise.saturating_mul(step);
        found.saturating_sub(expected).abs() <= TOLERANCE.saturating_mul(steps)
    })
}

/// `result`, but where `objects` are strict its [`ErrorCode::Malformed`] error, as a render's
/// fails (8.7.4.5).
fn strictly<T>(
    objects: Objects<'_>,
    result: Result<T, PdfError>,
) -> Result<Result<T, PdfError>, PdfError> {
    match result {
        Err(error) if objects.strict() && error.code() == ErrorCode::Malformed => Err(error),
        other => Ok(other),
    }
}

/// The length of `made` as `run` writes it, its colours greyed once: deflated where smaller from
/// PDF 1.2, as it then is, its coordinates and places along a line copied in the fewest bits that
/// hold them exactly; none where it cannot be read (7.4.4, 8.7.4.5.5).
fn packed(run: &Rewrite<'_>, made: &mut Mesh<'_>) -> Result<Option<u64>, PdfError> {
    made.bits = [made.layout.coordinate, made.along()];
    let found = measured(run, made)?;
    let [coordinates, places] = made.grid.get();
    let [low, high] = made.range;
    let [coordinate, along] = made.bits;
    let bits = [
        fewest(
            (coordinates, top(made.layout.coordinate)),
            (&[1, 2, 4, 8, 12, 16, 24, 32], coordinate),
        ),
        fewest(
            (places, high.saturating_sub(low)),
            (&[1, 2, 4, 8, 12, 16], along),
        ),
    ];
    if found.is_none() || matches!(made.way, Way::Split(_)) || bits == made.bits {
        return Ok(found);
    }
    made.bits = bits;
    measured(run, made)
}

/// The length of `made` as `run` writes it, as [`packed`] tells.
fn measured(run: &Rewrite<'_>, made: &mut Mesh<'_>) -> Result<Option<u64>, PdfError> {
    made.flate = since(run.version, 2);
    let Some(length) = readable(strictly(run.objects, measure(&*made))?)? else {
        return Ok(None);
    };
    let plain = made.plain.get();
    made.flate = made.flate && smaller(plain, length);
    Ok(Some(if made.flate { length } else { plain }))
}

/// The most a number of `bits` holds.
const fn top(bits: u32) -> u32 {
    u32::MAX >> 32_u32.saturating_sub(bits)
}

/// The bits a coordinate of `bits` is written in split: a multiple of them, so that `Decode` maps
/// each as before, 16 at least where one is (8.7.4.5.5).
fn widened(bits: u32) -> u32 {
    match bits {
        12 | 24 => 24,
        32 => 32,
        _ => bits.max(16),
    }
}

/// Whether `count` parts of `points` each, split `times` times, each split making two to the power
/// `per` parts, write no more than [`POINTS`].
fn within(count: u64, points: u64, (times, per): (u32, u32)) -> bool {
    let parts = 1_u64
        .checked_shl(times.saturating_mul(per))
        .unwrap_or(u64::MAX);
    count.saturating_mul(points).saturating_mul(parts) <= POINTS
}

/// Twice the area, signed, of the triangle of `places`.
const fn area(places: [[i128; 2]; 3]) -> i128 {
    let [
        [one_across, one_down],
        [two_across, two_down],
        [three_across, three_down],
    ] = places;
    let first = two_across
        .saturating_sub(one_across)
        .saturating_mul(three_down.saturating_sub(one_down));
    let second = two_down
        .saturating_sub(one_down)
        .saturating_mul(three_across.saturating_sub(one_across));
    first.saturating_sub(second)
}

/// The steps, apart from the ends, where the line through `greys`, evenly spaced, bends, as few as
/// found going along, so that each lies within `tolerance` of it.
fn bends(greys: &[u16], tolerance: i128) -> Vec<i64> {
    let mut made = Vec::new();
    let value = |at: usize| i128::from(greys.get(at).copied().unwrap_or_default());
    let (mut start, mut end) = (0_usize, 1_usize);
    // The least and most slopes the points between allow, as rises over runs.
    let (mut least, mut most): (Option<[i128; 2]>, Option<[i128; 2]>) = (None, None);
    while end < greys.len() {
        let run = i128::try_from(end.saturating_sub(start)).unwrap_or(i128::MAX);
        let rise = value(end).saturating_sub(value(start));
        let above =
            least.is_none_or(|[low, steps]| rise.saturating_mul(steps) >= low.saturating_mul(run));
        let below =
            most.is_none_or(|[high, steps]| rise.saturating_mul(steps) <= high.saturating_mul(run));
        if above && below {
            let (low, high) = (
                rise.saturating_sub(tolerance),
                rise.saturating_add(tolerance),
            );
            least = Some(least.map_or([low, run], |[found, steps]| {
                if low.saturating_mul(steps) > found.saturating_mul(run) {
                    [low, run]
                } else {
                    [found, steps]
                }
            }));
            most = Some(most.map_or([high, run], |[found, steps]| {
                if high.saturating_mul(steps) < found.saturating_mul(run) {
                    [high, run]
                } else {
                    [found, steps]
                }
            }));
            end = end.saturating_add(1);
        } else {
            start = end.saturating_sub(1);
            made.push(i64::try_from(start).unwrap_or(i64::MAX));
            (least, most) = (None, None);
        }
    }
    made
}

/// What lies `step` of `steps` along from the first of `ends` to the last.
fn along(ends: [Fixed; 2], step: i64, steps: i64) -> Fixed {
    let [from, to] = ends.map(|end| i128::from(end.bits()));
    let moved = quotient(
        to.saturating_sub(from).saturating_mul(i128::from(step)),
        i128::from(steps),
    );
    Fixed::from_bits(saturated(from.saturating_add(moved.unwrap_or_default())))
}

/// Where the greys `sample` gives along `ends` bend, as [`bends`] finds them in `steps` steps, each
/// group of bends a step or two apart found again between the steps beside it, so that it is found
/// nearer, at most `finer` times, else kept.
fn turns<F>(
    ends: [Fixed; 2],
    (steps, finer): (i64, u32),
    sample: &mut F,
) -> Result<Vec<Fixed>, PdfError>
where
    F: FnMut(Fixed) -> Result<u16, PdfError>,
{
    let mut greys = Vec::new();
    for step in 0..=steps {
        greys.push(sample(along(ends, step, steps))?);
    }
    let found = bends(&greys, i128::from(TOLERANCE));
    let mut made = Vec::new();
    let mut rest = found.as_slice();
    while let Some(&first) = rest.first() {
        let close = rest
            .windows(2)
            .take_while(|pair| matches!(**pair, [one, two] if two.saturating_sub(one) <= 2));
        let (group, others) = rest.split_at(close.count().saturating_add(1).min(rest.len()));
        rest = others;
        let last = group.last().copied().unwrap_or(first);
        let beside =
            [first.saturating_sub(1), last.saturating_add(1)].map(|step| along(ends, step, steps));
        let again = match finer.checked_sub(1) {
            Some(fewer) => turns(beside, (FINE, fewer), sample)?,
            None => Vec::new(),
        };
        if again.is_empty() {
            made.extend(group.iter().map(|&step| along(ends, step, steps)));
        } else {
            made.extend(again);
        }
    }
    Ok(made)
}

/// `patch` split in halves at u one half where `axis` is 0, else at v (8.7.4.5.8).
fn halved(patch: &Patch, axis: usize) -> [Patch; 2] {
    let mut nets = [[[[0_i128; 2]; 4]; 4]; 2];
    let spot = |line: usize, step: usize| {
        if axis == 0 {
            (step, line)
        } else {
            (line, step)
        }
    };
    for line in 0..4 {
        let points = from_fn(|step| {
            let (across, down) = spot(line, step);
            at(&patch.net, across, down)
        });
        for (net, half) in nets.iter_mut().zip(halves(points)) {
            for (step, point) in half.into_iter().enumerate() {
                let (across, down) = spot(line, step);
                if let Some(slot) = net.get_mut(across).and_then(|column| column.get_mut(down)) {
                    *slot = point;
                }
            }
        }
    }
    // Its corners at u and v 0 0, 0 1, 1 1 and 1 0.
    let [first, second, third, fourth] = patch.colours;
    let colours = if axis == 0 {
        let (low, high) = (mean(&first, &fourth), mean(&second, &third));
        [[first, second, high, low], [low, high, third, fourth]]
    } else {
        let (left, right) = (mean(&first, &second), mean(&fourth, &third));
        [[first, left, right, fourth], [left, second, third, right]]
    };
    let [one, two] = nets;
    let [three, four] = colours;
    [
        Patch {
            colours: three,
            net: one,
        },
        Patch {
            colours: four,
            net: two,
        },
    ]
}

/// Weights of 1 at `at`, else 0.
fn ones(at: [usize; 2]) -> [Fixed; VALUES] {
    let mut made = [Fixed::default(); VALUES];
    for index in at {
        if let Some(slot) = made.get_mut(index) {
            *slot = Fixed::from_i64(1);
        }
    }
    made
}

/// The least and most sums of `weights` times values within `ends`.
fn spanned(ends: &[[Fixed; 2]; VALUES], weights: &[Fixed; VALUES]) -> [Fixed; 2] {
    ends.iter().zip(weights).fold(
        [Fixed::default(); 2],
        |[least, most], (&[low, high], &weight)| {
            let (one, two) = (weight.times(low), weight.times(high));
            [least.plus(one.min(two)), most.plus(one.max(two))]
        },
    )
}

/// `tone`, encoded sRGB, weighed by `weight` hundredths, as [`grey`] weighs it.
fn weighed(tone: u16, weight: u32) -> u16 {
    let found = u32::from(tone).saturating_mul(weight).checked_div(100);
    u16::try_from(found.unwrap_or_default()).unwrap_or(u16::MAX)
}

/// The greatest common divisor of `one` and `other`; the other where one is 0.
fn common(one: u64, other: u64) -> u64 {
    let (mut high, mut low) = (one, other);
    while low != 0 {
        (high, low) = (low, high.checked_rem(low).unwrap_or(0));
    }
    high
}

/// The fewest of `widths`, `bits` at most, in which values of `divisor` over `span`, as
/// [`rescaled`] writes them, are exact; else `bits`.
fn fewest((divisor, span): (u64, u32), (widths, bits): (&[u32], u32)) -> u32 {
    let whole = u64::from(span);
    let steps = whole
        .checked_div(common(divisor, whole))
        .unwrap_or(1)
        .max(1);
    widths
        .iter()
        .copied()
        .find(|&width| width <= bits && u64::from(top(width)).checked_rem(steps) == Some(0))
        .unwrap_or(bits)
}

/// `value` over `span` in `bits`, rounded.
fn rescaled(value: u32, span: u32, bits: u32) -> u32 {
    let moved = u64::from(value).saturating_mul(u64::from(top(bits)));
    let found = moved
        .saturating_add(u64::from(span >> 1_u32))
        .checked_div(u64::from(span))
        .unwrap_or(0);
    let most = top(bits);
    u32::try_from(found).unwrap_or(most).min(most)
}
