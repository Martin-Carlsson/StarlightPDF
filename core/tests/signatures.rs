//! Signatures through the public API, where the conformance suite cannot reach.

extern crate alloc;

use alloc::sync::Arc;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::time::{SystemTime, UNIX_EPOCH};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{BytesSourceOptions, FileSourceOptions, Source};
use starlightpdf::output::{FileSinkOptions, Sink};
use starlightpdf::signatures::{FinalizeSignatureOptions, PrepareSignatureOptions};
use starlightpdf::{Capability, ErrorCode, capabilities};

/// Pairs of prepares tried for two in the same second.
const ATTEMPTS: u8 = 20;

/// The repository root.
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");

/// A directory removed when dropped.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _removed = fs::remove_dir_all(&self.0);
    }
}

/// `capabilities` lists `Signing` exactly where it is built in
/// (.architecture-decisions/packaging-capabilities-and-versions.md).
///
/// # Panics
///
/// If the listing of `Signing` differs from the build.
#[test]
fn capabilities_list_signing() {
    assert_eq!(
        capabilities().contains(&Capability::Signing),
        cfg!(feature = "signing"),
        "capabilities"
    );
}

/// Seconds since 1970 of the ISO 8601 date and time `text`, `YYYY-MM-DDThh:mm:ss` then `Z` or `+hh:mm` or `-hh:mm`;
/// `None` for anything else. Days from the proleptic Gregorian calendar (ISO 8601-1:2019, 4.3.3).
fn epoch(text: &str) -> Option<i64> {
    let (date, rest) = text.split_once('T')?;
    let (clock, zone) = rest.split_at_checked(8)?;
    let numbers = |part: &str, separator: char| -> Option<Vec<i64>> {
        part.split(separator)
            .map(|number| number.parse::<i64>().ok())
            .collect()
    };
    let (&[year, month, day], &[hour, minute, second]) = (
        numbers(date, '-')?.as_slice(),
        numbers(clock, ':')?.as_slice(),
    ) else {
        return None;
    };
    let offset = if zone == "Z" {
        0
    } else {
        let (sign, hours) = zone.split_at_checked(1)?;
        let (Some(&[high, low]), true) =
            (numbers(hours, ':').as_deref(), matches!(sign, "+" | "-"))
        else {
            return None;
        };
        let minutes = high.checked_mul(60)?.checked_add(low)?;
        if sign == "+" {
            minutes
        } else {
            minutes.checked_neg()?
        }
    };
    // Years from March, so that a leap day ends one, in eras of 400 years of 146,097 days.
    let shifted = if month <= 2 {
        year.checked_sub(1)?
    } else {
        year
    };
    let era = shifted.div_euclid(400);
    let of_era = shifted.rem_euclid(400);
    let of_year = month
        .checked_add(if month > 2 { -3 } else { 9 })?
        .checked_mul(153)?
        .checked_add(2)?
        .checked_div(5)?
        .checked_add(day)?
        .checked_sub(1)?;
    let days = era
        .checked_mul(146_097)?
        .checked_add(of_era.checked_mul(365)?)?
        .checked_add(of_era.checked_div(4)?)?
        .checked_sub(of_era.checked_div(100)?)?
        .checked_add(of_year)?
        .checked_sub(719_468)?;
    days.checked_mul(86_400)?
        .checked_add(hour.checked_mul(3_600)?)?
        .checked_add(minute.checked_mul(60)?)?
        .checked_add(second)?
        .checked_sub(offset.checked_mul(60)?)
}

/// Finalizing a pending signature once another prepare replaced its file fails `InvalidArgument` and leaves that file
/// as it was. Without signing, preparing fails `CapabilityMissing`.
///
/// # Errors
///
/// When a call fails otherwise, finalizing succeeds or the file changed.
#[test]
fn finalizing_a_replaced_file_fails() -> Result<(), String> {
    let scratch = scratch("replaced")?;
    let document = one_page()?;
    let mut options = PrepareSignatureOptions::default();
    options.certificates = fs::read(format!("{ROOT}/tests/corpus/signatures/signer-chain.der"))
        .map_err(|error| error.to_string())?;
    let mut file = FileSinkOptions::default();
    file.file = scratch.0.join("signed.pdf");
    let sink = Sink::from_file(&file).map_err(|error| error.to_string())?;
    let first = match document.prepare_signature(&sink, None, &options) {
        Err(error)
            if error.code() == ErrorCode::CapabilityMissing && !cfg!(feature = "signing") =>
        {
            return Ok(());
        }
        result => result.map_err(|error| error.to_string())?,
    };
    options.reason = String::from("Replaced");
    drop(
        document
            .prepare_signature(&sink, None, &options)
            .map_err(|error| error.to_string())?,
    );
    let replaced = fs::read(&file.file).map_err(|error| error.to_string())?;
    let mut finalizing = FinalizeSignatureOptions::default();
    finalizing.signature = vec![1; 256];
    match first.finalize(&finalizing) {
        Err(error) if error.code() == ErrorCode::InvalidArgument => {}
        Err(error) => return Err(format!("finalize failed {}", error.code().name())),
        Ok(()) => return Err(String::from("finalize succeeded")),
    }
    if fs::read(&file.file).map_err(|error| error.to_string())? == replaced {
        Ok(())
    } else {
        Err(String::from("finalize changed the file"))
    }
}

/// Seconds since 1970 now.
///
/// # Errors
///
/// When the clock is before 1970 or past what `i64` holds.
fn now() -> Result<i64, String> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?;
    i64::try_from(elapsed.as_secs()).map_err(|error| error.to_string())
}

/// `tests/corpus/page-count/one-page.pdf`, opened.
///
/// # Errors
///
/// When it cannot be opened.
fn one_page() -> Result<Document, String> {
    let mut source = FileSourceOptions::default();
    source.file = PathBuf::from(format!("{ROOT}/tests/corpus/page-count/one-page.pdf"));
    Document::open(
        &Source::from_file(&source).map_err(|error| error.to_string())?,
        None,
        &OpenOptions::default(),
    )
    .map_err(|error| error.to_string())
}

/// Two prepares of one document that land in the same second write the same bytes: nothing but `M` depends on the
/// clock (ISO 32000-2:2020, 12.8.1). Without signing, preparing fails `CapabilityMissing`.
///
/// # Errors
///
/// When a call fails, two prepares in the same second differ, or no two land in the same second.
#[test]
fn only_the_signing_time_depends_on_the_clock() -> Result<(), String> {
    let scratch = scratch("clock")?;
    let document = one_page()?;
    let Some(first) = prepared(&document, &scratch.0.join("first.pdf"))? else {
        return Ok(());
    };
    let mut earlier = first;
    for _ in 0..ATTEMPTS {
        let Some(later) = prepared(&document, &scratch.0.join("later.pdf"))? else {
            return Err(String::from("the second prepare failed CapabilityMissing"));
        };
        if later == earlier {
            return Ok(());
        }
        if signing_time(&later)? == signing_time(&earlier)? {
            return Err(String::from(
                "two prepares in the same second wrote different bytes",
            ));
        }
        earlier = later;
    }
    Err(format!(
        "no two of {ATTEMPTS} prepares landed in one second"
    ))
}

/// The bytes of `document` prepared for a signature by the corpus RSA chain to a file sink over `target`; `None`
/// without signing, once preparing failed `CapabilityMissing`.
///
/// # Errors
///
/// When a call fails, or without signing does not fail `CapabilityMissing`.
fn prepared(document: &Document, target: &Path) -> Result<Option<Vec<u8>>, String> {
    let mut options = PrepareSignatureOptions::default();
    options.certificates = fs::read(format!("{ROOT}/tests/corpus/signatures/signer-chain.der"))
        .map_err(|error| error.to_string())?;
    let mut file = FileSinkOptions::default();
    file.file = target.to_path_buf();
    let sink = Sink::from_file(&file).map_err(|error| error.to_string())?;
    let result = document.prepare_signature(&sink, None, &options);
    if !cfg!(feature = "signing") {
        return match result {
            Err(error) if error.code() == ErrorCode::CapabilityMissing => Ok(None),
            Err(error) => Err(format!("{} without signing", error.code().name())),
            Ok(_) => Err(String::from("prepared without signing")),
        };
    }
    drop(result.map_err(|error| error.to_string())?);
    fs::read(target)
        .map(Some)
        .map_err(|error| error.to_string())
}

/// An empty directory for test `name`, unique to this process.
///
/// # Errors
///
/// When it cannot be made.
fn scratch(name: &str) -> Result<Scratch, String> {
    let dir =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("signatures-{}-{name}", process::id()));
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    Ok(Scratch(dir))
}

/// The signing time of the one signature of the file `bytes`, as `Signature::info` gives it.
///
/// # Errors
///
/// When a call fails or the file has no signature.
fn signing_time(bytes: &[u8]) -> Result<String, String> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(bytes.to_vec());
    let document = Document::open(
        &Source::from_bytes(&source).map_err(|error| error.to_string())?,
        None,
        &OpenOptions::default(),
    )
    .map_err(|error| error.to_string())?;
    let found = document.signatures().map_err(|error| error.to_string())?;
    let signature = found
        .next()
        .map_err(|error| error.to_string())?
        .ok_or_else(|| String::from("no signature"))?;
    Ok(signature
        .info()
        .map_err(|error| error.to_string())?
        .signing_time)
}

/// The signature's `M` is the time of the call to `prepare_signature` (ISO 32000-2:2020, 12.8.1, 7.9.4), at the
/// second. Without signing, preparing fails `CapabilityMissing`.
///
/// # Errors
///
/// When a call fails or `M` is outside the call.
#[test]
fn the_signing_time_is_the_time_of_the_call() -> Result<(), String> {
    let scratch = scratch("time")?;
    let document = one_page()?;
    let before = now()?;
    let Some(bytes) = prepared(&document, &scratch.0.join("signed.pdf"))? else {
        return Ok(());
    };
    let after = now()?;
    let written = signing_time(&bytes)?;
    let at = epoch(&written).ok_or_else(|| format!("signing time '{written}'"))?;
    if (before..=after).contains(&at) {
        Ok(())
    } else {
        Err(format!(
            "signing time {written} ({at}) outside the call ({before} to {after})"
        ))
    }
}
