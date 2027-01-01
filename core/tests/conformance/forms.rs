//! The `fields` cases: form fields listed, read, filled, deleted, inserted, split, saved and read back
//! (ISO 32000-2:2020, 12.7).

use starlightpdf::document::{Document, PageOptions, SaveOptions};
use starlightpdf::forms::{DeleteFieldOptions, Field, FieldInfo, FieldKind, SetValueOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;
use starlightpdf::{ErrorCode, PdfError};

use crate::decode::Image;
use crate::insert;
use crate::redact::{annotations, found, joined};
use crate::render::{is_code, matched, pixels};
use crate::{
    Case, Failure, Object, entry, failed, integer, number, open, parse, picked, reopen, resolve,
    source, string_bytes, twice,
};

/// What follows a `from=`, up to its `=`.
const INSERTING: [&str; 3] = ["allow_loss", "index=", "pages="];

/// Most fields a case lists: past them the library missed a cycle.
const MOST: usize = 10_000;

/// Deepest chain of references an object read follows.
const NESTING: u8 = 8;

/// Each `show=` property.
const PROPERTIES: [&str; 11] = [
    "kind",
    "value",
    "choices",
    "read_only",
    "required",
    "tooltip",
    "calculation_script",
    "format_script",
    "validation_script",
    "page",
    "rect",
];

/// What follows a `by=`, up to its `=`.
const SPLITTING: [&str; 4] = ["allow_loss", "count=", "part=", "starts="];

/// What a fields case reads after its steps.
#[derive(Default)]
enum Read {
    /// `annotations=<index>`: page `index`'s annotations, as an annotate case gives them.
    Annotations(u32),
    /// `count`: how many fields `fields` lists.
    Count,
    /// `holds=<text>`: whether a save holds the text.
    Holds(String),
    /// Each field's name.
    #[default]
    Names,
    /// `object=<path>`: what the path reaches from the catalog.
    Object(String),
    /// `render=<index>`: page `index` rendered, as pixels.
    Render(u32),
    /// `show=<property>,…`: each field's name and those properties.
    Show(Vec<&'static str>),
    /// `warnings=from`: the clauses of the warnings of the last `from=`.
    Sourced,
    /// `warnings`: the clauses of the document's warnings after reading each field's info.
    Warnings,
}

/// What a fields case asks.
#[derive(Default)]
struct Request {
    /// `strict` and `depth_limit=`.
    case: Case,
    /// The read, last.
    read: Read,
    /// The steps, in order.
    steps: Vec<Step>,
}

/// A step of a fields case.
enum Step {
    /// `delete=<name>`.
    Delete(String),
    /// `from=` and what follows it.
    Insert(Box<insert::Request>),
    /// `by=` and what follows it: the document becomes that part.
    Part(Box<Case>, u32),
    /// `saved`.
    Saved,
    /// `set=<name>=<value>`.
    Set(String, String),
    /// `stale=delete`, else `stale=info`: the call on the field the last `delete=` deleted.
    Stale(bool),
}

/// Runs the steps `args` give on the file at `relative` and reads what they say.
///
/// A library error is its code, followed by ` changed` when a failed `set=` changed `has_changes` or the field's info.
///
/// # Errors
///
/// For a bad argument, an unreadable file or a case failure.
pub(crate) fn call(
    operation: &str,
    file: bool,
    relative: &str,
    args: &[&str],
    expected: &str,
) -> Result<String, String> {
    let request = parsed(args).ok_or_else(|| format!("{operation}: bad arguments"))?;
    match performed(file, relative, &request, expected) {
        Ok(value) => Ok(value),
        Err(Failure::Pdf(error)) => Ok(failed(&error, expected)),
        Err(Failure::Case(why)) => Err(format!("{operation}: {why}")),
    }
}

/// `bytes` as a text string: UTF-16BE or UTF-8 after its byte order mark, else `PDFDocEncoding` (ISO 32000-2:2020,
/// 7.9.2.2), as far as it matches ISO Latin-1.
///
/// # Errors
///
/// A case failure for bytes that do not decode, or a `PDFDocEncoding` byte outside that part.
fn decoded(bytes: &[u8]) -> Result<String, Failure> {
    let bad = || Failure::Case(format!("cannot decode the text string {bytes:?}"));
    if let Some(wide) = bytes.strip_prefix(b"\xFE\xFF") {
        let (units, rest) = wide.as_chunks::<2>();
        if !rest.is_empty() {
            return Err(bad());
        }
        return char::decode_utf16(
            units
                .iter()
                .map(|&[high, low]| (u16::from(high) << 8_u8) | u16::from(low)),
        )
        .collect::<Result<String, _>>()
        .map_err(|_err| bad());
    }
    if let Some(narrow) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        return String::from_utf8(narrow.to_vec()).map_err(|_err| bad());
    }
    bytes
        .iter()
        .map(|&byte| {
            matches!(byte, b'\t' | b'\n' | b'\r' | 0x20..=0x7E | 0xA1..=0xAC | 0xAE..=0xFF)
                .then(|| char::from(byte))
        })
        .collect::<Option<String>>()
        .ok_or_else(bad)
}

/// What `value` is, as an `object=` read shows it.
///
/// `null`, a boolean, a number's shortest decimal, `/Name`, a string `(text)` as [`decoded`] and [`escaped`], an array
/// `[item …]`, a dictionary `<<T>>` with its `T`'s text if any; a reference as what it refers to.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure for references nested past [`NESTING`] or a string that
/// cannot be decoded.
fn displayed(document: &Document, value: Object, depth: u8) -> Result<String, Failure> {
    if depth > NESTING {
        return Err(Failure::Case(String::from("objects nest too deep")));
    }
    let deeper = depth.saturating_add(1);
    Ok(match value {
        reference @ Object::Reference(_) => {
            displayed(document, resolve(document, Some(reference))?, deeper)?
        }
        Object::Array(items) => {
            let mut shown = Vec::new();
            for item in items {
                shown.push(displayed(document, item, deeper)?);
            }
            format!("[{}]", shown.join(" "))
        }
        dictionary @ Object::Dictionary(_) => {
            let title = match entry(dictionary, "T") {
                Some(found) => text(document, found)?,
                None => String::new(),
            };
            format!("<<{title}>>")
        }
        Object::Name(name) => format!("/{name}"),
        Object::Other(token) if token.starts_with(['(', '<']) => {
            format!("({})", escaped(&decoded(&string_bytes(&token)?)?))
        }
        Object::Other(token) if token.parse::<f64>().is_ok() => number(Some(Object::Other(token)))?,
        Object::Other(token) => token,
    })
}

/// `text` with each backslash doubled and each line feed as `\n`.
fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\n', "\\n")
}

/// The field of `document` named `name`, the first `fields` lists.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if none is.
fn find(document: &Document, name: &str) -> Result<Field, Failure> {
    let fields = document.fields()?;
    for _ in 0..MOST {
        let Some(field) = fields.next()? else {
            break;
        };
        if field.info()?.name == name {
            return Ok(field);
        }
    }
    Err(Failure::Case(format!("no field {name}")))
}

/// `first` and the arguments of `rest` after it that are of `keys`, taken from `rest`.
fn grouped<'args>(first: &'args str, rest: &mut &[&'args str], keys: &[&str]) -> Vec<&'args str> {
    let mut group = vec![first];
    while let Some((&arg, after)) = rest.split_first() {
        let taken = keys.iter().any(|key| {
            if key.ends_with('=') {
                arg.starts_with(key)
            } else {
                arg == *key
            }
        });
        if !taken {
            break;
        }
        group.push(arg);
        *rest = after;
    }
    group
}

/// Each field of `document` as `name`, its count or its warnings; [`MOST`] fields at most.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure past [`MOST`] fields.
fn listed(document: &Document, read: &Read) -> Result<String, Failure> {
    let fields = document.fields()?;
    let mut lines = Vec::new();
    let mut count = 0_usize;
    while let Some(field) = fields.next()? {
        count = count.saturating_add(1);
        if count > MOST {
            return Err(Failure::Case(format!("more than {MOST} fields")));
        }
        match *read {
            Read::Names => lines.push(field.info()?.name),
            Read::Show(ref shown) => lines.push(properties(&field.info()?, shown)),
            Read::Warnings => drop(field.info()?),
            Read::Annotations(_)
            | Read::Count
            | Read::Holds(_)
            | Read::Object(_)
            | Read::Render(_)
            | Read::Sourced => {}
        }
    }
    if matches!(*read, Read::Count) {
        return Ok(count.to_string());
    }
    if matches!(*read, Read::Warnings) {
        return warned(document);
    }
    Ok(if lines.is_empty() {
        String::from("-")
    } else {
        lines.join(" | ")
    })
}

/// What `path`, `/`-separated keys and indices, reaches from the catalog of `document`, as [`displayed`]; `null` past
/// a missing last key (ISO 32000-2:2020, 7.3.9).
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if a key before the last is missing.
pub(crate) fn object(document: &Document, path: &str) -> Result<String, Failure> {
    walk(document, path)?.map_or_else(
        || Ok(String::from("null")),
        |value| displayed(document, value, 0),
    )
}

/// The request `args` give; `None` for a bad one.
fn parsed(args: &[&str]) -> Option<Request> {
    let mut request = Request::default();
    let mut read = false;
    let mut rest = args;
    while let Some((&arg, after)) = rest.split_first() {
        rest = after;
        if read {
            return None;
        }
        let (key, value) = arg
            .split_once('=')
            .map_or((arg, None), |(head, tail)| (head, Some(tail)));
        match (key, value) {
            ("strict", None) if !request.case.strict => request.case.strict = true,
            ("depth_limit", Some(limit)) => {
                request.case.policy.get_or_insert_default().depth_limit = Some(integer(limit)?);
            }
            ("set", Some(pair)) => {
                let (name, given) = pair.split_once('=')?;
                request
                    .steps
                    .push(Step::Set(String::from(name), unescaped(given)?));
            }
            ("delete", Some(name)) => request.steps.push(Step::Delete(String::from(name))),
            ("stale", Some(call @ ("info" | "delete"))) => {
                request.steps.push(Step::Stale(call == "delete"));
            }
            ("saved", None) => request.steps.push(Step::Saved),
            ("from", Some(_)) => {
                let inserting = insert::parsed(&grouped(arg, &mut rest, &INSERTING))?;
                request.steps.push(Step::Insert(Box::new(inserting)));
            }
            ("by", Some(_)) => {
                let keys = ["allow_loss", "by", "count", "part", "starts"];
                let case = parse("fields", &keys, &grouped(arg, &mut rest, &SPLITTING)).ok()?;
                let index = case.part?;
                request.steps.push(Step::Part(Box::new(case), index));
            }
            ("count", None) => {
                request.read = Read::Count;
                read = true;
            }
            ("warnings", None) => {
                request.read = Read::Warnings;
                read = true;
            }
            ("warnings", Some("from")) => {
                request.read = Read::Sourced;
                read = true;
            }
            ("holds", Some(text)) if !text.is_empty() => {
                request.read = Read::Holds(String::from(text));
                read = true;
            }
            ("show", Some(list)) => {
                let shown = list
                    .split(',')
                    .map(|name| PROPERTIES.iter().copied().find(|&known| known == name))
                    .collect::<Option<Vec<&'static str>>>()?;
                request.read = Read::Show(shown);
                read = true;
            }
            ("object", Some(path)) if !path.is_empty() => {
                request.read = Read::Object(String::from(path));
                read = true;
            }
            ("annotations", Some(index)) => {
                request.read = Read::Annotations(integer(index)?);
                read = true;
            }
            ("render", Some(index)) => {
                request.read = Read::Render(integer(index)?);
                read = true;
            }
            _ => return None,
        }
    }
    Some(request)
}

/// Opens the file at `relative`, runs `request`'s steps and gives its read.
///
/// Without rendering, a `set=` on a text, dropdown or list field must fail `CapabilityMissing`, and then gives
/// `expected`; so does a `render=`.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if a file cannot be read, a field is missing, two
/// saves differ, or without rendering a call that needs it does not fail `CapabilityMissing`.
fn performed(
    file: bool,
    relative: &str,
    request: &Request,
    expected: &str,
) -> Result<String, Failure> {
    let mut document = open(
        &source(relative, file).map_err(Failure::Case)??,
        &request.case,
    )?;
    let mut deleted: Option<Field> = None;
    let mut inserted: Option<Document> = None;
    for step in &request.steps {
        match *step {
            Step::Set(ref name, ref value) => {
                let field = find(&document, name)?;
                let before = field.info()?;
                let changed = document.has_changes()?;
                let mut options = SetValueOptions::default();
                value.clone_into(&mut options.value);
                let result = field.set_value(&options);
                let drawn = matches!(
                    before.kind,
                    FieldKind::Text | FieldKind::Dropdown | FieldKind::List
                );
                if drawn && !cfg!(feature = "rendering") {
                    return without_rendering("set_value", result.err(), expected);
                }
                if let Err(error) = result {
                    if document.has_changes()? != changed || field.info()? != before {
                        return Ok(format!("{} changed", error.code().name()));
                    }
                    return Err(Failure::Pdf(error));
                }
            }
            Step::Delete(ref name) => {
                let field = find(&document, name)?;
                field.delete(&DeleteFieldOptions::default())?;
                deleted = Some(field);
            }
            Step::Stale(delete) => {
                let field = deleted
                    .as_ref()
                    .ok_or_else(|| Failure::Case(String::from("stale= before any delete=")))?;
                if delete {
                    field.delete(&DeleteFieldOptions::default())?;
                } else {
                    drop(field.info()?);
                }
            }
            Step::Insert(ref inserting) => {
                inserted = inserting.insert(&document, file, &request.case)?;
            }
            Step::Part(ref case, index) => document = picked(&document, case, index)?,
            Step::Saved => {
                document = reopen(
                    twice(&document, &SaveOptions::default(), None, &request.case)?,
                    &request.case,
                )?;
            }
        }
    }
    match request.read {
        Read::Annotations(index) => annotations(&document, index),
        Read::Holds(ref text) => found(
            &twice(&document, &SaveOptions::default(), None, &request.case)?,
            text.as_bytes(),
        ),
        Read::Object(ref path) => object(&document, path),
        Read::Render(index) => rendered(&document, index, expected),
        Read::Sourced => warned(inserted.as_ref().ok_or_else(|| {
            Failure::Case(String::from("warnings=from without a from= but itself"))
        })?),
        Read::Count | Read::Names | Read::Show(_) | Read::Warnings => {
            listed(&document, &request.read)
        }
    }
}

/// `info`'s name, then ` <property>=<value>` for each of `shown`.
///
/// A kind's name, text as [`escaped`], choices as such `;`-joined, `true` or `false`, a page index from 0 or `-`, and a
/// rectangle `x,y,width,height` in page coordinates, each rounded to 4 fraction digits.
fn properties(info: &FieldInfo, shown: &[&str]) -> String {
    let mut line = info.name.clone();
    for &property in shown {
        let value = match property {
            "kind" => String::from(info.kind.name()),
            "value" => escaped(&info.value),
            "choices" => info
                .choices
                .iter()
                .map(|choice| escaped(choice))
                .collect::<Vec<String>>()
                .join(";"),
            "read_only" => info.read_only.to_string(),
            "required" => info.required.to_string(),
            "tooltip" => escaped(&info.tooltip),
            "calculation_script" => escaped(&info.calculation_script),
            "format_script" => escaped(&info.format_script),
            "validation_script" => escaped(&info.validation_script),
            "page" => info
                .page
                .map_or_else(|| String::from("-"), |page| page.to_string()),
            _ => joined(&[info.x, info.y, info.width, info.height]),
        };
        line.push(' ');
        line.push_str(property);
        line.push('=');
        line.push_str(&value);
    }
    line
}

/// Page `index` of `document` rendered, compared with the pixels `expected` names as a render case does; without
/// rendering, `expected` once the render fails `CapabilityMissing`.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure for a bad expected value, a render that cannot be read
/// or, without rendering, one that does not fail `CapabilityMissing`.
fn rendered(document: &Document, index: u32, expected: &str) -> Result<String, Failure> {
    let named = if is_code(expected) {
        Vec::new()
    } else {
        pixels(expected).ok_or_else(|| Failure::Case(format!("bad expected value '{expected}'")))?
    };
    let mut at = PageOptions::default();
    at.index = index;
    let page = document.page(&at)?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let bytes = page
        .render(&sink, None, &RenderOptions::default())
        .and_then(|()| sink.take_bytes());
    if !cfg!(feature = "rendering") {
        return without_rendering("render", bytes.err(), expected);
    }
    let image = Image::read(&bytes?).map_err(|why| Failure::Case(String::from(why)))?;
    let mut parts = vec![format!("{}x{}", image.width, image.height)];
    parts.extend(named.iter().map(|pixel| matched(&image, pixel)));
    Ok(parts.join(" "))
}

/// The text string `value` is, resolved, as [`decoded`].
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if it is no string or cannot be decoded.
fn text(document: &Document, value: Object) -> Result<String, Failure> {
    match resolve(document, Some(value))? {
        Object::Other(token) if token.starts_with(['(', '<']) => decoded(&string_bytes(&token)?),
        Object::Array(_)
        | Object::Dictionary(_)
        | Object::Name(_)
        | Object::Other(_)
        | Object::Reference(_) => Err(Failure::Case(String::from("a T that is no string"))),
    }
}

/// A `set=` value with `\n` as a line feed, `\r` a carriage return and `\\` a backslash; `None` for
/// another escape.
fn unescaped(value: &str) -> Option<String> {
    let mut out = String::new();
    let mut characters = value.chars();
    while let Some(character) = characters.next() {
        if character != '\\' {
            out.push(character);
            continue;
        }
        match characters.next()? {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            '\\' => out.push('\\'),
            _ => return None,
        }
    }
    Some(out)
}

/// What `path`, `/`-separated keys and indices, reaches from the catalog of `document`; `None` past a missing last key.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if a key before the last is missing.
pub(crate) fn walk(document: &Document, path: &str) -> Result<Option<Object>, Failure> {
    let mut value = Object::Reference(document.catalog()?);
    let mut steps = path.split('/').peekable();
    while let Some(step) = steps.next() {
        let found = match resolve(document, Some(value))? {
            Object::Array(items) => integer::<usize>(step).and_then(|at| items.into_iter().nth(at)),
            dictionary @ Object::Dictionary(_) => entry(dictionary, step),
            Object::Name(_) | Object::Other(_) | Object::Reference(_) => None,
        };
        let Some(next) = found else {
            if steps.peek().is_some() {
                return Err(Failure::Case(format!("path {path} misses {step}")));
            }
            return Ok(None);
        };
        value = next;
    }
    Ok(Some(value))
}

/// The clauses of the warnings of `document`, `;`-joined; `none` for none.
///
/// # Errors
///
/// The failure of the first call that fails.
fn warned(document: &Document) -> Result<String, Failure> {
    let mut clauses = Vec::new();
    let warnings = document.warnings()?;
    while let Some(warning) = warnings.next()? {
        clauses.push(warning.clause);
    }
    Ok(if clauses.is_empty() {
        String::from("none")
    } else {
        clauses.join(";")
    })
}

/// Without rendering, `expected` once `failed` is `CapabilityMissing`.
///
/// # Errors
///
/// A case failure naming `call` unless `failed` is `CapabilityMissing`.
fn without_rendering(
    call: &str,
    failed: Option<PdfError>,
    expected: &str,
) -> Result<String, Failure> {
    let code = failed.map(|error| error.code());
    if code == Some(ErrorCode::CapabilityMissing) {
        Ok(String::from(expected))
    } else {
        Err(Failure::Case(format!(
            "{call}: {} without rendering, not CapabilityMissing",
            code.map_or("ok", ErrorCode::name)
        )))
    }
}
