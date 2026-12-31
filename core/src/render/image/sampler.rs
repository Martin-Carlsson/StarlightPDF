//! Where an image's samples land on the pixels of a band (ISO 32000-2:2020, 8.9.4).
//!
//! Coordinates are exact numerators over the map's determinant, so pixels do not depend on bands
//! and abutting images leave no seam.

use alloc::collections::BTreeSet;

use crate::PdfError;
use crate::render::fixed::{self, Fixed};
use crate::render::geometry::{Area, Matrix, Point};
use crate::render::image::samples::{Cell, Rgb};
use crate::render::job::Job;
use crate::render::math;
use crate::render::plane::Plane;
use crate::render::{OPERATION, allocate};

/// What the weights of a block's texels add up to along an axis at most, unless each has 1.
const AXIS_WEIGHT: u64 = 0x8000;

/// The fewest texels across counted a byte at a time.
const BITS_AT_ONCE: u32 = 4;

/// What the weights of a block's texels add up to at most, but for rounding, unless each has 1,
/// when the work limit bounds them; a [`Sum`] holds twice this.
const BLOCK_WEIGHT: u64 = 0x8000_0000;

/// The bits a determinant keeps, so that times a side it fits.
const KEPT: u32 = 94;

/// A whole reduction off by at most a sample shifted by this over a side is only rounded: a term is
/// off by up to 2^-33, over 2^-7, a sample at 9216 an inch in points, times 2^16 samples a side.
const NOMINAL: u32 = 10;

/// Two to the 32.
const ONE: i128 = 0x1_0000_0000;

/// Work of adding to a block's sum, beside its texels.
const SUM_WORK: u64 = 2;

/// Work of a line's visit to a block of rows: taking it from the waiting and putting it back.
const VISIT_WORK: u64 = 2;

/// A coordinate in the image times the determinant, linear in the pixel.
#[derive(Clone, Copy)]
struct Axis {
    /// Its change per column.
    across: i128,
    /// Its change per row.
    down: i128,
    /// Its value at the centre of pixel 0, 0.
    start: i128,
}

impl Axis {
    /// Its value at the pixel in `column` and `row`.
    fn at(self, column: i32, row: i32) -> i128 {
        self.start
            .saturating_add(self.across.saturating_mul(i128::from(column)))
            .saturating_add(self.down.saturating_mul(i128::from(row)))
    }

    /// The columns of `row`, within `from` to `to`, where it is from 0 to below `whole`.
    fn inside(self, row: i32, (from, to): (i32, i32), whole: i128) -> (i32, i32) {
        let value = self.at(0, row);
        if self.across == 0 {
            let within = (0..whole).contains(&value);
            return if within { (from, to) } else { (from, from) };
        }
        let least = value.saturating_neg();
        let most = whole.saturating_sub(value);
        let floor = |above: i128, below: i128| above.checked_div_euclid(below).unwrap_or(0);
        let (start, end) = if self.across > 0 {
            let ceiling = |above: i128| floor(above.saturating_neg(), self.across).saturating_neg();
            (ceiling(least), ceiling(most))
        } else {
            let after = |above: i128| floor(above, self.across.saturating_neg()).saturating_add(1);
            (after(most.saturating_neg()), after(value))
        };
        let held = |bound: i128| {
            i32::try_from(bound.clamp(i128::from(from), i128::from(to))).unwrap_or(from)
        };
        (held(start), held(end))
    }
}

/// One pixel's worth of a block of texels, in bytes.
#[derive(Clone, Copy, Default)]
struct Mark {
    /// The colour and the opacity.
    pixel: [u8; 4],
    /// The shape.
    shape: u8,
}

impl Mark {
    /// `cell` in bytes, its opacity joined to its shape where that is what it is.
    fn of(cell: Cell, alpha_is_shape: bool) -> Self {
        let (shape, opacity) = if alpha_is_shape {
            (fixed::unit(cell.shape, cell.opacity), u16::MAX)
        } else {
            (cell.shape, cell.opacity)
        };
        let [red, green, blue] = cell.color.map(fixed::byte);
        Self {
            pixel: [red, green, blue, fixed::byte(opacity)],
            shape: fixed::byte(shape),
        }
    }
}

/// A block's number and what is left over it, also a step between two.
#[derive(Clone, Copy)]
struct Place {
    /// The number.
    index: i64,
    /// The rest, over the scale's pitch.
    part: i128,
}

impl Place {
    /// This and `step` after it, over `divisor`.
    const fn plus(self, step: Self, divisor: i128) -> Self {
        let index = self.index.saturating_add(step.index);
        let part = self.part.saturating_add(step.part);
        if part >= divisor {
            Self {
                index: index.saturating_add(1),
                part: part.saturating_sub(divisor),
            }
        } else {
            Self { index, part }
        }
    }
}

/// An image's unit square on the pixels.
pub(super) struct Placed {
    /// The axes, across and down the image.
    axes: [Axis; 2],
    /// The pixels it may touch.
    bounds: Area,
    /// The square's sides, in pixels.
    sides: [Fixed; 2],
    /// The determinant.
    whole: i128,
}

impl Placed {
    /// The pixels it may touch.
    pub(super) const fn bounds(&self) -> Area {
        self.bounds
    }

    /// The most that sampling an upright image of `size` over `area` takes, a texel taking `each`:
    /// once in all, again in each band, and how often a band ends within rows of texels read at once.
    pub(super) fn most(&self, area: Area, size: [u32; 2], each: u64) -> [u64; 3] {
        let ([first, second], [width, height]) = (self.axes, size);
        let (horizontal, vertical) = (
            Scale::new(self, first, width, 1),
            Scale::new(self, second, height, 1),
        );
        let count = |scale: &Scale, axis| {
            let (low, last) = scale.reached(axis, area);
            last.abs_diff(low).saturating_add(1)
        };
        let columns = count(&horizontal, first);
        let read = horizontal.read(columns, 0).saturating_add(1);
        let row = read
            .saturating_mul(each)
            .saturating_add(read >> 3_u32)
            .saturating_add(columns.saturating_mul(SUM_WORK));
        // Rows of pixels in one block are read again where a band ends between them.
        let lines = area.work(0, 1);
        let blocks = count(&vertical, second);
        let shared = lines.saturating_sub(blocks);
        let rows = vertical.read(blocks, shared);
        let once = rows
            .saturating_mul(row)
            .saturating_add(lines.saturating_mul(VISIT_WORK.saturating_add(1)));
        [once, columns, if vertical.single() { 0 } else { shared }]
    }

    /// The unit square under `matrix`; `None` where that is singular. An upright one thinner
    /// than a pixel keeps one.
    pub(super) fn new(matrix: &Matrix) -> Option<Self> {
        let determinant = |terms: [Fixed; 6]| {
            let [aa, bb, cc, dd, _, _] = terms.map(|term| i128::from(term.bits()));
            bb.saturating_mul(cc).saturating_sub(aa.saturating_mul(dd))
        };
        if determinant(matrix.terms) == 0 {
            return None;
        }
        let terms = widened(matrix.terms);
        let mut whole = determinant(terms);
        let [aa, bb, cc, dd, ee, ff] = terms.map(|term| i128::from(term.bits()));
        // From the first sample's corner, the square's (0, 1), to the centre of pixel 0, 0.
        let half = ONE >> 1_u32;
        let right = half.saturating_sub(cc.saturating_add(ee));
        let below = half.saturating_sub(dd.saturating_add(ff));
        let mut axes = [
            Axis {
                across: dd.saturating_neg().saturating_mul(ONE),
                down: cc.saturating_mul(ONE),
                start: cc
                    .saturating_mul(below)
                    .saturating_sub(dd.saturating_mul(right)),
            },
            Axis {
                across: bb.saturating_neg().saturating_mul(ONE),
                down: aa.saturating_mul(ONE),
                start: aa
                    .saturating_mul(below)
                    .saturating_sub(bb.saturating_mul(right)),
            },
        ];
        if whole < 0 {
            whole = whole.saturating_neg();
            axes = axes.map(|axis| Axis {
                across: axis.across.saturating_neg(),
                down: axis.down.saturating_neg(),
                start: axis.start.saturating_neg(),
            });
        }
        let used = i128::BITS.saturating_sub(whole.leading_zeros());
        let shift = used.saturating_sub(KEPT);
        for axis in &mut axes {
            axis.across = axis.across.wrapping_shr(shift);
            axis.down = axis.down.wrapping_shr(shift);
            axis.start = axis.start.wrapping_shr(shift);
            // The left and top edges are the image's whichever way it turns.
            if axis.across < 0 || (axis.across == 0 && axis.down < 0) {
                axis.start = axis.start.saturating_sub(1);
            }
        }
        let side = |across, down| {
            math::hypotenuse(Point {
                across: Fixed::from_bits(fixed::saturated(across)),
                down: Fixed::from_bits(fixed::saturated(down)),
            })
        };
        let (nought, one) = (Fixed::default(), Fixed::from_i64(1));
        Some(Self {
            axes,
            bounds: Matrix { terms }.bounds([nought, nought, one, one]),
            sides: [side(aa, bb), side(cc, dd)],
            whole: whole.wrapping_shr(shift),
        })
    }

    /// Whether the image's rows only rise as the page's do, so a decoder can stay open.
    pub(super) const fn rising(&self) -> bool {
        let [_, down] = self.axes;
        down.across == 0 && down.down > 0
    }

    /// The columns of `row` within `area` whose centres are in the square.
    fn span(&self, row: i32, area: Area) -> (i32, i32) {
        let [first, second] = self.axes;
        let span = first.inside(row, (area.left, area.right), self.whole);
        second.inside(row, span, self.whole)
    }

    /// The pixels its sides take, up to `size`: what is worth decoding.
    pub(super) fn target(&self, size: [u32; 2]) -> [u32; 2] {
        let [across, down] = self.sides;
        let [width, height] = size;
        let pixels = |side: Fixed, most: u32| {
            let rounded = side.bits().saturating_add(0xFFFF_FFFF);
            let count = Fixed::from_bits(rounded)
                .floor()
                .clamp(1, i64::from(most.max(1)));
            u32::try_from(count).unwrap_or(most)
        };
        [pixels(across, width), pixels(down, height)]
    }

    /// Whether the image's sides lie along the page's.
    fn upright(&self) -> bool {
        self.axes
            .iter()
            .all(|axis| axis.across == 0 || axis.down == 0)
    }
}

/// How an axis falls into the blocks of texels that are averaged.
struct Scale {
    /// The blocks.
    blocks: i64,
    /// The end of the texels, each the determinant long.
    end: i128,
    /// Where block 0 starts, not past the first texel.
    origin: i128,
    /// The length of a block.
    pitch: i128,
    /// The texels.
    size: i128,
    /// The change per pixel of a walk.
    step: Place,
    /// The weight of a whole texel.
    unit: u64,
    /// The determinant.
    whole: i128,
}

impl Scale {
    /// The block of `place`, within the image.
    fn block(&self, place: Place) -> i64 {
        place.index.min(self.blocks.saturating_sub(1)).max(0)
    }

    /// The block and the rest at `scaled` from the start of block 0.
    fn divided(&self, scaled: i128) -> Place {
        let index = scaled.checked_div_euclid(self.pitch).unwrap_or(0);
        Place {
            index: fixed::saturated(index),
            part: scaled.checked_rem_euclid(self.pitch).unwrap_or(0),
        }
    }

    /// The texels of a block, rounded down, and one.
    fn length(&self) -> u64 {
        let texels = self.pitch.checked_div(self.whole).unwrap_or(0);
        u64::try_from(texels).unwrap_or(u64::MAX).saturating_add(1)
    }

    /// How `size` texels fall on `axis`, one of `placed`, stepping by `direction`.
    fn new(placed: &Placed, axis: Axis, size: u32, direction: i32) -> Self {
        let (whole, texels) = (placed.whole, i128::from(size));
        let reach = axis.across.saturating_abs().max(axis.down.saturating_abs());
        let footprint = reach.saturating_mul(texels);
        let end = whole.saturating_mul(texels);
        let upright = placed.upright();
        // The whole texels of a footprint, upright the nearest.
        let rounding = if upright { whole >> 1_u32 } else { 0 };
        let span = footprint
            .saturating_add(rounding)
            .checked_div(whole)
            .unwrap_or(1)
            .clamp(1, texels.max(1));
        let blocked = whole.saturating_mul(span);
        let uneven = footprint.saturating_sub(blocked).saturating_abs() > reach >> NOMINAL;
        let (pitch, origin) = if upright && footprint > whole && uneven {
            // Each pixel's footprint: they abut, so rows still rise from block to block.
            let before = (reach >> 1_u32).saturating_sub(axis.start);
            let past = before.checked_rem_euclid(reach).unwrap_or(0);
            (footprint, past.saturating_mul(texels).saturating_neg())
        } else {
            (blocked, 0)
        };
        let last = end.saturating_sub(origin).saturating_sub(1);
        let mut scale = Self {
            blocks: 0,
            end,
            origin,
            pitch,
            size: texels,
            step: Place { index: 0, part: 0 },
            unit: 1,
            whole,
        };
        scale.blocks = scale.divided(last).index.saturating_add(1);
        let step = axis.across.saturating_mul(i128::from(direction));
        scale.step = scale.divided(step.saturating_mul(texels));
        scale
    }

    /// Where the coordinate `value` falls.
    fn place(&self, value: i128) -> Place {
        self.divided(value.saturating_mul(self.size).saturating_sub(self.origin))
    }

    /// The first and the last block that pixels of `area` fall in on `axis`: it is linear, so the
    /// corners reach furthest.
    fn reached(&self, axis: Axis, area: Area) -> (i64, i64) {
        let (end, last) = (area.right.saturating_sub(1), area.bottom.saturating_sub(1));
        let corners = [
            axis.at(area.left, area.top),
            axis.at(end, area.top),
            axis.at(area.left, last),
            axis.at(end, last),
        ];
        let block = |value: i128| self.block(self.place(value));
        (
            block(corners.into_iter().fold(i128::MAX, i128::min)),
            block(corners.into_iter().fold(i128::MIN, i128::max)),
        )
    }

    /// The most texels that `blocks` blocks side by side read, `again` of them twice: beside those
    /// they cover, one where two meet and one at each end.
    fn read(&self, blocks: u64, again: u64) -> u64 {
        let each = self.length().saturating_add(1);
        let count = i128::from(blocks);
        let (texels, rest) = (
            self.pitch.checked_div(self.whole).unwrap_or(0),
            self.pitch.checked_rem(self.whole).unwrap_or(0),
        );
        let parts = count.saturating_mul(rest).checked_div(self.whole);
        let covered = count
            .saturating_mul(texels)
            .saturating_add(parts.unwrap_or(0))
            .saturating_add(1);
        u64::try_from(covered)
            .unwrap_or(u64::MAX)
            .saturating_add(blocks)
            .saturating_add(2)
            .min(blocks.saturating_mul(each))
            .saturating_add(again.saturating_mul(each))
    }

    /// Whether a block is one texel.
    const fn single(&self) -> bool {
        self.pitch == self.whole
    }

    /// The texels of block `block`.
    fn texels(&self, block: i64) -> Span {
        let edge = |number: i64| {
            let from_origin = self.pitch.saturating_mul(i128::from(number));
            from_origin.saturating_add(self.origin).clamp(0, self.end)
        };
        let (start, stop) = (edge(block), edge(block.saturating_add(1)));
        let floor = |at: i128| at.checked_div_euclid(self.whole).unwrap_or(0);
        let from = floor(start.saturating_add(self.whole).saturating_sub(1));
        let to = floor(stop);
        let weight = |covered: i128| {
            let parts = covered.saturating_mul(i128::from(self.unit));
            u64::try_from(floor(parts.saturating_add(self.whole >> 1_u32))).unwrap_or(0)
        };
        let held = |at: i128| u32::try_from(at).unwrap_or(0);
        Span {
            after: weight(stop.saturating_sub(to.saturating_mul(self.whole))),
            before: weight(from.saturating_mul(self.whole).saturating_sub(start)),
            from: held(from),
            to: held(to),
            unit: self.unit,
        }
    }
}

/// The texels of a block along an axis.
#[derive(Clone, Copy)]
struct Span {
    /// The weight of the part covered of the texel after the whole ones.
    after: u64,
    /// The weight of the part covered of the texel before the whole ones.
    before: u64,
    /// The first texel covered whole.
    from: u32,
    /// The texel after the last covered whole.
    to: u32,
    /// The weight of a texel covered whole.
    unit: u64,
}

impl Span {
    /// The texels it covers any of, the last excluded.
    fn all(&self) -> (u32, u32) {
        (
            self.from.saturating_sub(u32::from(self.before > 0)),
            self.to.saturating_add(u32::from(self.after > 0)),
        )
    }

    /// The weight of `texel`, one of its own.
    const fn weight(&self, texel: u32) -> u64 {
        if texel < self.from {
            self.before
        } else if texel < self.to {
            self.unit
        } else {
            self.after
        }
    }
}

/// The texels of a block, summed.
#[derive(Clone, Copy, Default)]
struct Sum {
    /// The colour times the weight.
    color: [u64; 3],
    /// The weights of the texels there.
    count: u64,
    /// The shape.
    shape: u64,
    /// The shape times the opacity.
    weight: u64,
}

impl Sum {
    /// Adds `cell`, `times` times.
    fn add(&mut self, cell: Cell, times: u64) {
        let weight = u64::from(fixed::unit(cell.shape, cell.opacity));
        for (total, part) in self.color.iter_mut().zip(cell.color) {
            let product = u64::from(part).saturating_mul(weight).saturating_mul(times);
            *total = total.saturating_add(product);
        }
        self.count = self.count.saturating_add(times);
        let shape = u64::from(cell.shape).saturating_mul(times);
        self.shape = self.shape.saturating_add(shape);
        self.weight = self.weight.saturating_add(weight.saturating_mul(times));
    }

    /// Adds the texels of `span` that `row` has, each `down` times its weight; how many differ
    /// from the one before.
    fn add_rgb(&mut self, row: &mut Rgb<'_>, span: &Span, down: u64) -> u64 {
        let (left, right) = span.all();
        let index = |column: u32| usize::try_from(column).unwrap_or(usize::MAX);
        let within = index(left)..index(right).min(row.texels.len());
        let texels = row.texels.get(within).unwrap_or_default();
        let (mut color, mut count, mut changes) = ([0_u64; 3], 0_u64, 0_u64);
        for (column, &texel) in (left..).zip(texels) {
            changes = changes.wrapping_add(u64::from(*row.last != Some(texel)));
            *row.last = Some(texel);
            // A row has under 2^21 texels, a weight is up to 2^15 and a colour under 2^16.
            let weight = span.weight(column);
            for ((total, colours), sample) in color.iter_mut().zip(row.colours).zip(texel) {
                let part = colours.get(usize::from(sample)).copied().unwrap_or(0);
                *total = total.wrapping_add(u64::from(part).wrapping_mul(weight));
            }
            count = count.wrapping_add(weight);
        }
        let times = count.saturating_mul(down);
        let full = times.saturating_mul(u64::from(u16::MAX));
        for (total, part) in self.color.iter_mut().zip(color) {
            let product = part
                .saturating_mul(u64::from(u16::MAX))
                .saturating_mul(down);
            *total = total.saturating_add(product);
        }
        self.count = self.count.saturating_add(times);
        self.shape = self.shape.saturating_add(full);
        self.weight = self.weight.saturating_add(full);
        changes
    }

    /// The mean, colour weighed by alpha.
    fn mean(&self) -> Cell {
        let part = |total: u64, over: u64| {
            let rounded = total.saturating_add(over >> 1_u32).checked_div(over);
            u16::try_from(rounded.unwrap_or(0)).unwrap_or(u16::MAX)
        };
        Cell {
            color: self.color.map(|total| part(total, self.weight)),
            opacity: part(self.weight.saturating_mul(0xFFFF), self.shape),
            shape: part(self.shape, self.count),
        }
    }
}

/// What gives texels, row after row.
pub(super) trait Texels {
    /// The texels `from` to `to` of the row read last, as how many there are of each cell, when
    /// that is quicker than one by one; `None` otherwise.
    ///
    /// # Errors
    ///
    /// As converting colours: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for too few values or a failing tint transform, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when work runs out, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn bits(
        &mut self,
        job: &Job<'_>,
        span: (u32, u32),
    ) -> Result<Option<[(Cell, u64); 2]>, PdfError>;

    /// The texel at `column` of the row read last; `None` past the data.
    ///
    /// # Errors
    ///
    /// As converting colours: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for too few values or a failing tint transform, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when work runs out, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn cell(&mut self, job: &Job<'_>, column: u32) -> Result<Option<Cell>, PdfError>;

    /// Reads row `row`, not above the last.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged JPEG data or, under strict, damaged or short data, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn read(&mut self, job: &Job<'_>, row: u32) -> Result<(), PdfError>;

    /// The row read last where its texels are opaque `DeviceRGB` of 8 bits; `None` otherwise.
    fn rgb(&mut self) -> Option<Rgb<'_>>;

    /// The work of reading a texel to average.
    fn work(&self) -> u64;
}

/// The pixels left of one row, walked so that the image's rows rise.
#[derive(Clone, Copy)]
struct Walk {
    /// The pixels left.
    left: i32,
    /// The block across.
    over: Place,
    /// The block down.
    rank: Place,
    /// The row.
    row: i32,
    /// The column.
    x_at: i32,
}

/// The pixels of an image of one size, taken in the order of its rows.
pub(super) struct Walks {
    /// The blocks across that its pixels fall in.
    columns: Vec<Span>,
    /// Columns per step.
    direction: i32,
    /// The blocks across.
    horizontal: Scale,
    /// The rows.
    lines: Vec<Walk>,
    /// The first of `columns`.
    low: i64,
    /// The blocks down.
    vertical: Scale,
    /// The block each row waits for, and the row's walk.
    waiting: BTreeSet<(i64, usize)>,
}

impl Walks {
    /// Writes to `target` what is left of `walk` in block `block`, `marks` being its blocks
    /// from `low`.
    fn emit(
        &self,
        walk: &mut Walk,
        block: i64,
        (marks, low): (&[Mark], i64),
        target: &mut Written<'_>,
    ) {
        let origin = target.cover.area.left;
        let covers = target.cover.row_mut(walk.row);
        let mut pixels = target.pixels.as_mut().map(|plane| plane.row_mut(walk.row));
        while walk.left > 0_i32 && self.vertical.block(walk.rank) == block {
            let from = self.horizontal.block(walk.over).saturating_sub(low);
            let mark = usize::try_from(from)
                .ok()
                .and_then(|index| marks.get(index))
                .copied()
                .unwrap_or_default();
            let at = usize::try_from(walk.x_at.saturating_sub(origin)).unwrap_or(usize::MAX);
            if let Some(cover) = covers.get_mut(at) {
                *cover = if target.first {
                    mark.shape
                } else {
                    product(*cover, mark.shape)
                };
            }
            if let Some(pixel) = pixels.as_mut().and_then(|row| row.get_mut(at)) {
                *pixel = if target.first {
                    mark.pixel
                } else {
                    let ([red, green, blue, own], [_, _, _, other]) = (*pixel, mark.pixel);
                    [red, green, blue, product(own, other)]
                };
            }
            self.step(walk);
        }
    }

    /// The first row of the image that a pixel needs.
    pub(super) fn first(&self) -> u32 {
        self.waiting
            .first()
            .map_or(0, |waits| self.vertical.texels(waits.0).all().0)
    }

    /// Fills `marks` with the blocks `low` to `high` across of block `block` down.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged data, a failing tint transform or, under strict, short data, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    fn gather(
        &self,
        job: &Job<'_>,
        texels: &mut dyn Texels,
        (block, low, high): (i64, i64, i64),
        (marks, sums): (&mut Vec<Mark>, &mut Vec<Sum>),
        alpha_is_shape: bool,
    ) -> Result<(), PdfError> {
        let index = |at: i64| usize::try_from(at.saturating_sub(self.low)).unwrap_or(0);
        let within = index(low)..index(high);
        let columns = self.columns.get(within).unwrap_or_default();
        let count = columns.len();
        marks.clear();
        if count > marks.capacity() {
            *marks = allocate::room(count, OPERATION)?;
        }
        let rows = self.vertical.texels(block);
        let (top, bottom) = rows.all();
        // Two blocks may share a texel, which each reads.
        let read = columns.iter().fold(1, |total: u64, span| {
            let (left, right) = span.all();
            total.saturating_add(u64::from(right.saturating_sub(left)))
        });
        if self.horizontal.single() && self.vertical.single() {
            job.spend(read.saturating_mul(texels.work()))?;
            texels.read(job, top)?;
            for span in columns {
                let mark = texels
                    .cell(job, span.from)?
                    .map(|cell| Mark::of(cell, alpha_is_shape));
                marks.push(mark.unwrap_or_default());
            }
            return Ok(());
        }
        sums.clear();
        if count > sums.capacity() {
            *sums = allocate::room(count, OPERATION)?;
        }
        sums.resize(count, Sum::default());
        // Beside the texels, each block's sum, which only narrow blocks do not cover.
        let wide = self
            .horizontal
            .whole
            .saturating_mul(i128::from(BITS_AT_ONCE));
        let sums_work = u64::try_from(count)
            .unwrap_or(u64::MAX)
            .saturating_mul(SUM_WORK)
            .saturating_mul(u64::from(self.horizontal.pitch < wide));
        // An eighth more for walking each texel into its block's sum.
        let walked = read
            .saturating_mul(texels.work())
            .saturating_add(read >> 3_u32);
        for row in top..bottom {
            job.spend(walked.saturating_add(sums_work))?;
            texels.read(job, row)?;
            let down = rows.weight(row);
            if let Some(mut found) = texels.rgb() {
                let mut changes = 0_u64;
                for (sum, span) in sums.iter_mut().zip(columns) {
                    changes = changes.saturating_add(sum.add_rgb(&mut found, span, down));
                }
                // One at a time, so that progress is told at the same points.
                for _ in 0..changes {
                    job.spend(1)?;
                }
                continue;
            }
            for (sum, span) in sums.iter_mut().zip(columns) {
                let (left, right) = span.all();
                // Counted by bytes only where that saves more than it costs.
                let counted = if span.to.saturating_sub(span.from) >= BITS_AT_ONCE
                    && let Some(cells) = texels.bits(job, (span.from, span.to))?
                {
                    for (cell, times) in cells {
                        sum.add(cell, times.saturating_mul(span.unit).saturating_mul(down));
                    }
                    span.from..span.to
                } else {
                    left..left
                };
                for column in (left..counted.start).chain(counted.end..right) {
                    if let Some(cell) = texels.cell(job, column)? {
                        sum.add(cell, span.weight(column).saturating_mul(down));
                    }
                }
            }
        }
        marks.extend(sums.iter().map(|sum| Mark::of(sum.mean(), alpha_is_shape)));
        Ok(())
    }

    /// The walks over `area` of an image `placed` of `size`; `None` where it has no pixel.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when work runs out, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
    pub(super) fn new(
        job: &Job<'_>,
        placed: &Placed,
        area: Area,
        size: [u32; 2],
    ) -> Result<Option<Self>, PdfError> {
        let ([first, second], [width, height]) = (placed.axes, size);
        let direction = if second.across < 0 { -1_i32 } else { 1_i32 };
        let mut horizontal = Scale::new(placed, first, width, direction);
        let mut vertical = Scale::new(placed, second, height, direction);
        let (wide, high) = (horizontal.length(), vertical.length());
        horizontal.unit = whole_weight(wide, high);
        vertical.unit = whole_weight(high, wide);
        let (low, last) = horizontal.reached(first, area);
        let count = last.saturating_sub(low).saturating_add(1);
        job.spend(u64::try_from(count).unwrap_or(u64::MAX))?;
        let room = usize::try_from(count).map_err(|_error| job.limit())?;
        let mut columns = allocate::room(room, OPERATION)?;
        columns.extend((low..=last).map(|block| horizontal.texels(block)));
        let mut found = Self {
            columns,
            direction,
            horizontal,
            lines: allocate::room(area.height(), OPERATION)?,
            low,
            vertical,
            waiting: BTreeSet::new(),
        };
        for row in area.top..area.bottom {
            job.spend(1)?;
            let (from, to) = placed.span(row, area);
            if from >= to {
                continue;
            }
            let start = if direction > 0_i32 {
                from
            } else {
                to.saturating_sub(1)
            };
            let walk = Walk {
                left: to.saturating_sub(from),
                over: found.horizontal.place(first.at(start, row)),
                rank: found.vertical.place(second.at(start, row)),
                row,
                x_at: start,
            };
            let waits = (found.vertical.block(walk.rank), found.lines.len());
            let _new: bool = found.waiting.insert(waits);
            found.lines.push(walk);
        }
        Ok((!found.lines.is_empty()).then_some(found))
    }

    /// The blocks across that `walk` takes in block `block` down, the last excluded.
    fn reached(&self, mut walk: Walk, block: i64) -> (i64, i64) {
        let start = self.horizontal.block(walk.over);
        let mut end = start;
        while walk.left > 0_i32 && self.vertical.block(walk.rank) == block {
            end = self.horizontal.block(walk.over);
            self.step(&mut walk);
        }
        (start.min(end), start.max(end).saturating_add(1))
    }

    /// Writes every pixel to `target` from `texels`, whose rows it reads in order.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged data, a failing tint transform or, under strict, short data, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or coding feature, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    pub(super) fn sample(
        mut self,
        job: &Job<'_>,
        texels: &mut dyn Texels,
        target: &mut Written<'_>,
    ) -> Result<(), PdfError> {
        let (mut due, mut marks, mut sums) = (Vec::new(), Vec::new(), Vec::new());
        while let Some(&(block, _)) = self.waiting.first() {
            due.clear();
            while self.waiting.first().is_some_and(|waits| waits.0 == block) {
                due.extend(self.waiting.pop_first().map(|waits| waits.1));
            }
            let visits = u64::try_from(due.len()).unwrap_or(u64::MAX);
            job.spend(visits.saturating_mul(VISIT_WORK))?;
            let (mut low, mut high) = (i64::MAX, 0);
            for &index in &due {
                if let Some(walk) = self.lines.get(index).copied() {
                    let (from, to) = self.reached(walk, block);
                    low = low.min(from);
                    high = high.max(to);
                }
            }
            let wanted = (block, low, high);
            let held = (&mut marks, &mut sums);
            self.gather(job, texels, wanted, held, target.alpha_is_shape)?;
            for &index in &due {
                let Some(mut walk) = self.lines.get(index).copied() else {
                    continue;
                };
                self.emit(&mut walk, block, (&marks, low), target);
                if walk.left > 0_i32 {
                    let _new: bool = self.waiting.insert((self.vertical.block(walk.rank), index));
                }
                if let Some(slot) = self.lines.get_mut(index) {
                    *slot = walk;
                }
            }
        }
        Ok(())
    }

    /// The next pixel of `walk`.
    const fn step(&self, walk: &mut Walk) {
        walk.left = walk.left.saturating_sub(1);
        walk.x_at = walk.x_at.saturating_add(self.direction);
        walk.over = walk.over.plus(self.horizontal.step, self.horizontal.pitch);
        walk.rank = walk.rank.plus(self.vertical.step, self.vertical.pitch);
    }

    /// The texels, as columns and rows, that no pixel of `area` reaches past.
    pub(super) fn window(&self, placed: &Placed, area: Area) -> Area {
        let range = |axis: Axis, scale: &Scale| {
            let (low, last) = scale.reached(axis, area);
            let ((from, _), (_, to)) = (scale.texels(low).all(), scale.texels(last).all());
            [from, to].map(|texel| i32::try_from(texel).unwrap_or(i32::MAX))
        };
        let [first, second] = placed.axes;
        let [left, right] = range(first, &self.horizontal);
        let [top, bottom] = range(second, &self.vertical);
        Area {
            bottom,
            left,
            right,
            top,
        }
    }
}

/// What one pass writes.
pub(super) struct Written<'plane> {
    /// Opacity is shape (11.6.4.3).
    pub alpha_is_shape: bool,
    /// The shape.
    pub cover: &'plane mut Plane<u8>,
    /// Whether the pass is the first, which writes; a later one multiplies.
    pub first: bool,
    /// The colour and the opacity; none for a stencil.
    pub pixels: Option<&'plane mut Plane<[u8; 4]>>,
}

/// A side less than a pixel, from `start`, as the whole pixel its middle is in.
fn pixel_wide(side: Fixed, start: Fixed) -> (Fixed, Fixed) {
    let one = Fixed::from_i64(1);
    let backward = side < Fixed::default();
    let length = if backward {
        Fixed::default().minus(side)
    } else {
        side
    };
    if length >= one {
        return (side, start);
    }
    let middle = start.plus(Fixed::from_bits(side.bits() >> 1_u32));
    let first = Fixed::from_i64(middle.floor());
    if backward {
        (Fixed::default().minus(one), first.plus(one))
    } else {
        (one, first)
    }
}

/// The product of two shares in bytes.
fn product(left: u8, right: u8) -> u8 {
    let wide = |share: u8| u16::from(share).wrapping_mul(0x0101);
    fixed::byte(fixed::unit(wide(left), wide(right)))
}

/// The weight of a whole texel along an axis with `own` texels a block, `other` along the other axis.
fn whole_weight(own: u64, other: u64) -> u64 {
    let most = BLOCK_WEIGHT
        .checked_div(other)
        .unwrap_or(0)
        .min(AXIS_WEIGHT);
    most.checked_div(own).unwrap_or(0).max(1)
}

/// `terms`, an upright side thinner than a pixel made one.
fn widened(terms: [Fixed; 6]) -> [Fixed; 6] {
    let [aa, bb, cc, dd, ee, ff] = terms;
    let none = Fixed::default();
    if bb == none && cc == none {
        let ((wide, left), (high, top)) = (pixel_wide(aa, ee), pixel_wide(dd, ff));
        [wide, none, none, high, left, top]
    } else if aa == none && dd == none {
        let ((wide, left), (high, top)) = (pixel_wide(cc, ee), pixel_wide(bb, ff));
        [none, high, wide, none, left, top]
    } else {
        terms
    }
}
