//! Embedded font programs: Type 1, CFF, TrueType and OpenType (ISO 32000-2:2020, 9.9).

mod cff;
mod charstring;
pub(crate) mod encoding;
pub(crate) mod joining;
pub(crate) mod script;
pub(crate) mod shape;
pub(crate) mod subset;
pub(crate) mod truetype;
mod type1;

use crate::pull::number;
use crate::render::fixed::{quotient, saturated};
use crate::writer::highest_first;

/// The bytes a program's fixed tables take, about.
const BESIDE: u64 = 0x2000;

/// Work of a glyph a program's reading lists.
const GLYPH_WORK: u64 = 16;

/// One, with 16 fraction bits.
const ONE: i64 = 0x1_0000;

/// The `FontMatrix` of a program that gives none: a thousandth.
const THOUSANDTH: [i64; 6] = [4_294_967, 0, 0, 4_294_967, 0, 0];

/// Why a program or a glyph cannot be used.
pub(crate) enum Fault {
    /// It breaks its format.
    Broken,
    /// It passes a limit.
    Limit,
}

/// Draws nothing.
pub(crate) struct Ignored;

impl Outline for Ignored {
    fn close(&mut self) {}

    fn curve(&mut self, _points: [[i32; 2]; 3]) {}

    fn line(&mut self, _to: [i32; 2]) {}

    fn start(&mut self, _at: [i32; 2]) {}
}

/// A program's format and what was read of it.
enum Kind {
    /// A bare CFF font.
    Cff(cff::Font),
    /// An sfnt, and its CFF table where that holds the glyphs.
    Sfnt(truetype::Font, Option<cff::Font>),
    /// A Type 1 font.
    Type1(type1::Font),
}

/// Receives an outline, in font units with 16 fraction bits; quadratic curves arrive as cubics.
pub(crate) trait Outline {
    /// Closes the subpath.
    fn close(&mut self);

    /// Adds a cubic Bezier curve.
    fn curve(&mut self, points: [[i32; 2]; 3]);

    /// Adds a line.
    fn line(&mut self, to: [i32; 2]);

    /// Starts a subpath.
    fn start(&mut self, at: [i32; 2]);
}

/// A font program, held whole. Glyph 0 is `.notdef`.
pub(crate) struct Program {
    /// Its bytes; a Type 1 program's are decrypted.
    bytes: Vec<u8>,
    /// Whether reading it passed over a flaw.
    damaged: bool,
    /// What it is.
    kind: Kind,
}

impl Program {
    /// The advance of `glyph` in glyph space, with 16 fraction bits; returns the steps it took,
    /// after an error beside it.
    ///
    /// # Errors
    ///
    /// [`Fault::Broken`] for a missing or damaged glyph or one without a width, [`Fault::Limit`] past a limit, with the steps taken.
    pub(crate) fn advance(&self, glyph: u32) -> Result<(i64, u64), (Fault, u64)> {
        match self.kind {
            Kind::Cff(ref font) | Kind::Sfnt(_, Some(ref font)) => font.advance(&self.bytes, glyph),
            Kind::Sfnt(ref font, None) => font.advance(&self.bytes, glyph),
            Kind::Type1(ref font) => font.advance(&self.bytes, glyph),
        }
    }

    /// The `FontBBox` a CFF program gives, with 32 fraction bits.
    pub(crate) const fn bbox(&self) -> Option<[i64; 4]> {
        match self.compact() {
            Some(font) => font.bbox(),
            None => None,
        }
    }

    /// The glyph of `code` in the built-in encoding; for TrueType, 9.6.5.4's way for symbolic fonts.
    pub(crate) fn built_in(&self, code: u8) -> Option<u32> {
        let found = match self.kind {
            Kind::Cff(ref font) => font.built_in(code),
            Kind::Sfnt(ref sfnt, Some(ref font)) => font
                .built_in(code)
                .or_else(|| sfnt.coded(&self.bytes, code)),
            Kind::Sfnt(ref sfnt, None) if !sfnt.has_cmap() => Some(u32::from(code)),
            Kind::Sfnt(ref sfnt, None) => sfnt.coded(&self.bytes, code),
            Kind::Type1(ref font) => return font.built_in(code),
        };
        self.glyph(found?)
    }

    /// The bytes it was read from, but a Type 1 program's decrypted.
    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Each glyph a viewer may choose for `code`, named `name`, of an sfnt program; none for
    /// another (9.6.5.4).
    pub(crate) fn choices(&self, name: Option<&[u8]>, code: u8) -> Vec<u32> {
        let Kind::Sfnt(ref sfnt, _) = self.kind else {
            return Vec::new();
        };
        let mut found = sfnt.choices(&self.bytes, name, code);
        found.retain(|glyph| *glyph < self.glyphs());
        found
    }

    /// The glyph of `cid`: through a CID-keyed charset, else the same number (9.7.4.2).
    pub(crate) fn cid(&self, cid: u32) -> Option<u32> {
        let keyed = self.compact().filter(|font| font.is_keyed());
        keyed.map_or_else(|| self.glyph(cid), |font| font.cid(cid))
    }

    /// The CID of each glyph of a CID-keyed program, 0 for one no CID selects; none for another
    /// (9.7.4.2).
    pub(crate) fn cids(&self) -> Option<Vec<u16>> {
        self.compact()
            .filter(|font| font.is_keyed())
            .map(cff::Font::cids)
    }

    /// Its CFF data.
    const fn compact(&self) -> Option<&cff::Font> {
        match self.kind {
            Kind::Cff(ref font) | Kind::Sfnt(_, Some(ref font)) => Some(font),
            Kind::Sfnt(_, None) | Kind::Type1(_) => None,
        }
    }

    /// `index`, when it is a glyph's.
    fn glyph(&self, index: u32) -> Option<u32> {
        (index < self.glyphs()).then_some(index)
    }

    /// How many glyphs it has.
    pub(crate) fn glyphs(&self) -> u32 {
        match self.kind {
            Kind::Cff(ref font) | Kind::Sfnt(_, Some(ref font)) => font.glyphs(),
            Kind::Sfnt(ref font, None) => font.glyphs(),
            Kind::Type1(ref font) => font.glyphs(),
        }
    }

    /// The bytes it holds: the data, and the tables read of it for its glyphs, names and routines.
    pub(crate) fn held(&self) -> u64 {
        let (copies, tables) = match self.kind {
            Kind::Cff(ref font) => (1, font.held()),
            Kind::Sfnt(ref sfnt, ref compact) => {
                let more = compact.as_ref().map_or(0, cff::Font::held);
                (1, sfnt.held().saturating_add(more))
            }
            Kind::Type1(ref font) => (2, font.held()),
        };
        u64::try_from(self.bytes.capacity())
            .unwrap_or(u64::MAX)
            .saturating_mul(copies)
            .saturating_add(tables)
            .saturating_add(BESIDE)
    }

    /// Whether its outlines are of CFF.
    pub(crate) const fn is_compact(&self) -> bool {
        self.compact().is_some()
    }

    /// Whether reading it passed over a flaw.
    pub(crate) const fn is_damaged(&self) -> bool {
        self.damaged
    }

    /// Whether each charstring of a CFF program lies in it.
    pub(crate) fn is_whole(&self) -> bool {
        self.compact().is_none_or(|font| font.is_whole(&self.bytes))
    }

    /// The glyph of `character` in the `cmap` table `table`.
    pub(crate) fn mapped(&self, table: Table, character: u32) -> Option<u32> {
        let Kind::Sfnt(ref sfnt, _) = self.kind else {
            return None;
        };
        self.glyph(sfnt.mapped(&self.bytes, table, character)?)
    }

    /// The glyph's `FontMatrix`, with 32 fraction bits.
    pub(crate) fn matrix(&self, glyph: u32) -> [i64; 6] {
        let found = match self.kind {
            Kind::Cff(ref font) => font.matrix(&self.bytes, glyph),
            Kind::Sfnt(ref sfnt, ref compact) => compact
                .as_ref()
                .and_then(|font| font.matrix(&self.bytes, glyph))
                .or_else(|| sfnt.matrix()),
            Kind::Type1(ref font) => Some(font.matrix()),
        };
        found.unwrap_or(THOUSANDTH)
    }

    /// The advance `hmtx` gives `glyph`, in font units (ISO/IEC 14496-22, 5.2.4).
    pub(crate) fn measured(&self, glyph: u32) -> Option<i64> {
        let Kind::Sfnt(ref sfnt, _) = self.kind else {
            return None;
        };
        let advance = sfnt.advance(&self.bytes, glyph).ok()?;
        Some(advance.0 >> 16_u32)
    }

    /// Where the table directory of its font lies: past 0 in a collection's.
    pub(crate) const fn member(&self) -> usize {
        match self.kind {
            Kind::Sfnt(ref font, _) => font.directory(),
            Kind::Cff(_) | Kind::Type1(_) => 0,
        }
    }

    /// The glyph called `name`; for TrueType through the `cmap`, then `post` (9.6.5.4).
    pub(crate) fn named(&self, name: &[u8]) -> Option<u32> {
        if let Kind::Type1(ref font) = self.kind {
            return font.named(&self.bytes, name);
        }
        if name == b".notdef" {
            return self.glyph(0);
        }
        let charset = self
            .compact()
            .and_then(|font| font.named(&self.bytes, name));
        let found = charset.or_else(|| match self.kind {
            Kind::Sfnt(ref sfnt, _) => sfnt.named(&self.bytes, name),
            Kind::Cff(_) | Kind::Type1(_) => None,
        });
        self.glyph(found?)
    }

    /// Each glyph a CFF program names and its name.
    pub(crate) fn names(&self) -> impl Iterator<Item = (&[u8], u32)> {
        self.compact()
            .into_iter()
            .flat_map(|font| font.names(&self.bytes))
    }

    /// Passes the outline of `glyph` to `out`; returns the steps it took, after an error beside it,
    /// and whether the outline was kept from a damaged glyph. After an error, what came is to be
    /// dropped.
    ///
    /// # Errors
    ///
    /// [`Fault::Broken`] for a missing or damaged glyph or [`Fault::Limit`] past a limit, with the steps taken.
    pub(crate) fn outline(
        &self,
        glyph: u32,
        out: &mut dyn Outline,
    ) -> Result<(u64, bool), (Fault, u64)> {
        match self.kind {
            Kind::Cff(ref font) | Kind::Sfnt(_, Some(ref font)) => font
                .outline(&self.bytes, glyph, out)
                .map(|steps| (steps, false)),
            Kind::Sfnt(ref font, None) => font.outline(&self.bytes, glyph, out),
            Kind::Type1(ref font) => font
                .outline(&self.bytes, glyph, out)
                .map(|steps| (steps, false)),
        }
    }

    /// The program in `bytes`, whatever its dictionary calls it, of a collection the font named
    /// `wanted`; adds the work reading it took past its bytes to `spent`, though it fails.
    ///
    /// # Errors
    ///
    /// [`Fault::Broken`] for a damaged program, [`Fault::Limit`] past 4 GiB or a limit of its format.
    pub(crate) fn parse(
        mut bytes: Vec<u8>,
        wanted: Option<&[u8]>,
        spent: &mut u64,
    ) -> Result<Self, Fault> {
        // Spans count in 32 bits.
        let Ok(length) = u32::try_from(bytes.len()) else {
            return Err(Fault::Limit);
        };
        // A collection is no program 9.9 lists.
        let mut damaged = is_collection(&bytes);
        let kind = if truetype::matches(&bytes) {
            let mut font = truetype::Font::parse(&bytes, wanted, spent)?;
            let compact = match font.compact() {
                Some(span) => {
                    let compact = cff::Font::parse(&bytes, span, spent)?;
                    damaged |= compact.is_damaged();
                    font.name(&bytes, compact.glyphs(), spent);
                    Some(compact)
                }
                None => None,
            };
            Kind::Sfnt(font, compact)
        } else if cff::matches(&bytes) {
            let whole = Span { at: 0, length };
            let font = cff::Font::parse(&bytes, whole, spent)?;
            damaged = font.is_damaged();
            Kind::Cff(font)
        } else {
            Kind::Type1(type1::Font::parse(&mut bytes, spent)?)
        };
        Ok(Self {
            bytes,
            damaged,
            kind,
        })
    }

    /// Each code's text: by its name in the built-in encoding, or for TrueType outlines by the
    /// glyph `glyphs` gives it; adds the work to `spent`.
    pub(crate) fn texts(&self, glyphs: &[Option<u32>], spent: &mut u64) -> Vec<Option<char>> {
        let names = match self.kind {
            Kind::Cff(ref font) | Kind::Sfnt(_, Some(ref font)) => {
                font.code_names(&self.bytes, spent)
            }
            Kind::Sfnt(ref font, None) => return font.texts(&self.bytes, glyphs, spent),
            Kind::Type1(ref font) => (0..=u8::MAX)
                .map(|code| font.code_name(&self.bytes, code))
                .collect(),
        };
        names
            .into_iter()
            .map(|name| name.and_then(encoding::text))
            .collect()
    }
}

/// Where a piece of a program lies.
#[derive(Clone, Copy, Default)]
pub(crate) struct Span {
    /// Its first byte.
    at: u32,
    /// Its length.
    length: u32,
}

impl Span {
    /// The span of `length` bytes from `at`, cut at `end`.
    fn clipped(at: usize, length: usize, end: usize) -> Self {
        let first = at.min(end);
        let kept = length.min(end.saturating_sub(first));
        Self {
            at: u32::try_from(first).unwrap_or(0),
            length: u32::try_from(kept).unwrap_or(0),
        }
    }

    /// The position past it.
    fn end(self) -> usize {
        self.start().saturating_add(size(self.length))
    }

    /// Its bytes in `bytes`.
    fn of(self, bytes: &[u8]) -> Option<&[u8]> {
        bytes.get(self.start()..self.end())
    }

    /// Its first position.
    fn start(self) -> usize {
        size(self.at)
    }
}

/// A character set of a `cmap` table.
#[derive(Clone, Copy)]
pub(crate) enum Table {
    /// Macintosh Roman (1, 0).
    MacRoman,
    /// Windows symbol (3, 0).
    Symbol,
    /// Unicode.
    Unicode,
}

/// `value` saturated to what an outline carries.
fn coordinate(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
}

/// The decimal number `text`, with 32 fraction bits.
fn decimal(text: &[u8]) -> Option<i64> {
    let (negative, unsigned) = signed(text);
    let mark = unsigned
        .iter()
        .position(|byte| matches!(*byte, b'e' | b'E'));
    let split = mark.unwrap_or(unsigned.len());
    let (mut mantissa, mut scale) = (0_i128, 0_i32);
    let (mut seen, mut fraction) = (false, false);
    for byte in unsigned.get(..split)? {
        match *byte {
            b'.' if !fraction => fraction = true,
            b'0'..=b'9' => {
                seen = true;
                // Digits past the 18 that are kept only move the point.
                if mantissa < 100_000_000_000_000_000 {
                    let digit = i128::from(byte.wrapping_sub(b'0'));
                    mantissa = mantissa.saturating_mul(10).saturating_add(digit);
                    scale = scale.saturating_sub(i32::from(fraction));
                } else {
                    scale = scale.saturating_add(i32::from(!fraction));
                }
            }
            _ => return None,
        }
    }
    if let Some(at) = mark {
        let (below, digits) = signed(unsigned.get(at.saturating_add(1)..)?);
        let mut power = 0_i32;
        for byte in digits {
            if !byte.is_ascii_digit() {
                return None;
            }
            let digit = i32::from(byte.wrapping_sub(b'0'));
            power = power.saturating_mul(10).saturating_add(digit);
        }
        let change = if below { power.saturating_neg() } else { power };
        scale = scale.saturating_add(change);
    }
    if !seen {
        return None;
    }
    let factor = 10_i128.checked_pow(scale.unsigned_abs());
    let wide = mantissa.saturating_mul(1_i128 << 32_u32);
    let bits = if scale < 0_i32 {
        factor
            .and_then(|divisor| quotient(wide, divisor))
            .map_or(0, saturated)
    } else if mantissa == 0 {
        0
    } else {
        saturated(wide.saturating_mul(factor.unwrap_or(i128::MAX)))
    };
    Some(if negative {
        bits.saturating_neg()
    } else {
        bits
    })
}

/// The integer that `first` and the bytes after it encode, as DICTs and charstrings share it: 28, then
/// 32 to 254 (Adobe TN 5176, Table 3; TN 5177, 3.2); and the bytes after it.
fn encoded(first: u8, rest: &[u8]) -> Option<(i64, &[u8])> {
    let length = match first {
        28 => 2,
        247..=254 => 1,
        32..=246 => 0,
        _ => return None,
    };
    let (read, after) = rest.split_at_checked(length)?;
    let code = i64::from(first);
    let bits = number(read);
    let low = i64::from(bits);
    let value = match first {
        28 => i64::from(u16::try_from(bits).ok()?.cast_signed()),
        247..=250 => (code.saturating_sub(247) << 8_u32)
            .saturating_add(low)
            .saturating_add(108),
        251..=254 => (code.saturating_sub(251) << 8_u32)
            .saturating_add(low)
            .saturating_add(108)
            .saturating_neg(),
        _ => code.saturating_sub(139),
    };
    Some((value, after))
}

/// The big-endian number of `width` bytes at `at`.
fn field(bytes: &[u8], at: usize, width: usize) -> Option<u32> {
    bytes.get(at..at.checked_add(width)?).map(number)
}

/// Whether `bytes` hold a TrueType collection (ISO/IEC 14496-22, 5.1).
pub(crate) fn is_collection(bytes: &[u8]) -> bool {
    bytes.starts_with(b"ttcf")
}

/// Appends `value` in `width` bytes, highest first; none when it does not fit.
fn put(out: &mut Vec<u8>, value: usize, width: usize) -> Option<()> {
    let wide = u64::try_from(value).ok()?;
    let bits = u32::try_from(width).ok()?.checked_mul(8)?;
    if wide.checked_shr(bits).unwrap_or_default() != 0 {
        return None;
    }
    highest_first(out, wide, width);
    Some(())
}

/// The 16-bit number at `at`.
fn short(bytes: &[u8], at: usize) -> Option<u16> {
    u16::try_from(field(bytes, at, 2)?).ok()
}

/// Whether `text` has a minus, and the rest of it.
fn signed(text: &[u8]) -> (bool, &[u8]) {
    text.strip_prefix(b"-").map_or_else(
        || (false, text.strip_prefix(b"+").unwrap_or(text)),
        |rest| (true, rest),
    )
}

/// `value` as an offset or a count.
fn size(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

/// The product of numbers with 16 fraction bits.
fn times(left: i64, right: i64) -> i64 {
    let product = i128::from(left).saturating_mul(i128::from(right));
    saturated(product.saturating_add(0x8000) >> 16_u32)
}
