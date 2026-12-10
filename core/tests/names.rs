//! Enum values' names through the public API.

use core::fmt::Debug;
use core::str::FromStr;

use starlightpdf::document::SaveMode;
use starlightpdf::images::RasterFormat;
use starlightpdf::page::Boundary;
use starlightpdf::{ErrorCode, PdfError};

/// Each value's name is `expected`, and that name parses back to the value.
fn check_names<T, const N: usize>(name: fn(T) -> &'static str, cases: [(T, &str); N])
where
    T: Copy + Debug + FromStr<Err = PdfError> + PartialEq,
{
    for (value, expected) in cases {
        assert_eq!(name(value), expected, "name");
        assert_eq!(
            expected.parse::<T>().map_err(|error| error.code()),
            Ok(value),
            "parsed"
        );
    }
}

/// The code with which parsing `name` as a `T` fails.
fn parse_failure<T>(name: &str) -> Option<ErrorCode>
where
    T: FromStr<Err = PdfError>,
{
    name.parse::<T>().err().map(|error| error.code())
}

/// Each error code is named as its variant.
#[test]
fn error_codes_round_trip() {
    check_names(
        ErrorCode::name,
        [
            (ErrorCode::BudgetExceeded, "BudgetExceeded"),
            (ErrorCode::Busy, "Busy"),
            (ErrorCode::Cancelled, "Cancelled"),
            (ErrorCode::CapabilityMissing, "CapabilityMissing"),
            (ErrorCode::DocumentClosed, "DocumentClosed"),
            (ErrorCode::IncrementalRefused, "IncrementalRefused"),
            (ErrorCode::InvalidArgument, "InvalidArgument"),
            (ErrorCode::InvalidHeader, "InvalidHeader"),
            (ErrorCode::InvalidPassword, "InvalidPassword"),
            (ErrorCode::Io, "Io"),
            (ErrorCode::LimitExceeded, "LimitExceeded"),
            (ErrorCode::LossRefused, "LossRefused"),
            (ErrorCode::Malformed, "Malformed"),
            (ErrorCode::NotImplemented, "NotImplemented"),
            (ErrorCode::NotSeekable, "NotSeekable"),
            (ErrorCode::SignaturesWouldBreak, "SignaturesWouldBreak"),
            (ErrorCode::StaleHandle, "StaleHandle"),
            (ErrorCode::Unsupported, "Unsupported"),
        ],
    );
}

/// Enums of other modules are named as their variants.
#[test]
fn other_enums_round_trip() {
    check_names(
        Boundary::name,
        [
            (Boundary::Art, "Art"),
            (Boundary::Bleed, "Bleed"),
            (Boundary::Crop, "Crop"),
            (Boundary::Media, "Media"),
            (Boundary::Trim, "Trim"),
        ],
    );
    check_names(
        SaveMode::name,
        [
            (SaveMode::InPlace, "InPlace"),
            (SaveMode::Incremental, "Incremental"),
            (SaveMode::Rewrite, "Rewrite"),
        ],
    );
    check_names(
        RasterFormat::name,
        [
            (RasterFormat::Heif, "Heif"),
            (RasterFormat::Jpeg, "Jpeg"),
            (RasterFormat::Png, "Png"),
            (RasterFormat::Tiff, "Tiff"),
        ],
    );
}

/// An unknown name, a wrong-case one or an empty one fails `InvalidArgument`.
#[test]
fn unknown_name_fails_invalid_argument() {
    let codes = [
        parse_failure::<ErrorCode>("Unknown"),
        parse_failure::<ErrorCode>("invalidArgument"),
        parse_failure::<Boundary>("crop"),
        parse_failure::<Boundary>(""),
        parse_failure::<SaveMode>("Rewrite "),
        parse_failure::<RasterFormat>("Gif"),
    ];
    assert_eq!(codes, [Some(ErrorCode::InvalidArgument); 6], "codes");
}
