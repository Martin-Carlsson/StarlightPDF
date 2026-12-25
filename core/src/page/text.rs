//! Drawing text in the standard Latin fonts on a page (ISO 32000-2:2020, 9.3, 9.4, 9.6.2.2).

use stringprep::tables::bidi_r_or_al;

use super::Page;
use super::append::{Resource, Stamp, append, opacity};
use super::display::decimal;
use super::path::{FARTHEST, coloured, is_gradient, measured};
use crate::drawing::{Align, BlendMode, DrawTextOptions, TextDirection};
use crate::font_program::Program;
use crate::font_program::encoding::{Base, ansi_code};
use crate::font_program::script;
use crate::overlay::Object;
use crate::render::latin;
use crate::syntax::write_string;
use crate::{ErrorCode, PdfError};

/// The operation errors name.
const DRAW: &str = "Page::draw_text";

/// The units of an advance in an em: a thousand, with 16 fraction bits.
const EM: i128 = 1000 << 16;

/// The code of a line feed.
const FEED: u8 = b'\n';

/// The most bytes of a string shown, as some readers take no more (PDF Reference 1.7, Appendix C).
const SHOWN: usize = 0x7FFF;

/// The code of a space.
const SPACE: u8 = b' ';

/// Where text goes, in fixed point.
struct Layout {
    /// The first baseline.
    baseline: i128,
    /// Between baselines.
    leading: i128,
    /// The left edge.
    left: i128,
    /// The font size.
    size: i128,
    /// The width to wrap in.
    width: Option<i128>,
}

/// A line.
struct Line<'text> {
    /// Its character codes.
    codes: &'text [u8],
    /// Its width, [`EM`] units an em.
    units: i128,
    /// Whether it ends for want of room.
    wrapped: bool,
}

/// What lays text out in a face.
struct Metrics {
    /// Each code's advance, [`EM`] units an em.
    advances: Vec<Option<i64>>,
    /// The bottom of its `FontBBox`, in the same units.
    bottom: i128,
    /// The top of its `FontBBox`, in the same units.
    top: i128,
}

impl Metrics {
    /// The advance of `code`.
    fn advance(&self, code: u8) -> Option<i64> {
        self.advances.get(usize::from(code)).copied().flatten()
    }

    /// The codes of `text` in `WinAnsiEncoding`, and its line feeds; none for another character or one [`script::refused`].
    fn codes(&self, text: &str) -> Option<Vec<u8>> {
        text.chars()
            .map(|character| {
                if character == '\n' {
                    return Some(FEED);
                }
                ansi_code(character)
                    .filter(|code| !script::refused(character) && self.advance(*code).is_some())
            })
            .collect()
    }

    /// Those of the bundled face `bytes`.
    fn of(bytes: &[u8]) -> Option<Self> {
        let program = Program::parse(bytes.to_vec(), None, &mut 0).ok()?;
        let advance = |code| {
            let glyph = program.named(Base::WinAnsi.glyph_name(code)?)?;
            program.advance(glyph).ok().map(|found| found.0)
        };
        let [_, bottom, _, top] = program.bbox()?;
        Some(Self {
            advances: (0..=u8::MAX).map(advance).collect(),
            bottom: i128::from(bottom >> 16_u32),
            top: i128::from(top >> 16_u32),
        })
    }

    /// The width of `codes`.
    fn units(&self, codes: &[u8]) -> i128 {
        codes
            .iter()
            .filter_map(|code| self.advance(*code))
            .fold(0, |sum, advance| sum.saturating_add(advance.into()))
    }

    /// Appends to `lines` those of `paragraph`, broken at the last space that fits in `limit`, or
    /// the first after a wider word.
    fn wrap<'text>(&self, paragraph: &'text [u8], limit: i128, lines: &mut Vec<Line<'text>>) {
        let space = self.units(&[SPACE]);
        let (mut from, mut to, mut units) = (0_usize, 0_usize, 0_i128);
        let line = |start, end, width, wrapped| Line {
            codes: paragraph.get(start..end).unwrap_or_default(),
            units: width,
            wrapped,
        };
        for (at, word) in paragraph.split(|code| *code == SPACE).enumerate() {
            let own = self.units(word);
            let grown = units.saturating_add(space).saturating_add(own);
            let next = to.saturating_add(usize::from(at > 0));
            if at == 0 {
                units = own;
            } else if grown <= limit {
                units = grown;
            } else {
                lines.push(line(from, to, units, true));
                (from, units) = (next, own);
            }
            to = next.saturating_add(word.len());
        }
        lines.push(line(from, to, units, false));
    }
}

/// How text is written, checked.
pub(super) struct Writer {
    /// How its lines align.
    align: Align,
    /// The operators that set its colour.
    colour: String,
    /// The font's name.
    font: String,
    /// Where it goes.
    layout: Layout,
    /// What lays it out.
    metrics: Metrics,
    /// Its opacity.
    opacity: f64,
    /// The operation errors name.
    operation: &'static str,
}

impl Writer {
    /// Writes on `page` the `lines` [`Self::lines`] gave, as `stamp` says where given.
    ///
    /// # Errors
    ///
    /// As [`append`].
    pub(super) fn append(
        &self,
        page: &Page,
        lines: &str,
        stamp: Option<Stamp<'_, '_>>,
    ) -> Result<(), PdfError> {
        let entries = [
            ("Type", "Font"),
            ("Subtype", "Type1"),
            ("BaseFont", self.font.as_str()),
            ("Encoding", "WinAnsiEncoding"),
        ];
        let dictionary = || {
            let own = entries.map(|(key, value)| (key.into(), Object::Name(value.into())));
            page.overlay
                .add(Object::Dictionary(own.into()), self.operation)
                .map(Object::Reference)
        };
        // Draws share a font: a render's work limit ends at some 700.
        let same = |object: &Object| {
            matches!(*object, Object::Dictionary(ref held) if held.len() == entries.len())
                && entries.iter().all(|&(key, value)| {
                    matches!(object.get(key.as_bytes()), Some(Object::Name(name)) if name == value.as_bytes())
                })
        };
        append(
            page,
            self.operation,
            (self.opacity, BlendMode::Normal),
            (
                &format!("{}BT /", self.colour),
                &format!(" {} Tf\n{lines}ET", decimal(self.layout.size)),
            ),
            Some(&Resource {
                category: b"Font",
                count: 1,
                make: &dictionary,
                prefix: "F",
                same: Some(&same),
            }),
            stamp,
        )
    }

    /// The operators that show the lines of `text`, and the width and height of its characters'
    /// boxes, where its first and last lines have any.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`] for a character `WinAnsiEncoding` lacks, [`ErrorCode::InvalidArgument`] where a line starts past [`FARTHEST`].
    pub(super) fn lines(&self, text: &str) -> Result<(String, [i128; 2]), PdfError> {
        let codes = self
            .metrics
            .codes(text)
            .ok_or_else(|| PdfError::new(ErrorCode::Unsupported, self.operation))?;
        shown_lines(&self.metrics, &codes, &self.layout, self.align)
            .ok_or_else(|| PdfError::new(ErrorCode::InvalidArgument, self.operation))
    }

    /// Checks `options`, their text only for its direction, for `operation`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`] for a font other than the twelve standard Latin ones, `fallback`, a gradient or text not left to right, [`ErrorCode::InvalidArgument`] for a colour that does not parse, an opacity outside 0 to 1, or a number negative, too large or not finite.
    pub(super) fn new(
        options: &DrawTextOptions,
        operation: &'static str,
    ) -> Result<Self, PdfError> {
        let refused = |code| move || PdfError::new(code, operation);
        let font = if options.font.is_empty() {
            "Helvetica"
        } else {
            &options.font
        };
        let leftward = match options.direction {
            TextDirection::Auto => options.text.contains(bidi_r_or_al),
            TextDirection::LeftToRight => false,
            TextDirection::RightToLeft | TextDirection::Vertical => true,
        };
        let face = latin(font.as_bytes())
            .filter(|_face| {
                !leftward && options.fallback.is_empty() && !is_gradient(&options.color)
            })
            .ok_or_else(refused(ErrorCode::NotImplemented))?;
        let shown = opacity(options.opacity, operation)?;
        let invalid = refused(ErrorCode::InvalidArgument);
        let colour = coloured(&options.color, ["rg", "k"]).ok_or_else(&invalid)?;
        let mut layout = placed(options).ok_or_else(&invalid)?;
        let metrics = Metrics::of(face).ok_or_else(refused(ErrorCode::Unsupported))?;
        layout.baseline = layout
            .baseline
            .saturating_add(points(metrics.top, layout.size));
        Ok(Self {
            align: options.align,
            colour,
            font: font.into(),
            layout,
            metrics,
            opacity: shown,
            operation,
        })
    }
}

/// Draws on `page` as `options` say.
///
/// # Errors
///
/// As [`Writer::new`], [`Writer::lines`] and [`append`].
pub(super) fn draw(page: &Page, options: &DrawTextOptions) -> Result<(), PdfError> {
    let writer = Writer::new(options, DRAW)?;
    writer.append(page, &writer.lines(&options.text)?.0, None)
}

/// Where `options` put text, its first baseline at the top; none for a number negative, too large
/// or not finite.
fn placed(options: &DrawTextOptions) -> Option<Layout> {
    let length = |value: f64| measured(value).filter(|units| *units >= 0);
    let size = length(options.font_size.unwrap_or(12.0_f64))?;
    Some(Layout {
        baseline: measured(options.y)?,
        leading: match options.line_height {
            Some(height) => length(height)?,
            None => size.checked_mul(6)?.checked_div(5)?,
        },
        left: measured(options.x)?,
        size,
        width: match options.width {
            Some(width) => Some(length(width)?),
            None => None,
        },
    })
}

/// The `units` of a font at `size`, in fixed point.
fn points(units: i128, size: i128) -> i128 {
    units
        .saturating_mul(size)
        .checked_div(EM)
        .unwrap_or_default()
}

/// The operators that show the lines of `codes`, the width of the widest and the height from the
/// first's top to the last's bottom; none where one starts past [`FARTHEST`].
fn shown_lines(
    metrics: &Metrics,
    codes: &[u8],
    layout: &Layout,
    align: Align,
) -> Option<(String, [i128; 2])> {
    // At size 0 all fits.
    let limit = layout.width.map_or(i128::MAX, |width| {
        width
            .saturating_mul(EM)
            .checked_div(layout.size)
            .unwrap_or(i128::MAX)
    });
    let mut lines = Vec::new();
    for paragraph in codes.split(|code| *code == FEED) {
        metrics.wrap(paragraph, limit, &mut lines);
    }
    let widest = lines.iter().map(|line| line.units).max();
    let width = points(widest.unwrap_or_default(), layout.size);
    let height = i128::try_from(lines.len().saturating_sub(1))
        .ok()?
        .saturating_mul(layout.leading)
        .saturating_add(points(
            metrics.top.saturating_sub(metrics.bottom),
            layout.size,
        ));
    let room = layout.width.unwrap_or(width);
    let near = |place: i128| (place.saturating_abs() <= FARTHEST).then_some(place);
    let mut out = String::new();
    let mut baseline = layout.baseline;
    let mut spacing = 0;
    for line in lines {
        if !line.codes.is_empty() {
            // A line too wide starts at the left edge.
            let free = room.saturating_sub(points(line.units, layout.size)).max(0);
            let shift = match align {
                Align::Center => free.checked_div(2)?,
                Align::End => free,
                Align::Justify | Align::Start => 0,
            };
            let wider = if align == Align::Justify && line.wrapped {
                let spaces = line.codes.split(|code| *code == SPACE).skip(1).count();
                free.checked_div(i128::try_from(spaces).ok()?)
                    .unwrap_or_default()
            } else {
                0
            };
            if wider != spacing {
                spacing = wider;
                out.push_str(&decimal(spacing));
                out.push_str(" Tw ");
            }
            // Upright, as y goes down.
            out.push_str("1 0 0 -1 ");
            out.push_str(&decimal(near(layout.left.saturating_add(shift))?));
            out.push(' ');
            out.push_str(&decimal(near(baseline)?));
            out.push_str(" Tm");
            for part in line.codes.chunks(SHOWN) {
                out.push(' ');
                write_string(&mut out, part);
                out.push_str(" Tj\n");
            }
        }
        baseline = baseline.saturating_add(layout.leading);
    }
    Some((out, [width, height]))
}
