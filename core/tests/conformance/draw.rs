//! The `draw_path` and `draw_text` cases, and what a page gives after a draw, saved and reopened strict.

use starlightpdf::PdfError;
use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{
    CreateOptions, Document, OpenOptions, PageOptions, SaveMode, SaveOptions,
};
use starlightpdf::drawing::{DrawPathOptions, DrawTextOptions};
use starlightpdf::extract::{BlockUnit, BlocksOptions};
use starlightpdf::input::Source;
use starlightpdf::page::Page;

use crate::render::{self, is_code};
use crate::{
    Case, Failure, blocks, decimal, failed, fonts, from_bytes, image_read, integer, policy, reopen,
    save_bytes, search, stamp, twice, warnings,
};

/// One draw of a case.
pub(crate) enum Draw {
    /// `draw_path`.
    Path(DrawPathOptions),
    /// `draw_text`.
    Text(Text),
}

impl Draw {
    /// Whether it adds fonts first.
    const fn adds(&self) -> bool {
        matches!(*self, Self::Text(ref text) if !text.fonts.is_empty())
    }

    /// Draws on `page` of `document`, or a page of its own, once its fonts are added.
    ///
    /// # Errors
    ///
    /// As [`attempt`], or a case failure if a font file cannot be read.
    pub(crate) fn on(
        &self,
        document: &Document,
        page: &Page,
        expected: &str,
    ) -> Result<(), Failure> {
        let text = match *self {
            Self::Path(ref options) => {
                return attempt(document, expected, || page.draw_path(None, options));
            }
            Self::Text(ref text) => text,
        };
        let sources: Vec<Source> = text
            .fonts
            .iter()
            .map(|path| from_bytes(path))
            .collect::<Result<_, Failure>>()?;
        let own = text.page.map(|index| paged(document, index)).transpose()?;
        attempt(document, expected, || {
            fonts::add(document, &sources, text.whole)?;
            own.as_ref().unwrap_or(page).draw_text(None, &text.options)
        })
    }

    /// Takes the option `key` with its `value`; `None` when either is bad.
    pub(crate) fn set(&mut self, key: &str, value: Option<&str>) -> Option<()> {
        match (self, value) {
            (&mut Self::Path(ref mut options), Some(given)) => set_path(options, key, given),
            (&mut Self::Text(ref mut text), None) if key == "whole" => {
                text.whole = true;
                Some(())
            }
            (&mut Self::Text(ref mut text), Some(given)) => {
                match key {
                    "add" => text.fonts = given.split(',').map(String::from).collect(),
                    "page" => text.page = Some(integer(given)?),
                    _ => return set_text(&mut text.options, key, given),
                }
                Some(())
            }
            (&mut (Self::Path(_) | Self::Text(_)), None) => None,
        }
    }

    /// Whether `whole` comes with `add=`.
    pub(crate) const fn sound(&self) -> bool {
        match *self {
            Self::Path(_) => true,
            Self::Text(ref text) => !text.whole || !text.fonts.is_empty(),
        }
    }

    /// A `draw_text` without options.
    pub(crate) fn text() -> Self {
        Self::Text(Text::default())
    }
}

/// What a case asks.
#[derive(Default)]
struct Request {
    /// `at=`.
    at: String,
    /// The draws, in order.
    draws: Vec<Draw>,
    /// `find=`: byte strings for `read=program`, text for `read=search`.
    find: Option<String>,
    /// `fit=`.
    fit: Option<u32>,
    /// `index=`.
    index: Option<u32>,
    /// `page_width=` and `page_height=`.
    page: InsertBlankPageOptions,
    /// `read=`; empty: `ok`.
    read: String,
    /// `unit=`.
    unit: Option<BlockUnit>,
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
                let (key, value) = arg
                    .split_once('=')
                    .map_or((*arg, None), |(name, text)| (name, Some(text)));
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
    fn set(&mut self, key: &str, given: Option<&str>) -> Option<bool> {
        let Some(value) = given else {
            return Some(false);
        };
        match key {
            "at" => self.at = String::from(value),
            "find" => self.find = Some(String::from(value)),
            "fit" => self.fit = Some(integer(value)?),
            "index" => self.index = Some(integer(value)?),
            "page_height" => self.page.height = Some(decimal(value)?),
            "page_width" => self.page.width = Some(decimal(value)?),
            "read" => {
                matches!(
                    value,
                    "blocks" | "font" | "fonts" | "program" | "render" | "search"
                )
                .then_some(())?;
                self.read = String::from(value);
            }
            "unit" => self.unit = Some(value.parse().ok()?),
            _ => return Some(false),
        }
        Some(true)
    }
}

/// A `draw_text` of a case.
#[derive(Default)]
pub(crate) struct Text {
    /// `add=`: the paths of the fonts to add first.
    fonts: Vec<String>,
    /// The options.
    options: DrawTextOptions,
    /// `page=`: the page to draw on, not the case's.
    page: Option<u32>,
    /// `whole`: whether to add them so.
    whole: bool,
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
            Draw::text()
        } else {
            Draw::Path(DrawPathOptions::default())
        }
    };
    let request = Request::of(args, blank)
        .filter(|request| {
            let sized = request.page.width.is_some() || request.page.height.is_some();
            (request.fit.is_none() || request.read == "render")
                && (request.unit.is_none() || request.read == "blocks")
                && request.draws.iter().all(Draw::sound)
                && request.at.is_empty() == (request.read != "font")
                && match (request.read.as_str(), request.find.as_deref()) {
                    ("program", Some(find)) => fonts::finds(find).is_some(),
                    ("search", Some(find)) => unescaped(find).is_some(),
                    (way, find) => find.is_none() && !matches!(way, "program" | "search"),
                }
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
/// Where a draw adds fonts, a new document is saved and opened first, and an incremental save must read as a rewrite.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure as [`attempt`] and [`read`] give or, without rendering,
/// for a text drawn or failing otherwise than `CapabilityMissing`.
fn drawn(relative: &str, request: &Request, expected: &str) -> Result<String, Failure> {
    let index = request.index.unwrap_or(0);
    let adds = request.draws.iter().any(Draw::adds);
    let (document, page) = if relative == "-" {
        let blank = Document::create(policy(None)?.as_ref(), &CreateOptions::default())?;
        let page = blank.insert_blank_page(&request.page)?;
        if adds {
            let bytes = save_bytes(&blank, &SaveOptions::default(), None)?;
            let document = reopen(bytes, &Case::default())?;
            let opened = paged(&document, 0)?;
            (document, opened)
        } else {
            (blank, page)
        }
    } else {
        let document = Document::open(
            &from_bytes(relative)?,
            policy(None)?.as_ref(),
            &OpenOptions::default(),
        )?;
        let page = paged(&document, index)?;
        (document, page)
    };
    for draw in &request.draws {
        let outcome = draw.on(&document, &page, expected);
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
    let find = request.find.as_deref().unwrap_or_default();
    let seen = |saved: &Document| match request.read.as_str() {
        "font" => fonts::entries(saved, index, &request.at),
        "fonts" => fonts::held(saved),
        "program" => fonts::program(saved, index, &fonts::finds(find).unwrap_or_default()),
        "search" => Ok(search::listed(saved, &unescaped(find).unwrap_or_default())?),
        way => {
            let unit = request.unit.unwrap_or(BlockUnit::Character);
            shown(saved, index, (way, unit), request.fit, expected)
        }
    };
    let mut save = SaveOptions::default();
    let rewritten = resaved(&document, &save, &strict(), seen)?;
    if adds {
        save.mode = SaveMode::Incremental;
        let updated = resaved(&document, &save, &strict(), seen)?;
        if updated != rewritten {
            return Err(Failure::Case(format!(
                "'{rewritten}' of a rewrite, '{updated}' of an incremental save"
            )));
        }
    }
    Ok(rewritten)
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

/// Page `index` of `document`.
///
/// # Errors
///
/// As [`Document::page`].
pub(crate) fn paged(document: &Document, index: u32) -> Result<Page, PdfError> {
    let mut options = PageOptions::default();
    options.index = index;
    document.page(&options)
}

/// Reads as [`shown`] what [`resaved`] gives of a rewrite of `document`.
///
/// # Errors
///
/// As [`resaved`] and [`shown`].
pub(crate) fn read(
    document: &Document,
    index: u32,
    way: &str,
    fit: Option<u32>,
    expected: &str,
) -> Result<String, Failure> {
    resaved(document, &SaveOptions::default(), &strict(), |saved| {
        shown(saved, index, (way, BlockUnit::Character), fit, expected)
    })
}

/// Saves `document` twice with `options`, reopens it as `strict`, a strict case, says and gives what `seen` does, which must leave no warning.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if two saves differ, there is a warning or as `seen`
/// gives.
pub(crate) fn resaved(
    document: &Document,
    options: &SaveOptions,
    strict: &Case,
    seen: impl FnOnce(&Document) -> Result<String, Failure>,
) -> Result<String, Failure> {
    let saved = reopen(twice(document, options, None, strict)?, strict)?;
    let value = seen(&saved)?;
    let found = warnings("warnings", strict, &saved)?;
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

/// `way` of page `index` of `saved`.
///
/// `render`, its pixels as [`render::shown_at`] gives them; `blocks`, its blocks in `unit` as a `blocks` case gives them;
/// `matrix`, as [`image_read`] gives it; `artifact`, as [`stamp::artifact`] does; empty, `ok`.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure as [`render::shown_at`], [`image_read`] and
/// [`stamp::artifact`] give.
fn shown(
    saved: &Document,
    index: u32,
    (way, unit): (&str, BlockUnit),
    fit: Option<u32>,
    expected: &str,
) -> Result<String, Failure> {
    match way {
        "render" => render::shown_at(saved, index, fit, expected),
        "blocks" => {
            let mut options = BlocksOptions::default();
            options.unit = unit;
            Ok(blocks::blocks(saved, index, options)?)
        }
        "matrix" => image_read(saved, index, way),
        "artifact" => stamp::artifact(saved, index),
        _ => Ok(String::from("ok")),
    }
}

/// The case of opening strict.
fn strict() -> Case {
    Case {
        strict: true,
        ..Case::default()
    }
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
