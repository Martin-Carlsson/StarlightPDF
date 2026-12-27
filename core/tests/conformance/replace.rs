//! The `replace_text` cases: how many matches a replacement gives and what the document reads after it, saved both ways
//! and reopened strict.

use starlightpdf::document::{Document, SaveOptions};
use starlightpdf::edit::ReplaceTextOptions;
use starlightpdf::input::Source;
use starlightpdf::progress::Progress;

use crate::draw::unescaped;
use crate::edit::{self, begun, fault, incremental, read_saved};
use crate::{After, Failure, failed, fonts, from_bytes, integer, render, save_bytes};

/// The keys of a replacement; the others are the case's.
const KEYS: [&str; 10] = [
    "add",
    "cancel",
    "case_sensitive",
    "fallback",
    "pages",
    "query",
    "regex",
    "replacement",
    "whole",
    "whole_words",
];

/// The replacement of a case.
#[derive(Default)]
struct Replacement {
    /// `cancel` (0) or `cancel=N`: the progress calls let through.
    cancel: Option<u64>,
    /// `add=`: the paths of the fonts to add first.
    fonts: Vec<String>,
    /// The options.
    options: ReplaceTextOptions,
    /// `whole`: whether to add them so.
    whole: bool,
}

impl Replacement {
    /// Replaces in `document`, once its fonts are added; how many matches.
    ///
    /// # Errors
    ///
    /// The failure of the replacement, or a case failure if a font cannot be added, but by `CapabilityMissing` without
    /// rendering, or one that fails or finds no match changes `document` or what it saves, either way.
    fn on(&self, document: &Document) -> Result<u64, Failure> {
        let sources: Vec<Source> = self
            .fonts
            .iter()
            .map(|path| from_bytes(path))
            .collect::<Result<_, Failure>>()?;
        let added = fonts::add(document, &sources, self.whole);
        if cfg!(feature = "rendering") || sources.is_empty() {
            added.map_err(|error| fault("the fonts", Failure::Pdf(error)))?;
        } else {
            drop(render::without_rendering("the fonts", added.err(), "").map_err(Failure::Case)?);
        }
        let state = || {
            let saved = |options| save_bytes(document, &options, None).ok();
            (
                document.has_changes().ok(),
                saved(SaveOptions::default()),
                saved(incremental()),
            )
        };
        let before = state();
        let counted = self.cancel.map(After::new);
        let stop = counted.as_ref().map(|after| -> &dyn Progress { after });
        let outcome = document.replace_text(stop, &self.options);
        if !matches!(outcome, Ok(1..)) && before != state() {
            return Err(Failure::Case(match outcome {
                Ok(_) => String::from("no match, but the document changed"),
                Err(error) => format!(
                    "failing with {}, it changed the document",
                    error.code().name()
                ),
            }));
        }
        outcome.map_err(Failure::Pdf)
    }

    /// Takes the option `key` with its `value`; `None` when either is bad.
    fn set(&mut self, key: &str, value: Option<&str>) -> Option<()> {
        let options = &mut self.options;
        match (key, value) {
            ("cancel", None) => self.cancel = Some(0),
            ("case_sensitive", None) => options.case_sensitive = true,
            ("regex", None) => options.regex = true,
            ("whole", None) => self.whole = true,
            ("whole_words", None) => options.whole_words = true,
            ("add", Some(given)) => self.fonts = given.split(',').map(String::from).collect(),
            ("cancel", Some(given)) => self.cancel = Some(integer(given)?),
            ("fallback", Some(given)) => {
                options.fallback = given.split(',').map(String::from).collect();
            }
            ("pages", Some("")) => options.pages = Some(Vec::new()),
            ("pages", Some(given)) => {
                options.pages = Some(given.split(',').map(integer).collect::<Option<_>>()?);
            }
            ("query", Some(given)) => options.query = unescaped(given)?,
            ("replacement", Some(given)) => options.replacement = unescaped(given)?,
            _ => return None,
        }
        Some(())
    }

    /// Whether no page is read for it, so that it gives `expected` without rendering too.
    fn unread(&self, expected: &str) -> bool {
        let control = |own: char| own.is_control() && own != '\n';
        expected == "InvalidArgument" && !self.options.replacement.contains(control)
            || self.options.pages.as_ref().is_some_and(Vec::is_empty)
    }
}

/// Replaces as `args` say in the PDF at `relative`, or `-` for a new document, saves both ways, reopens strict and
/// reads: the count, then what `read=` gives.
///
/// Without rendering a case passes on `CapabilityMissing`, but one expecting `InvalidArgument`, unless for a control
/// character in `replacement=`, or with an empty `pages=`, which no page is read for, gives its expected value.
///
/// # Errors
///
/// For a bad argument or expected value, an unreadable file, a failure of any call but the replacement, or a case
/// failure, or, without rendering, a replacement ending otherwise; the failure of a replacement is returned as its code.
pub(crate) fn call(relative: &str, args: &[&str], expected: &str) -> Result<String, String> {
    let (replacement, request) = requested(args)
        .filter(|found| found.1.sound(relative == "-") && found.1.way() != "pixels")
        .ok_or("replace_text: bad arguments")?;
    match replaced(relative, (&replacement, &request), expected) {
        Ok(value) => Ok(value),
        Err(Failure::Pdf(error)) => Ok(failed(&error, expected)),
        Err(Failure::Case(why)) => Err(format!("replace_text: {why}")),
    }
}

/// The count of `replacement` in the document [`begun`] gives and what `request` reads of it.
///
/// # Errors
///
/// As [`Replacement::on`] and [`read_saved`], or a case failure as [`begun`] gives or, without rendering, for a
/// replacement of read pages ending otherwise than `CapabilityMissing`.
fn replaced(
    relative: &str,
    (replacement, request): (&Replacement, &edit::Request),
    expected: &str,
) -> Result<String, Failure> {
    let document =
        begun(relative, request).map_err(|failure| fault("before the replacement", failure))?;
    let outcome = replacement.on(&document);
    if !cfg!(feature = "rendering") && !replacement.unread(expected) {
        let error = match outcome {
            Ok(_) => None,
            Err(Failure::Pdf(error)) => Some(error),
            Err(failure @ Failure::Case(_)) => return Err(failure),
        };
        return render::without_rendering("the replacement", error, expected)
            .map_err(Failure::Case);
    }
    let count = outcome?;
    let wanted = expected.split_once(' ').map_or(expected, |parts| parts.1);
    let read = read_saved(&document, request, None, wanted)?;
    Ok(if request.way().is_empty() {
        count.to_string()
    } else {
        format!("{count} {read}")
    })
}

/// The replacement and the rest of the request of `args`: any draws and annotations, then after `replace` both; `None`
/// when an argument is bad.
fn requested(args: &[&str]) -> Option<(Replacement, edit::Request)> {
    let (before, after) = match args.iter().position(|&arg| arg == "replace") {
        Some(at) => (args.get(..at)?, args.get(at.saturating_add(1)..)?),
        None => (&[][..], args),
    };
    (before.is_empty() == (after.len() == args.len())).then_some(())?;
    let mut replacement = Replacement::default();
    let (mut seen, mut others) = (Vec::new(), Vec::new());
    for &arg in after {
        let (key, value) = arg
            .split_once('=')
            .map_or((arg, None), |(name, text)| (name, Some(text)));
        if KEYS.contains(&key) {
            (!seen.contains(&key)).then_some(())?;
            seen.push(key);
            replacement.set(key, value)?;
        } else {
            others.push(arg);
        }
    }
    let request = edit::Request::around("replace_text", before, &others)?;
    (seen.contains(&"query") && (!replacement.whole || !replacement.fonts.is_empty()))
        .then_some((replacement, request))
}
