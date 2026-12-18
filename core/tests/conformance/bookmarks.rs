//! The `bookmarks` cases: bookmarks added, pages inserted, saved and read back (ISO 32000-2:2020, 12.3.3; RFC 8118,
//! 3).

use std::collections::HashMap;

use starlightpdf::PdfError;
use starlightpdf::arrange::InsertPagesOptions;
use starlightpdf::document::{CloseOptions, CreateOptions, Document, PageOptions, SaveOptions};
use starlightpdf::limits::ResourcePolicy;
use starlightpdf::navigation::{AddBookmarkOptions, Bookmark, BookmarkInfo};

use crate::{
    Case, Failure, Object, entry, failed, integer, number, open, reopen, resolve, source, twice,
};

/// The calls `closed=` names.
const CALLS: [&str; 5] = ["add", "bookmarks", "children", "info", "next"];

/// Most bookmarks a case lists: past them the library missed a cycle.
const MOST: usize = 10_000;

/// What a bookmarks case asks.
#[derive(Default)]
struct Request {
    /// `strict` and `depth_limit=`.
    case: Case,
    /// `closed=<call>`: close the document right before the first such call and give its result.
    closed: Option<String>,
    /// `object=`: read this path instead of the bookmarks.
    object: Option<String>,
    /// The steps, in order.
    steps: Vec<Step>,
}

/// A step of a bookmarks case.
enum Step {
    /// `add …`: under the bookmark the n-th add gave, 1-based, 0 the document's first, or at the top level.
    Add(Option<usize>, AddBookmarkOptions),
    /// `insert=<corpus>@<index>`.
    Insert(String, u32),
    /// `saved`.
    Saved,
}

/// The `add` step `step`, the `adds`-th; `None` for a bad one.
fn added(step: &str, adds: usize) -> Option<(Option<usize>, AddBookmarkOptions)> {
    let mut words = step.split(' ');
    (words.next() == Some("add")).then_some(())?;
    let mut options = AddBookmarkOptions::default();
    let mut parent = None;
    let mut seen = Vec::new();
    for word in words {
        let (key, value) = word.split_once('=').unwrap_or((word, ""));
        let flag = matches!(key, "open" | "bold" | "italic");
        if seen.contains(&key) || flag == word.contains('=') {
            return None;
        }
        seen.push(key);
        match key {
            "title" => value.clone_into(&mut options.title),
            "target" => value.clone_into(&mut options.target),
            "color" => value.clone_into(&mut options.color),
            "index" => options.index = Some(integer(value)?),
            "parent" => {
                let at: usize = integer(value)?;
                (0..adds).contains(&at).then_some(())?;
                parent = Some(at);
            }
            "open" => options.open = true,
            "bold" => options.bold = true,
            "italic" => options.italic = true,
            _ => return None,
        }
    }
    Some((parent, options))
}

/// Runs the steps `args` give on the file at `relative`, or a new document for `-`, and lists its bookmarks.
///
/// A library error is its code, once a failed add is checked to leave `has_changes` as it was.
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
    match performed(file, relative, &request) {
        Ok(value) => Ok(value),
        Err(Failure::Pdf(error)) => Ok(failed(&error, expected)),
        Err(Failure::Case(why)) => Err(format!("{operation}: {why}")),
    }
}

/// The array or number `path`, `/`-separated keys and indices, reaches from the catalog.
///
/// Past a missing last key it is `null` (ISO 32000-2:2020, 7.3.9); an array is `[…]`, a page in it `page=N`, 1-based, a
/// number its shortest decimal (12.3.2.2).
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if a key before the last is missing, the end is neither
/// or an array holds what the runner cannot show.
fn destination(document: &Document, path: &str) -> Result<String, Failure> {
    let mut pages = HashMap::new();
    for (shown, index) in (1_u32..).zip(0..document.page_count()?) {
        let mut options = PageOptions::default();
        options.index = index;
        let id = document.page(&options)?.id()?;
        let _: Option<u32> = pages.insert((id.number, id.generation), shown);
    }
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
            return Ok(String::from("null"));
        };
        value = next;
    }
    let items = match resolve(document, Some(value))? {
        Object::Array(items) => items,
        Object::Other(token) if token == "null" => return Ok(token),
        other @ Object::Other(_) => return number(Some(other)),
        Object::Dictionary(_) | Object::Name(_) | Object::Reference(_) => {
            return Err(Failure::Case(format!(
                "path {path} reaches no array or number"
            )));
        }
    };
    let mut shown = Vec::new();
    for item in items {
        shown.push(match item {
            Object::Reference(id) => pages
                .get(&(id.number, id.generation))
                .map(|at| format!("page={at}"))
                .ok_or_else(|| Failure::Case(String::from("a reference to no page")))?,
            Object::Name(name) => format!("/{name}"),
            Object::Other(token) if token == "null" => token,
            other @ Object::Other(_) => number(Some(other))?,
            Object::Array(_) | Object::Dictionary(_) => {
                return Err(Failure::Case(String::from("a destination nests")));
            }
        });
    }
    Ok(format!("[{}]", shown.join(" ")))
}

/// Each bookmark of `document` depth-first as [`shown`], ` | `-joined, `-` for none, then ` warnings=` and the clauses
/// of its warnings, `;`-joined, if any; with `closing`, as [`shut`].
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure past [`MOST`] bookmarks.
fn listed(document: &Document, closing: Option<&str>) -> Result<String, Failure> {
    let mut found = Vec::new();
    if let Some(value) = shut(document, closing, "bookmarks", || document.bookmarks())? {
        return Ok(value);
    }
    let mut levels = vec![document.bookmarks()?];
    while let Some(level) = levels.last() {
        if let Some(value) = shut(document, closing, "next", || level.next())? {
            return Ok(value);
        }
        let Some(bookmark) = level.next()? else {
            drop(levels.pop());
            continue;
        };
        if found.len() >= MOST {
            return Err(Failure::Case(format!("more than {MOST} bookmarks")));
        }
        if let Some(value) = shut(document, closing, "info", || bookmark.info())? {
            return Ok(value);
        }
        found.push(shown(levels.len().saturating_sub(1), &bookmark.info()?));
        if let Some(value) = shut(document, closing, "children", || bookmark.children())? {
            return Ok(value);
        }
        levels.push(bookmark.children()?);
    }
    let mut value = if found.is_empty() {
        String::from("-")
    } else {
        found.join(" | ")
    };
    let deviations = document.warnings()?;
    let mut clauses = Vec::new();
    while let Some(deviation) = deviations.next()? {
        clauses.push(deviation.clause);
    }
    if !clauses.is_empty() {
        value.push_str(" warnings=");
        value.push_str(&clauses.join(";"));
    }
    Ok(value)
}

/// The request `args` give; `None` for a bad one.
fn parsed(args: &[&str]) -> Option<Request> {
    let mut request = Request::default();
    let mut adds = 0_usize;
    let mut seen = Vec::new();
    for &arg in args {
        if request.object.is_some() {
            return None;
        }
        if arg == "add" || arg.starts_with("add ") {
            adds = adds.checked_add(1)?;
            let (parent, options) = added(arg, adds)?;
            request.steps.push(Step::Add(parent, options));
            continue;
        }
        let (key, value) = arg.split_once('=').unwrap_or((arg, ""));
        if seen.contains(&key) && !matches!(key, "insert" | "saved") {
            return None;
        }
        seen.push(key);
        match (key, arg.contains('=')) {
            ("saved", false) => request.steps.push(Step::Saved),
            ("strict", false) => request.case.strict = true,
            ("depth_limit", true) => {
                request.case.policy.get_or_insert_default().depth_limit = Some(integer(value)?);
            }
            ("insert", true) => {
                let (path, index) = value.rsplit_once('@')?;
                (!path.is_empty()).then_some(())?;
                request
                    .steps
                    .push(Step::Insert(String::from(path), integer(index)?));
            }
            ("object", true) if !value.is_empty() => request.object = Some(String::from(value)),
            ("closed", true) if CALLS.contains(&value) => {
                request.closed = Some(String::from(value));
            }
            _ => return None,
        }
    }
    Some(request)
}

/// Opens the file at `relative`, or creates a document for `-`, runs `request`'s steps and gives [`listed`], or with
/// `object=` [`destination`]; `parent=` may name a bookmark of the document before a save.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if a file cannot be read, two saves differ or a failed
/// add changed `has_changes`.
fn performed(file: bool, relative: &str, request: &Request) -> Result<String, Failure> {
    let mut document = if relative == "-" {
        let policy = request
            .case
            .policy
            .as_ref()
            .map(ResourcePolicy::new)
            .transpose()?;
        Document::create(policy.as_ref(), &CreateOptions::default())?
    } else {
        open(
            &source(relative, file).map_err(Failure::Case)??,
            &request.case,
        )?
    };
    let closing = request.closed.as_deref();
    let mut made: Vec<Bookmark> = Vec::new();
    for step in &request.steps {
        match *step {
            Step::Add(parent, ref options) => {
                let first;
                let under = match parent {
                    None => None,
                    Some(0) => {
                        first = document.bookmarks()?.next()?;
                        first.as_ref()
                    }
                    Some(at) => at.checked_sub(1).and_then(|slot| made.get(slot)),
                };
                if parent.is_some() && under.is_none() {
                    return Err(Failure::Case(String::from("parent= names no bookmark")));
                }
                if let Some(value) = shut(&document, closing, "add", || {
                    document.add_bookmark(under, options)
                })? {
                    return Ok(value);
                }
                let changed = document.has_changes()?;
                match document.add_bookmark(under, options) {
                    Ok(bookmark) => made.push(bookmark),
                    Err(error) => {
                        if document.has_changes()? != changed {
                            return Err(Failure::Case(format!(
                                "failing with {}, the add changed has_changes",
                                error.code().name()
                            )));
                        }
                        return Err(Failure::Pdf(error));
                    }
                }
            }
            Step::Insert(ref path, index) => {
                let from = open(
                    &source(path, file).map_err(Failure::Case)??,
                    &Case::default(),
                )?;
                let mut options = InsertPagesOptions::default();
                options.index = Some(index);
                document.insert_pages(&from, &options)?;
            }
            Step::Saved => {
                document = reopen(
                    twice(&document, &SaveOptions::default(), None, &request.case)?,
                    &request.case,
                )?;
            }
        }
    }
    request.object.as_deref().map_or_else(
        || listed(&document, closing),
        |path| destination(&document, path),
    )
}

/// `info` at `depth`: `<depth>:<title>:<target>`, then ` open`, ` bold`, ` italic` and ` color=<css>` when set.
fn shown(depth: usize, info: &BookmarkInfo) -> String {
    let mut line = format!("{depth}:{}:{}", info.title, info.target);
    for (set, word) in [
        (info.open, " open"),
        (info.bold, " bold"),
        (info.italic, " italic"),
    ] {
        if set {
            line.push_str(word);
        }
    }
    if !info.color.is_empty() {
        line.push_str(" color=");
        line.push_str(&info.color);
    }
    line
}

/// With `closing` naming `call`: closes `document`, then gives `ok`, or the code `run` fails with; else `None`.
///
/// # Errors
///
/// The failure of closing.
fn shut<T>(
    document: &Document,
    closing: Option<&str>,
    call: &str,
    run: impl FnOnce() -> Result<T, PdfError>,
) -> Result<Option<String>, Failure> {
    if closing != Some(call) {
        return Ok(None);
    }
    document.close(&CloseOptions::default())?;
    Ok(Some(run().map_or_else(
        |error| String::from(error.code().name()),
        |_done| String::from("ok"),
    )))
}
