//! The sine in fixed point.

/// Fraction bits.
pub(crate) const BITS: u32 = 60;

/// One.
pub(crate) const ONE: i128 = 0x1000_0000_0000_0000;

/// Radians in a degree.
const RADIANS: i128 = 0x0047_7D1A_894A_74E4;

/// The product of `left` and `right`.
pub(crate) const fn scaled(left: i128, right: i128) -> i128 {
    left.saturating_mul(right).saturating_add(ONE >> 1_u32) >> BITS
}

/// The sine of `degrees`, from 0 to 450.
pub(crate) fn sine(degrees: i128) -> i128 {
    let [quarter, half, all] = [90, 180, 360].map(|whole: i128| whole << BITS);
    let mut angle = if degrees >= all {
        degrees.saturating_sub(all)
    } else {
        degrees
    };
    let negative = angle >= half;
    if negative {
        angle = angle.saturating_sub(half);
    }
    if angle > quarter {
        angle = half.saturating_sub(angle);
    }
    let complement = angle > quarter >> 1_u32;
    if complement {
        angle = quarter.saturating_sub(angle);
    }
    let radians = angle.saturating_mul(RADIANS) >> BITS;
    let square = scaled(radians, radians);
    let (mut term, first) = if complement {
        (ONE, 1_i128)
    } else {
        (radians, 2_i128)
    };
    let mut sum = term;
    for at in (first..first.saturating_add(20)).step_by(2) {
        let below = at.saturating_mul(at.saturating_add(1));
        term = scaled(term, square).checked_div(below).unwrap_or(0);
        term = term.saturating_neg();
        sum = sum.saturating_add(term);
    }
    if negative { sum.saturating_neg() } else { sum }
}
