//! Drawing text in the standard Latin fonts and in added ones on a page (ISO 32000-2:2020, 9.3, 9.4,
//! 9.6.2.2, 9.7).

use alloc::collections::btree_map::Entry;
use alloc::collections::{BTreeMap, BTreeSet};
use core::cell::Cell;

use stringprep::tables::bidi_r_or_al;

use super::Page;
use super::append::{Resource, Stamp, append, opacity};
use super::bidi::{Paragraph, mirror, order};
use super::display::{SCALE, decimal};
use super::path::{FARTHEST, coloured, is_gradient, measured};
use crate::drawing::{Align, BlendMode, DrawTextOptions, TextDirection};
use crate::embedding::{Added, Codes, spend};
use crate::font_program::Program;
use crate::font_program::encoding::{Base, ansi_code};
use crate::font_program::joining::{Form, forms};
use crate::font_program::script;
use crate::font_program::shape::{Shaper, Typed};
use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay, fonts};
use crate::render::bidi;
use crate::render::latin;
use crate::store::{Held, Objects, work_limit};
use crate::syntax::write_string;
use crate::writer::highest_first;
use crate::{ErrorCode, PdfError};

/// The operation errors name.
const DRAW: &str = "Page::draw_text";

/// The units of an advance in an em: a thousand, with 16 fraction bits.
const EM: i128 = 1000 << 16;

/// The most bytes of a string shown, as some readers take no more (PDF Reference 1.7, Appendix C).
const SHOWN: usize = 0x7FFF;

/// The entries of a standard font's dictionary beside its `BaseFont`.
const STANDARD: [(&str, &str); 3] = [
    ("Type", "Font"),
    ("Subtype", "Type1"),
    ("Encoding", "WinAnsiEncoding"),
];

/// Where a line may end: at a space or the end of a paragraph.
#[derive(Clone, Copy, Default)]
struct Break {
    /// The advances of the glyphs that start before what follows it, [`EM`] units an em.
    after: i128,
    /// Those of the glyphs that end before it.
    before: i128,
    /// Its place in the text.
    byte: usize,
    /// How many characters are before it.
    letter: usize,
}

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
    /// What it draws with, where it was added.
    const fn added(&self) -> Option<&Added> {
        match self.face {
            Face::Added(ref added) => Some(added),
            Face::Standard(_) => None,
        }
    }

    /// The advance of the glyph of a [`Letter`] of it, [`EM`] units an em.
    pub(crate) fn advance(&self, glyph: u16) -> i64 {
        match self.face {
            Face::Added(ref added) => added.file().advance(glyph.into()),
            Face::Standard(ref metrics) => u8::try_from(glyph)
                .ok()
                .and_then(|code| metrics.advance(code))
                .unwrap_or(0),
        }
    }

    /// The code to draw `glyph` by as `text`, in the font at `index`, put in `codes` where the font was
    /// added.
    ///
    /// [`Self::letter`] or [`Shapers::line`] gave it `glyph`, so its outline is checked.
    ///
    /// # Errors
    ///
    /// As [`Added::code`].
    pub(crate) fn code(
        &self,
        objects: Objects<'_>,
        (text, glyph): (&str, u16),
        index: usize,
        codes: &mut BTreeMap<usize, Codes>,
    ) -> Result<u16, PdfError> {
        let Some(added) = self.added() else {
            return Ok(glyph);
        };
        let number = u32::from(glyph);
        let own = codes.entry(index).or_default();
        let code = added.code(objects, (text, number), own)?;
        let _same = own.insert(code, (text.into(), number));
        Ok(code)
    }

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

    /// Whether it was added.
    pub(crate) const fn is_added(&self) -> bool {
        self.added().is_some()
    }

    /// What it has for `character`, in the font at `index`; none where it lacks it.
    ///
    /// # Errors
    ///
    /// As [`File::check`](crate::embedding::File::check).
    pub(crate) fn letter(
        &self,
        objects: Objects<'_>,
        character: char,
        index: usize,
    ) -> Result<Option<Letter>, PdfError> {
        let found = match self.face {
            Face::Added(ref added) => {
                let glyph = added.file().glyph(character);
                if let Some(number) = glyph {
                    added.file().check(objects, number.into())?;
                }
                glyph
            }
            Face::Standard(ref metrics) => ansi_code(character)
                .filter(|code| metrics.advance(*code).is_some())
                .map(u16::from),
        };
        Ok(found.map(|glyph| Letter {
            font: u32::try_from(index).unwrap_or(u32::MAX),
            form: None,
            glyph,
        }))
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
    pub(crate) fn reach(&self) -> [i128; 2] {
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

    /// Appends to `out` the operators that show `glyphs`, laid out from `units` on, all of it; the
    /// text position goes from `at` to what this gives.
    fn show(&self, glyphs: &[Glyph<'_>], (at, units): (i128, i128), out: &mut String) -> i128 {
        let width = match self.face {
            Face::Added(_) => 2,
            Face::Standard(_) => 1,
        };
        let (mut place, mut pen) = (at, units);
        // The codes of each string after how far the text position goes back before it.
        let mut strings: Vec<(i128, Vec<u8>)> = Vec::new();
        for glyph in glyphs {
            let [across, _] = glyph.shift;
            let origin = pen.saturating_add(across.into());
            let back = place.saturating_sub(origin);
            // No code is cut.
            let fits = strings
                .last()
                .is_some_and(|last| last.1.len().saturating_add(width) <= SHOWN);
            if back != 0 || !fits {
                strings.push((back, Vec::new()));
            }
            if let Some(last) = strings.last_mut() {
                highest_first(&mut last.1, glyph.code.into(), width);
            }
            place = origin.saturating_add(self.advance(glyph.number).into());
            pen = pen.saturating_add(glyph.units.into());
        }
        if strings.iter().all(|string| string.0 == 0) {
            for string in &strings {
                out.push(' ');
                write_string(out, &string.1);
                out.push_str(" Tj\n");
            }
            return place;
        }
        out.push_str(" [");
        for &(back, ref codes) in &strings {
            if back != 0 {
                out.push_str(&decimal(back.saturating_mul(SCALE) >> 16_u32));
            }
            write_string(out, codes);
        }
        out.push_str("] TJ\n");
        place
    }
}

/// A glyph laid out.
pub(crate) struct Glyph<'text> {
    /// As [`Shaped::behind`](crate::font_program::shape::Shaped::behind).
    pub behind: usize,
    /// Its code in its font, once [`Font::code`] gave it.
    pub code: u16,
    /// Its font's index.
    pub font: u32,
    /// Its number in an added font, its code in a standard one.
    pub number: u16,
    /// How far right and up it is drawn, [`EM`] units an em, where its line is as [`Laid::shown`] gives it.
    pub shift: [i64; 2],
    /// The characters it shows.
    pub text: &'text str,
    /// How far it moves on, in the same units.
    pub units: i64,
}

impl<'text> Glyph<'text> {
    /// Whether it shows U+0020.
    fn is_space(&self) -> bool {
        self.text == " "
    }

    /// That of `letter`, which shows `text` and moves on by `units`.
    const fn plain(letter: Letter, text: &'text str, units: i64) -> Self {
        Self {
            behind: 0,
            code: 0,
            font: letter.font,
            number: letter.glyph,
            shift: [0; 2],
            text,
            units,
        }
    }
}

/// Text shaped as a line of its own.
pub(crate) struct Laid<'text> {
    /// Its glyphs as read.
    pub glyphs: Vec<Glyph<'text>>,
    /// What holds `places`.
    pub held: Held,
    /// As [`order`] gives.
    pub places: Vec<usize>,
}

impl<'text> Laid<'text> {
    /// Its glyphs from left to right, where the fonts have `letters` for its characters.
    pub(crate) fn shown(self, letters: &[Option<Letter>]) -> Vec<Glyph<'text>> {
        let Self {
            glyphs,
            held,
            places,
        } = self;
        // Each glyph at the place of its first character.
        let mut slots: Vec<Option<Glyph<'_>>> = Vec::new();
        slots.resize_with(letters.len(), || None);
        let mut free = slots
            .iter_mut()
            .zip(letters)
            .filter_map(|(slot, letter)| letter.is_some().then_some(slot));
        for glyph in glyphs {
            let others = glyph.text.chars().skip(1).count();
            if let Some(slot) = free.next() {
                *slot = Some(glyph);
            }
            for _other in free.by_ref().take(others) {}
        }
        let shown = places
            .into_iter()
            .filter_map(|place| slots.get_mut(place)?.take())
            .collect();
        drop(held);
        shown
    }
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

/// What a font has for a character.
#[derive(Clone, Copy)]
pub(crate) struct Letter {
    /// The font's index.
    pub font: u32,
    /// The form the character takes, where the text around it gave one.
    pub form: Option<Form>,
    /// As [`Glyph::number`].
    pub glyph: u16,
}

/// A line.
struct Line<'text> {
    /// Its glyphs.
    glyphs: Vec<Glyph<'text>>,
    /// Whether its paragraph is read from the right.
    leftward: bool,
    /// The space it ends at for want of room, which is not shown.
    space: Option<Glyph<'text>>,
    /// Its width, [`EM`] units an em.
    units: i128,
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

/// What shapes text in fonts, by their index.
pub(crate) struct Shapers<'fonts> {
    /// The fonts.
    fonts: &'fonts [Font],
    /// What shapes text in each, once some is.
    made: BTreeMap<u32, Shaper<'fonts>>,
}

impl<'fonts> Shapers<'fonts> {
    /// `span` as a line of its own, ordered by the levels of its paragraph (UAX #9, 3.4).
    ///
    /// # Errors
    ///
    /// As [`order`] and [`Self::line`].
    pub(crate) fn laid<'text>(
        &mut self,
        objects: Objects<'_>,
        held: &Held,
        span: &Span<'text, '_>,
    ) -> Result<Laid<'text>, PdfError> {
        let operation = objects.operation();
        let mut room = held.hold(0, operation)?;
        let mut levels = Vec::new();
        room.reserve(&mut levels, span.levels.len(), operation)?;
        levels.extend_from_slice(span.levels);
        let places = order(objects, &mut room, span.characters, &mut levels, span.level)?;
        Ok(Laid {
            glyphs: self.line(objects, span.text, (span.letters, &levels))?,
            held: room,
            places,
        })
    }

    /// The glyphs of `text`, all on one line, as read, where the fonts have `letters` for its characters, none
    /// for one that shows nothing, of `levels` (UAX #9): shaped where the font was added, without codes yet.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] out of work, for an outline past a limit or past the most lookups inside each other.
    pub(crate) fn line<'text>(
        &mut self,
        objects: Objects<'_>,
        text: &'text str,
        (letters, levels): (&[Option<Letter>], &[Option<u8>]),
    ) -> Result<Vec<Glyph<'text>>, PdfError> {
        let mut glyphs = Vec::with_capacity(letters.len());
        let mut rest = text;
        let mut ranks = levels;
        let of = |letter: &Option<Letter>| letter.map(|own| own.font);
        for run in letters.chunk_by(|before, after| of(before) == of(after)) {
            let (own_levels, later) = ranks.split_at_checked(run.len()).unwrap_or_default();
            ranks = later;
            let Some(index) = run.first().and_then(of) else {
                let _hidden = taken(&mut rest, run.len());
                continue;
            };
            let font = usize::try_from(index)
                .ok()
                .and_then(|at| self.fonts.get(at));
            let Some(added) = font.and_then(Font::added) else {
                spend(objects, u64::try_from(run.len()).unwrap_or(u64::MAX))?;
                for letter in run.iter().flatten() {
                    let units = font.map_or(0, |own| own.advance(letter.glyph));
                    glyphs.push(Glyph::plain(*letter, taken(&mut rest, 1), units));
                }
                continue;
            };
            let file = added.file();
            let shaper = match self.made.entry(index) {
                Entry::Occupied(known) => known.into_mut(),
                Entry::Vacant(place) => place.insert(file.shaper(objects)?),
            };
            let own: Vec<Typed> = rest
                .chars()
                .zip(run.iter().flatten())
                .map(|(character, letter)| Typed {
                    character,
                    form: letter.form,
                    glyph: letter.glyph,
                })
                .collect();
            for shaped in shaper.shape(objects, &own, own_levels)? {
                glyphs.push(Glyph {
                    behind: shaped.behind,
                    code: 0,
                    font: index,
                    number: shaped.glyph,
                    shift: shaped.shift.map(|value| file.thousandths(value.into())),
                    text: taken(&mut rest, shaped.characters),
                    units: file
                        .advance(shaped.glyph.into())
                        .saturating_add(file.thousandths(shaped.moved.into())),
                });
            }
        }
        Ok(glyphs)
    }

    /// That of `fonts`.
    pub(crate) const fn new(fonts: &'fonts [Font]) -> Self {
        Self {
            fonts,
            made: BTreeMap::new(),
        }
    }

    /// Whether a font of `letters` was added, so that a line may measure otherwise alone.
    fn shapes(&self, letters: &[Option<Letter>]) -> bool {
        letters.iter().flatten().any(|letter| {
            let index = usize::try_from(letter.font).ok();
            index
                .and_then(|at| self.fonts.get(at))
                .is_some_and(Font::is_added)
        })
    }
}

/// Characters of a paragraph next to each other.
#[derive(Clone, Copy)]
pub(crate) struct Span<'text, 'own> {
    /// They.
    pub characters: &'own [char],
    /// What the fonts have for each, none for one that shows nothing.
    pub letters: &'own [Option<Letter>],
    /// The paragraph's level (UAX #9).
    pub level: u8,
    /// Theirs, as [`Paragraph::levels`].
    pub levels: &'own [Option<u8>],
    /// They as text.
    pub text: &'text str,
}

impl Span<'_, '_> {
    /// Those between two breaks.
    fn part(&self, [from, to]: [Break; 2]) -> Self {
        let own = from.letter..to.letter;
        Self {
            characters: self.characters.get(own.clone()).unwrap_or_default(),
            letters: self.letters.get(own.clone()).unwrap_or_default(),
            level: self.level,
            levels: self.levels.get(own).unwrap_or_default(),
            text: self.text.get(from.byte..to.byte).unwrap_or_default(),
        }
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

    /// Gives each glyph of `lines` its code: the codes of each added font, by its index.
    ///
    /// # Errors
    ///
    /// As [`Font::code`].
    fn coded(
        &self,
        objects: Objects<'_>,
        lines: &mut [Line<'_>],
    ) -> Result<BTreeMap<usize, Codes>, PdfError> {
        let mut codes = BTreeMap::new();
        let mut known = BTreeMap::new();
        for line in lines {
            for glyph in line.glyphs.iter_mut().chain(&mut line.space) {
                glyph.code = match known.entry((glyph.font, glyph.number, glyph.text)) {
                    Entry::Occupied(code) => *code.get(),
                    Entry::Vacant(place) => {
                        let index = usize::try_from(glyph.font).unwrap_or(usize::MAX);
                        let shown = (glyph.text, glyph.number);
                        let code = match self.fonts.get(index) {
                            Some(font) => font.code(objects, shown, index, &mut codes)?,
                            None => glyph.number,
                        };
                        *place.insert(code)
                    }
                };
            }
        }
        Ok(codes)
    }

    /// `lines` with their codes and what shows them.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::InvalidArgument`] where one starts past [`FARTHEST`], else as [`Self::coded`].
    fn finished(&self, objects: Objects<'_>, mut lines: Vec<Line<'_>>) -> Result<Text, PdfError> {
        let mut codes = self.coded(objects, &mut lines)?;
        let (pen, size) = self
            .shown(&lines)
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

    /// What the first font that has `character` has for it, an added one where `mirrored`: a standard one's
    /// code reads back as what it shows.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`] where none has it, else as [`Font::letter`].
    fn letter(
        &self,
        objects: Objects<'_>,
        (character, mirrored): (char, bool),
    ) -> Result<Letter, PdfError> {
        for (index, font) in self.fonts.iter().enumerate() {
            if mirrored && !font.is_added() {
                continue;
            }
            if let Some(letter) = font.letter(objects, character, index)? {
                return Ok(letter);
            }
        }
        Err(PdfError::new(ErrorCode::Unsupported, self.operation))
    }

    /// `text`, its paragraphs at level `given` (UAX #9, HL1), else as their text says, laid out; what that holds is
    /// beside `held`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`] for a character no font has, [`ErrorCode::InvalidArgument`] where a line starts past [`FARTHEST`], else as [`Paragraph::all`], [`forms`], [`Font::letter`], [`Font::code`] and [`Shapers::laid`].
    pub(super) fn lines(
        &self,
        objects: Objects<'_>,
        held: &Held,
        (text, given): (&str, Option<u8>),
    ) -> Result<Text, PdfError> {
        let operation = objects.operation();
        // At size 0 all fits.
        let limit = self.layout.width.map_or(i128::MAX, |width| {
            width
                .saturating_mul(EM)
                .checked_div(self.layout.size)
                .unwrap_or(i128::MAX)
        });
        let mut shapers = Shapers::new(&self.fonts);
        let mut known: BTreeMap<(char, bool), Letter> = BTreeMap::new();
        let mut lines = Vec::new();
        for paragraph in text.split('\n') {
            let mut room = held.hold(0, operation)?;
            let count = paragraph.chars().count();
            let mut characters = Vec::new();
            room.reserve(&mut characters, count, operation)?;
            characters.extend(paragraph.chars());
            let Paragraph { level, levels } =
                Paragraph::all(objects, &mut room, &characters, given)?;
            let joined = forms(objects, &mut room, (&characters, &levels))?;
            let mut letters = Vec::new();
            room.reserve(&mut letters, count, operation)?;
            for ((&character, own), form) in characters.iter().zip(&levels).zip(joined) {
                if hidden(character) {
                    letters.push(None);
                    continue;
                }
                // L4.
                let image = mirror(character).filter(|_image| own.is_some_and(|at| at & 1 != 0));
                let shown = (image.unwrap_or(character), image.is_some());
                let letter = match known.entry(shown) {
                    Entry::Occupied(letter) => *letter.get(),
                    Entry::Vacant(place) => *place.insert(self.letter(objects, shown)?),
                };
                letters.push(Some(Letter { form, ..letter }));
            }
            let span = Span {
                characters: &characters,
                letters: &letters,
                level,
                levels: &levels,
                text: paragraph,
            };
            wrap(objects, (&mut shapers, &room), &span, limit, &mut lines)?;
        }
        self.finished(objects, lines)
    }

    /// Checks `options`, but for their text and its direction, for a page of `overlay` and `operation`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`] for a font neither added nor one of the twelve standard Latin ones or a gradient, [`ErrorCode::InvalidArgument`] for a colour that does not parse, an opacity outside 0 to 1, or a number negative, too large or not finite.
    pub(super) fn new(
        overlay: &Overlay,
        options: &DrawTextOptions,
        operation: &'static str,
    ) -> Result<Self, PdfError> {
        let invalid = || PdfError::new(ErrorCode::InvalidArgument, operation);
        if is_gradient(&options.color) {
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
        let width = points(line.units, self.layout.size);
        // A line too wide starts at the edge its paragraph is read from.
        let free = room.saturating_sub(width).max(0);
        let shift = match self.align {
            Align::Center => free.checked_div(2)?,
            Align::End => free,
            Align::Justify | Align::Start => 0,
        };
        let (wider, widened) = if self.align == Align::Justify && line.space.is_some() {
            let spaces = line.glyphs.iter().filter(|glyph| glyph.is_space()).count();
            let count = i128::try_from(spaces).ok()?;
            let each = free.checked_div(count).unwrap_or_default();
            (each, each.saturating_mul(count))
        } else {
            (0, 0)
        };
        let edge = if line.leftward {
            room.saturating_sub(width)
                .saturating_sub(widened)
                .saturating_sub(shift)
        } else {
            shift
        };
        let font = |glyph: &Glyph<'_>| usize::try_from(glyph.font).ok();
        let added = line.glyphs.iter().any(|glyph| {
            font(glyph)
                .and_then(|index| self.fonts.get(index))
                .is_some_and(Font::is_added)
        });
        // `Tw` widens no code of two bytes (9.3.3): what follows a space is placed instead.
        let [spacing, gap] = if added { [0, wider] } else { [wider, 0] };
        let mut across = near(self.layout.left.saturating_add(edge))?;
        let down = near(baseline)?;
        let mut units = 0_i128;
        // The text position, once set, and the height it is at.
        let mut set: Option<(i128, i64)> = None;
        for run in line.glyphs.chunk_by(|before, after| {
            before.font == after.font
                && before.shift[1] == after.shift[1]
                && (gap == 0 || !before.is_space())
        }) {
            let first = run.first()?;
            let index = font(first)?;
            let out = pen.out(index, spacing)?;
            let [right, up] = first.shift;
            let from = if let Some((place, _)) = set.filter(|own| own.1 == up) {
                place
            } else {
                let start = units.saturating_add(right.into());
                let [left, rise] = [start, up.into()].map(|value| points(value, self.layout.size));
                // Upright, as y goes down.
                for operand in [
                    "1 0 0 -1 ",
                    &decimal(across.saturating_add(left)),
                    " ",
                    &decimal(down.saturating_sub(rise)),
                    " Tm",
                ] {
                    out.push_str(operand);
                }
                start
            };
            let end = self.fonts.get(index)?.show(run, (from, units), out);
            pen.drawn
                .extend(run.iter().map(|glyph| (index, glyph.code)));
            units = units.saturating_add(advance(run));
            let widens = gap != 0 && run.last().is_some_and(Glyph::is_space);
            set = (!widens).then_some((end, up));
            if widens {
                across = across.saturating_add(gap);
            }
        }
        Some(())
    }

    /// What shows `lines`, and [`Text::size`]; none where one starts past [`FARTHEST`].
    fn shown(&self, lines: &[Line<'_>]) -> Option<(Pen, [i128; 2])> {
        let layout = &self.layout;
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
                self.show(line, (layout.width.unwrap_or(width), baseline), &mut pen)?;
            }
            baseline = baseline.saturating_add(layout.leading);
        }
        // As text without a glyph always was.
        if pen.shown.is_empty() && matches!(first.face, Face::Standard(_)) {
            pen.shown.push((0, String::new()));
        }
        Some((pen, [width, height]))
    }

    /// `text`, in standard fonts, laid out as typed, from left to right and unwrapped.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`] for a character no font has, else as [`Self::finished`].
    pub(super) fn typed(&self, objects: Objects<'_>, text: &str) -> Result<Text, PdfError> {
        let mut shapers = Shapers::new(&self.fonts);
        let mut lines = Vec::new();
        for paragraph in text.split('\n') {
            let letters = paragraph
                .chars()
                .map(|character| self.letter(objects, (character, false)).map(Some))
                .collect::<Result<Vec<Option<Letter>>, PdfError>>()?;
            let levels = vec![Some(0); letters.len()];
            let glyphs = shapers.line(objects, paragraph, (&letters, &levels))?;
            let units = advance(&glyphs);
            lines.push(Line {
                glyphs,
                leftward: false,
                space: None,
                units,
            });
        }
        self.finished(objects, lines)
    }
}

/// The width of `glyphs`, [`EM`] units an em.
fn advance(glyphs: &[Glyph<'_>]) -> i128 {
    glyphs
        .iter()
        .fold(0, |sum, glyph| sum.saturating_add(glyph.units.into()))
}

/// The spaces of the paragraph `span`, which `glyphs` show, and its end.
fn breaks(span: &Span<'_, '_>, glyphs: &[Glyph<'_>]) -> Vec<Break> {
    let mut found = Vec::new();
    let mut at = Break::default();
    let mut left = glyphs.iter();
    // The characters the last glyph shows yet.
    let mut own = "".chars();
    for (character, letter) in span.text.chars().zip(span.letters) {
        if letter.is_some() && own.next().is_none() {
            let glyph = left.next();
            own = glyph.map_or("", |next| next.text).chars();
            let _first = own.next();
            at.before = at.after;
            at.after = at
                .after
                .saturating_add(glyph.map_or(0, |next| next.units.into()));
        }
        if character == ' ' {
            found.push(at);
        }
        at.byte = at.byte.saturating_add(character.len_utf8());
        at.letter = at.letter.saturating_add(1);
    }
    at.before = at.after;
    found.push(at);
    found
}

/// Draws on `page` as `options` say.
///
/// # Errors
///
/// [`ErrorCode::NotImplemented`] for vertical text or a character [`foreign`], [`ErrorCode::Unsupported`] for one [`script::refused`], else as [`Writer::new`], [`Writer::lines`] and [`Writer::append`].
pub(super) fn draw(page: &Page, options: &DrawTextOptions) -> Result<(), PdfError> {
    let objects = page.store.objects(DRAW);
    let left = Cell::new(work_limit(objects, 0));
    let bounded = objects.worked(&left);
    let level = match options.direction {
        TextDirection::Auto => None,
        TextDirection::LeftToRight => Some(0),
        TextDirection::RightToLeft => Some(1),
        TextDirection::Vertical => return Err(PdfError::new(ErrorCode::NotImplemented, DRAW)),
    };
    let refusal = if options.text.contains(script::refused) {
        Some(ErrorCode::Unsupported)
    } else {
        options
            .text
            .contains(foreign)
            .then_some(ErrorCode::NotImplemented)
    };
    let leftward = level.map_or_else(|| options.text.contains(bidi_r_or_al), |given| given == 1);
    let checked = Writer::new(&page.overlay, options, DRAW);
    // Before other failures only where the text is from right to left.
    if let Some(code) = refusal.filter(|_code| leftward || checked.is_ok()) {
        return Err(PdfError::new(code, DRAW));
    }
    let writer = checked?;
    let held = page.store.hold(0, DRAW)?;
    let text = writer.lines(bounded, &held, (&options.text, level))?;
    writer.append(bounded, page, &text, None)
}

/// Whether `character` is written from right to left in a script neither Hebrew nor Arabic.
pub(crate) fn foreign(character: char) -> bool {
    bidi::backward(bidi::class(character))
        && script::tag(character).is_some_and(|tag| !matches!(&tag, b"arab" | b"hebr"))
}

/// Whether `character` is one of the formatting characters of UAX #9 (2), which show nothing.
pub(crate) const fn hidden(character: char) -> bool {
    matches!(
        character,
        '\u{61c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
    )
}

/// The font name `given`, Helvetica where empty.
pub(crate) const fn named(given: &str) -> &str {
    if given.is_empty() { "Helvetica" } else { given }
}

/// The character `text` is, where it is one.
pub(crate) fn only(text: &str) -> Option<char> {
    let mut characters = text.chars();
    characters
        .next()
        .filter(|_first| characters.next().is_none())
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

/// Takes the next `count` characters off `text`.
fn taken<'text>(text: &mut &'text str, count: usize) -> &'text str {
    let end = text
        .char_indices()
        .nth(count)
        .map_or(text.len(), |(at, _)| at);
    let (own, rest) = text.split_at_checked(end).unwrap_or_default();
    *text = rest;
    own
}

/// Appends to `lines` those of `paragraph`, each shaped alone by `shapers`, holding what it needs beside
/// `held`: broken as read at the last space that fits in `limit`, or the first after a wider word.
///
/// # Errors
///
/// As [`Shapers::laid`].
fn wrap<'text>(
    objects: Objects<'_>,
    (shapers, held): (&mut Shapers<'_>, &Held),
    paragraph: &Span<'text, '_>,
    limit: i128,
    lines: &mut Vec<Line<'text>>,
) -> Result<(), PdfError> {
    let leftward = paragraph.level & 1 != 0;
    let whole = shapers.laid(objects, held, paragraph)?;
    let units = advance(&whole.glyphs);
    if units <= limit {
        lines.push(Line {
            glyphs: whole.shown(paragraph.letters),
            leftward,
            space: None,
            units,
        });
        return Ok(());
    }
    let added = shapers.shapes(paragraph.letters);
    let ends = breaks(paragraph, &whole.glyphs);
    drop(whole);
    let mut rest = &*ends;
    let mut from = Break::default();
    while let Some((_, more)) = rest.split_first() {
        let mut alone = |others: usize| {
            let end = rest.get(others).copied().unwrap_or(from);
            let laid = shapers.laid(objects, held, &paragraph.part([from, end]))?;
            Ok((end, advance(&laid.glyphs), laid))
        };
        // The words past the first, as shaped in the paragraph; a glyph over a break counts for no line.
        let mut others = more
            .iter()
            .take_while(|end| end.before.saturating_sub(from.after) <= limit)
            .count();
        // Shaped alone, it may hold more or fewer.
        let mut found = None;
        while added && others < more.len() {
            let longer = alone(others.saturating_add(1))?;
            if longer.1 > limit {
                break;
            }
            found = Some(longer);
            others = others.saturating_add(1);
        }
        let (end, own, laid) = if let Some(longest) = found {
            longest
        } else {
            loop {
                let own = alone(others)?;
                if own.1 <= limit || others == 0 {
                    break own;
                }
                others = others.saturating_sub(1);
            }
        };
        let space = paragraph.text.get(end.byte..end.byte.saturating_add(1));
        let letter = paragraph.letters.get(end.letter).copied().flatten();
        lines.push(Line {
            glyphs: laid.shown(paragraph.part([from, end]).letters),
            leftward,
            space: space
                .zip(letter)
                .map(|(blank, own_letter)| Glyph::plain(own_letter, blank, 0)),
            units: own,
        });
        from = Break {
            byte: end.byte.saturating_add(1),
            letter: end.letter.saturating_add(1),
            ..end
        };
        rest = more.get(others..).unwrap_or_default();
    }
    Ok(())
}
