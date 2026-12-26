//! The `add_font` cases, and how the fonts of a saved file are read.

use alloc::collections::BTreeSet;

use starlightpdf::document::{CreateOptions, Document};
use starlightpdf::fonts::{AddFontOptions, Font};
use starlightpdf::input::Source;
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::objects::ObjectId;
use starlightpdf::{ErrorCode, PdfError};

use crate::{
    Failure, Object, entry, failed, from_bytes, integer, kid, object_at, render, resolve,
    set_limit, stream_bytes, text, unhex,
};

/// What a case asks.
#[derive(Default)]
struct Request<'args> {
    /// Each font's path, and whether `whole` follows it.
    fonts: Vec<(&'args str, bool)>,
    /// `decoded_limit=` and `memory_budget=`.
    policy: ResourcePolicyOptions,
}

impl<'args> Request<'args> {
    /// The request of `args` after the path `first`; `None` when an argument is bad.
    fn of(first: &'args str, args: &[&'args str]) -> Option<Self> {
        let mut request = Self {
            fonts: vec![(first, false)],
            ..Self::default()
        };
        let mut limits = Vec::new();
        let mut rest = args.iter();
        while let Some(&arg) = rest.next() {
            match arg.split_once('=') {
                None if arg == "then" => request.fonts.push((*rest.next()?, false)),
                None if arg == "whole" => {
                    let last = request.fonts.last_mut().filter(|font| !font.1)?;
                    last.1 = true;
                }
                Some((key @ ("decoded_limit" | "memory_budget"), value))
                    if !limits.contains(&key) =>
                {
                    limits.push(key);
                    set_limit(&mut request.policy, key, value)?;
                }
                _ => return None,
            }
        }
        Some(request)
    }
}

/// Adds the fonts `sources` to `document`, each `whole` or not.
///
/// # Errors
///
/// As [`Document::add_font`].
pub(crate) fn add(document: &Document, sources: &[Source], whole: bool) -> Result<(), PdfError> {
    let mut options = AddFontOptions::default();
    options.whole = whole;
    for source in sources {
        drop(document.add_font(source, &options)?);
    }
    Ok(())
}

/// Adds `request`'s fonts to `document`, then gives each one's info, `;`-separated.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if a file cannot be read.
fn added(document: &Document, request: &Request<'_>) -> Result<String, Failure> {
    let mut fonts = Vec::new();
    for &(path, whole) in &request.fonts {
        let mut options = AddFontOptions::default();
        options.whole = whole;
        fonts.push(document.add_font(&from_bytes(path)?, &options)?);
    }
    let infos: Vec<String> = fonts.iter().map(info).collect::<Result<_, PdfError>>()?;
    Ok(infos.join(";"))
}

/// Adds the font files at `relative` and after each `then` of `args` to a new document, and gives each font's [`info`]
/// once all are added.
///
/// Without rendering every case passes on `CapabilityMissing`.
///
/// # Errors
///
/// For a bad argument, an unreadable file, no document under the limits given or, without rendering, a font added or
/// failing otherwise; a library error is returned as its code.
pub(crate) fn call(relative: &str, args: &[&str], expected: &str) -> Result<String, String> {
    let request = Request::of(relative, args).ok_or("add_font: bad arguments")?;
    let document = ResourcePolicy::new(&request.policy)
        .and_then(|policy| Document::create(Some(&policy), &CreateOptions::default()))
        .map_err(|error| format!("add_font: {} before the font", error.code().name()))?;
    let error = match added(&document, &request) {
        Err(Failure::Case(why)) => return Err(format!("add_font: {why}")),
        Ok(value) if cfg!(feature = "rendering") => return Ok(value),
        Ok(_value) => None,
        Err(Failure::Pdf(error)) => Some(error),
    };
    match error {
        Some(failure) if cfg!(feature = "rendering") => Ok(failed(&failure, expected)),
        other => render::without_rendering("add_font", other, expected),
    }
}

/// The [`values`] at `paths` of the one font page `index` of `document` names.
///
/// # Errors
///
/// As [`values`], or a case failure if the page names no font or several.
pub(crate) fn entries(document: &Document, index: u32, paths: &str) -> Result<String, Failure> {
    values(document, &named(document, index)?, paths)
}

/// Each of the hexadecimal byte strings of `value`, `,`-separated; `None` for another or an empty one.
pub(crate) fn finds(value: &str) -> Option<Vec<Vec<u8>>> {
    value
        .split(',')
        .map(|part| unhex(part).filter(|bytes| !bytes.is_empty()))
        .collect()
}

/// The `Type0` and other fonts but `CIDFont`s, which may be direct, the `FontDescriptor`s and the `sfnt` programs that
/// objects 1 to 255 of `document` are, sorted, or `none`.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if an object cannot be parsed.
pub(crate) fn held(document: &Document) -> Result<String, Failure> {
    let mut found = Vec::new();
    for number in 1..=255 {
        let mut id = ObjectId::default();
        id.number = number;
        let object = object_at(document, id)?;
        let kind = entry(object.clone(), "Type").map(|value| text(Some(value)));
        match kind.transpose()?.as_deref() {
            Some("Font") => {
                let subtype = text(entry(object, "Subtype"))?;
                if !subtype.starts_with("CIDFont") {
                    found.push(subtype);
                }
            }
            Some("FontDescriptor") => found.push(String::from("FontDescriptor")),
            _ => match stream_bytes(document, id, true) {
                Err(error) if error.code() == ErrorCode::InvalidArgument => {}
                data => {
                    let bytes = data?;
                    if bytes.starts_with(b"\0\x01\0\0") || bytes.starts_with(b"OTTO") {
                        found.push(String::from("sfnt"));
                    }
                }
            },
        }
    }
    found.sort_unstable();
    Ok(if found.is_empty() {
        String::from("none")
    } else {
        found.join(" ")
    })
}

/// `font`'s info as `BASE_FONT KIND embedded|external subset|whole`.
///
/// # Errors
///
/// As [`Font::info`].
fn info(font: &Font) -> Result<String, PdfError> {
    let found = font.info()?;
    Ok(format!(
        "{} {} {} {}",
        found.base_font,
        found.kind.name(),
        if found.embedded {
            "embedded"
        } else {
            "external"
        },
        if found.subset { "subset" } else { "whole" }
    ))
}

/// The one font the resources of page `index` of `document` name.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if they name none or several.
fn named(document: &Document, index: u32) -> Result<Object, Failure> {
    let resources = resolve(document, entry(kid(document, index)?, "Resources"))?;
    match resolve(document, entry(resources, "Font"))? {
        Object::Dictionary(mut fonts) if fonts.len() == 1 => {
            resolve(document, fonts.pop().map(|pair| pair.1))
        }
        other @ (Object::Array(_)
        | Object::Dictionary(_)
        | Object::Name(_)
        | Object::Other(_)
        | Object::Reference(_)) => Err(Failure::Case(format!("not one font: {other:?}"))),
    }
}

/// Whether the program of the one font page `index` of `document` names, a Type 0 font, holds each of `finds`: `present`
/// or `absent`, space-separated.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if the page names no font or several, or that one has no
/// program.
pub(crate) fn program(
    document: &Document,
    index: u32,
    finds: &[Vec<u8>],
) -> Result<String, Failure> {
    let path = "DescendantFonts/0/FontDescriptor";
    let descriptor = resolve(document, walked(document, named(document, index)?, path)?)?;
    let file = entry(descriptor.clone(), "FontFile2").or_else(|| entry(descriptor, "FontFile3"));
    let Some(Object::Reference(id)) = file else {
        return Err(Failure::Case(String::from("the font has no program")));
    };
    let bytes = stream_bytes(document, id, true)?;
    let shown: Vec<&str> = finds
        .iter()
        .map(|find| {
            if bytes.windows(find.len()).any(|window| window == find) {
                "present"
            } else {
                "absent"
            }
        })
        .collect();
    Ok(shown.join(" "))
}

/// `token` with a subset tag, six capitals and a plus sign (ISO 32000-2:2020, 9.9.2), as `TAG+`, put in `tags`.
fn untagged(token: String, tags: &mut BTreeSet<String>) -> String {
    if let Some((tag, name)) = token.split_once('+')
        && tag.len() == 6
        && tag.bytes().all(|byte| byte.is_ascii_uppercase())
    {
        let shown = format!("TAG+{name}");
        let _new: bool = tags.insert(String::from(tag));
        return shown;
    }
    token
}

/// The values at `paths`, `,`-separated, from `start`, space-separated.
///
/// Each is `none` where nothing is, `dictionary` for one or a stream, or its syntax, with a subset tag (ISO
/// 32000-2:2020, 9.9.2) as `TAG+`.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if two subset tags differ.
pub(crate) fn values(document: &Document, start: &Object, paths: &str) -> Result<String, Failure> {
    let mut tags = BTreeSet::new();
    let mut found = Vec::new();
    for path in paths.split(',') {
        found.push(match walked(document, start.clone(), path)? {
            None => String::from("none"),
            Some(Object::Dictionary(_)) => String::from("dictionary"),
            Some(Object::Array(items)) => {
                let shown: Vec<String> = items
                    .into_iter()
                    .map(|item| text(Some(item)))
                    .collect::<Result<_, Failure>>()?;
                format!("[{}]", shown.join(" "))
            }
            Some(value @ (Object::Name(_) | Object::Other(_) | Object::Reference(_))) => {
                untagged(text(Some(value))?, &mut tags)
            }
        });
    }
    if tags.len() > 1 {
        return Err(Failure::Case(format!("subset tags differ: {tags:?}")));
    }
    Ok(found.join(" "))
}

/// What `path`, `/`-separated keys and array indices, reaches from `start` through references; `None` where nothing is.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if an object cannot be parsed.
fn walked(document: &Document, start: Object, path: &str) -> Result<Option<Object>, Failure> {
    let mut value = start;
    for step in path.split('/') {
        let next = match value {
            Object::Array(items) => integer::<usize>(step).and_then(|at| items.into_iter().nth(at)),
            dictionary @ Object::Dictionary(_) => entry(dictionary, step),
            Object::Name(_) | Object::Other(_) | Object::Reference(_) => None,
        };
        if next.is_none() {
            return Ok(None);
        }
        value = resolve(document, next)?;
    }
    Ok(Some(value))
}
