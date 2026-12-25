//! Programs keeping only the glyphs used, each glyph at its number (ISO 32000-2:2020, 9.9).

use alloc::collections::BTreeSet;

use crate::PdfError;
use crate::font_program::cff::subset::Rebuilt;
use crate::font_program::truetype::subset::Tables;
use crate::font_program::{Kind, Program, cff, truetype};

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

/// Whether the table of a tag, of a program in an sfnt, stays beside those of its glyphs.
pub(crate) type Keeps<'keeping> = dyn Fn(&[u8]) -> bool + 'keeping;

/// Gives an empty buffer that a program rebuilt of so many bytes fits in, charged beside its
/// source.
pub(crate) type Room<'room> = dyn Fn(usize) -> Result<Vec<u8>, PdfError> + 'room;

/// Whether [`smaller`] can make a subset of the sfnt `program` of any glyphs whose outlines are
/// sound, `spend` taking the steps finding the parts of `.notdef` takes.
///
/// # Errors
///
/// What `spend` fails with.
pub(crate) fn is_separable(
    program: &Program,
    spend: &dyn Fn(u64) -> Result<(), PdfError>,
) -> Result<bool, PdfError> {
    let bytes = program.bytes.as_slice();
    Ok(match program.kind {
        Kind::Sfnt(_, Some(ref compact)) => cff::subset::is_separable(compact, bytes),
        Kind::Sfnt(ref sfnt, None) => {
            truetype::subset::closure(sfnt, bytes, &BTreeSet::new(), spend)?.is_some()
        }
        Kind::Cff(_) | Kind::Type1(_) => false,
    })
}

/// The bytes [`smaller`] gives for an sfnt that `grows`; none where it gives none.
///
/// # Errors
///
/// What `spend` fails with.
pub(crate) fn measured(
    program: &Program,
    used: &BTreeSet<u32>,
    keeps: &Keeps<'_>,
    spend: &dyn Fn(u64) -> Result<(), PdfError>,
) -> Result<Option<usize>, PdfError> {
    let bytes = program.bytes.as_slice();
    Ok(match program.kind {
        Kind::Sfnt(_, Some(ref compact)) => {
            cff::subset::rebuilt(compact, bytes, (used, true), spend)?
                .and_then(|made| truetype::subset::length(bytes, &Compact(&made), (keeps, true)))
        }
        Kind::Sfnt(ref sfnt, None) => truetype::subset::glyphs(sfnt, bytes, used, spend)?
            .and_then(|made| truetype::subset::length(bytes, &made, (keeps, true))),
        Kind::Cff(_) | Kind::Type1(_) => None,
    })
}

/// The TrueType or CFF `program` keeping the glyphs of `used`, `.notdef` and the parts of
/// those, the others empty, in one buffer `room` gives, `spend` taking the steps finding the parts
/// takes.
///
/// Of an sfnt's other tables it keeps those `keeps` is true of.
///
/// None for Type 1, when that empties none or takes more than the source, unless it `grows`, or when
/// it is broken.
///
/// # Errors
///
/// What `spend` or `room` fails with: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) once the work runs out or past the room, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn smaller(
    program: &Program,
    used: &BTreeSet<u32>,
    (keeps, grows): (&Keeps<'_>, bool),
    (spend, room): (&dyn Fn(u64) -> Result<(), PdfError>, &Room<'_>),
) -> Result<Option<Vec<u8>>, PdfError> {
    let bytes = program.bytes.as_slice();
    match program.kind {
        Kind::Sfnt(_, Some(ref compact)) => {
            cff::subset::rebuilt(compact, bytes, (used, grows), spend)?.map_or(Ok(None), |made| {
                truetype::subset::replaced(bytes, (&Compact(&made), keeps, grows), room)
            })
        }
        Kind::Sfnt(ref sfnt, None) => truetype::subset::glyphs(sfnt, bytes, used, spend)?
            .map_or(Ok(None), |made| {
                truetype::subset::replaced(bytes, (&made, keeps, grows), room)
            }),
        Kind::Cff(ref compact) => {
            let Some(made) = cff::subset::rebuilt(compact, bytes, (used, grows), spend)? else {
                return Ok(None);
            };
            let mut out = room(made.length())?;
            Ok(made.write(&mut out).map(|()| out))
        }
        Kind::Type1(_) => Ok(None),
    }
}
