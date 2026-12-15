//! A mesh's data read and written by bits, highest first, each number at most 32 (ISO 32000-2:2020,
//! 8.7.4.5.5 to 8.7.4.5.8).

use crate::PdfError;
use crate::deflate::Deflate;
use crate::pull::Pull;
use crate::writer::{CHUNK, size};

/// Bits read from the data, highest first.
pub(crate) struct Reading<'data> {
    /// How many colours it has read.
    pub colours: u64,
    /// How many bits are held.
    pub count: u32,
    /// The data.
    pub data: Box<dyn Pull + 'data>,
    /// The bits held.
    pub held: u64,
}

impl Reading<'_> {
    /// The next byte; none at the end.
    ///
    /// # Errors
    ///
    /// As [`Pull::pull`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged data, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
    pub(crate) fn byte(&mut self) -> Result<Option<u8>, PdfError> {
        pulled(&mut *self.data)
    }

    /// The next number of `width` bits, at most 32; none past the end.
    ///
    /// # Errors
    ///
    /// As [`Pull::pull`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged data, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
    pub(crate) fn field(&mut self, width: u32) -> Result<Option<u32>, PdfError> {
        let data = &mut self.data;
        field((&mut self.held, &mut self.count), width, || {
            pulled(&mut **data)
        })
    }
}

/// Bits written, highest first, then deflated.
pub(crate) struct Writing {
    /// How many bits are held.
    pub count: u32,
    /// The coder.
    pub deflate: Deflate,
    /// Deflated.
    pub flate: bool,
    /// The bits held.
    pub held: u64,
    /// The bytes of the item being written.
    pub item: Vec<u8>,
    /// Bytes deflated and not yet given.
    pub packed: Vec<u8>,
    /// The bytes of the items committed.
    pub plain: u64,
}

impl Writing {
    /// Pads the item to a whole byte.
    pub(crate) fn align(&mut self) {
        if self.count > 0 {
            let shift = 8_u32.saturating_sub(self.count);
            self.item
                .push(u8::try_from(self.held.wrapping_shl(shift) & 0xFF).unwrap_or(0));
            (self.held, self.count) = (0, 0);
        }
    }

    /// Deflates the item, or when plain gathers it, giving what is gathered to `out`.
    ///
    /// # Errors
    ///
    /// `out`'s error, unchanged: [`ErrorCode::Io`](crate::ErrorCode::Io) when the writer's output fails, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a redaction's room.
    pub(crate) fn commit(
        &mut self,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        self.plain = self.plain.saturating_add(size(self.item.len()));
        if self.flate {
            self.deflate.write(&self.item, &mut self.packed);
        } else {
            self.packed.extend_from_slice(&self.item);
        }
        self.item.clear();
        if self.packed.len() >= CHUNK {
            out(&self.packed)?;
            self.packed.clear();
        }
        Ok(())
    }

    /// Ends the data.
    ///
    /// # Errors
    ///
    /// `out`'s error, unchanged: [`ErrorCode::Io`](crate::ErrorCode::Io) when the writer's output fails, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a redaction's room.
    pub(crate) fn finish(
        mut self,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        if self.flate {
            self.deflate.finish(&mut self.packed);
        }
        out(&self.packed)
    }

    /// Writes `value` in `width` bits.
    pub(crate) fn put(&mut self, value: u32, width: u32) {
        self.held = self.held.wrapping_shl(width) | u64::from(value);
        self.count = self.count.saturating_add(width);
        while self.count >= 8 {
            self.count = self.count.saturating_sub(8);
            self.item
                .push(u8::try_from(self.held.wrapping_shr(self.count) & 0xFF).unwrap_or(0));
        }
    }
}

/// The next number of `width` bits, at most 32, of the `count` bits `held` and the bytes `next`
/// gives; none past the end.
///
/// # Errors
///
/// `next`'s error, unchanged: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged data, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn field<F>(
    (held, count): (&mut u64, &mut u32),
    width: u32,
    mut next: F,
) -> Result<Option<u32>, PdfError>
where
    F: FnMut() -> Result<Option<u8>, PdfError>,
{
    while *count < width {
        let Some(byte) = next()? else {
            return Ok(None);
        };
        *held = held.wrapping_shl(8) | u64::from(byte);
        *count = count.saturating_add(8);
    }
    *count = count.saturating_sub(width);
    let mask = u64::from(top(width));
    Ok(u32::try_from(held.wrapping_shr(*count) & mask).ok())
}

/// The next byte `data` gives; none at the end.
///
/// # Errors
///
/// As [`Pull::pull`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged data, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) out of memory, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
fn pulled(data: &mut (dyn Pull + '_)) -> Result<Option<u8>, PdfError> {
    let mut one = [0_u8];
    let count = data.pull(&mut one)?;
    Ok(one.first().copied().filter(|_byte| count > 0))
}

/// The most a number of `bits` holds.
pub(crate) const fn top(bits: u32) -> u32 {
    u32::MAX >> 32_u32.saturating_sub(bits)
}
