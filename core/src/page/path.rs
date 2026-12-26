//! Drawing SVG path data on a page (SVG 2, 9; ISO 32000-2:2020, 8.4.3, 8.5).

mod arc;
pub(crate) mod data;

use super::Page;
use super::append::{append, opacity};
use super::display::{SCALE, decimal, fixed};
use crate::annotations::colour;
use crate::drawing::{DrawPathOptions, FillRule};
use crate::{ErrorCode, PdfError};

/// The most dash lengths a render reads.
const DASHES: usize = 64;

/// The operation errors name.
const DRAW: &str = "Page::draw_path";

/// The farthest a coordinate or length goes: 1,000,000 points, over which an arc stays within
/// 0.01 point of its ellipse.
pub(super) const FARTHEST: i128 = 1_000_000 * SCALE;

/// A dash length under this, a millionth of a point, counts as 0: a reader may round it to that.
const LEAST_DASH: i128 = 1_000_000;

/// The operators that set the colour `paint`, by its components `names`, RGB and CMYK; none for
/// an empty one (ISO 32000-2:2020, 8.6.8).
pub(crate) fn coloured(paint: &str, names: [&str; 2]) -> Option<String> {
    let mut out = String::new();
    if paint.is_empty() {
        return Some(out);
    }
    let components = colour(paint)?;
    for &component in &components {
        out.push_str(&decimal(component));
        out.push(' ');
    }
    let [rgb, cmyk] = names;
    out.push_str(if components.len() == 3 { rgb } else { cmyk });
    out.push('\n');
    Some(out)
}

/// Draws on `page` as `options` say.
///
/// # Errors
///
/// [`ErrorCode::NotImplemented`] for a gradient or `pattern`, [`ErrorCode::InvalidArgument`] for an option [`operators`] refuses or an opacity outside 0 to 1, else as [`append`].
pub(super) fn draw(page: &Page, options: &DrawPathOptions) -> Result<(), PdfError> {
    if !options.pattern.is_empty() || is_gradient(&options.fill) || is_gradient(&options.stroke) {
        return Err(PdfError::new(ErrorCode::NotImplemented, DRAW));
    }
    let shown = opacity(options.opacity, DRAW)?;
    let body = operators(options).ok_or_else(|| PdfError::new(ErrorCode::InvalidArgument, DRAW))?;
    append(
        page,
        DRAW,
        (shown, options.blend_mode),
        (&body, &[]),
        (&[], &|_edits| Ok(())),
        None,
    )
}

/// Whether `paint` is a gradient.
pub(crate) fn is_gradient(paint: &str) -> bool {
    paint.starts_with("linear-gradient(") || paint.starts_with("radial-gradient(")
}

/// `value` in fixed point; `None` past [`FARTHEST`] or not finite.
pub(crate) fn measured(value: f64) -> Option<i128> {
    fixed(value).filter(|units| units.saturating_abs() <= FARTHEST)
}

/// The operators that draw as `options` say; `None` for path data or a colour that does not
/// parse, an empty path, neither paint, or a number negative, past [`FARTHEST`] or not finite.
fn operators(options: &DrawPathOptions) -> Option<String> {
    let length = |value: f64| measured(value).filter(|units| *units >= 0);
    let painting = match (
        options.fill.is_empty(),
        options.stroke.is_empty(),
        options.fill_rule,
    ) {
        (true, true, _) => return None,
        (true, false, _) => "S",
        (false, true, FillRule::NonZero) => "f",
        (false, true, FillRule::EvenOdd) => "f*",
        (false, false, FillRule::NonZero) => "B",
        (false, false, FillRule::EvenOdd) => "B*",
    };
    if options.dash.len() > DASHES || options.pattern_size.is_some_and(|size| !size.is_finite()) {
        return None;
    }
    let mut out = String::new();
    if !options.clip.is_empty() {
        out.push_str(&data::operators(&options.clip)?);
        out.push_str("W n\n");
    }
    out.push_str(&coloured(&options.fill, ["rg", "k"])?);
    out.push_str(&coloured(&options.stroke, ["RG", "K"])?);
    if let Some(width) = options.stroke_width {
        out.push_str(&decimal(length(width)?));
        out.push_str(" w\n");
    }
    let dash = options
        .dash
        .iter()
        .map(|&entry| length(entry))
        .collect::<Option<Vec<i128>>>()?;
    if dash.iter().any(|entry| *entry >= LEAST_DASH) {
        let entries: Vec<String> = dash.into_iter().map(decimal).collect();
        out.push('[');
        out.push_str(&entries.join(" "));
        out.push_str("] 0 d\n");
    }
    out.push_str(&data::operators(&options.path)?);
    out.push_str(painting);
    Some(out)
}
