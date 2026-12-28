//! The `Bidi_Class` of characters (UAX #9), of Unicode 16.0.

/// Each class, at its index in `TABLE`.
static CLASSES: [Class; 23] = [
    Class::ArabicLetter,
    Class::ArabicNumber,
    Class::BoundaryNeutral,
    Class::CommonSeparator,
    Class::EuropeanNumber,
    Class::EuropeanSeparator,
    Class::EuropeanTerminator,
    Class::FirstStrongIsolate,
    Class::LeftToRight,
    Class::LeftToRightEmbedding,
    Class::LeftToRightIsolate,
    Class::LeftToRightOverride,
    Class::NonspacingMark,
    Class::OtherNeutral,
    Class::ParagraphSeparator,
    Class::PopDirectionalFormat,
    Class::PopDirectionalIsolate,
    Class::RightToLeft,
    Class::RightToLeftEmbedding,
    Class::RightToLeftIsolate,
    Class::RightToLeftOverride,
    Class::SegmentSeparator,
    Class::WhiteSpace,
];

/// Every code point, as sorted runs of one class, 4 bytes each: the run's first code point, big-endian in 3 bytes,
/// then its class.
static TABLE: &[u8] = include_bytes!("../data/unicode/bidi-class.bin");

/// A `Bidi_Class` (UAX #9, table 4).
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Class {
    /// AL.
    ArabicLetter,
    /// AN.
    ArabicNumber,
    /// BN.
    BoundaryNeutral,
    /// CS.
    CommonSeparator,
    /// EN.
    EuropeanNumber,
    /// ES.
    EuropeanSeparator,
    /// ET.
    EuropeanTerminator,
    /// FSI.
    FirstStrongIsolate,
    /// L.
    LeftToRight,
    /// LRE.
    LeftToRightEmbedding,
    /// LRI.
    LeftToRightIsolate,
    /// LRO.
    LeftToRightOverride,
    /// NSM.
    NonspacingMark,
    /// ON.
    OtherNeutral,
    /// B.
    ParagraphSeparator,
    /// PDF.
    PopDirectionalFormat,
    /// PDI.
    PopDirectionalIsolate,
    /// R.
    RightToLeft,
    /// RLE.
    RightToLeftEmbedding,
    /// RLI.
    RightToLeftIsolate,
    /// RLO.
    RightToLeftOverride,
    /// S.
    SegmentSeparator,
    /// WS.
    WhiteSpace,
}

/// Whether `class` is read from the right.
pub(crate) const fn backward(class: Class) -> bool {
    matches!(class, Class::ArabicLetter | Class::RightToLeft)
}

/// The class of `character`.
pub(crate) fn class(character: char) -> Class {
    let (runs, _) = TABLE.as_chunks::<4>();
    let after = runs.partition_point(|&[ref first @ .., _]| {
        let code = first
            .iter()
            .fold(0_u32, |sum, byte| sum.wrapping_shl(8) | u32::from(*byte));
        code <= u32::from(character)
    });
    runs.get(..after)
        .and_then(<[_]>::last)
        .and_then(|&[.., index]| CLASSES.get(usize::from(index)))
        .copied()
        .unwrap_or(Class::LeftToRight)
}
