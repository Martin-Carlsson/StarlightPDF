//! The text cases: each span of a page as `TEXT [FONT] SIZE [COLOR] OPACITY X Y WIDTH HEIGHT`, `;`-separated, or `none`.

use starlightpdf::document::{Document, PageOptions};
use starlightpdf::extract::{TextOptions, TextSpan};

use crate::{Failure, OPEN, failed, has, integer, open, parse, render, round, source};

/// The spans of page `index=` of the file at `relative`, with `reading_order`.
///
/// Without rendering a case passes on `CapabilityMissing`.
///
/// # Errors
///
/// For bad arguments, an unreadable file or a case failure, or, without rendering, a case failing before the spans or
/// otherwise than `CapabilityMissing`; a library error is returned as its code.
pub(crate) fn call(
    operation: &str,
    file: bool,
    relative: &str,
    args: &[&str],
    expected: &str,
) -> Result<String, String> {
    let (mut page, mut others) = (None, Vec::new());
    for &arg in args {
        match arg.split_once('=') {
            Some(("index", text)) if page.is_none() => {
                page = Some(
                    integer::<u32>(text)
                        .ok_or_else(|| format!("{operation}: bad argument '{arg}'"))?,
                );
            }
            _ => others.push(arg),
        }
    }
    let Some(index) = page else {
        return Err(format!("{operation} needs index="));
    };
    let case = parse(
        operation,
        &[OPEN.as_slice(), &["reading_order"]].concat(),
        &others,
    )?;
    let mut options = TextOptions::default();
    options.reading_order = has(&case, "reading_order");
    let document = match source(relative, file)?.and_then(|found| open(&found, &case)) {
        Ok(document) => document,
        Err(error) if cfg!(feature = "rendering") => return Ok(failed(&error, expected)),
        Err(error) => {
            return Err(format!(
                "{operation}: {} before the spans",
                error.code().name()
            ));
        }
    };
    let listed = spans(&document, index, options);
    if !cfg!(feature = "rendering") {
        return match listed {
            Err(Failure::Case(why)) => Err(format!("{operation}: {why}")),
            Err(Failure::Pdf(error)) => render::without_rendering(operation, Some(error), expected),
            Ok(_) => render::without_rendering(operation, None, expected),
        };
    }
    match listed {
        Ok(found) => Ok(found),
        Err(Failure::Case(why)) => Err(format!("{operation}: {why}")),
        Err(Failure::Pdf(error)) => Ok(failed(&error, expected)),
    }
}

/// `span` as `TEXT [FONT] SIZE [COLOR] OPACITY X Y WIDTH HEIGHT`: its code points as `U+XXXX` joined by `+`, font and
/// color in brackets, each number rounded to 4 fraction digits.
fn shown(span: &TextSpan) -> String {
    let text: Vec<String> = span
        .text
        .chars()
        .map(|character| format!("U+{:04X}", u32::from(character)))
        .collect();
    format!(
        "{} [{}] {} [{}] {} {} {} {} {}",
        text.join("+"),
        span.font,
        round(span.font_size),
        span.color,
        round(span.opacity),
        round(span.x),
        round(span.y),
        round(span.width),
        round(span.height)
    )
}

/// Each span of page `index` of `document` with `options`, as [`shown`] gives it, `;`-separated, or `none`.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure for a span with a layer.
pub(crate) fn spans(
    document: &Document,
    index: u32,
    options: TextOptions,
) -> Result<String, Failure> {
    let mut at = PageOptions::default();
    at.index = index;
    let found = document
        .page(&at)
        .and_then(|page| page.text(&options))
        .map_err(Failure::Pdf)?;
    let mut all = Vec::new();
    while let Some(span) = found.next().map_err(Failure::Pdf)? {
        if span.layer.is_some() {
            return Err(Failure::Case(String::from("a span with a layer")));
        }
        all.push(shown(&span));
    }
    Ok(if all.is_empty() {
        String::from("none")
    } else {
        all.join(";")
    })
}
