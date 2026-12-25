//! Fallback faces for text whose font is not embedded (ISO 32000-2:2020, 9.6.2.2), in `core/data`.

/// `FoxitDingbats`.
static DINGBATS: &[u8] = include_bytes!("../../../data/fonts/FoxitDingbats.cff");

/// `FoxitFixed`.
static FIXED: &[u8] = include_bytes!("../../../data/fonts/FoxitFixed.cff");

/// `FoxitFixedBold`.
static FIXED_BOLD: &[u8] = include_bytes!("../../../data/fonts/FoxitFixedBold.cff");

/// `FoxitFixedBoldItalic`.
static FIXED_BOLD_ITALIC: &[u8] = include_bytes!("../../../data/fonts/FoxitFixedBoldItalic.cff");

/// `FoxitFixedItalic`.
static FIXED_ITALIC: &[u8] = include_bytes!("../../../data/fonts/FoxitFixedItalic.cff");

/// `FoxitSans`.
static SANS: &[u8] = include_bytes!("../../../data/fonts/FoxitSans.cff");

/// `FoxitSansBold`.
static SANS_BOLD: &[u8] = include_bytes!("../../../data/fonts/FoxitSansBold.cff");

/// `FoxitSansBoldItalic`.
static SANS_BOLD_ITALIC: &[u8] = include_bytes!("../../../data/fonts/FoxitSansBoldItalic.cff");

/// `FoxitSansItalic`.
static SANS_ITALIC: &[u8] = include_bytes!("../../../data/fonts/FoxitSansItalic.cff");

/// `FoxitSerif`.
static SERIF: &[u8] = include_bytes!("../../../data/fonts/FoxitSerif.cff");

/// `FoxitSerifBold`.
static SERIF_BOLD: &[u8] = include_bytes!("../../../data/fonts/FoxitSerifBold.cff");

/// `FoxitSerifBoldItalic`.
static SERIF_BOLD_ITALIC: &[u8] = include_bytes!("../../../data/fonts/FoxitSerifBoldItalic.cff");

/// `FoxitSerifItalic`.
static SERIF_ITALIC: &[u8] = include_bytes!("../../../data/fonts/FoxitSerifItalic.cff");

/// `FoxitSymbol`.
static SYMBOL: &[u8] = include_bytes!("../../../data/fonts/FoxitSymbol.cff");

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
    /// Its CFF bytes, from a static: a constant may be copied into each code unit that uses it.
    pub(crate) const fn bytes(self) -> &'static [u8] {
        match self {
            Self::Dingbats => DINGBATS,
            Self::Fixed => FIXED,
            Self::FixedBold => FIXED_BOLD,
            Self::FixedBoldItalic => FIXED_BOLD_ITALIC,
            Self::FixedItalic => FIXED_ITALIC,
            Self::Sans => SANS,
            Self::SansBold => SANS_BOLD,
            Self::SansBoldItalic => SANS_BOLD_ITALIC,
            Self::SansItalic => SANS_ITALIC,
            Self::Serif => SERIF,
            Self::SerifBold => SERIF_BOLD,
            Self::SerifBoldItalic => SERIF_BOLD_ITALIC,
            Self::SerifItalic => SERIF_ITALIC,
            Self::Symbol => SYMBOL,
        }
    }
}
