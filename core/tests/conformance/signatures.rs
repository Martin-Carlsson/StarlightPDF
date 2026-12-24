//! The signatures cases: the signed fields, or one value of a signature's info or verification (ISO 32000-2:2020,
//! 12.8).

use std::fs;

use starlightpdf::document::Document;
use starlightpdf::signatures::{Signature, SignatureInfo, Verification, VerifyOptions};
use starlightpdf::{ErrorCode, PdfError};

use crate::{Case, Failure, ROOT, failed, integer, open, sha256, source};

/// Each `read=` value of [`Signature::info`] and how it is shown.
const INFO: [(&str, Shown<SignatureInfo>); 9] = [
    ("certificates", |info| {
        if info.certificates.is_empty() {
            String::new()
        } else {
            sha256(&info.certificates)
        }
    }),
    ("contact", |info| info.contact),
    ("digest", |info| String::from(info.digest.name())),
    ("field", |info| info.field),
    ("kind", |info| String::from(info.kind.name())),
    ("location", |info| info.location),
    ("reason", |info| info.reason),
    ("signer", |info| info.signer),
    ("signing_time", |info| info.signing_time),
];

/// Most signatures a case lists: past them the library missed the end.
const MOST: usize = 10_000;

/// Each `read=` value of [`Signature::verify`] and how it is shown.
const VERIFY: [(&str, Shown<Verification>); 4] = [
    ("changes", |verified| String::from(verified.changes.name())),
    ("intact", |verified| verified.intact.to_string()),
    ("revocation", |verified| {
        String::from(verified.revocation.name())
    }),
    ("trusted", |verified| verified.trusted.to_string()),
];

/// What a `read=` value reads.
#[derive(Clone, Copy)]
enum Read {
    /// A value of [`Signature::info`].
    Info(Shown<SignatureInfo>),
    /// A value of [`Signature::verify`].
    Verify(Shown<Verification>),
}

/// What a signatures case asks.
#[derive(Default)]
struct Request {
    /// `index=`: the signature, 0-based in listed order.
    index: Option<usize>,
    /// `read=`.
    read: Option<Read>,
    /// `roots=`: the corpus file of the trusted roots.
    roots: Option<String>,
    /// `time=`.
    time: Option<String>,
}

/// How a read value is shown.
type Shown<T> = fn(T) -> String;

/// The signatures of the file at `relative`: without `index=` and `read=` their fields, else one value of signature
/// `index=`, as `read=` names.
///
/// Without signing a verify case passes on `CapabilityMissing`.
///
/// # Errors
///
/// For bad arguments, an unreadable file, a missing signature or, without signing, a verify case failing before
/// `verify` or otherwise than `CapabilityMissing`; a library error is returned as its code.
pub(crate) fn call(
    operation: &str,
    file: bool,
    relative: &str,
    args: &[&str],
    expected: &str,
) -> Result<String, String> {
    let request = parsed(args).ok_or_else(|| format!("{operation}: bad arguments"))?;
    let verify = matches!(request.read, Some(Read::Verify(_)));
    let before = |error: &PdfError| {
        if cfg!(feature = "signing") || !verify {
            Ok(failed(error, expected))
        } else {
            Err(format!(
                "{operation}: {} before verify",
                error.code().name()
            ))
        }
    };
    let document = match source(relative, file)?.and_then(|found| open(&found, &Case::default())) {
        Ok(document) => document,
        Err(error) => return before(&error),
    };
    let (Some(index), Some(read)) = (request.index, request.read) else {
        return match fields(&document) {
            Ok(value) => Ok(value),
            Err(Failure::Pdf(error)) => Ok(failed(&error, expected)),
            Err(Failure::Case(why)) => Err(format!("{operation}: {why}")),
        };
    };
    let signature = match nth(&document, index) {
        Ok(Some(signature)) => signature,
        Ok(None) => return Err(format!("{operation}: no signature {index}")),
        Err(error) => return before(&error),
    };
    match read {
        Read::Info(shown) => Ok(signature
            .info()
            .map_or_else(|error| failed(&error, expected), |info| none(shown(info)))),
        Read::Verify(shown) => {
            let verified = signature.verify(&options(&request)?);
            if !cfg!(feature = "signing") {
                return without_signing(operation, verified.err(), expected);
            }
            Ok(verified.map_or_else(|error| failed(&error, expected), shown))
        }
    }
}

/// The field of each signature of `document`, in order, `,`-separated, or `none`.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure past [`MOST`] signatures.
fn fields(document: &Document) -> Result<String, Failure> {
    let found = document.signatures()?;
    let mut all = Vec::new();
    while let Some(signature) = found.next()? {
        if all.len() == MOST {
            return Err(Failure::Case(format!("more than {MOST} signatures")));
        }
        all.push(signature.info()?.field);
    }
    Ok(none(all.join(",")))
}

/// `text`, or `none` for empty.
fn none(text: String) -> String {
    if text.is_empty() {
        String::from("none")
    } else {
        text
    }
}

/// Signature `index` of `document`, 0-based; `None` past the last.
///
/// # Errors
///
/// The failure of the first call that fails.
fn nth(document: &Document, index: usize) -> Result<Option<Signature>, PdfError> {
    let found = document.signatures()?;
    for _ in 0..index {
        if found.next()?.is_none() {
            return Ok(None);
        }
    }
    found.next()
}

/// The verify options `request` gives: `roots=` and `time=`.
///
/// # Errors
///
/// When the roots cannot be read.
fn options(request: &Request) -> Result<VerifyOptions, String> {
    let mut options = VerifyOptions::default();
    if let Some(path) = request.roots.as_deref() {
        options.roots =
            fs::read(format!("{ROOT}/{path}")).map_err(|err| format!("{path}: {err}"))?;
    }
    if let Some(time) = request.time.as_deref() {
        time.clone_into(&mut options.time);
    }
    Ok(options)
}

/// The request `args` give; `None` for an unknown or repeated key, or keys that do not go together: `index=` and
/// `read=` both or neither, `time=` exactly with a verify read, `roots=` only with one.
fn parsed(args: &[&str]) -> Option<Request> {
    let mut request = Request::default();
    for &arg in args {
        let (key, value) = arg.split_once('=')?;
        match key {
            "index" if request.index.is_none() => request.index = Some(integer(value)?),
            "read" if request.read.is_none() => {
                request.read = Some(
                    INFO.iter()
                        .find(|pair| pair.0 == value)
                        .map(|pair| Read::Info(pair.1))
                        .or_else(|| {
                            VERIFY
                                .iter()
                                .find(|pair| pair.0 == value)
                                .map(|pair| Read::Verify(pair.1))
                        })?,
                );
            }
            "roots" if request.roots.is_none() => request.roots = Some(String::from(value)),
            "time" if request.time.is_none() => request.time = Some(String::from(value)),
            _ => return None,
        }
    }
    let verify = matches!(request.read, Some(Read::Verify(_)));
    (request.index.is_some() == request.read.is_some()
        && request.time.is_some() == verify
        && (verify || request.roots.is_none()))
    .then_some(request)
}

/// What a signatures case of `args`, without its path, gives for `document`, in a build with signing.
///
/// # Errors
///
/// The failure of the first call that fails but info and verify, whose failure is their code, or a case failure for
/// bad arguments or a missing signature.
pub(crate) fn read(document: &Document, args: &[&str], expected: &str) -> Result<String, Failure> {
    let request = parsed(args).ok_or_else(|| Failure::Case(String::from("bad signatures read")))?;
    let (Some(index), Some(read)) = (request.index, request.read) else {
        return fields(document);
    };
    let signature =
        nth(document, index)?.ok_or_else(|| Failure::Case(format!("no signature {index}")))?;
    Ok(match read {
        Read::Info(shown) => signature
            .info()
            .map_or_else(|error| failed(&error, expected), |info| none(shown(info))),
        Read::Verify(shown) => signature
            .verify(&options(&request).map_err(Failure::Case)?)
            .map_or_else(|error| failed(&error, expected), shown),
    })
}

/// The expected value when `verify`, in a build without signing, failed with `failed`, which must be
/// `CapabilityMissing`.
///
/// # Errors
///
/// When `verify` succeeded or failed otherwise.
fn without_signing(
    operation: &str,
    failed: Option<PdfError>,
    expected: &str,
) -> Result<String, String> {
    let code = failed.map(|error| error.code());
    if code == Some(ErrorCode::CapabilityMissing) {
        Ok(String::from(expected))
    } else {
        Err(format!(
            "{operation}: {} without signing, not CapabilityMissing",
            code.map_or("ok", ErrorCode::name)
        ))
    }
}
