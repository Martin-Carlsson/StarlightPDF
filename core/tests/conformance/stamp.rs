//! The `stamp` cases, their keys and how marked content is read.

use std::fs;

use starlightpdf::PdfError;
use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{CreateOptions, Document, OpenOptions, SaveOptions};
use starlightpdf::edit::StampOptions;
use starlightpdf::input::Source;
use starlightpdf::progress::Progress;

use crate::draw::{self, number, unescaped};
use crate::{
    After, Case, Failure, ROOT, content, decimal, failed, fonts, from_bytes, integer, kid, policy,
    render, tokens, twice,
};

/// What a case asks.
#[derive(Default)]
struct Request {
    /// `fit=`.
    fit: Option<u32>,
    /// `index=`: the page read.
    index: Option<u32>,
    /// `page_width=` and `page_height=`.
    page: InsertBlankPageOptions,
    /// `read=`; empty: `ok`.
    read: String,
    /// The stamps, in order.
    stamps: Vec<Stamp>,
}

impl Request {
    /// The request of `args`; `None` when an argument is bad.
    fn of(args: &[&str]) -> Option<Self> {
        let mut request = Self::default();
        let mut whole = Vec::new();
        for given in args.split(|&arg| arg == "then") {
            let mut stamp = Stamp::default();
            let mut own = Vec::new();
            for arg in given {
                let (key, value) = arg
                    .split_once('=')
                    .map_or((*arg, None), |(name, text)| (name, Some(text)));
                let keys = if request.set(key, value)? {
                    &mut whole
                } else {
                    stamp.set(key, value)?;
                    &mut own
                };
                if keys.contains(&key) {
                    return None;
                }
                keys.push(key);
            }
            request.stamps.push(stamp);
        }
        Some(request)
    }

    /// Whether `key` is one of the case rather than of a stamp, then taken with its `value`; `None` when that is bad.
    fn set(&mut self, key: &str, value: Option<&str>) -> Option<bool> {
        match (key, value) {
            ("fit", Some(text)) => self.fit = Some(integer(text)?),
            ("index", Some(text)) => self.index = Some(integer(text)?),
            ("page_height", Some(text)) => self.page.height = Some(decimal(text)?),
            ("page_width", Some(text)) => self.page.width = Some(decimal(text)?),
            ("read", Some(text)) => {
                matches!(text, "artifact" | "blocks" | "copies" | "matrix" | "render")
                    .then_some(())?;
                self.read = String::from(text);
            }
            _ => return Some(false),
        }
        Some(true)
    }
}

/// One stamp of a case.
#[derive(Default)]
struct Stamp {
    /// `add=`: the paths of the fonts to add first.
    add: Vec<String>,
    /// `cancel` (0) or `cancel=N`: the progress calls let through.
    cancel: Option<u64>,
    /// `image=`: its path from the repository root.
    image: Option<String>,
    /// The options.
    options: StampOptions,
}

impl Stamp {
    /// Stamps `document`, once its fonts are added.
    ///
    /// # Errors
    ///
    /// As [`draw::attempt`], or a case failure if the image or a font file cannot be read.
    fn on(&self, document: &Document, expected: &str) -> Result<(), Failure> {
        let image = self.image.as_deref().map(from_bytes).transpose()?;
        let added: Vec<Source> = self
            .add
            .iter()
            .map(|path| from_bytes(path))
            .collect::<Result<_, Failure>>()?;
        let counted = self.cancel.map(After::new);
        let stop = counted.as_ref().map(|after| -> &dyn Progress { after });
        draw::attempt(document, expected, || {
            fonts::add(document, &added, false)?;
            document.stamp(image.as_ref(), stop, &self.options)
        })
    }

    /// Takes the option `key` with its `value`; `None` when either is bad.
    fn set(&mut self, key: &str, value: Option<&str>) -> Option<()> {
        let options = &mut self.options;
        match (key, value) {
            ("add", Some(text)) => self.add = text.split(',').map(String::from).collect(),
            ("anchor", Some(text)) => options.anchor = text.parse().ok()?,
            ("bates_start", Some(text)) => options.bates_start = Some(integer(text)?),
            ("cancel", None) => self.cancel = Some(0),
            ("cancel", Some(text)) => self.cancel = Some(integer(text)?),
            ("color", Some(text)) => options.color = String::from(text),
            ("degrees", Some(text)) => options.degrees = number(text)?,
            ("font", Some(text)) => options.font = String::from(text),
            ("font_size", Some(text)) => options.font_size = Some(number(text)?),
            ("height", Some(text)) => options.height = Some(number(text)?),
            ("image", Some(text)) => self.image = Some(String::from(text)),
            ("margin", Some(text)) => options.margin = number(text)?,
            ("opacity", Some(text)) => options.opacity = Some(number(text)?),
            ("pages", Some("")) => options.pages = Some(Vec::new()),
            ("pages", Some(text)) => {
                options.pages = Some(text.split(',').map(integer).collect::<Option<_>>()?);
            }
            ("text", Some(text)) => options.text = unescaped(text)?,
            ("under", None) => options.under = true,
            ("width", Some(text)) => options.width = Some(number(text)?),
            _ => return None,
        }
        Some(())
    }

    /// Whether it stamps text, which needs rendering.
    const fn writes(&self) -> bool {
        self.image.is_none() && !self.options.text.is_empty()
    }
}

/// Whether what kid `index` of `document`'s root page tree node paints is an artifact (ISO 32000-2:2020, 14.8.2.2.2).
///
/// `artifact` when every operator showing text or painting an `XObject` is in an `Artifact` marked-content sequence
/// (14.6), `content` when one is not, `none` without one.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if there is no such kid or its marked-content sequences
/// do not balance.
pub(crate) fn artifact(document: &Document, index: u32) -> Result<String, Failure> {
    let unbalanced = || Failure::Case(String::from("marked content does not balance"));
    let page = content(document, kid(document, index)?)?;
    let mut open = Vec::new();
    let mut operands: Vec<String> = Vec::new();
    let mut found = "none";
    for token in tokens(&page) {
        match token.as_str() {
            "BMC" | "BDC" => {
                open.push(operands.first().is_some_and(|tag| tag == "/Artifact"));
            }
            "EMC" => {
                let _: bool = open.pop().ok_or_else(unbalanced)?;
            }
            "Tj" | "TJ" | "'" | "\"" | "Do" => {
                found = if open.contains(&true) && found != "content" {
                    "artifact"
                } else {
                    "content"
                };
            }
            _ => {
                if !token.starts_with(|first: char| first.is_ascii_alphabetic()) {
                    operands.push(token);
                    continue;
                }
            }
        }
        operands.clear();
    }
    if open.is_empty() {
        Ok(String::from(found))
    } else {
        Err(unbalanced())
    }
}

/// Stamps as `args` say on the PDF at `relative`, or `-` for a new document of one page, saves, reopens strict and reads.
///
/// Without rendering every case passes when its first stamp of text fails `CapabilityMissing`.
///
/// # Errors
///
/// For a bad argument or expected value, an unreadable file or a case failure, or, without rendering, text stamped or
/// failing otherwise; a library error is returned as its code.
pub(crate) fn call(relative: &str, args: &[&str], expected: &str) -> Result<String, String> {
    let request = Request::of(args)
        .filter(|request| {
            let sized = request.page.width.is_some() || request.page.height.is_some();
            (request.fit.is_none() || request.read == "render")
                && !(if relative == "-" {
                    request.index.is_some()
                } else {
                    sized
                })
        })
        .ok_or("stamp: bad arguments")?;
    match stamped(relative, &request, expected) {
        Ok(value) => Ok(value),
        Err(Failure::Pdf(error)) => Ok(failed(&error, expected)),
        Err(Failure::Case(why)) => Err(format!("stamp: {why}")),
    }
}

/// How often the last stamp's image file is, byte for byte, in `document` saved: a JPEG's data stays as it is (ISO
/// 32000-2:2020, 7.4.8).
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if two saves differ or the last stamp has no image.
fn copies(document: &Document, request: &Request) -> Result<String, Failure> {
    let path = request
        .stamps
        .last()
        .and_then(|stamp| stamp.image.as_deref())
        .ok_or_else(|| Failure::Case(String::from("read=copies needs image=")))?;
    let file = format!("{ROOT}/{path}");
    let image = fs::read(&file).map_err(|err| Failure::Case(format!("{file}: {err}")))?;
    let saved = twice(document, &SaveOptions::default(), None, &Case::default())?;
    let found = saved
        .windows(image.len().max(1))
        .filter(|window| *window == image.as_slice())
        .count();
    Ok(found.to_string())
}

/// Stamps `request`'s stamps in order on the PDF at `relative`, or `-`, and reads as [`draw::read`] or [`copies`].
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure as [`draw::attempt`], [`draw::read`] and [`copies`]
/// give or, without rendering, for text stamped or failing otherwise than `CapabilityMissing`.
fn stamped(relative: &str, request: &Request, expected: &str) -> Result<String, Failure> {
    let document = if relative == "-" {
        let document = Document::create(policy(None)?.as_ref(), &CreateOptions::default())?;
        drop(document.insert_blank_page(&request.page)?);
        document
    } else {
        Document::open(
            &from_bytes(relative)?,
            policy(None)?.as_ref(),
            &OpenOptions::default(),
        )?
    };
    for stamp in &request.stamps {
        let outcome = stamp.on(&document, expected);
        if !cfg!(feature = "rendering") && stamp.writes() {
            let error: Option<PdfError> = match outcome {
                Ok(()) => None,
                Err(Failure::Pdf(error)) => Some(error),
                Err(failure @ Failure::Case(_)) => return Err(failure),
            };
            return render::without_rendering("the stamp", error, expected).map_err(Failure::Case);
        }
        outcome?;
    }
    if request.read == "copies" {
        return copies(&document, request);
    }
    let index = request.index.unwrap_or(0);
    draw::read(&document, index, &request.read, request.fit, expected)
}
