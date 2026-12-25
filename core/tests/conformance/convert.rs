//! The `convert_to` cases: the output as escaped text, `none` for no byte, or the error's name.

use core::fmt::Write as _;

use starlightpdf::extract::{ConvertToOptions, OutputFormat};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::progress::Progress;
use starlightpdf::{Capability, PdfError, capabilities};

use crate::draw::unescaped;
use crate::{After, OPEN, failed, integer, open, parse, source};

/// Codes that hold in every build, as they come before the capability.
const EVERY_BUILD: [&str; 2] = ["InvalidArgument", "NotImplemented"];

/// The output of the file at `relative` in `format=`, of `pages=` when given, `cancel=N` progress calls let through.
///
/// Without conversion a case expecting other than [`EVERY_BUILD`] passes on `CapabilityMissing`.
///
/// # Errors
///
/// For bad arguments, an unreadable file, output not UTF-8, or, without conversion, a case expecting other than
/// [`EVERY_BUILD`] failing otherwise than `CapabilityMissing`.
pub(crate) fn call(
    operation: &str,
    file: bool,
    relative: &str,
    args: &[&str],
    expected: &str,
) -> Result<String, String> {
    let mut options = ConvertToOptions::default();
    let (mut format, mut cancel, mut others) = (None, None, Vec::new());
    for &arg in args {
        let bad = || format!("{operation}: bad argument '{arg}'");
        match arg.split_once('=') {
            Some(("format", text)) if format.is_none() => {
                format = Some(text.parse::<OutputFormat>().map_err(|_error| bad())?);
            }
            Some(("pages", "")) if options.pages.is_none() => options.pages = Some(Vec::new()),
            Some(("pages", text)) if options.pages.is_none() => {
                options.pages = Some(
                    text.split(',')
                        .map(integer::<u32>)
                        .collect::<Option<Vec<u32>>>()
                        .ok_or_else(bad)?,
                );
            }
            Some(("cancel", text)) if cancel.is_none() => {
                cancel = Some(integer::<u64>(text).ok_or_else(bad)?);
            }
            _ => others.push(arg),
        }
    }
    options.format = format.ok_or_else(|| format!("{operation} needs format="))?;
    let case = parse(operation, &OPEN, &others)?;
    let document = match source(relative, file)?.and_then(|found| open(&found, &case)) {
        Ok(document) => document,
        Err(error) => return Ok(failed(&error, expected)),
    };
    let counted = cancel.map(After::new);
    let stop = counted.as_ref().map(|after| -> &dyn Progress { after });
    let written = Sink::in_memory(&MemorySinkOptions::default()).and_then(|sink| {
        document.convert_to(&sink, stop, &options)?;
        sink.take_bytes()
    });
    if !capabilities().contains(&Capability::Conversion) && !EVERY_BUILD.contains(&expected) {
        return without_conversion(operation, written.err(), expected);
    }
    match written {
        Ok(bytes) => {
            let text =
                String::from_utf8(bytes).map_err(|_error| format!("{operation}: not UTF-8"))?;
            Ok(
                if unescaped(expected).as_deref() == Some(text.as_str())
                    || (text.is_empty() && expected == "none")
                {
                    String::from(expected)
                } else {
                    escaped(&text)
                },
            )
        }
        Err(error) => Ok(failed(&error, expected)),
    }
}

/// `text` as the cases write it: `none` when empty; else `\\` for a backslash, `\n` for a line feed, `\uXXXX` for
/// another character outside U+0020 to U+007E.
fn escaped(text: &str) -> String {
    if text.is_empty() {
        return String::from("none");
    }
    let mut shown = String::new();
    for character in text.chars() {
        match character {
            '\\' => shown.push_str("\\\\"),
            '\n' => shown.push_str("\\n"),
            ' '..='~' => shown.push(character),
            _ => {
                let _infallible = write!(shown, "\\u{:04X}", u32::from(character));
            }
        }
    }
    shown
}

/// Without conversion such a case must fail with `CapabilityMissing`.
///
/// # Errors
///
/// Unless `failed` is `CapabilityMissing`.
fn without_conversion(
    operation: &str,
    failed: Option<PdfError>,
    expected: &str,
) -> Result<String, String> {
    let code = failed.map(|error| error.code().name());
    if code == Some("CapabilityMissing") {
        Ok(String::from(expected))
    } else {
        Err(format!(
            "{operation}: {} without conversion, not CapabilityMissing",
            code.unwrap_or("ok")
        ))
    }
}
