//! The search cases: each hit as `PAGE TEXT X Y WIDTH HEIGHT`, `;`-separated, or `none`; a failing call's code after
//! the hits read before it.

use starlightpdf::PdfError;
use starlightpdf::document::Document;
use starlightpdf::extract::{Hit, SearchOptions};

use crate::{OPEN, draw, failed, integer, open, parse, render, round, source};

/// The hits of `query=` in the file at `relative`, limited by `pages=`, with `case_sensitive`, `regex` and
/// `whole_words`.
///
/// Without rendering a case passes on `CapabilityMissing`, but one expecting `InvalidArgument` or with an empty
/// `pages=`, which no page is read for, gives its expected value.
///
/// # Errors
///
/// For bad arguments, an unreadable file or a case failure, or, without rendering, a case failing before the search,
/// giving a hit, or otherwise than `CapabilityMissing`; a library error is returned as its code.
pub(crate) fn call(
    operation: &str,
    file: bool,
    relative: &str,
    args: &[&str],
    expected: &str,
) -> Result<String, String> {
    let Some((options, queried, others)) = options(args) else {
        return Err(format!("{operation}: bad search argument in {args:?}"));
    };
    if !queried {
        return Err(format!("{operation} needs query="));
    }
    let case = parse(operation, &OPEN, &others)?;
    let document = match source(relative, file)?.and_then(|found| open(&found, &case)) {
        Ok(document) => document,
        Err(error) if cfg!(feature = "rendering") => return Ok(failed(&error, expected)),
        Err(error) => {
            return Err(format!(
                "{operation}: {} before the search",
                error.code().name()
            ));
        }
    };
    let (mut found, error) = hits(&document, &options);
    let unread = expected == "InvalidArgument" || options.pages.as_ref().is_some_and(Vec::is_empty);
    if !cfg!(feature = "rendering") && !unread {
        if !found.is_empty() {
            return Err(format!("{operation}: a hit without rendering"));
        }
        return render::without_rendering(operation, error, expected);
    }
    found.extend(error.map(|failure| failed(&failure, expected)));
    Ok(joined(&found))
}

/// The hits of `options` in `document`, each as [`shown`] gives it, and the failure that ended them, if any.
fn hits(document: &Document, options: &SearchOptions) -> (Vec<String>, Option<PdfError>) {
    let found = match document.search(options) {
        Ok(found) => found,
        Err(error) => return (Vec::new(), Some(error)),
    };
    let mut all = Vec::new();
    loop {
        match found.next() {
            Ok(Some(hit)) => all.push(shown(&hit)),
            Ok(None) => return (all, None),
            Err(error) => return (all, Some(error)),
        }
    }
}

/// `hits`, `;`-separated, or `none`.
fn joined(hits: &[String]) -> String {
    if hits.is_empty() {
        String::from("none")
    } else {
        hits.join(";")
    }
}

/// The hits of `query` in `document`, each as [`shown`] gives it, `;`-separated, or `none`.
///
/// # Errors
///
/// The failure of the search.
pub(crate) fn listed(document: &Document, query: &str) -> Result<String, PdfError> {
    let mut options = SearchOptions::default();
    options.query = String::from(query);
    let (found, error) = hits(document, &options);
    error.map_or_else(|| Ok(joined(&found)), Err)
}

/// The search options of `query=`, `pages=`, `case_sensitive`, `regex` and `whole_words` in `args`, and the other
/// arguments; `None` for one of those repeated or with a bad value.
fn options<'arg>(args: &[&'arg str]) -> Option<(SearchOptions, bool, Vec<&'arg str>)> {
    let mut options = SearchOptions::default();
    let (mut seen, mut others) = (Vec::new(), Vec::new());
    for &arg in args {
        let (key, value) = arg
            .split_once('=')
            .map_or((arg, None), |(key, value)| (key, Some(value)));
        if !["case_sensitive", "pages", "query", "regex", "whole_words"].contains(&key) {
            others.push(arg);
            continue;
        }
        (!seen.contains(&key)).then_some(())?;
        seen.push(key);
        match (key, value) {
            ("case_sensitive", None) => options.case_sensitive = true,
            ("regex", None) => options.regex = true,
            ("whole_words", None) => options.whole_words = true,
            ("query", Some(text)) => options.query = draw::unescaped(text)?,
            ("pages", Some("")) => options.pages = Some(Vec::new()),
            ("pages", Some(text)) => {
                options.pages = Some(text.split(',').map(integer).collect::<Option<Vec<u32>>>()?);
            }
            _ => return None,
        }
    }
    Some((options, seen.contains(&"query"), others))
}

/// `hit` as `PAGE TEXT X Y WIDTH HEIGHT`: its code points as `U+XXXX` joined by `+`, each number rounded to 4 fraction
/// digits.
fn shown(hit: &Hit) -> String {
    let text: Vec<String> = hit
        .text
        .chars()
        .map(|character| format!("U+{:04X}", u32::from(character)))
        .collect();
    format!(
        "{} {} {} {} {} {}",
        hit.page,
        text.join("+"),
        round(hit.x),
        round(hit.y),
        round(hit.width),
        round(hit.height)
    )
}
