//! What embedding an sfnt takes of its tables, each checked (ISO/IEC 14496-22; ISO 32000-2:2020, 9.8, 9.9).

use alloc::sync::Arc;

use crate::font_program::truetype::{Tables, matches};
use crate::font_program::{cff, field, short, size};

/// The bytes a file of a format that is not embedded begins with: a collection, WOFF, WOFF2 and
/// Type 1, bare, in an sfnt or in segments.
const FOREIGN: [&[u8]; 6] = [b"ttcf", b"wOFF", b"wOF2", b"%!", b"typ1", b"\x80\x01"];

/// The longest PostScript name taken (PDF Reference 1.7, Appendix C).
const NAME: usize = 127;

/// The tables of glyphs as bitmaps.
const PICTURES: [&[u8]; 3] = [b"CBDT", b"EBDT", b"sbix"];

/// What a font's tables say of it, in units of [`Self::units`] an em.
pub(crate) struct Facts {
    /// The counterclockwise angle of its stems, with 16 fraction bits.
    pub angle: i32,
    /// `head`'s box: left, bottom, right and top.
    pub bounds: [i16; 4],
    /// The height of its capitals, where given.
    pub capitals: Option<i16>,
    /// Whether every glyph is as wide.
    pub monospaced: bool,
    /// Its PostScript name.
    pub name: Arc<str>,
    /// `hhea`'s descender and ascender; both 0, the bottom and top of `bounds`.
    pub reach: [i16; 2],
    /// Whether only some glyphs may be embedded.
    pub subset: bool,
    /// `head`'s checksum adjustment.
    pub sum: u32,
    /// Units of the em.
    pub units: u16,
}

/// Why a font file cannot be embedded.
#[derive(Clone, Copy)]
pub(crate) enum Refusal {
    /// It is no font, or a table is missing or damaged.
    Broken,
    /// It is of another format or forbids it.
    Unsupported,
}

/// Whether each `cmap` subtable of a format that is read lies in `cmap`.
fn covers(cmap: &[u8]) -> Option<bool> {
    let records = usize::from(short(cmap, 2)?);
    for index in 0..records {
        let at = index.checked_mul(8)?.checked_add(8)?;
        let subtable = cmap.get(size(field(cmap, at, 4)?)..)?;
        let length = match short(subtable, 0)? {
            0 | 4 | 6 => usize::from(short(subtable, 2)?),
            12 => size(field(subtable, 4, 4)?),
            _ => 0,
        };
        if length > subtable.len() {
            return Some(false);
        }
    }
    Some(true)
}

/// Whether `loca`, of 32-bit offsets where `long`, gives `count` glyphs that lie in `glyf` in order.
fn holds(glyf: &[u8], loca: &[u8], (count, long): (u16, bool)) -> Option<bool> {
    let (width, scale) = if long { (4, 1) } else { (2, 2) };
    let mut last = 0_usize;
    for index in 0..=usize::from(count) {
        let offset = size(field(loca, index.checked_mul(width)?, width)?).checked_mul(scale)?;
        if offset < last {
            return Some(false);
        }
        last = offset;
    }
    // The last glyph may lack its padding.
    Some(last <= glyf.len().checked_next_multiple_of(scale)?)
}

/// The first PostScript name, name ID 6, of the `name` table `data` that a PDF name can be (5.2.6).
fn named(data: &[u8]) -> Option<String> {
    let storage = usize::from(short(data, 4)?);
    (0..usize::from(short(data, 2)?)).find_map(|index| {
        let at = index.checked_mul(12)?.checked_add(6)?;
        let value = |offset: usize| short(data, at.checked_add(offset)?);
        let wide = match value(0)? {
            0 | 3 => true,
            1 => false,
            _ => return None,
        };
        let length = usize::from(value(8)?);
        if value(6)? != 6 || length > NAME.saturating_mul(2) {
            return None;
        }
        let start = storage.checked_add(usize::from(value(10)?))?;
        let given = data.get(start..start.checked_add(length)?)?;
        let text = if wide {
            String::from_utf16(
                &given
                    .chunks(2)
                    .map(|unit| short(unit, 0).unwrap_or_default())
                    .collect::<Vec<u16>>(),
            )
            .ok()?
        } else {
            String::from_utf8(given.to_vec()).ok()?
        };
        let usable = (1..=NAME).contains(&text.len())
            && text
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && !b"%()/<>[]{}".contains(&byte));
        usable.then_some(text)
    })
}

/// What the font file `bytes` says of itself.
///
/// # Errors
///
/// [`Refusal::Unsupported`] for a collection, WOFF, WOFF2, Type 1 or a bare CFF, `CFF2` or bitmap glyphs only, or `fsType` allowing no embedding of outlines, [`Refusal::Broken`] for no font or a table missing or damaged; a `CFF` table is not looked into.
pub(crate) fn read(bytes: &[u8]) -> Result<Facts, Refusal> {
    if FOREIGN.iter().any(|magic| bytes.starts_with(magic)) || cff::matches(bytes) {
        return Err(Refusal::Unsupported);
    }
    let listed = tags(bytes)
        .filter(|_found| matches(bytes))
        .ok_or(Refusal::Broken)?;
    let tables = Tables::read(bytes, 0).ok_or(Refusal::Broken)?;
    let blank = tables.glyf.is_none_or(|span| span.length == 0);
    let pictured = blank && PICTURES.iter().any(|tag| listed.contains(tag));
    if listed.contains(&b"CFF2".as_slice()) || (pictured && tables.compact.is_none()) {
        return Err(Refusal::Unsupported);
    }
    let rights = match tables.rights {
        Some(span) => span
            .of(bytes)
            .and_then(|data| short(data, 8))
            .ok_or(Refusal::Broken)?,
        None => 0,
    };
    // Restricted licence, bitmap embedding only.
    if rights & 0x202 != 0 {
        return Err(Refusal::Unsupported);
    }
    told(bytes, &tables, rights & 0x100 == 0).ok_or(Refusal::Broken)
}

/// The tags of the table directory of the sfnt `bytes`; none where it is cut, a table lies past the
/// end or it has more than its `searchRange` counts, 16 bytes each (5.2).
fn tags(bytes: &[u8]) -> Option<Vec<&[u8]>> {
    let count = short(bytes, 4).filter(|count| *count < 0x1000)?;
    (0..usize::from(count))
        .map(|index| {
            let at = index.checked_mul(16)?.checked_add(12)?;
            let first = size(field(bytes, at.checked_add(8)?, 4)?);
            let length = size(field(bytes, at.checked_add(12)?, 4)?);
            let _table: &[u8] = bytes.get(first..first.checked_add(length)?)?;
            bytes.get(at..at.checked_add(4)?)
        })
        .collect()
}

/// What `tables` of `bytes` say, `subset` allowed; none where one needed is missing or damaged.
fn told(bytes: &[u8], tables: &Tables, subset: bool) -> Option<Facts> {
    let (head, hhea) = (tables.head?.of(bytes)?, tables.hhea?.of(bytes)?);
    let signed = |data: &[u8], at: usize| short(data, at).map(u16::cast_signed);
    let units = short(head, 18).filter(|units| (16..=0x4000).contains(units))?;
    let long = short(head, 50)? != 0;
    let count = short(tables.maxp?.of(bytes)?, 4).filter(|count| *count > 0)?;
    let advances = short(hhea, 34).filter(|given| *given > 0)?;
    let widths = tables.hmtx?.of(bytes)?;
    let whole = widths.len() >= usize::from(advances).checked_mul(4)?
        && covers(tables.cmap?.of(bytes)?)?
        && match tables.glyf {
            Some(span) => holds(span.of(bytes)?, tables.loca?.of(bytes)?, (count, long))?,
            None => tables.compact.is_some(),
        };
    if !whole {
        return None;
    }
    let bounds = [
        signed(head, 36)?,
        signed(head, 38)?,
        signed(head, 40)?,
        signed(head, 42)?,
    ];
    let [_, bottom, _, top] = bounds;
    let reach = match [signed(hhea, 6)?, signed(hhea, 4)?] {
        [0, 0] => [bottom, top],
        given => given,
    };
    let post = tables.post.and_then(|span| span.of(bytes));
    let posted = |at: usize| post.and_then(|data| field(data, at, 4)).unwrap_or(0);
    let capitals = tables
        .rights
        .and_then(|span| span.of(bytes))
        .filter(|data| short(data, 0).is_some_and(|version| version >= 2))
        .and_then(|data| signed(data, 88));
    Some(Facts {
        angle: posted(4).cast_signed(),
        bounds,
        capitals,
        monospaced: posted(12) != 0,
        name: named(tables.name?.of(bytes)?)?.into(),
        reach,
        subset,
        sum: field(head, 8, 4)?,
        units,
    })
}
