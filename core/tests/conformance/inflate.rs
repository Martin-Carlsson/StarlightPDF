//! Reads the zlib streams a save writes, of any block type (RFC 1950; RFC 1951, 3.2.3), sharing no code with the
//! library.

use core::iter::repeat_n;

/// The modulus of Adler-32 (RFC 1950, 8.2).
const ADLER: u32 = 0xFFF1;

/// Each distance code's shortest distance (RFC 1951, 3.2.5).
const DISTANCES: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 0x3001, 0x4001, 0x6001,
];

/// Each length code's shortest length (RFC 1951, 3.2.5).
const LENGTHS: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];

/// The order of the code length code lengths (RFC 1951, 3.2.7).
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// A canonical Huffman code (RFC 1951, 3.2.2; ITU-T T.81, Annex C).
pub(crate) struct Code {
    /// Codes of each length from 1.
    counts: Vec<usize>,
    /// The symbols by code.
    symbols: Vec<u16>,
}

impl Code {
    /// The code of `counts` and `symbols`; fails when a length has more codes than fit.
    ///
    /// # Errors
    ///
    /// When a length has more codes than fit.
    pub(crate) fn checked(counts: Vec<usize>, symbols: Vec<u16>) -> Result<Self, Fault> {
        let mut room = 1_usize;
        for &count in &counts {
            room = room
                .saturating_mul(2)
                .checked_sub(count)
                .ok_or("a Huffman code with too many codes")?;
        }
        Ok(Self { counts, symbols })
    }

    /// The code of each symbol's length in `lengths`, 0 giving it none; fails, as zlib does, when
    /// incomplete, but for an empty code and, unless `code_lengths`, one of a single 1-bit code
    /// (RFC 1951, 3.2.2, 3.2.7).
    ///
    /// # Errors
    ///
    /// When a length has more codes than fit, or the code is incomplete as above.
    fn of_lengths(lengths: &[u8], code_lengths: bool) -> Result<Self, Fault> {
        let mut counts = Vec::new();
        let mut symbols = Vec::new();
        for length in 1..=15_u8 {
            let before = symbols.len();
            for (&given, symbol) in lengths.iter().zip(0_u16..) {
                if given == length {
                    symbols.push(symbol);
                }
            }
            counts.push(symbols.len().saturating_sub(before));
        }
        let code = Self::checked(counts, symbols)?;
        let room = code.counts.iter().fold(1_usize, |left, &count| {
            left.saturating_mul(2).saturating_sub(count)
        });
        let longest = code.counts.iter().rposition(|&count| count > 0);
        if room > 0 && longest.is_some_and(|at| at > 0 || code_lengths) {
            return Err("an incomplete Huffman code");
        }
        Ok(code)
    }

    /// The next symbol of the bits `next` gives.
    ///
    /// # Errors
    ///
    /// When `next` fails or the bits are no code.
    pub(crate) fn read<F>(&self, mut next: F) -> Result<u16, Fault>
    where
        F: FnMut() -> Result<usize, Fault>,
    {
        let (mut code, mut first, mut index) = (0_usize, 0_usize, 0_usize);
        for &count in &self.counts {
            code |= next()?;
            let rank = code.checked_sub(first).ok_or("no such Huffman code")?;
            if rank < count {
                return index
                    .checked_add(rank)
                    .and_then(|at| self.symbols.get(at))
                    .copied()
                    .ok_or("no such symbol");
            }
            index = index.saturating_add(count);
            first = first.saturating_add(count).saturating_mul(2);
            code = code.saturating_mul(2);
        }
        Err("no such Huffman code")
    }
}

/// A fault in the file.
pub(crate) type Fault = &'static str;

/// RFC 1951's bits, each byte's lowest first.
struct Inflate<'data> {
    /// The index of the next bit.
    at: usize,
    /// The compressed data.
    data: &'data [u8],
    /// Most bytes `out` may hold.
    most: usize,
    /// What is decoded so far.
    out: Vec<u8>,
}

impl Inflate<'_> {
    /// The next bit.
    ///
    /// # Errors
    ///
    /// When the data ends.
    fn bit(&mut self) -> Result<usize, Fault> {
        let byte = *self
            .data
            .get(self.at.wrapping_shr(3))
            .ok_or("the compressed data ends early")?;
        let shift = u32::try_from(self.at & 7).map_err(|_error| "a bit")?;
        self.at = self.at.saturating_add(1);
        Ok(usize::from(byte.wrapping_shr(shift) & 1))
    }

    /// The next `count` bits as a number, its lowest first.
    ///
    /// # Errors
    ///
    /// When the data ends.
    fn bits(&mut self, count: usize) -> Result<usize, Fault> {
        let (mut value, mut place) = (0_usize, 1_usize);
        for _ in 0..count {
            value = value.saturating_add(self.bit()?.saturating_mul(place));
            place = place.saturating_mul(2);
        }
        Ok(value)
    }

    /// Decodes a block of symbols (RFC 1951, 3.2.5).
    ///
    /// # Errors
    ///
    /// When the data ends, holds a symbol no table has or a distance before the start, or decodes past `most`.
    fn block(&mut self, literal: &Code, distance: &Code) -> Result<(), Fault> {
        loop {
            if self.out.len() > self.most {
                return Err("too much data");
            }
            let symbol = self.symbol(literal)?;
            let Some(index) = symbol.checked_sub(257) else {
                if symbol == 256 {
                    return Ok(());
                }
                self.out
                    .push(u8::try_from(symbol).map_err(|_error| "a literal")?);
                continue;
            };
            let base = *LENGTHS.get(usize::from(index)).ok_or("no such length")?;
            let extra = if index < 8 || index == 28 {
                0
            } else {
                usize::from(index.wrapping_shr(2).saturating_sub(1))
            };
            let length = usize::from(base).saturating_add(self.bits(extra)?);
            let code = self.symbol(distance)?;
            let near = *DISTANCES.get(usize::from(code)).ok_or("no such distance")?;
            let more = usize::from(code.wrapping_shr(1).saturating_sub(1));
            let back = usize::from(near).saturating_add(self.bits(more)?);
            let start = self
                .out
                .len()
                .checked_sub(back)
                .ok_or("a distance before the start")?;
            for at in (start..).take(length) {
                let byte = *self.out.get(at).ok_or("a distance before the start")?;
                self.out.push(byte);
            }
        }
    }

    /// Decodes every block (RFC 1951, 3.2.3).
    ///
    /// # Errors
    ///
    /// When a block is of the reserved type or cannot be decoded.
    fn blocks(&mut self) -> Result<(), Fault> {
        loop {
            let last = self.bit()? == 1;
            match self.bits(2)? {
                1 => {
                    let literal = [[8_u8; 144].as_slice(), &[9; 112], &[7; 24], &[8; 8]].concat();
                    // Distance codes 30 and 31 complete the code but never occur (3.2.6).
                    let distance = Code::of_lengths(&[5; 32], false)?;
                    self.block(&Code::of_lengths(&literal, false)?, &distance)?;
                }
                0 => self.stored()?,
                2 => {
                    let (literal, distance) = self.dynamic()?;
                    self.block(&literal, &distance)?;
                }
                _ => return Err("a reserved block type"),
            }
            if last {
                return Ok(());
            }
        }
    }

    /// The literal and distance codes of a dynamic block's header (RFC 1951, 3.2.7).
    ///
    /// # Errors
    ///
    /// When the data ends, or the header has more codes than RFC 1951 defines, a repeat with no length before, lengths past the codes, or a code over-full or incomplete.
    fn dynamic(&mut self) -> Result<(Code, Code), Fault> {
        let literals = self.bits(5)?.saturating_add(257);
        let distances = self.bits(5)?.saturating_add(1);
        let count = self.bits(4)?.saturating_add(4);
        // RFC 1951, 3.2.5 has no codes past these; zlib rejects them.
        if literals > 286 || distances > 30 {
            return Err("more codes than RFC 1951 defines");
        }
        let mut sizes = [0_u8; 19];
        for &at in ORDER.iter().take(count) {
            let size = u8::try_from(self.bits(3)?).map_err(|_error| "a code length")?;
            *sizes.get_mut(at).ok_or("a code length")? = size;
        }
        let lengths = Code::of_lengths(&sizes, true)?;
        let total = literals.saturating_add(distances);
        let mut all: Vec<u8> = Vec::new();
        while all.len() < total {
            let symbol = self.symbol(&lengths)?;
            let (value, repeat) = match symbol {
                0..=15 => (u8::try_from(symbol).map_err(|_error| "a code length")?, 1),
                16 => (
                    *all.last().ok_or("a repeat with no length before")?,
                    self.bits(2)?.saturating_add(3),
                ),
                17 => (0, self.bits(3)?.saturating_add(3)),
                _ => (0, self.bits(7)?.saturating_add(11)),
            };
            all.extend(repeat_n(value, repeat));
        }
        if all.len() != total {
            return Err("code lengths past the codes");
        }
        let (literal, distance) = all.split_at(literals);
        Ok((
            Code::of_lengths(literal, false)?,
            Code::of_lengths(distance, false)?,
        ))
    }

    /// Copies a stored block (RFC 1951, 3.2.4).
    ///
    /// # Errors
    ///
    /// When the data ends, LEN and NLEN disagree or the output passes `most`.
    fn stored(&mut self) -> Result<(), Fault> {
        let start = self.at.saturating_add(7).wrapping_shr(3);
        let header = self
            .data
            .get(start..start.saturating_add(4))
            .ok_or("the compressed data ends early")?;
        let (length, complement) = (
            number(&[
                header.get(1).copied().unwrap_or(0),
                header.first().copied().unwrap_or(0),
            ]),
            number(&[
                header.get(3).copied().unwrap_or(0),
                header.get(2).copied().unwrap_or(0),
            ]),
        );
        if length ^ complement != 0xFFFF {
            return Err("a stored block's LEN and NLEN disagree");
        }
        let from = start.saturating_add(4);
        let bytes = self
            .data
            .get(from..from.saturating_add(length))
            .ok_or("the compressed data ends early")?;
        self.out.extend_from_slice(bytes);
        if self.out.len() > self.most {
            return Err("too much data");
        }
        self.at = from.saturating_add(length).saturating_mul(8);
        Ok(())
    }

    /// The next symbol of `code`.
    ///
    /// # Errors
    ///
    /// When the data ends or the bits are no code of `code`.
    fn symbol(&mut self, code: &Code) -> Result<u16, Fault> {
        code.read(|| self.bit())
    }
}

/// The zlib stream at the start of `data`, decoded to at most `left` bytes, which it takes whether or not it succeeds,
/// and checked, and what follows it (RFC 1950, 2.2; RFC 1951, 3.2.3).
///
/// # Errors
///
/// When `data` does not start with a zlib stream that decodes to at most `left` bytes and whose Adler-32 matches.
pub(crate) fn inflate<'data>(
    data: &'data [u8],
    left: &mut usize,
) -> Result<(Vec<u8>, &'data [u8]), Fault> {
    let (&[method, flags], body) = data.split_first_chunk().ok_or("a short zlib stream")?;
    if method & 15 != 8 || flags & 0x20 != 0 || number(&[method, flags]).checked_rem(31) != Some(0)
    {
        return Err("not a zlib stream");
    }
    let mut state = Inflate {
        at: 0,
        data: body,
        most: *left,
        out: Vec::new(),
    };
    let read = state.blocks();
    *left = left.saturating_sub(state.out.len());
    read?;
    let end = state.at.saturating_add(7).wrapping_shr(3);
    let (sum, after) = body
        .get(end..)
        .and_then(|rest| rest.split_first_chunk::<4>())
        .ok_or("no Adler-32")?;
    let (mut low, mut high) = (1_u32, 0_u32);
    for &byte in &state.out {
        low = low
            .saturating_add(u32::from(byte))
            .checked_rem(ADLER)
            .ok_or("Adler-32")?;
        high = high
            .saturating_add(low)
            .checked_rem(ADLER)
            .ok_or("Adler-32")?;
    }
    if u32::try_from(number(sum)).ok() != Some(high.wrapping_shl(16) | low) {
        return Err("a wrong Adler-32");
    }
    Ok((state.out, after))
}

/// The big-endian number `bytes` hold.
pub(crate) fn number(bytes: &[u8]) -> usize {
    bytes.iter().fold(0, |value: usize, &byte| {
        value.saturating_mul(256).saturating_add(usize::from(byte))
    })
}
