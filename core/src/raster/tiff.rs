//! TIFF files (TIFF 6.0): frames stored in strips, those of fax and JPEG data kept under
//! `CCITTFaxDecode` and `DCTDecode`, others decoded (ISO 32000-2:2020, 7.4.6, 7.4.8, 8.9.3).

pub(super) mod directory;
pub(super) mod samples;
pub(super) mod strips;

use alloc::sync::Arc;

use directory::{Array, Directory, File, INTEGERS, UNDEFINED};
use samples::{Coding, Reader, Samples, colours};
use strips::{Places, Strips};

use super::{Fax, Filter, Image, Layout, Measure, READ, copy, jpeg, malformed, per_inch};
use crate::input::Source;
use crate::{ErrorCode, PdfError};

/// `BitsPerSample`.
const BITS_PER_SAMPLE: u32 = 258;

/// `PhotometricInterpretation` of grey whose 0 is black.
const BLACK_IS_ZERO: u32 = 1;

/// `PhotometricInterpretation` of inks (16).
const CMYK: u32 = 5;

/// `ColorMap`.
const COLOR_MAP: u32 = 320;

/// `Compression`.
const COMPRESSION: u32 = 259;

/// `DotRange` (16).
const DOT_RANGE: u32 = 336;

/// `ExtraSamples`.
const EXTRA_SAMPLES: u32 = 338;

/// `FillOrder`.
const FILL_ORDER: u32 = 266;

/// `ImageLength`.
const IMAGE_LENGTH: u32 = 257;

/// `ImageWidth`.
const IMAGE_WIDTH: u32 = 256;

/// `InkSet` (16).
const INK_SET: u32 = 332;

/// `Compression` of JPEG data (Technical Note 2).
const JPEG: u32 = 7;

/// `JPEGTables` (Technical Note 2).
const JPEG_TABLES: u32 = 347;

/// `NumberOfInks` (16).
const NUMBER_OF_INKS: u32 = 334;

/// `Orientation`.
const ORIENTATION: u32 = 274;

/// `PhotometricInterpretation` of a palette.
const PALETTE: u32 = 3;

/// `PhotometricInterpretation`.
const PHOTOMETRIC: u32 = 262;

/// `PlanarConfiguration`.
const PLANAR_CONFIGURATION: u32 = 284;

/// `Predictor` (14).
const PREDICTOR: u32 = 317;

/// `ReferenceBlackWhite` (21).
const REFERENCE_BLACK_WHITE: u32 = 532;

/// `ResolutionUnit`.
const RESOLUTION_UNIT: u32 = 296;

/// `PhotometricInterpretation` of red, green and blue.
const RGB: u32 = 2;

/// `RowsPerStrip`.
const ROWS_PER_STRIP: u32 = 278;

/// `SamplesPerPixel`.
const SAMPLES_PER_PIXEL: u32 = 277;

/// `SampleFormat` (19).
const SAMPLE_FORMAT: u32 = 339;

/// How a TIFF starts, in either byte order, a `BigTIFF` (version 43) too.
pub(super) const SIGNATURES: [[u8; 4]; 4] = [*b"II*\0", *b"MM\0*", *b"II+\0", *b"MM\0+"];

/// `StripByteCounts`.
const STRIP_BYTE_COUNTS: u32 = 279;

/// `StripOffsets`.
const STRIP_OFFSETS: u32 = 273;

/// `T4Options` (11).
const T4_OPTIONS: u32 = 292;

/// `T6Options` (11).
const T6_OPTIONS: u32 = 293;

/// `TileWidth`, `TileLength`, `TileOffsets` and `TileByteCounts` (15).
const TILES: [u32; 4] = [322, 323, 324, 325];

/// `PhotometricInterpretation` of grey whose 0 is white.
const WHITE_IS_ZERO: u32 = 0;

/// `XResolution`.
const X_RESOLUTION: u32 = 282;

/// `PhotometricInterpretation` of luma and chroma (21).
const YCBCR: u32 = 6;

/// `YCbCrCoefficients` (21).
const YCBCR_COEFFICIENTS: u32 = 529;

/// `YCbCrPositioning` (21).
const YCBCR_POSITIONING: u32 = 531;

/// `YCbCrSubSampling` (21).
const YCBCR_SUBSAMPLING: u32 = 530;

/// `YResolution`.
const Y_RESOLUTION: u32 = 283;

/// How a frame's strips are drawn.
enum Drawn {
    /// Decoded here.
    Decoded(Coding),
    /// As they are: fax data.
    Fax(Fax),
    /// As they are: JPEG data, its `YCbCrSubSampling` where it has chroma.
    Jpeg(Option<[u32; 2]>),
}

/// The frames of a TIFF, read one at a time.
#[derive(Debug)]
pub(super) struct Frames {
    /// The file.
    file: File,
    /// The next one's directory.
    next: u64,
    /// The bytes strip offsets and lengths may still hold: in all frames no more than the file, so
    /// that frames which share them cannot make reading slow.
    spare: u64,
}

impl Frames {
    /// How many frames `source` holds, and they.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`] for a `BigTIFF`, [`ErrorCode::Malformed`] for a damaged header or chain of directories, [`ErrorCode::Io`] if the source fails.
    pub(super) fn new(source: &Source) -> Result<(u32, Self), PdfError> {
        let (file, next) = File::open(source)?;
        let (count, _) = file.chain(next, 0)?;
        let spare = file.size();
        Ok((count, Self { file, next, spare }))
    }

    /// The size, orientation and resolution of the next, its strips placed but not read.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged directory, a strip outside the file or one resolution alone or of 0, [`ErrorCode::Unsupported`] as [`Shape::new`], [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails.
    pub(super) fn next(&mut self) -> Result<Measure, PdfError> {
        let at = self.next;
        (self.next, _) = self.file.link(at)?;
        let directory = self.file.directory(at)?;
        let shape = Shape::new(&directory)?;
        let places = Places::new(&directory, shape.height)?;
        self.spare = self
            .spare
            .checked_sub(places.stored())
            .ok_or_else(malformed)?;
        places.check()?;
        Ok(Measure {
            height: shape.height,
            orientation: shape.orientation,
            resolution: resolution(&directory)?,
            width: shape.width,
        })
    }
}

/// What a frame needs also where only its size is read.
struct Shape {
    /// `Compression`.
    compression: u32,
    /// Rows.
    height: u32,
    /// `Orientation`, 1 to 8.
    orientation: u8,
    /// `PhotometricInterpretation`.
    photometric: u32,
    /// Columns.
    width: u32,
}

impl Shape {
    /// That of the frame of `directory`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`] for tiles, samples in planes, Modified Huffman or old-style JPEG data or luma and chroma outside JPEG, [`ErrorCode::Malformed`] for a field missing or wrong, [`ErrorCode::Io`] if the source fails.
    fn new(directory: &Directory) -> Result<Self, PdfError> {
        if TILES.iter().any(|tag| directory.has(*tag)) {
            return Err(unsupported());
        }
        match directory.number(PLANAR_CONFIGURATION)? {
            None | Some(1) => {}
            Some(2) => return Err(unsupported()),
            Some(_) => return Err(malformed()),
        }
        let compression = directory.number(COMPRESSION)?.unwrap_or(1);
        let photometric = directory.number(PHOTOMETRIC)?.ok_or_else(malformed)?;
        if matches!(compression, 2 | 6) || photometric == YCBCR && compression != JPEG {
            return Err(unsupported());
        }
        let side = |tag| {
            directory
                .number(tag)?
                .filter(|length| *length > 0)
                .ok_or_else(malformed)
        };
        let orientation = directory.number(ORIENTATION)?.unwrap_or(1);
        Ok(Self {
            compression,
            height: side(IMAGE_LENGTH)?,
            orientation: u8::try_from(orientation)
                .ok()
                .filter(|turn| (1..=8).contains(turn))
                .ok_or_else(malformed)?,
            photometric,
            width: side(IMAGE_WIDTH)?,
        })
    }
}

/// `YCbCrSubSampling` of `directory`, its other fields checked to be as `DCTDecode` takes the data
/// (21; ITU-T T.871, 7).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for other coefficients, positions or a reference black and white, [`ErrorCode::Malformed`] for a wrong field, [`ErrorCode::Io`] if the source fails.
fn chroma(directory: &Directory) -> Result<[u32; 2], PdfError> {
    let given = directory.integers(YCBCR_SUBSAMPLING, 2)?;
    let &[across, down] = given.as_deref().unwrap_or(&[2, 2]) else {
        return Err(malformed());
    };
    if ![across, down]
        .iter()
        .all(|factor| matches!(factor, 1 | 2 | 4))
        || down > across
    {
        return Err(malformed());
    }
    match directory.number(YCBCR_POSITIONING)? {
        None | Some(1) => {}
        // Chroma at every pixel has one position.
        Some(2) if across == 1 => {}
        Some(2) => return Err(unsupported()),
        Some(_) => return Err(malformed()),
    }
    for (tag, wanted) in [
        (
            YCBCR_COEFFICIENTS,
            &[(299, 1000), (587, 1000), (114, 1000)][..],
        ),
        (
            REFERENCE_BLACK_WHITE,
            &[(0, 1), (255, 1), (128, 1), (255, 1), (128, 1), (255, 1)],
        ),
    ] {
        let count = u32::try_from(wanted.len()).unwrap_or(u32::MAX);
        let Some(found) = directory.rationals(tag, count)? else {
            continue;
        };
        for (&[over, under], &(top, bottom)) in found.as_chunks::<2>().0.iter().zip(wanted) {
            if under == 0 {
                return Err(malformed());
            }
            let product = |left: u32, right: u32| u64::from(left).saturating_mul(u64::from(right));
            if product(over, bottom) != product(top, under) {
                return Err(unsupported());
            }
        }
    }
    Ok([across, down])
}

/// The colour map of `directory`, of `photometric` in samples of `bits` bits (5); none without a
/// palette.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a palette without it or one of another size, [`ErrorCode::Io`] if the source fails.
fn colour_map(
    directory: &Directory,
    photometric: u32,
    bits: u32,
) -> Result<Option<Array>, PdfError> {
    if photometric != PALETTE {
        return Ok(None);
    }
    directory
        .array(COLOR_MAP, INTEGERS)?
        .filter(|map| map.count() == 3_u32.wrapping_shl(bits))
        .ok_or_else(malformed)
        .map(Some)
}

/// How the strips of `directory`, of `shape` in samples of `bits` bits, are drawn.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for a compression, or a fax or JPEG option, not read, [`ErrorCode::Malformed`] for a wrong field, [`ErrorCode::Io`] if the source fails.
fn drawn(directory: &Directory, shape: &Shape, bits: u32) -> Result<Drawn, PdfError> {
    Ok(match shape.compression {
        1 => Drawn::Decoded(Coding::Raw),
        3 | 4 => {
            if !matches!(shape.photometric, WHITE_IS_ZERO | BLACK_IS_ZERO) {
                return Err(unsupported());
            }
            if bits != 1 {
                return Err(malformed());
            }
            Drawn::Fax(fax(directory, shape.compression)?)
        }
        5 => Drawn::Decoded(Coding::Lzw),
        JPEG => {
            if bits != 8 || shape.photometric == PALETTE {
                return Err(unsupported());
            }
            Drawn::Jpeg(if shape.photometric == YCBCR {
                Some(chroma(directory)?)
            } else {
                None
            })
        }
        8 | 0x80B2 => Drawn::Decoded(Coding::Deflate),
        0x8005 => Drawn::Decoded(Coding::PackBits),
        _ => return Err(unsupported()),
    })
}

/// How the fax data of `directory` is coded, of `compression` 3 or 4 (11).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for uncompressed mode, which `CCITTFaxDecode` lacks, [`ErrorCode::Malformed`] for an unknown option, [`ErrorCode::Io`] if the source fails.
fn fax(directory: &Directory, compression: u32) -> Result<Fax, PdfError> {
    let (tag, known) = if compression == 3 {
        (T4_OPTIONS, 7)
    } else {
        (T6_OPTIONS, 2)
    };
    let options = directory.number(tag)?.unwrap_or(0);
    if options & !known != 0 {
        return Err(malformed());
    }
    if options & 2 != 0 {
        return Err(unsupported());
    }
    Ok(if compression == 4 {
        Fax::Group4
    } else if options & 1 == 0 {
        Fax::Group3
    } else {
        Fax::Group3Mixed
    })
}

/// Checks that the strips of `places` are each a JPEG of their rows (Technical Note 2).
///
/// They are as `directory`, of `shape` and `channels` samples a pixel, says; gives the offset and
/// length of their shared tables without the end marker.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] unless they are, [`ErrorCode::Unsupported`] for a coding process not read, [`ErrorCode::Io`] if the source fails.
fn jpegs(
    directory: &Directory,
    shape: &Shape,
    channels: u32,
    (places, sampling): (&Places, Option<[u32; 2]>),
) -> Result<Option<(u64, u64)>, PdfError> {
    let source = directory.file().source();
    let tables = directory.array(JPEG_TABLES, UNDEFINED)?;
    if let Some(ref found) = tables {
        jpeg::tables(source, found.part())?;
    }
    // Strips but the last end where a row of blocks does.
    let block = sampling.map_or(8, |[_, down]| down.saturating_mul(8));
    if places.count() > 1 && places.rows().checked_rem(block) != Some(0) {
        return Err(malformed());
    }
    let factors = sampling.map(|[across, down]| {
        let luma = across.wrapping_shl(4) | down;
        [u8::try_from(luma).unwrap_or_default(), 0x11, 0x11]
    });
    let transform = u8::from(shape.photometric == YCBCR);
    let mut walk = places.walk();
    while let Some((rows, (offset, length))) = walk.next()? {
        let (frame, marked) = jpeg::strip(source, (u64::from(offset), u64::from(length)))?;
        if frame.width != shape.width
            || frame.height != rows
            || u32::from(frame.components) != channels
            || factors.is_some_and(|wanted| frame.factors != wanted)
            || marked.is_some_and(|given| given != transform)
        {
            return Err(malformed());
        }
    }
    Ok(tables.map(|found| {
        let (offset, length) = found.part();
        (offset, length.saturating_sub(2))
    }))
}

/// The error for a frame past the limit.
fn past_limit() -> PdfError {
    PdfError::new(ErrorCode::LimitExceeded, READ)
}

/// Reads frame `frame` of the TIFF in `source`, decoding what is not kept as it is; its samples may
/// decode to at most `limit` bytes.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged chain, directory or strip, [`ErrorCode::InvalidArgument`] for a `frame` past the last, [`ErrorCode::Unsupported`] for a feature beyond this reader, [`ErrorCode::LimitExceeded`] past `limit`, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Io`] if the source fails.
pub(super) fn read(source: &Source, frame: u32, limit: u64) -> Result<Image, PdfError> {
    let (file, first) = File::open(source)?;
    let (_, found) = file.chain(first, frame)?;
    let directory =
        file.directory(found.ok_or_else(|| PdfError::new(ErrorCode::InvalidArgument, READ))?)?;
    let shape = Shape::new(&directory)?;
    let (bits, channels) = samples(&directory, shape.photometric)?;
    let way = drawn(&directory, &shape, bits)?;
    let (reversed, differenced) = stored(&directory, &way, (bits, channels))?;
    let row = u64::from(shape.width)
        .saturating_mul(u64::from(channels.saturating_mul(bits)))
        .saturating_add(7)
        >> 3_u32;
    let map = colour_map(&directory, shape.photometric, bits)?;
    // More colours than `Indexed` holds become samples (8.6.6.3).
    let expanded = map.is_some() && bits == 16;
    let length = row
        .saturating_mul(if expanded { 3 } else { 1 })
        .checked_mul(u64::from(shape.height))
        .filter(|bytes| *bytes <= limit)
        .ok_or_else(past_limit)?;
    let places = Places::new(&directory, shape.height)?;
    places.check()?;
    let components = if map.is_some() { 3 } else { channels };
    let palette = match map {
        Some(ref colors) if !expanded => Some(table(colors)?),
        Some(_) | None => None,
    };
    let inverted = shape.photometric == WHITE_IS_ZERO && !matches!(way, Drawn::Fax(_));
    let layout = match way {
        Drawn::Decoded(coding) => {
            let held = Arc::new(Samples {
                bits,
                channels,
                coding,
                colours: map.filter(|_| expanded),
                differenced,
                places,
                reversed,
                row,
                swapped: bits == 16 && file.little(),
            });
            copy(&mut Reader::new(&held), &mut |_samples| Ok(()))?;
            Layout::Samples(held)
        }
        Drawn::Fax(fax) => {
            let filter = Filter::Ccitt {
                black_is_one: shape.photometric == BLACK_IS_ZERO,
                fax,
            };
            Layout::Strips(Strips::new(&places, filter, reversed, None)?)
        }
        Drawn::Jpeg(sampling) => {
            let tables = jpegs(&directory, &shape, channels, (&places, sampling))?;
            // Each strip's copy of the tables counts.
            let _: u64 = tables
                .map_or(0, |part| part.1)
                .checked_mul(u64::from(places.count()))
                .filter(|bytes| *bytes <= limit)
                .ok_or_else(past_limit)?;
            let transform = match shape.photometric {
                CMYK | RGB => Some(false),
                YCBCR => Some(true),
                _ => None,
            };
            Layout::Strips(Strips::new(
                &places,
                Filter::Dct { transform },
                false,
                tables,
            )?)
        }
    };
    let small = |value: u32| u8::try_from(value).map_err(|_error| malformed());
    Ok(Image {
        bits: small(bits)?,
        components: small(components)?,
        dropped_profile: false,
        height: shape.height,
        inverted,
        layout,
        length,
        orientation: shape.orientation,
        palette,
        profile: None,
        source: source.clone(),
        width: shape.width,
    })
}

/// The columns and rows an inch of `directory`; `None` without them or a unit.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for one alone, a number of 0 or a wrong field, [`ErrorCode::Io`] if the source fails.
fn resolution(directory: &Directory) -> Result<Option<[f64; 2]>, PdfError> {
    let unit = directory.number(RESOLUTION_UNIT)?.unwrap_or(2);
    let across = directory.rationals(X_RESOLUTION, 1)?;
    let down = directory.rationals(Y_RESOLUTION, 1)?;
    let inch = match unit {
        1 => None,
        2 => Some([1, 1]),
        3 => Some([254, 100]),
        _ => return Err(malformed()),
    };
    match (across.as_deref(), down.as_deref()) {
        (None, None) => Ok(None),
        (Some(&[x_over, x_under]), Some(&[y_over, y_under]))
            if ![x_over, x_under, y_over, y_under].contains(&0) =>
        {
            Ok(inch.map(|units| {
                [[x_over, x_under], [y_over, y_under]].map(|ratio| per_inch(ratio, units))
            }))
        }
        _ => Err(malformed()),
    }
}

/// The bits of a sample and the samples of a pixel of `directory`, of `photometric`.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for another photometric, extra samples, depths that differ or are not 1, 2, 4, 8 or 16 bits, samples not unsigned or inks not as `DeviceCMYK` has them, [`ErrorCode::Malformed`] for a wrong field, [`ErrorCode::Io`] if the source fails.
fn samples(directory: &Directory, photometric: u32) -> Result<(u32, u32), PdfError> {
    let channels = match photometric {
        WHITE_IS_ZERO | BLACK_IS_ZERO | PALETTE => 1,
        RGB | YCBCR => 3,
        CMYK => 4,
        _ => return Err(unsupported()),
    };
    let given = directory.number(SAMPLES_PER_PIXEL)?.unwrap_or(1);
    if directory.has(EXTRA_SAMPLES) {
        return Err(unsupported());
    }
    if given != channels {
        return Err(malformed());
    }
    let depths = directory.integers(BITS_PER_SAMPLE, channels)?;
    let bits = depths
        .as_ref()
        .and_then(|listed| listed.first().copied())
        .unwrap_or(1);
    let others = depths.unwrap_or_default();
    if others.contains(&0) {
        return Err(malformed());
    }
    if !matches!(bits, 1 | 2 | 4 | 8 | 16) || others.iter().any(|depth| *depth != bits) {
        return Err(unsupported());
    }
    let formats = directory.integers(SAMPLE_FORMAT, channels)?;
    if formats.is_some_and(|listed| listed.iter().any(|format| *format != 1)) {
        return Err(unsupported());
    }
    if photometric == CMYK {
        let inks = [(INK_SET, 1), (NUMBER_OF_INKS, 4)];
        for (tag, wanted) in inks {
            if directory.number(tag)?.is_some_and(|value| value != wanted) {
                return Err(unsupported());
            }
        }
        if let Some(range) = directory.array(DOT_RANGE, INTEGERS)? {
            if !matches!(range.count(), 2 | 8) {
                return Err(malformed());
            }
            let most = 1_u32.wrapping_shl(bits).wrapping_sub(1);
            let mut values = range.numbers();
            for wanted in [0, most]
                .into_iter()
                .cycle()
                .take(if range.count() == 2 { 2 } else { 8 })
            {
                if values.next()? != wanted {
                    return Err(unsupported());
                }
            }
        }
    }
    Ok((bits, channels))
}

/// Whether the bytes of `directory` have their low bit first (8, `FillOrder`), and whether its
/// samples, `channels` of `bits` bits a pixel, are differences (14).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] where no standard gives a meaning to it, [`ErrorCode::Malformed`] for a wrong field, [`ErrorCode::Io`] if the source fails.
fn stored(
    directory: &Directory,
    drawn: &Drawn,
    (bits, channels): (u32, u32),
) -> Result<(bool, bool), PdfError> {
    let ordered =
        bits == 1 && channels == 1 && matches!(*drawn, Drawn::Decoded(Coding::Raw) | Drawn::Fax(_));
    let reversed = match directory.number(FILL_ORDER)? {
        None | Some(1) => false,
        Some(2) if ordered => true,
        Some(2) => return Err(unsupported()),
        Some(_) => return Err(malformed()),
    };
    match directory.number(PREDICTOR)? {
        None | Some(1) => Ok((reversed, false)),
        Some(2) if matches!(*drawn, Drawn::Decoded(_)) => Ok((reversed, true)),
        Some(_) => Err(unsupported()),
    }
}

/// The `Indexed` lookup table of the colour map `map` (5; ISO 32000-2:2020, 8.6.6.3), its values cut
/// to 8 bits.
///
/// # Errors
///
/// As [`colours`].
fn table(map: &Array) -> Result<Vec<u8>, PdfError> {
    let values = colours(map)?;
    let plane = values.len().checked_div(3).unwrap_or_default();
    let scaled = |value: u16| {
        let rounded = u32::from(value).saturating_mul(255).saturating_add(0x7FFF);
        u8::try_from(rounded.checked_div(0xFFFF).unwrap_or_default()).unwrap_or(u8::MAX)
    };
    Ok((0..plane)
        .flat_map(|index| values.iter().skip(index).step_by(plane).copied())
        .map(scaled)
        .collect())
}

/// The error for what this reader does not read.
fn unsupported() -> PdfError {
    PdfError::new(ErrorCode::Unsupported, READ)
}
