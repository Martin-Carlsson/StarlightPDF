//! The cross-reference stream that ends a file with object streams (ISO 32000-2:2020, 7.5.8).

use core::iter;

use crate::PdfError;
use crate::deflate::Deflate;
use crate::writer::{CHUNK, DONE, FLATE, Make, Out, PACKED, highest_first, measure, size, unpack};

/// The entries of the cross-reference stream: type, offset or object stream in `width` bytes,
/// then generation or index in 2 (7.5.8.3).
struct Entries<'slots> {
    /// Deflated.
    flate: bool,
    /// The slots of objects 1 on.
    slots: &'slots [[u8; 5]],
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
        // Object 0 heads the free list (7.5.4).
        for slot in iter::once(None).chain(self.slots.iter().map(|&slot| Some(unpack(slot)))) {
            let (kind, middle, last) = match slot {
                None => (0, 0, 0xFFFF),
                Some(found) if found & PACKED != 0 => {
                    (2, (found & !PACKED).wrapping_shr(8), found & 0xFF)
                }
                Some(found) => (1, found & !DONE, 0),
            };
            piece.push(kind);
            highest_first(&mut piece, middle, self.width);
            highest_first(&mut piece, last, 2);
            if piece.len() >= CHUNK {
                give(&mut piece, deflate.as_mut())?;
            }
        }
        give(&mut piece, deflate.as_mut())?;
        if let Some(found) = deflate.as_mut() {
            found.finish(&mut packed);
            out(&packed)?;
        }
        Ok(())
    }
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
    let count = slots.len().saturating_add(1);
    let most = at.max(size(count));
    let width = usize::try_from(most.checked_ilog2().unwrap_or_default().wrapping_shr(3))
        .unwrap_or_default()
        .saturating_add(1);
    let mut table = Entries {
        flate: true,
        slots,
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
    let mut text = format!("{number} 0 obj\n<< /Type /XRef /Size {count}").into_bytes();
    text.extend_from_slice(entries);
    text.extend_from_slice(
        format!(" /W [1 {width} 2]{filter} /Length {length} >>\nstream\n").as_bytes(),
    );
    out.put(&text)?;
    table.write(&mut |bytes| out.put(bytes))?;
    out.put(format!("\nendstream\nendobj\nstartxref\n{at}\n%%EOF\n").as_bytes())?;
    out.flush()
}
