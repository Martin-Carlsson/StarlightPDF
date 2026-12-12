//! Python binding.

#![forbid(unsafe_code)]

extern crate alloc;

use alloc::sync::Arc;
use core::str::FromStr;
use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use pyo3::create_exception;
use pyo3::exceptions::{PyException, PyOverflowError, PyTypeError, PyValueError};
use pyo3::prelude::{
    Bound, FromPyObjectOwned, Py, PyAny, PyAnyMethods as _, PyDictMethods, PyErr,
    PyListMethods as _, PyModule, PyModuleMethods as _, PyRef, PyResult, PyTupleMethods as _,
    Python, pyclass, pyfunction, pymethods, pymodule, wrap_pyfunction,
};
use pyo3::pybacked::PyBackedBytes;
use pyo3::types::{PyBool, PyBytes, PyDict, PyList, PyNone, PyTuple};
use starlightpdf::annotations::{AddAnnotationOptions, DeleteAnnotationOptions};
use starlightpdf::arrange::{InsertBlankPageOptions, SplitOptions};
use starlightpdf::document::{CreateOptions, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::drawing::DrawImageOptions;
use starlightpdf::edit::ApplyRedactionsOptions;
use starlightpdf::input::{FileSourceOptions, ReadAt, ReadAtSourceOptions};
use starlightpdf::limits::ResourcePolicyOptions;
use starlightpdf::metadata::SetInfoDictionaryOptions;
use starlightpdf::objects::{ObjectOptions, StreamDataOptions};
use starlightpdf::output::{Append, AppendSinkOptions, FileSinkOptions, MemorySinkOptions};
use starlightpdf::page::BoundaryOptions;
use starlightpdf::progress::Progress;
use starlightpdf::rendering::RenderOptions;
use starlightpdf::{
    Capability, ErrorCode, Version, annotations, compliance, document, input, limits, objects,
    output, page,
};

create_exception!(
    starlightpdf,
    PdfError,
    PyException,
    "Every failure; carries `code`, `number`, `message`, `operation`, `offset`, `object_number` and `io_cause`, `None` when unknown."
);

/// A [`Deviation`]'s fields.
const DEVIATION: &[&str] = &["clause", "message", "object_number", "offset", "page"];

/// An [`InfoDictionary`]'s entries.
const INFO: &[&str] = &[
    "title", "author", "subject", "keywords", "creator", "producer", "created", "modified",
];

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

/// Keyword arguments a method takes as `**options`.
struct Keywords<'py>(Option<Bound<'py, PyDict>>);

impl<'py> Keywords<'py> {
    /// The value of `key`, or `default` when not given.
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
    fn integer<T>(&self, key: &str, operation: &str) -> PyResult<Option<T>>
    where
        T: FromPyObjectOwned<'py>,
    {
        self.get::<Option<Bound<'py, PyAny>>>(key, None)?
            .map(|found| whole(&found, operation, key))
            .transpose()
    }

    /// `given`, failing with `TypeError` on a key not in `known`.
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

/// Input with a size and reads at an offset.
#[pyclass(frozen, module = "starlightpdf")]
struct Source(input::Source);

#[pymethods]
impl Source {
    /// A source over `bytes`, shared, not copied.
    #[staticmethod]
    fn from_bytes(bytes: Bound<'_, PyBytes>) -> PyResult<Self> {
        let read_at: Arc<dyn ReadAt> = Arc::new(Bytes(PyBackedBytes::from(bytes)));
        input::Source::from_read_at(&read_at, &ReadAtSourceOptions::default())
            .map(Self)
            .map_err(|error| to_py(&error))
    }

    /// A source over a file, opened now.
    #[staticmethod]
    fn from_file(py: Python<'_>, file: PathBuf) -> PyResult<Self> {
        let mut options = FileSourceOptions::default();
        options.file = file;
        py.detach(|| input::Source::from_file(&options))
            .map(Self)
            .map_err(|error| to_py(&error))
    }
}

/// Output that only appends.
#[pyclass(frozen, module = "starlightpdf")]
struct Sink(Sinking);

/// What a [`Sink`] writes to.
enum Sinking {
    /// The caller's callable; each call gets its own core sink over it.
    Append(Py<PyAny>),
    /// A core sink.
    Core(output::Sink),
}

#[pymethods]
impl Sink {
    /// A sink that calls `append` with each write's bytes.
    #[staticmethod]
    const fn from_append(append: Py<PyAny>) -> Self {
        Self(Sinking::Append(append))
    }

    /// A sink over a file, replaced only when a save succeeds.
    #[staticmethod]
    fn from_file(file: PathBuf) -> PyResult<Self> {
        let mut options = FileSinkOptions::default();
        options.file = file;
        output::Sink::from_file(&options)
            .map(|sink| Self(Sinking::Core(sink)))
            .map_err(|error| to_py(&error))
    }

    /// A sink that holds its bytes in memory, for `take_bytes`.
    #[staticmethod]
    fn in_memory() -> PyResult<Self> {
        output::Sink::in_memory(&MemorySinkOptions::default())
            .map(|sink| Self(Sinking::Core(sink)))
            .map_err(|error| to_py(&error))
    }

    /// Takes the bytes appended so far, copied into `bytes`, leaving the sink empty.
    fn take_bytes<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        target(py, self)?
            .0
            .take_bytes()
            .map(|bytes| PyBytes::new(py, &bytes))
            .map_err(|error| to_py(&error))
    }
}

/// Limits shared by the documents opened with it.
#[pyclass(frozen, module = "starlightpdf")]
struct ResourcePolicy(limits::ResourcePolicy);

#[pymethods]
impl ResourcePolicy {
    /// A policy; `None` means a safe library default.
    #[new]
    #[pyo3(signature = (*, decoded_limit = None, depth_limit = None, object_limit = None, warning_limit = None))]
    fn new(
        decoded_limit: Option<&Bound<'_, PyAny>>,
        depth_limit: Option<&Bound<'_, PyAny>>,
        object_limit: Option<&Bound<'_, PyAny>>,
        warning_limit: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        /// The operation.
        const NEW: &str = "ResourcePolicy.new";
        let mut options = ResourcePolicyOptions::default();
        options.decoded_limit = maybe_whole(decoded_limit, NEW, "decoded_limit")?;
        options.depth_limit = maybe_whole(depth_limit, NEW, "depth_limit")?;
        options.object_limit = maybe_whole(object_limit, NEW, "object_limit")?;
        options.warning_limit = maybe_whole(warning_limit, NEW, "warning_limit")?;
        limits::ResourcePolicy::new(&options)
            .map(Self)
            .map_err(|error| to_py(&error))
    }
}

/// An indirect object's number and generation.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(Eq, PartialEq)]
struct ObjectId(objects::ObjectId);

#[pymethods]
impl ObjectId {
    /// The hash of `(number, generation)`.
    fn __hash__(slf: &Bound<'_, Self>) -> PyResult<isize> {
        hashed(slf, &["number", "generation"])
    }

    /// `ObjectId(number=N, generation=G)`.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "ObjectId", &["number", "generation"])
    }

    /// The generation number.
    #[getter]
    const fn generation(&self) -> u16 {
        self.0.generation
    }

    /// An object id.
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
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "Rect", &["x", "y", "width", "height"])
    }
}

/// An annotation's kind, place in points from the top-left, colour and quadrilaterals.
#[pyclass(eq, frozen, module = "starlightpdf")]
#[derive(PartialEq)]
struct AnnotationInfo {
    /// A redaction mark's interior colour, else the colour; empty for none.
    #[pyo3(get)]
    color: String,
    /// The height.
    #[pyo3(get)]
    height: f64,
    /// The kind, such as `"Redact"`.
    #[pyo3(get)]
    kind: &'static str,
    /// Eight numbers per quadrilateral.
    #[pyo3(get)]
    quads: Vec<f64>,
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
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(
            slf,
            "AnnotationInfo",
            &["kind", "x", "y", "width", "height", "quads", "color"],
        )
    }
}

/// An annotation on a page.
#[pyclass(frozen, module = "starlightpdf")]
struct Annotation(annotations::Annotation);

#[pymethods]
impl Annotation {
    /// Removes the annotation and its popup from the page; a popup or a form field's widget fails `InvalidArgument`.
    fn delete(&self, py: Python<'_>) -> PyResult<()> {
        py.detach(|| self.0.delete(&DeleteAnnotationOptions::default()))
            .map_err(|error| to_py(&error))
    }

    /// Its kind, place, colour and quadrilaterals.
    #[getter]
    fn info(&self, py: Python<'_>) -> PyResult<AnnotationInfo> {
        let found = py.detach(|| self.0.info()).map_err(|error| to_py(&error))?;
        Ok(AnnotationInfo {
            color: found.color,
            height: found.height,
            kind: found.kind.name(),
            quads: found.quads,
            width: found.width,
            x: found.x,
            y: found.y,
        })
    }
}

/// A page's annotations, iterated.
#[pyclass(frozen, module = "starlightpdf")]
struct Annotations(annotations::Annotations);

#[pymethods]
impl Annotations {
    /// Itself.
    const fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// The next annotation.
    fn __next__(&self) -> PyResult<Option<Annotation>> {
        self.0
            .next()
            .map(|found| found.map(Annotation))
            .map_err(|error| to_py(&error))
    }
}

/// A page.
#[pyclass(frozen, module = "starlightpdf")]
struct Page(page::Page);

#[pymethods]
impl Page {
    /// Adds an annotation; only `kind="Redact"` is implemented.
    #[pyo3(signature = (data, **keywords))]
    fn add_annotation(
        &self,
        py: Python<'_>,
        data: Option<&Source>,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<Annotation> {
        let given = Keywords::new(
            keywords,
            &["color", "height", "kind", "quads", "width", "x", "y"],
        )?;
        let mut options = AddAnnotationOptions::default();
        options.color = given.get("color", String::new())?;
        options.height = given.get("height", 0.0_f64)?;
        options.kind = value(&given.get("kind", String::from("Note"))?)?;
        options.quads = given.get("quads", Vec::new())?;
        options.width = given.get("width", 0.0_f64)?;
        options.x = given.get("x", 0.0_f64)?;
        options.y = given.get("y", 0.0_f64)?;
        py.detach(|| self.0.add_annotation(data.map(|each| &each.0), &options))
            .map(Annotation)
            .map_err(|error| to_py(&error))
    }

    /// The annotations, links included.
    #[getter]
    fn annotations(&self, py: Python<'_>) -> PyResult<Annotations> {
        py.detach(|| self.0.annotations())
            .map(Annotations)
            .map_err(|error| to_py(&error))
    }

    /// The boundary `kind`: `"Art"`, `"Bleed"`, `"Crop"`, `"Media"` or `"Trim"`.
    #[pyo3(signature = (*, kind = "Crop"))]
    fn boundary(&self, py: Python<'_>, kind: &str) -> PyResult<Rect> {
        let mut options = BoundaryOptions::default();
        options.kind = value(kind)?;
        py.detach(|| self.0.boundary(&options))
            .map(|rect| Rect {
                height: rect.height,
                width: rect.width,
                x: rect.x,
                y: rect.y,
            })
            .map_err(|error| to_py(&error))
    }

    /// Draws `image`, `mask` its soft mask, in `layer`, of which none can exist yet; `x`, `y` in points from the
    /// top-left.
    #[pyo3(signature = (image, mask = None, layer = None, **keywords))]
    fn draw_image(
        &self,
        py: Python<'_>,
        image: &Source,
        mask: Option<&Source>,
        layer: Option<&Bound<'_, PyNone>>,
        keywords: Option<Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        let _: Option<&Bound<'_, PyNone>> = layer;
        let given = Keywords::new(
            keywords,
            &[
                "format",
                "frame",
                "height",
                "ignore_orientation",
                "opacity",
                "width",
                "x",
                "y",
            ],
        )?;
        let mut options = DrawImageOptions::default();
        options.format = given
            .get::<Option<String>>("format", None)?
            .map(|format| value(&format))
            .transpose()?;
        options.frame = given.integer("frame", "Page.draw_image")?.unwrap_or(0);
        options.height = given.get("height", None)?;
        options.ignore_orientation = given.get("ignore_orientation", false)?;
        options.opacity = given.get("opacity", None)?;
        options.width = given.get("width", None)?;
        options.x = given.get("x", 0.0_f64)?;
        options.y = given.get("y", 0.0_f64)?;
        py.detach(|| {
            self.0
                .draw_image(&image.0, mask.map(|each| &each.0), None, &options)
        })
        .map_err(|error| to_py(&error))
    }

    /// The page object's id.
    #[getter]
    fn id(&self, py: Python<'_>) -> PyResult<ObjectId> {
        py.detach(|| self.0.id())
            .map(ObjectId)
            .map_err(|error| to_py(&error))
    }

    /// Writes the page as displayed to `sink` as an image; `progress(done, total)`, a `total` of 0
    /// meaning not yet known, returns `True` to go on; anything else cancels.
    /// `hidden_layers` must be empty, as no layer can exist yet.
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
        let given = Keywords::new(
            keywords,
            &[
                "color_space",
                "fit",
                "format",
                "hidden_layers",
                "quality",
                "resolution",
                "usage",
            ],
        )?;
        let mut options = RenderOptions::default();
        options.color_space = value(&given.get("color_space", String::from("Rgb"))?)?;
        options.fit = given.integer("fit", RENDER)?;
        options.format = value(&given.get("format", String::from("Png"))?)?;
        options.quality = given.integer("quality", RENDER)?;
        options.resolution = given.integer("resolution", RENDER)?;
        options.usage = value(&given.get("usage", String::from("Display"))?)?;
        // Counted, not copied; a list or tuple, as in JavaScript an array.
        let hidden: Option<Bound<'_, PyAny>> = given.get("hidden_layers", None)?;
        let count = match hidden {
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
                RENDER,
                "no implementation yet",
                None,
                None,
                None,
            ));
        }
        let callback = progress.map(Callback::new);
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

    /// The rotation in degrees clockwise: 0, 90, 180 or 270.
    #[getter]
    fn rotation(&self, py: Python<'_>) -> PyResult<u16> {
        py.detach(|| self.0.rotation())
            .map_err(|error| to_py(&error))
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
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(
            slf,
            "Encryption",
            &["cipher", "certificate", "restrictions"],
        )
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
    fn __hash__(slf: &Bound<'_, Self>) -> PyResult<isize> {
        hashed(slf, DEVIATION)
    }

    /// `Deviation(clause=..., ...)`.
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
            .map_err(|error| to_py(&error))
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
    fn __hash__(slf: &Bound<'_, Self>) -> PyResult<isize> {
        hashed(slf, INFO)
    }

    /// `InfoDictionary(title=..., ...)`.
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "InfoDictionary", INFO)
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
    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        shown(slf, "SaveReport", &["length", "broken_signatures"])
    }
}

/// Documents, iterated.
#[pyclass(frozen, module = "starlightpdf")]
struct Documents(document::Documents);

#[pymethods]
impl Documents {
    /// Itself.
    const fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// The next document.
    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Document>> {
        py.detach(|| self.0.next())
            .map(|found| found.map(|document| Document { document }))
            .map_err(|error| to_py(&error))
    }
}

/// An open PDF.
#[pyclass(frozen, module = "starlightpdf")]
struct Document {
    /// The open document.
    document: document::Document,
}

#[pymethods]
impl Document {
    /// Itself, for `with`.
    const fn __enter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    /// Closes the document at the end of `with`; suppresses no exception.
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

    /// Removes the content under redaction marks, then the marks; `pages` `None` all, empty none;
    /// `progress(done, total)` returns `True` to go on; anything else cancels.
    #[pyo3(signature = (progress = None, *, pages = None))]
    fn apply_redactions(
        &self,
        py: Python<'_>,
        progress: Option<Py<PyAny>>,
        pages: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        let mut options = ApplyRedactionsOptions::default();
        options.pages = pages
            .map(|given| wholes(given, "Document.apply_redactions", "pages"))
            .transpose()?;
        let callback = progress.map(Callback::new);
        let result = py.detach(|| {
            self.document.apply_redactions(
                callback.as_ref().map::<&dyn Progress, _>(|each| each),
                &options,
            )
        });
        checked(result, &[callback.as_ref()])
    }

    /// The catalog's id.
    #[getter]
    fn catalog(&self, py: Python<'_>) -> PyResult<ObjectId> {
        py.detach(|| self.document.catalog())
            .map(ObjectId)
            .map_err(|error| to_py(&error))
    }

    /// Closes the document: later calls on it and its pages fail `DocumentClosed`.
    fn close(&self, py: Python<'_>) -> PyResult<()> {
        py.detach(|| self.document.close(&document::CloseOptions::default()))
            .map_err(|error| to_py(&error))
    }

    /// An empty document; `version` is `(major, minor)`, `None` 2.0.
    #[staticmethod]
    #[pyo3(signature = (policy = None, *, version = None))]
    fn create(
        py: Python<'_>,
        policy: Option<&ResourcePolicy>,
        version: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Self> {
        let mut options = CreateOptions::default();
        options.version = version
            .map(|given| to_version(given, "Document.create"))
            .transpose()?;
        py.detach(|| document::Document::create(policy.map(|given| &given.0), &options))
            .map(|document| Self { document })
            .map_err(|error| to_py(&error))
    }

    /// The number of warnings beyond the policy's limit, not kept.
    #[getter]
    fn dropped_warnings(&self, py: Python<'_>) -> PyResult<u64> {
        py.detach(|| self.document.dropped_warnings())
            .map_err(|error| to_py(&error))
    }

    /// How the document is protected.
    #[getter]
    fn encryption(&self, py: Python<'_>) -> PyResult<Encryption> {
        let found = py
            .detach(|| self.document.encryption())
            .map_err(|error| to_py(&error))?;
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

    /// Whether the document differs from its source: an edit, or made by `create` or `split`.
    #[getter]
    fn has_changes(&self, py: Python<'_>) -> PyResult<bool> {
        py.detach(|| self.document.has_changes())
            .map_err(|error| to_py(&error))
    }

    /// The document information dictionary.
    #[getter]
    fn info_dictionary(&self, py: Python<'_>) -> PyResult<InfoDictionary> {
        py.detach(|| self.document.info_dictionary())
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
            .map_err(|error| to_py(&error))
    }

    /// Inserts a page of `width` by `height` points, `None` A4, at `index`, `None` the end.
    #[pyo3(signature = (*, width = None, height = None, index = None))]
    fn insert_blank_page(
        &self,
        py: Python<'_>,
        width: Option<f64>,
        height: Option<f64>,
        index: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<Page> {
        let mut options = InsertBlankPageOptions::default();
        options.height = height;
        options.index = maybe_whole(index, "Document.insert_blank_page", "index")?;
        options.width = width;
        py.detach(|| self.document.insert_blank_page(&options))
            .map(Page)
            .map_err(|error| to_py(&error))
    }

    /// The object `object_id` as PDF syntax; a stream's dictionary only.
    #[pyo3(signature = (object_id, /))]
    fn object(&self, py: Python<'_>, object_id: &ObjectId) -> PyResult<String> {
        let mut options = ObjectOptions::default();
        options.id = object_id.0;
        py.detach(|| self.document.object(&options))
            .map_err(|error| to_py(&error))
    }

    /// Opens `source`.
    #[staticmethod]
    #[pyo3(signature = (source, policy = None, *, strict = false, password = ""))]
    fn open(
        py: Python<'_>,
        source: &Source,
        policy: Option<&ResourcePolicy>,
        strict: bool,
        password: &str,
    ) -> PyResult<Self> {
        let mut options = OpenOptions::default();
        password.clone_into(&mut options.password);
        options.strict = strict;
        py.detach(|| document::Document::open(&source.0, policy.map(|given| &given.0), &options))
            .map(|document| Self { document })
            .map_err(|error| to_py(&error))
    }

    /// The page at `index`, from 0.
    #[pyo3(signature = (*, index))]
    fn page(&self, py: Python<'_>, index: &Bound<'_, PyAny>) -> PyResult<Page> {
        let mut options = PageOptions::default();
        options.index = whole(index, "Document.page", "index")?;
        py.detach(|| self.document.page(&options))
            .map(Page)
            .map_err(|error| to_py(&error))
    }

    /// The number of pages.
    #[getter]
    fn page_count(&self, py: Python<'_>) -> PyResult<u32> {
        py.detach(|| self.document.page_count())
            .map_err(|error| to_py(&error))
    }

    /// Writes the document to `sink`; `progress(done, total)` returns `True` to go on; anything
    /// else cancels.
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
        let given = Keywords::new(
            keywords,
            &[
                "allow_loss",
                "break_signatures",
                "cipher",
                "color_space",
                "image_quality",
                "image_resolution",
                "mode",
                "optimizations",
                "owner_password",
                "recipients",
                "restrictions",
                "standards",
                "user_password",
                "version",
            ],
        )?;
        let mut options = SaveOptions::default();
        options.allow_loss = given.get("allow_loss", false)?;
        options.break_signatures = given.get("break_signatures", false)?;
        options.cipher = given
            .get::<Option<String>>("cipher", None)?
            .map(|cipher| value(&cipher))
            .transpose()?;
        options.color_space = given
            .get::<Option<String>>("color_space", None)?
            .map(|space| value(&space))
            .transpose()?;
        options.image_quality = given.integer("image_quality", SAVE)?;
        options.image_resolution = given.integer("image_resolution", SAVE)?;
        options.mode = value(&given.get("mode", String::from("Rewrite"))?)?;
        options.optimizations = values(&given.get("optimizations", Vec::new())?)?;
        options.owner_password = given.get("owner_password", String::new())?;
        options.recipients = given.get("recipients", Vec::new())?;
        options.restrictions = values(&given.get("restrictions", Vec::new())?)?;
        options.standards = values(&given.get("standards", Vec::new())?)?;
        options.user_password = given.get("user_password", String::new())?;
        options.version = given
            .get::<Option<Bound<'_, PyAny>>>("version", None)?
            .map(|found| to_version(&found, SAVE))
            .transpose()?;
        let callback = progress.map(Callback::new);
        let (target, raising) = target(py, sink)?;
        let result = py.detach(|| {
            self.document.save(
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

    /// Sets the entries given; `None` keeps an entry, empty removes it.
    #[pyo3(signature = (**entries))]
    fn set_info_dictionary(
        &self,
        py: Python<'_>,
        entries: Option<Bound<'_, PyDict>>,
    ) -> PyResult<()> {
        let given = Keywords::new(
            entries,
            &[
                "author", "created", "creator", "keywords", "modified", "producer", "subject",
                "title",
            ],
        )?;
        let mut options = SetInfoDictionaryOptions::default();
        options.author = given.get("author", None)?;
        options.created = given.get("created", None)?;
        options.creator = given.get("creator", None)?;
        options.keywords = given.get("keywords", None)?;
        options.modified = given.get("modified", None)?;
        options.producer = given.get("producer", None)?;
        options.subject = given.get("subject", None)?;
        options.title = given.get("title", None)?;
        py.detach(|| self.document.set_info_dictionary(&options))
            .map_err(|error| to_py(&error))
    }

    /// The parts: `by` `"Pages"`, `count` each, or `"Ranges"`, one from each of `starts`; after
    /// this document's next edit, they and the iterator fail `StaleHandle`.
    #[pyo3(signature = (**keywords))]
    fn split(&self, py: Python<'_>, keywords: Option<Bound<'_, PyDict>>) -> PyResult<Documents> {
        /// The operation.
        const SPLIT: &str = "Document.split";
        let given = Keywords::new(keywords, &["allow_loss", "by", "count", "starts"])?;
        let mut options = SplitOptions::default();
        options.allow_loss = given.get("allow_loss", false)?;
        options.by = value(&given.get("by", String::from("Pages"))?)?;
        options.count = given.integer("count", SPLIT)?.unwrap_or(0);
        options.starts = given
            .get::<Option<Bound<'_, PyAny>>>("starts", None)?
            .map(|found| wholes(&found, SPLIT, "starts"))
            .transpose()?
            .unwrap_or_default();
        py.detach(|| self.document.split(&options))
            .map(Documents)
            .map_err(|error| to_py(&error))
    }

    /// Writes stream `object_id`'s stored bytes to `sink`, or with `decode` its decoded data.
    #[pyo3(signature = (sink, object_id, /, *, decode = false))]
    fn stream_data(
        &self,
        py: Python<'_>,
        sink: &Sink,
        object_id: &ObjectId,
        decode: bool,
    ) -> PyResult<()> {
        let mut options = StreamDataOptions::default();
        options.decode = decode;
        options.id = object_id.0;
        let (target, raising) = target(py, sink)?;
        checked(
            py.detach(|| self.document.stream_data(&target, &options)),
            &[raising.as_deref()],
        )
    }

    /// The effective version, `(major, minor)`: the header's, or the catalog's when later.
    #[getter]
    fn version(&self, py: Python<'_>) -> PyResult<(u8, u8)> {
        py.detach(|| self.document.version())
            .map(|found| (found.major, found.minor))
            .map_err(|error| to_py(&error))
    }

    /// The warnings kept, at most the policy's limit.
    #[getter]
    fn warnings(&self, py: Python<'_>) -> PyResult<Deviations> {
        py.detach(|| self.document.warnings())
            .map(Deviations)
            .map_err(|error| to_py(&error))
    }
}

/// A sink over `callable`, and the callback keeping what it raises.
fn appending(callable: Py<PyAny>) -> PyResult<(output::Sink, Arc<Callback>)> {
    let callback = Arc::new(Callback::new(callable));
    let shared: Arc<dyn Append> = Arc::<Callback>::clone(&callback);
    output::Sink::from_append(&shared, &AppendSinkOptions::default())
        .map(|sink| (sink, callback))
        .map_err(|error| to_py(&error))
}

/// Calls `starlightpdf::capabilities`; each capability's name.
#[pyfunction]
fn capabilities() -> PyResult<Vec<&'static str>> {
    starlightpdf::capabilities()
        .map(|found| found.into_iter().map(Capability::name).collect())
        .map_err(|error| to_py(&error))
}

/// `result`, unless a callback raised; then the first exception raised.
fn checked<T>(
    result: Result<T, starlightpdf::PdfError>,
    callbacks: &[Option<&Callback>],
) -> PyResult<T> {
    callbacks
        .iter()
        .flatten()
        .fold(None, |first: Option<PyErr>, callback| {
            let taken = callback.take();
            first.or(taken)
        })
        .map_or_else(|| result.map_err(|error| to_py(&error)), Err)
}

/// Calls `starlightpdf::header_version`.
#[pyfunction]
fn header_version(data: &[u8]) -> PyResult<(u8, u8)> {
    starlightpdf::header_version(data)
        .map(|version| (version.major, version.minor))
        .map_err(|error| to_py(&error))
}

/// Calls `starlightpdf::library_version`.
#[pyfunction]
const fn library_version() -> &'static str {
    starlightpdf::library_version()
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

/// The hash of the tuple of `slf`'s `fields`.
fn hashed<T>(slf: &Bound<'_, T>, fields: &[&str]) -> PyResult<isize> {
    let values = fields
        .iter()
        .map(|field| slf.as_any().getattr(*field))
        .collect::<PyResult<Vec<_>>>()?;
    PyTuple::new(slf.py(), values)?.hash()
}

/// `given`, if any, as a `T`; see [`whole`].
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

/// The core sink for one call over `sink`, and for an append sink the callback keeping what
/// that call's callable raised, so calls sharing `sink` never take each other's exception.
fn target(py: Python<'_>, sink: &Sink) -> PyResult<(output::Sink, Option<Arc<Callback>>)> {
    match sink.0 {
        Sinking::Append(ref append) => {
            appending(append.clone_ref(py)).map(|(each, callback)| (each, Some(callback)))
        }
        Sinking::Core(ref core) => Ok((core.clone(), None)),
    }
}

/// `ClassName(field=repr, ...)` of `slf`'s `fields`.
fn shown<T>(slf: &Bound<'_, T>, name: &str, fields: &[&str]) -> PyResult<String> {
    let mut parts = Vec::with_capacity(fields.len());
    for field in fields {
        let found = slf.as_any().getattr(*field)?.repr()?;
        parts.push(format!("{field}={found}"));
    }
    Ok(format!("{name}({})", parts.join(", ")))
}

/// A `PdfError` carrying `error`'s details, its operation spelled as in Python.
fn to_py(error: &starlightpdf::PdfError) -> PyErr {
    pdf_error(
        error.code(),
        &error.operation().replace("::", "."),
        error.message(),
        error.offset(),
        error.object_number(),
        error.io_cause(),
    )
}

/// `(major, minor)` as a version; see [`whole`].
fn to_version(given: &Bound<'_, PyAny>, operation: &str) -> PyResult<Version> {
    let (major, minor): (Bound<'_, PyAny>, Bound<'_, PyAny>) = given.extract()?;
    let mut version = Version::default();
    version.major = whole(&major, operation, "version")?;
    version.minor = whole(&minor, operation, "version")?;
    Ok(version)
}

/// The value `given` names; a `ValueError` for none.
fn value<T>(given: &str) -> PyResult<T>
where
    T: FromStr<Err = starlightpdf::PdfError>,
{
    given.parse().map_err(|error: starlightpdf::PdfError| {
        PyValueError::new_err(String::from(error.message()))
    })
}

/// The values `given` names; a `ValueError` for an unknown name.
fn values<T>(given: &[String]) -> PyResult<Vec<T>>
where
    T: FromStr<Err = starlightpdf::PdfError>,
{
    given.iter().map(|each| value(each)).collect()
}

/// `given` as a `T`: `TypeError` for no integer, `InvalidArgument` from `operation` for one a `T`
/// can't hold, as in JavaScript.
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

/// The `starlightpdf` module.
#[pymodule(name = "starlightpdf")]
fn init(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("PdfError", module.py().get_type::<PdfError>())?;
    module.add_class::<Annotation>()?;
    module.add_class::<AnnotationInfo>()?;
    module.add_class::<Annotations>()?;
    module.add_class::<Deviation>()?;
    module.add_class::<Deviations>()?;
    module.add_class::<Document>()?;
    module.add_class::<Documents>()?;
    module.add_class::<Encryption>()?;
    module.add_class::<InfoDictionary>()?;
    module.add_class::<ObjectId>()?;
    module.add_class::<Page>()?;
    module.add_class::<Rect>()?;
    module.add_class::<ResourcePolicy>()?;
    module.add_class::<SaveReport>()?;
    module.add_class::<Sink>()?;
    module.add_class::<Source>()?;
    module.add_function(wrap_pyfunction!(capabilities, module)?)?;
    module.add_function(wrap_pyfunction!(header_version, module)?)?;
    module.add_function(wrap_pyfunction!(library_version, module)?)
}
