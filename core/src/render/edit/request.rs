//! What an edit asks for, checked (ISO 32000-2:2020, 8.6.8, 9.6.2.2).

use crate::drawing::EditTextOptions;
use crate::edit::REPLACE;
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
    /// Whether an operand strict reading may refuse is refused.
    pub readable: bool,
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
        let fonts = fonts(overlay, names, OPERATION)?;
        let number = |value: f64| length(value).ok_or_else(invalid);
        let (left, top) = (number(options.x)?, number(options.y)?);
        let (width, height) = (number(options.width)?, number(options.height)?);
        if options.text.as_deref().is_some_and(is_control) {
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
            readable: false,
            restyled: options.font.is_some(),
            size: options.font_size.map(number).transpose()?,
            text: options.text.clone(),
        })
    }

    /// Checks the fonts `fallback` and the new `text`, where every match has the same, for `overlay`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`] for a font neither added nor standard, else as [`checked`].
    pub(super) fn replacing(
        overlay: &Overlay,
        fallback: &[String],
        text: Option<&str>,
    ) -> Result<Self, PdfError> {
        let fonts = fonts(overlay, fallback.iter(), REPLACE)?;
        checked(text.unwrap_or_default(), REPLACE)?;
        Ok(Self {
            area: [Fixed::default(); 4],
            color: None,
            fonts,
            readable: true,
            restyled: false,
            size: None,
            text: None,
        })
    }
}

/// Checks the new `text` of `operation`.
///
/// # Errors
///
/// [`ErrorCode::NotImplemented`] for text read from the right, [`ErrorCode::InvalidArgument`] for a control character but U+000A.
pub(super) fn checked(text: &str, operation: &'static str) -> Result<(), PdfError> {
    let code = if text.contains(is_backward) {
        ErrorCode::NotImplemented
    } else if is_control(text) {
        ErrorCode::InvalidArgument
    } else {
        return Ok(());
    };
    Err(PdfError::new(code, operation))
}

/// The fonts `names` name, for `operation`.
///
/// # Errors
///
/// As [`Font::named`].
fn fonts<'name>(
    overlay: &Overlay,
    names: impl Iterator<Item = &'name String>,
    operation: &'static str,
) -> Result<Vec<Font>, PdfError> {
    names
        .map(|name| Font::named(overlay, named(name), operation))
        .collect()
}

/// Whether `character` is read from the right (UAX #9).
pub(super) fn is_backward(character: char) -> bool {
    bidi::backward(bidi::class(character))
}

/// Whether `text` holds a control character but U+000A.
fn is_control(text: &str) -> bool {
    text.contains(|own: char| own.is_control() && own != '\n')
}

/// `value` where it may be a length.
fn length(value: f64) -> Option<Fixed> {
    let units = measured(value).filter(|found| *found >= 0)?;
    let bits = quotient(units.checked_mul(1_i128 << 32_u32)?, SCALE)?;
    Some(Fixed::from_bits(saturated(bits)))
}
