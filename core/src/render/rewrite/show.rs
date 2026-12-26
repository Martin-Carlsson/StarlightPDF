//! What an operator that shows text becomes (ISO 32000-2:2020, 9.4.3, 9.4.4).

use crate::render::fixed::Fixed;
use crate::render::rewrite::number;
use crate::render::text::Settings;
use crate::render::text::font::{Code, THOUSAND};
use crate::syntax::write_string;

/// Fraction digits of a gap: a glyph is a thousand units wide, so more show nowhere, but tell which
/// widths were added up.
pub(crate) const DIGITS: u32 = 3;

/// Fraction digits of a gap that moves nothing after it by what a render shows.
pub(crate) const EXACT: u32 = 10;

/// What shows text: the strings and moves of `TJ` arrays, and what is between arrays.
pub(crate) enum Piece {
    /// Operators.
    Between(String),
    /// A move back, in thousandths of the size.
    Move(Fixed),
    /// Codes shown.
    Shown(Vec<u8>),
}

/// The move back, in thousandths of `size`, as far as `code` of a font of `divisor` units per
/// glyph space unit and `spacing` go; none where none goes as far (9.4.3, 9.4.4).
pub(crate) fn backward(code: &Code, size: Fixed, divisor: Fixed, spacing: Fixed) -> Option<Fixed> {
    let span = code
        .advance
        .times(size)
        .over(divisor)
        .unwrap_or_default()
        .plus(spacing);
    if span == Fixed::default() {
        return Some(span);
    }
    let thousandths = span.times(THOUSAND).over(size);
    thousandths.map(|found| Fixed::default().minus(found))
}

/// What `code` moves on beside its advance in `settings` (9.3.2, 9.3.3).
pub(crate) const fn spacing(settings: &Settings, code: &Code) -> Fixed {
    if code.spaced {
        settings.character.plus(settings.word)
    } else {
        settings.character
    }
}

/// `out`, then `pieces` as `TJ` arrays, moves next to each other added up and written to `digits`
/// fraction digits, and what is between.
pub(crate) fn written(mut out: String, pieces: &[Piece], digits: u32) -> String {
    let start = out.len();
    let mut within = false;
    let mut rest = pieces.iter().peekable();
    while let Some(piece) = rest.next() {
        let between = matches!(*piece, Piece::Between(_));
        if within && between {
            out.push_str("] TJ");
        }
        if out.len() > start {
            out.push(' ');
        }
        if !within && !between {
            out.push('[');
        }
        within = !between;
        match *piece {
            Piece::Between(ref text) => out.push_str(text),
            Piece::Move(moved) => {
                let mut total = moved;
                while let Some(&Piece::Move(more)) =
                    rest.next_if(|next| matches!(**next, Piece::Move(_)))
                {
                    total = total.plus(more);
                }
                number::rounded(&mut out, total, digits);
            }
            Piece::Shown(ref bytes) => write_string(&mut out, bytes),
        }
    }
    if within {
        out.push_str("] TJ");
    }
    out
}
