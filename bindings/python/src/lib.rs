//! Python binding.

#![forbid(unsafe_code)]

extern crate alloc;

/// Core record `$record` from the keyword arguments `$keywords`, each named as its field, which `$key` holds in
/// the field's `$value`; a `TypeError` for a keyword the table lacks. See `record!`.
macro_rules! keywords {
    ($keywords:expr, |$given:ident, $key:ident| $record:ident { $($field:ident: $value:expr),* $(,)? }) => {{
        let $given = Keywords::new($keywords, &[$(stringify!($field)),*])?;
        let mut made = $record::default();
        $({
            let $key = stringify!($field);
            made.$field = $value;
        })*
        made
    }};
}

/// Core record `$record` with the fields the table sets, the rest default. Every option record this binding fills
/// is built here or by `keywords!`, where `tests/test_options.py` holds it to the core's fields.
macro_rules! record {
    ($record:ident { $($field:ident: $value:expr),* $(,)? }) => {{
        let mut made = $record::default();
        $(made.$field = $value;)*
        made
    }};
}

use alloc::sync::Arc;
use core::cell::Cell;
use core::str::FromStr;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use core::{mem, ptr};
use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyOverflowError, PyTypeError, PyValueError};
use pyo3::prelude::{
    Borrowed, Bound, FromPyObjectOwned, Py, PyAny, PyAnyMethods as _, PyBytesMethods as _,
    PyDictMethods, PyErr, PyListMethods as _, PyModule, PyModuleMethods as _, PyRef, PyResult,
    PyTupleMethods as _, Python, pyclass, pyfunction, pymethods, pymodule, wrap_pyfunction,
};
use pyo3::pybacked::PyBackedBytes;
use pyo3::pyclass::{PyTraverseError, PyVisit};
use pyo3::types::{PyBool, PyBytes, PyDict, PyList, PyNone, PyTuple};
use starlightpdf::annotations::{
    AddAnnotationOptions, DeleteAnnotationOptions, SetAnnotationInfoOptions,
};
use starlightpdf::arrange::{
    ImposeOptions, InsertBlankPageOptions, InsertPagesOptions, SplitOptions,
};
use starlightpdf::document::{CreateOptions, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::drawing::{DrawImageOptions, DrawPathOptions, DrawTextOptions, EditTextOptions};
use starlightpdf::edit::{ApplyRedactionsOptions, ReplaceTextOptions, StampOptions};
use starlightpdf::extract::{BlocksOptions, ConvertToOptions, SearchOptions, TextOptions};
use starlightpdf::fonts::AddFontOptions;
use starlightpdf::forms::{DeleteFieldOptions, SetValueOptions};
use starlightpdf::input::{FileSourceOptions, ReadAt, ReadAtSourceOptions};
use starlightpdf::limits::ResourcePolicyOptions;
use starlightpdf::metadata::SetInfoDictionaryOptions;
use starlightpdf::navigation::AddBookmarkOptions;
use starlightpdf::objects::{ObjectOptions, StreamDataOptions};
use starlightpdf::output::{Append, AppendSinkOptions, FileSinkOptions, MemorySinkOptions};
use starlightpdf::page::{
    BoundaryOptions, RotateByOptions, ScaleByOptions, SetBoundaryOptions, SetRotationOptions,
};
use starlightpdf::progress::Progress;
use starlightpdf::rendering::RenderOptions;
use starlightpdf::signatures::{FinalizeSignatureOptions, PrepareSignatureOptions, VerifyOptions};
use starlightpdf::{
    Capability, ErrorCode, Version, annotations, compliance, document, extract, fonts, forms,
    images, input, limits, navigation, objects, output, page, signatures,
};

create_exception!(
    starlightpdf,
    PdfError,
    PyException,
    "Every failure; carries `code`, `number`, `message`, `operation`, `offset`, `object_number` and `io_cause`, `None` when unknown."
);

/// A [`BookmarkInfo`]'s fields.
const BOOKMARK_INFO: &[&str] = &["title", "target", "open", "bold", "italic", "color"];

/// A [`Deviation`]'s fields.
const DEVIATION: &[&str] = &["clause", "message", "object_number", "offset", "page"];

/// A [`FontInfo`]'s fields.
const FONT_INFO: &[&str] = &["base_font", "kind", "embedded", "subset"];

/// An [`InfoDictionary`]'s entries.
const INFO: &[&str] = &[
    "title", "author", "subject", "keywords", "creator", "producer", "created", "modified",
];

/// A [`SignatureInfo`]'s fields.
const SIGNATURE_INFO: &[&str] = &[
    "field",
    "signer",
    "kind",
    "digest",
    "reason",
    "location",
    "contact",
    "signing_time",
    "timestamp_time",
    "certificates",
];

/// A [`Verification`]'s fields.
const VERIFICATION: &[&str] = &["intact", "trusted", "changes", "revocation"];

/// Bytes a [`Reader`] asks for at least and keeps at once, so the core's many small reads seldom call into Python.
const WINDOW: usize = 0x4000;

/// Windows a [`Reader`] keeps.
const WINDOWS: usize = 32;

thread_local! {
    /// What a [`Reader`] raised on this thread, for the call it was in; a non-`Exception` one is never replaced.
    static RAISED: Cell<Option<PyErr>> = const { Cell::new(None) };
}

/// An annotation on a page.
#[pyclass(frozen, module = "starlightpdf")]
struct Annotation {
    /// Its document, kept.
    _document: Py<Document>,
    /// The annotation.
    annotation: annotations::Annotation,
}

#[pymethods]
impl Annotation {
    /// Removes the annotation and its popup from the page; a popup or a form field's widget fails `InvalidArgument`.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`annotations::Annotation::delete`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    fn delete(&self, py: Python<'_>) -> PyResult<()> {
        py.detach(|| self.annotation.delete(&DeleteAnnotationOptions::default()))
            .into_py_result()
    }

    /// Its properties.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`annotations::Annotation::info`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[getter]
    fn info(&self, py: Python<'_>) -> PyResult<AnnotationInfo> {
        let found = py.detach(|| self.annotation.info()).into_py_result()?;
        Ok(AnnotationInfo {
            author: found.author,
            color: found.color,
            contents: found.contents,
            height: found.height,
            icon: found.icon,
            kind: found.kind.name(),
            line_ending: found.line_ending.name(),
            modified: found.modified,
            name: found.name,
            opacity: found.opacity,
            path: found.path,
            popup: found.popup,
            quads: found.quads,
            target: found.target,
            width: found.width,
            x: found.x,
            y: found.y,
        })
    }

    /// Sets the properties given; `None` keeps one.
    ///
    /// # Errors
    ///
    /// A `TypeError` for an unknown keyword or a value of the wrong type; else a `PdfError` from [`annotations::Annotation::set_info`]: [`ErrorCode::NotImplemented`] for a `javascript:` target, [`ErrorCode::InvalidArgument`] for a property the kind does not take or one not valid, [`ErrorCode::Unsupported`] for `color`, `opacity`, `width` or `height` of a kind it cannot add that has an appearance, [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    #[pyo3(signature = (**keywords))]
    fn set_info(&self, py: Python<'_>, keywords: Option<Bound<'_, PyDict>>) -> PyResult<()> {
        let options = keywords!(keywords, |given, key| SetAnnotationInfoOptions {
            author: given.get(key, None)?,
            color: given.get(key, None)?,
            contents: given.get(key, None)?,
            height: given.get(key, None)?,
            opacity: given.get(key, None)?,
            target: given.get(key, None)?,
            width: given.get(key, None)?,
            x: given.get(key, None)?,
            y: given.get(key, None)?,
        });
        py.detach(|| self.annotation.set_info(&options))
            .into_py_result()
    }
}

/// An annotation's properties, its place in points from the top-left.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(PartialEq)]
struct AnnotationInfo {
    /// The author.
    #[pyo3(get)]
    author: String,
    /// A redaction mark's interior colour, else the colour; empty for none.
    #[pyo3(get)]
    color: String,
    /// The note or text.
    #[pyo3(get)]
    contents: String,
    /// The height.
    #[pyo3(get)]
    height: f64,
    /// A note's icon.
    #[pyo3(get)]
    icon: String,
    /// The kind, such as `"Redact"`.
    #[pyo3(get)]
    kind: &'static str,
    /// At a line's end point.
    #[pyo3(get)]
    line_ending: &'static str,
    /// When it last changed, a date; empty for unknown.
    #[pyo3(get)]
    modified: String,
    /// File name of attached data.
    #[pyo3(get)]
    name: String,
    /// The opacity.
    #[pyo3(get)]
    opacity: f64,
    /// SVG path data of a line, polygon, polyline or ink.
    #[pyo3(get)]
    path: String,
    /// Has a popup.
    #[pyo3(get)]
    popup: bool,
    /// Eight numbers per quadrilateral.
    #[pyo3(get)]
    quads: Vec<f64>,
    /// A link's target.
    #[pyo3(get)]
    target: String,
    /// The width.
    #[pyo3(get)]
    width: f64,
    /// The left edge.
    #[pyo3(get)]
    x: f64,
    /// The top edge.
    #[pyo3(get)]
    y: f64,
}

#[pymethods]
impl AnnotationInfo {
    /// `AnnotationInfo(kind=..., ...)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(
            slf,
            "AnnotationInfo",
            &[
                "kind",
                "x",
                "y",
                "width",
                "height",
                "quads",
                "path",
                "line_ending",
                "icon",
                "popup",
                "target",
                "name",
                "color",
                "opacity",
                "author",
                "contents",
                "modified",
            ],
        )
    }
}

/// A page's annotations, iterated, and their document.
#[pyclass(frozen, module = "starlightpdf")]
struct Annotations(annotations::Annotations, Py<Document>);

#[pymethods]
impl Annotations {
    /// Itself.
    const fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// The next annotation.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`annotations::Annotations::next`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Annotation>> {
        py.detach(|| self.0.next())
            .map(|found| {
                found.map(|each| Annotation {
                    _document: self.1.clone_ref(py),
                    annotation: each,
                })
            })
            .into_py_result()
    }
}

/// A block's text and place in points from the top-left.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(PartialEq)]
struct Block {
    /// Heading level, 0 for none.
    #[pyo3(get)]
    heading: u8,
    /// The height.
    #[pyo3(get)]
    height: f64,
    /// The text.
    #[pyo3(get)]
    text: String,
    /// The width.
    #[pyo3(get)]
    width: f64,
    /// The left edge.
    #[pyo3(get)]
    x: f64,
    /// The top edge.
    #[pyo3(get)]
    y: f64,
}

#[pymethods]
impl Block {
    /// `Block(text=..., ...)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(
            slf,
            "Block",
            &["text", "x", "y", "width", "height", "heading"],
        )
    }
}

/// A page's blocks, iterated.
#[pyclass(frozen, module = "starlightpdf")]
struct Blocks(extract::Blocks);

#[pymethods]
impl Blocks {
    /// Itself.
    const fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// The next block.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`extract::Blocks::next`]: [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Block>> {
        py.detach(|| self.0.next())
            .map(|found| {
                found.map(|block| Block {
                    heading: block.heading,
                    height: block.height,
                    text: block.text,
                    width: block.width,
                    x: block.x,
                    y: block.y,
                })
            })
            .into_py_result()
    }
}

/// A bookmark (outline item), and its document.
#[pyclass(frozen, module = "starlightpdf")]
struct Bookmark(navigation::Bookmark, Py<Document>);

#[pymethods]
impl Bookmark {
    /// The nested bookmarks.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`navigation::Bookmark::children`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    #[getter]
    fn children(&self, py: Python<'_>) -> PyResult<Bookmarks> {
        py.detach(|| self.0.children())
            .map(|found| Bookmarks(found, self.1.clone_ref(py)))
            .into_py_result()
    }

    /// Its title, target, open state, style and colour.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`navigation::Bookmark::info`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    #[getter]
    fn info(&self, py: Python<'_>) -> PyResult<BookmarkInfo> {
        let found = py.detach(|| self.0.info()).into_py_result()?;
        Ok(BookmarkInfo {
            bold: found.bold,
            color: found.color,
            italic: found.italic,
            open: found.open,
            target: found.target,
            title: found.title,
        })
    }
}

/// A bookmark's title, target, open state, style and colour.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(Eq, PartialEq)]
struct BookmarkInfo {
    /// Bold title.
    #[pyo3(get)]
    bold: bool,
    /// The title's colour; empty for none.
    #[pyo3(get)]
    color: String,
    /// Italic title.
    #[pyo3(get)]
    italic: bool,
    /// Children shown.
    #[pyo3(get)]
    open: bool,
    /// Where it goes, a target; empty for nowhere.
    #[pyo3(get)]
    target: String,
    /// The title.
    #[pyo3(get)]
    title: String,
}

#[pymethods]
impl BookmarkInfo {
    /// The hash of its fields.
    ///
    /// # Errors
    ///
    /// When getting or hashing a field raises.
    fn __hash__(slf: &Bound<'_, Self>) -> PyResult<isize> {
        hashed(slf, BOOKMARK_INFO)
    }

    /// `BookmarkInfo(title=..., ...)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "BookmarkInfo", BOOKMARK_INFO)
    }
}

/// Bookmarks at one level, iterated, and their document.
#[pyclass(frozen, module = "starlightpdf")]
struct Bookmarks(navigation::Bookmarks, Py<Document>);

#[pymethods]
impl Bookmarks {
    /// Itself.
    const fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// The next bookmark.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`navigation::Bookmarks::next`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Bookmark>> {
        py.detach(|| self.0.next())
            .map(|found| found.map(|each| Bookmark(each, self.1.clone_ref(py))))
            .into_py_result()
    }
}

/// A caller's `bytes`.
struct Bytes(PyBackedBytes);

impl ReadAt for Bytes {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let rest = usize::try_from(offset)
            .ok()
            .and_then(|start| self.0.get(start..))
            .unwrap_or_default();
        let count = rest.len().min(buffer.len());
        buffer
            .iter_mut()
            .zip(rest)
            .for_each(|(byte, source)| *byte = *source);
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.0.len()).map_err(io::Error::other)
    }
}

/// A caller's callable, and what it raised.
struct Callback {
    /// The callable.
    callable: Py<PyAny>,
    /// What it raised, for the operation that called it to raise instead.
    raised: Mutex<Option<PyErr>>,
}

impl Callback {
    /// Keeps `error` for [`Self::take`].
    fn keep(&self, error: PyErr) {
        *self.raised.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
    }

    /// A callback over `callable`.
    const fn new(callable: Py<PyAny>) -> Self {
        Self {
            callable,
            raised: Mutex::new(None),
        }
    }

    /// Takes what it raised.
    fn take(&self) -> Option<PyErr> {
        self.raised
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

impl Append for Callback {
    fn append(&self, bytes: &[u8]) -> io::Result<()> {
        Python::attach(|py| {
            self.callable
                .call1(py, (PyBytes::new(py, bytes),))
                .map(drop)
        })
        .map_err(|error| {
            self.keep(error);
            io::Error::other("the callable raised")
        })
    }
}

impl Progress for Callback {
    /// Goes on only when the callable returns `True`, as in JavaScript.
    fn update(&self, done: u64, total: u64) -> bool {
        Python::attach(|py| {
            self.callable
                .call1(py, (done, total))
                .map(|answer| answer.is(PyBool::new(py, true).as_any()))
        })
        .unwrap_or_else(|error| {
            self.keep(error);
            false
        })
    }
}

/// A deviation from a standard.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(Eq, PartialEq)]
struct Deviation {
    /// Standard and clause, e.g. `ISO 32000-2:2020, 7.5.4`.
    #[pyo3(get)]
    clause: String,
    /// What deviates.
    #[pyo3(get)]
    message: String,
    /// The object number, when known.
    #[pyo3(get)]
    object_number: Option<u32>,
    /// The byte offset in the source, when known.
    #[pyo3(get)]
    offset: Option<u64>,
    /// The page index, when known.
    #[pyo3(get)]
    page: Option<u32>,
}

#[pymethods]
impl Deviation {
    /// The hash of its fields.
    ///
    /// # Errors
    ///
    /// When getting or hashing a field raises.
    fn __hash__(slf: &Bound<'_, Self>) -> PyResult<isize> {
        hashed(slf, DEVIATION)
    }

    /// `Deviation(clause=..., ...)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "Deviation", DEVIATION)
    }
}

/// Deviations, iterated.
#[pyclass(frozen, module = "starlightpdf")]
struct Deviations(compliance::Deviations);

#[pymethods]
impl Deviations {
    /// Itself.
    const fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// The next deviation.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`compliance::Deviations::next`]: [`ErrorCode::DocumentClosed`].
    fn __next__(&self) -> PyResult<Option<Deviation>> {
        self.0
            .next()
            .map(|found| {
                found.map(|deviation| Deviation {
                    clause: deviation.clause,
                    message: deviation.message,
                    object_number: deviation.object_number,
                    offset: deviation.offset,
                    page: deviation.page,
                })
            })
            .into_py_result()
    }
}

/// An open PDF.
#[pyclass(frozen, module = "starlightpdf")]
struct Document {
    /// The open document.
    inner: document::Document,
    /// The sources and documents the core reads besides `source`, for the cycle collector.
    kept: Mutex<Vec<Py<PyAny>>>,
    /// The source `open` was given, for the cycle collector.
    source: Option<Py<Source>>,
}

#[pymethods]
impl Document {
    /// Itself, for `with`.
    const fn __enter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// Closes the document at the end of `with`; suppresses no exception.
    ///
    /// # Errors
    ///
    /// None, as [`Self::close`].
    #[pyo3(signature = (kind, value, traceback, /))]
    fn __exit__(
        &self,
        py: Python<'_>,
        kind: &Bound<'_, PyAny>,
        value: &Bound<'_, PyAny>,
        traceback: &Bound<'_, PyAny>,
    ) -> PyResult<()> {
        let _: [&Bound<'_, PyAny>; 3] = [kind, value, traceback];
        self.close(py)
    }

    /// Adds a bookmark under `parent`, or at the top level.
    ///
    /// # Errors
    ///
    /// A `TypeError` for an unknown keyword or a value of the wrong type; else a `PdfError` from [`document::Document::add_bookmark`]: [`ErrorCode::InvalidArgument`] for a colour, `index` or target not valid, also for an integer out of range, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    #[pyo3(signature = (parent = None, **keywords))]
    fn add_bookmark(
        slf: &Bound<'_, Self>,
        py: Python<'_>,
        parent: Option<&Bookmark>,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<Bookmark> {
        let options = keywords!(keywords, |given, key| AddBookmarkOptions {
            bold: given.get(key, false)?,
            color: given.get(key, String::new())?,
            index: given.integer(key, "Document.add_bookmark")?,
            italic: given.get(key, false)?,
            open: given.get(key, false)?,
            target: given.get(key, String::new())?,
            title: given.get(key, String::new())?,
        });
        let document = &slf.get().inner;
        py.detach(|| document.add_bookmark(parent.map(|each| &each.0), &options))
            .map(|found| Bookmark(found, slf.clone().unbind()))
            .into_py_result()
    }

    /// Embeds the TrueType or OpenType font `source` for `Page.draw_text`; only the glyphs used unless `whole`.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`document::Document::add_font`]: [`ErrorCode::InvalidArgument`] for another font of an added one's name, [`ErrorCode::Unsupported`] for a font of another format or that forbids embedding, [`ErrorCode::CapabilityMissing`] without rendering built in, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    #[pyo3(signature = (source, *, whole = false))]
    fn add_font(
        slf: &Bound<'_, Self>,
        py: Python<'_>,
        source: &Bound<'_, Source>,
        whole: bool,
    ) -> PyResult<Font> {
        let options = record!(AddFontOptions { whole: whole });
        let document = &slf.get().inner;
        let font = &source.get().0;
        py.detach(|| document.add_font(font, &options))
            .map(|found| Font {
                _document: slf.clone().unbind(),
                font: found,
            })
            .into_py_result()
    }

    /// Removes the content under redaction marks, then the marks; `pages` `None` all, empty none;
    /// `progress(done, total)` returns `True` to go on; anything else cancels.
    ///
    /// # Errors
    ///
    /// The exception `progress` raised; a `TypeError` unless `pages` is a sequence of integers; else a `PdfError` from [`document::Document::apply_redactions`]: [`ErrorCode::InvalidArgument`] for a page out of range or past the last, [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`] when `progress` returns other than `True`, [`ErrorCode::CapabilityMissing`] without rendering built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`] for what cannot be removed.
    #[pyo3(signature = (progress = None, *, pages = None))]
    fn apply_redactions(
        &self,
        py: Python<'_>,
        progress: Option<Py<PyAny>>,
        pages: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        let options = record!(ApplyRedactionsOptions {
            pages: pages
                .map(|given| wholes(given, "Document.apply_redactions", "pages"))
                .transpose()?,
        });
        let callback = progress.map(Callback::new);
        let result = py.detach(|| {
            self.inner.apply_redactions(
                callback.as_ref().map::<&dyn Progress, _>(|each| each),
                &options,
            )
        });
        checked(result, &[callback.as_ref()])
    }

    /// The top-level bookmarks.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`document::Document::bookmarks`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    #[getter]
    fn bookmarks(slf: &Bound<'_, Self>, py: Python<'_>) -> PyResult<Bookmarks> {
        let document = &slf.get().inner;
        py.detach(|| document.bookmarks())
            .map(|found| Bookmarks(found, slf.clone().unbind()))
            .into_py_result()
    }

    /// The catalog's id.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`document::Document::catalog`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[getter]
    fn catalog(&self, py: Python<'_>) -> PyResult<ObjectId> {
        py.detach(|| self.inner.catalog())
            .map(ObjectId)
            .into_py_result()
    }

    /// Drops what it keeps, for the cycle collector.
    #[pyo3(name = "__clear__")]
    fn clear(&self) {
        let dropped = mem::take(&mut *self.kept.lock().unwrap_or_else(PoisonError::into_inner));
        drop(dropped);
    }

    /// Closes the document: later calls on it and its pages fail `DocumentClosed`.
    ///
    /// # Errors
    ///
    /// None: [`document::Document::close`] never fails.
    fn close(&self, py: Python<'_>) -> PyResult<()> {
        py.detach(|| self.inner.close(&document::CloseOptions::default()))
            .into_py_result()
    }

    /// Writes the document as `format` to `sink`; `pages` `None` all, empty none, else those in order;
    /// `progress(done, total)` returns `True` to go on; anything else cancels.
    ///
    /// # Errors
    ///
    /// The exception `progress` or `sink`'s callable raised; a `TypeError` for an unknown keyword or a value of the wrong type; a `ValueError` for an unknown name; else a `PdfError` from [`document::Document::convert_to`]: [`ErrorCode::InvalidArgument`] for a page out of range or past the last, [`ErrorCode::NotImplemented`] for `Docx`, `Json`, `Xlsx` and `Xml`, [`ErrorCode::Cancelled`] when `progress` returns other than `True`, [`ErrorCode::CapabilityMissing`] without conversion built in, [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`] while the sink is in use, [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    #[pyo3(signature = (sink, progress = None, **keywords))]
    fn convert_to(
        &self,
        py: Python<'_>,
        sink: &Sink,
        progress: Option<Py<PyAny>>,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        /// The operation.
        const CONVERT_TO: &str = "Document.convert_to";
        let options = keywords!(keywords, |given, key| ConvertToOptions {
            format: value(&given.get(key, String::from("Text"))?)?,
            pages: given
                .get::<Option<Bound<'_, PyAny>>>(key, None)?
                .map(|listed| wholes(&listed, CONVERT_TO, key))
                .transpose()?,
        });
        let callback = progress.map(Callback::new);
        let _in_use = taken(sink, CONVERT_TO)?;
        let (target, raising) = target(py, sink)?;
        let result = py.detach(|| {
            self.inner.convert_to(
                &target,
                callback.as_ref().map::<&dyn Progress, _>(|each| each),
                &options,
            )
        });
        checked(result, &[callback.as_ref(), raising.as_deref()])
    }

    /// An empty document; `version` is `(major, minor)`, `None` 2.0; `cmaps` as `open`'s.
    ///
    /// # Errors
    ///
    /// A `TypeError` unless `version` is a tuple of two integers, `cmap_names` a sequence of strings and `cmaps` of
    /// sources; a `PdfError` [`ErrorCode::InvalidArgument`] for a version other than 1.0 to 1.7 or 2.0 or for
    /// `cmap_names` and `cmaps` of different lengths.
    #[staticmethod]
    #[pyo3(signature = (policy = None, *, version = None, cmap_names = Vec::new(), cmaps = Vec::new()))]
    fn create(
        py: Python<'_>,
        policy: Option<&ResourcePolicy>,
        version: Option<&Bound<'_, PyAny>>,
        cmap_names: Vec<String>,
        cmaps: Vec<Bound<'_, Source>>,
    ) -> PyResult<Self> {
        let options = record!(CreateOptions {
            cmap_names: cmap_names,
            cmaps: cmaps.iter().map(|each| each.get().0.clone()).collect(),
            version: version
                .map(|given| to_version(given, "Document.create"))
                .transpose()?,
        });
        py.detach(|| document::Document::create(policy.map(|given| &given.0), &options))
            .map(|document| Self {
                inner: document,
                kept: Mutex::new(
                    cmaps
                        .into_iter()
                        .map(|each| each.into_any().unbind())
                        .collect(),
                ),
                source: None,
            })
            .into_py_result()
    }

    /// The number of warnings beyond the policy's limit, not kept.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`document::Document::dropped_warnings`]: [`ErrorCode::DocumentClosed`].
    #[getter]
    fn dropped_warnings(&self, py: Python<'_>) -> PyResult<u64> {
        py.detach(|| self.inner.dropped_warnings()).into_py_result()
    }

    /// How the document is protected.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`document::Document::encryption`]: [`ErrorCode::DocumentClosed`].
    #[getter]
    fn encryption(&self, py: Python<'_>) -> PyResult<Encryption> {
        let found = py.detach(|| self.inner.encryption()).into_py_result()?;
        Ok(Encryption {
            certificate: found.certificate,
            cipher: found.cipher.name(),
            restrictions: found
                .restrictions
                .iter()
                .map(|&permission| permission.name())
                .collect(),
        })
    }

    /// The terminal form fields, in field tree order.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`document::Document::fields`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`].
    #[getter]
    fn fields(slf: &Bound<'_, Self>, py: Python<'_>) -> PyResult<Fields> {
        let document = &slf.get().inner;
        py.detach(|| document.fields())
            .map(|found| Fields(found, slf.clone().unbind()))
            .into_py_result()
    }

    /// Whether the document differs from its source: an edit, or made by `create` or `split`.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`document::Document::has_changes`]: [`ErrorCode::DocumentClosed`].
    #[getter]
    fn has_changes(&self, py: Python<'_>) -> PyResult<bool> {
        py.detach(|| self.inner.has_changes()).into_py_result()
    }

    /// A new document whose sheets hold the pages, `columns` × `rows` a sheet; `progress(done, total)` returns
    /// `True` to go on; anything else cancels. After this document's next edit, it fails `StaleHandle`.
    ///
    /// # Errors
    ///
    /// The exception `progress` raised; a `TypeError` for an unknown keyword or a value of the wrong type; a `ValueError` for an unknown name; else a `PdfError` from [`document::Document::impose`]: [`ErrorCode::InvalidArgument`], also for an integer out of range, [`ErrorCode::NotImplemented`] for `kind` other than `"NUp"`, [`ErrorCode::Cancelled`] when `progress` returns other than `True`, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::LossRefused`] unless `allow_loss`, [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (progress = None, **keywords))]
    fn impose(
        slf: &Bound<'_, Self>,
        py: Python<'_>,
        progress: Option<Py<PyAny>>,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<Self> {
        /// The operation.
        const IMPOSE: &str = "Document.impose";
        let options = keywords!(keywords, |given, key| ImposeOptions {
            allow_loss: given.get(key, false)?,
            columns: given.integer(key, IMPOSE)?,
            kind: value(&given.get(key, String::from("NUp"))?)?,
            margin: given.get(key, 0.0_f64)?,
            rows: given.integer(key, IMPOSE)?,
            sheet_height: given.get(key, None)?,
            sheet_width: given.get(key, None)?,
        });
        let callback = progress.map(Callback::new);
        let document = &slf.get().inner;
        let result = py.detach(|| {
            document.impose(
                callback.as_ref().map::<&dyn Progress, _>(|each| each),
                &options,
            )
        });
        checked(result, &[callback.as_ref()]).map(|found| Self {
            inner: found,
            kept: Mutex::new(vec![slf.clone().into_any().unbind()]),
            source: None,
        })
    }

    /// The document information dictionary.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`document::Document::info_dictionary`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[getter]
    fn info_dictionary(&self, py: Python<'_>) -> PyResult<InfoDictionary> {
        py.detach(|| self.inner.info_dictionary())
            .map(|found| InfoDictionary {
                author: found.author,
                created: found.created,
                creator: found.creator,
                keywords: found.keywords,
                modified: found.modified,
                producer: found.producer,
                subject: found.subject,
                title: found.title,
            })
            .into_py_result()
    }

    /// Inserts a page of `width` by `height` points, `None` A4, at `index`, `None` the end.
    ///
    /// # Errors
    ///
    /// A `TypeError` unless `index` is an integer; else a `PdfError` from [`document::Document::insert_blank_page`]: [`ErrorCode::InvalidArgument`] for a side not positive or an `index` past the end or out of range, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (*, width = None, height = None, index = None))]
    fn insert_blank_page(
        slf: &Bound<'_, Self>,
        py: Python<'_>,
        width: Option<f64>,
        height: Option<f64>,
        index: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Page> {
        let options = record!(InsertBlankPageOptions {
            height: height,
            index: maybe_whole(index, "Document.insert_blank_page", "index")?,
            width: width,
        });
        let document = &slf.get().inner;
        py.detach(|| document.insert_blank_page(&options))
            .map(|found| Page(found, slf.clone().unbind()))
            .into_py_result()
    }

    /// Inserts `source`'s `pages`, `None` all, in their order, at `index`, `None` the end; `source` may be this
    /// document.
    ///
    /// # Errors
    ///
    /// A `TypeError` unless `index` is an integer and `pages` a sequence of integers; else a `PdfError` from [`document::Document::insert_pages`]: [`ErrorCode::InvalidArgument`] for a page or `index` past the end or out of range, [`ErrorCode::LossRefused`] unless `allow_loss`, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (source, /, *, pages = None, index = None, allow_loss = false))]
    fn insert_pages(
        &self,
        py: Python<'_>,
        source: &Bound<'_, Self>,
        pages: Option<&Bound<'_, PyAny>>,
        index: Option<&Bound<'_, PyAny>>,
        allow_loss: bool,
    ) -> PyResult<()> {
        /// The operation.
        const INSERT: &str = "Document.insert_pages";
        let options = record!(InsertPagesOptions {
            allow_loss: allow_loss,
            index: maybe_whole(index, INSERT, "index")?,
            pages: pages
                .map(|given| wholes(given, INSERT, "pages"))
                .transpose()?,
        });
        let from = source.get();
        let result = py.detach(|| self.inner.insert_pages(&from.inner, &options));
        if !ptr::eq(self, from) {
            self.kept
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(source.clone().into_any().unbind());
        }
        result.into_py_result()
    }

    /// The object `object_id` as PDF syntax; a stream's dictionary only.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`document::Document::object`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (object_id, /))]
    fn object(&self, py: Python<'_>, object_id: &ObjectId) -> PyResult<String> {
        let options = record!(ObjectOptions { id: object_id.0 });
        py.detach(|| self.inner.object(&options)).into_py_result()
    }

    /// Opens `source`; `cmaps` are predefined `CMap` files, named by `cmap_names`, one each.
    ///
    /// # Errors
    ///
    /// A `TypeError` unless `cmap_names` is a sequence of strings and `cmaps` of sources; else a `PdfError` from
    /// [`document::Document::open`]: [`ErrorCode::InvalidArgument`] for `cmap_names` and `cmaps` of different
    /// lengths, [`ErrorCode::BudgetExceeded`], [`ErrorCode::InvalidHeader`], [`ErrorCode::InvalidPassword`],
    /// [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`].
    #[staticmethod]
    #[pyo3(signature = (source, policy = None, *, strict = false, password = "", cmap_names = Vec::new(), cmaps = Vec::new()))]
    fn open(
        py: Python<'_>,
        source: &Bound<'_, Source>,
        policy: Option<&ResourcePolicy>,
        strict: bool,
        password: &str,
        cmap_names: Vec<String>,
        cmaps: Vec<Bound<'_, Source>>,
    ) -> PyResult<Self> {
        let options = record!(OpenOptions {
            cmap_names: cmap_names,
            cmaps: cmaps.iter().map(|each| each.get().0.clone()).collect(),
            password: password.to_owned(),
            strict: strict,
        });
        let core = &source.get().0;
        py.detach(|| document::Document::open(core, policy.map(|given| &given.0), &options))
            .map(|document| Self {
                inner: document,
                kept: Mutex::new(
                    cmaps
                        .into_iter()
                        .map(|each| each.into_any().unbind())
                        .collect(),
                ),
                source: Some(source.clone().unbind()),
            })
            .into_py_result()
    }

    /// The page at `index`, from 0.
    ///
    /// # Errors
    ///
    /// A `TypeError` unless `index` is an integer; else a `PdfError` from [`document::Document::page`]: [`ErrorCode::InvalidArgument`], also for `index` out of range, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (*, index))]
    fn page(slf: &Bound<'_, Self>, py: Python<'_>, index: &Bound<'_, PyAny>) -> PyResult<Page> {
        let at = whole(index, "Document.page", "index")?;
        let document = &slf.get().inner;
        py.detach(|| page_at(document, at))
            .map(|found| Page(found, slf.clone().unbind()))
            .into_py_result()
    }

    /// The number of pages.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`document::Document::page_count`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[getter]
    fn page_count(&self, py: Python<'_>) -> PyResult<u32> {
        py.detach(|| self.inner.page_count()).into_py_result()
    }

    /// The pages, iterated as a list is.
    #[getter]
    fn pages(slf: &Bound<'_, Self>) -> Pages {
        Pages(AtomicU32::new(0), slf.clone().unbind())
    }

    /// Saves incrementally to `sink`, a file, with room for a signature, for the caller to sign;
    /// `progress(done, total)` returns `True` to go on; anything else cancels.
    ///
    /// # Errors
    ///
    /// The exception `progress` or `sink`'s callable raised; a `TypeError` for an unknown keyword or a value of the wrong type; a `ValueError` for an unknown name; else a `PdfError` from [`document::Document::prepare_signature`]: [`ErrorCode::NotSeekable`] for a sink that is no file, [`ErrorCode::NotImplemented`] for `kind` `"DocumentTimestamp"`, [`ErrorCode::InvalidArgument`] for `digest` `"Sha1"`, `certificates` empty or not DER certificates, a `field` not an unsigned terminal signature field or certifying a document with a signature, [`ErrorCode::Unsupported`] for a signer key not RSA or ECDSA on P-256 or P-384, [`ErrorCode::Cancelled`] when `progress` returns other than `True`, [`ErrorCode::CapabilityMissing`] without signing built in, [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`] while the sink is in use, [`ErrorCode::DocumentClosed`], [`ErrorCode::IncrementalRefused`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    #[pyo3(signature = (sink, progress = None, **keywords))]
    fn prepare_signature(
        &self,
        py: Python<'_>,
        sink: &Sink,
        progress: Option<Py<PyAny>>,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<PendingSignature> {
        /// The operation.
        const PREPARE: &str = "Document.prepare_signature";
        let options = keywords!(keywords, |given, key| PrepareSignatureOptions {
            certificates: given.get(key, Vec::new())?,
            contact: given.get(key, String::new())?,
            digest: value(&given.get(key, String::from("Sha256"))?)?,
            field: given.get(key, String::new())?,
            kind: value(&given.get(key, String::from("Approval"))?)?,
            location: given.get(key, String::new())?,
            reason: given.get(key, String::new())?,
        });
        let callback = progress.map(Callback::new);
        let _in_use = taken(sink, PREPARE)?;
        let (target, raising) = target(py, sink)?;
        let result = py.detach(|| {
            self.inner.prepare_signature(
                &target,
                callback.as_ref().map::<&dyn Progress, _>(|each| each),
                &options,
            )
        });
        checked(result, &[callback.as_ref(), raising.as_deref()]).map(PendingSignature)
    }

    /// Replaces the matches of `query` on `pages`, `None` all, empty none; the count. An incremental save keeps the old
    /// words in the file; only redaction removes them. `progress(done, total)` returns `True` to go on; anything else
    /// cancels.
    ///
    /// # Errors
    ///
    /// The exception `progress` raised; a `TypeError` without `query`, for an unknown keyword or a value of the wrong type; else a `PdfError` from [`document::Document::replace_text`]: [`ErrorCode::InvalidArgument`] for a `query` or page [`Self::search`] refuses or, with a match, a control character, [`ErrorCode::NotImplemented`], with a match, for another font or text not left to right, [`ErrorCode::Unsupported`] for a character the fonts lack or of a script that needs its own shaping engine or text it cannot place again, [`ErrorCode::Cancelled`] when `progress` returns other than `True`, [`ErrorCode::CapabilityMissing`] without rendering built in, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    #[pyo3(signature = (progress = None, *, query, **keywords))]
    fn replace_text(
        &self,
        py: Python<'_>,
        progress: Option<Py<PyAny>>,
        query: String,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<u64> {
        // `keywords` never holds `query`, so the table takes the argument.
        let options = keywords!(keywords, |given, key| ReplaceTextOptions {
            case_sensitive: given.get(key, false)?,
            fallback: given.get(key, Vec::new())?,
            pages: given
                .get::<Option<Bound<'_, PyAny>>>(key, None)?
                .map(|found| wholes(&found, "Document.replace_text", key))
                .transpose()?,
            query: given.get(key, query)?,
            regex: given.get(key, false)?,
            replacement: given.get(key, String::new())?,
            whole_words: given.get(key, false)?,
        });
        let callback = progress.map(Callback::new);
        let result = py.detach(|| {
            self.inner.replace_text(
                callback.as_ref().map::<&dyn Progress, _>(|each| each),
                &options,
            )
        });
        checked(result, &[callback.as_ref()])
    }

    /// Writes the document to `sink`; `progress(done, total)` returns `True` to go on; anything
    /// else cancels.
    ///
    /// A `Rewrite` of the same document with the same options and library version gives the
    /// same bytes on every platform, native or WebAssembly, unless the output is AES-encrypted
    /// (its initialization vectors are random); RC4 output is reproducible.
    ///
    /// # Errors
    ///
    /// The exception `progress` or `sink`'s callable raised; a `TypeError` for an unknown keyword or a value of the wrong type; a `ValueError` for an unknown name; else a `PdfError` from [`document::Document::save`]: [`ErrorCode::InvalidArgument`] for a document without pages, an image quality or resolution out of range or an integer out of range, [`ErrorCode::Cancelled`] when `progress` returns other than `True`, [`ErrorCode::NotImplemented`] for options it does not implement, [`ErrorCode::CapabilityMissing`] for image or font work without rendering built in, [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`] while the sink is in use, [`ErrorCode::DocumentClosed`], [`ErrorCode::IncrementalRefused`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::SignaturesWouldBreak`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (sink, progress = None, **keywords))]
    fn save(
        &self,
        py: Python<'_>,
        sink: &Sink,
        progress: Option<Py<PyAny>>,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<SaveReport> {
        /// The operation.
        const SAVE: &str = "Document.save";
        let options = keywords!(keywords, |given, key| SaveOptions {
            allow_loss: given.get(key, false)?,
            break_signatures: given.get(key, false)?,
            cipher: given
                .get::<Option<String>>(key, None)?
                .map(|cipher| value(&cipher))
                .transpose()?,
            color_space: given
                .get::<Option<String>>(key, None)?
                .map(|space| value(&space))
                .transpose()?,
            image_quality: given.integer(key, SAVE)?,
            image_resolution: given.integer(key, SAVE)?,
            mode: value(&given.get(key, String::from("Rewrite"))?)?,
            optimizations: values(&given.get(key, Vec::new())?)?,
            owner_password: given.get(key, String::new())?,
            recipients: given.get(key, Vec::new())?,
            restrictions: values(&given.get(key, Vec::new())?)?,
            standards: values(&given.get(key, Vec::new())?)?,
            user_password: given.get(key, String::new())?,
            version: given
                .get::<Option<Bound<'_, PyAny>>>(key, None)?
                .map(|found| to_version(&found, SAVE))
                .transpose()?,
        });
        let callback = progress.map(Callback::new);
        let _in_use = taken(sink, SAVE)?;
        let (target, raising) = target(py, sink)?;
        let result = py.detach(|| {
            self.inner.save(
                &target,
                callback.as_ref().map::<&dyn Progress, _>(|each| each),
                &options,
            )
        });
        checked(result, &[callback.as_ref(), raising.as_deref()]).map(|report| SaveReport {
            broken_signatures: report.broken_signatures,
            length: report.length,
        })
    }

    /// The hits of `query` on `pages`, ascending, each once; `None` all, empty none.
    ///
    /// # Errors
    ///
    /// A `TypeError` unless `pages` is a sequence of integers; else a `PdfError` from [`document::Document::search`]: [`ErrorCode::InvalidArgument`] for a `query` empty or past 1,024 bytes, a regular expression that does not parse, compiles past 1 MiB or has more than 32 groups, and a page past the last, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (*, query, case_sensitive = false, pages = None, regex = false, whole_words = false))]
    fn search(
        &self,
        py: Python<'_>,
        query: String,
        case_sensitive: bool,
        pages: Option<&Bound<'_, PyAny>>,
        regex: bool,
        whole_words: bool,
    ) -> PyResult<Hits> {
        let options = record!(SearchOptions {
            case_sensitive: case_sensitive,
            pages: pages
                .map(|given| wholes(given, "Document.search", "pages"))
                .transpose()?,
            query: query,
            regex: regex,
            whole_words: whole_words,
        });
        py.detach(|| self.inner.search(&options))
            .map(Hits)
            .into_py_result()
    }

    /// Sets the entries given; `None` keeps an entry, empty removes it.
    ///
    /// # Errors
    ///
    /// A `TypeError` for an unknown keyword or a value of the wrong type; else a `PdfError` from [`document::Document::set_info_dictionary`]: [`ErrorCode::InvalidArgument`] for a date it cannot read, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (**entries))]
    fn set_info_dictionary(
        &self,
        py: Python<'_>,
        entries: Option<Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        let options = keywords!(entries, |given, key| SetInfoDictionaryOptions {
            author: given.get(key, None)?,
            created: given.get(key, None)?,
            creator: given.get(key, None)?,
            keywords: given.get(key, None)?,
            modified: given.get(key, None)?,
            producer: given.get(key, None)?,
            subject: given.get(key, None)?,
            title: given.get(key, None)?,
        });
        py.detach(|| self.inner.set_info_dictionary(&options))
            .into_py_result()
    }

    /// The signatures: the signed signature fields in field tree order.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`document::Document::signatures`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[getter]
    fn signatures(slf: &Bound<'_, Self>, py: Python<'_>) -> PyResult<Signatures> {
        let document = &slf.get().inner;
        py.detach(|| document.signatures())
            .map(|found| Signatures(found, slf.clone().unbind()))
            .into_py_result()
    }

    /// The parts: `by` `"Pages"`, `count` each, or `"Ranges"`, one from each of `starts`; after
    /// this document's next edit, they and the iterator fail `StaleHandle`.
    ///
    /// # Errors
    ///
    /// A `TypeError` for an unknown keyword or a value of the wrong type; a `ValueError` for an unknown name; else a `PdfError` from [`document::Document::split`]: [`ErrorCode::InvalidArgument`], also for an integer out of range, [`ErrorCode::NotImplemented`] for `by` `"Bookmarks"` or `"Size"`, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::LossRefused`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (**keywords))]
    fn split(
        slf: &Bound<'_, Self>,
        py: Python<'_>,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<Documents> {
        /// The operation.
        const SPLIT: &str = "Document.split";
        let options = keywords!(keywords, |given, key| SplitOptions {
            allow_loss: given.get(key, false)?,
            by: value(&given.get(key, String::from("Pages"))?)?,
            count: given.integer(key, SPLIT)?.unwrap_or(0),
            starts: given
                .get::<Option<Bound<'_, PyAny>>>(key, None)?
                .map(|found| wholes(&found, SPLIT, key))
                .transpose()?
                .unwrap_or_default(),
        });
        let document = &slf.get().inner;
        py.detach(|| document.split(&options))
            .map(|found| Documents(found, slf.clone().unbind()))
            .into_py_result()
    }

    /// Stamps `text` or `image` on `pages`, `None` all, empty none; `{page}`, `{pages}` and `{bates}` in `text` become
    /// numbers; `progress(done, total)` returns `True` to go on; anything else cancels.
    ///
    /// # Errors
    ///
    /// The exception `progress` raised; a `TypeError` for an unknown keyword or a value of the wrong type; a `ValueError` for an unknown name; else a `PdfError` from [`document::Document::stamp`]: [`ErrorCode::InvalidArgument`] for both `text` and `image` or neither, a colour or number not valid, a page past the last or an integer out of range, [`ErrorCode::NotImplemented`] for another font or a gradient, [`ErrorCode::Unsupported`] for a character `WinAnsiEncoding` lacks, [`ErrorCode::Cancelled`] when `progress` returns other than `True`, [`ErrorCode::BudgetExceeded`], [`ErrorCode::CapabilityMissing`] for text without rendering built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`], [`ErrorCode::StaleHandle`].
    #[pyo3(signature = (image = None, progress = None, **keywords))]
    fn stamp(
        &self,
        py: Python<'_>,
        image: Option<&Bound<'_, Source>>,
        progress: Option<Py<PyAny>>,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        /// The operation.
        const STAMP: &str = "Document.stamp";
        let options = keywords!(keywords, |given, key| StampOptions {
            anchor: value(&given.get(key, String::from("Center"))?)?,
            bates_start: given.integer(key, STAMP)?,
            color: given.get(key, String::new())?,
            degrees: given.get(key, 0.0_f64)?,
            font: given.get(key, String::new())?,
            font_size: given.get(key, None)?,
            height: given.get(key, None)?,
            margin: given.get(key, 0.0_f64)?,
            opacity: given.get(key, None)?,
            pages: given
                .get::<Option<Bound<'_, PyAny>>>(key, None)?
                .map(|found| wholes(&found, STAMP, key))
                .transpose()?,
            text: given.get(key, String::new())?,
            under: given.get(key, false)?,
            width: given.get(key, None)?,
        });
        let callback = progress.map(Callback::new);
        let stamped = image.map(|each| &each.get().0);
        let result = py.detach(|| {
            self.inner.stamp(
                stamped,
                callback.as_ref().map::<&dyn Progress, _>(|each| each),
                &options,
            )
        });
        if let Some(source) = image {
            self.kept
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(source.clone().into_any().unbind());
        }
        checked(result, &[callback.as_ref()])
    }

    /// Writes stream `object_id`'s stored bytes to `sink`, or with `decode` its decoded data.
    ///
    /// # Errors
    ///
    /// The exception `sink`'s callable raised; else a `PdfError` from [`document::Document::stream_data`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`] while the sink is in use, [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (sink, object_id, /, *, decode = false))]
    fn stream_data(
        &self,
        py: Python<'_>,
        sink: &Sink,
        object_id: &ObjectId,
        decode: bool,
    ) -> PyResult<()> {
        let options = record!(StreamDataOptions {
            decode: decode,
            id: object_id.0,
        });
        let _in_use = taken(sink, "Document.stream_data")?;
        let (target, raising) = target(py, sink)?;
        checked(
            py.detach(|| self.inner.stream_data(&target, &options)),
            &[raising.as_deref()],
        )
    }

    /// Visits the source `open` was given and what it keeps; pushes hold the GIL, so the lock is free, and were it
    /// not, what it keeps would stay uncollected.
    ///
    /// # Errors
    ///
    /// What a visit gives.
    #[pyo3(name = "__traverse__")]
    fn traverse(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.source)?;
        if let Ok(kept) = self.kept.try_lock() {
            for each in kept.iter() {
                visit.call(each)?;
            }
        }
        Ok(())
    }

    /// The effective version, `(major, minor)`: the header's, or the catalog's when later.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`document::Document::version`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[getter]
    fn version(&self, py: Python<'_>) -> PyResult<(u8, u8)> {
        py.detach(|| self.inner.version())
            .map(|found| (found.major, found.minor))
            .into_py_result()
    }

    /// The warnings kept, at most the policy's limit.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`document::Document::warnings`]: [`ErrorCode::DocumentClosed`].
    #[getter]
    fn warnings(&self, py: Python<'_>) -> PyResult<Deviations> {
        py.detach(|| self.inner.warnings())
            .map(Deviations)
            .into_py_result()
    }
}

/// Documents, iterated, and the document split.
#[pyclass(frozen, module = "starlightpdf")]
struct Documents(document::Documents, Py<Document>);

#[pymethods]
impl Documents {
    /// Itself.
    const fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// The next document.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`document::Documents::next`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::LossRefused`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Document>> {
        py.detach(|| self.0.next())
            .map(|found| {
                found.map(|document| Document {
                    inner: document,
                    kept: Mutex::new(vec![self.1.clone_ref(py).into_any()]),
                    source: None,
                })
            })
            .into_py_result()
    }
}

/// How a document is protected.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(Eq, PartialEq)]
struct Encryption {
    /// Certificate-based rather than password-based.
    #[pyo3(get)]
    certificate: bool,
    /// The algorithm: `"Aes128"`, `"Aes256"`, `"Rc4"` or `"Unencrypted"`.
    #[pyo3(get)]
    cipher: &'static str,
    /// What is denied, by permission name.
    #[pyo3(get)]
    restrictions: Vec<&'static str>,
}

#[pymethods]
impl Encryption {
    /// `Encryption(cipher=..., certificate=..., restrictions=...)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(
            slf,
            "Encryption",
            &["cipher", "certificate", "restrictions"],
        )
    }
}

/// A form field, and its document.
#[pyclass(frozen, module = "starlightpdf")]
struct Field {
    /// Its document, kept.
    _document: Py<Document>,
    /// The field.
    field: forms::Field,
}

#[pymethods]
impl Field {
    /// Removes the field, its widgets from their pages and it from the form's calculation order.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`forms::Field::delete`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    fn delete(&self, py: Python<'_>) -> PyResult<()> {
        py.detach(|| self.field.delete(&DeleteFieldOptions::default()))
            .into_py_result()
    }

    /// Its kind, name, value, choices, flags, tooltip, scripts and first widget's page and place.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`forms::Field::info`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[getter]
    fn info(&self, py: Python<'_>) -> PyResult<FieldInfo> {
        let found = py.detach(|| self.field.info()).into_py_result()?;
        Ok(FieldInfo {
            calculation_script: found.calculation_script,
            choices: found.choices,
            format_script: found.format_script,
            height: found.height,
            kind: found.kind.name(),
            name: found.name,
            page: found.page,
            read_only: found.read_only,
            required: found.required,
            tooltip: found.tooltip,
            validation_script: found.validation_script,
            value: found.value,
            width: found.width,
            x: found.x,
            y: found.y,
        })
    }

    /// Fills the field with `value`: text, a choice, several of a multi-select list's separated by line feeds, or a
    /// checkbox's or radio group's on state or `"Off"`.
    ///
    /// # Errors
    ///
    /// A `TypeError` unless `value` is a string; else a `PdfError` from [`forms::Field::set_value`]: [`ErrorCode::InvalidArgument`] for a value the field cannot take, [`ErrorCode::Unsupported`] for a value or field that cannot be drawn, [`ErrorCode::CapabilityMissing`] for text or a choice without rendering built in, [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    #[pyo3(signature = (*, value))]
    fn set_value(&self, py: Python<'_>, value: String) -> PyResult<()> {
        let options = record!(SetValueOptions { value: value });
        py.detach(|| self.field.set_value(&options))
            .into_py_result()
    }
}

/// A form field's kind, name, value, choices, flags, tooltip, scripts and first widget's page and place in points
/// from the top-left.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(PartialEq)]
struct FieldInfo {
    /// JavaScript that computes the value, never run.
    #[pyo3(get)]
    calculation_script: String,
    /// A dropdown's or list's export values; what a checkbox or radio group takes but `"Off"`.
    #[pyo3(get)]
    choices: Vec<String>,
    /// JavaScript that formats the value, never run.
    #[pyo3(get)]
    format_script: String,
    /// The first widget's height.
    #[pyo3(get)]
    height: f64,
    /// The kind, such as `"Text"`.
    #[pyo3(get)]
    kind: &'static str,
    /// The fully qualified name.
    #[pyo3(get)]
    name: String,
    /// The first widget's page index; `None` for no widget.
    #[pyo3(get)]
    page: Option<u32>,
    /// Not editable.
    #[pyo3(get)]
    read_only: bool,
    /// Must be filled.
    #[pyo3(get)]
    required: bool,
    /// The tooltip.
    #[pyo3(get)]
    tooltip: String,
    /// JavaScript that checks a new value, never run.
    #[pyo3(get)]
    validation_script: String,
    /// The value.
    #[pyo3(get)]
    value: String,
    /// The first widget's width.
    #[pyo3(get)]
    width: f64,
    /// The first widget's left edge.
    #[pyo3(get)]
    x: f64,
    /// The first widget's top edge.
    #[pyo3(get)]
    y: f64,
}

#[pymethods]
impl FieldInfo {
    /// `FieldInfo(name=..., ...)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(
            slf,
            "FieldInfo",
            &[
                "name",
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
                "x",
                "y",
                "width",
                "height",
            ],
        )
    }
}

/// A document's form fields, iterated, and their document.
#[pyclass(frozen, module = "starlightpdf")]
struct Fields(forms::Fields, Py<Document>);

#[pymethods]
impl Fields {
    /// Itself.
    const fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// The next field.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`forms::Fields::next`]: [`ErrorCode::DocumentClosed`].
    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Field>> {
        py.detach(|| self.0.next())
            .map(|found| {
                found.map(|each| Field {
                    _document: self.1.clone_ref(py),
                    field: each,
                })
            })
            .into_py_result()
    }
}

/// An added font, and its document.
#[pyclass(frozen, module = "starlightpdf")]
struct Font {
    /// Its document, kept.
    _document: Py<Document>,
    /// The font.
    font: fonts::Font,
}

#[pymethods]
impl Font {
    /// Its name, kind and how it is embedded.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`fonts::Font::info`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    #[getter]
    fn info(&self, py: Python<'_>) -> PyResult<FontInfo> {
        let found = py.detach(|| self.font.info()).into_py_result()?;
        Ok(FontInfo {
            base_font: found.base_font,
            embedded: found.embedded,
            kind: found.kind.name(),
            subset: found.subset,
        })
    }
}

/// A font's name, kind and how it is embedded.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(Eq, PartialEq)]
struct FontInfo {
    /// The PostScript name.
    #[pyo3(get)]
    base_font: String,
    /// The program is embedded.
    #[pyo3(get)]
    embedded: bool,
    /// The kind, such as `"Type0"`.
    #[pyo3(get)]
    kind: &'static str,
    /// Only the glyphs used are embedded.
    #[pyo3(get)]
    subset: bool,
}

#[pymethods]
impl FontInfo {
    /// The hash of its fields.
    ///
    /// # Errors
    ///
    /// When getting or hashing a field raises.
    fn __hash__(slf: &Bound<'_, Self>) -> PyResult<isize> {
        hashed(slf, FONT_INFO)
    }

    /// `FontInfo(base_font=..., ...)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "FontInfo", FONT_INFO)
    }
}

/// A search hit on one line: its page, text and place in points from the top-left.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(PartialEq)]
struct Hit {
    /// The height.
    #[pyo3(get)]
    height: f64,
    /// The page index.
    #[pyo3(get)]
    page: u32,
    /// The text.
    #[pyo3(get)]
    text: String,
    /// The width.
    #[pyo3(get)]
    width: f64,
    /// The left edge.
    #[pyo3(get)]
    x: f64,
    /// The top edge.
    #[pyo3(get)]
    y: f64,
}

#[pymethods]
impl Hit {
    /// `Hit(page=..., ...)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "Hit", &["page", "text", "x", "y", "width", "height"])
    }
}

/// A search's hits, iterated.
#[pyclass(frozen, module = "starlightpdf")]
struct Hits(extract::Hits);

#[pymethods]
impl Hits {
    /// Itself.
    const fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// The next hit.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`extract::Hits::next`]: [`ErrorCode::CapabilityMissing`] without rendering built in, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`] for a page the document no longer has, [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`] also past the work limit, [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Hit>> {
        py.detach(|| self.0.next())
            .map(|found| {
                found.map(|hit| Hit {
                    height: hit.height,
                    page: hit.page,
                    text: hit.text,
                    width: hit.width,
                    x: hit.x,
                    y: hit.y,
                })
            })
            .into_py_result()
    }
}

/// An image file's frame as `draw_image` draws it by default.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(PartialEq)]
struct ImageFrame {
    /// The height in pixels.
    #[pyo3(get)]
    height: u32,
    /// Pixels an inch across; `None` when the file gives none.
    #[pyo3(get)]
    horizontal_resolution: Option<f64>,
    /// Pixels an inch down; `None` when the file gives none.
    #[pyo3(get)]
    vertical_resolution: Option<f64>,
    /// The width in pixels.
    #[pyo3(get)]
    width: u32,
}

#[pymethods]
impl ImageFrame {
    /// `ImageFrame(width=..., ...)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(
            slf,
            "ImageFrame",
            &[
                "width",
                "height",
                "horizontal_resolution",
                "vertical_resolution",
            ],
        )
    }
}

/// An image file's frames, iterated; `len` counts them all.
#[pyclass(frozen, module = "starlightpdf")]
struct ImageFrames {
    /// The frames.
    frames: images::ImageFrames,
    /// Their source, kept.
    source: Py<Source>,
}

#[pymethods]
impl ImageFrames {
    /// Itself.
    const fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// How many frames the file holds.
    fn __len__(&self) -> usize {
        usize::try_from(self.frames.count()).unwrap_or(usize::MAX)
    }

    /// The next frame.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`images::ImageFrames::next`]: [`ErrorCode::Io`], [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`].
    fn __next__(&self, py: Python<'_>) -> PyResult<Option<ImageFrame>> {
        py.detach(|| self.frames.next())
            .map(|found| {
                found.map(|frame| ImageFrame {
                    height: frame.height,
                    horizontal_resolution: frame.horizontal_resolution,
                    vertical_resolution: frame.vertical_resolution,
                    width: frame.width,
                })
            })
            .into_py_result()
    }

    /// Visits the source.
    ///
    /// # Errors
    ///
    /// What the visit gives.
    #[pyo3(name = "__traverse__")]
    fn traverse(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.source)
    }
}

/// An append sink taken by one call, released when dropped.
struct InUse<'sink>(&'sink AtomicBool);

impl Drop for InUse<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// The document information dictionary; an absent entry is empty.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(Eq, PartialEq)]
struct InfoDictionary {
    /// The author.
    #[pyo3(get)]
    author: String,
    /// The creation date, ISO 8601.
    #[pyo3(get)]
    created: String,
    /// The application that created the original.
    #[pyo3(get)]
    creator: String,
    /// Keywords.
    #[pyo3(get)]
    keywords: String,
    /// The last modification date, ISO 8601.
    #[pyo3(get)]
    modified: String,
    /// The application that wrote the PDF.
    #[pyo3(get)]
    producer: String,
    /// The subject.
    #[pyo3(get)]
    subject: String,
    /// The title.
    #[pyo3(get)]
    title: String,
}

#[pymethods]
impl InfoDictionary {
    /// The hash of its entries.
    ///
    /// # Errors
    ///
    /// When getting or hashing a field raises.
    fn __hash__(slf: &Bound<'_, Self>) -> PyResult<isize> {
        hashed(slf, INFO)
    }

    /// `InfoDictionary(title=..., ...)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "InfoDictionary", INFO)
    }
}

/// A core call's result for Python.
trait IntoPyResult<T> {
    /// The result, taking what a [`Reader`] raised during the call.
    ///
    /// # Errors
    ///
    /// What the [`Reader`] raised unless an `Exception`, even if the core went on; else the error as a `PdfError`
    /// carrying its details, its operation spelled as in Python, an `Io` one caused by what the [`Reader`] raised.
    fn into_py_result(self) -> PyResult<T>;
}

/// Keyword arguments a method takes as `**options`.
struct Keywords<'py>(Option<Bound<'py, PyDict>>);

impl<'py> Keywords<'py> {
    /// The value of `key`, or `default` when not given.
    ///
    /// # Errors
    ///
    /// When the value given cannot be extracted as a `T`.
    fn get<T>(&self, key: &str, default: T) -> PyResult<T>
    where
        T: FromPyObjectOwned<'py>,
    {
        self.0
            .as_ref()
            .map(|given| given.get_item(key))
            .transpose()?
            .flatten()
            .map_or(Ok(default), |found| found.extract().map_err(Into::into))
    }

    /// The integer `key` of `operation`, or `None` when not given; see [`whole`].
    ///
    /// # Errors
    ///
    /// As [`Self::get`] and [`whole`]: a `TypeError` for no integer, a `PdfError` [`ErrorCode::InvalidArgument`] for one a `T` cannot hold.
    fn integer<T>(&self, key: &str, operation: &str) -> PyResult<Option<T>>
    where
        T: FromPyObjectOwned<'py>,
    {
        self.get::<Option<Bound<'py, PyAny>>>(key, None)?
            .map(|found| whole(&found, operation, key))
            .transpose()
    }

    /// `given`, failing with `TypeError` on a key not in `known`.
    ///
    /// # Errors
    ///
    /// A `TypeError` for a key that is not a string or not in `known`.
    fn new(given: Option<Bound<'py, PyDict>>, known: &[&str]) -> PyResult<Self> {
        for key in given.iter().flat_map(PyDictMethods::keys) {
            let name: String = key.extract()?;
            if !known.contains(&name.as_str()) {
                return Err(PyTypeError::new_err(format!(
                    "unexpected keyword argument '{name}'"
                )));
            }
        }
        Ok(Self(given))
    }
}

/// An affine transform: x' = m11·x + m21·y + dx, y' = m12·x + m22·y + dy.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(PartialEq)]
struct Matrix {
    /// Horizontal translation.
    #[pyo3(get)]
    dx: f64,
    /// Vertical translation.
    #[pyo3(get)]
    dy: f64,
    /// Scale of x into x'.
    #[pyo3(get)]
    m11: f64,
    /// Share of x in y'.
    #[pyo3(get)]
    m12: f64,
    /// Share of y in x'.
    #[pyo3(get)]
    m21: f64,
    /// Scale of y into y'.
    #[pyo3(get)]
    m22: f64,
}

#[pymethods]
impl Matrix {
    /// `Matrix(m11=A, m12=B, m21=C, m22=D, dx=E, dy=F)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "Matrix", &["m11", "m12", "m21", "m22", "dx", "dy"])
    }
}

/// An indirect object's number and generation.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(Eq, PartialEq)]
struct ObjectId(objects::ObjectId);

#[pymethods]
impl ObjectId {
    /// The hash of `(number, generation)`.
    ///
    /// # Errors
    ///
    /// When getting or hashing a field raises.
    fn __hash__(slf: &Bound<'_, Self>) -> PyResult<isize> {
        hashed(slf, &["number", "generation"])
    }

    /// `ObjectId(number=N, generation=G)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "ObjectId", &["number", "generation"])
    }

    /// The generation number.
    #[getter]
    const fn generation(&self) -> u16 {
        self.0.generation
    }

    /// An object id.
    ///
    /// # Errors
    ///
    /// As [`whole`]: a `TypeError` for no integer, a `PdfError` [`ErrorCode::InvalidArgument`] for one out of range.
    #[new]
    fn new(number: &Bound<'_, PyAny>, generation: &Bound<'_, PyAny>) -> PyResult<Self> {
        /// The operation.
        const NEW: &str = "ObjectId.new";
        let mut id = objects::ObjectId::default();
        id.number = whole(number, NEW, "number")?;
        id.generation = whole(generation, NEW, "generation")?;
        Ok(Self(id))
    }

    /// The object number.
    #[getter]
    const fn number(&self) -> u32 {
        self.0.number
    }
}

/// A page, and its document.
#[pyclass(frozen, module = "starlightpdf")]
struct Page(page::Page, Py<Document>);

#[pymethods]
impl Page {
    /// Adds an annotation.
    ///
    /// # Errors
    ///
    /// A `TypeError` for an unknown keyword or a value of the wrong type; a `ValueError` for an unknown name; else a `PdfError` from [`page::Page::add_annotation`]: [`ErrorCode::NotImplemented`] for `FreeText`, `RubberStamp`, `FileAttachment`, `Media`, `Model3d` or a `javascript:` target, [`ErrorCode::InvalidArgument`] for `data`, a property the kind does not take or one not valid, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (data, **keywords))]
    fn add_annotation(
        &self,
        py: Python<'_>,
        data: Option<&Source>,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<Annotation> {
        let options = keywords!(keywords, |given, key| AddAnnotationOptions {
            author: given.get(key, String::new())?,
            color: given.get(key, String::new())?,
            contents: given.get(key, String::new())?,
            height: given.get(key, 0.0_f64)?,
            icon: given.get(key, String::new())?,
            kind: value(&given.get(key, String::from("Note"))?)?,
            line_ending: value(&given.get(key, String::from("Plain"))?)?,
            name: given.get(key, String::new())?,
            opacity: given.get(key, None)?,
            path: given.get(key, String::new())?,
            popup: given.get(key, false)?,
            quads: given.get(key, Vec::new())?,
            target: given.get(key, String::new())?,
            width: given.get(key, 0.0_f64)?,
            x: given.get(key, 0.0_f64)?,
            y: given.get(key, 0.0_f64)?,
        });
        py.detach(|| self.0.add_annotation(data.map(|each| &each.0), &options))
            .map(|found| Annotation {
                _document: self.1.clone_ref(py),
                annotation: found,
            })
            .into_py_result()
    }

    /// The annotations, links included.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`page::Page::annotations`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[getter]
    fn annotations(&self, py: Python<'_>) -> PyResult<Annotations> {
        py.detach(|| self.0.annotations())
            .map(|found| Annotations(found, self.1.clone_ref(py)))
            .into_py_result()
    }

    /// The blocks of `unit`: `"Character"`, `"Column"`, `"Line"`, `"Paragraph"` or `"Word"`; characters in content order, the others in reading order.
    ///
    /// # Errors
    ///
    /// A `ValueError` for an unknown `unit`; else a `PdfError` from [`page::Page::blocks`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (*, unit = "Paragraph"))]
    fn blocks(&self, py: Python<'_>, unit: &str) -> PyResult<Blocks> {
        let options = record!(BlocksOptions { unit: value(unit)? });
        py.detach(|| self.0.blocks(&options))
            .map(Blocks)
            .into_py_result()
    }

    /// The boundary `kind`: `"Art"`, `"Bleed"`, `"Crop"`, `"Media"` or `"Trim"`.
    ///
    /// # Errors
    ///
    /// A `ValueError` for an unknown `kind`; else a `PdfError` from [`page::Page::boundary`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (*, kind = "Crop"))]
    fn boundary(&self, py: Python<'_>, kind: &str) -> PyResult<Rect> {
        let options = record!(BoundaryOptions { kind: value(kind)? });
        py.detach(|| self.0.boundary(&options))
            .map(|rect| Rect {
                height: rect.height,
                width: rect.width,
                x: rect.x,
                y: rect.y,
            })
            .into_py_result()
    }

    /// Draws `image`, `mask` its soft mask, in `layer`, of which none can exist yet; `x`, `y` in points from the
    /// top-left.
    ///
    /// # Errors
    ///
    /// A `TypeError` for an unknown keyword or a value of the wrong type; a `ValueError` for an unknown name; else a `PdfError` from [`page::Page::draw_image`]: [`ErrorCode::NotImplemented`] for `mask`, [`ErrorCode::InvalidArgument`] for a size, place or opacity not valid, a `frame` past the last or an integer out of range, [`ErrorCode::BudgetExceeded`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (image, mask = None, layer = None, **keywords))]
    fn draw_image(
        &self,
        py: Python<'_>,
        image: &Bound<'_, Source>,
        mask: Option<&Source>,
        layer: Option<&Bound<'_, PyNone>>,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        let _: Option<&Bound<'_, PyNone>> = layer;
        let options = keywords!(keywords, |given, key| DrawImageOptions {
            format: given
                .get::<Option<String>>(key, None)?
                .map(|format| value(&format))
                .transpose()?,
            frame: given.integer(key, "Page.draw_image")?.unwrap_or(0),
            height: given.get(key, None)?,
            ignore_orientation: given.get(key, false)?,
            opacity: given.get(key, None)?,
            width: given.get(key, None)?,
            x: given.get(key, 0.0_f64)?,
            y: given.get(key, 0.0_f64)?,
        });
        let drawn = &image.get().0;
        let result = py.detach(|| {
            self.0
                .draw_image(drawn, mask.map(|each| &each.0), None, &options)
        });
        self.1
            .get()
            .kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(image.clone().into_any().unbind());
        result.into_py_result()
    }

    /// Draws `path`, SVG path data in points from the top-left, in `layer`, of which none can exist yet.
    ///
    /// # Errors
    ///
    /// A `TypeError` for an unknown keyword or a value of the wrong type; a `ValueError` for an unknown name; else a `PdfError` from [`page::Page::draw_path`]: [`ErrorCode::NotImplemented`] for a gradient or `pattern`, [`ErrorCode::InvalidArgument`] for path data, a colour or a number not valid or neither `fill` nor `stroke`, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    #[pyo3(signature = (layer = None, **keywords))]
    fn draw_path(
        &self,
        py: Python<'_>,
        layer: Option<&Bound<'_, PyNone>>,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        let _: Option<&Bound<'_, PyNone>> = layer;
        let options = keywords!(keywords, |given, key| DrawPathOptions {
            blend_mode: value(&given.get(key, String::from("Normal"))?)?,
            clip: given.get(key, String::new())?,
            dash: given.get(key, Vec::new())?,
            fill: given.get(key, String::new())?,
            fill_rule: value(&given.get(key, String::from("NonZero"))?)?,
            opacity: given.get(key, None)?,
            path: given.get(key, String::new())?,
            pattern: given.get(key, String::new())?,
            pattern_size: given.get(key, None)?,
            stroke: given.get(key, String::new())?,
            stroke_width: given.get(key, None)?,
        });
        py.detach(|| self.0.draw_path(None, &options))
            .into_py_result()
    }

    /// Draws `text` in standard or added fonts, `x`, `y` its box's top-left in points from the top-left, in `layer`, of
    /// which none can exist yet.
    ///
    /// # Errors
    ///
    /// A `TypeError` for an unknown keyword or a value of the wrong type; a `ValueError` for an unknown name; else a `PdfError` from [`page::Page::draw_text`]: [`ErrorCode::NotImplemented`] for another font, a gradient or vertical text, [`ErrorCode::InvalidArgument`] for a colour or number not valid, [`ErrorCode::Unsupported`] for a character the fonts lack or of a script that needs its own shaping engine, [`ErrorCode::CapabilityMissing`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    #[pyo3(signature = (layer = None, **keywords))]
    fn draw_text(
        &self,
        py: Python<'_>,
        layer: Option<&Bound<'_, PyNone>>,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        let _: Option<&Bound<'_, PyNone>> = layer;
        let options = keywords!(keywords, |given, key| DrawTextOptions {
            align: value(&given.get(key, String::from("Start"))?)?,
            color: given.get(key, String::new())?,
            direction: value(&given.get(key, String::from("Auto"))?)?,
            fallback: given.get(key, Vec::new())?,
            font: given.get(key, String::new())?,
            font_size: given.get(key, None)?,
            line_height: given.get(key, None)?,
            opacity: given.get(key, None)?,
            text: given.get(key, String::new())?,
            width: given.get(key, None)?,
            x: given.get(key, 0.0_f64)?,
            y: given.get(key, 0.0_f64)?,
        });
        py.detach(|| self.0.draw_text(None, &options))
            .into_py_result()
    }

    /// Replaces or restyles the text in the box `x`, `y`, `width`, `height`, in points from the top-left; `None` keeps
    /// what the text has. An incremental save keeps the old words in the file; only redaction removes them.
    ///
    /// # Errors
    ///
    /// A `TypeError` for an unknown keyword or a value of the wrong type; else a `PdfError` from [`page::Page::edit_text`]: [`ErrorCode::NotImplemented`] for another font, a gradient or vertical text, [`ErrorCode::InvalidArgument`] for a colour or number not valid, a box holding no character or a control character, [`ErrorCode::Unsupported`] for a character the fonts lack or of a script that needs its own shaping engine or text it cannot place again, [`ErrorCode::CapabilityMissing`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    #[pyo3(signature = (**keywords))]
    fn edit_text(&self, py: Python<'_>, keywords: Option<Bound<'_, PyDict>>) -> PyResult<()> {
        let options = keywords!(keywords, |given, key| EditTextOptions {
            color: given.get(key, None)?,
            fallback: given.get(key, Vec::new())?,
            font: given.get(key, None)?,
            font_size: given.get(key, None)?,
            height: given.get(key, 0.0_f64)?,
            text: given.get(key, None)?,
            width: given.get(key, 0.0_f64)?,
            x: given.get(key, 0.0_f64)?,
            y: given.get(key, 0.0_f64)?,
        });
        py.detach(|| self.0.edit_text(&options)).into_py_result()
    }

    /// The page object's id.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`page::Page::id`]: [`ErrorCode::DocumentClosed`].
    #[getter]
    fn id(&self, py: Python<'_>) -> PyResult<ObjectId> {
        py.detach(|| self.0.id()).map(ObjectId).into_py_result()
    }

    /// Writes the page as displayed to `sink` as an image; `progress(done, total)`, a `total` of 0
    /// meaning not yet known, returns `True` to go on; anything else cancels.
    /// `hidden_layers` must be empty, as no layer can exist yet.
    ///
    /// # Errors
    ///
    /// The exception `progress` or `sink`'s callable raised; a `TypeError` for an unknown keyword or a value of the wrong type, or `hidden_layers` not a list or tuple; a `ValueError` for an unknown name; else a `PdfError` from [`page::Page::render`]: [`ErrorCode::InvalidArgument`], also for an integer out of range, [`ErrorCode::NotImplemented`], also for any hidden layer, [`ErrorCode::Cancelled`] when `progress` returns other than `True`, [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`] while the sink is in use, [`ErrorCode::CapabilityMissing`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (sink, progress = None, **keywords))]
    fn render(
        &self,
        py: Python<'_>,
        sink: &Sink,
        progress: Option<Py<PyAny>>,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        /// The operation.
        const RENDER: &str = "Page.render";
        let options = keywords!(keywords, |given, key| RenderOptions {
            color_space: value(&given.get(key, String::from("Rgb"))?)?,
            fit: given.integer(key, RENDER)?,
            format: value(&given.get(key, String::from("Png"))?)?,
            quality: given.integer(key, RENDER)?,
            resolution: given.integer(key, RENDER)?,
            usage: value(&given.get(key, String::from("Display"))?)?,
            hidden_layers: no_layers(given.get(key, None)?, RENDER)?,
        });
        let callback = progress.map(Callback::new);
        let _in_use = taken(sink, RENDER)?;
        let (target, raising) = target(py, sink)?;
        let result = py.detach(|| {
            self.0.render(
                &target,
                callback.as_ref().map::<&dyn Progress, _>(|each| each),
                &options,
            )
        });
        checked(result, &[callback.as_ref(), raising.as_deref()])
    }

    /// Rotates clockwise by `degrees`, a multiple of 90.
    ///
    /// # Errors
    ///
    /// A `TypeError` unless `degrees` is an integer; else a `PdfError` from [`page::Page::rotate_by`]: [`ErrorCode::InvalidArgument`], also for `degrees` out of range, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (*, degrees))]
    fn rotate_by(&self, py: Python<'_>, degrees: &Bound<'_, PyAny>) -> PyResult<()> {
        let options = record!(RotateByOptions {
            degrees: whole(degrees, "Page.rotate_by", "degrees")?,
        });
        py.detach(|| self.0.rotate_by(&options)).into_py_result()
    }

    /// The rotation in degrees clockwise: 0, 90, 180 or 270.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`page::Page::rotation`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[getter]
    fn rotation(&self, py: Python<'_>) -> PyResult<u16> {
        py.detach(|| self.0.rotation()).into_py_result()
    }

    /// Scales the page, its boundaries, content and annotations by `scale`, above 0.
    ///
    /// # Errors
    ///
    /// A `TypeError` unless `scale` is a number; else a `PdfError` from [`page::Page::scale_by`]: [`ErrorCode::InvalidArgument`] for a scale not above 0 or not finite or a result that cannot be written, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (*, scale))]
    fn scale_by(&self, py: Python<'_>, scale: f64) -> PyResult<()> {
        let options = record!(ScaleByOptions { scale: scale });
        py.detach(|| self.0.scale_by(&options)).into_py_result()
    }

    /// Sets the boundary `kind`, `"Art"`, `"Bleed"`, `"Crop"`, `"Media"` or `"Trim"`, in default user space.
    ///
    /// # Errors
    ///
    /// A `TypeError` unless each number is one; a `ValueError` for an unknown `kind`; else a `PdfError` from [`page::Page::set_boundary`]: [`ErrorCode::InvalidArgument`] for a width or height not above 0, a number not finite or out of range, or a box other than the media box sharing no area with it, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (*, kind = "Crop", x, y, width, height))]
    fn set_boundary(
        &self,
        py: Python<'_>,
        kind: &str,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    ) -> PyResult<()> {
        let options = record!(SetBoundaryOptions {
            height: height,
            kind: value(kind)?,
            width: width,
            x: x,
            y: y,
        });
        py.detach(|| self.0.set_boundary(&options)).into_py_result()
    }

    /// Sets the rotation clockwise to `degrees`: 0, 90, 180 or 270.
    ///
    /// # Errors
    ///
    /// A `TypeError` unless `degrees` is an integer; else a `PdfError` from [`page::Page::set_rotation`]: [`ErrorCode::InvalidArgument`], also for `degrees` out of range, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (*, degrees))]
    fn set_rotation(&self, py: Python<'_>, degrees: &Bound<'_, PyAny>) -> PyResult<()> {
        let options = record!(SetRotationOptions {
            degrees: whole(degrees, "Page.set_rotation", "degrees")?,
        });
        py.detach(|| self.0.set_rotation(&options)).into_py_result()
    }

    /// The size as displayed, in points.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`page::Page::size`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`] also for a size out of range, [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[getter]
    fn size(&self, py: Python<'_>) -> PyResult<Size> {
        py.detach(|| self.0.size())
            .map(|size| Size {
                height: size.height,
                width: size.width,
            })
            .into_py_result()
    }

    /// The text as spans of one font, size, color and opacity; by line with `reading_order`, else in content order.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`page::Page::text`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::CapabilityMissing`] without rendering built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`] also past the work limit, [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[pyo3(signature = (*, reading_order = false))]
    fn text(&self, py: Python<'_>, reading_order: bool) -> PyResult<TextSpans> {
        let options = record!(TextOptions {
            reading_order: reading_order,
        });
        py.detach(|| self.0.text(&options))
            .map(TextSpans)
            .into_py_result()
    }

    /// Maps displayed coordinates, from the displayed top-left, to default user space.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`page::Page::user_space_matrix`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    #[getter]
    fn user_space_matrix(&self, py: Python<'_>) -> PyResult<Matrix> {
        py.detach(|| self.0.user_space_matrix())
            .map(|matrix| Matrix {
                dx: matrix.dx,
                dy: matrix.dy,
                m11: matrix.m11,
                m12: matrix.m12,
                m21: matrix.m21,
                m22: matrix.m22,
            })
            .into_py_result()
    }
}

/// A document's pages, iterated as a list is: the next index, `u32::MAX` once past the last.
#[pyclass(frozen, module = "starlightpdf")]
struct Pages(AtomicU32, Py<Document>);

#[pymethods]
impl Pages {
    /// Itself.
    const fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// The next page, read in one step, so a change between steps cannot fail it; `None` past the
    /// last.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`document::Document::page`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Page>> {
        let Ok(index) = self
            .0
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |at| at.checked_add(1))
        else {
            return Ok(None);
        };
        let document = &self.1.get().inner;
        let found = py
            .detach(|| match page_at(document, index) {
                Ok(page) => Ok(Some(page)),
                Err(error) if error.code() == ErrorCode::InvalidArgument => Ok(None),
                Err(error) => Err(error),
            })
            .into_py_result()?;
        if found.is_none() {
            self.0.store(u32::MAX, Ordering::Relaxed);
        }
        Ok(found.map(|page| Page(page, self.1.clone_ref(py))))
    }
}

/// A prepared signature waiting for the signer.
#[pyclass(frozen, module = "starlightpdf")]
struct PendingSignature(signatures::PendingSignature);

#[pymethods]
impl PendingSignature {
    /// Writes into the prepared file's `Contents` a CMS `SignedData` of the certificates,
    /// `signature` over `to_sign()` and `timestamp`, an RFC 3161 token.
    ///
    /// # Errors
    ///
    /// A `TypeError` for an unknown keyword or a value of the wrong type; else a `PdfError` from [`signatures::PendingSignature::finalize`]: [`ErrorCode::CapabilityMissing`] without signing built in, [`ErrorCode::InvalidArgument`] for a second call, neither `signature` nor `private_key`, or a CMS larger than `Contents`, [`ErrorCode::Io`], [`ErrorCode::NotImplemented`] for `private_key` without `signature`.
    #[pyo3(signature = (**keywords))]
    fn finalize(&self, py: Python<'_>, keywords: Option<Bound<'_, PyDict>>) -> PyResult<()> {
        let options = keywords!(keywords, |given, key| FinalizeSignatureOptions {
            private_key: given.get(key, Vec::new())?,
            signature: given.get(key, Vec::new())?,
            timestamp: given.get(key, Vec::new())?,
        });
        py.detach(|| self.0.finalize(&options)).into_py_result()
    }

    /// The bytes the signer signs: the DER signed attributes.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`signatures::PendingSignature::to_sign`]: [`ErrorCode::CapabilityMissing`] without signing built in.
    fn to_sign<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        py.detach(|| self.0.to_sign())
            .map(|bytes| PyBytes::new(py, &bytes))
            .into_py_result()
    }
}

/// A caller's binary file object.
struct Reader {
    /// The file object.
    file: Py<PyAny>,
    /// The size; `None` if it cannot seek.
    size: Option<u64>,
    /// Parts of the file read, each [`WINDOW`]-aligned with its offset, the latest first; held across each seek and read.
    windows: Mutex<Vec<(u64, Vec<u8>)>>,
}

impl ReadAt for Reader {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let wide = u64::try_from(WINDOW).unwrap_or(u64::MAX);
        let start = offset.saturating_sub(offset.checked_rem(wide).unwrap_or_default());
        // Locks without the GIL, so the lock's holder can always take it.
        Python::attach(|py| {
            // No read after an interrupt.
            let interrupted = RAISED.take();
            let failed = interrupted
                .as_ref()
                .is_some_and(|base| !base.is_instance_of::<PyException>(py));
            RAISED.set(interrupted);
            if failed {
                return Err(io::Error::other("the file object raised"));
            }
            py.detach(|| {
                let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
                let window = if let Some(index) = windows.iter().position(|kept| kept.0 == start) {
                    windows.remove(index)
                } else {
                    // Until full or the end, so a short window means the end.
                    let mut bytes = Vec::with_capacity(WINDOW);
                    Python::attach(|attached| {
                        drop(self.file.call_method1(attached, "seek", (start,))?);
                        while bytes.len() < WINDOW {
                            let read = self.file.call_method1(attached, "read", (WINDOW,))?;
                            let data = read.cast_bound::<PyBytes>(attached)?.as_bytes();
                            if data.is_empty() {
                                break;
                            }
                            if data.len() > WINDOW {
                                return Err(PyValueError::new_err(
                                    "read gave more bytes than asked",
                                ));
                            }
                            let room = WINDOW.saturating_sub(bytes.len());
                            bytes.extend_from_slice(data.get(..room).unwrap_or(data));
                        }
                        Ok::<_, PyErr>(())
                    })?;
                    windows.truncate(WINDOWS.saturating_sub(1));
                    (start, bytes)
                };
                let from = usize::try_from(offset.saturating_sub(start)).unwrap_or(usize::MAX);
                let available = window.1.get(from..).unwrap_or_default();
                let count = available.len().min(buffer.len());
                buffer
                    .get_mut(..count)
                    .unwrap_or_default()
                    .copy_from_slice(available.get(..count).unwrap_or_default());
                windows.insert(0, window);
                drop(windows);
                Ok(count)
            })
            .map_err(|error: PyErr| {
                RAISED.set(Some(error));
                // `Other`, which no other failure reaching `into_py_result` has.
                io::Error::other("the file object raised")
            })
        })
    }

    fn size(&self) -> io::Result<u64> {
        self.size
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotSeekable))
    }
}

/// A rectangle in default user space, y up.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(PartialEq)]
struct Rect {
    /// The height.
    #[pyo3(get)]
    height: f64,
    /// The width.
    #[pyo3(get)]
    width: f64,
    /// The left edge.
    #[pyo3(get)]
    x: f64,
    /// The bottom edge.
    #[pyo3(get)]
    y: f64,
}

#[pymethods]
impl Rect {
    /// `Rect(x=X, y=Y, width=W, height=H)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "Rect", &["x", "y", "width", "height"])
    }
}

/// Limits shared by the documents opened with it.
#[pyclass(frozen, module = "starlightpdf")]
struct ResourcePolicy(limits::ResourcePolicy);

#[pymethods]
impl ResourcePolicy {
    /// A policy; `None` means a safe library default.
    ///
    /// # Errors
    ///
    /// A `TypeError` for a limit that is not an integer; a `PdfError` [`ErrorCode::InvalidArgument`] for a limit of 0 or out of range, or a `depth_limit` over 1,024.
    #[new]
    #[pyo3(signature = (*, cache_limit = None, decoded_limit = None, depth_limit = None, memory_budget = None, object_limit = None, warning_limit = None))]
    fn new(
        cache_limit: Option<&Bound<'_, PyAny>>,
        decoded_limit: Option<&Bound<'_, PyAny>>,
        depth_limit: Option<&Bound<'_, PyAny>>,
        memory_budget: Option<&Bound<'_, PyAny>>,
        object_limit: Option<&Bound<'_, PyAny>>,
        warning_limit: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        /// The operation.
        const NEW: &str = "ResourcePolicy.new";
        let options = record!(ResourcePolicyOptions {
            cache_limit: maybe_whole(cache_limit, NEW, "cache_limit")?,
            decoded_limit: maybe_whole(decoded_limit, NEW, "decoded_limit")?,
            depth_limit: maybe_whole(depth_limit, NEW, "depth_limit")?,
            memory_budget: maybe_whole(memory_budget, NEW, "memory_budget")?,
            object_limit: maybe_whole(object_limit, NEW, "object_limit")?,
            warning_limit: maybe_whole(warning_limit, NEW, "warning_limit")?,
        });
        limits::ResourcePolicy::new(&options)
            .map(Self)
            .into_py_result()
    }
}

impl<T> IntoPyResult<T> for Result<T, starlightpdf::PdfError> {
    fn into_py_result(self) -> PyResult<T> {
        let raised = RAISED.take();
        Python::attach(|py| match (self, raised) {
            (_, Some(base)) if !base.is_instance_of::<PyException>(py) => Err(base),
            (Ok(value), _) => Ok(value),
            (Err(error), kept) => {
                let made = pdf_error(
                    error.code(),
                    &error.operation().replace("::", "."),
                    error.message(),
                    error.offset(),
                    error.object_number(),
                    error.io_cause(),
                );
                if let Some(cause) = kept.filter(|_| error.io_cause() == Some(io::ErrorKind::Other))
                {
                    made.set_cause(py, Some(cause));
                }
                Err(made)
            }
        })
    }
}

/// What a save did.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(Eq, PartialEq)]
struct SaveReport {
    /// Fields of signatures the save invalidated.
    #[pyo3(get)]
    broken_signatures: Vec<String>,
    /// Bytes written.
    #[pyo3(get)]
    length: u64,
}

#[pymethods]
impl SaveReport {
    /// `SaveReport(length=..., broken_signatures=...)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "SaveReport", &["length", "broken_signatures"])
    }
}

/// A signature in the document.
#[pyclass(frozen, module = "starlightpdf")]
struct Signature {
    /// Its document, kept.
    _document: Py<Document>,
    /// The signature.
    signature: signatures::Signature,
}

#[pymethods]
impl Signature {
    /// Its field, signer, kind, digest, reason, location, contact, dates and certificates.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`signatures::Signature::info`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`] for a digest algorithm it does not name or an unknown filter.
    #[getter]
    fn info(&self, py: Python<'_>) -> PyResult<SignatureInfo> {
        let found = py.detach(|| self.signature.info()).into_py_result()?;
        Ok(SignatureInfo {
            certificates: found.certificates,
            contact: found.contact,
            digest: found.digest.name(),
            field: found.field,
            kind: found.kind.name(),
            location: found.location,
            reason: found.reason,
            signer: found.signer,
            signing_time: found.signing_time,
            timestamp_time: found.timestamp_time,
        })
    }

    /// Checks the signature against the trusted `roots` at `time`, ISO 8601, empty for now;
    /// certificates, CRLs and OCSP responses are DER, concatenated.
    ///
    /// # Errors
    ///
    /// A `TypeError` for an unknown keyword or a value of the wrong type; else a `PdfError` from [`signatures::Signature::verify`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::CapabilityMissing`] without signing built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`] for a `time` it cannot read, [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`] for a `SubFilter`, digest, signature algorithm, key type, curve or key size it cannot check.
    #[pyo3(signature = (**keywords))]
    fn verify(
        &self,
        py: Python<'_>,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<Verification> {
        let options = keywords!(keywords, |given, key| VerifyOptions {
            crls: given.get(key, Vec::new())?,
            ocsp: given.get(key, Vec::new())?,
            roots: given.get(key, Vec::new())?,
            time: given.get(key, String::new())?,
        });
        let found = py
            .detach(|| self.signature.verify(&options))
            .into_py_result()?;
        Ok(Verification {
            changes: found.changes.name(),
            intact: found.intact,
            revocation: found.revocation.name(),
            trusted: found.trusted,
        })
    }
}

/// A signature's field, signer, kind, digest, reason, location, contact, dates and certificates;
/// an absent text is empty.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(Eq, PartialEq)]
struct SignatureInfo {
    /// The signer's certificate chain, signer first, DER, concatenated.
    certificates: Vec<u8>,
    /// The signer's contact information.
    #[pyo3(get)]
    contact: String,
    /// The digest algorithm, such as `"Sha256"`.
    #[pyo3(get)]
    digest: &'static str,
    /// The signature field's full name.
    #[pyo3(get)]
    field: String,
    /// The kind, such as `"Approval"`.
    #[pyo3(get)]
    kind: &'static str,
    /// Where it was signed.
    #[pyo3(get)]
    location: String,
    /// Why it was signed.
    #[pyo3(get)]
    reason: String,
    /// The signer certificate's subject.
    #[pyo3(get)]
    signer: String,
    /// When it was signed, ISO 8601.
    #[pyo3(get)]
    signing_time: String,
    /// The timestamp token's date, ISO 8601.
    #[pyo3(get)]
    timestamp_time: String,
}

#[pymethods]
impl SignatureInfo {
    /// The hash of its fields.
    ///
    /// # Errors
    ///
    /// When getting or hashing a field raises.
    fn __hash__(slf: &Bound<'_, Self>) -> PyResult<isize> {
        hashed(slf, SIGNATURE_INFO)
    }

    /// `SignatureInfo(field=..., ...)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "SignatureInfo", SIGNATURE_INFO)
    }

    /// The signer's certificate chain, signer first, DER, concatenated.
    #[getter]
    fn certificates<'py>(&self, py: Python<'py>) -> Bound<'py, PyBytes> {
        PyBytes::new(py, &self.certificates)
    }
}

/// A document's signatures, iterated, and their document.
#[pyclass(frozen, module = "starlightpdf")]
struct Signatures(signatures::Signatures, Py<Document>);

#[pymethods]
impl Signatures {
    /// Itself.
    const fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// The next signature.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`signatures::Signatures::next`]: [`ErrorCode::DocumentClosed`].
    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Signature>> {
        py.detach(|| self.0.next())
            .map(|found| {
                found.map(|each| Signature {
                    _document: self.1.clone_ref(py),
                    signature: each,
                })
            })
            .into_py_result()
    }
}

/// Output that only appends.
#[pyclass(frozen, module = "starlightpdf")]
struct Sink(Sinking);

#[pymethods]
impl Sink {
    /// A sink that calls `append` with each write's bytes.
    #[staticmethod]
    const fn from_append(append: Py<PyAny>) -> Self {
        Self(Sinking::Append(append, AtomicBool::new(false)))
    }

    /// A sink over a file, replaced only when a save succeeds.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`output::Sink::from_file`]: [`ErrorCode::InvalidArgument`] for an empty path, [`ErrorCode::Io`].
    #[staticmethod]
    fn from_file(file: PathBuf) -> PyResult<Self> {
        let options = record!(FileSinkOptions { file: file });
        output::Sink::from_file(&options)
            .map(|sink| Self(Sinking::Core(sink)))
            .into_py_result()
    }

    /// A sink that holds its bytes in memory, for `take_bytes`.
    ///
    /// # Errors
    ///
    /// None: [`output::Sink::in_memory`] never fails.
    #[staticmethod]
    fn in_memory() -> PyResult<Self> {
        output::Sink::in_memory(&MemorySinkOptions::default())
            .map(|sink| Self(Sinking::Core(sink)))
            .into_py_result()
    }

    /// Takes the bytes appended so far, copied into `bytes`, leaving the sink empty.
    ///
    /// # Errors
    ///
    /// A `PdfError` [`ErrorCode::InvalidArgument`] unless the sink is in memory,
    /// [`ErrorCode::Busy`] while a call has it.
    fn take_bytes<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        target(py, self)?
            .0
            .take_bytes()
            .map(|bytes| PyBytes::new(py, &bytes))
            .into_py_result()
    }
}

/// What a [`Sink`] writes to.
enum Sinking {
    /// The caller's callable, and whether a call has it; each call gets its own core sink over it.
    Append(Py<PyAny>, AtomicBool),
    /// A core sink.
    Core(output::Sink),
}

/// A page's size in points.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(PartialEq)]
struct Size {
    /// The height.
    #[pyo3(get)]
    height: f64,
    /// The width.
    #[pyo3(get)]
    width: f64,
}

#[pymethods]
impl Size {
    /// `Size(width=W, height=H)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "Size", &["width", "height"])
    }
}

/// Input with a size and reads at an offset.
#[pyclass(frozen, module = "starlightpdf")]
struct Source(input::Source, Option<Arc<Reader>>);

#[pymethods]
impl Source {
    /// A source over `bytes`, shared, not copied.
    ///
    /// # Errors
    ///
    /// None: [`input::Source::from_read_at`] never fails.
    #[staticmethod]
    fn from_bytes(bytes: Bound<'_, PyBytes>) -> PyResult<Self> {
        let read_at: Arc<dyn ReadAt> = Arc::new(Bytes(PyBackedBytes::from(bytes)));
        input::Source::from_read_at(&read_at, &ReadAtSourceOptions::default())
            .map(|source| Self(source, None))
            .into_py_result()
    }

    /// A source over a file, opened now.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`input::Source::from_file`]: [`ErrorCode::Io`].
    #[staticmethod]
    fn from_file(py: Python<'_>, file: PathBuf) -> PyResult<Self> {
        let options = record!(FileSourceOptions { file: file });
        py.detach(|| input::Source::from_file(&options))
            .map(|source| Self(source, None))
            .into_py_result()
    }

    /// A source over a binary file object, read by `seek` and `read` one call at a time in kept 16 KiB windows, up to
    /// 512 KiB; a byte changed after being read may not be read again. One that cannot seek fails `Document.open` with
    /// `NotSeekable`.
    ///
    /// # Errors
    ///
    /// A `TypeError` unless `read` gives `bytes` and `seek` an integer; an `OverflowError` if that is negative or too
    /// large; what `read`, `seekable` or `seek` raises.
    #[staticmethod]
    fn from_reader(reader: &Bound<'_, PyAny>) -> PyResult<Self> {
        // Raised after the probe, so a `read` giving text raises `TypeError` first.
        let seekable = reader
            .call_method0("seekable")
            .and_then(|answer| answer.is_truthy());
        let seek = |offset: u64, whence: u8| {
            reader
                .call_method1("seek", (offset, whence))?
                .extract::<u64>()
        };
        // The position to return to, and the size.
        let span = if matches!(seekable, Ok(true)) {
            Some((seek(0, 1)?, seek(0, 2)?))
        } else {
            None
        };
        let size = span.map(|(_, end)| end);
        // At the end if it seeks, so it reads nothing.
        let probe = if size.is_some() { WINDOW } else { 0 };
        drop(
            reader
                .call_method1("read", (probe,))?
                .cast_into::<PyBytes>()?,
        );
        let _: bool = seekable?;
        if let Some((start, _)) = span {
            let _: u64 = seek(start, 0)?;
        }
        let kept = Arc::new(Reader {
            file: reader.clone().unbind(),
            size,
            windows: Mutex::new(Vec::new()),
        });
        let read_at: Arc<dyn ReadAt> = Arc::<Reader>::clone(&kept);
        let options = record!(ReadAtSourceOptions {
            forward_only: size.is_none()
        });
        input::Source::from_read_at(&read_at, &options)
            .map(|source| Self(source, Some(kept)))
            .into_py_result()
    }

    /// Visits the file object, which only this visits.
    ///
    /// # Errors
    ///
    /// What the visit gives.
    #[pyo3(name = "__traverse__")]
    fn traverse(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(self.1.as_ref().map(|reader| &reader.file))
    }
}

/// Text in one font and color, its place in points from the top-left.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(PartialEq)]
struct TextSpan {
    /// The color.
    #[pyo3(get)]
    color: String,
    /// The font name.
    #[pyo3(get)]
    font: String,
    /// The font size in points.
    #[pyo3(get)]
    font_size: f64,
    /// The height.
    #[pyo3(get)]
    height: f64,
    /// The opacity.
    #[pyo3(get)]
    opacity: f64,
    /// The text.
    #[pyo3(get)]
    text: String,
    /// The width.
    #[pyo3(get)]
    width: f64,
    /// The left edge.
    #[pyo3(get)]
    x: f64,
    /// The top edge.
    #[pyo3(get)]
    y: f64,
}

#[pymethods]
impl TextSpan {
    /// `TextSpan(text=..., ...)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(
            slf,
            "TextSpan",
            &[
                "text",
                "font",
                "font_size",
                "color",
                "opacity",
                "layer",
                "x",
                "y",
                "width",
                "height",
            ],
        )
    }

    /// The layer it is drawn on: `None`, as not yet read.
    #[getter]
    fn layer<'py>(slf: &Bound<'py, Self>) -> Borrowed<'py, 'py, PyNone> {
        PyNone::get(slf.py())
    }
}

/// A page's text spans, iterated.
#[pyclass(frozen, module = "starlightpdf")]
struct TextSpans(extract::TextSpans);

#[pymethods]
impl TextSpans {
    /// Itself.
    const fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// The next span.
    ///
    /// # Errors
    ///
    /// A `PdfError` from [`extract::TextSpans::next`]: [`ErrorCode::DocumentClosed`].
    fn __next__(&self, py: Python<'_>) -> PyResult<Option<TextSpan>> {
        py.detach(|| self.0.next())
            .map(|found| {
                found.map(|span| TextSpan {
                    color: span.color,
                    font: span.font,
                    font_size: span.font_size,
                    height: span.height,
                    opacity: span.opacity,
                    text: span.text,
                    width: span.width,
                    x: span.x,
                    y: span.y,
                })
            })
            .into_py_result()
    }
}

/// A signature check.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(Eq, PartialEq)]
struct Verification {
    /// Changes after signing: `"Allowed"`, `"Disallowed"` or `"Unchanged"`.
    #[pyo3(get)]
    changes: &'static str,
    /// The signed bytes are unchanged.
    #[pyo3(get)]
    intact: bool,
    /// The signer certificate's revocation status, such as `"Unknown"`.
    #[pyo3(get)]
    revocation: &'static str,
    /// The chain reaches a trusted root.
    #[pyo3(get)]
    trusted: bool,
}

#[pymethods]
impl Verification {
    /// The hash of its fields.
    ///
    /// # Errors
    ///
    /// When getting or hashing a field raises.
    fn __hash__(slf: &Bound<'_, Self>) -> PyResult<isize> {
        hashed(slf, VERIFICATION)
    }

    /// `Verification(intact=..., ...)`.
    ///
    /// # Errors
    ///
    /// When getting or showing a field raises.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "Verification", VERIFICATION)
    }
}

/// A sink over `callable`, and the callback keeping what it raises.
///
/// # Errors
///
/// None: [`output::Sink::from_append`] never fails.
fn appending(callable: Py<PyAny>) -> PyResult<(output::Sink, Arc<Callback>)> {
    let callback = Arc::new(Callback::new(callable));
    let shared: Arc<dyn Append> = Arc::<Callback>::clone(&callback);
    output::Sink::from_append(&shared, &AppendSinkOptions::default())
        .map(|sink| (sink, callback))
        .into_py_result()
}

/// Calls `starlightpdf::capabilities`; each capability's name.
#[pyfunction]
fn capabilities() -> Vec<&'static str> {
    starlightpdf::capabilities()
        .into_iter()
        .map(Capability::name)
        .collect()
}

/// `result`, unless a callback raised or a [`Reader`] raised other than an `Exception`.
///
/// # Errors
///
/// What a [`Reader`] raised unless an `Exception`; else the first exception a callback raised; else `result`'s
/// error as a `PdfError`.
fn checked<T>(
    result: Result<T, starlightpdf::PdfError>,
    callbacks: &[Option<&Callback>],
) -> PyResult<T> {
    let converted = result.into_py_result();
    let first = callbacks
        .iter()
        .flatten()
        .fold(None, |first: Option<PyErr>, callback| {
            let taken = callback.take();
            first.or(taken)
        });
    Python::attach(|py| match converted {
        Err(base) if !base.is_instance_of::<PyException>(py) => Err(base),
        other => first.map_or(other, Err),
    })
}

/// The hash of the tuple of `slf`'s `fields`.
///
/// # Errors
///
/// When getting or hashing a field raises.
fn hashed<T>(slf: &Bound<'_, T>, fields: &[&str]) -> PyResult<isize> {
    let values = fields
        .iter()
        .map(|field| slf.as_any().getattr(*field))
        .collect::<PyResult<Vec<_>>>()?;
    PyTuple::new(slf.py(), values)?.hash()
}

/// Calls `starlightpdf::header_version`.
///
/// # Errors
///
/// A `PdfError` [`ErrorCode::InvalidHeader`] unless `data` begins `%PDF-1.n` or `%PDF-2.n`, n a digit, then CR or LF.
#[pyfunction]
fn header_version(data: &[u8]) -> PyResult<(u8, u8)> {
    starlightpdf::header_version(data)
        .map(|version| (version.major, version.minor))
        .into_py_result()
}

/// The frames of the image file `source`, a JPEG, PNG or TIFF, read without decoding samples.
///
/// # Errors
///
/// A `PdfError` from [`images::image_frames`]: [`ErrorCode::Io`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`], [`ErrorCode::Unsupported`].
#[pyfunction]
fn image_frames(py: Python<'_>, source: &Bound<'_, Source>) -> PyResult<ImageFrames> {
    let file = &source.get().0;
    py.detach(|| images::image_frames(file))
        .map(|frames| ImageFrames {
            frames,
            source: source.clone().unbind(),
        })
        .into_py_result()
}

/// The `starlightpdf` module.
///
/// # Errors
///
/// When adding an item to the module raises.
#[pymodule(name = "starlightpdf")]
fn init(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("PdfError", module.py().get_type::<PdfError>())?;
    module.add_class::<Annotation>()?;
    module.add_class::<AnnotationInfo>()?;
    module.add_class::<Annotations>()?;
    module.add_class::<Block>()?;
    module.add_class::<Blocks>()?;
    module.add_class::<Bookmark>()?;
    module.add_class::<BookmarkInfo>()?;
    module.add_class::<Bookmarks>()?;
    module.add_class::<Deviation>()?;
    module.add_class::<Deviations>()?;
    module.add_class::<Document>()?;
    module.add_class::<Documents>()?;
    module.add_class::<Encryption>()?;
    module.add_class::<Field>()?;
    module.add_class::<FieldInfo>()?;
    module.add_class::<Fields>()?;
    module.add_class::<Font>()?;
    module.add_class::<FontInfo>()?;
    module.add_class::<Hit>()?;
    module.add_class::<Hits>()?;
    module.add_class::<ImageFrame>()?;
    module.add_class::<ImageFrames>()?;
    module.add_class::<InfoDictionary>()?;
    module.add_class::<Matrix>()?;
    module.add_class::<ObjectId>()?;
    module.add_class::<Page>()?;
    module.add_class::<Pages>()?;
    module.add_class::<PendingSignature>()?;
    module.add_class::<Rect>()?;
    module.add_class::<ResourcePolicy>()?;
    module.add_class::<SaveReport>()?;
    module.add_class::<Signature>()?;
    module.add_class::<SignatureInfo>()?;
    module.add_class::<Signatures>()?;
    module.add_class::<Sink>()?;
    module.add_class::<Size>()?;
    module.add_class::<Source>()?;
    module.add_class::<TextSpan>()?;
    module.add_class::<TextSpans>()?;
    module.add_class::<Verification>()?;
    module.add_function(wrap_pyfunction!(capabilities, module)?)?;
    module.add_function(wrap_pyfunction!(header_version, module)?)?;
    module.add_function(wrap_pyfunction!(image_frames, module)?)?;
    module.add_function(wrap_pyfunction!(library_version, module)?)
}

/// Calls `starlightpdf::library_version`.
#[pyfunction]
const fn library_version() -> &'static str {
    starlightpdf::library_version()
}

/// `given`, if any, as a `T`; see [`whole`].
///
/// # Errors
///
/// As [`whole`].
fn maybe_whole<'py, T>(
    given: Option<&Bound<'py, PyAny>>,
    operation: &str,
    name: &str,
) -> PyResult<Option<T>>
where
    T: FromPyObjectOwned<'py>,
{
    given.map(|found| whole(found, operation, name)).transpose()
}

/// No layers from `given`, counted, not copied; a `TypeError` unless a list or tuple, as in JavaScript an array,
/// and `NotImplemented` from `operation` for any layer, as none can be made yet.
///
/// # Errors
///
/// A `TypeError` unless `given` is a list or tuple; a `PdfError` [`ErrorCode::NotImplemented`] for any layer.
fn no_layers<T>(given: Option<Bound<'_, PyAny>>, operation: &str) -> PyResult<Vec<T>> {
    let count = match given {
        None => 0,
        Some(layers) => {
            if let Ok(list) = layers.cast::<PyList>() {
                list.len()
            } else if let Ok(tuple) = layers.cast::<PyTuple>() {
                tuple.len()
            } else {
                return Err(PyTypeError::new_err(
                    "hidden_layers must be a list or tuple",
                ));
            }
        }
    };
    if count > 0 {
        return Err(pdf_error(
            ErrorCode::NotImplemented,
            operation,
            "no implementation yet",
            None,
            None,
            None,
        ));
    }
    Ok(Vec::new())
}

/// `PdfError` `InvalidArgument` from `operation`: argument `name` out of range.
fn out_of_range(operation: &str, name: &str) -> PyErr {
    pdf_error(
        ErrorCode::InvalidArgument,
        operation,
        &format!("{name} out of range"),
        None,
        None,
        None,
    )
}

/// The page at `index` of `document`.
///
/// # Errors
///
/// As [`document::Document::page`].
fn page_at(
    document: &document::Document,
    index: u32,
) -> Result<page::Page, starlightpdf::PdfError> {
    document.page(&record!(PageOptions { index: index }))
}

/// A `PdfError` with these details.
fn pdf_error(
    code: ErrorCode,
    operation: &str,
    message: &str,
    offset: Option<u64>,
    object_number: Option<u32>,
    io_cause: Option<io::ErrorKind>,
) -> PyErr {
    Python::attach(|py| {
        let raised = PdfError::new_err(format!("{operation}: {message}"));
        let value = raised.value(py);
        let cause = io_cause.map(|kind| PyErr::from(io::Error::from(kind)).into_value(py));
        value
            .setattr("code", code.name())
            .and_then(|()| value.setattr("number", code.number()))
            .and_then(|()| value.setattr("message", message))
            .and_then(|()| value.setattr("operation", operation))
            .and_then(|()| value.setattr("offset", offset))
            .and_then(|()| value.setattr("object_number", object_number))
            .and_then(|()| value.setattr("io_cause", cause))
            .map_or_else(|failure| failure, |()| raised)
    })
}

/// `ClassName(field=repr, ...)` of `slf`'s `fields`.
///
/// # Errors
///
/// When getting or showing a field raises.
fn shown<T>(slf: &Bound<'_, T>, name: &str, fields: &[&str]) -> PyResult<String> {
    let mut parts = Vec::with_capacity(fields.len());
    for field in fields {
        let found = slf.as_any().getattr(*field)?.repr()?;
        parts.push(format!("{field}={found}"));
    }
    Ok(format!("{name}({})", parts.join(", ")))
}

/// Takes an append `sink` for one call of `operation`, until the guard drops; the core takes
/// the others.
///
/// # Errors
///
/// A `PdfError` [`ErrorCode::Busy`] while another call has it.
fn taken<'sink>(sink: &'sink Sink, operation: &str) -> PyResult<Option<InUse<'sink>>> {
    match sink.0 {
        Sinking::Append(_, ref busy) => busy
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .map(|_free| Some(InUse(busy)))
            .map_err(|_held| {
                pdf_error(
                    ErrorCode::Busy,
                    operation,
                    "document busy",
                    None,
                    None,
                    None,
                )
            }),
        Sinking::Core(_) => Ok(None),
    }
}

/// The core sink for one call over `sink`, and for an append sink the callback keeping what
/// that call's callable raised, so calls sharing `sink` never take each other's exception.
///
/// # Errors
///
/// None, as [`appending`].
fn target(py: Python<'_>, sink: &Sink) -> PyResult<(output::Sink, Option<Arc<Callback>>)> {
    match sink.0 {
        Sinking::Append(ref append, _) => {
            appending(append.clone_ref(py)).map(|(each, callback)| (each, Some(callback)))
        }
        Sinking::Core(ref core) => Ok((core.clone(), None)),
    }
}

/// `(major, minor)` as a version; see [`whole`].
///
/// # Errors
///
/// A `TypeError` unless `given` is a tuple of two integers; a `PdfError` [`ErrorCode::InvalidArgument`] for a part outside 0 to 255.
fn to_version(given: &Bound<'_, PyAny>, operation: &str) -> PyResult<Version> {
    let (major, minor): (Bound<'_, PyAny>, Bound<'_, PyAny>) = given.extract()?;
    let mut version = Version::default();
    version.major = whole(&major, operation, "version")?;
    version.minor = whole(&minor, operation, "version")?;
    Ok(version)
}

/// The value `given` names; a `ValueError` for none.
///
/// # Errors
///
/// A `ValueError` when `given` names no `T`.
fn value<T>(given: &str) -> PyResult<T>
where
    T: FromStr<Err = starlightpdf::PdfError>,
{
    given.parse().map_err(|error: starlightpdf::PdfError| {
        PyValueError::new_err(String::from(error.message()))
    })
}

/// The values `given` names; a `ValueError` for an unknown name.
///
/// # Errors
///
/// A `ValueError` for an unknown name.
fn values<T>(given: &[String]) -> PyResult<Vec<T>>
where
    T: FromStr<Err = starlightpdf::PdfError>,
{
    given.iter().map(|each| value(each)).collect()
}

/// `given` as a `T`: `TypeError` for no integer, `InvalidArgument` from `operation` for one a `T`
/// can't hold, as in JavaScript.
///
/// # Errors
///
/// A `TypeError` for no integer; a `PdfError` [`ErrorCode::InvalidArgument`] from `operation` for one a `T` cannot hold.
fn whole<'py, T>(given: &Bound<'py, PyAny>, operation: &str, name: &str) -> PyResult<T>
where
    T: FromPyObjectOwned<'py>,
{
    given.extract::<T>().map_err(|failed| {
        let error: PyErr = failed.into();
        if error.is_instance_of::<PyOverflowError>(given.py()) {
            out_of_range(operation, name)
        } else {
            error
        }
    })
}

/// `given`, a list of integers, as `T`s; see [`whole`].
///
/// # Errors
///
/// A `TypeError` unless `given` is a sequence of integers; a `PdfError` [`ErrorCode::InvalidArgument`] for one a `T` cannot hold.
fn wholes<'py, T>(given: &Bound<'py, PyAny>, operation: &str, name: &str) -> PyResult<Vec<T>>
where
    T: FromPyObjectOwned<'py>,
{
    given
        .extract::<Vec<Bound<'py, PyAny>>>()?
        .iter()
        .map(|each| whole(each, operation, name))
        .collect()
}
