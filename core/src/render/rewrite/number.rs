//! Numbers of content written (ISO 32000-2:2020, 7.3.3).

use crate::render::fixed::Fixed;
use crate::render::geometry::Matrix;

/// The fraction digits a number is written to; its last tells how sums and products rounded.
const DIGITS: u32 = 10;

/// Appends the terms of `matrix`, a product or sum of others: they tell nothing of how those
/// rounded, and move nothing that shows.
pub(crate) fn combined(out: &mut String, matrix: &Matrix) {
    let [first, second, third, fourth, across, down] = matrix.terms;
    for term in [first, second, third, fourth] {
        rounded(out, term, 8);
        out.push(' ');
    }
    for term in [across, down] {
        summed(out, term);
        out.push(' ');
    }
}

/// Appends `value` in decimal, to [`DIGITS`] fraction digits.
pub(crate) fn decimal(out: &mut String, value: Fixed) {
    rounded(out, value, DIGITS);
}

/// Appends `value` in decimal, to `digits` fraction digits, 18 at most.
pub(crate) fn rounded(out: &mut String, value: Fixed, digits: u32) {
    let unit = 10_u128.saturating_pow(digits);
    let bits = i128::from(value.bits());
    let scaled = bits
        .unsigned_abs()
        .saturating_mul(unit)
        .saturating_add(1 << 31_u32)
        >> 32_u32;
    let whole = scaled.checked_div(unit).unwrap_or_default();
    let fraction = scaled.checked_rem(unit).unwrap_or_default();
    if bits < 0 && scaled > 0 {
        out.push('-');
    }
    out.push_str(&whole.to_string());
    if fraction > 0 {
        let width = usize::try_from(digits).unwrap_or_default();
        let shown = format!("{fraction:0width$}");
        out.push('.');
        out.push_str(shown.trim_end_matches('0'));
    }
}

/// Appends `value`, a sum of distances, as [`combined`] does.
pub(crate) fn summed(out: &mut String, value: Fixed) {
    rounded(out, value, 5);
}
