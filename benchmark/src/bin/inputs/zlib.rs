//! A zlib encoder.

use std::collections::HashMap;

/// Bits gathered into bytes, each byte's lowest first (RFC 1951, 3.1.1).
#[derive(Default)]
struct Bits {
    /// Whole bytes.
    bytes: Vec<u8>,
    /// Bits in `held`.
    count: u32,
    /// The bits of the byte begun.
    held: u32,
}

impl Bits {
    /// Appends a Huffman code of `width` bits, its highest first.
    fn code(&mut self, code: u32, width: u32) -> Option<()> {
        let unused = 32_u32.saturating_sub(width);
        self.push(code.reverse_bits().wrapping_shr(unused), width)
    }

    /// Appends a match of `length` bytes, 3 to 258, `distance` back (RFC 1951, 3.2.5).
    fn copy(&mut self, length: usize, distance: usize) -> Option<()> {
        if length == 258 {
            self.symbol(285)?;
        } else {
            let (code, extra, width) = split(length.saturating_sub(3), 2)?;
            self.symbol(code.saturating_add(257))?;
            self.push(extra, width)?;
        }
        let (code, extra, width) = split(distance.saturating_sub(1), 1)?;
        self.code(code, 5)?;
        self.push(extra, width)
    }

    /// Appends the lowest `width` bits, at most 16, of `value`, which has no others.
    fn push(&mut self, value: u32, width: u32) -> Option<()> {
        self.held |= value.wrapping_shl(self.count);
        self.count = self.count.saturating_add(width);
        while self.count >= 8 {
            self.bytes.push(u8::try_from(self.held & 0xFF).ok()?);
            self.held = self.held.wrapping_shr(8);
            self.count = self.count.saturating_sub(8);
        }
        Some(())
    }

    /// Appends a literal, end or length symbol in its fixed code (RFC 1951, 3.2.6).
    fn symbol(&mut self, symbol: u32) -> Option<()> {
        match symbol {
            0..=143 => self.code(symbol.saturating_add(0x30), 8),
            144..=255 => self.code(symbol.saturating_add(0x100), 9),
            256..=279 => self.code(symbol.saturating_sub(256), 7),
            _ => self.code(symbol.saturating_sub(88), 8),
        }
    }
}

/// The Adler-32 of `data` (RFC 1950, 8.2).
fn adler(data: &[u8]) -> Option<u32> {
    let (mut low, mut high) = (1_u32, 0_u32);
    for &byte in data {
        low = low.saturating_add(u32::from(byte)).checked_rem(0xFFF1)?;
        high = high.saturating_add(low).checked_rem(0xFFF1)?;
    }
    Some(high.wrapping_shl(16) | low)
}

/// A zlib stream of `data`: literals and matches in one fixed-Huffman block (RFC 1950; RFC 1951).
pub(crate) fn compress(data: &[u8]) -> Option<Vec<u8>> {
    let mut bits = Bits::default();
    bits.push(0x0178, 16)?;
    // The last block, in the fixed code.
    bits.push(0b011, 3)?;
    let mut seen = HashMap::new();
    let mut at = 0_usize;
    while let Some((&byte, _)) = data.get(at..).and_then(<[u8]>::split_first) {
        if let Some((length, distance)) = matched(data, at, &mut seen) {
            bits.copy(length, distance)?;
            at = at.saturating_add(length);
        } else {
            bits.symbol(u32::from(byte))?;
            at = at.saturating_add(1);
        }
    }
    bits.symbol(256)?;
    bits.push(0, 7)?;
    let sum = adler(data)?;
    for shift in [24_u32, 16, 8, 0] {
        bits.bytes
            .push(u8::try_from(sum.wrapping_shr(shift) & 0xFF).ok()?);
    }
    Some(bits.bytes)
}

/// The length and distance of a match for `data` from `at`, where `seen` last had its three bytes.
fn matched<'data>(
    data: &'data [u8],
    at: usize,
    seen: &mut HashMap<&'data [u8], usize>,
) -> Option<(usize, usize)> {
    let start = seen.insert(data.get(at..at.checked_add(3)?)?, at)?;
    let distance = at.checked_sub(start).filter(|&back| back <= 0x8000)?;
    let length = data
        .get(at..)?
        .iter()
        .zip(data.get(start..)?)
        .take(258)
        .take_while(|&(one, other)| one == other)
        .count();
    Some((length, distance))
}

/// The code of `value`, its extra bits and their count, where the code keeps `kept` bits after the highest.
fn split(value: usize, kept: u32) -> Option<(u32, u32, u32)> {
    let number = u32::try_from(value).ok()?;
    let width = number.checked_ilog2().unwrap_or(0).saturating_sub(kept);
    let code = width
        .wrapping_shl(kept)
        .saturating_add(number.wrapping_shr(width));
    let mask = 1_u32.wrapping_shl(width).saturating_sub(1);
    Some((code, number & mask, width))
}
