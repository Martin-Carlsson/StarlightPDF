//! Meshes whose vertices hold colours, turned grey: each colour weighed into one component; where
//! greys mixed miss the grey of colours mixed, as the renderer mixes them, a place along the line all
//! lie on and a grey function, else every triangle and patch split alike; of an `Indexed` space,
//! its table; the rest copied (ISO 32000-2:2020, 8.6.6.3, 8.7.4.5.5 to 8.7.4.5.8).

use alloc::rc::Rc;
use alloc::sync::Arc;
use core::array::from_fn;
use core::cell::Cell;

use crate::crypto::sha2::sha256;
use crate::deflate::Deflate;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::progress::Progress;
use crate::pull::Pull;
use crate::render::colour::{self, Converter, Intent, Space, Spaces};
use crate::render::data::{self, Category};
use crate::render::fixed::{Fixed, quotient, saturated};
use crate::render::function::VALUES;
use crate::render::job::Job;
use crate::render::optimize::gray::shade::{
    PLACES, Packing, TOLERANCE, fitted, granted, number, written,
};
use crate::render::optimize::gray::{
    Behind, GRAY, Lazy, Resources, background, defaulted, depends, grey, listed, readable,
    space as greyed_space, standing,
};
use crate::render::optimize::kept;
use crate::render::optimize::resample::smaller;
use crate::render::shading::{self, NET, RAMP_LAST, ramp_input, widths};
use crate::store::Objects;
use crate::stream::{self, as_stored, staged};
use crate::writer::{Body, CHUNK, Make, Rewrite, measure, since, size};
use crate::{ErrorCode, PdfError};

/// The bits a place along a line is written in (8.7.4.5.5).
const ALONG: u32 = 16;

/// The times each triangle or patch of a mesh is split in four at most.
const DEPTH: u32 = 3;

/// The most points a mesh split writes: past them, each part is split fewer times, as the work of
/// drawing it grows with them.
const POINTS: u64 = 0x1_0000;

/// The fewest bits a grey component is written in: those that hold each grey a pixel shows
/// (8.7.4.5.5, 10.4.2.2).
const LEAST: u32 = 8;

/// The bits a colour's raw value is held above, so that the mixes of splits are exact.
const MIXED: u32 = DEPTH.saturating_mul(2);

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
    /// The spans of its coordinates' `Decode` added below and above, across and down, so that the
    /// points of split patches lie within it.
    beyond: [[i128; 2]; 2],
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
    /// The least and most values read of the component its places along a line are of.
    range: [u32; 2],
    /// The resources that draw it.
    resources: Resources,
    /// How its colours are written.
    way: Way,
}

/// Where written data goes.
type Out<'out> = &'out mut dyn FnMut(&[u8]) -> Result<(), PdfError>;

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
    /// Whether split as far as they may be, a part of one misses still.
    capped: bool,
    /// How many there are.
    count: u64,
    /// The fewest times each must be split so that in no part the greys mixed miss the grey of the
    /// colours mixed, as far as they may be.
    depth: u32,
    /// The first colour.
    first: Option<[i64; VALUES]>,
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
    /// The least of each.
    under: [i128; 2],
}

/// How a mesh's colours are written grey.
#[derive(Clone, Copy)]
enum Way {
    /// Each its grey.
    Each,
    /// Each its place along the line all lie on, its component at this place over the values it
    /// takes, of [`ALONG`] bits; a grey function goes along it.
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
            let found = colour
                .get(axis)
                .copied()
                .unwrap_or_default()
                .wrapping_shr(MIXED);
            let [low, high] = self.range.map(i128::from);
            let along = self.along();
            let most = i128::from(top(along));
            let moved = i128::from(found).saturating_sub(low).saturating_mul(most);
            let place = quotient(moved, high.saturating_sub(low)).unwrap_or_default();
            let clamped = place.clamp(0, most);
            writing.put(u32::try_from(clamped).unwrap_or_default(), along);
            return Ok(());
        }
        let wide = width.max(LEAST);
        writing.put(scaled(self.tone(job, converter, &colour)?, wide), wide);
        Ok(())
    }

    /// The next point and colour of `reading`, in their steps; none past the end.
    fn corner(&self, reading: &mut Reading<'_>) -> Result<Option<Corner>, PdfError> {
        let Some(place) = self.point(reading)? else {
            return Ok(None);
        };
        Ok(self.raw(reading)?.map(|colour| Corner { colour, place }))
    }

    /// The values `colour`, raw as [`MIXED`] tells, decodes to, as the renderer decodes them.
    fn decoded(&self, colour: &[i64; VALUES]) -> [Fixed; VALUES] {
        let width = self.layout.component;
        let most = i128::from(u32::MAX >> 32_u32.saturating_sub(width)).wrapping_shl(MIXED);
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
                writing.put(coordinate, layout.coordinate);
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
        let made = fitted(job, (given, greys), packing)?;
        Ok((!matches!(made, Object::Null)).then_some(made))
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
            return Ok(!self.misses(job, converter, &patch.colours, &PATCH)?);
        };
        for part in &quarters(patch) {
            if !self.meets_patch((job, &mut *converter), part, below)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether each part of `corners` split `level` times meets in grey the colours mixed, as
    /// [`Self::misses`] tells.
    fn meets_triangle(
        &self,
        (job, converter): (&Job<'_>, &mut Converter),
        corners: &[Corner; 3],
        level: u32,
    ) -> Result<bool, PdfError> {
        let Some(below) = level.checked_sub(1) else {
            let colours = corners.map(|corner| corner.colour);
            return Ok(!self.misses(job, converter, &colours, &TRIANGLE)?);
        };
        for part in &fourths(corners) {
            if !self.meets_triangle((job, &mut *converter), part, below)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether at any of `points`, weights in quarters over `colours`, the grey of the colours mixed
    /// misses their greys mixed by more than [`TOLERANCE`].
    fn misses(
        &self,
        job: &Job<'_>,
        converter: &mut Converter,
        colours: &[[i64; VALUES]],
        points: &[&[i64]],
    ) -> Result<bool, PdfError> {
        let mut tones = Vec::with_capacity(colours.len());
        for colour in colours {
            tones.push(self.tone(job, converter, colour)?);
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
            if found.saturating_sub(expected).abs() > TOLERANCE.saturating_mul(4) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Its data, decoded.
    fn open<'job>(&self, job: &Job<'job>) -> Result<Box<dyn Pull + 'job>, PdfError> {
        let objects = job.objects;
        let stored = as_stored(objects, &self.data)?;
        Ok(staged(objects, &job.overlay, stored, self.filters.clone())?.0)
    }

    /// Gives `each` the patches of the data of `reading`, a type 6 or 7 mesh, as the renderer draws
    /// them, in its order, to the end; malformed where it stops (8.7.4.5.7, 8.7.4.5.8).
    fn patches(
        &self,
        reading: &mut Reading<'_>,
        each: &mut dyn FnMut(&Patch) -> Result<(), PdfError>,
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
            each(&Patch { colours, net })?;
        }
        Ok(())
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
        let mut converter = Converter::new(job, space, self.intent)?;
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
        Ok(Some(colour))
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

    /// What its triangles or patches, in `space`, show in `job`.
    fn surveyed(&self, job: &Job<'_>, space: &Rc<Space>) -> Result<Survey, PdfError> {
        let mut converter = Converter::new(job, space, self.intent)?;
        let mut reading = Reading {
            count: 0,
            data: self.open(job)?,
            held: 0,
        };
        let mut survey = Survey::default();
        let count = self.decode.len();
        let drawing = &mut converter;
        // To the end, or where the renderer stops.
        let points = self.points();
        let _read: Option<()> = if self.layout.kind < 6 {
            let mut each = |corners: &[Corner; 3]| {
                survey.count = survey.count.saturating_add(1);
                for corner in corners {
                    survey.see(&corner.colour, count);
                }
                survey.fit(points);
                while survey.checks(points)
                    && !self.meets_triangle((job, &mut *drawing), corners, survey.depth)?
                {
                    survey.deepen(points);
                }
                Ok(())
            };
            let drawn = self.triangles(job, &mut reading, &mut each);
            readable(strictly(job.objects, drawn)?)?
        } else {
            let mut each = |patch: &Patch| {
                survey.count = survey.count.saturating_add(1);
                for colour in &patch.colours {
                    survey.see(colour, count);
                }
                for point in patch.net.iter().flatten() {
                    let bounds = survey.over.iter_mut().zip(&mut survey.under);
                    for ((over, under), &value) in bounds.zip(point) {
                        *over = (*over).max(value);
                        *under = (*under).min(value);
                    }
                }
                survey.fit(points);
                while survey.checks(points)
                    && !self.meets_patch((job, &mut *drawing), patch, survey.depth)?
                {
                    survey.deepen(points);
                }
                Ok(())
            };
            let drawn = self.patches(&mut reading, &mut each);
            readable(strictly(job.objects, drawn)?)?
        };
        Ok(survey)
    }

    /// The grey of `colour`, raw as [`MIXED`] tells.
    fn tone(
        &self,
        job: &Job<'_>,
        converter: &mut Converter,
        colour: &[i64; VALUES],
    ) -> Result<i64, PdfError> {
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

    /// The bits a coordinate is written in split: 32 where [`Self::beyond`] stretches its
    /// `Decode`, else as [`widened`] tells.
    fn wide(&self) -> u32 {
        if self.beyond == [[0; 2]; 2] {
            widened(self.layout.coordinate)
        } else {
            32
        }
    }

    /// Writes it to `out`, its colours in `space` grey, in `job`.
    fn written(
        &self,
        job: &Job<'_>,
        space: &Rc<Space>,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        let mut converter = Converter::new(job, space, self.intent)?;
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
                    let given = (job, &mut *drawing);
                    self.put_triangle(given, (corners, tones, depth), (&mut writing, &mut *out))
                };
                let drawn = self.triangles(job, &mut reading, &mut each);
                readable(strictly(job.objects, drawn)?)?
            } else {
                let mut each = |patch: &Patch| {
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
            return writing.finish(out);
        }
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
        writing.finish(out)
    }
}

impl Survey {
    /// Whether a part of `points` is checked: none once one misses split as far as they may be;
    /// where they may not be split, only while the colours lie on a line, for it.
    fn checks(&self, points: u64) -> bool {
        !self.capped && (!self.off || within(self.count, points, 0))
    }

    /// Splits each part once more, of `points`, or where they may be split no further, notes that a
    /// part misses still.
    fn deepen(&mut self, points: u64) {
        self.missed = true;
        let deeper = self.depth.saturating_add(1);
        if deeper <= DEPTH && within(self.count, points, deeper) {
            self.depth = deeper;
        } else {
            self.capped = true;
        }
    }

    /// Splits each part, of `points`, as many times as all may be written split; fewer than it found
    /// they must be, noting that a part misses still.
    fn fit(&mut self, points: u64) {
        while self.depth > 0 && !within(self.count, points, self.depth) {
            self.depth = self.depth.saturating_sub(1);
            self.capped = true;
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
        if self.off {
            return;
        }
        let Some(first) = self.first else {
            (self.first, self.least, self.most) = (Some(*colour), *colour, *colour);
            return;
        };
        let ends = self.least.iter_mut().zip(&mut self.most);
        for ((least, most), &value) in ends.zip(colour) {
            (*least, *most) = ((*least).min(value), (*most).max(value));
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
        let mask = u64::from(u32::MAX >> 32_u32.saturating_sub(width));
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
    (overlay, checked): (&Arc<Overlay>, &Checked),
    (resources, intent, entries): (&Resources, Intent, &Dictionary),
    data: &Data,
) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
    // A null one is none (7.3.7); one that cannot be read stays.
    let function = kept(listed((run.objects, overlay), entries, b"Function"))?;
    if !matches!(function, Some(Object::Null)) {
        return Ok(None);
    }
    let made = greyed(run, (overlay, checked), (resources, intent, entries), data)?;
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

/// Chooses how `made`, written by `run`, writes its colours, as [`Way`] tells, deflated where
/// smaller from PDF 1.2: where greys mixed miss, or the ramp along the line the colours lie on is
/// not [`straight`], the smaller as written of that line, with its grey function, and, where they
/// miss, a split that holds, else either, else, as past the work of a job, each its grey; that
/// function and the length; none where it cannot be read (7.4.4).
fn chosen(
    run: &Rewrite<'_>,
    made: &mut Mesh<'_>,
    checked: &Checked,
) -> Result<Option<(Option<Object>, u64)>, PdfError> {
    let survey = match made.drawn(|job, space| made.surveyed(job, space)) {
        Err(error) if error.code() == ErrorCode::LimitExceeded => Survey::default(),
        other => match readable(strictly(run.objects, other)?)? {
            Some(found) => found,
            None => return Ok(None),
        },
    };
    let packing = Packing::of(run);
    // Its function, way, length, whether deflated, range and length with the function.
    let mut lined: Option<(Object, Way, u64, bool, [u32; 2], u64)> = None;
    if let Some((first, next)) = survey.line() {
        let axis = made.axis(&first, &next);
        let used = survey.range(axis);
        let whole = [0, top(made.layout.component)];
        let line = (first, next, axis);
        // Where greys mixed meet at the checks, per vertex while the ramp over the values used
        // lies straight, as between them a render converts each pixel.
        made.range = used;
        let mut held = None;
        let bends = survey.missed || !made.affine(line) && bent(made, &line, (&mut held, checked))?;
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
                        lined = Some((function, made.way, length, made.flate, range, total));
                    }
                }
            }
        }
    }
    if survey.missed && (lined.is_none() || !survey.capped) {
        made.beyond = beyond(&survey, made.layout.coordinate);
        let least = if lined.is_some() { survey.depth } else { 1 };
        let limit = run.objects.decoded_limit();
        if made.stretched().is_some()
            && split(made, (least, survey.depth, survey.count), limit)?
            && let Some(length) = packed(run, made)?
            && lined.as_ref().is_none_or(|found| length < found.5)
        {
            return Ok(Some((None, length)));
        }
        made.beyond = [[0; 2]; 2];
    }
    if let Some((function, way, length, flate, range, _)) = lined {
        (made.way, made.flate, made.range) = (way, flate, range);
        return Ok(Some((Some(function), length)));
    }
    made.way = Way::Each;
    Ok(packed(run, made)?.map(|length| (None, length)))
}

/// [`change`], but none for a mesh that stays in colour.
fn greyed<'run>(
    run: &Rewrite<'run>,
    (overlay, checked): (&Arc<Overlay>, &Checked),
    (resources, intent, entries): (&Resources, Intent, &Dictionary),
    data: &Data,
) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
    let objects = run.objects;
    let owner = Object::Dictionary(entries.clone());
    let Some(filters) = readable(stream::filters(objects, run.overlay, entries.clone()))? else {
        return Ok(None);
    };
    let progress = run.progress;
    let Some(found) = resources.within((objects, overlay, progress), |job| {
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
        beyond: [[0; 2]; 2],
        data: data.clone(),
        decode: found.decode,
        device: found.device,
        extent: found.extent,
        family: found.family,
        filters,
        flate: false,
        intent,
        layout: found.layout,
        objects,
        overlay: Arc::clone(overlay),
        plain: Cell::new(0),
        progress,
        range: [0; 2],
        resources: resources.clone(),
        way: Way::Each,
    };
    let Some((function, length)) = chosen(run, &mut made, checked)? else {
        return Ok(None);
    };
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
        made.along()
    } else {
        bounds.extend([Object::Integer(0), Object::Integer(1)]);
        layout.component.max(LEAST)
    };
    if parted {
        let kind = if layout.kind < 6 { 4 } else { layout.kind };
        changed.extend([
            (b"ShadingType".to_vec(), Object::Integer(kind)),
            (
                b"BitsPerCoordinate".to_vec(),
                Object::Integer(i64::from(made.wide())),
            ),
            (b"BitsPerFlag".to_vec(), Object::Integer(8)),
        ]);
    }
    changed.extend([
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

/// Of the mesh dictionary `entries`, those its data turned grey keeps: not those of its colours or
/// filters, nor, where it is `parted`, of its layout.
fn uncoloured(entries: &Dictionary, parted: bool) -> Dictionary {
    entries
        .iter()
        .filter(|pair| {
            let key = pair.0.as_slice();
            let laid = matches!(
                key,
                b"BitsPerCoordinate" | b"BitsPerFlag" | b"ShadingType" | b"VerticesPerRow"
            );
            let dropped = matches!(
                key,
                b"Background"
                    | b"BitsPerComponent"
                    | b"ColorSpace"
                    | b"DL"
                    | b"Decode"
                    | b"DecodeParms"
                    | b"Filter"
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
    let top = u32::MAX >> 32_u32.saturating_sub(wide);
    let found = u64::try_from(tone)
        .unwrap_or_default()
        .saturating_mul(u64::from(top))
        .saturating_add(0x7FFF)
        .checked_div(0xFFFF)
        .unwrap_or(0);
    u32::try_from(found).unwrap_or(top)
}

/// Splits each of the `count` parts of `made` `depth` times, or fewer, down to `least`, the
/// most within [`POINTS`] whose data, measured plain, is within the work of a job and `limit`;
/// `false`, it unsplit, where none is.
fn split(
    made: &mut Mesh<'_>,
    (least, depth, count): (u32, u32, u64),
    limit: u64,
) -> Result<bool, PdfError> {
    made.flate = false;
    for times in (least.max(1)..=depth).rev() {
        if !within(count, made.points(), times) {
            continue;
        }
        made.way = Way::Split(times);
        let measured = strictly(made.objects, measure(&*made))?;
        if kept(measured)?.is_some_and(|length| length <= limit) {
            return Ok(true);
        }
    }
    made.way = Way::Each;
    Ok(false)
}

/// Whether the greys [`ramped`] reads of `made` along `line`, held in `held`, are not
/// [`straight`]; as `checked` tells where the last check read alike, which it then tells of
/// this one.
fn bent(
    made: &Mesh<'_>,
    line: &([i64; VALUES], [i64; VALUES], usize),
    (held, checked): (&mut Option<Vec<u16>>, &Checked),
) -> Result<bool, PdfError> {
    let key = match made.drawn(|job, _space| made.keyed(job, *line)) {
        Err(error) if error.code() == ErrorCode::LimitExceeded => None,
        other => readable(other)?,
    };
    if let (Some(found), Some((last, bends))) = (key, checked.get())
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
        checked.set(Some((found, bends)));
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
/// PDF 1.2, as it then is; none where it cannot be read (7.4.4).
fn packed(run: &Rewrite<'_>, made: &mut Mesh<'_>) -> Result<Option<u64>, PdfError> {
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

/// Whether `count` parts of `points` each, split `times` times, write no more than [`POINTS`].
fn within(count: u64, points: u64, times: u32) -> bool {
    let parts = 1_u64
        .checked_shl(times.saturating_mul(2))
        .unwrap_or(u64::MAX);
    count.saturating_mul(points).saturating_mul(parts) <= POINTS
}
