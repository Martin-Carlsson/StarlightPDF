//! Image files to draw: JPEG (ITU-T T.81), PNG (ISO/IEC 15948:2004) and TIFF (TIFF 6.0).

mod exif;
mod jpeg;
pub(crate) mod png;
mod tiff;

use alloc::sync::Arc;
use alloc::vec::IntoIter;

use tiff::samples::{Reader, Samples};
use tiff::strips::Strips;

use crate::annotations::real;
use crate::images::{ImageFormat, ImageFrame};
use crate::inflate::Inflate;
use crate::input::Source;
use crate::page::display::SCALE;
use crate::pull::{Held, Pull, fill};
use crate::{ErrorCode, PdfError};

/// The operation reading errors name.
const READ: &str = "Page::draw_image";

/// Bytes read at a time.
const STEP: usize = 0x1000;

/// The operation writing errors name.
const WRITE: &str = "Document::save";

/// A source read forward through a buffer.
struct Cursor<'source> {
    /// Bytes read ahead.
    buffer: Vec<u8>,
    /// The count of valid bytes in `buffer`.
    end: usize,
    /// The source offset it ends at.
    limit: u64,
    /// The source offset just past `buffer`'s valid bytes.
    next: u64,
    /// The next unread byte in `buffer`.
    position: usize,
    /// The source.
    source: &'source Source,
}

impl<'source> Cursor<'source> {
    /// The next byte, or `None` at the end.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] if the source fails.
    fn byte(&mut self) -> Result<Option<u8>, PdfError> {
        let mut byte = [0];
        Ok((self.fill(&mut byte)? == 1).then_some(byte[0]))
    }

    /// Fills `out`, stopping early at the end; returns the count read.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Io`] if the source fails.
    fn fill(&mut self, out: &mut [u8]) -> Result<usize, PdfError> {
        let mut filled = 0_usize;
        while let Some(rest) = out.get_mut(filled..).filter(|rest| !rest.is_empty()) {
            if self.position >= self.end {
                let room = usize::try_from(self.limit.saturating_sub(self.next))
                    .unwrap_or(usize::MAX)
                    .min(self.buffer.len());
                let ahead = self.buffer.get_mut(..room).unwrap_or_default();
                self.end = self.source.read(self.next, ahead, READ)?;
                self.next = self
                    .next
                    .saturating_add(u64::try_from(self.end).unwrap_or(0));
                self.position = 0;
                if self.end == 0 {
                    break;
                }
            }
            let held = self.buffer.get(self.position..self.end).unwrap_or_default();
            let count = held.len().min(rest.len());
            for (slot, byte) in rest.iter_mut().zip(held) {
                *slot = *byte;
            }
            self.position = self.position.saturating_add(count);
            filled = filled.saturating_add(count);
        }
        Ok(filled)
    }

    /// A cursor at `offset`.
    fn new(source: &'source Source, offset: u64) -> Self {
        Self {
            buffer: vec![0; STEP],
            end: 0,
            limit: u64::MAX,
            next: offset,
            position: 0,
            source,
        }
    }

    /// The offset of the next byte.
    fn offset(&self) -> u64 {
        self.next
            .saturating_sub(u64::try_from(self.end.saturating_sub(self.position)).unwrap_or(0))
    }

    /// Skips `count` bytes.
    fn skip(&mut self, count: u64) {
        let held = self.end.saturating_sub(self.position);
        match usize::try_from(count) {
            Ok(within) if within <= held => self.position = self.position.saturating_add(within),
            Ok(_) | Err(_) => {
                self.next = self.offset().saturating_add(count);
                self.end = 0;
            }
        }
    }

    /// A cursor over the `length` bytes at `offset`.
    fn within(source: &'source Source, (offset, length): (u64, u64)) -> Self {
        Self {
            limit: offset.saturating_add(length),
            ..Self::new(source, offset)
        }
    }
}

/// How a fax image is coded (ISO 32000-2:2020, 7.4.6).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Fax {
    /// Group 3, each line alone: `K` 0.
    Group3,
    /// Group 3, lines also coded against the one before: `K` positive.
    Group3Mixed,
    /// Group 4: `K` negative.
    Group4,
}

/// The filter of an image's stored data.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Filter {
    /// `CCITTFaxDecode`, `Columns` of [`Image::width`] and `Rows` of [`Image::rows`] (ISO
    /// 32000-2:2020, 7.4.6).
    Ccitt {
        /// `BlackIs1`.
        black_is_one: bool,
        /// How it is coded.
        fax: Fax,
    },
    /// `DCTDecode` (7.4.8).
    Dct {
        /// `ColorTransform`, where given.
        transform: Option<bool>,
    },
    /// `FlateDecode` with `DecodeParms` `Predictor` 15, these `Colors`, `BitsPerComponent` of
    /// [`Image::bits`] and `Columns` of [`Image::width`] (7.4.4.4).
    Png {
        /// `Colors`.
        colors: u8,
    },
}

/// The frames of an image file, read one at a time.
#[derive(Debug)]
pub(crate) struct Frames {
    /// Those left.
    left: u32,
    /// Where they are.
    place: Place,
    /// The file.
    source: Source,
}

impl Frames {
    /// The frames left.
    pub(crate) const fn left(&self) -> u32 {
        self.left
    }

    /// The frames of `source`, a TIFF's counted.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`] for other than a JPEG, PNG or TIFF and for a `BigTIFF`, [`ErrorCode::Malformed`] for a damaged chain of directories, [`ErrorCode::NotSeekable`] for a forward-only source, [`ErrorCode::Io`] if the source fails.
    pub(crate) fn new(source: &Source) -> Result<Self, PdfError> {
        let (left, place) = match detected(source)? {
            Some(ImageFormat::Jpeg) => (1, Place::Jpeg),
            Some(ImageFormat::Png) => (1, Place::Png),
            Some(ImageFormat::Tiff) => {
                let (count, frames) = tiff::Frames::new(source)?;
                (count, Place::Tiff(frames))
            }
            Some(_) | None => return Err(PdfError::new(ErrorCode::Unsupported, READ)),
        };
        Ok(Self {
            left,
            place,
            source: source.clone(),
        })
    }

    /// The next frame, no sample decoded; `None` after the last.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged file, [`ErrorCode::Unsupported`] for a frame whose size is not read, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails.
    pub(crate) fn next(&mut self) -> Result<Option<ImageFrame>, PdfError> {
        let Some(left) = self.left.checked_sub(1) else {
            return Ok(None);
        };
        self.left = left;
        let Measure {
            height,
            orientation,
            resolution,
            width,
        } = match self.place {
            Place::Jpeg => jpeg::measure(&self.source)?,
            Place::Png => png::measure(&self.source)?,
            Place::Tiff(ref mut frames) => frames.next()?,
        };
        let (across, down) = resolution.map_or((None, None), |[x, y]| (Some(x), Some(y)));
        Ok(Some(if orientation >= 5 {
            ImageFrame {
                height: width,
                horizontal_resolution: down,
                vertical_resolution: across,
                width: height,
            }
        } else {
            ImageFrame {
                height,
                horizontal_resolution: across,
                vertical_resolution: down,
                width,
            }
        }))
    }
}

/// An image file read for drawing; its data stays in the source until written.
#[derive(Debug)]
pub(crate) struct Image {
    /// Bits per component.
    bits: u8,
    /// Components of the base colour space.
    components: u8,
    /// A profile not of the colour space was left out.
    dropped_profile: bool,
    /// Rows.
    height: u32,
    /// Stored values are inverted.
    inverted: bool,
    /// How its data is stored.
    layout: Layout,
    /// Bytes of stored data, were strips decoded.
    length: u64,
    /// Exif orientation, 1 to 8.
    orientation: u8,
    /// The `Indexed` lookup table of RGB entries.
    palette: Option<Vec<u8>>,
    /// The ICC profile.
    profile: Option<Profile>,
    /// The file.
    source: Source,
    /// Columns.
    width: u32,
}

impl Image {
    /// Bits per component, also of the colour key and lookup indices (ISO 32000-2:2020, 8.9.5.1).
    pub(crate) const fn bits(&self) -> u8 {
        self.bits
    }

    /// Components of the base colour space: 1 gray, 3 RGB, 4 CMYK; `N` of [`Image::profile`].
    pub(crate) const fn components(&self) -> u8 {
        self.components
    }

    /// The stored data of strip `strip` read in order.
    pub(crate) fn data(&self, strip: usize) -> Box<dyn Pull> {
        match self.layout {
            Layout::Jpeg => Box::new(Ranges::new(&self.source, &[(0, self.length)], WRITE)),
            Layout::Png(ref png) if png.decoded() => Box::new(png.samples(&self.source)),
            Layout::Png(ref png) => Box::new(png.idat(&self.source)),
            Layout::Samples(ref samples) => Box::new(Reader::new(samples)),
            Layout::Strips(ref strips) => strips.data(&self.source, strip),
        }
    }

    /// The image needs `Decode` `[1 0]` per component (8.9.5.2).
    pub(crate) const fn decode_inverted(&self) -> bool {
        self.inverted
    }

    /// An ICC profile not of the image's colour space was left out.
    pub(crate) const fn dropped_profile(&self) -> bool {
        self.dropped_profile
    }

    /// The filter of the stored data; `None`: unfiltered samples (8.9.3).
    pub(crate) const fn filter(&self) -> Option<Filter> {
        match self.layout {
            Layout::Jpeg => Some(Filter::Dct { transform: None }),
            Layout::Png(ref png) if png.decoded() => None,
            Layout::Png(ref png) => Some(Filter::Png {
                colors: png.channels(),
            }),
            Layout::Samples(_) => None,
            Layout::Strips(ref strips) => Some(strips.filter()),
        }
    }

    /// Rows.
    pub(crate) const fn height(&self) -> u32 {
        self.height
    }

    /// Bytes a reader of [`Image::data`] or [`Image::mask_data`] holds whole.
    #[cfg(feature = "rendering")]
    pub(crate) fn held(&self) -> u64 {
        self.png().map_or(0, png::Png::held)
    }

    /// Bytes [`Image::data`] gives of strip `strip`.
    pub(crate) fn length(&self, strip: usize) -> u64 {
        match self.layout {
            Layout::Strips(ref strips) => strips.length(strip),
            Layout::Jpeg | Layout::Png(_) | Layout::Samples(_) => self.length,
        }
    }

    /// The soft mask's bits per component and the bytes [`Image::mask_data`] gives: unfiltered
    /// `DeviceGray` samples of the image's size (11.6.5.3).
    pub(crate) fn mask(&self) -> Option<(u8, u64)> {
        self.png().and_then(png::Png::mask)
    }

    /// The soft mask's samples read in order, of an image with one ([`Image::mask`]).
    pub(crate) fn mask_data(&self) -> Box<dyn Pull> {
        match self.png() {
            Some(png) => Box::new(png.mask_samples(&self.source)),
            None => Box::new(Held::new(Vec::new())),
        }
    }

    /// Exif orientation (CIPA DC-008-2019, 4.6.4 A, tag 274): 1 to 8, 1 when absent.
    pub(crate) const fn orientation(&self) -> u8 {
        self.orientation
    }

    /// The `Indexed` lookup table over the base space, 3 bytes per entry; `hival` is entries less 1
    /// (8.6.6.3).
    pub(crate) fn palette(&self) -> Option<&[u8]> {
        self.palette.as_deref()
    }

    /// A PNG's layout.
    const fn png(&self) -> Option<&png::Png> {
        match self.layout {
            Layout::Png(ref png) => Some(png),
            Layout::Jpeg | Layout::Samples(_) | Layout::Strips(_) => None,
        }
    }

    /// The base space's ICC profile, for `ICCBased` (8.6.5.5).
    pub(crate) const fn profile(&self) -> Option<&Profile> {
        self.profile.as_ref()
    }

    /// The ICC profile's stored bytes read in order; empty without one.
    pub(crate) fn profile_data(&self) -> Box<dyn Pull> {
        match self.profile.as_ref() {
            Some(profile) => Box::new(Ranges::new(&self.source, &profile.parts, WRITE)),
            None => Box::new(Held::new(Vec::new())),
        }
    }

    /// Rows of strip `strip`.
    pub(crate) fn rows(&self, strip: usize) -> u32 {
        match self.layout {
            Layout::Strips(ref strips) => strips.rows(strip),
            Layout::Jpeg | Layout::Png(_) | Layout::Samples(_) => self.height,
        }
    }

    /// The strips from the top, each an image of its own; 1: the whole image.
    pub(crate) const fn strips(&self) -> usize {
        match self.layout {
            Layout::Strips(ref strips) => strips.count(),
            Layout::Jpeg | Layout::Png(_) | Layout::Samples(_) => 1,
        }
    }

    /// Columns.
    pub(crate) const fn width(&self) -> u32 {
        self.width
    }
}

/// How an image's data is stored.
#[derive(Debug)]
enum Layout {
    /// The whole file, a JPEG.
    Jpeg,
    /// In a PNG.
    Png(png::Png),
    /// In a TIFF, written decoded.
    Samples(Arc<Samples>),
    /// In a TIFF, each strip written as it is.
    Strips(Strips),
}

/// The size of a frame as stored, and how it is shown.
struct Measure {
    /// Rows.
    height: u32,
    /// Its orientation, 1 to 8.
    orientation: u8,
    /// Columns and rows an inch, where given.
    resolution: Option<[f64; 2]>,
    /// Columns.
    width: u32,
}

/// Where the frames of an image file are.
#[derive(Debug)]
enum Place {
    /// The one image of a JPEG.
    Jpeg,
    /// The one image of a PNG.
    Png,
    /// The directories of a TIFF.
    Tiff(tiff::Frames),
}

/// An embedded ICC profile (ICC.1:2010), stored in ranges of the file.
#[derive(Debug)]
pub(crate) struct Profile {
    /// Stored as zlib data.
    compressed: bool,
    /// Bytes stored.
    length: u64,
    /// Offsets and lengths of its stored bytes, in order.
    parts: Vec<(u64, u64)>,
}

impl Profile {
    /// Whether the profile is for `components` components; fails unless one that is decodes within
    /// `limit` bytes.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a short or damaged profile, [`ErrorCode::LimitExceeded`] past `limit`, [`ErrorCode::Io`] if the source fails.
    fn check(&self, source: &Source, components: u8, limit: u64) -> Result<bool, PdfError> {
        let raw = Ranges::new(source, &self.parts, READ);
        let mut data: Box<dyn Pull + '_> = if self.compressed {
            Box::new(Inflate::new(raw))
        } else {
            Box::new(raw)
        };
        // The header's data colour space (ICC.1:2010, 7.2.6).
        let mut header = [0; 128];
        let expected: &[u8] = match components {
            1 => b"GRAY",
            3 => b"RGB ",
            _ => b"CMYK",
        };
        if fill(&mut data, &mut header)? != header.len() {
            return Err(malformed());
        }
        if header.get(16..20) != Some(expected) {
            return Ok(false);
        }
        let mut total = 128_u64;
        let mut scratch = vec![0; STEP];
        loop {
            match data.pull(&mut scratch)? {
                0 => return Ok(true),
                count => total = total.saturating_add(u64::try_from(count).unwrap_or(u64::MAX)),
            }
            if total > limit {
                return Err(PdfError::new(ErrorCode::LimitExceeded, READ));
            }
        }
    }

    /// The profile is stored as zlib data, for `FlateDecode` (7.4.4).
    pub(crate) const fn compressed(&self) -> bool {
        self.compressed
    }

    /// Bytes [`Image::profile_data`] gives.
    pub(crate) const fn length(&self) -> u64 {
        self.length
    }
}

/// Ranges of a source, read in order.
struct Ranges {
    /// Bytes left in the current range.
    left: u64,
    /// The offset of the next byte.
    offset: u64,
    /// The operation errors name.
    operation: &'static str,
    /// The ranges after the current one.
    parts: IntoIter<(u64, u64)>,
    /// The source.
    source: Source,
}

impl Ranges {
    /// Reads `parts` of `source`, failing as `operation`.
    fn new(source: &Source, parts: &[(u64, u64)], operation: &'static str) -> Self {
        Self {
            left: 0,
            offset: 0,
            operation,
            parts: Vec::from(parts).into_iter(),
            source: source.clone(),
        }
    }
}

impl Pull for Ranges {
    fn pass(&mut self, count: u64) -> Result<u64, PdfError> {
        let mut passed = 0_u64;
        while passed < count {
            if self.left == 0 {
                let Some((offset, length)) = self.parts.next() else {
                    break;
                };
                (self.offset, self.left) = (offset, length);
            }
            let step = count.saturating_sub(passed).min(self.left);
            self.offset = self.offset.saturating_add(step);
            self.left = self.left.saturating_sub(step);
            passed = passed.saturating_add(step);
        }
        Ok(passed)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        while self.left == 0 {
            let Some((offset, length)) = self.parts.next() else {
                return Ok(0);
            };
            self.offset = offset;
            self.left = length;
        }
        let wanted = usize::try_from(self.left)
            .unwrap_or(usize::MAX)
            .min(buf.len());
        let Some(part) = buf.get_mut(..wanted).filter(|part| !part.is_empty()) else {
            return Ok(0);
        };
        let count = self.source.read(self.offset, part, self.operation)?;
        let step = u64::try_from(count).unwrap_or(0);
        self.offset = self.offset.saturating_add(step);
        self.left = self.left.saturating_sub(step);
        Ok(count)
    }
}

/// Pulls all of `data` into `out` in pieces.
///
/// # Errors
///
/// What `data` or `out` fails with; for an image file's data written to a save, [`ErrorCode::Malformed`] for a damaged image, [`ErrorCode::LimitExceeded`] for an interlaced image past `usize` bytes, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the file or the output fails.
pub(crate) fn copy(
    data: &mut dyn Pull,
    out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
) -> Result<(), PdfError> {
    let mut buffer = vec![0; STEP];
    loop {
        match data.pull(&mut buffer)? {
            0 => return Ok(()),
            count => out(buffer.get(..count).unwrap_or_default())?,
        }
    }
}

/// The format the signature of `source` shows, of those read.
///
/// # Errors
///
/// [`ErrorCode::NotSeekable`] for a forward-only source, [`ErrorCode::Io`] if the source fails.
fn detected(source: &Source) -> Result<Option<ImageFormat>, PdfError> {
    if source.forward_only() {
        return Err(PdfError::new(ErrorCode::NotSeekable, READ));
    }
    let mut head = [0; 8];
    let count = source.read(0, &mut head, READ)?;
    let found = head.get(..count).unwrap_or_default();
    Ok(if found.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(ImageFormat::Jpeg)
    } else if found == png::SIGNATURE {
        Some(ImageFormat::Png)
    } else if tiff::SIGNATURES
        .iter()
        .any(|start| found.starts_with(start))
    {
        Some(ImageFormat::Tiff)
    } else {
        None
    })
}

/// The error for a damaged file.
fn malformed() -> PdfError {
    PdfError::new(ErrorCode::Malformed, READ)
}

/// The pixels an inch where `count / over` are in a unit of which `units / parts` make an inch.
fn per_inch([count, over]: [u32; 2], [units, parts]: [u32; 2]) -> f64 {
    let scaled = i128::from(count)
        .saturating_mul(SCALE)
        .saturating_mul(i128::from(units))
        .checked_div(i128::from(over).saturating_mul(i128::from(parts)));
    real(scaled.unwrap_or_default())
}

/// Reads frame `frame` of the image file in `source`, of `format` or the format its signature
/// shows; the samples of a PNG or TIFF may decode to at most `limit` bytes.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for another format or a feature beyond these readers,
/// [`ErrorCode::Malformed`] for a damaged file or one not of `format`, [`ErrorCode::InvalidArgument`]
/// for a `frame` past a TIFF's last, [`ErrorCode::LimitExceeded`] past `limit`,
/// [`ErrorCode::NotSeekable`] for a forward-only source, [`ErrorCode::BudgetExceeded`] when memory
/// runs out, [`ErrorCode::Io`].
pub(crate) fn read(
    source: &Source,
    (format, frame): (Option<ImageFormat>, u32),
    limit: u64,
) -> Result<Image, PdfError> {
    let found = detected(source)?;
    let chosen = format.or(found);
    if chosen == Some(ImageFormat::Jpeg) {
        jpeg::read(source, limit)
    } else if chosen == Some(ImageFormat::Png) {
        png::read(source, limit)
    } else if chosen == Some(ImageFormat::Tiff) && found == chosen {
        tiff::read(source, frame, limit)
    } else {
        Err(PdfError::new(ErrorCode::Unsupported, READ))
    }
}

/// Whether `source` may hold several frames: a TIFF, and not forward-only.
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails.
pub(crate) fn several(source: &Source) -> Result<bool, PdfError> {
    Ok(!source.forward_only() && detected(source)? == Some(ImageFormat::Tiff))
}
