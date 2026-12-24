//! Where an inline image's data ends in content (ISO 32000-2:2020, 8.9.7).

use crate::PdfError;
use crate::overlay::{Dictionary, Object};
use crate::pull::Pull;
use crate::stream::Feeder;
use crate::syntax::{Reader, is_regular, is_white_space};

/// Work of a pass over an inline image's data, beside its bytes.
const PASS_WORK: u64 = 16;

/// The bytes after an inline image's `EI` that must look like content.
const PLAUSIBLE: usize = 64;

/// The deviation of an inline image whose data the content ends in.
pub(crate) const UNCLOSED: &str = "an inline image has no EI";

/// The bytes looked ahead.
pub(crate) const WINDOW: usize = 256;

/// An inline image's data as stored, pulled from the content.
pub(crate) struct Data<'reader, 'data> {
    /// Where it ends.
    end: End,
    /// The byte before the next.
    last: u8,
    /// The content.
    reader: &'reader mut Reader<Feeder<'data>>,
    /// Takes work.
    spend: &'reader dyn Fn(u64) -> Result<(), PdfError>,
    /// Records a deviation.
    warn: &'reader dyn Fn(&'static str) -> Result<(), PdfError>,
}

impl<'reader, 'data> Data<'reader, 'data> {
    /// Passes over what is left and `EI`.
    ///
    /// # Errors
    ///
    /// Those of `spend`, `warn` and reading the content: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
    pub(crate) fn close(&mut self) -> Result<(), PdfError> {
        self.drain()?;
        if matches!(self.end, End::Count(_)) {
            loop {
                let ahead = self.reader.lookahead(WINDOW)?;
                let spaces = ahead
                    .iter()
                    .position(|byte| !is_white_space(*byte))
                    .unwrap_or(ahead.len());
                if spaces == 0 {
                    break;
                }
                (self.spend)(PASS_WORK.saturating_add(u64::try_from(spaces).unwrap_or(u64::MAX)))?;
                let mut skipped = [0; WINDOW];
                let _spaces: usize = self
                    .reader
                    .take(skipped.get_mut(..spaces).unwrap_or_default())?;
            }
            if !closes(self.reader.lookahead(3)?) {
                (self.warn)("an inline image's data is not as long as declared")?;
                (self.end, self.last) = (End::Scan, b' ');
                self.drain()?;
            }
        }
        if closes(self.reader.lookahead(3)?) {
            // The look ahead left both in the window.
            let _end: usize = self.reader.take(&mut [0; 2])?;
            return Ok(());
        }
        (self.warn)(UNCLOSED)
    }

    /// Passes over the data left.
    ///
    /// # Errors
    ///
    /// As [`Self::close`].
    fn drain(&mut self) -> Result<(), PdfError> {
        let mut scratch = [0; WINDOW];
        while self.pull(&mut scratch)? > 0 {
            (self.spend)(1)?;
        }
        Ok(())
    }

    /// The data in `reader` ending at `end`, taking work by `spend` and recording deviations by
    /// `warn`.
    pub(crate) fn new(
        end: End,
        reader: &'reader mut Reader<Feeder<'data>>,
        spend: &'reader dyn Fn(u64) -> Result<(), PdfError>,
        warn: &'reader dyn Fn(&'static str) -> Result<(), PdfError>,
    ) -> Self {
        Self {
            end,
            last: b' ',
            reader,
            spend,
            warn,
        }
    }
}

impl Pull for Data<'_, '_> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let mut filled = 0_usize;
        while filled < buf.len() {
            (self.spend)(PASS_WORK)?;
            let most = match self.end {
                End::Count(0) | End::Found => break,
                End::Count(left) => usize::try_from(left).unwrap_or(usize::MAX),
                End::Scan => {
                    let ahead = self.reader.lookahead(WINDOW)?;
                    let Some(from) = ends(self.last, ahead) else {
                        self.end = End::Found;
                        break;
                    };
                    // Up to the next candidate: E after white space or >, then I.
                    let next = (from.max(1)..ahead.len()).find(|&at| {
                        let before = ahead.get(at.saturating_sub(1)).copied().unwrap_or(0);
                        ahead.get(at) == Some(&b'E')
                            && (is_white_space(before) || before == b'>')
                            && ahead
                                .get(at.saturating_add(1))
                                .is_none_or(|byte| *byte == b'I')
                    });
                    let most = next.unwrap_or(ahead.len());
                    // Each byte examined once, the plausible ones after a failed candidate twice.
                    (self.spend)(u64::try_from(most).unwrap_or(u64::MAX))?;
                    most
                }
            };
            let until = filled.saturating_add(most).min(buf.len());
            let out = buf.get_mut(filled..until).unwrap_or_default();
            let count = self.reader.take(out)?;
            if count == 0 {
                break;
            }
            self.last = out
                .get(count.saturating_sub(1))
                .copied()
                .unwrap_or_default();
            if let End::Count(left) = self.end {
                let taken = u64::try_from(count).unwrap_or(u64::MAX);
                self.end = End::Count(left.saturating_sub(taken));
            }
            filled = filled.saturating_add(count);
        }
        Ok(filled)
    }
}

/// Where the data ends.
#[derive(Clone, Copy)]
pub(crate) enum End {
    /// After so many more bytes.
    Count(u64),
    /// Here.
    Found,
    /// Before an `EI` that content follows.
    Scan,
}

/// Passes over the white space after `ID`.
///
/// # Errors
///
/// Those of reading the content: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
pub(crate) fn begin(reader: &mut Reader<Feeder<'_>>) -> Result<(), PdfError> {
    if reader
        .lookahead(1)?
        .first()
        .is_some_and(|byte| is_white_space(*byte))
    {
        let _space: usize = reader.take(&mut [0])?;
    }
    Ok(())
}

/// Whether `ahead` starts with `EI` as a word.
fn closes(ahead: &[u8]) -> bool {
    ahead.starts_with(b"EI") && ahead.get(2).is_none_or(|byte| !is_regular(*byte))
}

/// Where the data ends, `value` giving the entries in full, `count` a number's floor where one
/// and `components` those of the colour space, none without one: as declared, else as counted
/// when unfiltered.
///
/// # Errors
///
/// Those of `value`, `count` and `components`.
pub(crate) fn ending(
    value: &dyn Fn(&[u8]) -> Result<Object, PdfError>,
    count: &dyn Fn(&Object) -> Result<Option<u64>, PdfError>,
    components: &mut dyn FnMut() -> Result<Option<u64>, PdfError>,
) -> Result<End, PdfError> {
    if let Some(declared) = count(&value(b"Length")?)? {
        return Ok(End::Count(declared));
    }
    let filtered = match value(b"Filter")? {
        Object::Null => false,
        Object::Array(items) => !items.is_empty(),
        Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => true,
    };
    if filtered {
        return Ok(End::Scan);
    }
    let width = count(&value(b"Width")?)?;
    let height = count(&value(b"Height")?)?;
    let (found, bits) = if matches!(value(b"ImageMask")?, Object::Boolean(true)) {
        (1, Some(1))
    } else {
        let bits = count(&value(b"BitsPerComponent")?)?;
        let Some(found) = components()? else {
            return Ok(End::Scan);
        };
        (found, bits)
    };
    let total = bits
        .filter(|given| matches!(given, 1 | 2 | 4 | 8 | 16))
        .zip(width)
        .and_then(|(given, columns)| columns.checked_mul(found)?.checked_mul(given))
        .zip(height)
        .and_then(|(row, rows)| row.div_ceil(8).checked_mul(rows));
    Ok(total.map_or(End::Scan, End::Count))
}

/// `None` when an inline image's data ends before `ahead`, `last` being the byte before: an `EI`
/// that content, not more binary data, follows.
///
/// Otherwise where in `ahead` the next end may be: past the byte that failed the content, which
/// fails every `EI` before it too.
fn ends(last: u8, ahead: &[u8]) -> Option<usize> {
    if !scanned_end(last, ahead) {
        return Some(1);
    }
    let after = ahead.get(2..).unwrap_or_default();
    let mut before = b' ';
    for (at, &byte) in after.iter().take(PLAUSIBLE).enumerate() {
        // Strings, comments and the next image's data may hold any byte.
        if byte == b'(' || byte == b'%' || (before == b'B' && byte == b'I') {
            return None;
        }
        if !byte.is_ascii_graphic() && !is_white_space(byte) {
            return Some(at.saturating_add(3));
        }
        before = byte;
    }
    None
}

/// `entries`, each key, and the names of `ColorSpace` and `Filter`, in full.
pub(crate) fn expanded(entries: Dictionary) -> Dictionary {
    entries
        .into_iter()
        .map(|(short, value)| {
            let key = full_key(short);
            let spelled = match key.as_slice() {
                b"ColorSpace" => spelled(value, space_name),
                b"Filter" => spelled(value, filter_name),
                _ => value,
            };
            (key, spelled)
        })
        .collect()
}

/// A filter's name in full.
const fn filter_name(name: &[u8]) -> &[u8] {
    match name {
        b"A85" => b"ASCII85Decode",
        b"AHx" => b"ASCIIHexDecode",
        b"CCF" => b"CCITTFaxDecode",
        b"DCT" => b"DCTDecode",
        b"Fl" => b"FlateDecode",
        b"LZW" => b"LZWDecode",
        b"RL" => b"RunLengthDecode",
        _ => name,
    }
}

/// The key `short` in full.
fn full_key(short: Vec<u8>) -> Vec<u8> {
    let full: &[u8] = match short.as_slice() {
        b"BPC" => b"BitsPerComponent",
        b"CS" => b"ColorSpace",
        b"D" => b"Decode",
        b"DP" => b"DecodeParms",
        b"F" => b"Filter",
        b"H" => b"Height",
        b"I" => b"Interpolate",
        b"IM" => b"ImageMask",
        b"L" => b"Length",
        b"W" => b"Width",
        _ => return short,
    };
    full.to_vec()
}

/// Whether a reader that scans an inline image's data for `EI` ends it at `ahead`, after
/// `before`: white space or `>`, then `EI` as a word.
pub(crate) fn scanned_end(before: u8, ahead: &[u8]) -> bool {
    (is_white_space(before) || before == b'>') && closes(ahead)
}

/// A colour space's name in full.
const fn space_name(name: &[u8]) -> &[u8] {
    match name {
        b"CMYK" => b"DeviceCMYK",
        b"G" => b"DeviceGray",
        b"I" => b"Indexed",
        b"RGB" => b"DeviceRGB",
        _ => name,
    }
}

/// `value` with its names, its own or its items', as `full` spells them.
fn spelled(value: Object, full: fn(&[u8]) -> &[u8]) -> Object {
    let spell = |item: Object| match item {
        Object::Name(name) => Object::Name(full(&name).to_vec()),
        other @ (Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_)) => other,
    };
    if let Object::Array(items) = value {
        Object::Array(items.into_iter().map(spell).collect())
    } else {
        spell(value)
    }
}
