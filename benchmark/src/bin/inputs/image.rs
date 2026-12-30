//! The image: 2,000 x 2,600 pixels of 8-bit RGB.

use core::iter::{once, repeat_n};

use crate::random::Random;

/// Bytes of a row.
const ROW: usize = 6000;

/// `image` with PNG's Paeth filter on every row (ISO 32000-2:2020, 7.4.4.4; PNG, 9.4).
pub(crate) fn paeth(image: &[u8]) -> Vec<u8> {
    let mut filtered = Vec::new();
    let (rows, _) = image.as_chunks::<ROW>();
    for (row, up) in rows.iter().zip(once(&[0; ROW]).chain(rows)) {
        filtered.push(4);
        let lefts = repeat_n(&0, 3).chain(row);
        let corners = repeat_n(&0, 3).chain(up);
        filtered.extend(row.iter().zip(lefts).zip(up.iter().zip(corners)).map(
            |((byte, left), (over, corner))| byte.wrapping_sub(predicted(*left, *over, *corner)),
        ));
    }
    filtered
}

/// PNG's Paeth predictor of the bytes to the left, above and above left.
fn predicted(left: u8, over: u8, corner: u8) -> u8 {
    let from_left = over.abs_diff(corner);
    let from_over = left.abs_diff(corner);
    let from_corner = u16::from(left)
        .saturating_add(u16::from(over))
        .abs_diff(u16::from(corner).saturating_mul(2));
    if from_left <= from_over && u16::from(from_left) <= from_corner {
        left
    } else if u16::from(from_over) <= from_corner {
        over
    } else {
        corner
    }
}

/// The image: a gradient with noise.
pub(crate) fn rgb() -> Option<Vec<u8>> {
    let mut random = Random::new();
    let mut image = Vec::new();
    for down in 0_u32..2600 {
        for across in 0_u32..2000 {
            let sum = across.saturating_add(down);
            for (level, shift) in [(across, 3), (down, 4), (sum, 5)] {
                let sample = level.wrapping_shr(shift).saturating_add(random.below(4));
                image.push(u8::try_from(sample).ok()?);
            }
        }
    }
    Some(image)
}
