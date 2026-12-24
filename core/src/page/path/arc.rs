//! Elliptical arcs as cubic Bezier curves (SVG 2, 9.5.1, B.2.4; ISO 32000-2:2020, 8.5.2.2).
//!
//! Worked out on the unit circle, with [`BITS`] fraction bits, then stretched and turned.

use super::super::display::SCALE;
use super::FARTHEST;
use super::data::Point;
use crate::sine::{BITS, ONE, scaled, sine};

/// Fraction bits kept of the chord beside its own.
const EXTRA: u32 = 4;

/// The radius up to which one curve for a quarter stays within 0.004 point: it is off by at most
/// 0.000273 of the radius.
const QUARTER: i128 = 14 * SCALE;

/// Significant bits a length is worked out with.
const SIGNIFICANT: u32 = 62;

/// Appends to `out` the curve along the unit circle between `ends`, at most a quarter of it,
/// halved `halvings` times, each bringing it 64 times as near.
fn bend(ends: [Point; 2], halvings: u32, out: &mut Vec<[Point; 3]>) {
    let [[ax, ay], [bx, by]] = ends;
    let (sum, middle) = polar([ax.saturating_add(bx), ay.saturating_add(by)]);
    if let Some(left) = halvings.checked_sub(1) {
        let [from, to] = ends;
        bend([from, middle], left, out);
        bend([middle, to], left, out);
        return;
    }
    // Four thirds of the tangent of a quarter of the angle.
    let (chord, _) = polar([bx.saturating_sub(ax), by.saturating_sub(ay)]);
    let reach = (chord.saturating_mul(4) << BITS)
        .checked_div(sum.saturating_add(ONE << 1_u32).saturating_mul(3))
        .unwrap_or_default();
    let (first, second) = (
        [
            ax.saturating_sub(scaled(reach, ay)),
            ay.saturating_add(scaled(reach, ax)),
        ],
        [
            bx.saturating_add(scaled(reach, by)),
            by.saturating_sub(scaled(reach, bx)),
        ],
    );
    out.push([first, second, [bx, by]]);
}

/// The bits `value` takes.
const fn bits(value: i128) -> u32 {
    u128::BITS.saturating_sub(value.unsigned_abs().leading_zeros())
}

/// The curves between `ends`, which differ, along the ellipse of `radii`, above 0, turned by
/// `rotation` degrees, taking its larger part and growing angles as the flags say.
///
/// Radii too small grow to the least that reach; `None` past [`FARTHEST`].
pub(super) fn curves(
    ends: [Point; 2],
    radii: Point,
    rotation: i128,
    [large, sweep]: [bool; 2],
) -> Option<Vec<[Point; 3]>> {
    let ([[x0, y0], [x1, y1]], [across, down]) = (ends, radii);
    let turn = SCALE.saturating_mul(360);
    let degrees = (rotation.checked_rem_euclid(turn)? << BITS).checked_div(SCALE)?;
    let (sin, cos) = (sine(degrees), sine(degrees.saturating_add(90 << BITS)));
    // Half the chord along the axes over the radii, times `whole`.
    let (run, rise) = (x0.saturating_sub(x1), y0.saturating_sub(y1));
    let kept = BITS.saturating_sub(EXTRA);
    let along = sum(cos, run, sin, rise) >> kept;
    let aside = sum(cos, rise, sin.saturating_neg(), run) >> kept;
    let twice = 2_i128 << EXTRA;
    let whole = across.saturating_mul(down).saturating_mul(twice);
    let (length, [ex, ey]) = polar([along.saturating_mul(down), aside.saturating_mul(across)]);
    let (half, height, [wide, high]) = if length < whole {
        let drop = bits(whole).saturating_sub(SIGNIFICANT);
        let part =
            |value: i128| (value.wrapping_shr(drop) << BITS).checked_div(whole.wrapping_shr(drop));
        let (less, more) = (whole.saturating_sub(length), whole.saturating_add(length));
        let square = part(less)?.saturating_mul(part(more)?);
        (part(length)?, square.checked_isqrt()?, radii)
    } else {
        let grown = |other: i128| length.checked_div(other.saturating_mul(twice));
        (ONE, 0, [grown(down)?, grown(across)?])
    };
    let radius = wide.max(high);
    if radius > FARTHEST {
        return None;
    }
    // Seen from below where angles shrink, so that they grow.
    let mirror = if sweep { ONE } else { ONE.saturating_neg() };
    let side = if large == sweep {
        height.saturating_neg()
    } else {
        height
    };
    let from_centre = |chord: i128| {
        [
            scaled(chord, ex).saturating_sub(scaled(side, ey)),
            scaled(mirror, scaled(chord, ey).saturating_add(scaled(side, ex))),
        ]
    };
    let start = from_centre(half);
    let end = from_centre(half.saturating_neg());
    let (mut halvings, mut reach) = (0_u32, QUARTER);
    while radius > reach {
        halvings = halvings.saturating_add(1);
        reach = reach.saturating_mul(64);
    }
    let (mut unit, mut at) = (Vec::new(), start);
    for quarter in 0..3_u32 {
        let [[ax, ay], [bx, by]] = [at, end];
        let ahead = sum(ax, by, ay.saturating_neg(), bx) >= 0 && sum(ax, bx, ay, by) >= 0;
        // The larger part is two quarters at least.
        if ahead && !(large && quarter < 2) {
            break;
        }
        let next = [ay.saturating_neg(), ax];
        bend([at, next], halvings, &mut unit);
        at = next;
    }
    if at != end {
        bend([at, end], halvings, &mut unit);
    }
    // From the start, which the arc leaves exactly, to the end, which it reaches exactly.
    let [sx, sy] = start;
    let placed = |[px, py]: Point| {
        let right = scaled(px.saturating_sub(sx), wide);
        let below = scaled(scaled(py.saturating_sub(sy), mirror), high);
        [
            x0.saturating_add(sum(cos, right, sin.saturating_neg(), below) >> BITS),
            y0.saturating_add(sum(sin, right, cos, below) >> BITS),
        ]
    };
    let mut found: Vec<[Point; 3]> = unit.into_iter().map(|curve| curve.map(placed)).collect();
    if let Some(last) = found.last_mut() {
        last[2] = [x1, y1];
    }
    Some(found)
}

/// The length of `vector` and its direction, one long.
fn polar(vector: Point) -> (i128, Point) {
    let [across, down] = vector;
    let used = bits(across).max(bits(down));
    let (up, back) = (
        SIGNIFICANT.saturating_sub(used),
        used.saturating_sub(SIGNIFICANT),
    );
    let [x, y] = vector.map(|part| part.wrapping_shl(up).wrapping_shr(back));
    let length = sum(x, x, y, y).checked_isqrt().unwrap_or_default();
    let direction = [x, y].map(|part| (part << BITS).checked_div(length).unwrap_or_default());
    (length.wrapping_shr(up).wrapping_shl(back), direction)
}

/// The sum of two products.
const fn sum(left: i128, by: i128, right: i128, times: i128) -> i128 {
    left.saturating_mul(by)
        .saturating_add(right.saturating_mul(times))
}
