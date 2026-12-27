//! The codes new characters are written with (ISO 32000-2:2020, 9.6.5, 9.7, 9.10.3).

use alloc::collections::{BTreeMap, BTreeSet};

use crate::PdfError;
use crate::embedding::Codes;
use crate::font_program::script;
use crate::objects::ObjectId;
use crate::page::text::{Font, Glyph, Letter, Shapers, only};
use crate::render::edit::view::Mark;
use crate::render::fixed::Fixed;
use crate::render::geometry::Point;
use crate::render::interpret::Run;
use crate::render::job::Job;
use crate::render::text::Settings;
use crate::render::text::font::coding::coded;
use crate::render::text::font::{self, THOUSAND};
use crate::store::Held;

/// Bytes held for each character while it is shaped.
const ROOM: u64 = 256;

/// The work of each character shaped, beside that of its font.
const WORK: u64 = 16;

/// Chooses the codes.
pub(super) struct Fonts<'request> {
    /// The codes of the added fonts, by their index.
    pub codes: BTreeMap<usize, Codes>,
    /// Their objects, once used, by their index.
    pub ids: Vec<Option<ObjectId>>,
    /// What `list` has for each character, and its code.
    pub known: BTreeMap<char, (Letter, Mark)>,
    /// The fonts to draw in, each for those characters the ones before lack.
    pub list: &'request [Font],
    /// The codes of glyphs shaping gave, by their font's index, number and text.
    pub made: BTreeMap<(u32, u16, String), Mark>,
    /// What shapes text in `list`.
    pub shapers: Shapers<'request>,
    /// The codes shown, each after the index of its font.
    pub shown: BTreeSet<(usize, [u8; 4])>,
}

impl<'request> Fonts<'request> {
    /// The code `font`, at `index` in the list, draws `glyph` by as `text`.
    ///
    /// # Errors
    ///
    /// As [`Font::code`].
    fn coded(
        &mut self,
        job: &Job<'_>,
        (font, index): (&Font, usize),
        (text, glyph): (&str, u16),
    ) -> Result<Mark, PdfError> {
        let code = font.code(job.objects, (text, glyph), index, &mut self.codes)?;
        let composite = font.is_added();
        Ok(Mark {
            advance: units(font.advance(glyph)),
            divisor: THOUSAND,
            font: Some(index),
            given: bytes(code, composite),
            length: if composite { 2 } else { 1 },
            rise: Fixed::default(),
            spaced: !composite && text == " ",
        })
    }

    /// `character` in the first of the fonts that has it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) where none has it, else as [`Font::letter`] and [`Font::code`].
    fn drawn(&mut self, run: &Run<'_, '_>, character: char) -> Result<Mark, PdfError> {
        if let Some(found) = self.known.get(&character) {
            return Ok(found.1);
        }
        for (index, listed) in self.list.iter().enumerate() {
            let Some(letter) = listed.letter(run.job.objects, character, index)? else {
                continue;
            };
            let mut room = [0; 4];
            let shown = (&*character.encode_utf8(&mut room), letter.glyph);
            let mark = self.coded(run.job, (listed, index), shown)?;
            let _none = self.known.insert(character, (letter, mark));
            return Ok(mark);
        }
        Err(run.job.unsupported())
    }

    /// Whether an added font draws `mark`.
    pub(super) fn is_added(&self, mark: &Mark) -> bool {
        let font = mark.font.and_then(|index| self.list.get(index));
        font.is_some_and(Font::is_added)
    }

    /// Keeps of the codes only those shown.
    pub(super) fn keep(&mut self) {
        let shown = &self.shown;
        self.codes.retain(|index, own: &mut Codes| {
            own.retain(|code, _own| shown.contains(&(*index, bytes(*code, true))));
            !own.is_empty()
        });
    }

    /// The code of the new `character`: of `own`, where given, the font of what it stands beside,
    /// where that has it, else of the fonts to draw in.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) where no font has it or it is [`script::refused`], else as [`coded`], [`Font::letter`] and [`Font::code`].
    pub(super) fn mark(
        &mut self,
        run: &mut Run<'_, '_>,
        own: Option<&font::Font>,
        character: char,
    ) -> Result<Mark, PdfError> {
        if script::refused(character) {
            return Err(run.job.unsupported());
        }
        let kept = match own {
            Some(shown) => beside(run, shown, character)?,
            None => None,
        };
        kept.map_or_else(|| self.drawn(run, character), Ok)
    }

    /// Those that draw in `list`.
    pub(super) fn new(list: &'request [Font]) -> Self {
        Self {
            codes: BTreeMap::new(),
            ids: vec![None; list.len()],
            known: BTreeMap::new(),
            list,
            made: BTreeMap::new(),
            shapers: Shapers::new(list),
            shown: BTreeSet::new(),
        }
    }

    /// Shapes `own`, new characters next to each other: where `loose` as they are in their
    /// paragraph, else as a line has them.
    ///
    /// # Errors
    ///
    /// As [`Shapers::line`], [`Font::code`] and [`Job::spend`], and [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out.
    pub(super) fn shape(
        &mut self,
        job: &Job<'_>,
        (own, loose): (&mut [Shaped], bool),
        held: &Held,
    ) -> Result<(), PdfError> {
        let count = u64::try_from(own.len()).unwrap_or(u64::MAX);
        job.spend(count.saturating_mul(WORK))?;
        let _room = held.hold(count.saturating_mul(ROOM), job.objects.operation())?;
        let text: String = own.iter().map(|shaped| shaped.character).collect();
        let letters: Vec<Option<Letter>> = text
            .chars()
            .map(|character| Some(self.known.get(&character)?.0))
            .collect();
        let levels = vec![Some(0); letters.len()];
        let mut rest = own;
        for glyph in self.shapers.line(job.objects, &text, (&letters, &levels))? {
            let shown = glyph.text.chars().count();
            let Some((now, later)) = rest.split_at_mut_checked(shown) else {
                break;
            };
            rest = later;
            if loose {
                for shaped in &mut *now {
                    shaped.loose = None;
                }
                // So that text a line may break in counts for what follows the break.
                if let Some(last) = now.last_mut() {
                    last.loose = Some(units(glyph.units));
                }
                continue;
            }
            for shaped in &mut *now {
                shaped.moves = None;
            }
            if let Some(first) = now.first_mut() {
                first.behind = i64::try_from(glyph.behind).unwrap_or(i64::MAX);
                first.mark = self.shown(job, &glyph)?;
                first.moves = Some(units(glyph.units));
                first.shift = glyph.shift.map(units);
            }
        }
        Ok(())
    }

    /// Whether a font shapes.
    pub(super) fn shapes(&self) -> bool {
        self.list.iter().any(Font::is_added)
    }

    /// The code of `glyph`, which shaping gave.
    ///
    /// # Errors
    ///
    /// As [`Font::code`].
    fn shown(&mut self, job: &Job<'_>, glyph: &Glyph<'_>) -> Result<Mark, PdfError> {
        if let Some(&(letter, mark)) =
            only(glyph.text).and_then(|character| self.known.get(&character))
            && letter.glyph == glyph.number
        {
            return Ok(mark);
        }
        let key = (glyph.font, glyph.number, glyph.text.into());
        if let Some(mark) = self.made.get(&key) {
            return Ok(*mark);
        }
        let index = usize::try_from(glyph.font).unwrap_or(usize::MAX);
        let font = self.list.get(index).ok_or_else(|| job.unsupported())?;
        let mark = self.coded(job, (font, index), (glyph.text, glyph.number))?;
        let _none = self.made.insert(key, mark);
        Ok(mark)
    }
}

/// A new character in an added font.
#[derive(Clone, Copy)]
pub(super) struct Shaped {
    /// As [`Glyph::behind`].
    pub behind: i64,
    /// It.
    pub character: char,
    /// As `moves`, as shaped in its paragraph; there the glyph of several is that of the last.
    pub loose: Option<Fixed>,
    /// The code of its glyph.
    pub mark: Mark,
    /// How far its glyph moves on, as [`Mark::advance`]; none where that of one before shows it.
    pub moves: Option<Fixed>,
    /// How far right and up its glyph is drawn, in the same units.
    pub shift: [Fixed; 2],
}

impl Shaped {
    /// That of `character`, whose code is `mark`, until it is shaped.
    pub(super) fn new(character: char, mark: Mark) -> Self {
        Self {
            behind: 0,
            character,
            loose: Some(mark.advance),
            mark,
            moves: Some(mark.advance),
            shift: [Fixed::default(); 2],
        }
    }

    /// How far its glyph is drawn in text space from where the advances put it, at `size` in
    /// `settings`: `Tc` moves no mark off its base.
    pub(super) fn placed(&self, settings: &Settings, size: Fixed) -> Point {
        let [advance, rise] = self.shift;
        let shift = Mark {
            advance,
            rise,
            ..self.mark
        };
        let spacing = settings.character.bits().saturating_mul(self.behind);
        shift.moves(settings, size, Fixed::from_bits(spacing.saturating_neg()))
    }
}

/// The code of `own` for `character`, where it has one.
///
/// # Errors
///
/// As [`coded`].
pub(super) fn beside(
    run: &mut Run<'_, '_>,
    own: &font::Font,
    character: char,
) -> Result<Option<Mark>, PdfError> {
    Ok(coded(run, own, character)?.map(|found| Mark {
        advance: found.code.advance,
        divisor: own.divisor(),
        font: None,
        given: found.given,
        length: found.code.length,
        rise: found.code.rise,
        spaced: found.code.spaced,
    }))
}

/// The bytes of `code`, two where `composite`, then zeros.
fn bytes(code: u16, composite: bool) -> [u8; 4] {
    let [high, low] =
        [code >> 8_u32, code & 0xff].map(|byte| u8::try_from(byte).unwrap_or_default());
    if composite {
        [high, low, 0, 0]
    } else {
        [low, 0, 0, 0]
    }
}

/// `value`, with 16 fraction bits.
const fn units(value: i64) -> Fixed {
    Fixed::from_bits(value.saturating_mul(1_i64 << 16_u32))
}
