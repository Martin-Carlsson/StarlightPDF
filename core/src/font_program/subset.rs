//! Programs keeping only the glyphs used, each glyph at its number (ISO 32000-2:2020, 9.9).

use alloc::collections::BTreeSet;

use crate::PdfError;
use crate::font_program::cff::subset::Rebuilt;
use crate::font_program::truetype::subset::Tables;
use crate::font_program::{Program, cff, truetype};

/// Gives an empty buffer that a program rebuilt of so many bytes fits in, charged beside its
/// source.
pub(crate) type Room<'room> = dyn Fn(usize) -> Result<Vec<u8>, PdfError> + 'room;

/// The `CFF ` table of an OpenType program, made anew.
struct Compact<'made, 'font>(&'made Rebuilt<'font>);

impl Tables for Compact<'_, '_> {
    fn length(&self, tag: &[u8]) -> Option<usize> {
        (tag == b"CFF ").then(|| self.0.length())
    }

    fn write(&self, _tag: &[u8], out: &mut Vec<u8>) -> Option<()> {
        self.0.write(out)
    }
}

/// The TrueType or CFF `program` keeping the glyphs of `used`, `.notdef` and the parts of
/// those, the others empty, in one buffer `room` gives, `spend` taking the steps finding the
/// parts takes; none for Type 1, when that empties none or takes more than the source, or when it
/// is broken.
pub(crate) fn smaller(
    program: &Program,
    used: &BTreeSet<u32>,
    spend: &dyn Fn(u64) -> Result<(), PdfError>,
    room: &Room<'_>,
) -> Result<Option<Vec<u8>>, PdfError> {
    let bytes = program.bytes.as_slice();
    if program.type1.is_some() {
        return Ok(None);
    }
    match (program.sfnt.as_ref(), program.cff.as_ref()) {
        (Some(_), Some(compact)) => cff::subset::rebuilt(compact, bytes, used, spend)?
            .map_or(Ok(None), |made| {
                truetype::subset::replaced(bytes, &Compact(&made), room)
            }),
        (Some(sfnt), None) => truetype::subset::glyphs(sfnt, bytes, used, spend)?
            .map_or(Ok(None), |made| {
                truetype::subset::replaced(bytes, &made, room)
            }),
        (None, Some(compact)) => {
            let Some(made) = cff::subset::rebuilt(compact, bytes, used, spend)? else {
                return Ok(None);
            };
            let mut out = room(made.length())?;
            Ok(made.write(&mut out).map(|()| out))
        }
        (None, None) => Ok(None),
    }
}
