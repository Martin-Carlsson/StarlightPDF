//! The `insert_pages` cases: the pages of one document inserted into another, saved and read back
//! (ISO 32000-2:2020, 7.7.3.2, 7.7.3.4, 12.3.2.2, 12.3.2.4).

use std::collections::HashMap;

use starlightpdf::ErrorCode;
use starlightpdf::arrange::InsertPagesOptions;
use starlightpdf::document::{CreateOptions, Document, PageOptions, SaveOptions};
use starlightpdf::limits::ResourcePolicyOptions;
use starlightpdf::objects::ObjectId;
use starlightpdf::page::{Boundary, BoundaryOptions};

use crate::{
    Case, Failure, Object, entry, failed, integer, object_at, open, policy, reopen, resolve,
    source, stream_bytes, string_bytes, text, tokens, twice,
};

/// Most ancestors looked through for an inherited entry, and levels of a name tree.
const DEPTH: u8 = 32;

/// The keys of an insert case without a value.
const FLAGS: [&str; 1] = ["allow_loss"];

/// The keys of an insert case.
const KEYS: [&str; 6] = [
    "allow_loss",
    "from",
    "index",
    "memory_budget",
    "pages",
    "password",
];

/// White-space bytes (ISO 32000-2:2020, 7.2.3).
const WHITE: &[u8] = b"\0\t\n\x0C\r ";

/// What an insert case, or an insert step of a fields case, asks.
#[derive(Default)]
pub(crate) struct Request {
    /// `from=`: a path, or `itself`.
    from: String,
    /// `index=`, `pages=` and `allow_loss`.
    options: InsertPagesOptions,
    /// `password=`, the source's.
    password: String,
    /// `memory_budget=`, the target's, when given.
    policy: Option<ResourcePolicyOptions>,
}

impl Request {
    /// Inserts the pages it names into `target` and gives their source, opened with `case`'s options; `None` when that
    /// is `target` itself.
    ///
    /// # Errors
    ///
    /// The failure of the first call that fails, or a case failure if the source cannot be read or a failed insert
    /// changed the target.
    pub(crate) fn insert(
        &self,
        target: &Document,
        file: bool,
        case: &Case,
    ) -> Result<Option<Document>, Failure> {
        let other = if self.from == "itself" {
            None
        } else {
            let made = source(&self.from, file).map_err(Failure::Case)??;
            Some(open(&made, case)?)
        };
        let (changed, count) = (target.has_changes()?, target.page_count()?);
        let outcome = target.insert_pages(other.as_ref().unwrap_or(target), &self.options);
        if let Err(error) = outcome {
            if target.has_changes()? != changed || target.page_count()? != count {
                return Err(Failure::Case(format!(
                    "failing with {}, the insert changed the target",
                    error.code().name()
                )));
            }
            return Err(Failure::Pdf(error));
        }
        Ok(other)
    }
}

/// Inserts the pages of `from=` into the file at `relative`, or `-` for a new document, as the case
/// says and describes them.
///
/// Saves twice and reopens without a password first; a library error is its code, once the target
/// is checked unchanged.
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
    match inserted(file, relative, &request) {
        Ok(value) => Ok(value),
        Err(Failure::Pdf(error)) => Ok(failed(&error, expected)),
        Err(Failure::Case(why)) => Err(format!("{operation}: {why}")),
    }
}

/// `data` with each run of white space as `_`, ends trimmed, bytes outside `!` to `~` as `?`;
/// `-` when empty.
fn collapsed(data: &[u8]) -> String {
    let mut found = String::new();
    for word in data
        .split(|byte| WHITE.contains(byte))
        .filter(|word| !word.is_empty())
    {
        if !found.is_empty() {
            found.push('_');
        }
        found.extend(word.iter().map(|&byte| {
            if byte.is_ascii_graphic() {
                char::from(byte)
            } else {
                '?'
            }
        }));
    }
    if found.is_empty() {
        String::from("-")
    } else {
        found
    }
}

/// The page data of `value`, a page's `Contents`, decoded, each stream followed by a newline.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if `value` is no stream or array.
fn contents(document: &Document, value: Option<Object>) -> Result<Vec<u8>, Failure> {
    let streams = match value {
        None => Vec::new(),
        Some(Object::Reference(id)) => match object_at(document, id)? {
            Object::Array(items) => items,
            Object::Dictionary(_) | Object::Name(_) | Object::Other(_) | Object::Reference(_) => {
                vec![Object::Reference(id)]
            }
        },
        Some(Object::Array(items)) => items,
        Some(Object::Dictionary(_) | Object::Name(_) | Object::Other(_)) => {
            return Err(Failure::Case(String::from("Contents is no stream")));
        }
    };
    let mut data = Vec::new();
    for item in streams {
        let Object::Reference(id) = item else {
            return Err(Failure::Case(String::from("Contents holds no stream")));
        };
        data.extend(stream_bytes(document, id, true)?);
        data.push(b'\n');
    }
    Ok(data)
}

/// Each page of `document`: its crop box `WxH`, rotation, [`tag`] and, if it has links, the
/// index of the page each leads to, `-` for none, comma-separated; `;`-separated.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure as [`tag`] and [`led`] give.
fn described(document: &Document) -> Result<String, Failure> {
    let mut pages = Vec::new();
    let mut indices = HashMap::new();
    for index in 0..document.page_count()? {
        let mut options = PageOptions::default();
        options.index = index;
        let page = document.page(&options)?;
        let id = page.id()?;
        let _: Option<u32> = indices.insert((id.number, id.generation), index);
        pages.push((page, id));
    }
    let mut crop = BoundaryOptions::default();
    crop.kind = Boundary::Crop;
    let mut described = Vec::new();
    for (page, id) in pages {
        let size = page.boundary(&crop)?;
        let object = object_at(document, id)?;
        let mut line = format!(
            "{}x{} {} {}",
            size.width,
            size.height,
            page.rotation()?,
            tag(document, &object)?
        );
        let links = led(document, object, &indices)?;
        if !links.is_empty() {
            line.push(' ');
            line.push_str(&links.join(","));
        }
        described.push(line);
    }
    Ok(described.join(";"))
}

/// The page the destination `value` leads to, through a name of the catalog's `Dests` or a string
/// of its `Dests` name tree and a dictionary's `D`; `None` for null (ISO 32000-2:2020, 12.3.2).
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if a name is missing or the
/// destination names no page object.
fn destination(document: &Document, value: Object) -> Result<Option<ObjectId>, Failure> {
    let mut found = value;
    for _ in 0..DEPTH {
        found = match found {
            Object::Array(items) => {
                return match items.into_iter().next() {
                    Some(Object::Reference(id)) => Ok(Some(id)),
                    Some(
                        Object::Array(_)
                        | Object::Dictionary(_)
                        | Object::Name(_)
                        | Object::Other(_),
                    )
                    | None => Err(Failure::Case(String::from(
                        "a destination's page is no reference",
                    ))),
                };
            }
            dictionary @ Object::Dictionary(_) => resolve(document, entry(dictionary, "D"))?,
            Object::Name(key) => {
                let catalog = object_at(document, document.catalog()?)?;
                let dests = resolve(document, entry(catalog, "Dests"))?;
                resolve(document, entry(dests, &key))?
            }
            Object::Other(token) if token == "null" => return Ok(None),
            Object::Other(token) => {
                let catalog = object_at(document, document.catalog()?)?;
                let names = resolve(document, entry(catalog, "Names"))?;
                let tree = resolve(document, entry(names, "Dests"))?;
                let key = string_bytes(&token)?;
                resolve(document, leaf(document, tree, &key, DEPTH)?)?
            }
            Object::Reference(id) => object_at(document, id)?,
        };
    }
    Err(Failure::Case(String::from("a destination too deep")))
}

/// The value `key` gives in `page` or its nearest ancestor holding it (ISO 32000-2:2020, 7.7.3.4).
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure past [`DEPTH`] ancestors.
fn inherited(document: &Document, page: &Object, key: &str) -> Result<Option<Object>, Failure> {
    let mut node = page.clone();
    for _ in 0..DEPTH {
        if let Some(value) = entry(node.clone(), key) {
            return resolve(document, Some(value)).map(Some);
        }
        let Some(parent) = entry(node, "Parent") else {
            return Ok(None);
        };
        node = resolve(document, Some(parent))?;
    }
    Err(Failure::Case(format!("{key} past {DEPTH} ancestors")))
}

/// Opens the file at `relative`, or creates one for `-`, under `request`'s policy, inserts the pages
/// `request` names, saves twice, reopens and gives [`described`]; on failure, checks the target is
/// unchanged.
///
/// `password=` opens the source, so the target too when that is itself, and the result.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if the source cannot be read, two
/// saves differ, a failed insert changed the target or the result cannot be described.
fn inserted(file: bool, relative: &str, request: &Request) -> Result<String, Failure> {
    let mut from = Case::default();
    request.password.clone_into(&mut from.password);
    let mut case = Case::default();
    if request.from == "itself" {
        request.password.clone_into(&mut case.password);
    }
    let target = if relative == "-" {
        let limits = policy(request.policy.as_ref())?;
        Document::create(limits.as_ref(), &CreateOptions::default())?
    } else {
        let mut limited = Case::default();
        case.password.clone_into(&mut limited.password);
        limited.policy.clone_from(&request.policy);
        open(&source(relative, file).map_err(Failure::Case)??, &limited)?
    };
    drop(request.insert(&target, file, &from)?);
    let bytes = twice(&target, &SaveOptions::default(), None, &case)?;
    // An unencrypted result opens with any password, so without one it must fail (7.6.4.4).
    if !case.password.is_empty()
        && reopen(bytes.clone(), &Case::default())
            .err()
            .map(|error| error.code())
            != Some(ErrorCode::InvalidPassword)
    {
        return Err(Failure::Case(String::from(
            "the result opens without its password",
        )));
    }
    let saved = reopen(bytes, &case)?;
    described(&saved)
}

/// The value `key` names in the name tree `node`, if any (ISO 32000-2:2020, 7.9.6).
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure past `depth` levels.
fn leaf(
    document: &Document,
    node: Object,
    key: &[u8],
    depth: u8,
) -> Result<Option<Object>, Failure> {
    let below = depth
        .checked_sub(1)
        .ok_or_else(|| Failure::Case(String::from("a name tree too deep")))?;
    if let Some(Object::Array(names)) = entry(node.clone(), "Names")
        .map(|value| resolve(document, Some(value)))
        .transpose()?
    {
        let mut pairs = names.into_iter();
        while let (Some(name), Some(value)) = (pairs.next(), pairs.next()) {
            if string_bytes(&text(Some(resolve(document, Some(name))?))?)? == key {
                return Ok(Some(value));
            }
        }
    }
    if let Some(Object::Array(kids)) = entry(node, "Kids")
        .map(|value| resolve(document, Some(value)))
        .transpose()?
    {
        for kid in kids {
            let found = leaf(document, resolve(document, Some(kid))?, key, below)?;
            if found.is_some() {
                return Ok(found);
            }
        }
    }
    Ok(None)
}

/// For each link annotation of `page`, the index in `indices` of the page its `Dest` or `GoTo`
/// action leads to, or `-` (ISO 32000-2:2020, 12.5.6.5, 12.6.4.2).
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure for a link to a page not in
/// `indices`.
fn led(
    document: &Document,
    page: Object,
    indices: &HashMap<(u32, u16), u32>,
) -> Result<Vec<String>, Failure> {
    let Some(annotations) = entry(page, "Annots") else {
        return Ok(Vec::new());
    };
    let Object::Array(items) = resolve(document, Some(annotations))? else {
        return Err(Failure::Case(String::from("Annots is no array")));
    };
    let mut found = Vec::new();
    for item in items {
        let annotation = resolve(document, Some(item))?;
        if !matches!(entry(annotation.clone(), "Subtype"), Some(Object::Name(ref subtype)) if subtype == "Link")
        {
            continue;
        }
        let goal = match (
            entry(annotation.clone(), "Dest"),
            entry(annotation, "A")
                .map(|action| resolve(document, Some(action)))
                .transpose()?,
        ) {
            (Some(dest), _) => Some(dest),
            (None, Some(action)) if matches!(entry(action.clone(), "S"), Some(Object::Name(ref kind)) if kind == "GoTo") => {
                entry(action, "D")
            }
            (None, _) => None,
        };
        let target = match goal {
            Some(dest) => destination(document, dest)?,
            None => None,
        };
        found.push(match target {
            Some(id) => indices
                .get(&(id.number, id.generation))
                .ok_or_else(|| Failure::Case(String::from("a link leads to no page")))?
                .to_string(),
            None => String::from("-"),
        });
    }
    Ok(found)
}

/// The request `args` give, each key once; `None` for a bad one.
pub(crate) fn parsed(args: &[&str]) -> Option<Request> {
    let mut request = Request::default();
    let mut seen = Vec::new();
    for &arg in args {
        let (key, value) = arg.split_once('=').unwrap_or((arg, ""));
        if !KEYS.contains(&key) || FLAGS.contains(&key) == arg.contains('=') || seen.contains(&key)
        {
            return None;
        }
        seen.push(key);
        match key {
            "allow_loss" => request.options.allow_loss = true,
            "from" => value.clone_into(&mut request.from),
            "index" => request.options.index = Some(integer(value)?),
            "memory_budget" => {
                request.policy.get_or_insert_default().memory_budget = Some(integer(value)?);
            }
            "pages" if value.is_empty() => request.options.pages = Some(Vec::new()),
            "pages" => {
                request.options.pages = Some(value.split(',').map(integer).collect::<Option<_>>()?);
            }
            _ => value.clone_into(&mut request.password),
        }
    }
    (!request.from.is_empty()).then_some(request)
}

/// [`collapsed`] content of `page`, then for each `Do` in it `>` and the [`collapsed`] content of
/// the form it names in the resources `page` has or inherits (ISO 32000-2:2020, 7.7.3.4, 8.10).
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if a `Do` names no form.
fn tag(document: &Document, page: &Object) -> Result<String, Failure> {
    let content = contents(document, entry(page.clone(), "Contents"))?;
    let mut found = collapsed(&content);
    let mut operand: Option<String> = None;
    for token in tokens(&String::from_utf8_lossy(&content)) {
        if token == "Do" {
            let name = operand
                .as_deref()
                .and_then(|named| named.strip_prefix('/'))
                .ok_or_else(|| Failure::Case(String::from("Do takes a name")))?;
            let forms = inherited(document, page, "Resources")?
                .and_then(|resources| entry(resources, "XObject"))
                .map(|forms| resolve(document, Some(forms)))
                .transpose()?;
            let Some(Object::Reference(form)) = forms.and_then(|held| entry(held, name)) else {
                return Err(Failure::Case(format!(
                    "no XObject /{name} in the resources"
                )));
            };
            found.push('>');
            found.push_str(&collapsed(&stream_bytes(document, form, true)?));
        }
        operand = Some(token);
    }
    Ok(found)
}
