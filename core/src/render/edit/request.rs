//! What an edit asks for, checked (ISO 32000-2:2020, 8.6.8, 9.6.2.2).

use crate::drawing::EditTextOptions;
use crate::overlay::Overlay;
use crate::page::display::SCALE;
use crate::page::path::{coloured, is_gradient, measured};
use crate::page::text::{Font, named};
use crate::render::bidi;
use crate::render::edit::OPERATION;
use crate::render::fixed::{Fixed, quotient, saturated};
use crate::{ErrorCode, PdfError};

/// What an edit asks for.
pub(super) struct Request {
    /// The box as displayed: left, top, right and bottom.
    pub area: [Fixed; 4],
    /// The operators that set the new color, to fill and to stroke.
    pub color: Option<[String; 2]>,
    /// The fonts new characters are drawn in, each for those the ones before lack.
    pub fonts: Vec<Font>,
    /// Whether all of the box's text is written anew in `fonts`; else first in its own.
    pub restyled: bool,
    /// The new size, as displayed.
    pub size: Option<Fixed>,
    /// The new text.
    pub text: Option<String>,
}

impl Request {
    /// Checks `options` for a page of `overlay`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`] for text read from the right, a gradient or a font neither added nor standard, [`ErrorCode::InvalidArgument`] for a number negative, too large or not finite, a control character but U+000A or a color that does not parse.
    pub(super) fn new(overlay: &Overlay, options: &EditTextOptions) -> Result<Self, PdfError> {
        let invalid = || PdfError::new(ErrorCode::InvalidArgument, OPERATION);
        let backward = |given: &String| given.chars().any(is_backward);
        if options.text.as_ref().is_some_and(backward)
            || options.color.as_deref().is_some_and(is_gradient)
        {
            return Err(PdfError::new(ErrorCode::NotImplemented, OPERATION));
        }
        let names = options.font.iter().chain(&options.fallback);
        let fonts = names
            .map(|name| Font::named(overlay, named(name), OPERATION))
            .collect::<Result<Vec<_>, _>>()?;
        let number = |value: f64| length(value).ok_or_else(invalid);
        let (left, top) = (number(options.x)?, number(options.y)?);
        let (width, height) = (number(options.width)?, number(options.height)?);
        let control = |given: &String| given.contains(|own: char| own.is_control() && own != '\n');
        if options.text.as_ref().is_some_and(control) {
            return Err(invalid());
        }
        let color = match options.color.as_deref() {
            Some(given) => {
                // The default, written out.
                let paint = if given.is_empty() { "#000000" } else { given };
                let [fill, stroke] = [["rg", "k"], ["RG", "K"]].map(|set| coloured(paint, set));
                Some([fill.ok_or_else(invalid)?, stroke.ok_or_else(invalid)?])
            }
            None => None,
        };
        Ok(Self {
            area: [left, top, left.plus(width), top.plus(height)],
            color,
            fonts,
            restyled: options.font.is_some(),
            size: options.font_size.map(number).transpose()?,
            text: options.text.clone(),
        })
    }
}

/// Whether `character` is read from the right (UAX #9).
pub(super) fn is_backward(character: char) -> bool {
    bidi::backward(bidi::class(character))
}

/// `value` where it may be a length.
fn length(value: f64) -> Option<Fixed> {
    let units = measured(value).filter(|found| *found >= 0)?;
    let bits = quotient(units.checked_mul(1_i128 << 32_u32)?, SCALE)?;
    Some(Fixed::from_bits(saturated(bits)))
}
