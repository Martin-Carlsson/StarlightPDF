//! Streaming zlib decoder (RFC 1950, RFC 1951).

use crate::pull::Pull;
use crate::store::Objects;
use crate::{ErrorCode, PdfError};

/// The Adler-32 modulus (RFC 1950, 8.2).
const ADLER_MOD: u32 = 0xFFF1;

/// Bytes summed before the Adler-32 sums are reduced: the most that cannot overflow 32 bits
/// (RFC 1950, 9).
const ADLER_RUN: usize = 5552;

/// Work of a compressed block's header, which may bring no output.
const BLOCK_WORK: u64 = 256;

/// The read buffer's size.
const BUFFER: usize = 0x1000;

/// Base distances of distance symbols 0 to 29 (RFC 1951, 3.2.5).
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12_289, 0x4001, 0x6001,
];

/// Extra bits of distance symbols 0 to 29 (RFC 1951, 3.2.5).
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

/// Bits the fast table of a [`Huffman`] code resolves at once.
const FAST: u32 = 9;

/// Base lengths of length symbols 257 to 285 (RFC 1951, 3.2.5).
const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];

/// Extra bits of length symbols 257 to 285 (RFC 1951, 3.2.5).
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];

/// The longest match (RFC 1951, 3.2.5).
const MATCH: usize = 258;

/// The error operation name.
const OPERATION: &str = "inflate";

/// Order of the code length code lengths (RFC 1951, 3.2.7).
const ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Work of a stored block's header, which may bring no output.
const STORED_WORK: u64 = 4;

/// The window size (RFC 1951, 2).
const WINDOW: usize = 0x8000;

/// Adler-32 (RFC 1950, 8.2).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Adler32 {
    /// The sum of the sums.
    high: u32,
    /// The sum of the bytes, plus 1.
    low: u32,
}

impl Adler32 {
    /// The checksum of no bytes.
    pub(crate) const fn new() -> Self {
        Self { high: 0, low: 1 }
    }

    /// Adds `bytes`, the sums reduced once a run (RFC 1950, 9).
    pub(crate) fn update(&mut self, bytes: &[u8]) {
        for run in bytes.chunks(ADLER_RUN) {
            for &byte in run {
                self.low = self.low.wrapping_add(u32::from(byte));
                self.high = self.high.wrapping_add(self.low);
            }
            self.low = self.low.wrapping_rem(ADLER_MOD);
            self.high = self.high.wrapping_rem(ADLER_MOD);
        }
    }

    /// The checksum.
    pub(crate) const fn value(self) -> u32 {
        self.high.wrapping_shl(16) | self.low
    }
}

/// Reads bits and bytes from the input.
#[derive(Debug)]
struct Bits<P> {
    /// Read-ahead input.
    buffer: Vec<u8>,
    /// Unread bits in `value`.
    count: u32,
    /// The valid bytes in `buffer`.
    end: usize,
    /// Whether the input ended.
    ended: bool,
    /// The input.
    inner: P,
    /// The next unread byte in `buffer`.
    position: usize,
    /// Unread bits, the next lowest.
    value: u64,
}

impl<P: Pull> Bits<P> {
    /// Drops the unread bits of the current byte.
    const fn align(&mut self) {
        self.skip(self.count & 7);
    }

    /// The next `count` bits, least significant first.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] if the input ends or is damaged; from the input, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn bits(&mut self, count: u8) -> Result<u16, PdfError> {
        let width = u32::from(count);
        self.need(width)?;
        let mask = 1_u64.wrapping_shl(width).wrapping_sub(1);
        let value = u16::try_from(self.value & mask).unwrap_or_default();
        self.skip(width);
        Ok(value)
    }

    /// The next whole byte; the input ending is an error.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] if the input ends or is damaged; from the input, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn byte(&mut self) -> Result<u8, PdfError> {
        self.align();
        u8::try_from(self.bits(8)?).ok().ok_or_else(malformed)
    }

    /// Fills `out` from the next whole bytes as far as they are at hand, reading the input only
    /// when none are; the count.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] if the input ends or is damaged; from the input, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn bytes(&mut self, out: &mut [u8]) -> Result<usize, PdfError> {
        self.align();
        let mut count = 0_usize;
        while self.count >= 8 {
            let Some(slot) = out.get_mut(count) else {
                return Ok(count);
            };
            *slot = u8::try_from(self.value & 0xFF).unwrap_or_default();
            self.skip(8);
            count = count.wrapping_add(1);
        }
        if count == 0 && self.position >= self.end {
            self.load()?;
        }
        let held = self.buffer.get(self.position..self.end).unwrap_or_default();
        let rest = out.get_mut(count..).unwrap_or_default();
        let taken = held.len().min(rest.len());
        rest.get_mut(..taken)
            .ok_or_else(malformed)?
            .copy_from_slice(held.get(..taken).ok_or_else(malformed)?);
        self.position = self.position.wrapping_add(taken);
        Ok(count.wrapping_add(taken))
    }

    /// The next symbol of `table` (RFC 1951, 3.2.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a code not in `table` or if the input ends or is damaged; from the input, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn decode(&mut self, table: &Huffman) -> Result<u16, PdfError> {
        self.refill();
        if let Some((symbol, width)) = table.lookup(self.value)
            && width <= self.count
        {
            self.skip(width);
            return Ok(symbol);
        }
        let mut code = 0_u16;
        let mut first = 0_u16;
        let mut index = 0_u16;
        for length in 1..16_u32 {
            let longer = table
                .counts
                .get(usize::try_from(length).unwrap_or_default()..)
                .unwrap_or_default();
            if self.count < length {
                // Bits no code can begin are damage, not data cut short.
                if longer.iter().all(|&count| count == 0) {
                    return Err(malformed());
                }
                self.need(length)?;
            }
            code |= u16::from(self.value.wrapping_shr(length.wrapping_sub(1)) & 1 == 1);
            let count = *longer.first().ok_or_else(malformed)?;
            if code < first.wrapping_add(count) {
                self.skip(length);
                let symbol = usize::from(index.wrapping_add(code.wrapping_sub(first)));
                return table.symbols.get(symbol).copied().ok_or_else(malformed);
            }
            index = index.wrapping_add(count);
            first = first.wrapping_add(count).wrapping_shl(1);
            code = code.wrapping_shl(1);
        }
        Err(malformed())
    }

    /// Reads the input into the spent buffer; the input ending is an error.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] if the input ends or is damaged; from the input, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn load(&mut self) -> Result<(), PdfError> {
        self.end = self.inner.pull(&mut self.buffer)?.min(self.buffer.len());
        self.position = 0;
        if self.end == 0 {
            self.ended = true;
            return Err(malformed());
        }
        Ok(())
    }

    /// Holds at least `count` bits, reading the input only once the buffer is spent.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] if the input ends or is damaged; from the input, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn need(&mut self, count: u32) -> Result<(), PdfError> {
        self.refill();
        while self.count < count {
            self.load()?;
            self.refill();
        }
        Ok(())
    }

    /// Takes the buffered bytes into `value` as far as it holds them.
    fn refill(&mut self) {
        while self.count <= 56 {
            let Some(&byte) = self
                .buffer
                .get(self.position)
                .filter(|_| self.position < self.end)
            else {
                return;
            };
            self.value |= u64::from(byte).wrapping_shl(self.count);
            self.count = self.count.wrapping_add(8);
            self.position = self.position.wrapping_add(1);
        }
    }

    /// Drops `count` bits.
    const fn skip(&mut self, count: u32) {
        self.value = self.value.wrapping_shr(count);
        self.count = self.count.wrapping_sub(count);
    }

    /// A little-endian 16-bit value.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] if the input ends or is damaged; from the input, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn word(&mut self) -> Result<u16, PdfError> {
        let low = self.byte()?;
        let high = self.byte()?;
        Ok(u16::from(low) | u16::from(high).wrapping_shl(8))
    }
}

/// A canonical Huffman code.
#[derive(Clone, Debug)]
struct Huffman {
    /// How many codes have each length.
    counts: [u16; 16],
    /// By the next [`FAST`] bits, the symbol and, shifted 9 bits up, the length of a code that
    /// short; 0 for none.
    fast: [u16; 512],
    /// The symbols ordered by code.
    symbols: [u16; 288],
}

impl Huffman {
    /// No code.
    const EMPTY: Self = Self {
        counts: [0; 16],
        fast: [0; 512],
        symbols: [0; 288],
    };

    /// The fixed distance code (RFC 1951, 3.2.6).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] only were the fixed code over-subscribed, which it is not.
    fn fixed_distance() -> Result<Self, PdfError> {
        Self::new(&[5_u8; 32])
            .map(|(table, _)| table)
            .ok_or_else(malformed)
    }

    /// The fixed literal/length code (RFC 1951, 3.2.6).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] only were the fixed code over-subscribed, which it is not.
    fn fixed_literal() -> Result<Self, PdfError> {
        let mut lengths = [8_u8; 288];
        for (symbol, length) in lengths.iter_mut().enumerate() {
            *length = match symbol {
                144..=255 => 9,
                256..=279 => 7,
                _ => 8,
            };
        }
        Self::new(&lengths)
            .map(|(table, _)| table)
            .ok_or_else(malformed)
    }

    /// The symbol and length of the code `value` begins with, where the fast table resolves it.
    fn lookup(&self, value: u64) -> Option<(u16, u32)> {
        let entry = *self.fast.get(usize::try_from(value & 0x1FF).ok()?)?;
        let width = u32::from(entry >> 9_u8);
        (width != 0).then_some((entry & 0x1FF, width))
    }

    /// The code for `lengths`, and whether it is complete; `None` when over-subscribed.
    fn new(lengths: &[u8]) -> Option<(Self, bool)> {
        let mut counts = [0_u16; 16];
        for &length in lengths {
            let count = counts.get_mut(usize::from(length))?;
            *count = count.wrapping_add(1);
        }
        let mut left = 1_i32;
        let mut offsets = [0_u16; 16];
        let mut total = 0_u16;
        for (length, &count) in counts.iter().enumerate().skip(1) {
            left = left.wrapping_shl(1).wrapping_sub(i32::from(count));
            if left < 0_i32 {
                return None;
            }
            *offsets.get_mut(length)? = total;
            total = total.wrapping_add(count);
        }
        let mut symbols = [0_u16; 288];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                let slot = offsets.get_mut(usize::from(length))?;
                *symbols.get_mut(usize::from(*slot))? = u16::try_from(symbol).ok()?;
                *slot = slot.wrapping_add(1);
            }
        }
        // Codes are read first bit highest, so each indexes the table reversed (RFC 1951, 3.1.1).
        let mut fast = [0_u16; 512];
        let mut code = 0_u16;
        let mut ordered = symbols.iter();
        for length in 1..=FAST {
            for _ in 0..*counts.get(usize::try_from(length).ok()?)? {
                let entry = ordered.next()? | u16::try_from(length).ok()?.wrapping_shl(9);
                let mut slot = usize::from(
                    code.reverse_bits()
                        .wrapping_shr(16_u32.wrapping_sub(length)),
                );
                while let Some(place) = fast.get_mut(slot) {
                    *place = entry;
                    slot = slot.wrapping_add(1_usize.wrapping_shl(length));
                }
                code = code.wrapping_add(1);
            }
            code = code.wrapping_shl(1);
        }
        Some((
            Self {
                counts,
                fast,
                symbols,
            },
            left == 0,
        ))
    }
}

/// A zlib stream decoded on demand (RFC 1950, RFC 1951).
pub(crate) struct Inflate<'work, P> {
    /// The checksum of the output.
    adler: Adler32,
    /// The input.
    bits: Bits<P>,
    /// The distance code.
    distance: Huffman,
    /// The failure met, after output it still gives: given at the next pull, then its code at
    /// each after.
    failed: Option<(ErrorCode, Option<PdfError>)>,
    /// Whether the current block is the last.
    last: bool,
    /// The literal/length code.
    literal: Huffman,
    /// The stream its warnings name, where known.
    number: Option<u32>,
    /// What takes the work and warnings, where something does.
    objects: Option<Objects<'work>>,
    /// Where decoding is.
    state: State,
    /// The last 32 KiB of output.
    window: Vec<u8>,
    /// The bytes output so far.
    written: u64,
}

impl<'work, P: Pull> Inflate<'work, P> {
    /// Starts the next block (RFC 1951, 3.2.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged block header or codes or input, [`ErrorCode::LimitExceeded`] once the work runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed; from the input, also [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out.
    fn block(&mut self) -> Result<(), PdfError> {
        self.last = self.bits.bits(1)? == 1;
        let kind = self.bits.bits(2)?;
        if let Some(work) = self.objects.and_then(Objects::work) {
            let units = if kind == 0 { STORED_WORK } else { BLOCK_WORK };
            work.take(units, OPERATION)?;
        }
        match kind {
            0 => {
                self.bits.align();
                let length = self.bits.word()?;
                let complement = self.bits.word()?;
                if length != !complement {
                    return Err(malformed());
                }
                self.state = State::Stored(length);
            }
            1 => {
                self.literal = Huffman::fixed_literal()?;
                self.distance = Huffman::fixed_distance()?;
                self.state = State::Codes;
            }
            2 => {
                self.dynamic()?;
                self.state = State::Codes;
            }
            _ => return Err(malformed()),
        }
        Ok(())
    }

    /// Decodes into `out` what [`fast`](Self::fast) does, then literals up to the first other
    /// symbol, which it then acts on; `made` counts the bytes, also when it fails.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for an invalid code, length or distance or if the input ends or is damaged; from the input, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn codes(&mut self, out: &mut [u8], made: &mut usize) -> Result<(), PdfError> {
        let start = self.fast(out)?;
        *made = start;
        let mut other = None;
        for slot in out.get_mut(start..).unwrap_or_default() {
            let symbol = self.bits.decode(&self.literal)?;
            let Ok(byte) = u8::try_from(symbol) else {
                other = Some(symbol);
                break;
            };
            *slot = byte;
            *made = made.wrapping_add(1);
        }
        self.keep(out.get(start..*made).unwrap_or_default());
        other.map_or(Ok(()), |symbol| self.symbol(symbol))
    }

    /// Copies the match `distance` back of `length` bytes into `out` as far as it holds them; the
    /// count (RFC 1951, 3.2.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a match outside the window.
    fn copy(&mut self, out: &mut [u8], distance: u16, length: u16) -> Result<usize, PdfError> {
        let count = usize::from(length).min(out.len());
        let back = usize::from(distance);
        let mut done = 0_usize;
        while done < count {
            let to = usize::try_from(self.written & 0x7FFF)
                .ok()
                .ok_or_else(malformed)?;
            // The match repeats every `back` bytes, so a run may come from any multiple of that
            // as far back as the bytes it already made.
            let reach = done
                .wrapping_sub(done.checked_rem(back).unwrap_or_default())
                .wrapping_add(back);
            let from = to.wrapping_sub(reach) & 0x7FFF;
            let run = count
                .wrapping_sub(done)
                .min(reach)
                .min(WINDOW.wrapping_sub(from))
                .min(WINDOW.wrapping_sub(to));
            let end = from.wrapping_add(run);
            if end > WINDOW || to.wrapping_add(run) > WINDOW || run == 0 {
                return Err(malformed());
            }
            self.window.copy_within(from..end, to);
            let made = self
                .window
                .get(to..to.wrapping_add(run))
                .ok_or_else(malformed)?;
            out.get_mut(done..done.wrapping_add(run))
                .ok_or_else(malformed)?
                .copy_from_slice(made);
            self.written = self
                .written
                .saturating_add(u64::try_from(run).unwrap_or(u64::MAX));
            done = done.wrapping_add(run);
        }
        self.adler.update(out.get(..count).unwrap_or_default());
        let left = length.wrapping_sub(u16::try_from(count).unwrap_or(u16::MAX));
        self.state = if left == 0 {
            State::Codes
        } else {
            State::Match {
                distance,
                length: left,
            }
        };
        Ok(count)
    }
    /// Reads the codes of a dynamic block (RFC 1951, 3.2.7).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for invalid code lengths or if the input ends or is damaged; from the input, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn dynamic(&mut self) -> Result<(), PdfError> {
        let literals = usize::from(self.bits.bits(5)?).wrapping_add(257);
        let distances = usize::from(self.bits.bits(5)?).wrapping_add(1);
        let lengths_count = usize::from(self.bits.bits(4)?).wrapping_add(4);
        let mut code_lengths = [0_u8; 19];
        for &slot in ORDER.iter().take(lengths_count) {
            *code_lengths.get_mut(slot).ok_or_else(malformed)? = u8::try_from(self.bits.bits(3)?)
                .ok()
                .ok_or_else(malformed)?;
        }
        let (table, complete) = Huffman::new(&code_lengths).ok_or_else(malformed)?;
        if !complete {
            return Err(malformed());
        }
        let total = literals.wrapping_add(distances);
        let mut lengths = [0_u8; 320];
        let mut index = 0_usize;
        while index < total {
            let symbol = self.bits.decode(&table)?;
            let (value, repeat) = match symbol {
                0..=15 => (u8::try_from(symbol).ok().ok_or_else(malformed)?, 1_u16),
                16 => {
                    let previous = index.checked_sub(1).and_then(|last| lengths.get(last));
                    (
                        *previous.ok_or_else(malformed)?,
                        self.bits.bits(2)?.wrapping_add(3),
                    )
                }
                17 => (0, self.bits.bits(3)?.wrapping_add(3)),
                18 => (0, self.bits.bits(7)?.wrapping_add(11)),
                _ => return Err(malformed()),
            };
            for _ in 0..repeat {
                if index >= total {
                    return Err(malformed());
                }
                *lengths.get_mut(index).ok_or_else(malformed)? = value;
                index = index.wrapping_add(1);
            }
        }
        let literal_lengths = lengths.get(..literals).ok_or_else(malformed)?;
        let distance_lengths = lengths.get(literals..total).ok_or_else(malformed)?;
        if literal_lengths.get(256).copied().unwrap_or(0) == 0 {
            return Err(malformed());
        }
        let (literal, literal_complete) = Huffman::new(literal_lengths).ok_or_else(malformed)?;
        let (distance, distance_complete) = Huffman::new(distance_lengths).ok_or_else(malformed)?;
        if !literal_complete
            || (!distance_complete && distance_lengths.iter().any(|&length| length > 1))
        {
            return Err(malformed());
        }
        self.literal = literal;
        self.distance = distance;
        Ok(())
    }

    /// Ends the current block.
    const fn end_block(&mut self) {
        self.state = if self.last {
            State::Trailer
        } else {
            State::Block
        };
    }

    /// Decodes literals and matches into `out` while the longest match fits and its codes are
    /// buffered; the count. Stops before a symbol that is invalid or not in the fast tables.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] only for a match outside the window, which it stops before.
    fn fast(&mut self, out: &mut [u8]) -> Result<usize, PdfError> {
        let mut made = 0_usize;
        let mut kept = 0_usize;
        while out.len().saturating_sub(made) >= MATCH
            && self.bits.end.saturating_sub(self.bits.position) >= 8
        {
            // At least 57 bits; a match in the fast tables takes at most 36.
            self.bits.refill();
            let Some((symbol, width)) = self.literal.lookup(self.bits.value) else {
                break;
            };
            let rest = out.get_mut(made..).unwrap_or_default();
            if let (Ok(byte), Some(slot)) = (u8::try_from(symbol), rest.first_mut()) {
                *slot = byte;
                self.bits.skip(width);
                made = made.wrapping_add(1);
                continue;
            }
            self.keep(out.get(kept..made).unwrap_or_default());
            kept = made;
            let Some((distance, length, used)) = self.matched(symbol, width) else {
                break;
            };
            self.bits.skip(used);
            let to = out.get_mut(made..).unwrap_or_default();
            made = made.wrapping_add(self.copy(to, distance, length)?);
            kept = made;
        }
        self.keep(out.get(kept..made).unwrap_or_default());
        Ok(made)
    }

    /// Decodes into `buf` until it is full or the stream ends; `filled` counts the bytes, also
    /// when it fails.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged zlib stream or input, [`ErrorCode::LimitExceeded`] once the work runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed; from the input, also [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out.
    fn fill(&mut self, buf: &mut [u8], filled: &mut usize) -> Result<(), PdfError> {
        while let Some(rest) = buf.get_mut(*filled..).filter(|rest| !rest.is_empty()) {
            match self.state {
                State::Block => self.block()?,
                State::Codes => {
                    let mut made = 0_usize;
                    let result = self.codes(rest, &mut made);
                    *filled = filled.wrapping_add(made);
                    result?;
                }
                State::Done => break,
                State::Header => self.header()?,
                State::Match { distance, length } => {
                    *filled = filled.wrapping_add(self.copy(rest, distance, length)?);
                }
                State::Stored(0) => self.end_block(),
                State::Stored(left) => *filled = filled.wrapping_add(self.stored(rest, left)?),
                State::Trailer => self.trailer()?,
            }
        }
        Ok(())
    }

    /// Reads the zlib header (RFC 1950, 2.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for an invalid zlib header or if the input ends or is damaged; from the input, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn header(&mut self) -> Result<(), PdfError> {
        let method = self.bits.byte()?;
        let flags = self.bits.byte()?;
        let check = u16::from(method).wrapping_shl(8) | u16::from(flags);
        if method & 0xF != 8
            || method >> 4_u8 > 7
            || check.checked_rem(31) != Some(0)
            || flags & 0x20 != 0
        {
            return Err(malformed());
        }
        self.state = State::Block;
        Ok(())
    }

    /// Records `bytes` output: their checksum and the window.
    fn keep(&mut self, bytes: &[u8]) {
        self.adler.update(bytes);
        let skipped = bytes.len().saturating_sub(WINDOW);
        self.written = self
            .written
            .saturating_add(u64::try_from(skipped).unwrap_or(u64::MAX));
        let mut rest = bytes.get(skipped..).unwrap_or_default();
        while !rest.is_empty() {
            let to = usize::try_from(self.written & 0x7FFF).unwrap_or_default();
            let run = rest.len().min(WINDOW.wrapping_sub(to));
            let (head, tail) = rest.split_at_checked(run).unwrap_or_default();
            if let Some(slots) = self.window.get_mut(to..to.wrapping_add(run)) {
                slots.copy_from_slice(head);
            }
            self.written = self
                .written
                .saturating_add(u64::try_from(run).unwrap_or(u64::MAX));
            rest = tail;
        }
    }

    /// The distance, length and bits of the next match, whose length code is `symbol` in `width`
    /// bits; `None` if it is invalid or not in the fast table.
    fn matched(&self, symbol: u16, width: u32) -> Option<(u16, u16, u32)> {
        let value = self.bits.value;
        let index = usize::from(symbol).checked_sub(257)?;
        let (more, after) = extra(value, width, *LENGTH_EXTRA.get(index)?);
        let length = LENGTH_BASE.get(index)?.wrapping_add(more);
        let (code, taken) = self.distance.lookup(value.wrapping_shr(after))?;
        let slot = usize::from(code);
        let (further, used) = extra(value, after.wrapping_add(taken), *DISTANCE_EXTRA.get(slot)?);
        let distance = DISTANCE_BASE.get(slot)?.wrapping_add(further);
        (u64::from(distance) <= self.written).then_some((distance, length, used))
    }

    /// A decoder of the zlib stream read from `inner`.
    pub(crate) fn new(inner: P) -> Self {
        Self {
            adler: Adler32::new(),
            bits: Bits {
                buffer: vec![0; BUFFER],
                count: 0,
                end: 0,
                ended: false,
                inner,
                position: 0,
                value: 0,
            },
            distance: Huffman::EMPTY,
            failed: None,
            last: false,
            literal: Huffman::EMPTY,
            number: None,
            objects: None,
            state: State::Header,
            window: vec![0; WINDOW],
            written: 0,
        }
    }

    /// Copies as much of a stored block's `left` bytes into `out` as are at hand; the count.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] if the input ends or is damaged; from the input, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn stored(&mut self, out: &mut [u8], left: u16) -> Result<usize, PdfError> {
        let wanted = out.len().min(usize::from(left));
        let count = self.bits.bytes(out.get_mut(..wanted).unwrap_or_default())?;
        self.keep(out.get(..count).unwrap_or_default());
        self.state = State::Stored(left.wrapping_sub(u16::try_from(count).unwrap_or(u16::MAX)));
        Ok(count)
    }

    /// Acts on a literal/length symbol other than a literal.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for an invalid symbol, a distance before the output's start or if the input ends or is damaged; from the input, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn symbol(&mut self, symbol: u16) -> Result<(), PdfError> {
        match symbol {
            256 => self.end_block(),
            257..=285 => {
                let index = usize::from(symbol.wrapping_sub(257));
                let base = *LENGTH_BASE.get(index).ok_or_else(malformed)?;
                let extra = *LENGTH_EXTRA.get(index).ok_or_else(malformed)?;
                let length = base.wrapping_add(self.bits.bits(extra)?);
                let slot = usize::from(self.bits.decode(&self.distance)?);
                let distance_base = *DISTANCE_BASE.get(slot).ok_or_else(malformed)?;
                let distance_extra = *DISTANCE_EXTRA.get(slot).ok_or_else(malformed)?;
                let distance = distance_base.wrapping_add(self.bits.bits(distance_extra)?);
                if u64::from(distance) > self.written {
                    return Err(malformed());
                }
                self.state = State::Match { distance, length };
            }
            _ => return Err(malformed()),
        }
        Ok(())
    }

    /// Ends at data cut short or a wrong Adler-32 with a warning, where `objects` takes them;
    /// else fails with `error` (ISO 32000-2:2020, 7.4.4.1).
    ///
    /// # Errors
    ///
    /// `error` without `objects`; [`ErrorCode::Malformed`] when strict.
    fn tolerate(&mut self, error: PdfError) -> Result<(), PdfError> {
        let Some(objects) = self.objects else {
            return Err(error);
        };
        objects.deviation(
            "7.4.4.1",
            "Flate data cut short or its checksum wrong",
            self.number,
            None,
        )?;
        self.state = State::Done;
        Ok(())
    }

    /// Checks the Adler-32 (RFC 1950, 2.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a wrong checksum or if the input ends or is damaged; from the input, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn trailer(&mut self) -> Result<(), PdfError> {
        let mut expected = 0_u32;
        for _ in 0..4_u8 {
            expected = expected.wrapping_shl(8) | u32::from(self.bits.byte()?);
        }
        if expected != self.adler.value() {
            return self.tolerate(malformed());
        }
        self.state = State::Done;
        Ok(())
    }

    /// The decoder, its blocks' work and its warnings taken by `objects`, the warnings naming
    /// stream `number` where known.
    pub(crate) const fn within(mut self, objects: Objects<'work>, number: Option<u32>) -> Self {
        self.number = number;
        self.objects = Some(objects);
        self
    }
}

impl<P: Pull> Pull for Inflate<'_, P> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        if let Some((code, ref mut pending)) = self.failed {
            return Err(pending
                .take()
                .unwrap_or_else(|| PdfError::new(code, OPERATION)));
        }
        let mut filled = 0_usize;
        // The end met is that of data cut short, never another defect.
        let result = self.fill(buf, &mut filled).or_else(|error| {
            if self.bits.ended {
                self.tolerate(error)
            } else {
                Err(error)
            }
        });
        match result {
            Ok(()) => Ok(filled),
            // What came before the damage is given first.
            Err(error) if filled > 0 => {
                self.failed = Some((error.code(), Some(error)));
                Ok(filled)
            }
            Err(error) => {
                self.failed = Some((error.code(), None));
                Err(error)
            }
        }
    }
}

/// Where decoding is.
#[derive(Clone, Copy, Debug)]
enum State {
    /// At a block header.
    Block,
    /// Inside a compressed block.
    Codes,
    /// Past the end.
    Done,
    /// At the zlib header.
    Header,
    /// Copying a match.
    Match {
        /// The distance back.
        distance: u16,
        /// The bytes left to copy.
        length: u16,
    },
    /// Copying this many bytes of a stored block.
    Stored(u16),
    /// At the Adler-32.
    Trailer,
}

/// The `count` bits of `value` past its first `used`, and the bits then used.
fn extra(value: u64, used: u32, count: u8) -> (u16, u32) {
    let width = u32::from(count);
    let mask = 1_u64.wrapping_shl(width).wrapping_sub(1);
    let bits = u16::try_from(value.wrapping_shr(used) & mask).unwrap_or_default();
    (bits, used.wrapping_add(width))
}

/// The error for any defect in the stream.
fn malformed() -> PdfError {
    PdfError::new(ErrorCode::Malformed, OPERATION)
}
