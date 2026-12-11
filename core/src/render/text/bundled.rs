//! Data for text whose font is not embedded (ISO 32000-2:2020, 9.6.2.2, 9.7.5.2): fallback faces,
//! predefined `CMaps` and the standard fonts' metrics, all in `core/data`.

use core::str::{self, FromStr};

/// The standard fonts' metrics: per font a blank line, its name and `FontBBox`, then per glyph its
/// name, width and, for `Symbol` and `ZapfDingbats`, code.
const WIDTHS: &[u8] = include_bytes!("../../../data/widths.txt");

/// A standard font's glyph: its name, width and, for `Symbol` and `ZapfDingbats`, code in the
/// font's built-in encoding.
pub(crate) type Glyph = (&'static [u8], u16, Option<u8>);

/// A fallback face, a bare CFF font program.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Face {
    /// `FoxitDingbats`.
    Dingbats,
    /// `FoxitFixed`.
    Fixed,
    /// `FoxitFixedBold`.
    FixedBold,
    /// `FoxitFixedBoldItalic`.
    FixedBoldItalic,
    /// `FoxitFixedItalic`.
    FixedItalic,
    /// `FoxitSans`.
    Sans,
    /// `FoxitSansBold`.
    SansBold,
    /// `FoxitSansBoldItalic`.
    SansBoldItalic,
    /// `FoxitSansItalic`.
    SansItalic,
    /// `FoxitSerif`.
    Serif,
    /// `FoxitSerifBold`.
    SerifBold,
    /// `FoxitSerifBoldItalic`.
    SerifBoldItalic,
    /// `FoxitSerifItalic`.
    SerifItalic,
    /// `FoxitSymbol`.
    Symbol,
}

impl Face {
    /// Its CFF bytes.
    pub(crate) const fn bytes(self) -> &'static [u8] {
        match self {
            Self::Dingbats => include_bytes!("../../../data/fonts/FoxitDingbats.cff"),
            Self::Fixed => include_bytes!("../../../data/fonts/FoxitFixed.cff"),
            Self::FixedBold => include_bytes!("../../../data/fonts/FoxitFixedBold.cff"),
            Self::FixedBoldItalic => include_bytes!("../../../data/fonts/FoxitFixedBoldItalic.cff"),
            Self::FixedItalic => include_bytes!("../../../data/fonts/FoxitFixedItalic.cff"),
            Self::Sans => include_bytes!("../../../data/fonts/FoxitSans.cff"),
            Self::SansBold => include_bytes!("../../../data/fonts/FoxitSansBold.cff"),
            Self::SansBoldItalic => include_bytes!("../../../data/fonts/FoxitSansBoldItalic.cff"),
            Self::SansItalic => include_bytes!("../../../data/fonts/FoxitSansItalic.cff"),
            Self::Serif => include_bytes!("../../../data/fonts/FoxitSerif.cff"),
            Self::SerifBold => include_bytes!("../../../data/fonts/FoxitSerifBold.cff"),
            Self::SerifBoldItalic => include_bytes!("../../../data/fonts/FoxitSerifBoldItalic.cff"),
            Self::SerifItalic => include_bytes!("../../../data/fonts/FoxitSerifItalic.cff"),
            Self::Symbol => include_bytes!("../../../data/fonts/FoxitSymbol.cff"),
        }
    }
}

/// The zlib stream of the predefined `CMap` `name` (Table 116), but `Identity-H` and `Identity-V`.
pub(crate) const fn cmap(name: &[u8]) -> Option<&'static [u8]> {
    Some(match name {
        b"83pv-RKSJ-H" => include_bytes!("../../../data/cmaps/83pv-RKSJ-H"),
        b"90ms-RKSJ-H" => include_bytes!("../../../data/cmaps/90ms-RKSJ-H"),
        b"90ms-RKSJ-V" => include_bytes!("../../../data/cmaps/90ms-RKSJ-V"),
        b"90msp-RKSJ-H" => include_bytes!("../../../data/cmaps/90msp-RKSJ-H"),
        b"90msp-RKSJ-V" => include_bytes!("../../../data/cmaps/90msp-RKSJ-V"),
        b"90pv-RKSJ-H" => include_bytes!("../../../data/cmaps/90pv-RKSJ-H"),
        b"Add-RKSJ-H" => include_bytes!("../../../data/cmaps/Add-RKSJ-H"),
        b"Add-RKSJ-V" => include_bytes!("../../../data/cmaps/Add-RKSJ-V"),
        b"B5pc-H" => include_bytes!("../../../data/cmaps/B5pc-H"),
        b"B5pc-V" => include_bytes!("../../../data/cmaps/B5pc-V"),
        b"CNS-EUC-H" => include_bytes!("../../../data/cmaps/CNS-EUC-H"),
        b"CNS-EUC-V" => include_bytes!("../../../data/cmaps/CNS-EUC-V"),
        b"ETen-B5-H" => include_bytes!("../../../data/cmaps/ETen-B5-H"),
        b"ETen-B5-V" => include_bytes!("../../../data/cmaps/ETen-B5-V"),
        b"ETenms-B5-H" => include_bytes!("../../../data/cmaps/ETenms-B5-H"),
        b"ETenms-B5-V" => include_bytes!("../../../data/cmaps/ETenms-B5-V"),
        b"EUC-H" => include_bytes!("../../../data/cmaps/EUC-H"),
        b"EUC-V" => include_bytes!("../../../data/cmaps/EUC-V"),
        b"Ext-RKSJ-H" => include_bytes!("../../../data/cmaps/Ext-RKSJ-H"),
        b"Ext-RKSJ-V" => include_bytes!("../../../data/cmaps/Ext-RKSJ-V"),
        b"GB-EUC-H" => include_bytes!("../../../data/cmaps/GB-EUC-H"),
        b"GB-EUC-V" => include_bytes!("../../../data/cmaps/GB-EUC-V"),
        b"GBK-EUC-H" => include_bytes!("../../../data/cmaps/GBK-EUC-H"),
        b"GBK-EUC-V" => include_bytes!("../../../data/cmaps/GBK-EUC-V"),
        b"GBK2K-H" => include_bytes!("../../../data/cmaps/GBK2K-H"),
        b"GBK2K-V" => include_bytes!("../../../data/cmaps/GBK2K-V"),
        b"GBKp-EUC-H" => include_bytes!("../../../data/cmaps/GBKp-EUC-H"),
        b"GBKp-EUC-V" => include_bytes!("../../../data/cmaps/GBKp-EUC-V"),
        b"GBpc-EUC-H" => include_bytes!("../../../data/cmaps/GBpc-EUC-H"),
        b"GBpc-EUC-V" => include_bytes!("../../../data/cmaps/GBpc-EUC-V"),
        b"H" => include_bytes!("../../../data/cmaps/H"),
        b"HKscs-B5-H" => include_bytes!("../../../data/cmaps/HKscs-B5-H"),
        b"HKscs-B5-V" => include_bytes!("../../../data/cmaps/HKscs-B5-V"),
        b"KSC-EUC-H" => include_bytes!("../../../data/cmaps/KSC-EUC-H"),
        b"KSC-EUC-V" => include_bytes!("../../../data/cmaps/KSC-EUC-V"),
        b"KSCms-UHC-H" => include_bytes!("../../../data/cmaps/KSCms-UHC-H"),
        b"KSCms-UHC-HW-H" => include_bytes!("../../../data/cmaps/KSCms-UHC-HW-H"),
        b"KSCms-UHC-HW-V" => include_bytes!("../../../data/cmaps/KSCms-UHC-HW-V"),
        b"KSCms-UHC-V" => include_bytes!("../../../data/cmaps/KSCms-UHC-V"),
        b"KSCpc-EUC-H" => include_bytes!("../../../data/cmaps/KSCpc-EUC-H"),
        b"UniCNS-UCS2-H" => include_bytes!("../../../data/cmaps/UniCNS-UCS2-H"),
        b"UniCNS-UCS2-V" => include_bytes!("../../../data/cmaps/UniCNS-UCS2-V"),
        b"UniCNS-UTF16-H" => include_bytes!("../../../data/cmaps/UniCNS-UTF16-H"),
        b"UniCNS-UTF16-V" => include_bytes!("../../../data/cmaps/UniCNS-UTF16-V"),
        b"UniGB-UCS2-H" => include_bytes!("../../../data/cmaps/UniGB-UCS2-H"),
        b"UniGB-UCS2-V" => include_bytes!("../../../data/cmaps/UniGB-UCS2-V"),
        b"UniGB-UTF16-H" => include_bytes!("../../../data/cmaps/UniGB-UTF16-H"),
        b"UniGB-UTF16-V" => include_bytes!("../../../data/cmaps/UniGB-UTF16-V"),
        b"UniJIS-UCS2-H" => include_bytes!("../../../data/cmaps/UniJIS-UCS2-H"),
        b"UniJIS-UCS2-HW-H" => include_bytes!("../../../data/cmaps/UniJIS-UCS2-HW-H"),
        b"UniJIS-UCS2-HW-V" => include_bytes!("../../../data/cmaps/UniJIS-UCS2-HW-V"),
        b"UniJIS-UCS2-V" => include_bytes!("../../../data/cmaps/UniJIS-UCS2-V"),
        b"UniJIS-UTF16-H" => include_bytes!("../../../data/cmaps/UniJIS-UTF16-H"),
        b"UniJIS-UTF16-V" => include_bytes!("../../../data/cmaps/UniJIS-UTF16-V"),
        b"UniKS-UCS2-H" => include_bytes!("../../../data/cmaps/UniKS-UCS2-H"),
        b"UniKS-UCS2-V" => include_bytes!("../../../data/cmaps/UniKS-UCS2-V"),
        b"UniKS-UTF16-H" => include_bytes!("../../../data/cmaps/UniKS-UTF16-H"),
        b"UniKS-UTF16-V" => include_bytes!("../../../data/cmaps/UniKS-UTF16-V"),
        b"V" => include_bytes!("../../../data/cmaps/V"),
        _ => return None,
    })
}

/// The `FontBBox` of standard font `name` and its glyphs.
pub(crate) fn metrics(name: &[u8]) -> Option<([i16; 4], impl Iterator<Item = Glyph>)> {
    let mut lines = WIDTHS.split(|byte| *byte == b'\n');
    let mut blank = false;
    let head = lines.by_ref().find(|line| {
        let found = blank && words(line).next() == Some(name);
        blank = line.is_empty();
        found
    })?;
    let mut fields = words(head).skip(1);
    let mut bbox = [0; 4];
    for side in &mut bbox {
        *side = number(fields.next()?)?;
    }
    let glyphs = lines
        .take_while(|line| !line.is_empty())
        .filter_map(|line| {
            let mut glyph = words(line);
            Some((
                glyph.next()?,
                number(glyph.next()?)?,
                glyph.next().and_then(number),
            ))
        });
    Some((bbox, glyphs))
}

/// The decimal number `word`.
fn number<T>(word: &[u8]) -> Option<T>
where
    T: FromStr,
{
    str::from_utf8(word).ok()?.parse().ok()
}

/// The words of `line`.
fn words(line: &[u8]) -> impl Iterator<Item = &[u8]> {
    line.split(|byte| *byte == b' ')
}
