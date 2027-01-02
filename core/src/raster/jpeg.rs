//! JPEG files (ITU-T T.81, B), embedded unchanged under `DCTDecode` (ISO 32000-2:2020, 7.4.8).

use super::{Cursor, Image, Layout, Measure, Profile, READ, exif, malformed, per_inch};
use crate::input::Source;
use crate::pull::number;
use crate::{ErrorCode, PdfError};

/// The size of an Adobe segment through its transform (ISO 32000-2:2020, 7.4.8).
const ADOBE: u64 = 12;

/// The size of an `ICC_PROFILE` segment's own header (ICC.1:2010, B.4), and of a JFIF segment before
/// its thumbnail (ITU-T T.871, 10.1).
const HEAD: u64 = 14;

/// The frame header (B.2.2).
pub(super) struct Frame {
    /// Components.
    pub components: u8,
    /// The horizontal and vertical sampling factors of each, 4 bits each.
    pub factors: Vec<u8>,
    /// Lines.
    pub height: u32,
    /// Samples per line.
    pub width: u32,
}

/// What the segments before the first scan hold.
#[derive(Default)]
struct Headers {
    /// An Adobe marker is there.
    adobe: bool,
    /// The frame header.
    frame: Option<Frame>,
    /// Offsets and lengths of the ICC segments by sequence number, and their count.
    icc: Vec<Option<(u64, u64)>>,
    /// The JFIF segment's first bytes (ITU-T T.871, 10.1).
    jfif: Option<Vec<u8>>,
    /// The Exif orientation.
    orientation: Option<u8>,
    /// The first Adobe marker's transform.
    transform: Option<u8>,
}

impl Headers {
    /// Reads the segments of the JPEG at `cursor` through its first scan header; `sized`, only what
    /// its size and resolution need, of any coding process.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged file, [`ErrorCode::Unsupported`] for a coding process or frame not read, [`ErrorCode::Io`] if the source fails.
    fn read(cursor: &mut Cursor<'_>, sized: bool) -> Result<Self, PdfError> {
        start(cursor)?;
        // Right after the start, as T.871, 10.1 puts it: marker and length before its body.
        let first = cursor.offset().saturating_add(4);
        let mut headers = Self::default();
        loop {
            let marker = next_marker(cursor)?;
            if matches!(marker, 0x01 | 0xD0..=0xD7) {
                continue;
            }
            if matches!(marker, 0xD8 | 0xD9) {
                return Err(malformed());
            }
            let body = segment(cursor)?;
            let at = cursor.offset();
            // The bytes of the segment read; the rest are skipped.
            let wanted = match marker {
                0xC0..=0xCF | 0xE1 => body,
                0xE0 | 0xE2 => HEAD,
                0xEE => ADOBE,
                _ => 0,
            };
            let mut head = vec![0; usize::try_from(wanted.min(body)).unwrap_or(0)];
            // A cut segment fails at the next marker.
            let _: usize = cursor.fill(&mut head)?;
            cursor.skip(body.saturating_sub(wanted));
            match marker {
                0xDA => return Ok(headers),
                0xE0 if at == first && head.starts_with(b"JFIF\0") => headers.jfif = Some(head),
                0xE2 if sized => {}
                _ => headers.take(marker, &head, (at, body), sized)?,
            }
        }
    }

    /// Takes segment `marker` of `body` bytes at `at`, its first bytes `head`, as [`Headers::read`]
    /// does.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged segment or a second frame, [`ErrorCode::Unsupported`] for a coding process or frame not read.
    fn take(
        &mut self,
        marker: u8,
        head: &[u8],
        (at, body): (u64, u64),
        sized: bool,
    ) -> Result<(), PdfError> {
        match marker {
            0xC4 | 0xC8 | 0xCC => {}
            // The differential frames, from C5 on, do not give the image's size (J.1.1).
            0xC0..=0xCF => {
                let read =
                    matches!(marker, 0xC0..=0xC2) || sized && matches!(marker, 0xC3 | 0xC9..=0xCB);
                if !read {
                    return Err(PdfError::new(ErrorCode::Unsupported, READ));
                }
                if self.frame.replace(parse_frame(head, sized)?).is_some() {
                    return Err(malformed());
                }
            }
            0xE1 if self.orientation.is_none() => {
                self.orientation = head.strip_prefix(b"Exif\0\0").map(exif::orientation);
            }
            0xE2 => {
                if let Some(&[sequence, count]) = head.strip_prefix(b"ICC_PROFILE\0") {
                    let data = at.saturating_add(HEAD);
                    add_part(&mut self.icc, sequence, count, data, body)?;
                }
            }
            0xEE if head.starts_with(b"Adobe") => {
                self.adobe = true;
                self.transform = self.transform.or_else(|| head.get(11).copied());
            }
            _ => {}
        }
        Ok(())
    }
}

/// Records ICC segment `sequence` of `count`, of `body` bytes with its data at `offset`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a sequence number out of range or repeated, or a count unlike the first segment's.
fn add_part(
    icc: &mut Vec<Option<(u64, u64)>>,
    sequence: u8,
    count: u8,
    offset: u64,
    body: u64,
) -> Result<(), PdfError> {
    if icc.is_empty() {
        icc.resize(usize::from(count), None);
    }
    let length = body.saturating_sub(HEAD);
    let slot = usize::from(sequence)
        .checked_sub(1)
        .filter(|_| icc.len() == usize::from(count))
        .and_then(|index| icc.get_mut(index))
        .ok_or_else(malformed)?;
    if slot.replace((offset, length)).is_some() {
        return Err(malformed());
    }
    Ok(())
}

/// The size, orientation and resolution of the JPEG in `source`, the last of its JFIF segment (ITU-T
/// T.871, 10.1).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged file, an unknown unit or a density of 0, [`ErrorCode::Unsupported`] for a frame that does not give the size, [`ErrorCode::Io`] if the source fails.
pub(super) fn measure(source: &Source) -> Result<Measure, PdfError> {
    let headers = Headers::read(&mut Cursor::new(source, 0), true)?;
    let frame = headers.frame.ok_or_else(malformed)?;
    let resolution = match headers.jfif.as_deref() {
        Some(&[_, _, _, _, _, _, _, unit, x0, x1, y0, y1, _, _]) => {
            let densities = [number(&[x0, x1]), number(&[y0, y1])];
            let inch = match unit {
                0 => None,
                1 => Some([1, 1]),
                2 => Some([254, 100]),
                _ => return Err(malformed()),
            };
            if inch.is_some() && densities.contains(&0) {
                return Err(malformed());
            }
            inch.map(|units| densities.map(|density| per_inch([density, 1], units)))
        }
        Some(_) => return Err(malformed()),
        None => None,
    };
    Ok(Measure {
        height: frame.height,
        orientation: headers.orientation.unwrap_or(1),
        resolution,
        width: frame.width,
    })
}

/// The marker after fill bytes (B.1.1.2); fails at the end or on other bytes.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] at the end or for a byte other than a marker, [`ErrorCode::Io`] if the source fails.
fn next_marker(cursor: &mut Cursor<'_>) -> Result<u8, PdfError> {
    if cursor.byte()? != Some(0xFF) {
        return Err(malformed());
    }
    loop {
        match cursor.byte()? {
            Some(0xFF) => {}
            Some(0) | None => return Err(malformed()),
            Some(marker) => return Ok(marker),
        }
    }
}

/// Parses a frame header (B.2.2) of 8-bit samples and 1, 3 or 4 components; `sized`, of any.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged header or width 0, [`ErrorCode::Unsupported`] for a precision other than 8, a height of 0 (set by a later marker) or 2 components.
fn parse_frame(head: &[u8], sized: bool) -> Result<Frame, PdfError> {
    let Some((
        &[
            precision,
            height_high,
            height_low,
            width_high,
            width_low,
            components,
        ],
        specs,
    )) = head.split_first_chunk::<6>()
    else {
        return Err(malformed());
    };
    if specs.len() != usize::from(components).saturating_mul(3) || components == 0 {
        return Err(malformed());
    }
    let width = number(&[width_high, width_low]);
    if width == 0 {
        return Err(malformed());
    }
    let height = number(&[height_high, height_low]);
    let drawn = precision == 8 && matches!(components, 1 | 3 | 4);
    if height == 0 || !drawn && !sized {
        return Err(PdfError::new(ErrorCode::Unsupported, READ));
    }
    Ok(Frame {
        components,
        factors: specs
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[_, factors, _]| factors)
            .collect(),
        height,
        width,
    })
}

/// Reads the JPEG in `source` through its first scan header; its ICC profile may hold at most
/// `limit` bytes.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged file or profile, [`ErrorCode::Unsupported`] for a coding process or frame it does not read, [`ErrorCode::LimitExceeded`] for a profile past `limit`, [`ErrorCode::Io`] if the source fails.
pub(super) fn read(source: &Source, limit: u64) -> Result<Image, PdfError> {
    let headers = Headers::read(&mut Cursor::new(source, 0), false)?;
    let found = headers.frame.ok_or_else(malformed)?;
    let embedded = !headers.icc.is_empty();
    let profile = if embedded {
        let parts = headers
            .icc
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(malformed)?;
        let profile = Profile {
            compressed: false,
            length: parts.iter().map(|&(_, length)| length).sum(),
            parts,
        };
        profile
            .check(source, found.components, limit)?
            .then_some(profile)
    } else {
        None
    };
    Ok(Image {
        bits: 8,
        components: found.components,
        dropped_profile: embedded && profile.is_none(),
        height: found.height,
        inverted: headers.adobe && found.components == 4,
        layout: Layout::Jpeg,
        length: source.size(READ)?,
        orientation: headers.orientation.unwrap_or(1),
        palette: None,
        profile,
        source: source.clone(),
        width: found.width,
    })
}

/// The marker that ends the entropy-coded data at `cursor` (B.1.1.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] at the end, [`ErrorCode::Io`] if the source fails.
fn scanned(cursor: &mut Cursor<'_>) -> Result<u8, PdfError> {
    let mut escaped = false;
    loop {
        match cursor.byte()?.ok_or_else(malformed)? {
            0xFF => escaped = true,
            0 | 0xD0..=0xD7 => escaped = false,
            marker if escaped => return Ok(marker),
            _ => {}
        }
    }
}

/// The length of the body of the segment at `cursor` (B.1.1.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a cut or wrong length, [`ErrorCode::Io`] if the source fails.
fn segment(cursor: &mut Cursor<'_>) -> Result<u64, PdfError> {
    let mut length = [0; 2];
    if cursor.fill(&mut length)? != 2 {
        return Err(malformed());
    }
    u64::from(number(&length))
        .checked_sub(2)
        .ok_or_else(malformed)
}

/// Reads the start of image marker (B.2.1) at `cursor`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for other bytes, [`ErrorCode::Io`] if the source fails.
fn start(cursor: &mut Cursor<'_>) -> Result<(), PdfError> {
    let mut marker = [0; 2];
    if cursor.fill(&mut marker)? != 2 || marker != [0xFF, 0xD8] {
        return Err(malformed());
    }
    Ok(())
}

/// The frame header, and the Adobe marker's transform, of the JPEG that is all of the bytes `part`
/// of `source`, an offset and a length, a strip of a TIFF (TIFF Technical Note 2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for other or damaged bytes, [`ErrorCode::Unsupported`] for a coding process or frame not read, [`ErrorCode::Io`] if the source fails.
pub(super) fn strip(source: &Source, part: (u64, u64)) -> Result<(Frame, Option<u8>), PdfError> {
    let mut cursor = Cursor::within(source, part);
    let headers = Headers::read(&mut cursor, false)?;
    let mut marker = scanned(&mut cursor)?;
    while marker != 0xD9 {
        // A second image or frame.
        if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xD8) {
            return Err(malformed());
        }
        let body = segment(&mut cursor)?;
        cursor.skip(body);
        marker = if marker == 0xDA {
            scanned(&mut cursor)?
        } else {
            next_marker(&mut cursor)?
        };
    }
    if cursor.byte()?.is_some() {
        return Err(malformed());
    }
    Ok((headers.frame.ok_or_else(malformed)?, headers.transform))
}

/// Checks that the bytes `part` of `source`, an offset and a length, are quantisation and Huffman
/// tables between a start and an end marker (B.5; TIFF Technical Note 2, `JPEGTables`).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] unless they are, [`ErrorCode::Io`] if the source fails.
pub(super) fn tables(source: &Source, part: (u64, u64)) -> Result<(), PdfError> {
    let mut cursor = Cursor::within(source, part);
    start(&mut cursor)?;
    loop {
        match next_marker(&mut cursor)? {
            0xC4 | 0xDB => {
                let body = segment(&mut cursor)?;
                cursor.skip(body);
            }
            0xD9 if cursor.byte()?.is_none() => return Ok(()),
            _ => return Err(malformed()),
        }
    }
}
