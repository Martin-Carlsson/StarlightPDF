//! `LZWDecode` data read and written (ISO 32000-2:2020, 7.4.4.2 and 7.4.4.3).

use core::cmp::Ordering;

use crate::pull::{Buffered, Pull};
use crate::{ErrorCode, PdfError};

/// The clear-table code.
const CLEAR: u16 = 256;

/// The EOD code.
const EOD: u16 = 257;

/// The first code the table assigns.
const FIRST: u16 = 258;

/// The code the encoder's table clears at: one short of what 12 bits hold, as other encoders keep.
#[cfg(feature = "rendering")]
const FULL: u16 = 4094;

/// The error operation name.
const OPERATION: &str = "LZWDecode";

/// The slots of the encoder's table: a power of 2 over twice its codes.
#[cfg(feature = "rendering")]
const SLOTS: usize = 0x2000;

/// Spreads the encoder's strings over its slots (Knuth's multiplicative hash).
#[cfg(feature = "rendering")]
const SPREAD: u32 = 0x9E37_79B1;

/// The table's size: every 12-bit code.
const TABLE: usize = 0x1000;

/// Bytes being coded as `LZWDecode` data, codes widened one code early as `EarlyChange` 1 reads
/// them (7.4.4.2).
#[cfg(feature = "rendering")]
pub(crate) struct Encoder {
    /// Bits not yet written, the last `count` of them.
    bits: u32,
    /// Each slot's code.
    codes: Vec<u16>,
    /// How many bits `bits` holds.
    count: u32,
    /// The code of the string read and not yet written; none before the first byte.
    current: Option<u16>,
    /// Each slot's string: its prefix's code over its last byte, plus 1; 0 for none.
    keys: Vec<u32>,
    /// The next code the table assigns.
    next: u16,
}

#[cfg(feature = "rendering")]
impl Encoder {
    /// Ends the data: the string read, the EOD code, and the last byte filled with zeros.
    pub(crate) fn finish(&mut self, out: &mut Vec<u8>) {
        if let Some(code) = self.current.take() {
            self.put(code, out);
        }
        // Reading that code, the decoder adds a string, and widens codes for it.
        self.next = self.next.saturating_add(1);
        self.put(EOD, out);
        if self.count > 0 {
            let left = self.bits.wrapping_shl(8_u32.wrapping_sub(self.count));
            out.push(u8::try_from(left & 0xFF).unwrap_or_default());
            self.count = 0;
        }
    }

    /// An encoder whose data begins in `out` with the clear-table code.
    pub(crate) fn new(out: &mut Vec<u8>) -> Self {
        let mut made = Self {
            bits: 0,
            codes: vec![0; SLOTS],
            count: 0,
            current: None,
            keys: vec![0; SLOTS],
            next: FIRST,
        };
        made.put(CLEAR, out);
        made
    }

    /// Writes `code` as wide as the decoder then reads it.
    fn put(&mut self, code: u16, out: &mut Vec<u8>) {
        let width = (u16::BITS.wrapping_sub(self.next.leading_zeros())).clamp(9, 12);
        self.bits = self.bits.wrapping_shl(width) | u32::from(code);
        self.count = self.count.wrapping_add(width);
        while self.count >= 8 {
            self.count = self.count.wrapping_sub(8);
            out.push(u8::try_from(self.bits.wrapping_shr(self.count) & 0xFF).unwrap_or_default());
        }
        self.bits &= !u32::MAX.wrapping_shl(self.count);
    }

    /// The slot of the string `key`, and its code where the table holds it.
    fn slot(&self, key: u32) -> (usize, Option<u16>) {
        let mask = SLOTS.wrapping_sub(1);
        let spread = key.wrapping_mul(SPREAD).wrapping_shr(19);
        let mut at = usize::try_from(spread).unwrap_or_default() & mask;
        for _ in 0..SLOTS {
            match self.keys.get(at) {
                Some(&held) if held == key => return (at, self.codes.get(at).copied()),
                Some(&0) | None => break,
                Some(_) => at = at.wrapping_add(1) & mask,
            }
        }
        (at, None)
    }

    /// Takes `data`, writing a code each time the string read leaves the table.
    pub(crate) fn write(&mut self, data: &[u8], out: &mut Vec<u8>) {
        for &byte in data {
            let Some(prefix) = self.current else {
                self.current = Some(u16::from(byte));
                continue;
            };
            let key = (u32::from(prefix).wrapping_shl(8) | u32::from(byte)).wrapping_add(1);
            let (at, found) = self.slot(key);
            if found.is_some() {
                self.current = found;
                continue;
            }
            self.put(prefix, out);
            if let (Some(held), Some(code)) = (self.keys.get_mut(at), self.codes.get_mut(at)) {
                *held = key;
                *code = self.next;
            }
            self.next = self.next.saturating_add(1);
            if self.next >= FULL {
                self.put(CLEAR, out);
                self.next = FIRST;
                self.keys.fill(0);
            }
            self.current = Some(u16::from(byte));
        }
    }
}

/// The codes `LZWDecode` data must have.
#[derive(Clone, Copy, Debug)]
enum Framing {
    /// The EOD code at the end.
    End,
    /// None.
    Free,
    /// The clear-table code first.
    Start,
}

/// Decodes `LZWDecode` data; the end of the data counts as the EOD code unless framed.
#[derive(Debug)]
pub(crate) struct Lzw<P> {
    /// Unread input bits, the last `count` of them.
    bits: u32,
    /// How many bits `bits` holds.
    count: u32,
    /// The EOD code was read.
    done: bool,
    /// 1 to widen codes one code early, else 0.
    early: u16,
    /// Each code's first byte.
    first: Vec<u8>,
    /// What [`Lzw::framed`] asks for.
    framing: Framing,
    /// The input.
    input: Buffered<P>,
    /// Each code's last byte.
    last: Vec<u8>,
    /// The next code the table assigns.
    next: u16,
    /// Each code's string without its last byte, as a code.
    prefix: Vec<u16>,
    /// The string of the previous code, unless the table was just cleared.
    previous: Option<u16>,
    /// The current code's string, reversed; served from the end.
    string: Vec<u8>,
}

impl<P: Pull> Lzw<P> {
    /// Adds the string of `previous` and the first byte of `code`'s to the table, unless full.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for `code` past the next code the table assigns.
    fn add(&mut self, previous: u16, code: u16) -> Result<(), PdfError> {
        let start = *self
            .first
            .get(usize::from(previous))
            .ok_or_else(malformed)?;
        let first = match code.cmp(&self.next) {
            Ordering::Less => *self.first.get(usize::from(code)).ok_or_else(malformed)?,
            Ordering::Equal => start,
            Ordering::Greater => return Err(malformed()),
        };
        let added = usize::from(self.next);
        if added < TABLE {
            *self.first.get_mut(added).ok_or_else(malformed)? = start;
            *self.last.get_mut(added).ok_or_else(malformed)? = first;
            *self.prefix.get_mut(added).ok_or_else(malformed)? = previous;
            self.next = self.next.wrapping_add(1);
        }
        Ok(())
    }

    /// The next code, `None` at the end of the data.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged input; from the input, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn code(&mut self) -> Result<Option<u16>, PdfError> {
        let sum = self.next.wrapping_add(self.early);
        let width = (u16::BITS.wrapping_sub(sum.leading_zeros())).clamp(9, 12);
        while self.count < width {
            let Some(byte) = self.input.byte()? else {
                return Ok(None);
            };
            self.bits = self.bits.wrapping_shl(8) | u32::from(byte);
            self.count = self.count.wrapping_add(8);
        }
        self.count = self.count.wrapping_sub(width);
        let code = self.bits.wrapping_shr(self.count);
        self.bits &= !u32::MAX.wrapping_shl(self.count);
        u16::try_from(code).map(Some).ok().ok_or_else(malformed)
    }

    /// Reads codes until one gives a string; `false` at the end.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a code past the table or damaged input; from the input, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn fetch(&mut self) -> Result<bool, PdfError> {
        loop {
            let read = self.code()?;
            match self.framing {
                Framing::Free => {}
                Framing::Start if read == Some(CLEAR) => self.framing = Framing::End,
                Framing::End if read.is_some() => {}
                Framing::End | Framing::Start => return Err(malformed()),
            }
            let Some(code) = read.filter(|&code| code != EOD) else {
                self.done = true;
                return Ok(false);
            };
            if code == CLEAR {
                self.next = FIRST;
                self.previous = None;
                continue;
            }
            match self.previous {
                Some(previous) => self.add(previous, code)?,
                None if code >= CLEAR => return Err(malformed()),
                None => {}
            }
            self.previous = Some(code);
            let mut walk = code;
            while walk >= FIRST {
                let at = usize::from(walk);
                self.string.push(*self.last.get(at).ok_or_else(malformed)?);
                walk = *self.prefix.get(at).ok_or_else(malformed)?;
            }
            self.string
                .push(u8::try_from(walk).ok().ok_or_else(malformed)?);
            return Ok(true);
        }
    }

    /// The decoder, failing unless the data starts with the clear-table code and ends with the EOD
    /// code, as a TIFF's does (TIFF 6.0, 13).
    pub(crate) const fn framed(mut self) -> Self {
        self.framing = Framing::Start;
        self
    }

    /// A decoder of the data read from `inner`; `early_change` widens codes one code early.
    pub(crate) fn new(inner: P, early_change: bool) -> Self {
        let mut first = vec![0; TABLE];
        for (byte, value) in first.iter_mut().zip(0..=u8::MAX) {
            *byte = value;
        }
        let last = first.clone();
        Self {
            bits: 0,
            count: 0,
            done: false,
            early: u16::from(early_change),
            first,
            framing: Framing::Free,
            input: Buffered::new(inner),
            last,
            next: FIRST,
            prefix: vec![0; TABLE],
            previous: None,
            string: Vec::with_capacity(TABLE),
        }
    }
}

impl<P: Pull> Pull for Lzw<P> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let mut filled = 0_usize;
        for slot in &mut *buf {
            if self.string.is_empty() && (self.done || !self.fetch()?) {
                break;
            }
            *slot = self.string.pop().ok_or_else(malformed)?;
            filled = filled.wrapping_add(1);
        }
        Ok(filled)
    }
}

/// The error for any defect in the data.
fn malformed() -> PdfError {
    PdfError::new(ErrorCode::Malformed, OPERATION)
}
