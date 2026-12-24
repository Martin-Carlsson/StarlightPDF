//! The render cases: their keys, and the pixels and errors they expect.

use core::sync::atomic::{AtomicU64, Ordering};

use starlightpdf::document::{CloseOptions, Document, PageOptions};
use starlightpdf::images::RasterFormat;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::page::Page;
use starlightpdf::progress::Progress;
use starlightpdf::rendering::{ColorSpace, RenderOptions, RenderUsage};
use starlightpdf::{ErrorCode, PdfError};

use crate::decode::Image;
use crate::optimize;
use crate::{
    COLOR_SPACES, Case, EDITS, Failure, IMPOSED, OPEN, SAVE, SPLIT, combine, digest, failed, has,
    integer, lookup, open, parse, picked, reopen, save_bytes, sheets, source, turned, twice,
    warnings,
};

/// The keys of a render besides those of open.
const KEYS: [&str; 11] = [
    "cancel",
    "closed",
    "color_space",
    "counted",
    "fit",
    "format",
    "index",
    "quality",
    "read",
    "resolution",
    "usage",
];

/// Each `format=` value.
const RASTERS: [(RasterFormat, &str); 4] = [
    (RasterFormat::Heif, "Heif"),
    (RasterFormat::Jpeg, "Jpeg"),
    (RasterFormat::Png, "Png"),
    (RasterFormat::Tiff, "Tiff"),
];

/// The keys of a render after a save, besides those of open and of the save.
const SAVED: [&str; 3] = ["resolution", "saved", "usage"];

/// Each `usage=` value.
const USAGES: [(RenderUsage, &str); 2] = [
    (RenderUsage::Display, "Display"),
    (RenderUsage::Print, "Print"),
];

/// The expected value of a save whose warnings a render records too.
const WITHIN: &str = "within-render";

/// A progress callback that returns false after `allowed` calls.
struct After {
    /// The calls let through.
    allowed: u64,
    /// The calls so far.
    calls: AtomicU64,
}

impl Progress for After {
    fn update(&self, done: u64, total: u64) -> bool {
        let _: (u64, u64) = (done, total);
        self.calls.fetch_add(1, Ordering::Relaxed) < self.allowed
    }
}

/// How a render after a save is compared.
struct Comparison<'case> {
    /// The case's expected value.
    expected: &'case str,
    /// `grey~T`.
    grey: bool,
    /// What a comparison that holds gives.
    holds: &'case str,
    /// The most each channel may differ.
    tolerance: u8,
}

impl<'case> Comparison<'case> {
    /// `same`, `same~T` or `grey~T`; an error code's name compares as `same` and gives `same` when it holds, so a save
    /// that succeeds fails the case; `None` for anything else.
    fn of(expected: &'case str) -> Option<Self> {
        if expected.starts_with(|first: char| first.is_ascii_uppercase()) && is_code(expected) {
            return Some(Self {
                expected,
                grey: false,
                holds: "same",
                tolerance: 0,
            });
        }
        let (grey, allowed) = match expected.split_once('~') {
            None if expected == "same" => (false, "0"),
            Some(("same", allowed)) => (false, allowed),
            Some(("grey", allowed)) => (true, allowed),
            _ => return None,
        };
        if !allowed.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        Some(Self {
            expected,
            grey,
            holds: expected,
            tolerance: integer(allowed)?,
        })
    }
}

/// A pixel a case names.
pub(crate) struct Expected<'case> {
    /// The colour, a byte a channel.
    colour: Vec<u8>,
    /// Pixels from the left.
    column: usize,
    /// `!`: the pixel must differ from the colour by more than the tolerance.
    differs: bool,
    /// Pixels from the top.
    row: usize,
    /// The token.
    token: &'case str,
    /// The most each channel may differ.
    tolerance: u8,
}

/// A case's render.
#[derive(Default)]
struct Request<'case> {
    /// `cancel` (0) or `cancel=N`: the progress calls let through before one returns false.
    cancel: Option<u64>,
    /// `closed`: close the document right before the render, which then fails before checking the capability.
    closed: bool,
    /// `counted`: count the pages before getting the page.
    counted: bool,
    /// `index=`.
    index: u32,
    /// The options.
    options: RenderOptions,
    /// The keys given.
    seen: Vec<&'case str>,
    /// `read=warnings`.
    warnings: bool,
}

impl<'case> Request<'case> {
    /// Takes `key` with its `value`; `None` when either is bad.
    fn set(&mut self, key: &'case str, value: Option<&str>) -> Option<()> {
        if self.seen.contains(&key) {
            return None;
        }
        self.seen.push(key);
        let options = &mut self.options;
        match (key, value) {
            ("cancel", None) => self.cancel = Some(0),
            ("cancel", Some(text)) => self.cancel = Some(integer(text)?),
            ("closed", None) => self.closed = true,
            ("counted", None) => self.counted = true,
            ("color_space", Some(text)) => options.color_space = lookup(&COLOR_SPACES, text)?,
            ("fit", Some(text)) => options.fit = Some(integer(text)?),
            ("format", Some(text)) => options.format = lookup(&RASTERS, text)?,
            ("index", Some(text)) => self.index = integer(text)?,
            ("quality", Some(text)) => options.quality = Some(integer(text)?),
            ("read", Some("warnings")) => self.warnings = true,
            ("resolution", Some(text)) => options.resolution = Some(integer(text)?),
            ("saved", None) => {}
            ("usage", Some(text)) => options.usage = lookup(&USAGES, text)?,
            _ => return None,
        }
        Some(())
    }
}

/// What the render of `relative` gives as `args` say, compared with the pixels `expected` names: each one's own
/// token where it is within its tolerance, else its true colour.
///
/// # Errors
///
/// For bad arguments, a bad expected value, an unreadable file or a case failure, or, without rendering, an error before the render or a render that fails otherwise than `CapabilityMissing`; a library error is returned as its code.
pub(crate) fn call(
    operation: &str,
    file: bool,
    relative: &str,
    args: &[&str],
    expected: &str,
) -> Result<String, String> {
    let mut request = Request::default();
    let mut others = Vec::new();
    let saved = args.contains(&"saved");
    let own = if saved { SAVED.as_slice() } else { &KEYS };
    for &arg in args {
        let (key, value) = arg
            .split_once('=')
            .map_or((arg, None), |(name, text)| (name, Some(text)));
        if own.contains(&key) {
            request
                .set(key, value)
                .ok_or_else(|| format!("{operation}: bad argument '{arg}'"))?;
        } else {
            others.push(arg);
        }
    }
    if saved {
        let comparison = Comparison::of(expected)
            .ok_or_else(|| format!("{operation}: bad expected value '{expected}'"))?;
        let case = parse(
            operation,
            &[OPEN.as_slice(), &SAVE, &["set_title"], &EDITS].concat(),
            &others,
        )?;
        let result = source(relative, file)?
            .map_err(Failure::Pdf)
            .and_then(|found| {
                let document = open(&found, &case)?;
                if has(&case, "set_title") {
                    document.set_info_dictionary(&case.info)?;
                }
                turned(&document, &case)?;
                compared(&document, &case, &request, &comparison)
            });
        return match result {
            Ok(value) => Ok(value),
            Err(Failure::Pdf(error)) => Ok(failed(&error, expected)),
            Err(Failure::Case(why)) => Err(format!("{operation}: {why}")),
        };
    }
    let mut takes = [OPEN.as_slice(), &["part"], &SPLIT, &IMPOSED, &EDITS].concat();
    takes.extend(request.warnings.then_some("details"));
    let case = parse(operation, &takes, &others)?;
    combine(operation, "render", &case)?;
    let named = if request.warnings || is_code(expected) {
        Vec::new()
    } else {
        pixels(expected).ok_or_else(|| format!("{operation}: bad expected value '{expected}'"))?
    };
    let made = source(relative, file)?;
    let opened = made
        .and_then(|found| open(&found, &case))
        .map_err(Failure::Pdf)
        .and_then(|document| shown(document, &case, &request));
    let (document, page) = match opened {
        Ok(found) => found,
        Err(Failure::Case(why)) => return Err(format!("{operation}: {why}")),
        // The render never ran: without rendering the case cannot pass.
        Err(Failure::Pdf(error)) if cfg!(feature = "rendering") => {
            return Ok(failed(&error, expected));
        }
        Err(Failure::Pdf(error)) => {
            return Err(format!(
                "{operation}: {} before the render",
                error.code().name()
            ));
        }
    };
    let counted = request.cancel.map(|allowed| After {
        allowed,
        calls: AtomicU64::new(0),
    });
    let rendered = Sink::in_memory(&MemorySinkOptions::default()).and_then(|sink| {
        let stop = counted.as_ref().map(|after| -> &dyn Progress { after });
        page.render(&sink, stop, &request.options)?;
        sink.take_bytes()
    });
    if !cfg!(feature = "rendering") && !request.closed {
        return without_rendering(operation, rendered.err(), expected);
    }
    let bytes = match rendered {
        Ok(bytes) => bytes,
        Err(error) => return Ok(failed(&error, expected)),
    };
    let image = Image::read(&bytes).map_err(|why| format!("{operation}: {why}"))?;
    if image.jpeg != (request.options.format == RasterFormat::Jpeg) {
        return Err(format!("{operation}: the file is of another format"));
    }
    if request.warnings {
        return match warnings("warnings", &case, &document) {
            Ok(found) => Ok(found),
            Err(Failure::Pdf(error)) => Ok(failed(&error, expected)),
            Err(Failure::Case(why)) => Err(format!("{operation}: {why}")),
        };
    }
    let mut parts = vec![format!("{}x{}", image.width, image.height)];
    parts.extend(named.iter().map(|pixel| matched(&image, pixel)));
    Ok(parts.join(" "))
}

/// `document`'s every page rendered as `request` says, before and after a save with `case`'s options, compared as
/// `comparison` says.
///
/// `same` or `same~T`, every channel of every pixel within T (default 0) of the source's; `grey~T`, every pixel grey
/// and within T of the source's rendered grey (ISO 32000-2:2020, 10.4.2.2). Gives its `holds` when it holds, else what
/// differs.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if two saves differ, a render cannot be read, or without rendering one succeeds.
fn compared(
    document: &Document,
    case: &Case,
    request: &Request<'_>,
    comparison: &Comparison<'_>,
) -> Result<String, Failure> {
    let Comparison {
        expected,
        grey,
        holds,
        tolerance,
    } = *comparison;
    if !cfg!(feature = "rendering") {
        if optimize::needs_rendering(&case.save) {
            return optimize::without_rendering(document, &case.save, expected);
        }
        let saved = reopen(twice(document, &case.save, case.cancel, case)?, case)?;
        return match rendered(&saved, &request.options) {
            Err(Failure::Pdf(error)) if error.code() == ErrorCode::CapabilityMissing => {
                Ok(String::from(expected))
            }
            Err(failure) => Err(failure),
            Ok(_) => Err(Failure::Case(String::from("rendered without rendering"))),
        };
    }
    let mut options = request.options.clone();
    options.color_space = if grey {
        ColorSpace::Gray
    } else {
        ColorSpace::Rgb
    };
    let before = rendered(document, &options)?;
    let saved = reopen(twice(document, &case.save, case.cancel, case)?, case)?;
    options.color_space = ColorSpace::Rgb;
    let after = rendered(&saved, &options)?;
    if before.len() != after.len() {
        return Ok(format!("{} pages, not {}", after.len(), before.len()));
    }
    let mut faults = Vec::new();
    for (index, (earlier, later)) in before.iter().zip(&after).enumerate() {
        if (earlier.width, earlier.height) != (later.width, later.height) {
            faults.push(format!(
                "page {index}: {}x{}, not {}x{}",
                later.width, later.height, earlier.width, earlier.height
            ));
            continue;
        }
        let (mut coloured, mut differ, mut most) = (0_u64, 0_u64, 0_u8);
        for row in 0..later.height {
            for column in 0..later.width {
                let (Some(was), Some(now)) = (earlier.pixel(column, row), later.pixel(column, row))
                else {
                    return Err(Failure::Case(String::from("a pixel missing")));
                };
                let first = now.first().copied().unwrap_or(0);
                if grey && now.iter().any(|&channel| channel != first) {
                    coloured = coloured.saturating_add(1);
                    continue;
                }
                let worst = was
                    .iter()
                    .zip(now)
                    .map(|(&old, &new)| old.abs_diff(new))
                    .max()
                    .unwrap_or(0);
                if worst > tolerance {
                    differ = differ.saturating_add(1);
                    most = most.max(worst);
                }
            }
        }
        if coloured > 0 {
            faults.push(format!("page {index}: {coloured} not grey"));
        }
        if differ > 0 {
            faults.push(format!("page {index}: {differ} differ by up to {most}"));
        }
    }
    Ok(if faults.is_empty() {
        String::from(holds)
    } else {
        faults.join("; ")
    })
}

/// Whether `expected` is an error code's name rather than pixels.
pub(crate) fn is_code(expected: &str) -> bool {
    !expected.is_empty() && expected.bytes().all(|byte| byte.is_ascii_alphabetic())
}

/// `pixel`'s token where `image` has its colour, or with `!` another, else the colour it has.
pub(crate) fn matched(image: &Image, pixel: &Expected<'_>) -> String {
    let place = format!("{},{}", pixel.column, pixel.row);
    let Some(found) = image.pixel(pixel.column, pixel.row) else {
        return format!("{place}=none");
    };
    let close = found.len() == pixel.colour.len()
        && found
            .iter()
            .zip(&pixel.colour)
            .all(|(&have, &want)| have.abs_diff(want) <= pixel.tolerance);
    if close == pixel.differs {
        format!("{place}={}", crate::hex(found))
    } else {
        String::from(pixel.token)
    }
}

/// The pixel `token` names: `x,y=colour[~T]`, or `x,y=!colour[~T]` for any colour but that.
fn pixel(token: &str) -> Option<Expected<'_>> {
    let (place, given) = token.split_once('=')?;
    let (differs, value) = given
        .strip_prefix('!')
        .map_or((false, given), |rest| (true, rest));
    let (column, row) = place.split_once(',')?;
    let (digits, tolerance) = match value.split_once('~') {
        Some((digits, allowed)) => (digits, integer(allowed)?),
        None => (value, 0),
    };
    let lowercase = digits
        .bytes()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    if !lowercase || !matches!(digits.len(), 2 | 6) {
        return None;
    }
    Some(Expected {
        colour: crate::unhex(digits)?,
        column: integer(column)?,
        differs,
        row: integer(row)?,
        token,
        tolerance,
    })
}

/// The pixels of `WxH x,y=colour[~T]...`; `None` unless it is of that form with at least one.
pub(crate) fn pixels(expected: &str) -> Option<Vec<Expected<'_>>> {
    let (size, tokens) = expected.split_once(' ')?;
    let (width, height) = size.split_once('x')?;
    let _: (u32, u32) = (integer(width)?, integer(height)?);
    tokens.split(' ').map(pixel).collect()
}

/// The clause and message of each warning `document` holds.
///
/// # Errors
///
/// The failure of the first call that fails.
fn recorded(document: &Document) -> Result<Vec<(String, String)>, Failure> {
    let found = document.warnings()?;
    let mut all = Vec::new();
    while let Some(deviation) = found.next()? {
        all.push((deviation.clause, deviation.message));
    }
    Ok(all)
}

/// Each page of `document` rendered with `options` and read back.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if a render cannot be read.
fn rendered(document: &Document, options: &RenderOptions) -> Result<Vec<Image>, Failure> {
    let mut images = Vec::new();
    for index in 0..document.page_count()? {
        let mut at = PageOptions::default();
        at.index = index;
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        document.page(&at)?.render(&sink, None, options)?;
        images.push(
            Image::read(&sink.take_bytes()?).map_err(|why| Failure::Case(String::from(why)))?,
        );
    }
    Ok(images)
}

/// `document` after `case`'s page edits, or with `part=` that part of it, or with `imposed` its [`sheets`], and its page
/// `index=`, with `counted` after counting its pages; with `closed`, closed after getting the page.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if there is no part `part=` or [`sheets`] fails so.
fn shown(
    document: Document,
    case: &Case,
    request: &Request<'_>,
) -> Result<(Document, Page), Failure> {
    turned(&document, case)?;
    let chosen = match case.part {
        Some(part) => picked(&document, case, part)?,
        None if has(case, "imposed") => sheets(&document, case, None)?,
        None => document,
    };
    if request.counted {
        let _: u32 = chosen.page_count()?;
    }
    let mut options = PageOptions::default();
    options.index = request.index;
    let page = chosen.page(&options)?;
    if request.closed {
        chosen.close(&CloseOptions::default())?;
    }
    Ok((chosen, page))
}

/// Page `index` of `document` rendered, `fit` pixels on its longer side when given, as `WxH` and the pixels `expected`
/// names, each as [`matched`] gives it.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if `expected` names no pixels, the render cannot be read
/// or, without rendering, it is no `CapabilityMissing`.
pub(crate) fn shown_at(
    document: &Document,
    index: u32,
    fit: Option<u32>,
    expected: &str,
) -> Result<String, Failure> {
    let named = pixels(expected)
        .ok_or_else(|| Failure::Case(format!("bad expected value '{expected}'")))?;
    let mut at = PageOptions::default();
    at.index = index;
    let mut options = RenderOptions::default();
    options.fit = fit;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let rendered = document.page(&at)?.render(&sink, None, &options);
    if !cfg!(feature = "rendering") {
        return without_rendering("render", rendered.err(), expected).map_err(Failure::Case);
    }
    rendered?;
    let image = Image::read(&sink.take_bytes()?).map_err(|why| Failure::Case(String::from(why)))?;
    let mut parts = vec![format!("{}x{}", image.width, image.height)];
    parts.extend(named.iter().map(|pixel| matched(&image, pixel)));
    Ok(parts.join(" "))
}

/// `within-render` when each warning a save of `document` with `case`'s options records is one, of its clause and
/// message, that a render of every page of `fresh`, the same file opened again, records.
///
/// Else the clauses of those it does not.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if `expected` is not `within-render` or a render cannot be read.
pub(crate) fn within_render(
    document: &Document,
    fresh: &Document,
    case: &Case,
    expected: &str,
) -> Result<String, Failure> {
    if expected != WITHIN {
        return Err(Failure::Case(format!("bad expected value '{expected}'")));
    }
    digest(
        document,
        &case.save,
        &save_bytes(document, &case.save, case.cancel)?,
    )?;
    let saved = recorded(document)?;
    drop(rendered(fresh, &RenderOptions::default())?);
    let drawn = recorded(fresh)?;
    let missing: Vec<String> = saved
        .into_iter()
        .filter(|found| !drawn.contains(found))
        .map(|found| found.0)
        .collect();
    Ok(if missing.is_empty() {
        String::from(WITHIN)
    } else {
        format!("not in a render: {}", missing.join(";"))
    })
}

/// Without rendering every case must fail with `CapabilityMissing`, before any option is looked at.
///
/// # Errors
///
/// Unless `failed` is `CapabilityMissing`.
pub(crate) fn without_rendering(
    operation: &str,
    failed: Option<PdfError>,
    expected: &str,
) -> Result<String, String> {
    let code = failed.map(|error| error.code());
    if code == Some(ErrorCode::CapabilityMissing) {
        Ok(String::from(expected))
    } else {
        Err(format!(
            "{operation}: {} without rendering, not CapabilityMissing",
            code.map_or("ok", ErrorCode::name)
        ))
    }
}
