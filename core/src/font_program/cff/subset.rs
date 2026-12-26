//! A CFF program whose charstrings not used only end, each glyph keeping its number (Adobe
//! Technical Note 5176; TN 5177).

use alloc::collections::{BTreeMap, BTreeSet};
use core::cell::RefCell;

use crate::PdfError;
use crate::font_program::cff::{DICTS, Font, Index, View, walk};
use crate::font_program::charstring::{self, Dialect, Source};
use crate::font_program::encoding::{self, STANDARD_ENCODING};
use crate::font_program::{Fault, Ignored, field, put, short, size};

/// A charstring of `endchar` alone (TN 5177, 4.1).
const END: [u8; 1] = [14];

/// The most font DICTs kept, as the parser reads them: `FDSelect` names each in a byte, so no glyph
/// names one past them (TN 5176, 19).
const FONTS: usize = 256;

/// A DICT's entry as written.
struct Entry<'font> {
    /// Its operands.
    operands: &'font [u8],
    /// Its operator, an escaped one from `0x0C00`.
    operator: u16,
}

/// The parts of a program a rebuild moves.
struct Layout<'font> {
    /// The bytes the new `CharStrings` INDEX takes.
    chars: usize,
    /// A charset not predefined.
    charset: Option<&'font [u8]>,
    /// An encoding not predefined.
    coding: Option<&'font [u8]>,
    /// The font DICTs.
    fonts: Vec<Outer<'font>>,
    /// Whether CID-keyed.
    keyed: bool,
    /// The Private DICTs.
    privates: Vec<Private<'font>>,
    /// `FDSelect`.
    select: Option<&'font [u8]>,
    /// Where the Top DICT INDEX, the String INDEX and what follows the Global Subr INDEX start.
    spans: [usize; 3],
    /// The Top DICT.
    top: Outer<'font>,
}

/// A Top or font DICT.
struct Outer<'font> {
    /// Its entries.
    entries: Vec<Entry<'font>>,
    /// Its Private DICT's place in [`Layout::privates`].
    private: Option<usize>,
}

/// A glyph's surroundings, noting the parts an accented character takes.
struct Parts<'font> {
    /// The codes of the parts taken.
    codes: RefCell<Vec<u8>>,
    /// The glyph's surroundings.
    view: View<'font>,
}

impl Source for Parts<'_> {
    fn component(&self, code: u8) -> Option<&[u8]> {
        self.codes.borrow_mut().push(code);
        self.view.component(code)
    }

    fn routine(&self, global: bool, index: i64) -> Option<&[u8]> {
        self.view.routine(global, index)
    }
}

/// A piece of a program rebuilt.
enum Piece<'piece> {
    /// Bytes as they are written.
    Bytes(&'piece [u8]),
    /// The new `CharStrings` INDEX.
    Chars,
}

/// Where the parts after the Global Subr INDEX go.
#[derive(Default)]
struct Places {
    /// The `CharStrings` INDEX.
    chars: usize,
    /// The charset.
    charset: usize,
    /// The encoding.
    coding: usize,
    /// The `FDArray` INDEX.
    fonts: usize,
    /// Each Private DICT's length and position.
    privates: Vec<[usize; 2]>,
    /// The `FDSelect`.
    select: usize,
}

/// A Private DICT and its local subroutines.
struct Private<'font> {
    /// Its entries.
    entries: Vec<Entry<'font>>,
    /// Its local subroutines' INDEX.
    routines: Option<&'font [u8]>,
}

/// Private DICTs, and where each is by its length and position.
type Privates<'font> = (Vec<Private<'font>>, BTreeMap<[usize; 2], usize>);

/// A program rebuilt, of a length known before it is written.
pub(crate) struct Rebuilt<'font> {
    /// The source's data.
    data: &'font [u8],
    /// The source.
    font: &'font Font,
    /// Whether each glyph is kept.
    kept: Vec<bool>,
    /// Its parts.
    layout: Layout<'font>,
    /// The bytes it takes.
    length: usize,
    /// The Top DICT INDEX, the `FDArray` INDEX and the Private DICTs, placed.
    parts: Vec<Vec<u8>>,
}

impl Rebuilt<'_> {
    /// The bytes it takes.
    pub(crate) const fn length(&self) -> usize {
        self.length
    }

    /// The bytes `piece` takes.
    const fn measured(&self, piece: &Piece<'_>) -> usize {
        match *piece {
            Piece::Bytes(bytes) => bytes.len(),
            Piece::Chars => self.layout.chars,
        }
    }

    /// Its pieces in order.
    fn pieces(&self) -> Option<Vec<Piece<'_>>> {
        let layout = &self.layout;
        let [names, tops, globals] = layout.spans;
        let mut pieces = vec![
            Piece::Bytes(self.data.get(..names)?),
            Piece::Bytes(self.parts.first()?),
            Piece::Bytes(self.data.get(tops..globals)?),
        ];
        pieces.extend(
            [layout.charset, layout.coding, layout.select]
                .into_iter()
                .flatten()
                .map(Piece::Bytes),
        );
        pieces.push(Piece::Chars);
        if layout.keyed {
            pieces.push(Piece::Bytes(self.parts.get(1)?));
        }
        for (private, dictionary) in layout.privates.iter().zip(self.parts.get(2..)?) {
            pieces.extend([
                Piece::Bytes(dictionary),
                Piece::Bytes(private.routines.unwrap_or_default()),
            ]);
        }
        Some(pieces)
    }

    /// Appends it to `out`; none when it is broken.
    pub(crate) fn write(&self, out: &mut Vec<u8>) -> Option<()> {
        let start = out.len();
        let glyphs = usize::from(self.font.glyphs.count);
        let item = |glyph: usize| charstring(self.font, self.data, &self.kept, glyph);
        for piece in self.pieces()? {
            match piece {
                Piece::Bytes(bytes) => out.extend_from_slice(bytes),
                Piece::Chars => indexed(out, glyphs, &item)?,
            }
        }
        (out.len() == start.checked_add(self.length)?).then_some(())
    }
}

/// The bytes the charset of `glyphs` at `at` takes (TN 5176, 13).
fn charset_length(data: &[u8], at: usize, glyphs: usize) -> Option<usize> {
    let wide = match *data.get(at)? {
        0 => return glyphs.checked_sub(1)?.checked_mul(2)?.checked_add(1),
        1 => 1,
        2 => 2,
        _ => return None,
    };
    let (mut cursor, mut covered) = (at.checked_add(1)?, 1_usize);
    while covered < glyphs {
        let left = size(field(data, cursor.checked_add(2)?, wide)?);
        cursor = cursor.checked_add(2)?.checked_add(wide)?;
        covered = covered.checked_add(left)?.checked_add(1)?;
    }
    cursor.checked_sub(at)
}

/// The charstring of `glyph` of the program `data` of `font` rebuilt keeping those `kept`: its own
/// where kept, else one only ending.
fn charstring<'font>(
    font: &Font,
    data: &'font [u8],
    kept: &[bool],
    glyph: usize,
) -> Option<&'font [u8]> {
    if *kept.get(glyph)? {
        font.glyphs.object(data, glyph)
    } else {
        Some(END.as_slice())
    }
}

/// The DICT of `entries`, with the operands `moved` gives in place of an entry's own, written
/// as 32-bit integers so that its length does not depend on them.
fn dict(
    entries: &[Entry<'_>],
    moved: &dyn Fn(&Entry<'_>) -> Option<Vec<usize>>,
) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for entry in entries {
        if let Some(values) = moved(entry) {
            for value in values {
                out.push(29);
                put(
                    &mut out,
                    usize::try_from(i32::try_from(value).ok()?).ok()?,
                    4,
                )?;
            }
        } else {
            out.extend_from_slice(entry.operands);
        }
        if let Some(low) = entry.operator.checked_sub(0x0C00) {
            out.push(12);
            out.push(u8::try_from(low).ok()?);
        } else {
            out.push(u8::try_from(entry.operator).ok()?);
        }
    }
    Some(out)
}

/// The Top DICT INDEX, the `FDArray` INDEX and the Private DICTs of `layout` at `places`.
fn drafted(layout: &Layout<'_>, places: &Places) -> Option<Vec<Vec<u8>>> {
    let top = dict(&layout.top.entries, &|entry| {
        moved(layout, places, (&layout.top, true), entry)
    })?;
    let mut parts = vec![index(&[top.as_slice()])?];
    let own = layout
        .fonts
        .iter()
        .map(|outer| {
            dict(&outer.entries, &|entry| {
                moved(layout, places, (outer, false), entry)
            })
        })
        .collect::<Option<Vec<_>>>()?;
    parts.push(index(&own.iter().map(Vec::as_slice).collect::<Vec<_>>())?);
    for (at, private) in layout.privates.iter().enumerate() {
        let length = places.privates.get(at).map_or(0, |found| found[0]);
        let subroutines = |entry: &Entry<'_>| (entry.operator == 19).then(|| vec![length]);
        parts.push(dict(&private.entries, &subroutines)?);
    }
    Some(parts)
}

/// The bytes the encoding at `at` takes (TN 5176, 12).
fn encoding_length(data: &[u8], at: usize) -> Option<usize> {
    let format = *data.get(at)?;
    let count = usize::from(*data.get(at.checked_add(1)?)?);
    let each = match format & 0x7F {
        0 => 1,
        1 => 2,
        _ => return None,
    };
    let length = count.checked_mul(each)?.checked_add(2)?;
    if format & 0x80 == 0 {
        return Some(length);
    }
    let supplements = usize::from(*data.get(at.checked_add(length)?)?);
    length
        .checked_add(1)?
        .checked_add(supplements.checked_mul(3)?)
}

/// The entries of the DICT `data`, taken from what is `left` of the limit: one per operator,
/// where its first is, with its last's operands, as the parser takes; none when it is broken or
/// damaged (TN 5176, 4).
fn entries<'font>(data: &'font [u8], left: &mut usize) -> Option<Vec<Entry<'font>>> {
    *left = left.checked_sub(data.len())?;
    let mut found: Vec<Entry<'font>> = Vec::new();
    // Each operator's place in `found`: the plain ones, then the escaped.
    let mut slots = [usize::MAX; 0x200];
    let damaged = walk(data, |operator, operands, _values| {
        let slot = operator
            .checked_sub(0x0C00)
            .map_or(operator, |low| low | 0x100);
        let Some(place) = slots.get_mut(usize::from(slot)) else {
            return;
        };
        if let Some(entry) = found.get_mut(*place) {
            entry.operands = operands;
        } else {
            *place = found.len();
            found.push(Entry { operands, operator });
        }
    })
    .ok()?;
    (!damaged).then_some(found)
}

/// An INDEX of `items` (TN 5176, 5).
fn index(items: &[&[u8]]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    indexed(&mut out, items.len(), &|at| items.get(at).copied())?;
    Some(out)
}

/// The bytes an INDEX of `count` items, each `item` gives, takes and the bytes of each of its
/// offsets (TN 5176, 5).
fn index_size<'item>(
    count: usize,
    item: &dyn Fn(usize) -> Option<&'item [u8]>,
) -> Option<[usize; 2]> {
    if count == 0 {
        return Some([2, 0]);
    }
    let total = (0..count).try_fold(1_usize, |sum, at| sum.checked_add(item(at)?.len()))?;
    let width = match total {
        0..=0xFF => 1,
        0x100..=0xFFFF => 2,
        0x1_0000..=0xFF_FFFF => 3,
        _ => 4,
    };
    let offsets = count.checked_add(1)?.checked_mul(width)?;
    Some([offsets.checked_add(2)?.checked_add(total)?, width])
}

/// Appends an INDEX of `count` items, each `item` gives (TN 5176, 5).
fn indexed<'item>(
    out: &mut Vec<u8>,
    count: usize,
    item: &dyn Fn(usize) -> Option<&'item [u8]>,
) -> Option<()> {
    put(out, count, 2)?;
    if count == 0 {
        return Some(());
    }
    let [_, width] = index_size(count, item)?;
    out.push(u8::try_from(width).ok()?);
    let mut offset = 1_usize;
    put(out, offset, width)?;
    for at in 0..count {
        offset = offset.checked_add(item(at)?.len())?;
        put(out, offset, width)?;
    }
    for at in 0..count {
        out.extend_from_slice(item(at)?);
    }
    Some(())
}

/// Whether [`rebuilt`] can read the program of `font` in `bytes`, whatever glyphs it keeps.
pub(crate) fn is_separable(font: &Font, bytes: &[u8]) -> bool {
    let every = vec![true; usize::from(font.glyphs.count)];
    font.span
        .of(bytes)
        .is_some_and(|data| read(font, data, &every).is_some())
}

/// The glyphs to keep: those of `used`, `.notdef` and the parts of the accented ones (TN 5177,
/// Appendix C), `spend` taking the steps drawing them takes; none when one is broken.
///
/// # Errors
///
/// What `spend` fails with: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) once the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
fn kept(
    font: &Font,
    data: &[u8],
    used: &BTreeSet<u32>,
    spend: &dyn Fn(u64) -> Result<(), PdfError>,
) -> Result<Option<Vec<bool>>, PdfError> {
    let mut kept = vec![false; usize::from(font.glyphs.count)];
    let mut pending: Vec<u32> = used.iter().copied().chain([0]).collect();
    while let Some(glyph) = pending.pop() {
        let Some(slot) = kept.get_mut(size(glyph)).filter(|slot| !**slot) else {
            continue;
        };
        *slot = true;
        if font.keyed {
            continue;
        }
        let (Some(group), Some(code)) = (
            font.group(data, glyph),
            font.glyphs.object(data, size(glyph)),
        ) else {
            return Ok(None);
        };
        let parts = Parts {
            codes: RefCell::default(),
            view: View {
                data,
                font,
                routines: group.routines,
            },
        };
        // What a broken glyph took is kept too.
        let drawn: Result<u64, (Fault, u64)> =
            charstring::draw(Dialect::Two, &parts, code, &mut Ignored);
        spend(drawn.unwrap_or_else(|failed| failed.1))?;
        for part in parts.codes.into_inner() {
            let found = encoding::listed(&STANDARD_ENCODING, part).and_then(|id| font.find(id));
            pending.extend(found.map(u32::from));
        }
    }
    Ok(Some(kept))
}

/// The offsets of `entry` of `outer`, the Top DICT when `top`, else a font DICT, at
/// `places`; none for an entry kept as written.
fn moved(
    layout: &Layout<'_>,
    places: &Places,
    (outer, top): (&Outer<'_>, bool),
    entry: &Entry<'_>,
) -> Option<Vec<usize>> {
    match entry.operator {
        18 => places
            .privates
            .get(outer.private?)
            .map(|found| found.to_vec()),
        _ if !top => None,
        15 if layout.charset.is_some() => Some(vec![places.charset]),
        16 if layout.coding.is_some() => Some(vec![places.coding]),
        17 => Some(vec![places.chars]),
        0x0C24 => Some(vec![places.fonts]),
        0x0C25 => Some(vec![places.select]),
        _ => None,
    }
}

/// Where the parts after the Global Subr INDEX go, each Private DICT's length and position
/// beside, once the DICTs `drafted` give their lengths.
fn placed(layout: &Layout<'_>, drafted: &[Vec<u8>]) -> Option<Places> {
    let [names, tops, globals] = layout.spans;
    let mut cursor = names
        .checked_add(drafted.first()?.len())?
        .checked_add(globals.checked_sub(tops)?)?;
    let mut next = |length: usize| {
        let at = cursor;
        cursor = cursor.checked_add(length)?;
        Some(at)
    };
    let mut places = Places {
        charset: next(layout.charset.map_or(0, <[u8]>::len))?,
        coding: next(layout.coding.map_or(0, <[u8]>::len))?,
        select: next(layout.select.map_or(0, <[u8]>::len))?,
        ..Places::default()
    };
    places.chars = next(layout.chars)?;
    places.fonts = next(if layout.keyed {
        drafted.get(1)?.len()
    } else {
        0
    })?;
    for (private, dictionary) in layout.privates.iter().zip(drafted.get(2..)?) {
        let length = dictionary.len();
        let routines = private.routines.map_or(0, <[u8]>::len);
        places
            .privates
            .push([length, next(length.checked_add(routines)?)?]);
    }
    Some(places)
}

/// The Private DICTs the parser read for `font`, each once, with their local subroutines, and
/// where each is by its length and position, taken from what is `left` of the DICT limit; none
/// when one is broken.
fn privates<'font>(font: &Font, data: &'font [u8], left: &mut usize) -> Option<Privates<'font>> {
    let (mut found, mut known) = (Vec::new(), BTreeMap::new());
    for group in &font.groups {
        let Some(key) = group.private else {
            continue;
        };
        if known.contains_key(&key) {
            continue;
        }
        let _new: Option<usize> = known.insert(key, found.len());
        let [length, at] = key;
        let mut own = entries(data.get(at..at.checked_add(length)?)?, left)?;
        let routines = if let Some(first) = group.subrs {
            Some(data.get(first..Index::read(data, first).ok()?.1)?)
        } else {
            own.retain(|entry| entry.operator != 19);
            None
        };
        found.push(Private {
            entries: own,
            routines,
        });
    }
    Some((found, known))
}

/// The parts of the program `data` of `font` a rebuild moves, its charstrings those `kept`
/// and the others only ending, font DICTs past [`FONTS`] dropped.
///
/// None when those charstrings take more than `data` or it is broken.
fn read<'font>(font: &Font, data: &'font [u8], kept: &[bool]) -> Option<Layout<'font>> {
    let glyphs = usize::from(font.glyphs.count);
    let (names, after_names) = Index::read(data, usize::from(*data.get(2)?)).ok()?;
    let (tops, after_tops) = Index::read(data, after_names).ok()?;
    let after_strings = Index::read(data, after_tops).ok()?.1;
    let after_globals = Index::read(data, after_strings).ok()?.1;
    if names.count != 1 || tops.count != 1 {
        return None;
    }
    let keyed = font.keyed;
    // The DICTs the parser read, within its limit, at the offsets it took.
    let mut left = DICTS;
    let (privates, known) = privates(font, data, &mut left)?;
    let place = |at: usize| known.get(&font.groups.get(at)?.private?).copied();
    // Font DICTs name the Private DICTs of a CID-keyed font with an `FDArray` (TN 5176, 19).
    let apart = font.top.fonts.filter(|_at| keyed);
    let own = if apart.is_some() { None } else { place(0) };
    let mut top = entries(tops.object(data, 0)?, &mut left)?;
    // Offsets the library does not read are dropped: a stale one would mislead.
    top.retain(|entry| match entry.operator {
        0x0C24 => apart.is_some(),
        0x0C25 => font.select.is_some(),
        16 => !keyed,
        18 => own.is_some(),
        _ => true,
    });
    let piece = |at: usize, length: usize| data.get(at..at.checked_add(length)?);
    let charset = match font.top.charset {
        at @ 3.. => Some(piece(at, charset_length(data, at, glyphs)?)?),
        _ => None,
    };
    let coding = match font.top.encoding {
        at @ 2.. if !keyed => Some(piece(at, encoding_length(data, at)?)?),
        _ => None,
    };
    let select = match font.select {
        Some(at) => Some(piece(at, select_length(data, at, glyphs)?)?),
        None => None,
    };
    let fonts = match apart {
        Some(at) => {
            let array = Index::read(data, at).ok()?.0;
            (0..usize::from(array.count).min(FONTS))
                .map(|item| {
                    let mut listed = entries(array.object(data, item)?, &mut left)?;
                    let private = place(item);
                    listed.retain(|entry| entry.operator != 18 || private.is_some());
                    Some(Outer {
                        entries: listed,
                        private,
                    })
                })
                .collect::<Option<Vec<_>>>()?
        }
        None => Vec::new(),
    };
    let string = |glyph: usize| charstring(font, data, kept, glyph);
    // Glyphs may share their data, which apart takes more.
    let total =
        (0..glyphs).try_fold(0_usize, |sum, glyph| sum.checked_add(string(glyph)?.len()))?;
    if total > data.len() {
        return None;
    }
    let [chars, _] = index_size(glyphs, &string)?;
    Some(Layout {
        chars,
        charset,
        coding,
        fonts,
        keyed,
        privates,
        select,
        spans: [after_names, after_tops, after_globals],
        top: Outer {
            entries: top,
            private: own,
        },
    })
}

/// The program of `font` in `bytes` keeping the charstrings of `used`, `.notdef` and the parts
/// of accented ones, the others only ending, `spend` taking the steps finding the parts takes.
///
/// None when that changes none, takes more than the source, unless it `grows`, or it is broken.
///
/// # Errors
///
/// What `spend` fails with: [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) once the work runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn rebuilt<'font>(
    font: &'font Font,
    bytes: &'font [u8],
    (used, grows): (&BTreeSet<u32>, bool),
    spend: &dyn Fn(u64) -> Result<(), PdfError>,
) -> Result<Option<Rebuilt<'font>>, PdfError> {
    let Some(data) = font.span.of(bytes) else {
        return Ok(None);
    };
    Ok(kept(font, data, used, spend)?.and_then(|kept| rewritten(font, data, kept, grows)))
}

/// The program `data` of `font` keeping the charstrings `kept`, the others only ending; none
/// when that changes none, takes more than `data`, unless it `grows`, or it is broken.
fn rewritten<'font>(
    font: &'font Font,
    data: &'font [u8],
    kept: Vec<bool>,
    grows: bool,
) -> Option<Rebuilt<'font>> {
    if kept.iter().all(|keep| *keep) {
        return None;
    }
    let layout = read(font, data, &kept)?;
    let draft = Places {
        privates: vec![[0; 2]; layout.privates.len()],
        ..Places::default()
    };
    let places = placed(&layout, &drafted(&layout, &draft)?)?;
    let parts = drafted(&layout, &places)?;
    let mut made = Rebuilt {
        data,
        font,
        kept,
        layout,
        length: 0,
        parts,
    };
    let total = made
        .pieces()?
        .iter()
        .try_fold(0_usize, |sum, piece| sum.checked_add(made.measured(piece)))?;
    // Apart, what DICTs share may take more than the source.
    if total > data.len() && !grows {
        return None;
    }
    made.length = total;
    Some(made)
}

/// The bytes the `FDSelect` of `glyphs` at `at` takes (TN 5176, 19).
fn select_length(data: &[u8], at: usize, glyphs: usize) -> Option<usize> {
    match *data.get(at)? {
        0 => glyphs.checked_add(1),
        3 => usize::from(short(data, at.checked_add(1)?)?)
            .checked_mul(3)?
            .checked_add(5),
        _ => None,
    }
}
