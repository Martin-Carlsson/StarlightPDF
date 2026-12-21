//! What JPEG coding asks: the quality an image is coded at, as its JPEG data or JPX tells, and the
//! bytes it takes estimated (ITU-T T.81).

use crate::PdfError;
use crate::overlay::{Data, Object, Overlay};
use crate::render::optimize::kept;
use crate::render::output::quality;
use crate::store::Objects;
use crate::stream::{as_stored, staged};
use crate::writer::CHUNK;

/// The most pixels of a side of a JPEG (ITU-T T.81, B.2.2).
pub(crate) const JPEG_SIDE: u32 = 0xFFFF;

/// The quality a JPEG or JPX image changed is coded at as JPEG where none is asked.
const QUALITY: u8 = 90;

/// The quality of the JPEG `data` of `objects` and `overlay`, `filters` its own last, that the
/// quantisation its frame gives its first component is nearest (ITU-T T.81, B.1.1.4, B.2.2,
/// B.2.4.1).
///
/// None where that is not given before its first scan.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, filter parameter or data, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for a filter not known, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails.
fn estimated(
    objects: Objects<'_>,
    overlay: &Overlay,
    data: &Data,
    filters: &[(Vec<u8>, Object)],
) -> Result<Option<u8>, PdfError> {
    let before = filters.split_last().map_or(&[][..], |pair| pair.1).to_vec();
    let mut pulled = staged(objects, overlay, as_stored(objects, data)?, before, None)?.0;
    let (mut buffer, mut at, mut held) = (vec![0; CHUNK], 0_usize, 0_usize);
    let mut byte = || -> Result<Option<u8>, PdfError> {
        if at == held {
            (at, held) = (0, pulled.pull(&mut buffer)?);
        }
        let found = buffer.get(at).copied().filter(|_byte| at < held);
        at = at.saturating_add(1);
        Ok(found)
    };
    let (mut tables, mut first) = ([None; 4], None);
    let mut marker = 0_u8;
    loop {
        // Fill bytes before a marker (B.1.1.2).
        let Some(next) = byte()? else {
            return Ok(None);
        };
        if marker != 0xFF || next == 0xFF {
            marker = next;
            continue;
        }
        marker = 0;
        match next {
            0x00 | 0x01 | 0xD0..=0xD8 => continue,
            0xD9 | 0xDA => break,
            _ => {}
        }
        let (Some(high), Some(low)) = (byte()?, byte()?) else {
            return Ok(None);
        };
        let mut left = ((usize::from(high) << 8_u32) | usize::from(low)).saturating_sub(2);
        match next {
            0xDB => {
                while left > 0 {
                    let Some(kind) = byte()? else {
                        return Ok(None);
                    };
                    let wide = kind >> 4_u32 == 1;
                    let mut steps = [0_u16; 64];
                    for slot in &mut steps {
                        let lead = u16::from(byte()?.unwrap_or(0));
                        *slot = if wide {
                            (lead << 8_u32) | u16::from(byte()?.unwrap_or(0))
                        } else {
                            lead
                        };
                    }
                    if let Some(table) = tables.get_mut(usize::from(kind & 0x0F)) {
                        *table = Some(steps);
                    }
                    left = left.saturating_sub(if wide { 129 } else { 65 });
                }
            }
            // A frame's precision, lines, columns and components, then its first's identifier,
            // sampling and table (B.2.2).
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF if left >= 9 => {
                for _ in 0_u8..8 {
                    if byte()?.is_none() {
                        return Ok(None);
                    }
                }
                first = byte()?;
                left = left.saturating_sub(9);
            }
            _ => {}
        }
        for _ in 0..left {
            if byte()?.is_none() {
                return Ok(None);
            }
        }
    }
    let table = first.and_then(|index| tables.get(usize::from(index)).copied().flatten());
    Ok(table.as_ref().map(quality))
}

/// The quality an image of `data` and `filters` of `objects` and `overlay` is coded at as JPEG.
///
/// `quality`, for data not JPEG or JPX only where its samples are of 8 bits, as `eight` says;
/// else for JPEG or JPX data where `lossy`, [`QUALITY`]; of a JPEG at most its own; none where it
/// stays lossless (ITU-T T.81, B.2.4.1).
///
/// # Errors
///
/// Reading a JPEG's own quality, as [`estimated`]: [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails; other errors leave it unbounded by its own.
pub(super) fn jpeg_quality(
    (objects, overlay): (Objects<'_>, &Overlay),
    (data, filters): (&Data, &[(Vec<u8>, Object)]),
    (quality, eight, lossy): (Option<u8>, bool, bool),
) -> Result<Option<u8>, PdfError> {
    let last = filters.last().map(|filter| filter.0.as_slice());
    let jpeg = last == Some(b"DCTDecode".as_slice());
    let coded = jpeg || last == Some(b"JPXDecode".as_slice());
    let asked = quality.filter(|_level| eight || coded);
    let Some(level) = asked.or_else(|| (lossy && coded).then_some(QUALITY)) else {
        return Ok(None);
    };
    if !jpeg {
        return Ok(Some(level));
    }
    // A JPEG is coded again at no more than its own quality.
    let own = kept(estimated(objects, overlay, data, filters))?.flatten();
    Ok(Some(own.map_or(level, |found| found.min(level))))
}
