//! The cross-reference stream that ends a file with object streams, or an update after a stream
//! (ISO 32000-2:2020, 7.5.6, 7.5.8).

use crate::PdfError;
use crate::deflate::Deflate;
use crate::writer::{CHUNK, DONE, FLATE, Make, Out, PACKED, highest_first, measure, size, unpack};

/// The entries of the cross-reference stream: type, offset or object stream in `width` bytes,
/// then generation or index in 2 (7.5.8.3).
struct Entries<'rows> {
    /// Deflated.
    flate: bool,
    /// The entries.
    rows: &'rows Rows<'rows>,
    /// The width of the middle field.
    width: usize,
}

impl Make for Entries<'_> {
    fn write(&self, out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>) -> Result<(), PdfError> {
        let (mut piece, mut packed) = (Vec::with_capacity(CHUNK), Vec::new());
        let mut deflate = self.flate.then(|| Deflate::new(&mut packed));
        let mut give = |gathered: &mut Vec<u8>, packer: Option<&mut Deflate>| {
            let result = match packer {
                Some(found) => {
                    found.write(gathered, &mut packed);
                    let given = out(&packed);
                    packed.clear();
                    given
                }
                None => out(gathered),
            };
            gathered.clear();
            result
        };
        (self.rows)(&mut |[kind, middle, last]| {
            highest_first(&mut piece, kind, 1);
            highest_first(&mut piece, middle, self.width);
            highest_first(&mut piece, last, 2);
            if piece.len() >= CHUNK {
                give(&mut piece, deflate.as_mut())?;
            }
            Ok(())
        })?;
        give(&mut piece, deflate.as_mut())?;
        if let Some(found) = deflate.as_mut() {
            found.finish(&mut packed);
            out(&packed)?;
        }
        Ok(())
    }
}

/// Gives each entry of a cross-reference stream in order to the function it is given: type,
/// offset or object stream, then generation or index (7.5.8.3).
pub(super) type Rows<'rows> =
    dyn Fn(&mut dyn FnMut([u64; 3]) -> Result<(), PdfError>) -> Result<(), PdfError> + 'rows;

/// Writes the cross-reference stream of the `count` entries `rows`, object `number` at `at`, with
/// `Size` `most` and `entries` written after it, then where it starts (7.5.8.2).
///
/// # Errors
///
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the output fails.
pub(super) fn section(
    out: &mut Out<'_>,
    (rows, count): (&Rows<'_>, usize),
    (number, most): (u32, u64),
    entries: &[u8],
    at: u64,
) -> Result<(), PdfError> {
    // A free entry names an object (7.5.8.3).
    let largest = at.max(size(count)).max(most);
    let width = usize::try_from(largest.checked_ilog2().unwrap_or_default().wrapping_shr(3))
        .unwrap_or_default()
        .saturating_add(1);
    let mut table = Entries {
        flate: true,
        rows,
        width,
    };
    let flated = measure(&table)?;
    let raw = size(count.saturating_mul(width.saturating_add(3)));
    // And a space before it.
    table.flate = flated.saturating_add(FLATE).saturating_add(1) < raw;
    let (filter, length) = if table.flate {
        (" /Filter /FlateDecode", flated)
    } else {
        ("", raw)
    };
    let mut text = format!("{number} 0 obj\n<< /Type /XRef /Size {most}").into_bytes();
    text.extend_from_slice(entries);
    text.extend_from_slice(
        format!(" /W [1 {width} 2]{filter} /Length {length} >>\nstream\n").as_bytes(),
    );
    out.put(&text)?;
    table.write(&mut |bytes| out.put(bytes))?;
    out.put(format!("\nendstream\nendobj\nstartxref\n{at}\n%%EOF\n").as_bytes())?;
    out.flush()
}

/// Writes the cross-reference stream, object `number` at `at`, the last of `slots`, with
/// `entries`, the trailer's, written, then where it starts (7.5.8.2).
///
/// # Errors
///
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the output fails.
pub(super) fn write(
    out: &mut Out<'_>,
    slots: &[[u8; 5]],
    number: u32,
    entries: &[u8],
    at: u64,
) -> Result<(), PdfError> {
    let rows = |give: &mut dyn FnMut([u64; 3]) -> Result<(), PdfError>| {
        // Object 0 heads the free list (7.5.4).
        give([0, 0, 0xFFFF])?;
        for &slot in slots {
            let found = unpack(slot);
            give(if found & PACKED == 0 {
                [1, found & !DONE, 0]
            } else {
                [2, (found & !PACKED).wrapping_shr(8), found & 0xFF]
            })?;
        }
        Ok(())
    };
    let count = slots.len().saturating_add(1);
    section(out, (&rows, count), (number, size(count)), entries, at)
}
