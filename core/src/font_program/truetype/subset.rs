//! A TrueType program whose glyphs not used are emptied, each glyph keeping its number
//! (ISO/IEC 14496-22, 5.2, 5.3.3, 5.3.4).

use alloc::collections::BTreeSet;

use crate::PdfError;
use crate::font_program::subset::{Keeps, Room};
use crate::font_program::truetype::{Font, arguments, scaling};
use crate::font_program::{GLYPH_WORK, field, put, short, size};

/// Where `head` holds `checkSumAdjustment`.
const ADJUSTMENT: usize = 8;

/// What a whole font's checksum and its adjustment add to (ISO/IEC 14496-22, 5.7.1).
const BALANCE: u32 = 0xB1B0_AFBA;

/// The bytes of the table directory before its records (5.2).
const HEADER: usize = 12;

/// The bytes of a table record (5.2).
const RECORD: usize = 16;

/// `glyf` and `loca` keeping some glyphs, the others empty.
pub(crate) struct Glyphs<'font> {
    /// The program's bytes.
    bytes: &'font [u8],
    /// The program.
    font: &'font Font,
    /// Whether each glyph is kept.
    kept: Vec<bool>,
    /// The bytes `glyf` and `loca` take.
    lengths: [usize; 2],
}

impl Tables for Glyphs<'_> {
    fn length(&self, tag: &[u8]) -> Option<usize> {
        let [glyf, loca] = self.lengths;
        match tag {
            b"glyf" => Some(glyf),
            b"loca" => Some(loca),
            _ => None,
        }
    }

    fn write(&self, tag: &[u8], out: &mut Vec<u8>) -> Option<()> {
        let tables = if tag == b"loca" {
            (None, Some(out))
        } else {
            (Some(out), None)
        };
        laid(self.font, self.bytes, &self.kept, tables).map(|_length| ())
    }
}

/// A table of a record: the source's, or made anew of a length.
enum Part<'source> {
    /// The source's bytes.
    Kept(&'source [u8]),
    /// Made anew.
    Made(usize),
}

impl Part<'_> {
    /// The bytes it takes.
    const fn length(&self) -> usize {
        match *self {
            Self::Kept(data) => data.len(),
            Self::Made(length) => length,
        }
    }
}

/// Tables made anew, of lengths known before they are written.
pub(crate) trait Tables {
    /// The bytes the table of `tag` made anew takes; none for one kept.
    fn length(&self, tag: &[u8]) -> Option<usize>;

    /// Appends the table of `tag` to `out`; none when it is broken.
    fn write(&self, tag: &[u8], out: &mut Vec<u8>) -> Option<()>;
}

/// The sum of `data`'s 32-bit words (5.2).
fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0, |sum: u32, word| {
        let padded = word.iter().chain([0; 3].iter()).take(4);
        let value = padded.fold(0_u32, |value, byte| {
            value.wrapping_shl(8) | u32::from(*byte)
        });
        sum.wrapping_add(value)
    })
}

/// The glyphs to keep: those of `used`, glyph 0 and the components of those, `spend` taking
/// the steps reading the components takes; none when one is broken.
///
/// # Errors
///
/// What `spend` fails with: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) once the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn closure(
    font: &Font,
    bytes: &[u8],
    used: &BTreeSet<u32>,
    spend: &dyn Fn(u64) -> Result<(), PdfError>,
) -> Result<Option<Vec<bool>>, PdfError> {
    let mut kept = vec![false; usize::from(font.count)];
    let mut pending = Vec::new();
    for glyph in used.iter().copied().chain([0]) {
        met((&mut kept, &mut pending), glyph);
    }
    while let Some(glyph) = pending.pop() {
        let Some(data) = font.data(bytes, glyph) else {
            return Ok(None);
        };
        if data.is_empty() {
            continue;
        }
        let Some(contours) = short(data, 0) else {
            return Ok(None);
        };
        if contours.cast_signed() >= 0 {
            continue;
        }
        // A composite's records (5.3.4).
        let mut at = 10_usize;
        loop {
            spend(GLYPH_WORK)?;
            let Some((component, flags, after)) = record(data, at) else {
                return Ok(None);
            };
            met((&mut kept, &mut pending), component);
            if flags & 0x20 == 0 {
                break;
            }
            at = after;
        }
    }
    Ok(Some(kept))
}

/// `glyf` and `loca` keeping the glyphs of `used`, glyph 0 and the components of those, the
/// others empty, `spend` taking the steps finding the components takes.
///
/// None when that empties none, a glyph is broken or the glyphs kept, which may share bytes, take
/// more than `glyf`.
///
/// # Errors
///
/// What `spend` fails with: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) once the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn glyphs<'font>(
    font: &'font Font,
    bytes: &'font [u8],
    used: &BTreeSet<u32>,
    spend: &dyn Fn(u64) -> Result<(), PdfError>,
) -> Result<Option<Glyphs<'font>>, PdfError> {
    let Some(kept) =
        closure(font, bytes, used, spend)?.filter(|kept| !kept.iter().all(|keep| *keep))
    else {
        return Ok(None);
    };
    let width = if font.long { 4 } else { 2 };
    Ok(laid(font, bytes, &kept, (None, None)).and_then(|glyf| {
        let loca = kept.len().checked_add(1)?.checked_mul(width)?;
        Some(Glyphs {
            bytes,
            font,
            kept,
            lengths: [glyf, loca],
        })
    }))
}

/// Appends `glyf` keeping the glyphs `kept`, the others empty, to the first of `tables` and its
/// `loca` to the second, where given; the bytes that `glyf` takes.
///
/// None when a glyph is broken or those kept take more than `glyf`.
fn laid(
    font: &Font,
    bytes: &[u8],
    kept: &[bool],
    (mut glyf, mut loca): (Option<&mut Vec<u8>>, Option<&mut Vec<u8>>),
) -> Option<usize> {
    let most = font
        .glyf
        .and_then(|span| span.of(bytes))
        .map_or(0, <[u8]>::len);
    let (width, scale) = if font.long { (4, 1) } else { (2, 2) };
    let mut length = 0_usize;
    for (glyph, keep) in (0_u32..).zip(kept) {
        if let Some(offsets) = loca.as_deref_mut() {
            put(offsets, length.checked_div(scale)?, width)?;
        }
        if *keep {
            let data = font.data(bytes, glyph)?;
            length = length.checked_add(data.len())?;
            if length > most {
                return None;
            }
            if let Some(table) = glyf.as_deref_mut() {
                table.extend_from_slice(data);
            }
            // Short offsets count words.
            if !font.long && length & 1 != 0 {
                length = length.checked_add(1)?;
                if let Some(table) = glyf.as_deref_mut() {
                    table.push(0);
                }
            }
        }
    }
    if let Some(offsets) = loca {
        put(offsets, length.checked_div(scale)?, width)?;
    }
    Some(length)
}

/// The bytes the sfnt `bytes` takes with the tables `made` makes in place of those of their tags
/// and the others `keeps` is true of, each aligned.
///
/// None when it is broken or would take more than `bytes`, unless it `grows`.
pub(crate) fn length(
    bytes: &[u8],
    made: &dyn Tables,
    (keeps, grows): (&Keeps<'_>, bool),
) -> Option<usize> {
    let records = records(bytes, made, keeps)?;
    let mut end = records.len().checked_mul(RECORD)?.checked_add(HEADER)?;
    for index in records {
        let (_, part) = table(bytes, made, index)?;
        // Records may share bytes, which apart take more.
        end = end.checked_add(part.length())?.checked_add(3)? & !3;
        if end > bytes.len() && !grows {
            return None;
        }
    }
    Some(end)
}

/// Marks `glyph` kept and to be read where it is not yet.
fn met((kept, pending): (&mut [bool], &mut Vec<u32>), glyph: u32) {
    if let Some(slot) = kept.get_mut(size(glyph)).filter(|slot| !**slot) {
        *slot = true;
        pending.push(glyph);
    }
}

/// Writes `value` over the four bytes at `at` of `out`, highest first.
fn overwrite(out: &mut [u8], at: usize, value: u32) -> Option<()> {
    let mut word = Vec::with_capacity(4);
    put(&mut word, size(value), 4)?;
    out.get_mut(at..at.checked_add(4)?)?.copy_from_slice(&word);
    Some(())
}

/// The component, flags and end of the composite record at `at` of `data` (5.3.4).
fn record(data: &[u8], at: usize) -> Option<(u32, u16, usize)> {
    let flags = short(data, at)?;
    let component = u32::from(short(data, at.checked_add(2)?)?);
    let (_, after) = arguments(data, at.checked_add(4)?, flags)?;
    Some((component, flags, scaling(data, after, flags)?.1))
}

/// The records of the sfnt `bytes` of the tables `made` makes or `keeps` is true of.
fn records(bytes: &[u8], made: &dyn Tables, keeps: &Keeps<'_>) -> Option<Vec<usize>> {
    let mut records = Vec::new();
    for index in 0..usize::from(short(bytes, 4)?) {
        let at = index.checked_mul(RECORD)?.checked_add(HEADER)?;
        let tag = bytes.get(at..at.checked_add(4)?)?;
        if keeps(tag) || made.length(tag).is_some() {
            records.push(index);
        }
    }
    Some(records)
}

/// The sfnt `bytes` with the tables `made` makes in place of those of their tags and the others
/// `keeps` is true of, each aligned and summed again, in one buffer `room` gives.
///
/// None when it is broken or would take more than `bytes`, unless it `grows`.
///
/// # Errors
///
/// What `room` fails with: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past the room, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn replaced(
    bytes: &[u8],
    (made, keeps, grows): (&dyn Tables, &Keeps<'_>, bool),
    room: &Room<'_>,
) -> Result<Option<Vec<u8>>, PdfError> {
    let Some(total) = length(bytes, made, (keeps, grows)) else {
        return Ok(None);
    };
    let mut out = room(total)?;
    Ok(written(bytes, (made, keeps), &mut out).map(|()| out))
}

/// The tag and table of the record `index` of the sfnt `bytes`, made anew where `made` makes it.
fn table<'source>(
    bytes: &'source [u8],
    made: &dyn Tables,
    index: usize,
) -> Option<(&'source [u8], Part<'source>)> {
    let at = index.checked_mul(RECORD)?.checked_add(HEADER)?;
    let tag = bytes.get(at..at.checked_add(4)?)?;
    if let Some(length) = made.length(tag) {
        return Some((tag, Part::Made(length)));
    }
    let first = size(field(bytes, at.checked_add(8)?, 4)?);
    let length = size(field(bytes, at.checked_add(12)?, 4)?);
    Some((
        tag,
        Part::Kept(bytes.get(first..first.checked_add(length)?)?),
    ))
}

/// Writes in the empty `out` the sfnt `bytes` with the tables `made` makes in place of those of
/// their tags and the others `keeps` is true of, each aligned and summed again; none when it is
/// broken.
fn written(
    bytes: &[u8],
    (made, keeps): (&dyn Tables, &Keeps<'_>),
    out: &mut Vec<u8>,
) -> Option<()> {
    let records = records(bytes, made, keeps)?;
    let count = records.len();
    let mut offset = count.checked_mul(RECORD)?.checked_add(HEADER)?;
    out.extend_from_slice(bytes.get(..HEADER)?);
    if count != usize::from(short(bytes, 4)?) {
        // The count, and what a binary search of the records needs.
        let step = count.checked_ilog2()?;
        let range = RECORD.checked_shl(step)?;
        out.truncate(4);
        for value in [count, range, usize::try_from(step).ok()?] {
            put(out, value, 2)?;
        }
        put(out, count.checked_mul(RECORD)?.checked_sub(range)?, 2)?;
    }
    // Their checksums are summed once their tables are written.
    for &index in &records {
        let (tag, part) = table(bytes, made, index)?;
        out.extend_from_slice(tag);
        for value in [0, offset, part.length()] {
            put(out, value, 4)?;
        }
        offset = offset.checked_add(part.length())?.checked_add(3)? & !3;
    }
    let mut head = None;
    for (place, index) in records.into_iter().enumerate() {
        let (tag, part) = table(bytes, made, index)?;
        let start = out.len();
        match part {
            Part::Kept(data) => out.extend_from_slice(data),
            Part::Made(length) => {
                made.write(tag, out)?;
                if out.len() != start.checked_add(length)? {
                    return None;
                }
            }
        }
        if tag == b"head" {
            let adjustment = start.checked_add(ADJUSTMENT)?;
            out.get_mut(adjustment..adjustment.checked_add(4)?)?.fill(0);
            head = Some(adjustment);
        }
        out.resize(out.len().checked_add(3)? & !3, 0);
        let sum = checksum(out.get(start..)?);
        let record = place.checked_mul(RECORD)?.checked_add(HEADER)?;
        overwrite(out, record.checked_add(4)?, sum)?;
    }
    if let Some(at) = head {
        let balanced = BALANCE.wrapping_sub(checksum(out));
        overwrite(out, at, balanced)?;
    }
    Some(())
}
