//! Fallback faces for text whose font is not embedded (ISO 32000-2:2020, 9.6.2.2), in `core/data`.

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
