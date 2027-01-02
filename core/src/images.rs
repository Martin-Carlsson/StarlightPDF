//! Images.

use alloc::sync::Arc;
use std::sync::{Mutex, PoisonError};

use crate::input::Source;
use crate::layers::Layer;
use crate::names::names;
use crate::output::Sink;
use crate::raster::Frames;
use crate::{ErrorCode, PdfError};

/// The operation reading frames names in errors.
const FRAMES: &str = "image_frames";

/// Options for [`Image::delete`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct DeleteImageOptions;

/// An image drawn on a page.
#[derive(Clone, Debug)]
pub struct Image {
    /// Reference to the shared state.
    _shared: Arc<()>,
}

impl Image {
    /// Removes the image from the page.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn delete(&self, options: &DeleteImageOptions) -> Result<(), PdfError> {
        let _: &DeleteImageOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Image::delete"))
    }

    /// The image's properties.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn info(&self) -> Result<ImageInfo, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Image::info"))
    }

    /// The layer it is drawn on, or `None`.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn layer(&self) -> Result<Option<Layer>, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Image::layer"))
    }

    /// Replaces the image, keeping its place.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn replace(&self, source: &Source, options: &ReplaceImageOptions) -> Result<(), PdfError> {
        let _: &Source = source;
        let _: &ReplaceImageOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Image::replace"))
    }

    /// Writes the image, in its original encoding or converted.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn write_to(&self, sink: &Sink, options: &WriteImageOptions) -> Result<(), PdfError> {
        let _: &Sink = sink;
        let _: &WriteImageOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Image::write_to"))
    }
}

/// How an image is stored (ISO 32000-2:2020, 7.4.6 to 7.4.9).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ImageEncoding {
    /// `CCITTFaxDecode` (7.4.6).
    Ccitt,
    /// `JBIG2Decode` (7.4.7).
    Jbig2,
    /// `DCTDecode` (7.4.8).
    Jpeg,
    /// `JPXDecode` (7.4.9).
    Jpeg2000,
    /// No image-specific filter.
    Raw,
}

names!(ImageEncoding {
    Ccitt,
    Jbig2,
    Jpeg,
    Jpeg2000,
    Raw
});

/// An image file format to draw.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ImageFormat {
    /// Sony RAW.
    Arw,
    /// AVIF.
    Avif,
    /// BMP.
    Bmp,
    /// CCITT Group 3 and 4 fax.
    Ccitt,
    /// Canon RAW 2.
    Cr2,
    /// Canon RAW 3.
    Cr3,
    /// DDS.
    Dds,
    /// DICOM.
    Dicom,
    /// Digital Negative.
    Dng,
    /// Digital Picture Exchange.
    Dpx,
    /// Enhanced Metafile.
    Emf,
    /// Encapsulated PostScript.
    Eps,
    /// GIF.
    Gif,
    /// Radiance HDR.
    Hdr,
    /// HEIC and HEIF.
    Heif,
    /// Windows icon.
    Ico,
    /// JBIG2.
    Jbig2,
    /// JPEG.
    Jpeg,
    /// JPEG 2000.
    Jpeg2000,
    /// JPEG XL.
    JpegXl,
    /// Nikon RAW.
    Nef,
    /// `OpenEXR`.
    OpenExr,
    /// Olympus RAW.
    Orf,
    /// PCX.
    Pcx,
    /// PNG.
    Png,
    /// PBM, PGM and PPM.
    Pnm,
    /// Photoshop.
    Psd,
    /// QOI.
    Qoi,
    /// Fujifilm RAW.
    Raf,
    /// Panasonic RAW.
    Rw2,
    /// SVG.
    Svg,
    /// TGA.
    Tga,
    /// TIFF.
    Tiff,
    /// WebP.
    WebP,
    /// Windows Metafile.
    Wmf,
    /// XBM.
    Xbm,
    /// XPM.
    Xpm,
}

names!(ImageFormat {
    Arw,
    Avif,
    Bmp,
    Ccitt,
    Cr2,
    Cr3,
    Dds,
    Dicom,
    Dng,
    Dpx,
    Emf,
    Eps,
    Gif,
    Hdr,
    Heif,
    Ico,
    Jbig2,
    Jpeg,
    Jpeg2000,
    JpegXl,
    Nef,
    OpenExr,
    Orf,
    Pcx,
    Png,
    Pnm,
    Psd,
    Qoi,
    Raf,
    Rw2,
    Svg,
    Tga,
    Tiff,
    WebP,
    Wmf,
    Xbm,
    Xpm
});

/// A frame of an image file as [`Page::draw_image`](crate::page::Page::draw_image) draws it by default, turned as its orientation says.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ImageFrame {
    /// The height in pixels.
    pub height: u32,
    /// Pixels an inch across; `None` when the file gives none.
    pub horizontal_resolution: Option<f64>,
    /// Pixels an inch down; `None` when the file gives none.
    pub vertical_resolution: Option<f64>,
    /// The width in pixels.
    pub width: u32,
}

/// The frames of an image file, one at a time.
#[derive(Clone, Debug)]
pub struct ImageFrames {
    /// How many there are.
    count: u32,
    /// Those not yet read, shared by clones.
    frames: Arc<Mutex<Frames>>,
    /// The file.
    source: Source,
}

impl ImageFrames {
    /// How many frames the file holds.
    #[must_use = "it has no effect but its result"]
    pub const fn count(&self) -> u32 {
        self.count
    }

    /// The next frame, or `None` after the last. After one fails, the next call goes on with the
    /// following one.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`] inside a read of the file, [`ErrorCode::Io`], [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`].
    pub fn next(&self) -> Result<Option<ImageFrame>, PdfError> {
        // That read may hold the lock.
        self.source.ensure_free(FRAMES)?;
        self.frames
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .next()
            .map_err(|error| error.in_operation(FRAMES))
    }
}

/// An image's properties.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ImageInfo {
    /// Bits per component.
    pub bits: u8,
    /// The PDF color space name.
    pub color_space: String,
    /// The stored encoding.
    pub encoding: ImageEncoding,
    /// The displayed height in points.
    pub height: f64,
    /// Has a soft mask; [`WriteImageOptions::mask`] writes it.
    pub mask: bool,
    /// The opacity.
    pub opacity: f64,
    /// The height in pixels.
    pub pixel_height: u32,
    /// The width in pixels.
    pub pixel_width: u32,
    /// The displayed width in points.
    pub width: f64,
    /// The left edge.
    pub x: f64,
    /// The top edge.
    pub y: f64,
}

/// The images on a page, one at a time.
#[derive(Clone, Debug)]
pub struct Images {
    /// Reference to the shared state.
    _shared: Arc<()>,
}

impl Images {
    /// The next image, or `None` after the last.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn next(&self) -> Result<Option<Image>, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Images::next"))
    }
}

/// An image format to write.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum RasterFormat {
    /// HEIF.
    Heif,
    /// JPEG.
    Jpeg,
    /// PNG.
    #[default]
    Png,
    /// TIFF.
    Tiff,
}

names!(RasterFormat {
    Heif,
    Jpeg,
    Png,
    Tiff
});

/// Options for [`Image::replace`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct ReplaceImageOptions {
    /// `None`: detect.
    pub format: Option<ImageFormat>,
    /// Which image of a multi-image file.
    pub frame: u32,
}

/// Options for [`Image::write_to`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct WriteImageOptions {
    /// `None`: the original encoding.
    pub format: Option<RasterFormat>,
    /// Write the soft mask instead; nothing when there is none.
    pub mask: bool,
}

/// The frames of the image file `image`, a JPEG, PNG or TIFF, read without decoding samples.
///
/// # Errors
///
/// [`ErrorCode::Busy`] inside a read of the file, [`ErrorCode::Io`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`] for a forward-only `image`, [`ErrorCode::Unsupported`].
pub fn image_frames(image: &Source) -> Result<ImageFrames, PdfError> {
    let frames = Frames::new(image).map_err(|error| error.in_operation(FRAMES))?;
    Ok(ImageFrames {
        count: frames.left(),
        frames: Arc::new(Mutex::new(frames)),
        source: image.clone(),
    })
}
