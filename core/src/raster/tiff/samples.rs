//! A TIFF frame decoded to unfiltered samples (TIFF 6.0, 5, 8, 9, 13, 14; RFC 1950), as ISO
//! 32000-2:2020, 8.9.3 has them.

use alloc::sync::Arc;

use super::super::{READ, Ranges, STEP, malformed};
use super::directory::Array;
use super::strips::{Places, Walk};
use crate::PdfError;
use crate::inflate::Inflate;
use crate::lzw::Lzw;
use crate::pull::{Buffered, Pull, fill, number, room};

/// The colours of a 16-bit palette.
const COLOURS: usize = 0x1_0000;

/// How strips decoded here are compressed.
#[derive(Clone, Copy, Debug)]
pub(in crate::raster) enum Coding {
    /// A zlib stream.
    Deflate,
    /// LZW (13).
    Lzw,
    /// `PackBits` (9).
    PackBits,
    /// Not at all.
    Raw,
}

/// Decodes `PackBits` data (9), each row packed by itself.
struct PackBits {
    /// The input.
    input: Buffered<Ranges>,
    /// Bytes left in the current run.
    left: u8,
    /// The repeated byte, or `None` in a run of literal bytes.
    repeat: Option<u8>,
    /// Bytes of a row.
    row: u64,
    /// Bytes of the row no run has yet.
    row_left: u64,
}

impl PackBits {
    /// Starts the next run; false at the end of the data.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a repeat run without its byte or a run past the row, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails.
    fn start(&mut self) -> Result<bool, PdfError> {
        let length = loop {
            match self.input.byte()? {
                None => return Ok(false),
                // Nothing, unlike in `RunLengthDecode`.
                Some(128) => {}
                Some(length) => break length,
            }
        };
        (self.left, self.repeat) = if length < 128 {
            (length.wrapping_add(1), None)
        } else {
            let byte = self.input.byte()?.ok_or_else(malformed)?;
            (1_u8.wrapping_sub(length), Some(byte))
        };
        if self.row_left == 0 {
            self.row_left = self.row;
        }
        self.row_left = self
            .row_left
            .checked_sub(u64::from(self.left))
            .ok_or_else(malformed)?;
        Ok(true)
    }
}

impl Pull for PackBits {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let mut filled = 0_usize;
        for slot in &mut *buf {
            if self.left == 0 && !self.start()? {
                break;
            }
            *slot = match self.repeat {
                Some(byte) => byte,
                None => self.input.byte()?.ok_or_else(malformed)?,
            };
            self.left = self.left.wrapping_sub(1);
            filled = filled.wrapping_add(1);
        }
        Ok(filled)
    }
}

/// The samples of a frame, read in order; the end fails unless each strip holds exactly its rows.
pub(in crate::raster) struct Reader {
    /// The colours of a 16-bit palette, all reds, then greens, then blues; empty before the first
    /// pull.
    colours: Vec<u16>,
    /// The current strip's data, decoded.
    data: Option<Box<dyn Pull>>,
    /// Bytes left of the current strip, decoded.
    left: u64,
    /// The samples being served.
    made: Vec<u8>,
    /// The frame.
    samples: Arc<Samples>,
    /// How much of `made` is served.
    served: usize,
    /// What undoes differencing.
    undo: Undo,
    /// The strips after the current one.
    walk: Walk,
}

impl Reader {
    /// Makes the next samples into `made`; `false` at the end.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged data or a strip not of its rows, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails.
    fn fetch(&mut self) -> Result<bool, PdfError> {
        if self.left == 0 && !self.open()? {
            return Ok(false);
        }
        let data = self.data.as_mut().ok_or_else(malformed)?;
        let size = usize::try_from(self.left).unwrap_or(STEP).min(STEP);
        self.served = 0;
        self.made.clear();
        self.made.resize(size, 0);
        if fill(data, &mut self.made)? != size {
            return Err(malformed());
        }
        self.left = self
            .left
            .saturating_sub(u64::try_from(size).unwrap_or(u64::MAX));
        if self.samples.reversed {
            for byte in &mut self.made {
                *byte = byte.reverse_bits();
            }
        }
        if self.samples.swapped {
            for pair in self.made.as_chunks_mut::<2>().0 {
                pair.reverse();
            }
        }
        if self.samples.differenced {
            self.undo.apply(&mut self.made)?;
        }
        if let Some(ref map) = self.samples.colours {
            if self.colours.is_empty() {
                self.colours = colours(map)?;
            }
            self.made = coloured(&self.made, &self.colours).ok_or_else(malformed)?;
        }
        Ok(true)
    }

    /// The samples of the frame `samples`.
    pub(in crate::raster) fn new(samples: &Arc<Samples>) -> Self {
        Self {
            colours: Vec::new(),
            data: None,
            left: 0,
            made: Vec::new(),
            samples: Arc::clone(samples),
            served: 0,
            undo: Undo::new(samples),
            walk: samples.places.walk(),
        }
    }

    /// Ends the current strip and opens the next; `false` after the last.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) where more data is left, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails.
    fn open(&mut self) -> Result<bool, PdfError> {
        if let Some(mut ended) = self.data.take()
            && ended.pull(&mut [0])? != 0
        {
            return Err(malformed());
        }
        let Some((rows, (offset, length))) = self.walk.next()? else {
            return Ok(false);
        };
        let samples = &self.samples;
        let stored = Ranges::new(
            samples.places.source(),
            &[(u64::from(offset), u64::from(length))],
            READ,
        );
        self.left = samples.row.saturating_mul(u64::from(rows));
        self.data = Some(match samples.coding {
            Coding::Deflate => Box::new(Inflate::new(stored)),
            Coding::Lzw => Box::new(Lzw::new(stored, true).framed()),
            Coding::PackBits => Box::new(PackBits {
                input: Buffered::new(stored),
                left: 0,
                repeat: None,
                row: samples.row,
                row_left: 0,
            }),
            Coding::Raw => Box::new(stored),
        });
        Ok(true)
    }
}

impl Pull for Reader {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        if self.served >= self.made.len() && !self.fetch()? {
            return Ok(0);
        }
        let mut rest = self.made.get(self.served..).unwrap_or_default();
        let count = rest.pull(buf)?;
        self.served = self.served.saturating_add(count);
        Ok(count)
    }
}

/// How the samples of a frame are stored.
#[derive(Debug)]
pub(in crate::raster) struct Samples {
    /// Bits of a sample.
    pub bits: u32,
    /// Samples of a pixel.
    pub channels: u32,
    /// How each strip is compressed.
    pub coding: Coding,
    /// The colour map of a 16-bit palette, whose colours are the samples given (5).
    pub colours: Option<Array>,
    /// Each sample is the difference to the one a pixel before (14).
    pub differenced: bool,
    /// The strips.
    pub places: Places,
    /// Each byte's first bit is its low one (8, `FillOrder` 2).
    pub reversed: bool,
    /// Bytes of a row.
    pub row: u64,
    /// Samples are 2 bytes, the low one first.
    pub swapped: bool,
}

/// Undoes horizontal differencing (14), a pixel's samples in its first `channels`.
struct Undo {
    /// Bits of a sample.
    bits: u32,
    /// The sample of a pixel next met.
    channel: usize,
    /// Samples of a pixel.
    channels: usize,
    /// The samples of the pixel before, 0 at a row's start.
    pixel: [u32; 4],
    /// Bytes of a row.
    row: u64,
    /// Bytes left of the current row.
    row_left: u64,
}

impl Undo {
    /// Undoes it on `bytes`, whole samples, which follow those before.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for more than 4 channels.
    fn apply(&mut self, bytes: &mut [u8]) -> Result<(), PdfError> {
        let mask = u32::MAX.wrapping_shr(u32::BITS.saturating_sub(self.bits));
        let size = if self.bits == 16 { 2 } else { 1 };
        for group in bytes.chunks_mut(size) {
            if self.row_left == 0 {
                self.row_left = self.row;
                self.channel = 0;
                self.pixel = [0; 4];
            }
            self.row_left = self
                .row_left
                .saturating_sub(u64::try_from(group.len()).unwrap_or(u64::MAX));
            let stored = number(group);
            let mut undone = 0_u32;
            let mut shift = if size == 2 { 16_u32 } else { 8 };
            while shift > 0 {
                shift = shift.saturating_sub(self.bits);
                let sample = self.pixel.get_mut(self.channel).ok_or_else(malformed)?;
                *sample = sample.wrapping_add(stored.wrapping_shr(shift)) & mask;
                undone |= sample.wrapping_shl(shift);
                self.channel = self.channel.wrapping_add(1);
                if self.channel == self.channels {
                    self.channel = 0;
                }
            }
            for byte in group.iter_mut().rev() {
                *byte = u8::try_from(undone & 0xFF).unwrap_or_default();
                undone = undone.wrapping_shr(8);
            }
        }
        Ok(())
    }

    /// At the start of `samples`.
    fn new(samples: &Samples) -> Self {
        Self {
            bits: samples.bits,
            channel: 0,
            channels: usize::try_from(samples.channels).unwrap_or(usize::MAX),
            pixel: [0; 4],
            row: samples.row,
            row_left: 0,
        }
    }
}

/// The 16-bit colours, by `map`, of the big-endian 16-bit `indices`, each as red, green and blue.
fn coloured(indices: &[u8], map: &[u16]) -> Option<Vec<u8>> {
    let (reds, rest) = map.split_at_checked(COLOURS)?;
    let (greens, blues) = rest.split_at_checked(COLOURS)?;
    let mut made = Vec::with_capacity(indices.len().saturating_mul(3));
    for pair in indices.as_chunks::<2>().0 {
        let index = usize::try_from(number(pair)).ok()?;
        for plane in [reds, greens, blues] {
            let value = *plane.get(index)?;
            made.push(u8::try_from(value >> 8_u32).ok()?);
            made.push(u8::try_from(value & 0xFF).ok()?);
        }
    }
    Some(made)
}

/// The values of the colour map `map`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for one past 16 bits, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Io`](crate::ErrorCode::Io) if the source fails.
pub(super) fn colours(map: &Array) -> Result<Vec<u16>, PdfError> {
    let mut values = map.numbers();
    let mut read = room(usize::try_from(map.count()).unwrap_or(usize::MAX), READ)?;
    for _ in 0..map.count() {
        read.push(u16::try_from(values.next()?).map_err(|_error| malformed())?);
    }
    Ok(read)
}
