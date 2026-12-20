//! A source of bytes read on demand.

use core::ops::Deref;

use crate::{ErrorCode, PdfError};

/// The read buffer's size.
const BUFFER: usize = 0x1000;

/// A [`Pull`] read a byte at a time through a buffer.
#[derive(Debug)]
pub(crate) struct Buffered<P> {
    /// Read-ahead bytes.
    buffer: Vec<u8>,
    /// The number of valid bytes in `buffer`.
    end: usize,
    /// The input.
    inner: P,
    /// The next unread byte in `buffer`.
    position: usize,
}

impl<P: Pull> Buffered<P> {
    /// The next byte, or `None` at the end of the data.
    ///
    /// # Errors
    ///
    /// As `inner`'s [`Pull::pull`], unchanged: [`ErrorCode::Malformed`] for damaged data, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    pub(crate) fn byte(&mut self) -> Result<Option<u8>, PdfError> {
        if self.position >= self.end {
            self.end = self.inner.pull(&mut self.buffer)?.min(self.buffer.len());
            self.position = 0;
            if self.end == 0 {
                return Ok(None);
            }
        }
        let byte = self.buffer.get(self.position).copied();
        self.position = self.position.wrapping_add(1);
        Ok(byte)
    }

    /// Reads `inner` through a buffer.
    pub(crate) fn new(inner: P) -> Self {
        Self {
            buffer: vec![0; BUFFER],
            end: 0,
            inner,
            position: 0,
        }
    }
}

/// Bytes held, read in order.
pub(crate) struct Held<B> {
    /// The bytes.
    bytes: B,
    /// The next unread byte.
    position: usize,
}

impl<B> Held<B>
where
    B: Deref<Target: AsRef<[u8]>>,
{
    /// Reads `bytes` from the first.
    pub(crate) const fn new(bytes: B) -> Self {
        Self { bytes, position: 0 }
    }
}

impl<B> Pull for Held<B>
where
    B: Deref<Target: AsRef<[u8]>>,
{
    fn pass(&mut self, count: u64) -> Result<u64, PdfError> {
        let left = (*self.bytes).as_ref().len().saturating_sub(self.position);
        let passed = usize::try_from(count).unwrap_or(usize::MAX).min(left);
        self.position = self.position.saturating_add(passed);
        Ok(u64::try_from(passed).unwrap_or(u64::MAX))
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let mut rest = (*self.bytes)
            .as_ref()
            .get(self.position..)
            .unwrap_or_default();
        let count = rest.pull(buf)?;
        self.position = self.position.saturating_add(count);
        Ok(count)
    }
}

impl<P: Pull + ?Sized> Pull for &mut P {
    fn pass(&mut self, count: u64) -> Result<u64, PdfError> {
        (**self).pass(count)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        (**self).pull(buf)
    }
}

impl<P: Pull> Pull for (&[u8], P) {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        if self.0.is_empty() {
            self.1.pull(buf)
        } else {
            self.0.pull(buf)
        }
    }
}

impl Pull for &[u8] {
    fn pass(&mut self, count: u64) -> Result<u64, PdfError> {
        let passed = usize::try_from(count).unwrap_or(usize::MAX).min(self.len());
        *self = self.get(passed..).unwrap_or_default();
        Ok(u64::try_from(passed).unwrap_or(u64::MAX))
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let count = self.len().min(buf.len());
        let (head, rest) = self.split_at_checked(count).unwrap_or_default();
        for (slot, byte) in buf.iter_mut().zip(head) {
            *slot = *byte;
        }
        *self = rest;
        Ok(count)
    }
}

/// A source of bytes read on demand.
pub(crate) trait Pull {
    /// Passes over up to `count` bytes where that reads nothing and so costs nothing; returns how many, 0 where it
    /// cannot.
    ///
    /// # Errors
    ///
    /// Whatever the source fails with, unchanged.
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    /// Fills up to `buf.len()` bytes and returns how many; returns 0 only at the end of the data.
    ///
    /// # Errors
    ///
    /// Whatever the source fails with, unchanged.
    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError>;
}

/// Pulls until `out` is full or the data ends; returns the count.
///
/// # Errors
///
/// As `data`'s [`Pull::pull`], unchanged: [`ErrorCode::Malformed`] for damaged data, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn fill(data: &mut dyn Pull, out: &mut [u8]) -> Result<usize, PdfError> {
    let mut filled = 0_usize;
    while let Some(rest) = out.get_mut(filled..).filter(|rest| !rest.is_empty()) {
        match data.pull(rest)? {
            0 => break,
            count => filled = filled.saturating_add(count),
        }
    }
    Ok(filled)
}

/// `count` copies of `value`, failing as [`room`] does.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] where memory is short.
pub(crate) fn filled<T>(count: usize, value: T, operation: &'static str) -> Result<Vec<T>, PdfError>
where
    T: Clone,
{
    let mut list = room(count, operation)?;
    list.resize(count, value);
    Ok(list)
}

/// The big-endian number in `bytes`.
pub(crate) fn number(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0, |value: u32, byte| {
        value.wrapping_shl(8) | u32::from(*byte)
    })
}

/// An empty list with room for `count`, sized by the file; `BudgetExceeded`, failing as `operation`, where memory
/// is short.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] where memory is short.
pub(crate) fn room<T>(count: usize, operation: &'static str) -> Result<Vec<T>, PdfError> {
    let mut list = Vec::new();
    list.try_reserve_exact(count)
        .map_err(|_error| PdfError::new(ErrorCode::BudgetExceeded, operation))?;
    Ok(list)
}
