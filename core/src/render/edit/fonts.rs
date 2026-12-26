//! The codes new characters are written with (ISO 32000-2:2020, 9.6.5, 9.7, 9.10.3).

use alloc::collections::{BTreeMap, BTreeSet};

use crate::PdfError;
use crate::embedding::Codes;
use crate::font_program::script;
use crate::objects::ObjectId;
use crate::page::text::Font;
use crate::render::edit::view::Mark;
use crate::render::fixed::Fixed;
use crate::render::interpret::Run;
use crate::render::text::font::coding::coded;
use crate::render::text::font::{self, THOUSAND};

/// Chooses the codes.
pub(super) struct Fonts<'request> {
    /// The codes of the added fonts, by their index.
    pub codes: BTreeMap<usize, Codes>,
    /// Their objects, once used, by their index.
    pub ids: Vec<Option<ObjectId>>,
    /// The codes found in `list`, by character.
    pub known: BTreeMap<char, Mark>,
    /// The fonts to draw in, each for those characters the ones before lack.
    pub list: &'request [Font],
    /// The codes shown, each after the index of its font.
    pub shown: BTreeSet<(usize, [u8; 4])>,
}

impl<'request> Fonts<'request> {
    /// `character` in the first of the fonts that has it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) where none has it, else as [`Font::glyph`].
    fn drawn(&mut self, run: &Run<'_, '_>, character: char) -> Result<Mark, PdfError> {
        if let Some(found) = self.known.get(&character) {
            return Ok(*found);
        }
        for (index, listed) in self.list.iter().enumerate() {
            let objects = run.job.objects;
            let found = listed.glyph(objects, character, index, &mut self.codes)?;
            let Some(glyph) = found else {
                continue;
            };
            let composite = listed.is_added();
            let mark = Mark {
                advance: Fixed::from_bits(glyph.units.saturating_mul(1_i64 << 16_u32)),
                divisor: THOUSAND,
                font: Some(index),
                given: bytes(glyph.code, composite),
                length: if composite { 2 } else { 1 },
                rise: Fixed::default(),
                spaced: !composite && character == ' ',
            };
            let _none: Option<Mark> = self.known.insert(character, mark);
            return Ok(mark);
        }
        Err(run.job.unsupported())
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
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) where no font has it or it is [`script::refused`], else as [`coded`] and [`Font::glyph`].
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
            shown: BTreeSet::new(),
        }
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
