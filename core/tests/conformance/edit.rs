//! The `edit_text` cases, and what a page gives after an edit, saved both ways and reopened strict.

use starlightpdf::annotations::AddAnnotationOptions;
use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{CreateOptions, Document, SaveMode, SaveOptions};
use starlightpdf::drawing::EditTextOptions;
use starlightpdf::edit::ApplyRedactionsOptions;
use starlightpdf::extract::{BlockUnit, BlocksOptions, SearchOptions, TextOptions};
use starlightpdf::input::Source;
use starlightpdf::limits::ResourcePolicy;
use starlightpdf::page::Page;

use crate::annotation;
use crate::draw::{self, Draw, number, paged, resaved, unescaped};
use crate::redact::{self, Area, DEPTH, content_tokens, contents, is_operator, is_string, named};
use crate::render::{self, is_code};
use crate::{
    Case, Failure, OPEN, Object, blocks, entry, failed, fonts, from_bytes, hex, integer, kid,
    object_at, open, parse, parse_object, reopen, resolve, save_bytes, search, string_bytes, text,
};

/// The subset tag of the corpus files' own fonts, which a read leaves as it is.
const OWN: &str = "ABCDEF";

/// The entries of a property list that `read=marked` gives.
const PROPERTIES: [&str; 3] = ["MCID", "ActualText", "E"];

/// One edit of a case.
#[derive(Default)]
struct Edit {
    /// `add=`: the paths of the fonts to add first.
    fonts: Vec<String>,
    /// The options.
    options: EditTextOptions,
    /// `page=`: the page to edit, not the case's.
    page: Option<u32>,
    /// `whole`: whether to add them so.
    whole: bool,
}

impl Edit {
    /// Edits `page` of `document`, or a page of its own, once its fonts are added.
    ///
    /// # Errors
    ///
    /// The failure of the edit, or a case failure if a font file or page cannot be read or a failed edit changed what
    /// `document` saves, either way, where `expected` begins with an error code.
    fn on(&self, document: &Document, page: &Page, expected: &str) -> Result<(), Failure> {
        let sources: Vec<Source> = self
            .fonts
            .iter()
            .map(|path| from_bytes(path))
            .collect::<Result<_, Failure>>()?;
        let own = self
            .page
            .map(|index| paged(document, index))
            .transpose()
            .map_err(|error| fault("the page", Failure::Pdf(error)))?;
        let code = expected.split(' ').next().unwrap_or(expected);
        let updated = || save_bytes(document, &incremental(), None).ok();
        let before = is_code(code).then(updated);
        let outcome = draw::attempt(document, code, || {
            fonts::add(document, &sources, self.whole)?;
            own.as_ref().unwrap_or(page).edit_text(&self.options)
        });
        if matches!(outcome, Err(Failure::Pdf(_))) && before.is_some_and(|bytes| bytes != updated())
        {
            return Err(Failure::Case(String::from(
                "the failed edit changed an incremental save",
            )));
        }
        outcome
    }

    /// Takes the option `key` with its `value`; `None` when either is bad.
    fn set(&mut self, key: &str, value: Option<&str>) -> Option<()> {
        let Some(given) = value else {
            self.whole = key == "whole";
            return self.whole.then_some(());
        };
        let list = || given.split(',').map(String::from).collect();
        let options = &mut self.options;
        match key {
            "add" => self.fonts = list(),
            "color" => options.color = Some(String::from(given)),
            "fallback" => options.fallback = list(),
            "font" => options.font = Some(String::from(given)),
            "font_size" => options.font_size = Some(number(given)?),
            "height" => options.height = number(given)?,
            "page" => self.page = Some(integer(given)?),
            "text" => options.text = Some(unescaped(given)?),
            "width" => options.width = number(given)?,
            "x" => options.x = number(given)?,
            "y" => options.y = number(given)?,
            _ => return None,
        }
        Some(())
    }
}

/// The marked-content sequences of a page's content and the forms it draws (ISO 32000-2:2020, 14.6).
struct Marks<'doc> {
    /// The document.
    document: &'doc Document,
    /// Those begun so far.
    found: Vec<Sequence>,
    /// The places in `found` of those not ended.
    open: Vec<usize>,
}

impl Marks<'_> {
    /// Begins the sequence of `operands`, a tag and, of `BDC`, a property list, direct or named in `resources`.
    ///
    /// # Errors
    ///
    /// The failure of the first call that fails, or a case failure for operands the runner cannot read.
    fn begin(&mut self, operands: &[String], resources: Option<&Object>) -> Result<(), Failure> {
        let words: Vec<&str> = operands.iter().map(String::as_str).collect();
        let bad = || Failure::Case(format!("cannot read the marked content {operands:?}"));
        let (tag, list) = words.split_first().ok_or_else(bad)?;
        let given = if list.is_empty() {
            None
        } else {
            match parse_object(list).ok_or_else(bad)?.0 {
                Object::Name(label) => {
                    let listed = named(self.document, resources, "Properties", &label)?;
                    Some(resolve(self.document, listed)?)
                }
                other @ (Object::Array(_)
                | Object::Dictionary(_)
                | Object::Other(_)
                | Object::Reference(_)) => Some(other),
            }
        };
        let mut properties = Vec::new();
        for key in PROPERTIES {
            if let Some(value) = given.clone().and_then(|held| entry(held, key)) {
                let token = text(Some(resolve(self.document, Some(value))?))?;
                let shown = if is_string(&token) {
                    format!("<{}>", hex(&string_bytes(&token)?))
                } else {
                    token
                };
                properties.push(format!(" {key}={shown}"));
            }
        }
        self.open.push(self.found.len());
        self.found.push(Sequence {
            codes: Vec::new(),
            properties: properties.concat(),
            tag: String::from(tag.strip_prefix('/').ok_or_else(bad)?),
        });
        Ok(())
    }

    /// Reads `content`, drawn with `resources`, following forms `depth` deep.
    ///
    /// # Errors
    ///
    /// The failure of the first call that fails, or a case failure for content the runner cannot read or sequences that
    /// do not balance.
    fn content(
        &mut self,
        content: &[u8],
        resources: Option<&Object>,
        depth: u32,
    ) -> Result<(), Failure> {
        let unbalanced = || Failure::Case(String::from("marked content does not balance"));
        let outside = self.open.len();
        let mut operands: Vec<String> = Vec::new();
        for token in content_tokens(content) {
            if !is_operator(&token) {
                operands.push(token);
                continue;
            }
            match token.as_str() {
                "BMC" | "BDC" => self.begin(&operands, resources)?,
                "EMC" => {
                    if self.open.len() <= outside {
                        return Err(unbalanced());
                    }
                    let _: Option<usize> = self.open.pop();
                }
                "Tj" | "TJ" | "'" | "\"" => {
                    for string in operands.iter().filter(|operand| is_string(operand)) {
                        self.show(&string_bytes(string)?);
                    }
                }
                "Do" => {
                    let label = operands
                        .last()
                        .and_then(|operand| operand.strip_prefix('/'))
                        .ok_or_else(|| Failure::Case(String::from("Do takes a name")))?;
                    self.form(label, resources, depth)?;
                }
                _ => {}
            }
            operands.clear();
        }
        if self.open.len() == outside {
            Ok(())
        } else {
            Err(unbalanced())
        }
    }

    /// Reads the form `label` names in `resources`, if it is one (ISO 32000-2:2020, 8.10.1).
    ///
    /// # Errors
    ///
    /// As [`Marks::content`], or a case failure if `label` names no `XObject` or forms nest too deep.
    fn form(&mut self, label: &str, resources: Option<&Object>, depth: u32) -> Result<(), Failure> {
        let Some(Object::Reference(id)) = named(self.document, resources, "XObject", label)? else {
            return Err(Failure::Case(format!("no XObject /{label}")));
        };
        let dictionary = object_at(self.document, id)?;
        if text(entry(dictionary.clone(), "Subtype"))? != "Form" {
            return Ok(());
        }
        if depth >= DEPTH {
            return Err(Failure::Case(String::from("forms nest too deep")));
        }
        let own = entry(dictionary, "Resources");
        let content = redact::decoded(self.document, id)?;
        self.content(
            &content,
            own.as_ref().or(resources),
            depth.saturating_add(1),
        )
    }

    /// Adds `codes`, shown now, to each sequence not ended.
    fn show(&mut self, codes: &[u8]) {
        for &place in &self.open {
            if let Some(sequence) = self.found.get_mut(place) {
                sequence.codes.extend_from_slice(codes);
            }
        }
    }
}

/// What a case asks.
#[derive(Default)]
pub(crate) struct Request {
    /// `at=`.
    at: String,
    /// The edits, in order.
    edits: Vec<Edit>,
    /// `except=`.
    except: Vec<Area>,
    /// `find=`.
    find: SearchOptions,
    /// `fit=`.
    fit: Option<u32>,
    /// `index=`.
    index: Option<u32>,
    /// How the PDF is opened.
    opening: Case,
    /// `page_width=` and `page_height=`.
    page: InsertBlankPageOptions,
    /// `page_count=`: the pages of a new document; `None`: 1.
    pages: Option<u32>,
    /// `read=`; empty: `ok`.
    read: String,
    /// `reading_order`.
    reading_order: bool,
    /// `redact`.
    redact: bool,
    /// The keys of the case given so far.
    seen: Vec<String>,
    /// The draws and annotations before `edit`, in order.
    steps: Vec<Step>,
    /// `unit=`.
    unit: Option<BlockUnit>,
}

impl Request {
    /// The request of a case of another operation, which gives `steps`, any, and of its keys these `keys`; `None` when
    /// an argument is bad.
    pub(crate) fn around(operation: &str, steps: &[&str], keys: &[&str]) -> Option<Self> {
        let mut request = Self::default();
        let mut opening = Vec::new();
        if !steps.is_empty() {
            request.steps = request.parts(steps, &mut opening, Step::of, Step::set)?;
        }
        let parts = request.parts(keys, &mut opening, |_given| (), |_part, _key, _value| None)?;
        request.opening = parse(operation, &OPEN, &opening).ok()?;
        (parts.len() == 1).then_some(request)
    }

    /// The request of `args`; `None` when an argument is bad.
    fn of(args: &[&str]) -> Option<Self> {
        let mut request = Self::default();
        let mut opening = Vec::new();
        let edits = match args.iter().position(|&arg| arg == "edit") {
            Some(at) => {
                let (before, after) = args.split_at(at);
                (!before.is_empty()).then_some(())?;
                request.steps = request.parts(before, &mut opening, Step::of, Step::set)?;
                after.get(1..)?
            }
            None => args,
        };
        request.edits = request.parts(edits, &mut opening, |_given| Edit::default(), Edit::set)?;
        request.opening = parse("edit_text", &OPEN, &opening).ok()?;
        Some(request)
    }

    /// The parts `args` gives, split at each `then`, each begun by `blank` of its arguments and given its keys by `set`;
    /// the case's keys go to the request and those of an open to `opening`. `None` when an argument is bad.
    fn parts<'args, Part>(
        &mut self,
        args: &[&'args str],
        opening: &mut Vec<&'args str>,
        blank: impl Fn(&[&str]) -> Part,
        set: impl Fn(&mut Part, &str, Option<&str>) -> Option<()>,
    ) -> Option<Vec<Part>> {
        let mut parts = Vec::new();
        for given in args.split(|&arg| arg == "then") {
            let mut part = blank(given);
            let mut own = Vec::new();
            for &arg in given {
                let (key, value) = arg
                    .split_once('=')
                    .map_or((arg, None), |(name, text)| (name, Some(text)));
                if OPEN.contains(&key) {
                    opening.push(arg);
                } else if self.set(key, value)? {
                    (!self.seen.iter().any(|seen| seen == key)).then_some(())?;
                    self.seen.push(String::from(key));
                } else {
                    (!own.contains(&key)).then_some(())?;
                    own.push(key);
                    set(&mut part, key, value)?;
                }
            }
            parts.push(part);
        }
        Some(parts)
    }

    /// Whether `key` is one of the case rather than of a draw or edit, then taken with its `value`; `None` when that is
    /// bad.
    fn set(&mut self, key: &str, given: Option<&str>) -> Option<bool> {
        let Some(value) = given else {
            match key {
                "reading_order" => self.reading_order = true,
                "redact" => self.redact = true,
                _ => return Some(false),
            }
            return Some(true);
        };
        match key {
            "at" => self.at = String::from(value),
            "except" => {
                self.except = value
                    .split(';')
                    .map(|item| redact::places(item).map(|place| Area::of(&place)))
                    .collect::<Option<_>>()?;
            }
            "find" => self.find.query = unescaped(value)?,
            "fit" => self.fit = Some(integer(value)?),
            "index" => self.index = Some(integer(value)?),
            "page_count" => self.pages = Some(integer(value)?),
            "page_height" => self.page.height = Some(crate::decimal(value)?),
            "page_width" => self.page.width = Some(crate::decimal(value)?),
            "read" => {
                matches!(
                    value,
                    "annotations"
                        | "blocks"
                        | "info"
                        | "marked"
                        | "object"
                        | "pixels"
                        | "render"
                        | "search"
                        | "text"
                )
                .then_some(())?;
                self.read = String::from(value);
            }
            "unit" => self.unit = Some(value.parse().ok()?),
            _ => return Some(false),
        }
        Some(true)
    }

    /// Whether the keys go together for a new document, with `blank`, or a PDF.
    pub(crate) fn sound(&self, blank: bool) -> bool {
        let has = |key: &str| self.seen.iter().any(|seen| seen == key);
        let read = self.read.as_str();
        has("at") == (read == "object")
            && has("unit") == (read == "blocks")
            && has("find") == (read == "search")
            && (!has("except") || read == "pixels")
            && (!has("fit") || read == "render")
            && (!has("reading_order") || read == "text")
            && (blank
                || !["page_count", "page_height", "page_width"]
                    .into_iter()
                    .any(has))
            && !(blank && has("index") && !has("page_count"))
            && self.steps.iter().all(Step::sound)
            && self
                .edits
                .iter()
                .all(|edit| !edit.whole || !edit.fonts.is_empty())
    }

    /// `read=`; empty: `ok`.
    pub(crate) fn way(&self) -> &str {
        &self.read
    }
}

/// A marked-content sequence.
struct Sequence {
    /// The codes shown in it.
    codes: Vec<u8>,
    /// ` KEY=value` of each of [`PROPERTIES`] its property list holds.
    properties: String,
    /// Its tag.
    tag: String,
}

/// What a case does to the page before `edit`.
enum Step {
    /// Adds an annotation.
    Annotation(AddAnnotationOptions),
    /// Draws text.
    Draw(Draw),
}

impl Step {
    /// The step `given` begins: an annotation with `annotate=`, else a draw.
    fn of(given: &[&str]) -> Self {
        if given.iter().any(|arg| arg.starts_with("annotate=")) {
            Self::Annotation(AddAnnotationOptions::default())
        } else {
            Self::Draw(Draw::text())
        }
    }

    /// Takes the option `key` with its `value`; `None` when either is bad.
    fn set(&mut self, key: &str, value: Option<&str>) -> Option<()> {
        match (self, key) {
            (&mut Self::Annotation(_), "add") => None,
            (&mut Self::Annotation(ref mut options), "annotate") => {
                annotation::set_adding(options, "add", value)
            }
            (&mut Self::Annotation(ref mut options), _) => {
                annotation::set_adding(options, key, value)
            }
            (&mut Self::Draw(ref mut drawing), _) => drawing.set(key, value),
        }
    }

    /// Whether its keys go together.
    const fn sound(&self) -> bool {
        match *self {
            Self::Annotation(_) => true,
            Self::Draw(ref drawing) => drawing.sound(),
        }
    }
}

/// Opens the PDF at `relative`, or makes a new document of `page_count=` pages for `-`, makes `request`'s steps on its
/// page and, for a new document or after a step, saves and opens it again.
///
/// Without rendering a draw must fail `CapabilityMissing` and leaves the page as it was.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure if a draw does not fail so without rendering.
pub(crate) fn begun(relative: &str, request: &Request) -> Result<Document, Failure> {
    let blank = relative == "-";
    let document = if blank {
        let policy = request
            .opening
            .policy
            .as_ref()
            .map(ResourcePolicy::new)
            .transpose()?;
        let created = Document::create(policy.as_ref(), &CreateOptions::default())?;
        for _ in 0..request.pages.unwrap_or(1) {
            drop(created.insert_blank_page(&request.page)?);
        }
        created
    } else {
        open(&from_bytes(relative)?, &request.opening)?
    };
    let page = paged(&document, request.index.unwrap_or(0))?;
    for step in &request.steps {
        let drawing = match *step {
            Step::Annotation(ref options) => {
                drop(page.add_annotation(None, options)?);
                continue;
            }
            Step::Draw(ref drawing) => drawing,
        };
        let outcome = drawing.on(&document, &page, "");
        if cfg!(feature = "rendering") {
            outcome?;
            continue;
        }
        let error = match outcome {
            Ok(()) => None,
            Err(Failure::Pdf(error)) => Some(error),
            Err(failure @ Failure::Case(_)) => return Err(failure),
        };
        drop(render::without_rendering("the draw", error, "").map_err(Failure::Case)?);
    }
    if !blank && request.steps.is_empty() {
        return Ok(document);
    }
    let bytes = save_bytes(&document, &SaveOptions::default(), None)?;
    Ok(reopen(bytes, &request.opening)?)
}

/// Edits as `args` say the PDF at `relative`, or `-` for a new document of one page, saves both ways, reopens strict
/// and reads.
///
/// Without rendering every case passes when its first edit fails `CapabilityMissing`.
///
/// # Errors
///
/// For a bad argument or expected value, an unreadable file, a failure before or after the edits, which no case
/// expects, or a case failure, or, without rendering, a text edited or failing otherwise; the failure of an edit is
/// returned as its code.
pub(crate) fn call(relative: &str, args: &[&str], expected: &str) -> Result<String, String> {
    let request = Request::of(args)
        .filter(|request| request.sound(relative == "-"))
        .ok_or("edit_text: bad arguments")?;
    match edited(relative, &request, expected) {
        Ok(value) => Ok(value),
        Err(Failure::Pdf(error)) => Ok(failed(&error, expected)),
        Err(Failure::Case(why)) => Err(format!("edit_text: {why}")),
    }
}

/// Edits `request`'s edits in order on the document [`begun`] gives and reads as [`shown`], alike after a rewrite and
/// an incremental save.
///
/// # Errors
///
/// The failure of the first edit that fails, or a case failure for one of any other call, as [`Edit::on`] and
/// [`resaved`] give, if the two saves read differently or, without rendering, for a text edited or failing otherwise
/// than `CapabilityMissing`.
fn edited(relative: &str, request: &Request, expected: &str) -> Result<String, Failure> {
    let document = begun(relative, request).map_err(|failure| fault("before the edit", failure))?;
    let index = request.index.unwrap_or(0);
    let page = paged(&document, index).map_err(|error| fault("the page", Failure::Pdf(error)))?;
    if !cfg!(feature = "rendering") {
        let first = request.edits.first().map_or(Ok(()), |edit| {
            // So that the failure must leave the document as it was.
            edit.on(&document, &page, "CapabilityMissing")
        });
        let error = match first {
            Ok(()) => None,
            Err(Failure::Pdf(error)) => Some(error),
            Err(failure @ Failure::Case(_)) => return Err(failure),
        };
        return render::without_rendering("the edit", error, expected).map_err(Failure::Case);
    }
    let before = (request.read == "pixels")
        .then(|| redact::rendered(&document, index))
        .transpose()
        .map_err(|error| fault("the render before the edit", Failure::Pdf(error)))?;
    for edit in &request.edits {
        edit.on(&document, &page, expected)?;
    }
    read_saved(&document, request, before.as_ref(), expected)
}

/// `failure` of the step `way` names, as a case failure, so that no expected code hides it.
pub(crate) fn fault(way: &str, failure: Failure) -> Failure {
    Failure::Case(match failure {
        Failure::Case(why) => format!("{way}: {why}"),
        Failure::Pdf(error) => format!("{way}: {}", failed(&error, "- object=")),
    })
}

/// The options of an incremental save.
pub(crate) fn incremental() -> SaveOptions {
    let mut options = SaveOptions::default();
    options.mode = SaveMode::Incremental;
    options
}

/// Each marked-content sequence of the content of page `index` of `document` and of the forms it draws, in the order
/// begun, as `TAG [CODES]` and its properties, `;`-separated, or `none`.
///
/// # Errors
///
/// As [`Marks::content`].
fn marked(document: &Document, index: u32) -> Result<String, Failure> {
    let page = kid(document, index)?;
    let content = contents(document, entry(page.clone(), "Contents"))?;
    let mut marks = Marks {
        document,
        found: Vec::new(),
        open: Vec::new(),
    };
    marks.content(&content, entry(page, "Resources").as_ref(), 0)?;
    let shown: Vec<String> = marks
        .found
        .iter()
        .map(|sequence| {
            format!(
                "{} [{}]{}",
                sequence.tag,
                hex(&sequence.codes),
                sequence.properties
            )
        })
        .collect();
    Ok(if shown.is_empty() {
        String::from("none")
    } else {
        shown.join(";")
    })
}

/// What `request` reads of `document` saved, alike after a rewrite and an incremental save; its page rendered as
/// `before` before the edits.
///
/// # Errors
///
/// A case failure, as [`resaved`] and [`shown`] give or if the two saves read differently.
pub(crate) fn read_saved(
    document: &Document,
    request: &Request,
    before: Option<&Vec<u8>>,
    expected: &str,
) -> Result<String, Failure> {
    let strict = Case {
        cmaps: request.opening.cmaps.clone(),
        password: request.opening.password.clone(),
        strict: true,
        ..Case::default()
    };
    let read = |save: &SaveOptions, way: &str| {
        resaved(document, save, &strict, |saved| {
            shown(saved, request, before.cloned(), expected)
        })
        .map_err(|failure| fault(way, failure))
    };
    let rewritten = read(&SaveOptions::default(), "after a rewrite")?;
    let updated = read(&incremental(), "after an incremental save")?;
    if updated == rewritten {
        Ok(rewritten)
    } else {
        Err(Failure::Case(format!(
            "'{rewritten}' of a rewrite, '{updated}' of an incremental save"
        )))
    }
}

/// What `read=` of `request` gives of `saved`, its marks applied with `redact`, whose page rendered as `before` before the
/// edits.
///
/// # Errors
///
/// The failure of the first call that fails, or a case failure as the reads give.
fn shown(
    saved: &Document,
    request: &Request,
    before: Option<Vec<u8>>,
    expected: &str,
) -> Result<String, Failure> {
    let index = request.index.unwrap_or(0);
    if request.redact {
        saved.apply_redactions(None, &ApplyRedactionsOptions::default())?;
    }
    match request.read.as_str() {
        "annotations" => redact::annotations(saved, index),
        "blocks" => {
            let mut options = BlocksOptions::default();
            options.unit = request.unit.unwrap_or_default();
            Ok(blocks::blocks(saved, index, options)?)
        }
        "info" => annotation::infos(saved, index),
        "marked" => marked(saved, index),
        "object" => {
            let catalog = object_at(saved, saved.catalog()?)?;
            fonts::values(saved, &catalog, &request.at)
        }
        "pixels" => redact::same(before, saved, index, &request.except, expected),
        "render" => render::shown_at(saved, index, request.fit, expected),
        "search" => {
            let (found, error) = search::hits(saved, &request.find);
            error.map_or_else(|| Ok(search::listed(&found)), |failure| Err(failure.into()))
        }
        "text" => {
            let mut options = TextOptions::default();
            options.reading_order = request.reading_order;
            Ok(untagged(&text::spans(saved, index, options)?))
        }
        _ => Ok(String::from("ok")),
    }
}

/// `spans` with the subset tag of each font but [`OWN`] as `TAG` (ISO 32000-2:2020, 9.9.2).
fn untagged(spans: &str) -> String {
    let mut parts = spans.split('[');
    let mut found = String::from(parts.next().unwrap_or_default());
    for part in parts {
        found.push('[');
        match part.split_once('+') {
            Some((tag, name))
                if tag.len() == 6
                    && tag != OWN
                    && tag.bytes().all(|byte| byte.is_ascii_uppercase()) =>
            {
                found.push_str("TAG+");
                found.push_str(name);
            }
            _ => found.push_str(part),
        }
    }
    found
}
