//! The annotation cases: annotations added, read and edited (ISO 32000-2:2020, 12.5).

use alloc::sync::Arc;

use starlightpdf::PdfError;
use starlightpdf::annotations::{
    AddAnnotationOptions, Annotation, AnnotationInfo, LineEnding, SetAnnotationInfoOptions,
};
use starlightpdf::document::{Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::page::Page;

use crate::decode::Image;
use crate::redact::{Area, KINDS, joined, listing, places, rendered, same, shown};
use crate::render::{is_code, matched, pixels};
use crate::{
    Case, Failure, OPEN, decimal, failed, integer, lookup, name, open, parse, policy, round,
};
use crate::{save_bytes, source, twice};

/// The keys of an annotation case besides those of open.
const KEYS: [&str; 30] = [
    "add",
    "at",
    "author",
    "color",
    "contents",
    "except",
    "height",
    "icon",
    "index",
    "line_ending",
    "name",
    "opacity",
    "path",
    "popup",
    "quads",
    "read",
    "saved",
    "set_author",
    "set_color",
    "set_contents",
    "set_height",
    "set_opacity",
    "set_target",
    "set_width",
    "set_x",
    "set_y",
    "target",
    "width",
    "x",
    "y",
];

/// Each line ending's name.
const LINE_ENDINGS: [(LineEnding, &str); 3] = [
    (LineEnding::ClosedArrow, "ClosedArrow"),
    (LineEnding::OpenArrow, "OpenArrow"),
    (LineEnding::Plain, "Plain"),
];

/// Each `read=` value.
const READS: [&str; 5] = ["changes", "info", "list", "render", "warnings"];

/// A case's keys beyond those of open.
#[derive(Default)]
struct Request {
    /// `add=` and the options of the annotation to add.
    adding: Option<AddAnnotationOptions>,
    /// `at=`.
    at: Option<usize>,
    /// `except=`.
    except: Vec<Area>,
    /// `index=`.
    index: u32,
    /// `read=`.
    read: String,
    /// The keys given.
    seen: Vec<String>,
    /// The `set_<property>=` keys.
    setting: Option<SetAnnotationInfoOptions>,
}

impl Request {
    /// Fails unless the keys go together.
    ///
    /// # Errors
    ///
    /// When the keys do not go together.
    fn check(&self) -> Result<(), &'static str> {
        let has = |key: &str| self.seen.iter().any(|seen| seen == key);
        let targeted = has("add") || has("at");
        if self.read.is_empty() {
            Err("an annotation case needs read=")
        } else if self.adding.is_some() && !has("add") {
            Err("an annotation property needs add=")
        } else if (self.setting.is_some() || matches!(self.read.as_str(), "changes" | "info"))
            && !targeted
        {
            Err("set_<property>=, read=changes and read=info need add= or at=")
        } else if has("except") && self.read != "changes" {
            Err("except= needs read=changes")
        } else {
            Ok(())
        }
    }

    /// Takes `key` with its `value`; `None` when either is bad.
    fn set(&mut self, key: &str, value: Option<&str>) -> Option<()> {
        if self.seen.iter().any(|seen| seen == key) {
            return None;
        }
        self.seen.push(String::from(key));
        let text = |given: &str| Some(String::from(given));
        match (key, value) {
            ("saved", None) => {}
            ("at", Some(at)) => self.at = Some(integer(at)?),
            ("except", Some(given)) => {
                self.except = given
                    .split(';')
                    .map(|item| places(item).map(|place| Area::of(&place)))
                    .collect::<Option<Vec<Area>>>()?;
            }
            ("index", Some(given)) => self.index = integer(given)?,
            ("read", Some(given)) => {
                READS.contains(&given).then_some(())?;
                given.clone_into(&mut self.read);
            }
            ("set_author", Some(given)) => self.setting().author = text(given),
            ("set_color", Some(given)) => self.setting().color = text(given),
            ("set_contents", Some(given)) => self.setting().contents = text(given),
            ("set_height", Some(given)) => self.setting().height = Some(real(given)?),
            ("set_opacity", Some(given)) => self.setting().opacity = Some(real(given)?),
            ("set_target", Some(given)) => self.setting().target = text(given),
            ("set_width", Some(given)) => self.setting().width = Some(real(given)?),
            ("set_x", Some(given)) => self.setting().x = Some(real(given)?),
            ("set_y", Some(given)) => self.setting().y = Some(real(given)?),
            _ => {
                let options = self
                    .adding
                    .get_or_insert_with(AddAnnotationOptions::default);
                return set_adding(options, key, value);
            }
        }
        Some(())
    }

    /// The options of the properties to set.
    fn setting(&mut self) -> &mut SetAnnotationInfoOptions {
        self.setting
            .get_or_insert_with(SetAnnotationInfoOptions::default)
    }
}

/// The area of the rectangle `info` gives.
const fn area(info: &AnnotationInfo) -> Area {
    Area::of(&[info.x, info.y, info.width, info.height])
}

/// What `operation` on `relative` gives as `args` say.
///
/// # Errors
///
/// For bad arguments, keys that do not go together, a bad expected value, an unreadable file or a case failure; a
/// library error is returned as its code.
pub(crate) fn call(
    operation: &str,
    file: bool,
    relative: &str,
    args: &[&str],
    expected: &str,
) -> Result<String, String> {
    let mut request = Request::default();
    let mut others = Vec::new();
    for &arg in args {
        let (key, value) = arg
            .split_once('=')
            .map_or((arg, None), |(head, tail)| (head, Some(tail)));
        if KEYS.contains(&key) {
            request
                .set(key, value)
                .ok_or_else(|| format!("{operation}: bad argument '{arg}'"))?;
        } else {
            others.push(arg);
        }
    }
    let case = parse(operation, &OPEN, &others)?;
    request
        .check()
        .map_err(|why| format!("{operation}: {why}"))?;
    if request.read == "render" && !is_code(expected) && pixels(expected).is_none() {
        return Err(format!("{operation}: bad expected value '{expected}'"));
    }
    let made = source(relative, file)?;
    let result = made.map_err(Failure::Pdf).and_then(|found| {
        let document = open(&found, &case)?;
        edited(&document, &request, &case, expected)
    });
    match result {
        Ok(value) => Ok(value),
        Err(Failure::Pdf(error)) => Ok(failed(&error, expected)),
        Err(Failure::Case(why)) => Err(format!("{operation}: {why}")),
    }
}

/// `inside=changed` or `inside=unchanged` as the renders `before` and page `index`'s now differ on a pixel touching
/// `areas`, then ` outside=` and what [`same`] gives outside them and `except`; `expected` without rendering.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if there is no render before, or the renders cannot be
/// read or differ in size.
fn changes(
    before: Option<Vec<u8>>,
    document: &Document,
    index: u32,
    (areas, except): (&[Area], &[Area]),
    expected: &str,
) -> Result<String, Failure> {
    let Some(after) = shown(document, index)? else {
        return Ok(String::from(expected));
    };
    let first = before
        .clone()
        .ok_or_else(|| Failure::Case(String::from("no render before")))?;
    let earlier = Image::read(&first).map_err(|why| Failure::Case(String::from(why)))?;
    if (earlier.width, earlier.height, earlier.channels)
        != (after.width, after.height, after.channels)
    {
        return Err(Failure::Case(String::from("the renders differ in size")));
    }
    let mut inside = false;
    for row in 0..after.height {
        for column in 0..after.width {
            let (Ok(across), Ok(down)) = (u32::try_from(column), u32::try_from(row)) else {
                return Err(Failure::Case(String::from("a render too large")));
            };
            let touches = areas
                .iter()
                .any(|place| place.overlaps(f64::from(across), f64::from(down)));
            if touches && earlier.pixel(column, row) != after.pixel(column, row) {
                inside = true;
            }
        }
    }
    let excluded = [areas, except].concat();
    let outside = same(before, document, index, &excluded, expected)?;
    let word = if inside { "changed" } else { "unchanged" };
    Ok(format!("inside={word} outside={outside}"))
}

/// Every property of `info`: `Kind x,y,w,h`, then `|key=value` for each other property in name order.
fn described(info: &AnnotationInfo) -> String {
    format!(
        "{} {}|author={}|color={}|contents={}|icon={}|line_ending={}|modified={}|name={}|opacity={}|path={}|popup={}|quads={}|target={}",
        name(&KINDS, info.kind),
        joined(&[info.x, info.y, info.width, info.height]),
        info.author,
        info.color,
        info.contents,
        info.icon,
        name(&LINE_ENDINGS, info.line_ending),
        info.modified,
        info.name,
        round(info.opacity),
        info.path,
        info.popup,
        joined(&info.quads),
        info.target,
    )
}

/// Adds, picks and sets as `request` says on page `index=`, saving and reopening strictly when `saved`, and reads.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if there is no annotation to pick, two saves differ or
/// the read fails.
fn edited(
    document: &Document,
    request: &Request,
    case: &Case,
    expected: &str,
) -> Result<String, Failure> {
    let index = request.index;
    let page = page_at(document, index)?;
    let before = if request.read == "changes" && cfg!(feature = "rendering") {
        Some(rendered(document, index)?)
    } else {
        None
    };
    let mut target = None;
    if let Some(options) = request.adding.as_ref() {
        match kept(document, || page.add_annotation(None, options))? {
            Ok(added) => target = Some(added),
            Err(shown_code) => return Ok(shown_code),
        }
    }
    if let Some(at) = request.at {
        target = Some(nth(&page, at)?);
    }
    let mut areas = Vec::new();
    if let Some(options) = request.setting.as_ref() {
        let annotation = target
            .as_ref()
            .ok_or_else(|| Failure::Case(String::from("nothing to set")))?;
        areas.push(area(&annotation.info()?));
        if let Err(shown_code) = kept(document, || annotation.set_info(options))? {
            return Ok(shown_code);
        }
    }
    let reopened;
    let (now, picked) = if request.seen.iter().any(|key| key == "saved") {
        let place = target
            .as_ref()
            .map(|annotation| position(&page, &annotation.info()?))
            .transpose()?;
        reopened = strictly(twice(document, &SaveOptions::default(), None, case)?, case)?;
        let again = place
            .map(|at| nth(&page_at(&reopened, index)?, at))
            .transpose()?;
        (&reopened, again)
    } else {
        (document, target)
    };
    let picked_info = picked.as_ref().map(Annotation::info).transpose()?;
    match request.read.as_str() {
        "info" => picked_info
            .as_ref()
            .map(described)
            .ok_or_else(|| Failure::Case(String::from("nothing to read"))),
        "list" => Ok(listing(now, index)?.0),
        "warnings" => warnings(now, index),
        "render" => {
            let Some(image) = shown(now, index)? else {
                return Ok(String::from(expected));
            };
            let named =
                pixels(expected).ok_or_else(|| Failure::Case(String::from("bad pixels")))?;
            let mut parts = vec![format!("{}x{}", image.width, image.height)];
            parts.extend(named.iter().map(|pixel| matched(&image, pixel)));
            Ok(parts.join(" "))
        }
        _ => {
            areas.extend(picked_info.as_ref().map(area));
            changes(before, now, index, (&areas, &request.except), expected)
        }
    }
}

/// Each annotation of page `index` of `document` as [`described`], `;`-separated, or `none`.
///
/// # Errors
///
/// The failure of the first call that fails.
pub(crate) fn infos(document: &Document, index: u32) -> Result<String, PdfError> {
    let all = page_at(document, index)?.annotations()?;
    let mut found = Vec::new();
    while let Some(annotation) = all.next()? {
        found.push(described(&annotation.info()?));
    }
    Ok(if found.is_empty() {
        String::from("none")
    } else {
        found.join(";")
    })
}

/// What `call` gives; when it fails, its failure if a save gives the same bytes after as before, else
/// `Err` of its code and ` changed`.
///
/// # Errors
///
/// The failure of `call` when the document is unchanged, or of a save.
fn kept<T>(
    document: &Document,
    call: impl FnOnce() -> Result<T, PdfError>,
) -> Result<Result<T, String>, Failure> {
    let plain = SaveOptions::default();
    let before = save_bytes(document, &plain, None)?;
    match call() {
        Ok(value) => Ok(Ok(value)),
        Err(error) if save_bytes(document, &plain, None)? == before => Err(Failure::Pdf(error)),
        Err(error) => Ok(Err(format!("{} changed", error.code().name()))),
    }
}

/// The annotation `page` lists `at`.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if it lists none there.
fn nth(page: &Page, at: usize) -> Result<Annotation, Failure> {
    let all = page.annotations()?;
    let mut count = 0_usize;
    while let Some(found) = all.next()? {
        if count == at {
            return Ok(found);
        }
        count = count.saturating_add(1);
    }
    Err(Failure::Case(format!("no annotation {at}")))
}

/// Page `index` of `document`.
///
/// # Errors
///
/// As [`Document::page`].
fn page_at(document: &Document, index: u32) -> Result<Page, PdfError> {
    let mut at = PageOptions::default();
    at.index = index;
    document.page(&at)
}

/// Where `page` first lists an annotation of `info`.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if it lists none.
fn position(page: &Page, info: &AnnotationInfo) -> Result<usize, Failure> {
    let all = page.annotations()?;
    let mut count = 0_usize;
    while let Some(found) = all.next()? {
        if found.info()? == *info {
            return Ok(count);
        }
        count = count.saturating_add(1);
    }
    Err(Failure::Case(String::from(
        "the page lists no such annotation",
    )))
}

/// The finite number `text`.
fn real(text: &str) -> Option<f64> {
    decimal(text).filter(|found| found.is_finite())
}

/// Sets `key`'s `value` in `options`; `None` when either is bad.
pub(crate) fn set_adding(
    options: &mut AddAnnotationOptions,
    key: &str,
    value: Option<&str>,
) -> Option<()> {
    let Some(given) = value else {
        options.popup = key == "popup";
        return options.popup.then_some(());
    };
    match key {
        "add" => options.kind = lookup(&KINDS, given)?,
        "author" => given.clone_into(&mut options.author),
        "color" => given.clone_into(&mut options.color),
        "contents" => given.clone_into(&mut options.contents),
        "height" => options.height = real(given)?,
        "icon" => given.clone_into(&mut options.icon),
        "line_ending" => options.line_ending = lookup(&LINE_ENDINGS, given)?,
        "name" => given.clone_into(&mut options.name),
        "opacity" => options.opacity = Some(real(given)?),
        "path" => given.clone_into(&mut options.path),
        "quads" => options.quads = given.split(',').map(real).collect::<Option<_>>()?,
        "target" => given.clone_into(&mut options.target),
        "width" => options.width = real(given)?,
        "x" => options.x = real(given)?,
        "y" => options.y = real(given)?,
        _ => return None,
    }
    Some(())
}

/// The saved `bytes` opened strictly with `case`'s password.
///
/// # Errors
///
/// As [`Document::open`].
fn strictly(bytes: Vec<u8>, case: &Case) -> Result<Document, PdfError> {
    let mut given = BytesSourceOptions::default();
    given.bytes = Arc::new(bytes);
    let mut options = OpenOptions::default();
    options.strict = true;
    options.password.clone_from(&case.password);
    Document::open(
        &Source::from_bytes(&given)?,
        policy(None)?.as_ref(),
        &options,
    )
}

/// The clauses of `document`'s warnings, `;`-joined, or `none`, after reading every annotation of page `index` and
/// rendering it.
///
/// # Errors
///
/// The failure of the first call that fails.
fn warnings(document: &Document, index: u32) -> Result<String, Failure> {
    let all = page_at(document, index)?.annotations()?;
    while let Some(found) = all.next()? {
        drop(found.info()?);
    }
    drop(shown(document, index)?);
    let found = document.warnings()?;
    let mut clauses = Vec::new();
    while let Some(deviation) = found.next()? {
        clauses.push(deviation.clause);
    }
    Ok(if clauses.is_empty() {
        String::from("none")
    } else {
        clauses.join(";")
    })
}
