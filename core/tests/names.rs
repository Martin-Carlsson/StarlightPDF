//! Enum values' names through the public API.

use core::fmt::Debug;
use core::str::FromStr;

use starlightpdf::document::SaveMode;
use starlightpdf::images::RasterFormat;
use starlightpdf::page::Boundary;
use starlightpdf::{ErrorCode, PdfError};

/// Each value's name is `expected`, and that name parses back to the value.
///
/// # Panics
///
/// If a name differs or does not parse back.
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

/// The code with which parsing `name` as a `T` fails.
fn parse_failure<T>(name: &str) -> Option<ErrorCode>
where
    T: FromStr<Err = PdfError>,
{
    name.parse::<T>().err().map(|error| error.code())
}

/// An unknown name, a wrong-case one or an empty one fails `InvalidArgument`.
///
/// # Panics
///
/// If a code is not `InvalidArgument`.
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
