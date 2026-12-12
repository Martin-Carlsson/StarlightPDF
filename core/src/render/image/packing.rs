//! Samples packed in rows, highest bit first, each row padded to a byte (ISO 32000-2:2020,
//! 8.9.5.2).

use crate::render::image::samples::FULL;

/// The largest sample of `bits`.
pub(in crate::render) const fn largest(bits: u32) -> u16 {
    FULL.wrapping_shr(16_u32.saturating_sub(bits))
}

/// Packs `values` of `bits` into `row`, highest bit first, the last byte padded (8.9.5.2).
pub(in crate::render) fn pack(values: &[u16], bits: u8, row: &mut [u8]) {
    match bits {
        8 => {
            for (byte, value) in row.iter_mut().zip(values) {
                *byte = u8::try_from(*value).unwrap_or(u8::MAX);
            }
        }
        16 => {
            for (pair, value) in row.chunks_mut(2).zip(values) {
                for (byte, shift) in pair.iter_mut().zip([8_u32, 0]) {
                    *byte = u8::try_from(value.wrapping_shr(shift) & 0xFF).unwrap_or_default();
                }
            }
        }
        _ => {
            let width = u32::from(bits);
            let (mut held, mut count, mut at) = (0_u32, 0_u32, 0_usize);
            for value in values {
                held = held.wrapping_shl(width) | u32::from(*value);
                count = count.saturating_add(width);
                if count >= 8 {
                    count = count.saturating_sub(8);
                    if let Some(byte) = row.get_mut(at) {
                        *byte = u8::try_from(held.wrapping_shr(count) & 0xFF).unwrap_or_default();
                    }
                    at = at.saturating_add(1);
                }
            }
            if count > 0
                && let Some(byte) = row.get_mut(at)
            {
                *byte = u8::try_from(held.wrapping_shl(8_u32.saturating_sub(count)) & 0xFF)
                    .unwrap_or_default();
            }
        }
    }
}

/// Sample `index` of `bits` of the row `raw`, highest bit first (8.9.5.2).
pub(in crate::render) fn sample(raw: &[u8], index: usize, bits: u32) -> u32 {
    let byte = |at: usize| u32::from(raw.get(at).copied().unwrap_or(0));
    match bits {
        8 => byte(index),
        16 => {
            let at = index.saturating_mul(2);
            byte(at).wrapping_shl(8) | byte(at.saturating_add(1))
        }
        _ => {
            let width = usize::try_from(bits).unwrap_or(1);
            let bit = index.saturating_mul(width);
            let shift = 8_usize.saturating_sub(width).saturating_sub(bit & 7);
            let mask = 1_u32.wrapping_shl(bits).saturating_sub(1);
            byte(bit.wrapping_shr(3)).wrapping_shr(u32::try_from(shift).unwrap_or(0)) & mask
        }
    }
}

/// The samples of a row of `columns` pixels of `channels`.
pub(in crate::render) fn samples(columns: u32, channels: usize) -> Option<usize> {
    usize::try_from(columns).ok()?.checked_mul(channels)
}

/// The bytes of a row of `columns` pixels of `channels` samples of `bits`, padded (8.9.5.2).
pub(in crate::render) fn stride(columns: u32, channels: usize, bits: u8) -> Option<usize> {
    usize::try_from(columns)
        .ok()?
        .checked_mul(channels)?
        .checked_mul(usize::from(bits))?
        .checked_add(7)
        .map(|total| total >> 3_u32)
}
