//! Fallback faces for text whose font is not embedded (ISO 32000-2:2020, 9.6.2.2), in `core/data`.

/// `Dingbats`.
static DINGBATS: &[u8] = include_bytes!("../../../data/fonts/Dingbats.cff");

/// `Fixed`.
static FIXED: &[u8] = include_bytes!("../../../data/fonts/Fixed.cff");

/// `FixedBold`.
static FIXED_BOLD: &[u8] = include_bytes!("../../../data/fonts/FixedBold.cff");

/// `FixedBoldItalic`.
static FIXED_BOLD_ITALIC: &[u8] = include_bytes!("../../../data/fonts/FixedBoldItalic.cff");

/// `FixedItalic`.
static FIXED_ITALIC: &[u8] = include_bytes!("../../../data/fonts/FixedItalic.cff");

/// `Sans`.
static SANS: &[u8] = include_bytes!("../../../data/fonts/Sans.cff");

/// `SansBold`.
static SANS_BOLD: &[u8] = include_bytes!("../../../data/fonts/SansBold.cff");

/// `SansBoldItalic`.
static SANS_BOLD_ITALIC: &[u8] = include_bytes!("../../../data/fonts/SansBoldItalic.cff");

/// `SansItalic`.
static SANS_ITALIC: &[u8] = include_bytes!("../../../data/fonts/SansItalic.cff");

/// `Serif`.
static SERIF: &[u8] = include_bytes!("../../../data/fonts/Serif.cff");

/// `SerifBold`.
static SERIF_BOLD: &[u8] = include_bytes!("../../../data/fonts/SerifBold.cff");

/// `SerifBoldItalic`.
static SERIF_BOLD_ITALIC: &[u8] = include_bytes!("../../../data/fonts/SerifBoldItalic.cff");

/// `SerifItalic`.
static SERIF_ITALIC: &[u8] = include_bytes!("../../../data/fonts/SerifItalic.cff");

/// `Symbol`.
static SYMBOL: &[u8] = include_bytes!("../../../data/fonts/Symbol.cff");

/// A fallback face, a bare CFF font program.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Face {
    /// `Dingbats`.
    Dingbats,
    /// `Fixed`.
    Fixed,
    /// `FixedBold`.
    FixedBold,
    /// `FixedBoldItalic`.
    FixedBoldItalic,
    /// `FixedItalic`.
    FixedItalic,
    /// `Sans`.
    Sans,
    /// `SansBold`.
    SansBold,
    /// `SansBoldItalic`.
    SansBoldItalic,
    /// `SansItalic`.
    SansItalic,
    /// `Serif`.
    Serif,
    /// `SerifBold`.
    SerifBold,
    /// `SerifBoldItalic`.
    SerifBoldItalic,
    /// `SerifItalic`.
    SerifItalic,
    /// `Symbol`.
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
