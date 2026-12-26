//! Drawing text in the standard Latin fonts and in added ones on a page (ISO 32000-2:2020, 9.3, 9.4,
//! 9.6.2.2, 9.7).

use alloc::collections::{BTreeMap, BTreeSet};
use core::cell::Cell;

use stringprep::tables::bidi_r_or_al;

use super::Page;
use super::append::{Resource, Stamp, append, opacity};
use super::display::decimal;
use super::path::{FARTHEST, coloured, is_gradient, measured};
use crate::drawing::{Align, BlendMode, DrawTextOptions, TextDirection};
use crate::embedding::{Added, Codes};
use crate::font_program::Program;
use crate::font_program::encoding::{Base, ansi_code};
use crate::font_program::script;
use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay, fonts};
use crate::render::fixed::{Fixed, quotient, saturated};
use crate::render::latin;
use crate::store::{Objects, work_limit};
use crate::syntax::write_string;
use crate::writer::highest_first;
use crate::{ErrorCode, PdfError};

/// The operation errors name.
const DRAW: &str = "Page::draw_text";

/// The units of an advance in an em: a thousand, with 16 fraction bits.
const EM: i128 = 1000 << 16;

/// A line feed.
const FEED: Glyph = Glyph {
    code: 0,
    font: 0,
    part: Part::Feed,
    units: 0,
};

/// The most bytes of a string shown, as some readers take no more (PDF Reference 1.7, Appendix C).
const SHOWN: usize = 0x7FFF;

/// The entries of a standard font's dictionary beside its `BaseFont`.
const STANDARD: [(&str, &str); 3] = [
    ("Type", "Font"),
    ("Subtype", "Type1"),
    ("Encoding", "WinAnsiEncoding"),
];

/// What a font draws with.
enum Face {
    /// A font added, as it was.
    Added(Box<Added>),
    /// A standard Latin font.
    Standard(Box<Metrics>),
}

/// A font text is drawn in.
pub(crate) struct Font {
    /// What it draws with.
    face: Face,
    /// Its name.
    name: String,
}

impl Font {
    /// Its dictionary, where it is a standard font.
    pub(crate) fn dictionary(&self) -> Option<Object> {
        if self.is_added() {
            return None;
        }
        let named = |(key, value): (&str, &str)| (key.into(), Object::Name(value.into()));
        let mut entries = STANDARD.map(named).to_vec();
        entries.insert(2, named(("BaseFont", &self.name)));
        Some(Object::Dictionary(entries))
    }

    /// Descent and ascent of its characters' boxes at size 1 (9.8.1).
    pub(crate) fn extent(&self) -> [Fixed; 2] {
        self.reach().map(|units| {
            let bits = quotient(units.saturating_mul(1_i128 << 32_u32), EM);
            Fixed::from_bits(saturated(bits.unwrap_or_default()))
        })
    }

    /// The glyph of `character`, in the font at `index`, its code put in `codes` where the font was
    /// added; none where it lacks it.
    ///
    /// # Errors
    ///
    /// As [`File::check`](crate::embedding::File::check) and [`Added::code`].
    pub(crate) fn glyph(
        &self,
        objects: Objects<'_>,
        character: char,
        index: usize,
        codes: &mut BTreeMap<usize, Codes>,
    ) -> Result<Option<Glyph>, PdfError> {
        let part = if character == ' ' {
            Part::Space
        } else {
            Part::Letter
        };
        let made = |(code, units)| Glyph {
            code,
            font: u32::try_from(index).unwrap_or(u32::MAX),
            part,
            units,
        };
        match self.face {
            Face::Added(ref added) => {
                let Some((glyph, cid)) = added.file().glyph(character) else {
                    return Ok(None);
                };
                added.file().check(objects, glyph)?;
                let own = codes.entry(index).or_default();
                let code = added.code(objects, (character, cid), own)?;
                let _same = own.insert(code, (character, glyph));
                Ok(Some(made((code, added.file().advance(glyph)))))
            }
            Face::Standard(ref metrics) => Ok(ansi_code(character)
                .and_then(|code| Some((code.into(), metrics.advance(code)?)))
                .map(made)),
        }
    }

    /// Whether it was added.
    pub(crate) const fn is_added(&self) -> bool {
        matches!(self.face, Face::Added(_))
    }

    /// Its name.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The font `name` names: one added, else a standard Latin one.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`] for another.
    pub(crate) fn named(
        overlay: &Overlay,
        name: &str,
        operation: &'static str,
    ) -> Result<Self, PdfError> {
        let face = if let Some(added) = fonts::find(overlay, name) {
            Face::Added(Box::new(added))
        } else {
            let bytes = latin(name.as_bytes())
                .ok_or_else(|| PdfError::new(ErrorCode::NotImplemented, operation))?;
            let metrics = Metrics::of(bytes)
                .ok_or_else(|| PdfError::new(ErrorCode::Unsupported, operation))?;
            Face::Standard(Box::new(metrics))
        };
        Ok(Self {
            face,
            name: name.into(),
        })
    }

    /// Gives its dictionary, adding it where it is a standard font.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::StaleHandle`] for an added font not embedded, else as [`Overlay::add`].
    fn object(&self, overlay: &Overlay, operation: &'static str) -> Result<Object, PdfError> {
        self.dictionary()
            .map_or_else(
                || {
                    fonts::find(overlay, &self.name)
                        .and_then(|added| added.ids().first().copied())
                        .ok_or_else(|| PdfError::new(ErrorCode::StaleHandle, operation))
                },
                |entries| overlay.add(entries, operation),
            )
            .map(Object::Reference)
    }

    /// How far below and above the baseline its characters' boxes reach, [`EM`] units an em.
    fn reach(&self) -> [i128; 2] {
        match self.face {
            Face::Added(ref added) => added.file().reach().map(i128::from),
            Face::Standard(ref metrics) => [metrics.bottom, metrics.top],
        }
    }

    /// Whether `object` is its dictionary: draws share a font, as a render's work limit ends at some
    /// 700.
    fn serves(&self, overlay: &Overlay, object: &Object) -> bool {
        match self.face {
            Face::Added(_) => {
                let own =
                    fonts::find(overlay, &self.name).and_then(|added| added.ids().get(1).copied());
                let Some(Object::Array(held)) = object.get(b"DescendantFonts") else {
                    return false;
                };
                own.is_some() && matches!(*held, [Object::Reference(id)] if Some(id) == own)
            }
            Face::Standard(_) => {
                let holds = |(key, value): (&str, &str)| matches!(object.get(key.as_bytes()), Some(Object::Name(name)) if name == value.as_bytes());
                matches!(*object, Object::Dictionary(ref held) if held.len() == 4)
                    && STANDARD.into_iter().all(holds)
                    && holds(("BaseFont", &self.name))
            }
        }
    }

    /// Appends to `out` the operators that show `glyphs`, all of it.
    fn show(&self, glyphs: &[Glyph], out: &mut String) {
        let width = match self.face {
            Face::Added(_) => 2,
            Face::Standard(_) => 1,
        };
        // No code is cut.
        for part in glyphs.chunks(SHOWN.checked_div(width).unwrap_or(1)) {
            let mut codes = Vec::with_capacity(part.len().saturating_mul(width));
            for glyph in part {
                highest_first(&mut codes, glyph.code.into(), width);
            }
            out.push(' ');
            write_string(out, &codes);
            out.push_str(" Tj\n");
        }
    }
}

/// A character laid out.
#[derive(Clone, Copy)]
pub(crate) struct Glyph {
    /// Its code in its font.
    pub code: u16,
    /// Its font's index.
    pub font: u32,
    /// What it is.
    pub part: Part,
    /// Its advance, [`EM`] units an em.
    pub units: i64,
}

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
    /// Its characters.
    glyphs: &'text [Glyph],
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
}

/// What a character is to a line.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Part {
    /// A line feed.
    Feed,
    /// Any other.
    Letter,
    /// U+0020.
    Space,
}

/// The operators that show text, in parts, each in the font of an index.
type Parts = Vec<(usize, String)>;

/// What writes operators.
#[derive(Default)]
struct Pen {
    /// The codes shown, each after the index of its font.
    drawn: BTreeSet<(usize, u16)>,
    /// As [`Text::shown`].
    shown: Parts,
    /// The word spacing set.
    spacing: i128,
}

impl Pen {
    /// Where the operators go that show text in the font at `index` with `spacing`, which is set.
    fn out(&mut self, index: usize, spacing: i128) -> Option<&mut String> {
        if self.shown.last().is_none_or(|part| part.0 != index) {
            self.shown.push((index, String::new()));
        }
        let out = &mut self.shown.last_mut()?.1;
        if self.spacing != spacing {
            self.spacing = spacing;
            out.push_str(&decimal(spacing));
            out.push_str(" Tw ");
        }
        Some(out)
    }
}

/// Text laid out.
pub(super) struct Text {
    /// The codes drawn of each added font, by its index.
    codes: BTreeMap<usize, Codes>,
    /// The operators that show it.
    shown: Parts,
    /// As [`Self::size`] gives.
    size: [i128; 2],
}

impl Text {
    /// The width and height of its characters' boxes, where its first and last lines have any.
    pub(super) const fn size(&self) -> [i128; 2] {
        self.size
    }
}

/// How text is written, checked.
pub(super) struct Writer {
    /// How its lines align.
    align: Align,
    /// The operators that set its colour.
    colour: String,
    /// The fonts it is drawn in, each for the characters those before lack; at least one.
    fonts: Vec<Font>,
    /// Where it goes.
    layout: Layout,
    /// Its opacity.
    opacity: f64,
    /// The operation errors name.
    operation: &'static str,
}

impl Writer {
    /// Writes on `page` the `text` [`Self::lines`] gave, as `stamp` says where given.
    ///
    /// # Errors
    ///
    /// As [`fonts::embed`] and [`append`].
    pub(super) fn append(
        &self,
        objects: Objects<'_>,
        page: &Page,
        text: &Text,
        stamp: Option<Stamp<'_, '_>>,
    ) -> Result<(), PdfError> {
        let overlay = &*page.overlay;
        let mut used: Vec<usize> = Vec::new();
        for part in &text.shown {
            if !used.contains(&part.0) {
                used.push(part.0);
            }
        }
        let fonts: Vec<&Font> = used
            .iter()
            .filter_map(|index| self.fonts.get(*index))
            .collect();
        let makes: Vec<_> = fonts
            .iter()
            .map(|font| || font.object(overlay, self.operation))
            .collect();
        let same: Vec<_> = fonts
            .iter()
            .map(|font| |object: &Object| font.serves(overlay, object))
            .collect();
        let resources: Vec<Resource<'_>> = makes
            .iter()
            .zip(&same)
            .map(|(make, serves)| Resource {
                category: b"Font",
                count: 1,
                make,
                prefix: "F",
                same: Some(serves),
            })
            .collect();
        let size = decimal(self.layout.size);
        let last = text.shown.len().saturating_sub(1);
        let parts: Vec<(usize, String)> = text
            .shown
            .iter()
            .enumerate()
            .filter_map(|(at, part)| {
                let name = used.iter().position(|index| *index == part.0)?;
                let end = if at == last { "ET" } else { "/" };
                Some((name, format!(" {size} Tf\n{}{end}", part.1)))
            })
            .collect();
        let start = if parts.is_empty() { "ET" } else { "/" };
        let drawn: Vec<(&str, &Codes, Option<ObjectId>)> = text
            .codes
            .iter()
            .filter_map(|(index, codes)| Some((self.fonts.get(*index)?.name.as_str(), codes, None)))
            .collect();
        append(
            page,
            self.operation,
            (self.opacity, BlendMode::Normal),
            (&format!("{}BT {start}", self.colour), &parts),
            (&resources, &|edits| fonts::embed(edits, objects, &drawn)),
            stamp,
        )
    }

    /// The glyph of `character` in the first font that has it, or a line feed's.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`] where none has it or it is [`script::refused`], else as [`Font::glyph`].
    fn glyph(
        &self,
        objects: Objects<'_>,
        character: char,
        codes: &mut BTreeMap<usize, Codes>,
    ) -> Result<Glyph, PdfError> {
        if character == '\n' {
            return Ok(FEED);
        }
        if !script::refused(character) {
            for (index, font) in self.fonts.iter().enumerate() {
                if let Some(glyph) = font.glyph(objects, character, index, codes)? {
                    return Ok(glyph);
                }
            }
        }
        Err(PdfError::new(ErrorCode::Unsupported, self.operation))
    }

    /// `text` laid out.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`] for a character no font has or one [`script::refused`], [`ErrorCode::InvalidArgument`] where a line starts past [`FARTHEST`], else as [`Font::glyph`].
    pub(super) fn lines(&self, objects: Objects<'_>, text: &str) -> Result<Text, PdfError> {
        let mut codes = BTreeMap::new();
        let mut known: BTreeMap<char, Glyph> = BTreeMap::new();
        let glyphs = text
            .chars()
            .map(|character| {
                if let Some(glyph) = known.get(&character) {
                    return Ok(*glyph);
                }
                let glyph = self.glyph(objects, character, &mut codes)?;
                let _none = known.insert(character, glyph);
                Ok(glyph)
            })
            .collect::<Result<Vec<Glyph>, PdfError>>()?;
        let (pen, size) = self
            .shown(&glyphs)
            .ok_or_else(|| PdfError::new(ErrorCode::InvalidArgument, self.operation))?;
        // A space where a line breaks is not shown.
        codes.retain(|index, own: &mut Codes| {
            own.retain(|code, _own| pen.drawn.contains(&(*index, *code)));
            !own.is_empty()
        });
        Ok(Text {
            codes,
            shown: pen.shown,
            size,
        })
    }

    /// Checks `options`, their text only for its direction, for a page of `overlay` and `operation`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`] for a font neither added nor one of the twelve standard Latin ones, a gradient or text not left to right, [`ErrorCode::InvalidArgument`] for a colour that does not parse, an opacity outside 0 to 1, or a number negative, too large or not finite.
    pub(super) fn new(
        overlay: &Overlay,
        options: &DrawTextOptions,
        operation: &'static str,
    ) -> Result<Self, PdfError> {
        let invalid = || PdfError::new(ErrorCode::InvalidArgument, operation);
        let leftward = match options.direction {
            TextDirection::Auto => options.text.contains(bidi_r_or_al),
            TextDirection::LeftToRight => false,
            TextDirection::RightToLeft | TextDirection::Vertical => true,
        };
        if leftward || is_gradient(&options.color) {
            return Err(PdfError::new(ErrorCode::NotImplemented, operation));
        }
        let first = Font::named(overlay, named(&options.font), operation)?;
        let [_, top] = first.reach();
        let mut fonts = vec![first];
        for name in &options.fallback {
            fonts.push(Font::named(overlay, named(name), operation)?);
        }
        let shown = opacity(options.opacity, operation)?;
        let colour = coloured(&options.color, ["rg", "k"]).ok_or_else(invalid)?;
        let mut layout = placed(options).ok_or_else(invalid)?;
        layout.baseline = layout.baseline.saturating_add(points(top, layout.size));
        Ok(Self {
            align: options.align,
            colour,
            fonts,
            layout,
            opacity: shown,
            operation,
        })
    }

    /// Shows `line` by `pen` in `room` on `baseline`; none where it starts past [`FARTHEST`].
    fn show(&self, line: &Line<'_>, (room, baseline): (i128, i128), pen: &mut Pen) -> Option<()> {
        let near = |place: i128| (place.saturating_abs() <= FARTHEST).then_some(place);
        // A line too wide starts at the left edge.
        let free = room
            .saturating_sub(points(line.units, self.layout.size))
            .max(0);
        let shift = match self.align {
            Align::Center => free.checked_div(2)?,
            Align::End => free,
            Align::Justify | Align::Start => 0,
        };
        let wider = if self.align == Align::Justify && line.wrapped {
            let spaces = line
                .glyphs
                .iter()
                .filter(|glyph| glyph.part == Part::Space)
                .count();
            free.checked_div(i128::try_from(spaces).ok()?)
                .unwrap_or_default()
        } else {
            0
        };
        let font = |glyph: &Glyph| usize::try_from(glyph.font).ok();
        let added = line.glyphs.iter().any(|glyph| {
            font(glyph)
                .and_then(|index| self.fonts.get(index))
                .is_some_and(Font::is_added)
        });
        // `Tw` widens no code of two bytes (9.3.3): what follows a space is placed instead.
        let [spacing, gap] = if added { [0, wider] } else { [wider, 0] };
        let mut across = near(self.layout.left.saturating_add(shift))?;
        let down = decimal(near(baseline)?);
        let (mut placed, mut units) = (false, 0_i128);
        for run in line.glyphs.chunk_by(|before, after| {
            before.font == after.font && (gap == 0 || before.part != Part::Space)
        }) {
            let index = font(run.first()?)?;
            let out = pen.out(index, spacing)?;
            if !placed {
                // Upright, as y goes down.
                let left = decimal(across.saturating_add(points(units, self.layout.size)));
                for operand in ["1 0 0 -1 ", &left, " ", &down, " Tm"] {
                    out.push_str(operand);
                }
            }
            self.fonts.get(index)?.show(run, out);
            pen.drawn
                .extend(run.iter().map(|glyph| (index, glyph.code)));
            units = units.saturating_add(advance(run));
            placed = gap == 0 || run.last()?.part != Part::Space;
            if !placed {
                across = across.saturating_add(gap);
            }
        }
        Some(())
    }

    /// What shows `glyphs`, and [`Text::size`]; none where a line starts past [`FARTHEST`].
    fn shown(&self, glyphs: &[Glyph]) -> Option<(Pen, [i128; 2])> {
        let layout = &self.layout;
        // At size 0 all fits.
        let limit = layout.width.map_or(i128::MAX, |width| {
            width
                .saturating_mul(EM)
                .checked_div(layout.size)
                .unwrap_or(i128::MAX)
        });
        let mut lines = Vec::new();
        for paragraph in glyphs.split(|glyph| glyph.part == Part::Feed) {
            wrap(paragraph, limit, &mut lines);
        }
        let widest = lines.iter().map(|line| line.units).max();
        let width = points(widest.unwrap_or_default(), layout.size);
        let first = self.fonts.first()?;
        let [bottom, top] = first.reach();
        let height = i128::try_from(lines.len().saturating_sub(1))
            .ok()?
            .saturating_mul(layout.leading)
            .saturating_add(points(top.saturating_sub(bottom), layout.size));
        let mut pen = Pen::default();
        let mut baseline = layout.baseline;
        for line in lines {
            if !line.glyphs.is_empty() {
                self.show(&line, (layout.width.unwrap_or(width), baseline), &mut pen)?;
            }
            baseline = baseline.saturating_add(layout.leading);
        }
        // As text without a glyph always was.
        if pen.shown.is_empty() && matches!(first.face, Face::Standard(_)) {
            pen.shown.push((0, String::new()));
        }
        Some((pen, [width, height]))
    }
}

/// The width of `glyphs`, [`EM`] units an em.
fn advance(glyphs: &[Glyph]) -> i128 {
    glyphs
        .iter()
        .fold(0, |sum, glyph| sum.saturating_add(glyph.units.into()))
}

/// Draws on `page` as `options` say.
///
/// # Errors
///
/// As [`Writer::new`], [`Writer::lines`] and [`Writer::append`].
pub(super) fn draw(page: &Page, options: &DrawTextOptions) -> Result<(), PdfError> {
    let objects = page.store.objects(DRAW);
    let left = Cell::new(work_limit(objects, 0));
    let bounded = objects.worked(&left);
    let writer = Writer::new(&page.overlay, options, DRAW)?;
    let text = writer.lines(bounded, &options.text)?;
    writer.append(bounded, page, &text, None)
}

/// The font name `given`, Helvetica where empty.
pub(crate) const fn named(given: &str) -> &str {
    if given.is_empty() { "Helvetica" } else { given }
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

/// Appends to `lines` those of `paragraph`, broken at the last space that fits in `limit`, or the
/// first after a wider word.
fn wrap<'text>(paragraph: &'text [Glyph], limit: i128, lines: &mut Vec<Line<'text>>) {
    let (mut from, mut to, mut units) = (0_usize, 0_usize, 0_i128);
    let line = |start, end, width, wrapped| Line {
        glyphs: paragraph.get(start..end).unwrap_or_default(),
        units: width,
        wrapped,
    };
    for (at, word) in paragraph
        .split(|glyph| glyph.part == Part::Space)
        .enumerate()
    {
        let own = advance(word);
        let next = to.saturating_add(usize::from(at > 0));
        let space = advance(paragraph.get(to..next).unwrap_or_default());
        let grown = units.saturating_add(space).saturating_add(own);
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
