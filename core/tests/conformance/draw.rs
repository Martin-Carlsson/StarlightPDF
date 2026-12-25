//! The `draw_path` and `draw_text` cases, and what a page gives after a draw, saved and reopened strict.

use starlightpdf::PdfError;
use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{CreateOptions, Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::drawing::{DrawPathOptions, DrawTextOptions};
use starlightpdf::extract::{BlockUnit, BlocksOptions};
use starlightpdf::page::Page;

use crate::render::{self, is_code};
use crate::{
    Case, Failure, blocks, decimal, failed, from_bytes, image_read, integer, reopen, save_bytes,
    stamp, twice, warnings,
};

/// One draw of a case.
enum Draw {
    /// `draw_path`.
    Path(DrawPathOptions),
    /// `draw_text`.
    Text(DrawTextOptions),
}

impl Draw {
    /// Draws on `page`.
    ///
    /// # Errors
    ///
    /// As [`Page::draw_path`] and [`Page::draw_text`].
    fn on(&self, page: &Page) -> Result<(), PdfError> {
        match *self {
            Self::Path(ref options) => page.draw_path(None, options),
            Self::Text(ref options) => page.draw_text(None, options),
        }
    }

    /// Takes the option `key` with its `value`; `None` when either is bad.
    fn set(&mut self, key: &str, value: &str) -> Option<()> {
        match *self {
            Self::Path(ref mut options) => set_path(options, key, value),
            Self::Text(ref mut options) => set_text(options, key, value),
        }
    }
}

/// What a case asks.
#[derive(Default)]
struct Request {
    /// The draws, in order.
    draws: Vec<Draw>,
    /// `fit=`.
    fit: Option<u32>,
    /// `index=`.
    index: Option<u32>,
    /// `page_width=` and `page_height=`.
    page: InsertBlankPageOptions,
    /// `read=`; empty: `ok`.
    read: String,
}

impl Request {
    /// The request of `args`, whose draws start as `blank` gives; `None` when an argument is bad.
    fn of(args: &[&str], blank: impl Fn() -> Draw) -> Option<Self> {
        let mut request = Self::default();
        let mut whole = Vec::new();
        for given in args.split(|&arg| arg == "then") {
            let mut draw = blank();
            let mut own = Vec::new();
            for arg in given {
                let (key, value) = arg.split_once('=')?;
                let keys = if request.set(key, value)? {
                    &mut whole
                } else {
                    draw.set(key, value)?;
                    &mut own
                };
                if keys.contains(&key) {
                    return None;
                }
                keys.push(key);
            }
            request.draws.push(draw);
        }
        Some(request)
    }

    /// Whether `key` is one of the case rather than of a draw, then taken with its `value`; `None` when that is bad.
    fn set(&mut self, key: &str, value: &str) -> Option<bool> {
        match key {
            "fit" => self.fit = Some(integer(value)?),
            "index" => self.index = Some(integer(value)?),
            "page_height" => self.page.height = Some(decimal(value)?),
            "page_width" => self.page.width = Some(decimal(value)?),
            "read" => {
                matches!(value, "blocks" | "render").then_some(())?;
                self.read = String::from(value);
            }
            _ => return Some(false),
        }
        Some(true)
    }
}

/// Runs `draw` on a page of `document`.
///
/// # Errors
///
/// The failure of `draw`, or, where `expected` is an error code, a case failure if the document then saves otherwise
/// than before it.
pub(crate) fn attempt(
    document: &Document,
    expected: &str,
    draw: impl FnOnce() -> Result<(), PdfError>,
) -> Result<(), Failure> {
    let saved = || save_bytes(document, &SaveOptions::default(), None).ok();
    let before = is_code(expected).then(saved);
    let Err(error) = draw() else {
        return Ok(());
    };
    if before.is_some_and(|bytes| bytes != saved()) {
        return Err(Failure::Case(format!(
            "failing with {}, the draw changed the document",
            error.code().name()
        )));
    }
    Err(Failure::Pdf(error))
}

/// Draws as `args` say on the PDF at `relative`, or `-` for a new document of one page, saves, reopens strict and reads.
///
/// Without rendering every text case passes on `CapabilityMissing`.
///
/// # Errors
///
/// For a bad argument or expected value, an unreadable file or a case failure, or, without rendering, a text drawn or
/// failing otherwise; a library error is returned as its code.
pub(crate) fn call(
    operation: &str,
    relative: &str,
    args: &[&str],
    expected: &str,
) -> Result<String, String> {
    let blank = || {
        if operation == "draw_text" {
            Draw::Text(DrawTextOptions::default())
        } else {
            Draw::Path(DrawPathOptions::default())
        }
    };
    let request = Request::of(args, blank)
        .filter(|request| {
            let sized = request.page.width.is_some() || request.page.height.is_some();
            (request.fit.is_none() || request.read == "render")
                && !(if relative == "-" {
                    request.index.is_some()
                } else {
                    sized
                })
        })
        .ok_or_else(|| format!("{operation}: bad arguments"))?;
    match drawn(relative, &request, expected) {
        Ok(value) => Ok(value),
        Err(Failure::Pdf(error)) => Ok(failed(&error, expected)),
        Err(Failure::Case(why)) => Err(format!("{operation}: {why}")),
    }
}

/// Draws `request`'s draws in order on its page of the PDF at `relative`, or `-`, and reads as [`read`].
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure as [`attempt`] and [`read`] give or, without rendering,
/// for a text drawn or failing otherwise than `CapabilityMissing`.
fn drawn(relative: &str, request: &Request, expected: &str) -> Result<String, Failure> {
    let index = request.index.unwrap_or(0);
    let (document, page) = if relative == "-" {
        let document = Document::create(None, &CreateOptions::default())?;
        let page = document.insert_blank_page(&request.page)?;
        (document, page)
    } else {
        let document = Document::open(&from_bytes(relative)?, None, &OpenOptions::default())?;
        let mut options = PageOptions::default();
        options.index = index;
        let page = document.page(&options)?;
        (document, page)
    };
    for draw in &request.draws {
        let outcome = attempt(&document, expected, || draw.on(&page));
        if !cfg!(feature = "rendering") && matches!(draw, Draw::Text(_)) {
            let error = match outcome {
                Ok(()) => None,
                Err(Failure::Pdf(error)) => Some(error),
                Err(failure @ Failure::Case(_)) => return Err(failure),
            };
            return render::without_rendering("the draw", error, expected).map_err(Failure::Case);
        }
        outcome?;
    }
    read(&document, index, &request.read, request.fit, expected)
}

/// A real as [`decimal`] takes, `NaN`, `Infinity` or `-Infinity`.
pub(crate) fn number(text: &str) -> Option<f64> {
    match text {
        "-Infinity" => Some(f64::NEG_INFINITY),
        "Infinity" => Some(f64::INFINITY),
        "NaN" => Some(f64::NAN),
        _ => decimal(text),
    }
}

/// Saves `document` twice, reopens it strict and reads `way` of page `index`, which must leave no warning.
///
/// `render`, its pixels as [`render::shown_at`] gives them; `blocks`, its characters as a `blocks` case gives them;
/// `matrix`, as [`image_read`] gives it; `artifact`, as [`stamp::artifact`] does; empty, `ok`.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if two saves differ, there is a warning, or as
/// [`render::shown_at`], [`image_read`] and [`stamp::artifact`] give.
pub(crate) fn read(
    document: &Document,
    index: u32,
    way: &str,
    fit: Option<u32>,
    expected: &str,
) -> Result<String, Failure> {
    let strict = Case {
        strict: true,
        ..Case::default()
    };
    let bytes = twice(document, &SaveOptions::default(), None, &strict)?;
    let saved = reopen(bytes, &strict)?;
    let value = match way {
        "render" => render::shown_at(&saved, index, fit, expected)?,
        "blocks" => {
            let mut options = BlocksOptions::default();
            options.unit = BlockUnit::Character;
            blocks::blocks(&saved, index, options)?
        }
        "matrix" => image_read(&saved, index, way)?,
        "artifact" => stamp::artifact(&saved, index)?,
        _ => String::from("ok"),
    };
    let found = warnings("warnings", &strict, &saved)?;
    if found == "none" {
        Ok(value)
    } else {
        Err(Failure::Case(format!("warnings: {found}")))
    }
}

/// Sets `key`'s `value` in `options`; `None` when either is bad.
fn set_path(options: &mut DrawPathOptions, key: &str, value: &str) -> Option<()> {
    let text = || String::from(value);
    match key {
        "blend_mode" => options.blend_mode = value.parse().ok()?,
        "clip" => options.clip = text(),
        "dash" => options.dash = value.split(',').map(number).collect::<Option<_>>()?,
        "fill" => options.fill = text(),
        "fill_rule" => options.fill_rule = value.parse().ok()?,
        "opacity" => options.opacity = Some(number(value)?),
        "path" => options.path = text(),
        "pattern" => options.pattern = text(),
        "pattern_size" => options.pattern_size = Some(number(value)?),
        "stroke" => options.stroke = text(),
        "stroke_width" => options.stroke_width = Some(number(value)?),
        _ => return None,
    }
    Some(())
}

/// Sets `key`'s `value` in `options`; `None` when either is bad.
fn set_text(options: &mut DrawTextOptions, key: &str, value: &str) -> Option<()> {
    match key {
        "align" => options.align = value.parse().ok()?,
        "color" => options.color = String::from(value),
        "direction" => options.direction = value.parse().ok()?,
        "fallback" => options.fallback = value.split(',').map(String::from).collect(),
        "font" => options.font = String::from(value),
        "font_size" => options.font_size = Some(number(value)?),
        "line_height" => options.line_height = Some(number(value)?),
        "opacity" => options.opacity = Some(number(value)?),
        "text" => options.text = unescaped(value)?,
        "width" => options.width = Some(number(value)?),
        "x" => options.x = number(value)?,
        "y" => options.y = number(value)?,
        _ => return None,
    }
    Some(())
}

/// `text` with `\\` as a backslash, `\n` as a line feed and `\uXXXX` as that code point; `None` for another escape.
pub(crate) fn unescaped(text: &str) -> Option<String> {
    let mut found = String::new();
    let mut rest = text.chars();
    while let Some(character) = rest.next() {
        if character != '\\' {
            found.push(character);
            continue;
        }
        found.push(match rest.next()? {
            '\\' => '\\',
            'n' => '\n',
            'u' => {
                let digits = rest.as_str().get(..4)?;
                rest = rest.as_str().get(4..)?.chars();
                digits
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
                    .then_some(())?;
                char::from_u32(u32::from_str_radix(digits, 16).ok()?)?
            }
            _ => return None,
        });
    }
    Some(found)
}
