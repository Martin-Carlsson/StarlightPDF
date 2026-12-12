//! The image written, a row at a time over white.

mod baseline;
mod png;

use crate::output::Sink;
pub(crate) use crate::render::output::baseline::{Baseline, quality};
use crate::render::output::png::Png;
use crate::render::{OPERATION, fixed};
use crate::{ErrorCode, PdfError};

/// Bytes gathered before each write to the sink.
const BLOCK: usize = 0x8000;

/// The weights of red, green and blue in grey, in hundredths (ISO 32000-2:2020, 10.4.2.2).
const GRAY: [u32; 3] = [30, 59, 11];

/// Writes one image.
pub(crate) struct Encoder<'sink> {
    /// The file being written.
    format: Box<dyn Format + 'sink>,
    /// Grey, not RGB.
    gray: bool,
    /// The row as samples.
    samples: Vec<u8>,
}

impl<'sink> Encoder<'sink> {
    /// Ends the image.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] when writing to the sink fails.
    pub(crate) fn finish(mut self) -> Result<(), PdfError> {
        self.format.finish()
    }

    /// Starts the image `settings` in `sink`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] for a JPEG over 65,535 pixels wide or high or a row too long to hold, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] when writing to the sink fails.
    pub(crate) fn new(sink: &'sink Sink, settings: Settings) -> Result<Self, PdfError> {
        let format: Box<dyn Format + 'sink> = if settings.jpeg {
            Box::new(Baseline::new(
                Box::new(move |bytes: &[u8]| sink.write(bytes, OPERATION)),
                (settings.width, settings.height),
                channels(settings.gray),
                (settings.quality, settings.density),
            )?)
        } else {
            Box::new(Png::new(sink, settings)?)
        };
        let samples = buffer(settings.width, channels(settings.gray))?;
        Ok(Self {
            format,
            gray: settings.gray,
            samples,
        })
    }

    /// Writes the next row, premultiplied.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] when writing to the sink fails.
    pub(crate) fn row(&mut self, pixels: &[[u16; 4]]) -> Result<(), PdfError> {
        if self.gray {
            for (out, pixel) in self.samples.iter_mut().zip(pixels) {
                *out = fixed::byte(grey(over_white(*pixel)));
            }
        } else {
            for (out, pixel) in self.samples.as_chunks_mut::<3>().0.iter_mut().zip(pixels) {
                *out = over_white(*pixel).map(fixed::byte);
            }
        }
        self.format.row(&mut self.samples)
    }
}

/// A file format being written.
pub(crate) trait Format {
    /// Ends the file.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] when writing to the sink fails.
    fn finish(&mut self) -> Result<(), PdfError>;

    /// Writes the next row; its samples may be changed.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] when writing to the sink fails.
    fn row(&mut self, samples: &mut [u8]) -> Result<(), PdfError>;
}

/// Where bytes written go.
pub(crate) type Out<'out> = Box<dyn FnMut(&[u8]) -> Result<(), PdfError> + 'out>;

/// What to write.
#[derive(Clone, Copy)]
pub(crate) struct Settings {
    /// Pixels per inch, where known.
    pub density: Option<u32>,
    /// Grey, not RGB.
    pub gray: bool,
    /// Rows.
    pub height: u32,
    /// JPEG, not PNG.
    pub jpeg: bool,
    /// The JPEG quality.
    pub quality: u8,
    /// Columns.
    pub width: u32,
}

/// Zeros, `times` a column.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] if the length overflows, [`ErrorCode::BudgetExceeded`] when memory runs out.
fn buffer(width: u32, times: usize) -> Result<Vec<u8>, PdfError> {
    let length = usize::try_from(width)
        .ok()
        .and_then(|columns| columns.checked_mul(times))
        .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, OPERATION))?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(length)
        .map_err(|_error| PdfError::new(ErrorCode::BudgetExceeded, OPERATION))?;
    bytes.resize(length, 0);
    Ok(bytes)
}

/// Samples a pixel.
const fn channels(gray: bool) -> usize {
    if gray { 1 } else { 3 }
}

/// The grey of an opaque colour, rounded to the nearest.
fn grey(colour: [u16; 3]) -> u16 {
    let weighed = colour.iter().zip(GRAY).fold(50_u32, |sum, (part, weight)| {
        sum.wrapping_add(u32::from(*part).wrapping_mul(weight))
    });
    u16::try_from(weighed.checked_div(100).unwrap_or_default()).unwrap_or(u16::MAX)
}

/// The lowest byte of `value`.
fn low(value: u32) -> u8 {
    u8::try_from(value & 0xFF).unwrap_or_default()
}

/// A premultiplied pixel over opaque white (ISO 32000-2:2020, 11.4.7).
fn over_white([red, green, blue, alpha]: [u16; 4]) -> [u16; 3] {
    let white = u16::MAX.saturating_sub(alpha);
    [red, green, blue].map(|part| part.saturating_add(white))
}
