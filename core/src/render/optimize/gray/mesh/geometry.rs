//! The geometry of a mesh's triangles and patches: their halves, quarters and middles, and whether
//! a patch may fold over itself (ISO 32000-2:2020, 8.7.4.5.5 to 8.7.4.5.8).

use core::array::from_fn;

use crate::render::fixed::quotient;
use crate::render::function::VALUES;
use crate::render::optimize::gray::mesh::{Corner, at};

/// The corners of each of [`quarters`] among a patch's nine points: its corners at u and v 0 0,
/// 0 1, 1 1 and 1 0, then at 0 1/2, 1/2 1, 1 1/2, 1/2 0 and 1/2 1/2.
pub(super) const QUARTERS: [[usize; 4]; 4] =
    [[0, 4, 8, 7], [7, 8, 6, 3], [4, 1, 5, 8], [8, 5, 2, 6]];

/// A patch: its points, in steps of [`PLACED`](super::PLACED), as its net across u then v, and the
/// colours at its corners, as [`Corner`]'s, at u and v 0 0, 0 1, 1 1 and 1 0 (8.7.4.5.8).
#[derive(Clone, Copy)]
pub(super) struct Patch {
    /// The colours.
    pub colours: [[i64; VALUES]; 4],
    /// The points.
    pub net: [[[i128; 2]; 4]; 4],
}

/// Whether the patch of `net` may fold over itself: the coefficients of its Jacobian, the cross
/// product of its derivatives along u and v, as a Bernstein polynomial of degree 5 in each, scaled,
/// take both signs (8.7.4.5.7).
pub(super) fn folds(net: &[[[i128; 2]; 4]; 4]) -> bool {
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
pub(super) fn fourths(corners: &[Corner; 3]) -> [[Corner; 3]; 4] {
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

/// `patch` split at u and v one half, by v and then u (8.7.4.5.8).
pub(super) fn quarters(patch: &Patch) -> [Patch; 4] {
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

/// Puts in `points`, a Coons patch's in the stream's order, the four inner ones its edges imply,
/// as the renderer does (8.7.4.5.7).
pub(super) fn raise(points: &mut [[i128; 2]; 16]) {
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

/// Twice the area, signed, of the triangle of `places`.
pub(super) const fn area(places: [[i128; 2]; 3]) -> i128 {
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

/// `patch` split in halves at u one half where `axis` is 0, else at v (8.7.4.5.8).
pub(super) fn halved(patch: &Patch, axis: usize) -> [Patch; 2] {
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
