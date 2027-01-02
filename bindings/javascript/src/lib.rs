//! JavaScript binding.

#![forbid(unsafe_code)]

extern crate alloc;

/// Core record `$record` from a JavaScript options object, each field from the option named as it in camel case,
/// which `$key` holds in the field's `$value`. See `record!`.
///
/// The name is a constant: an allocation per option would shift what the allocator places where, and WebAssembly
/// memory never shrinks.
macro_rules! options {
    (|$key:ident| $record:ident { $($field:ident: $value:expr),* $(,)? }) => {{
        let mut made = $record::default();
        $({
            /// The option's name, in bytes.
            const NAME: ([u8; NAME_BYTES], usize) = camel_name(stringify!($field));
            /// The option's name.
            const KEY: &str = name_text(&NAME);
            let $key: &str = KEY;
            made.$field = $value;
        })*
        made
    }};
}

/// Core record `$record` with the fields the table sets, the rest default. Every option record this binding fills is
/// built here or by `options!`, where `tests/options.test.mts` holds it to the core's fields.
macro_rules! record {
    ($record:ident { $($field:ident: $value:expr),* $(,)? }) => {{
        let mut made = $record::default();
        $(made.$field = $value;)*
        made
    }};
}

use alloc::sync::Arc;
use core::str::FromStr;
use std::io::{self, ErrorKind};
use std::sync::{Mutex, PoisonError};

// Only enables its `wasm_js` backend for the core.
use getrandom as _;
use js_sys::{Array, BigInt, Error, Number, Object, Reflect, TypeError, Uint8Array};
use starlightpdf::annotations::{
    AddAnnotationOptions, DeleteAnnotationOptions, SetAnnotationInfoOptions,
};
use starlightpdf::arrange::{
    ImposeOptions, InsertBlankPageOptions, InsertPagesOptions, SplitOptions,
};
use starlightpdf::document::{CloseOptions, CreateOptions, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::drawing::{DrawImageOptions, DrawPathOptions, DrawTextOptions, EditTextOptions};
use starlightpdf::edit::{ApplyRedactionsOptions, ReplaceTextOptions, StampOptions};
use starlightpdf::extract::{BlocksOptions, ConvertToOptions, SearchOptions, TextOptions};
use starlightpdf::fonts::AddFontOptions;
use starlightpdf::forms::{DeleteFieldOptions, SetValueOptions};
use starlightpdf::input::{ReadAt, ReadAtSourceOptions};
use starlightpdf::limits::ResourcePolicyOptions;
use starlightpdf::metadata::SetInfoDictionaryOptions;
use starlightpdf::navigation::AddBookmarkOptions;
use starlightpdf::objects::{ObjectId, ObjectOptions, StreamDataOptions};
use starlightpdf::output::{Append, AppendSinkOptions, MemorySinkOptions};
use starlightpdf::page::{
    BoundaryOptions, RotateByOptions, ScaleByOptions, SetBoundaryOptions, SetRotationOptions,
};
use starlightpdf::progress::Progress;
use starlightpdf::rendering::RenderOptions;
use starlightpdf::signatures::{FinalizeSignatureOptions, PrepareSignatureOptions, VerifyOptions};
use starlightpdf::{
    ErrorCode, Version, annotations, compliance, document, extract, fonts, forms, images, input,
    limits, navigation, output, page, signatures,
};
use wasm_bindgen::JsCast as _;
use wasm_bindgen::convert::TryFromJsValue as _;
use wasm_bindgen::prelude::{JsValue, wasm_bindgen};

#[wasm_bindgen(raw_module = "../table.js")]
extern "C" {
    /// Appends a copy of `bytes` with callback `id`.
    #[wasm_bindgen(catch)]
    fn append(id: u32, bytes: &[u8]) -> Result<(), JsValue>;

    /// Reads input `id` from `offset` into `buffer`; the count read.
    #[wasm_bindgen(catch)]
    fn read(id: u32, offset: u64, buffer: &mut [u8]) -> Result<usize, JsValue>;

    /// Forgets input or callback `id`.
    fn release(id: u32);

    /// Reports progress with callback `id`; `false` cancels.
    #[wasm_bindgen(catch)]
    fn update(id: u32, done: u64, total: u64) -> Result<bool, JsValue>;
}

/// Most bytes of an option's name.
const NAME_BYTES: usize = 32;

/// Bytes of an input read at once, so the core's many small reads seldom call into JavaScript.
const WINDOW: usize = 0x4000;

/// Windows of an input kept.
const WINDOWS: usize = 32;

/// An annotation on a page.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Annotation(annotations::Annotation);

#[wasm_bindgen]
impl Annotation {
    /// Removes the annotation and its popup from the page; a popup or a form field's widget fails `InvalidArgument`.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn delete(&self) -> Result<(), JsValue> {
        self.0
            .delete(&DeleteAnnotationOptions::default())
            .map_err(|error| to_js(&error))
    }

    /// Every property of the core's `AnnotationInfo`, place in points from the top-left.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(
        unchecked_return_type = "{ author: string; color: string; contents: string; height: number; icon: string; kind: import(\"../index.js\").AnnotationKind; lineEnding: import(\"../index.js\").LineEnding; modified: string; name: string; opacity: number; path: string; popup: boolean; quads: number[]; target: string; width: number; x: number; y: number }"
    )]
    pub fn info(&self) -> Result<JsValue, JsValue> {
        let found = self.0.info().map_err(|error| to_js(&error))?;
        let quads: Array = found.quads.into_iter().map(JsValue::from).collect();
        record([
            ("author", found.author.into()),
            ("color", found.color.into()),
            ("contents", found.contents.into()),
            ("height", found.height.into()),
            ("icon", found.icon.into()),
            ("kind", found.kind.name().into()),
            ("lineEnding", found.line_ending.name().into()),
            ("modified", found.modified.into()),
            ("name", found.name.into()),
            ("opacity", found.opacity.into()),
            ("path", found.path.into()),
            ("popup", found.popup.into()),
            ("quads", quads.into()),
            ("target", found.target.into()),
            ("width", found.width.into()),
            ("x", found.x.into()),
            ("y", found.y.into()),
        ])
    }

    /// Sets the `SetAnnotationInfoOptions` fields `options` gives; one unset changes nothing.
    ///
    /// # Errors
    ///
    /// The core's, as details; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = setInfo)]
    pub fn set_info(&self, options: &JsValue) -> Result<(), JsValue> {
        let made = options!(|key| SetAnnotationInfoOptions {
            author: text(options, key)?,
            color: text(options, key)?,
            contents: text(options, key)?,
            height: real(options, key)?,
            opacity: real(options, key)?,
            target: text(options, key)?,
            width: real(options, key)?,
            x: real(options, key)?,
            y: real(options, key)?,
        });
        self.0.set_info(&made).map_err(|error| to_js(&error))
    }
}

/// A cursor over a page's annotations.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Annotations(annotations::Annotations);

#[wasm_bindgen]
impl Annotations {
    /// The next annotation; `undefined` after the last.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn next(&self) -> Result<Option<Annotation>, JsValue> {
        self.0
            .next()
            .map(|found| found.map(Annotation))
            .map_err(|error| to_js(&error))
    }
}

/// A cursor over a page's blocks.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Blocks(extract::Blocks);

#[wasm_bindgen]
impl Blocks {
    /// The next block; `undefined` after the last.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(
        unchecked_return_type = "{ heading: number; height: number; text: string; width: number; x: number; y: number } | undefined"
    )]
    pub fn next(&self) -> Result<JsValue, JsValue> {
        self.0
            .next()
            .map_err(|error| to_js(&error))?
            .map_or(Ok(JsValue::UNDEFINED), |block| {
                record([
                    ("heading", block.heading.into()),
                    ("height", block.height.into()),
                    ("text", block.text.into()),
                    ("width", block.width.into()),
                    ("x", block.x.into()),
                    ("y", block.y.into()),
                ])
            })
    }
}

/// A bookmark (outline item).
#[wasm_bindgen]
#[derive(Debug)]
pub struct Bookmark(navigation::Bookmark);

#[wasm_bindgen]
impl Bookmark {
    /// The nested bookmarks.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn children(&self) -> Result<Bookmarks, JsValue> {
        self.0
            .children()
            .map(Bookmarks)
            .map_err(|error| to_js(&error))
    }

    /// Its title, target, open state, style and colour.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(
        unchecked_return_type = "{ bold: boolean; color: string; italic: boolean; open: boolean; target: string; title: string }"
    )]
    pub fn info(&self) -> Result<JsValue, JsValue> {
        let found = self.0.info().map_err(|error| to_js(&error))?;
        record([
            ("bold", found.bold.into()),
            ("color", found.color.into()),
            ("italic", found.italic.into()),
            ("open", found.open.into()),
            ("target", found.target.into()),
            ("title", found.title.into()),
        ])
    }

    /// The same bookmark, for `Document::add_bookmark` to take.
    #[must_use = "it has no effect but its result"]
    pub fn share(&self) -> Self {
        Self(self.0.clone())
    }
}

/// A cursor over bookmarks at one level.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Bookmarks(navigation::Bookmarks);

#[wasm_bindgen]
impl Bookmarks {
    /// The next bookmark; `undefined` after the last.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn next(&self) -> Result<Option<Bookmark>, JsValue> {
        self.0
            .next()
            .map(|found| found.map(Bookmark))
            .map_err(|error| to_js(&error))
    }
}

/// A callback in the JavaScript table, by id: a sink's append or an operation's progress.
struct Callback {
    /// Its id.
    id: u32,
}

impl Append for Callback {
    fn append(&self, bytes: &[u8]) -> io::Result<()> {
        append(self.id, bytes).map_err(|error| io_error(&error))
    }
}

impl Drop for Callback {
    fn drop(&mut self) {
        release(self.id);
    }
}

impl Progress for Callback {
    fn update(&self, done: u64, total: u64) -> bool {
        // One that throws cancels; the caller's thread rethrows its error.
        update(self.id, done, total).unwrap_or(false)
    }
}

/// A cursor over deviations.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Deviations(compliance::Deviations);

#[wasm_bindgen]
impl Deviations {
    /// The next deviation, `offset` a `BigInt`; `undefined` after the last.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(
        unchecked_return_type = "{ clause: string; message: string; objectNumber: number | null; offset: bigint | null; page: number | null } | undefined"
    )]
    pub fn next(&self) -> Result<JsValue, JsValue> {
        self.0
            .next()
            .map_err(|error| to_js(&error))?
            .map_or(Ok(JsValue::UNDEFINED), |deviation| {
                record([
                    ("clause", deviation.clause.into()),
                    ("message", deviation.message.into()),
                    (
                        "objectNumber",
                        deviation.object_number.map_or(JsValue::NULL, JsValue::from),
                    ),
                    (
                        "offset",
                        deviation.offset.map_or(JsValue::NULL, JsValue::from),
                    ),
                    ("page", deviation.page.map_or(JsValue::NULL, JsValue::from)),
                ])
            })
    }
}

/// An open PDF.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Document(document::Document);

#[wasm_bindgen]
impl Document {
    /// Adds a bookmark under `parent`, which it takes (see `Bookmark::share`), or at the top level: `bold`, `color`, `index`, `italic`, `open`, `target`,
    /// `title`.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = addBookmark)]
    pub fn add_bookmark(
        &self,
        parent: Option<Bookmark>,
        options: &JsValue,
    ) -> Result<Bookmark, JsValue> {
        let made = options!(|key| AddBookmarkOptions {
            bold: flag(options, key, false)?,
            color: text(options, key)?.unwrap_or_default(),
            index: whole(options, key, "Document.addBookmark")?,
            italic: flag(options, key, false)?,
            open: flag(options, key, false)?,
            target: text(options, key)?.unwrap_or_default(),
            title: text(options, key)?.unwrap_or_default(),
        });
        let core_parent = parent.map(|held| held.0);
        self.0
            .add_bookmark(core_parent.as_ref(), &made)
            .map(Bookmark)
            .map_err(|error| to_js(&error))
    }

    /// Embeds the TrueType or OpenType font `source` for drawing text: `whole`.
    ///
    /// # Errors
    ///
    /// The core's, as details; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = addFont)]
    pub fn add_font(&self, source: &Source, options: &JsValue) -> Result<Font, JsValue> {
        let made = options!(|key| AddFontOptions {
            whole: flag(options, key, false)?,
        });
        self.0
            .add_font(&source.0, &made)
            .map(Font)
            .map_err(|error| to_js(&error))
    }

    /// Removes the content under redaction marks, then the marks, reporting to callback `progress` of the
    /// JavaScript table; `pages` of `options` unset is all, empty none.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = applyRedactions)]
    pub fn apply_redactions(
        &self,
        progress: Option<u32>,
        options: &JsValue,
    ) -> Result<(), JsValue> {
        // First, so the table forgets the callback whatever fails.
        let callback = progress.map(|id| Callback { id });
        let made = options!(|key| ApplyRedactionsOptions {
            pages: pages(options, key, "Document.applyRedactions")?,
        });
        self.0
            .apply_redactions(
                callback.as_ref().map::<&dyn Progress, _>(|held| held),
                &made,
            )
            .map_err(|error| to_js(&error))
    }

    /// The top-level bookmarks.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn bookmarks(&self) -> Result<Bookmarks, JsValue> {
        self.0
            .bookmarks()
            .map(Bookmarks)
            .map_err(|error| to_js(&error))
    }

    /// The catalog's id.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(unchecked_return_type = "{ generation: number; number: number }")]
    pub fn catalog(&self) -> Result<JsValue, JsValue> {
        self.0
            .catalog()
            .map_err(|error| to_js(&error))
            .and_then(id_record)
    }

    /// Closes the document: later calls on it and its pages fail `DocumentClosed`.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn close(&self) -> Result<(), JsValue> {
        self.0
            .close(&CloseOptions::default())
            .map_err(|error| to_js(&error))
    }

    /// Writes the text to `sink` in `format` of `options`, reporting to callback `progress` of the JavaScript table;
    /// `pages` unset is all, empty none.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = convertTo)]
    pub fn convert_to(
        &self,
        sink: &Sink,
        progress: Option<u32>,
        options: &JsValue,
    ) -> Result<(), JsValue> {
        // First, so the table forgets the callback whatever fails.
        let callback = progress.map(|id| Callback { id });
        let made = options!(|key| ConvertToOptions {
            format: choice(options, key)?.unwrap_or_default(),
            pages: if field(options, key)?.is_some() {
                let items = list(options, key)?;
                Some(
                    items
                        .iter()
                        .map(|page| integer(page, key, "Document.convertTo"))
                        .collect::<Result<_, _>>()?,
                )
            } else {
                None
            },
        });
        self.0
            .convert_to(
                &sink.0,
                callback.as_ref().map::<&dyn Progress, _>(|held| held),
                &made,
            )
            .map_err(|error| to_js(&error))
    }

    /// A new document with no pages, with `policy`, which it takes (see `ResourcePolicy::share`), `cmapNames`, `cmaps`,
    /// whose sources it takes, and `version`, `[major, minor]`.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong option.
    pub fn create(policy: Option<ResourcePolicy>, options: &JsValue) -> Result<Self, JsValue> {
        let made = options!(|key| CreateOptions {
            cmap_names: strings(options, key)?,
            cmaps: sources(options, key)?,
            version: version(options, key, "Document.create")?,
        });
        let core_policy = policy.map(|held| held.0);
        document::Document::create(core_policy.as_ref(), &made)
            .map(Self)
            .map_err(|error| to_js(&error))
    }

    /// The deviations not kept in `warnings`.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(js_name = droppedWarnings)]
    pub fn dropped_warnings(&self) -> Result<u64, JsValue> {
        self.0.dropped_warnings().map_err(|error| to_js(&error))
    }

    /// How the document is protected; names as in the core.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(
        unchecked_return_type = "{ certificate: boolean; cipher: import(\"../index.js\").Cipher; restrictions: import(\"../index.js\").Permission[] }"
    )]
    pub fn encryption(&self) -> Result<JsValue, JsValue> {
        let found = self.0.encryption().map_err(|error| to_js(&error))?;
        let restrictions = found
            .restrictions
            .iter()
            .map(|&permission| JsValue::from(permission.name()))
            .collect::<Array>();
        record([
            ("certificate", found.certificate.into()),
            ("cipher", found.cipher.name().into()),
            ("restrictions", restrictions.into()),
        ])
    }

    /// The terminal form fields, in field tree order.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn fields(&self) -> Result<Fields, JsValue> {
        self.0.fields().map(Fields).map_err(|error| to_js(&error))
    }

    /// Whether the document differs from its source.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(js_name = hasChanges)]
    pub fn has_changes(&self) -> Result<bool, JsValue> {
        self.0.has_changes().map_err(|error| to_js(&error))
    }

    /// A new document of the pages on sheets, reporting to callback `progress` of the JavaScript table: `allowLoss`,
    /// `columns`, `kind`, `margin`, `rows`, `sheetHeight`, `sheetWidth`.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong option.
    pub fn impose(&self, progress: Option<u32>, options: &JsValue) -> Result<Self, JsValue> {
        /// The operation, as JavaScript names it.
        const IMPOSE: &str = "Document.impose";
        // First, so the table forgets the callback whatever fails.
        let callback = progress.map(|id| Callback { id });
        let made = options!(|key| ImposeOptions {
            allow_loss: flag(options, key, false)?,
            columns: whole(options, key, IMPOSE)?,
            kind: choice(options, key)?.unwrap_or_default(),
            margin: real(options, key)?.unwrap_or_default(),
            rows: whole(options, key, IMPOSE)?,
            sheet_height: real(options, key)?,
            sheet_width: real(options, key)?,
        });
        self.0
            .impose(
                callback.as_ref().map::<&dyn Progress, _>(|held| held),
                &made,
            )
            .map(Self)
            .map_err(|error| to_js(&error))
    }

    /// The document information dictionary; an absent entry empty.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(
        js_name = infoDictionary,
        unchecked_return_type = "{ author: string; created: string; creator: string; keywords: string; modified: string; producer: string; subject: string; title: string }"
    )]
    pub fn info_dictionary(&self) -> Result<JsValue, JsValue> {
        let info = self.0.info_dictionary().map_err(|error| to_js(&error))?;
        record([
            ("author", info.author.into()),
            ("created", info.created.into()),
            ("creator", info.creator.into()),
            ("keywords", info.keywords.into()),
            ("modified", info.modified.into()),
            ("producer", info.producer.into()),
            ("subject", info.subject.into()),
            ("title", info.title.into()),
        ])
    }

    /// Inserts a blank page: `height`, `index`, `width`.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = insertBlankPage)]
    pub fn insert_blank_page(&self, options: &JsValue) -> Result<Page, JsValue> {
        let made = options!(|key| InsertBlankPageOptions {
            height: real(options, key)?,
            index: whole(options, key, "Document.insertBlankPage")?,
            width: real(options, key)?,
        });
        self.0
            .insert_blank_page(&made)
            .map(Page)
            .map_err(|error| to_js(&error))
    }

    /// Inserts pages of `source`, which may be this document: `allowLoss`, `index`, `pages`.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = insertPages)]
    pub fn insert_pages(&self, source: &Self, options: &JsValue) -> Result<(), JsValue> {
        let made = options!(|key| InsertPagesOptions {
            allow_loss: flag(options, key, false)?,
            index: whole(options, key, "Document.insertPages")?,
            pages: pages(options, key, "Document.insertPages")?,
        });
        self.0
            .insert_pages(&source.0, &made)
            .map_err(|error| to_js(&error))
    }

    /// Object `id`, `{ generation, number }`, as PDF syntax.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong `id`.
    pub fn object(&self, id: &JsValue) -> Result<String, JsValue> {
        let options = record!(ObjectOptions {
            id: object_id(id, "Document.object")?,
        });
        self.0.object(&options).map_err(|error| to_js(&error))
    }

    /// Opens `source` with `policy`, which it takes (see `ResourcePolicy::share`), `cmap_names`, `cmaps`, `password`
    /// and `strict`.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn open(
        source: &Source,
        policy: Option<ResourcePolicy>,
        cmap_names: Vec<String>,
        cmaps: Vec<Source>,
        password: String,
        strict: bool,
    ) -> Result<Self, JsValue> {
        let options = record!(OpenOptions {
            cmap_names: cmap_names,
            cmaps: cmaps.into_iter().map(|held| held.0).collect(),
            password: password,
            strict: strict,
        });
        let core_policy = policy.map(|held| held.0);
        document::Document::open(&source.0, core_policy.as_ref(), &options)
            .map(Self)
            .map_err(|error| to_js(&error))
    }

    /// The page at `index`.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for no integer.
    pub fn page(&self, index: &JsValue) -> Result<Page, JsValue> {
        let options = record!(PageOptions {
            index: integer(index, "index", "Document.page")?,
        });
        self.0
            .page(&options)
            .map(Page)
            .map_err(|error| to_js(&error))
    }

    /// The number of pages.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(js_name = pageCount)]
    pub fn page_count(&self) -> Result<u32, JsValue> {
        self.0.page_count().map_err(|error| to_js(&error))
    }

    /// Prepares a signature in `sink`, reporting to callback `progress` of the JavaScript table, with the
    /// `PrepareSignatureOptions` fields of `options`.
    ///
    /// # Errors
    ///
    /// The core's, as details; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = prepareSignature)]
    pub fn prepare_signature(
        &self,
        sink: &Sink,
        progress: Option<u32>,
        options: &JsValue,
    ) -> Result<PendingSignature, JsValue> {
        // First, so the table forgets the callback whatever fails.
        let callback = progress.map(|id| Callback { id });
        let made = options!(|key| PrepareSignatureOptions {
            certificates: bytes(options, key)?,
            contact: text(options, key)?.unwrap_or_default(),
            digest: choice(options, key)?.unwrap_or_default(),
            field: text(options, key)?.unwrap_or_default(),
            kind: choice(options, key)?.unwrap_or_default(),
            location: text(options, key)?.unwrap_or_default(),
            reason: text(options, key)?.unwrap_or_default(),
        });
        self.0
            .prepare_signature(
                &sink.0,
                callback.as_ref().map::<&dyn Progress, _>(|held| held),
                &made,
            )
            .map(PendingSignature)
            .map_err(|error| to_js(&error))
    }

    /// Replaces the matches of `query`, reporting to callback `progress` of the JavaScript table, with the
    /// `ReplaceTextOptions` fields of `options`; how many. `pages` unset is all, empty none.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = replaceText)]
    pub fn replace_text(&self, progress: Option<u32>, options: &JsValue) -> Result<u64, JsValue> {
        // First, so the table forgets the callback whatever fails.
        let callback = progress.map(|id| Callback { id });
        let made = options!(|key| ReplaceTextOptions {
            case_sensitive: flag(options, key, false)?,
            fallback: strings(options, key)?,
            pages: pages(options, key, "Document.replaceText")?,
            query: text(options, key)?.unwrap_or_default(),
            regex: flag(options, key, false)?,
            replacement: text(options, key)?.unwrap_or_default(),
            whole_words: flag(options, key, false)?,
        });
        self.0
            .replace_text(
                callback.as_ref().map::<&dyn Progress, _>(|held| held),
                &made,
            )
            .map_err(|error| to_js(&error))
    }

    /// Saves to `sink`, reporting to callback `progress` of the JavaScript table, with the `SaveOptions` fields of
    /// `options`; `length` a `BigInt`.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong option.
    #[wasm_bindgen(unchecked_return_type = "{ brokenSignatures: string[]; length: bigint }")]
    pub fn save(
        &self,
        sink: &Sink,
        progress: Option<u32>,
        options: &JsValue,
    ) -> Result<JsValue, JsValue> {
        // First, so the table forgets the callback whatever fails.
        let callback = progress.map(|id| Callback { id });
        let settings = save_options(options)?;
        let report = self
            .0
            .save(
                &sink.0,
                callback.as_ref().map::<&dyn Progress, _>(|held| held),
                &settings,
            )
            .map_err(|error| to_js(&error))?;
        let broken: Array = report
            .broken_signatures
            .into_iter()
            .map(JsValue::from)
            .collect();
        record([
            ("brokenSignatures", broken.into()),
            ("length", report.length.into()),
        ])
    }

    /// The hits of `query` with `caseSensitive`, `regex` and `wholeWords` of `options`; `pages` unset is all, empty
    /// none.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong option.
    pub fn search(&self, options: &JsValue) -> Result<Hits, JsValue> {
        let made = options!(|key| SearchOptions {
            case_sensitive: flag(options, key, false)?,
            pages: if field(options, key)?.is_some() {
                let items = list(options, key)?;
                Some(
                    items
                        .iter()
                        .map(|page| integer(page, key, "Document.search"))
                        .collect::<Result<_, _>>()?,
                )
            } else {
                None
            },
            query: text(options, key)?.unwrap_or_default(),
            regex: flag(options, key, false)?,
            whole_words: flag(options, key, false)?,
        });
        self.0
            .search(&made)
            .map(Hits)
            .map_err(|error| to_js(&error))
    }

    /// Sets the given entries of the document information dictionary; empty removes one.
    ///
    /// # Errors
    ///
    /// The core's, as details; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = setInfoDictionary)]
    pub fn set_info_dictionary(&self, options: &JsValue) -> Result<(), JsValue> {
        let made = options!(|key| SetInfoDictionaryOptions {
            author: text(options, key)?,
            created: text(options, key)?,
            creator: text(options, key)?,
            keywords: text(options, key)?,
            modified: text(options, key)?,
            producer: text(options, key)?,
            subject: text(options, key)?,
            title: text(options, key)?,
        });
        self.0
            .set_info_dictionary(&made)
            .map_err(|error| to_js(&error))
    }

    /// The signatures.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn signatures(&self) -> Result<Signatures, JsValue> {
        self.0
            .signatures()
            .map(Signatures)
            .map_err(|error| to_js(&error))
    }

    /// Splits the pages into new documents: `allowLoss`, `by`, `count`, `starts`.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong option.
    pub fn split(&self, options: &JsValue) -> Result<Documents, JsValue> {
        let made = options!(|key| SplitOptions {
            allow_loss: flag(options, key, false)?,
            by: choice(options, key)?.unwrap_or_default(),
            count: whole(options, key, "Document.split")?.unwrap_or_default(),
            starts: list(options, key)?
                .iter()
                .map(|start| integer(start, key, "Document.split"))
                .collect::<Result<_, _>>()?,
        });
        self.0
            .split(&made)
            .map(Documents)
            .map_err(|error| to_js(&error))
    }

    /// Stamps text or `image`, which it takes (see `Source::share`), on pages, reporting to callback `progress` of the
    /// JavaScript table, with the `StampOptions` fields of `options`; `pages` unset is all, empty none.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong option.
    pub fn stamp(
        &self,
        image: Option<Source>,
        progress: Option<u32>,
        options: &JsValue,
    ) -> Result<(), JsValue> {
        // First, so the table forgets the callback whatever fails.
        let callback = progress.map(|id| Callback { id });
        let made = options!(|key| StampOptions {
            anchor: choice(options, key)?.unwrap_or_default(),
            bates_start: whole(options, key, "Document.stamp")?,
            color: text(options, key)?.unwrap_or_default(),
            degrees: real(options, key)?.unwrap_or_default(),
            font: text(options, key)?.unwrap_or_default(),
            font_size: real(options, key)?,
            height: real(options, key)?,
            margin: real(options, key)?.unwrap_or_default(),
            opacity: real(options, key)?,
            pages: pages(options, key, "Document.stamp")?,
            text: text(options, key)?.unwrap_or_default(),
            under: flag(options, key, false)?,
            width: real(options, key)?,
        });
        let core_image = image.map(|held| held.0);
        self.0
            .stamp(
                core_image.as_ref(),
                callback.as_ref().map::<&dyn Progress, _>(|held| held),
                &made,
            )
            .map_err(|error| to_js(&error))
    }

    /// Writes the data of stream `id`, `{ generation, number }`, to `sink`, decoded if `decode`.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong `id`.
    #[wasm_bindgen(js_name = streamData)]
    pub fn stream_data(&self, sink: &Sink, id: &JsValue, decode: bool) -> Result<(), JsValue> {
        let options = record!(StreamDataOptions {
            decode: decode,
            id: object_id(id, "Document.streamData")?,
        });
        self.0
            .stream_data(&sink.0, &options)
            .map_err(|error| to_js(&error))
    }

    /// The effective version, `[major, minor]`.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn version(&self) -> Result<Vec<u8>, JsValue> {
        self.0
            .version()
            .map(|found| vec![found.major, found.minor])
            .map_err(|error| to_js(&error))
    }

    /// The deviations tolerated so far.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn warnings(&self) -> Result<Deviations, JsValue> {
        self.0
            .warnings()
            .map(Deviations)
            .map_err(|error| to_js(&error))
    }
}

/// A cursor over documents.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Documents(document::Documents);

#[wasm_bindgen]
impl Documents {
    /// The next document; `undefined` after the last.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn next(&self) -> Result<Option<Document>, JsValue> {
        self.0
            .next()
            .map(|found| found.map(Document))
            .map_err(|error| to_js(&error))
    }
}

/// A terminal form field.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Field(forms::Field);

#[wasm_bindgen]
impl Field {
    /// Removes the field, its widgets from their pages and it from the form's calculation order.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn delete(&self) -> Result<(), JsValue> {
        self.0
            .delete(&DeleteFieldOptions::default())
            .map_err(|error| to_js(&error))
    }

    /// Its properties and value; the page and place, in points from the top-left, of its first widget.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(
        unchecked_return_type = "{ calculationScript: string; choices: string[]; formatScript: string; height: number; kind: import(\"../index.js\").FieldKind; name: string; page: number | null; readOnly: boolean; required: boolean; tooltip: string; validationScript: string; value: string; width: number; x: number; y: number }"
    )]
    pub fn info(&self) -> Result<JsValue, JsValue> {
        let found = self.0.info().map_err(|error| to_js(&error))?;
        let choices: Array = found.choices.into_iter().map(JsValue::from).collect();
        record([
            ("calculationScript", found.calculation_script.into()),
            ("choices", choices.into()),
            ("formatScript", found.format_script.into()),
            ("height", found.height.into()),
            ("kind", found.kind.name().into()),
            ("name", found.name.into()),
            ("page", found.page.map_or(JsValue::NULL, JsValue::from)),
            ("readOnly", found.read_only.into()),
            ("required", found.required.into()),
            ("tooltip", found.tooltip.into()),
            ("validationScript", found.validation_script.into()),
            ("value", found.value.into()),
            ("width", found.width.into()),
            ("x", found.x.into()),
            ("y", found.y.into()),
        ])
    }

    /// Fills the field with `value`.
    ///
    /// # Errors
    ///
    /// The core's, as details; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = setValue)]
    pub fn set_value(&self, options: &JsValue) -> Result<(), JsValue> {
        let made = options!(|key| SetValueOptions {
            value: text(options, key)?.ok_or_else(|| wrong(key, "a string"))?,
        });
        self.0.set_value(&made).map_err(|error| to_js(&error))
    }
}

/// A cursor over a document's terminal form fields.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Fields(forms::Fields);

#[wasm_bindgen]
impl Fields {
    /// The next field; `undefined` after the last.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn next(&self) -> Result<Option<Field>, JsValue> {
        self.0
            .next()
            .map(|found| found.map(Field))
            .map_err(|error| to_js(&error))
    }
}

/// A font the document uses.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Font(fonts::Font);

#[wasm_bindgen]
impl Font {
    /// Its name, kind and embedding.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(
        unchecked_return_type = "{ baseFont: string; embedded: boolean; kind: import(\"../index.js\").FontKind; subset: boolean }"
    )]
    pub fn info(&self) -> Result<JsValue, JsValue> {
        let found = self.0.info().map_err(|error| to_js(&error))?;
        record([
            ("baseFont", found.base_font.into()),
            ("embedded", found.embedded.into()),
            ("kind", found.kind.name().into()),
            ("subset", found.subset.into()),
        ])
    }
}

/// A cursor over a document's search hits.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Hits(extract::Hits);

#[wasm_bindgen]
impl Hits {
    /// The next hit; `undefined` after the last.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(
        unchecked_return_type = "{ height: number; page: number; text: string; width: number; x: number; y: number } | undefined"
    )]
    pub fn next(&self) -> Result<JsValue, JsValue> {
        self.0
            .next()
            .map_err(|error| to_js(&error))?
            .map_or(Ok(JsValue::UNDEFINED), |hit| {
                record([
                    ("height", hit.height.into()),
                    ("page", hit.page.into()),
                    ("text", hit.text.into()),
                    ("width", hit.width.into()),
                    ("x", hit.x.into()),
                    ("y", hit.y.into()),
                ])
            })
    }
}

/// A cursor over the frames of an image file.
#[wasm_bindgen]
#[derive(Debug)]
pub struct ImageFrames(images::ImageFrames);

#[wasm_bindgen]
impl ImageFrames {
    /// How many frames the file holds.
    #[must_use = "it has no effect but its result"]
    pub fn count(&self) -> f64 {
        f64::from(self.0.count())
    }

    /// The next frame; `undefined` after the last.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(
        unchecked_return_type = "{ height: number; horizontalResolution: number | null; verticalResolution: number | null; width: number } | undefined"
    )]
    pub fn next(&self) -> Result<JsValue, JsValue> {
        self.0
            .next()
            .map_err(|error| to_js(&error))?
            .map_or(Ok(JsValue::UNDEFINED), |frame| {
                let resolution = |value: Option<f64>| value.map_or(JsValue::NULL, JsValue::from);
                record([
                    ("height", frame.height.into()),
                    (
                        "horizontalResolution",
                        resolution(frame.horizontal_resolution),
                    ),
                    ("verticalResolution", resolution(frame.vertical_resolution)),
                    ("width", frame.width.into()),
                ])
            })
    }
}

/// A `Uint8Array` or `Blob` in the JavaScript table, by id; a `JsValue` is not thread-safe.
struct Input {
    /// Its id.
    id: u32,
    /// Its size in bytes.
    size: u64,
    /// Parts of it read, each with its offset, the latest first.
    windows: Mutex<Vec<(u64, Vec<u8>)>>,
}

impl Drop for Input {
    fn drop(&mut self) {
        release(self.id);
    }
}

impl ReadAt for Input {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        // Size 0 may be a file that is gone; only reading it tells.
        if offset >= self.size && self.size > 0 {
            return Ok(0);
        }
        if buffer.len() >= WINDOW {
            return read(self.id, offset, buffer).map_err(|error| io_error(&error));
        }
        let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        let held = windows.iter().position(|window| {
            offset
                .checked_sub(window.0)
                .is_some_and(|into| into < u64::try_from(window.1.len()).unwrap_or(u64::MAX))
        });
        let window = if let Some(index) = held {
            windows.remove(index)
        } else {
            let wide = u64::try_from(WINDOW).unwrap_or(u64::MAX);
            let start = offset.saturating_sub(offset.checked_rem(wide).unwrap_or_default());
            let mut bytes = if windows.len() < WINDOWS {
                Vec::new()
            } else {
                windows.pop().map_or_default(|oldest| oldest.1)
            };
            bytes.resize(WINDOW, 0);
            let count = read(self.id, start, &mut bytes).map_err(|error| io_error(&error))?;
            bytes.truncate(count);
            (start, bytes)
        };
        let from = usize::try_from(offset.saturating_sub(window.0)).unwrap_or(usize::MAX);
        let available = window.1.get(from..).unwrap_or_default();
        let count = available.len().min(buffer.len());
        buffer
            .get_mut(..count)
            .unwrap_or_default()
            .copy_from_slice(available.get(..count).unwrap_or_default());
        windows.insert(0, window);
        drop(windows);
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        Ok(self.size)
    }
}

/// A page.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Page(page::Page);

#[wasm_bindgen]
impl Page {
    /// Adds an annotation with `data`, which it takes (see `Source::share`), and the `AddAnnotationOptions` of
    /// `options`.
    ///
    /// # Errors
    ///
    /// The core's, as details; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = addAnnotation)]
    pub fn add_annotation(
        &self,
        data: Option<Source>,
        options: &JsValue,
    ) -> Result<Annotation, JsValue> {
        let made = options!(|key| AddAnnotationOptions {
            author: text(options, key)?.unwrap_or_default(),
            color: text(options, key)?.unwrap_or_default(),
            contents: text(options, key)?.unwrap_or_default(),
            height: real(options, key)?.unwrap_or_default(),
            icon: text(options, key)?.unwrap_or_default(),
            kind: choice(options, key)?.unwrap_or_default(),
            line_ending: choice(options, key)?.unwrap_or_default(),
            name: text(options, key)?.unwrap_or_default(),
            opacity: real(options, key)?,
            path: text(options, key)?.unwrap_or_default(),
            popup: flag(options, key, false)?,
            quads: reals(options, key)?,
            target: text(options, key)?.unwrap_or_default(),
            width: real(options, key)?.unwrap_or_default(),
            x: real(options, key)?.unwrap_or_default(),
            y: real(options, key)?.unwrap_or_default(),
        });
        let core_data = data.map(|held| held.0);
        self.0
            .add_annotation(core_data.as_ref(), &made)
            .map(Annotation)
            .map_err(|error| to_js(&error))
    }

    /// The annotations, links included.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn annotations(&self) -> Result<Annotations, JsValue> {
        self.0
            .annotations()
            .map(Annotations)
            .map_err(|error| to_js(&error))
    }

    /// The blocks in `unit`, a `BlockUnit` name.
    ///
    /// # Errors
    ///
    /// The core's, as details; a `TypeError` for an unknown `unit`.
    pub fn blocks(&self, unit: &str) -> Result<Blocks, JsValue> {
        let options = record!(BlocksOptions {
            unit: parsed("unit", unit)?,
        });
        self.0
            .blocks(&options)
            .map(Blocks)
            .map_err(|error| to_js(&error))
    }

    /// Boundary `kind`, a `Boundary` name.
    ///
    /// # Errors
    ///
    /// The core's, as details; a `TypeError` for an unknown `kind`.
    #[wasm_bindgen(
        unchecked_return_type = "{ height: number; width: number; x: number; y: number }"
    )]
    pub fn boundary(&self, kind: &str) -> Result<JsValue, JsValue> {
        let options = record!(BoundaryOptions {
            kind: parsed("kind", kind)?,
        });
        let rect = self.0.boundary(&options).map_err(|error| to_js(&error))?;
        record([
            ("height", rect.height.into()),
            ("width", rect.width.into()),
            ("x", rect.x.into()),
            ("y", rect.y.into()),
        ])
    }

    /// Draws `image`, with soft mask `mask`, which it takes (see `Source::share`), in no layer, with the
    /// `DrawImageOptions` fields of `options`.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = drawImage)]
    pub fn draw_image(
        &self,
        image: &Source,
        mask: Option<Source>,
        options: &JsValue,
    ) -> Result<(), JsValue> {
        let made = options!(|key| DrawImageOptions {
            format: choice(options, key)?,
            frame: whole(options, key, "Page.drawImage")?.unwrap_or_default(),
            height: real(options, key)?,
            ignore_orientation: flag(options, key, false)?,
            opacity: real(options, key)?,
            width: real(options, key)?,
            x: real(options, key)?.unwrap_or_default(),
            y: real(options, key)?.unwrap_or_default(),
        });
        let core_mask = mask.map(|held| held.0);
        self.0
            .draw_image(&image.0, core_mask.as_ref(), None, &made)
            .map_err(|error| to_js(&error))
    }

    /// Draws a path in no layer, with the `DrawPathOptions` fields of `options`.
    ///
    /// # Errors
    ///
    /// The core's, as details; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = drawPath)]
    pub fn draw_path(&self, options: &JsValue) -> Result<(), JsValue> {
        let made = options!(|key| DrawPathOptions {
            blend_mode: choice(options, key)?.unwrap_or_default(),
            clip: text(options, key)?.unwrap_or_default(),
            dash: reals(options, key)?,
            fill: text(options, key)?.unwrap_or_default(),
            fill_rule: choice(options, key)?.unwrap_or_default(),
            opacity: real(options, key)?,
            path: text(options, key)?.unwrap_or_default(),
            pattern: text(options, key)?.unwrap_or_default(),
            pattern_size: real(options, key)?,
            stroke: text(options, key)?.unwrap_or_default(),
            stroke_width: real(options, key)?,
        });
        self.0.draw_path(None, &made).map_err(|error| to_js(&error))
    }

    /// Draws text in no layer, with the `DrawTextOptions` fields of `options`.
    ///
    /// # Errors
    ///
    /// The core's, as details; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = drawText)]
    pub fn draw_text(&self, options: &JsValue) -> Result<(), JsValue> {
        let made = options!(|key| DrawTextOptions {
            align: choice(options, key)?.unwrap_or_default(),
            color: text(options, key)?.unwrap_or_default(),
            direction: choice(options, key)?.unwrap_or_default(),
            fallback: strings(options, key)?,
            font: text(options, key)?.unwrap_or_default(),
            font_size: real(options, key)?,
            line_height: real(options, key)?,
            opacity: real(options, key)?,
            text: text(options, key)?.unwrap_or_default(),
            width: real(options, key)?,
            x: real(options, key)?.unwrap_or_default(),
            y: real(options, key)?.unwrap_or_default(),
        });
        self.0.draw_text(None, &made).map_err(|error| to_js(&error))
    }

    /// Replaces or restyles the text in a box, with the `EditTextOptions` fields of `options`.
    ///
    /// # Errors
    ///
    /// The core's, as details; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = editText)]
    pub fn edit_text(&self, options: &JsValue) -> Result<(), JsValue> {
        let made = options!(|key| EditTextOptions {
            color: text(options, key)?,
            fallback: strings(options, key)?,
            font: text(options, key)?,
            font_size: real(options, key)?,
            height: real(options, key)?.unwrap_or_default(),
            text: text(options, key)?,
            width: real(options, key)?.unwrap_or_default(),
            x: real(options, key)?.unwrap_or_default(),
            y: real(options, key)?.unwrap_or_default(),
        });
        self.0.edit_text(&made).map_err(|error| to_js(&error))
    }

    /// The page's object.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(unchecked_return_type = "{ generation: number; number: number }")]
    pub fn id(&self) -> Result<JsValue, JsValue> {
        self.0
            .id()
            .map_err(|error| to_js(&error))
            .and_then(id_record)
    }

    /// Renders to `sink`, reporting to callback `progress` of the JavaScript table, with the `RenderOptions` fields
    /// of `options`.
    ///
    /// # Errors
    ///
    /// The core's, as details; `NotImplemented` for hidden layers; `InvalidArgument` for an integer out of range; a
    /// `TypeError` for a wrong option.
    pub fn render(
        &self,
        sink: &Sink,
        progress: Option<u32>,
        options: &JsValue,
    ) -> Result<(), JsValue> {
        // First, so the table forgets the callback whatever fails.
        let callback = progress.map(|id| Callback { id });
        // Without rendering, the core refuses before any option is read.
        let made = if cfg!(feature = "rendering") {
            render_options(options)?
        } else {
            RenderOptions::default()
        };
        self.0
            .render(
                &sink.0,
                callback.as_ref().map::<&dyn Progress, _>(|held| held),
                &made,
            )
            .map_err(|error| to_js(&error))
    }

    /// Rotates clockwise by `degrees`.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = rotateBy)]
    pub fn rotate_by(&self, options: &JsValue) -> Result<(), JsValue> {
        let made = options!(|key| RotateByOptions {
            degrees: needed(options, key, "Page.rotateBy")?,
        });
        self.0.rotate_by(&made).map_err(|error| to_js(&error))
    }

    /// The rotation in degrees.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn rotation(&self) -> Result<u16, JsValue> {
        self.0.rotation().map_err(|error| to_js(&error))
    }

    /// Scales the page, its boundaries, content and annotations by `scale` about the origin of default user space.
    ///
    /// # Errors
    ///
    /// The core's, as details; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = scaleBy)]
    pub fn scale_by(&self, options: &JsValue) -> Result<(), JsValue> {
        let made = options!(|key| ScaleByOptions {
            scale: real(options, key)?.ok_or_else(|| wrong(key, "a number"))?,
        });
        self.0.scale_by(&made).map_err(|error| to_js(&error))
    }

    /// Sets a boundary with the `SetBoundaryOptions` fields of `options`.
    ///
    /// # Errors
    ///
    /// The core's, as details; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = setBoundary)]
    pub fn set_boundary(&self, options: &JsValue) -> Result<(), JsValue> {
        let made = options!(|key| SetBoundaryOptions {
            height: real(options, key)?.unwrap_or_default(),
            kind: choice(options, key)?.unwrap_or_default(),
            width: real(options, key)?.unwrap_or_default(),
            x: real(options, key)?.unwrap_or_default(),
            y: real(options, key)?.unwrap_or_default(),
        });
        self.0.set_boundary(&made).map_err(|error| to_js(&error))
    }

    /// Sets the rotation clockwise to `degrees`.
    ///
    /// # Errors
    ///
    /// The core's, as details; `InvalidArgument` for an integer out of range; a `TypeError` for a wrong option.
    #[wasm_bindgen(js_name = setRotation)]
    pub fn set_rotation(&self, options: &JsValue) -> Result<(), JsValue> {
        let made = options!(|key| SetRotationOptions {
            degrees: needed(options, key, "Page.setRotation")?,
        });
        self.0.set_rotation(&made).map_err(|error| to_js(&error))
    }

    /// The size as displayed, in points.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(unchecked_return_type = "{ height: number; width: number }")]
    pub fn size(&self) -> Result<JsValue, JsValue> {
        let size = self.0.size().map_err(|error| to_js(&error))?;
        record([("height", size.height.into()), ("width", size.width.into())])
    }

    /// The text spans, in reading order when `reading_order`.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn text(&self, reading_order: bool) -> Result<TextSpans, JsValue> {
        let options = record!(TextOptions {
            reading_order: reading_order,
        });
        self.0
            .text(&options)
            .map(TextSpans)
            .map_err(|error| to_js(&error))
    }

    /// The matrix from displayed coordinates to default user space.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(
        js_name = userSpaceMatrix,
        unchecked_return_type = "{ dx: number; dy: number; m11: number; m12: number; m21: number; m22: number }"
    )]
    pub fn user_space_matrix(&self) -> Result<JsValue, JsValue> {
        let matrix = self.0.user_space_matrix().map_err(|error| to_js(&error))?;
        record([
            ("dx", matrix.dx.into()),
            ("dy", matrix.dy.into()),
            ("m11", matrix.m11.into()),
            ("m12", matrix.m12.into()),
            ("m21", matrix.m21.into()),
            ("m22", matrix.m22.into()),
        ])
    }
}

/// A prepared signature waiting for the signer.
#[wasm_bindgen]
#[derive(Debug)]
pub struct PendingSignature(signatures::PendingSignature);

#[wasm_bindgen]
impl PendingSignature {
    /// Writes the signature with `privateKey`, `signature` and `timestamp`; names as in the core.
    ///
    /// # Errors
    ///
    /// The core's, as details; a `TypeError` for a wrong option.
    pub fn finalize(&self, options: &JsValue) -> Result<(), JsValue> {
        let made = options!(|key| FinalizeSignatureOptions {
            private_key: bytes(options, key)?,
            signature: bytes(options, key)?,
            timestamp: bytes(options, key)?,
        });
        self.0.finalize(&made).map_err(|error| to_js(&error))
    }

    /// The bytes the signer signs.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(js_name = toSign)]
    pub fn to_sign(&self) -> Result<Vec<u8>, JsValue> {
        self.0.to_sign().map_err(|error| to_js(&error))
    }
}

/// Limits shared by the documents opened with it.
#[wasm_bindgen]
#[derive(Clone, Debug)]
pub struct ResourcePolicy(limits::ResourcePolicy);

#[wasm_bindgen]
impl ResourcePolicy {
    /// A policy with the limits `cacheLimit`, `decodedLimit`, `depthLimit`, `memoryBudget`, `objectLimit` and
    /// `warningLimit` of `options`; `undefined` for the default.
    ///
    /// # Errors
    ///
    /// The core's, as details, its operation `ResourcePolicy.create`; `InvalidArgument` for an integer out of range;
    /// a `TypeError` for a wrong option.
    pub fn create(options: &JsValue) -> Result<Self, JsValue> {
        /// The operation, as JavaScript names it.
        const CREATE: &str = "ResourcePolicy.create";
        let made = options!(|key| ResourcePolicyOptions {
            cache_limit: whole(options, key, CREATE)?,
            decoded_limit: whole(options, key, CREATE)?,
            depth_limit: whole(options, key, CREATE)?,
            memory_budget: whole(options, key, CREATE)?,
            object_limit: whole(options, key, CREATE)?,
            warning_limit: whole(options, key, CREATE)?,
        });
        limits::ResourcePolicy::new(&made)
            .map(Self)
            .map_err(|error| details(&error, CREATE))
    }

    /// The same policy, for `Document::open` to take.
    #[must_use = "it has no effect but its result"]
    pub fn share(&self) -> Self {
        self.clone()
    }
}

/// A signature in the document.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Signature(signatures::Signature);

#[wasm_bindgen]
impl Signature {
    /// Its field, signer and properties, names as in the core.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(
        unchecked_return_type = "{ certificates: Uint8Array; contact: string; digest: import(\"../index.js\").Digest; field: string; kind: import(\"../index.js\").SignatureKind; location: string; reason: string; signer: string; signingTime: string; timestampTime: string }"
    )]
    pub fn info(&self) -> Result<JsValue, JsValue> {
        let found = self.0.info().map_err(|error| to_js(&error))?;
        record([
            (
                "certificates",
                Uint8Array::from(found.certificates.as_slice()).into(),
            ),
            ("contact", found.contact.into()),
            ("digest", found.digest.name().into()),
            ("field", found.field.into()),
            ("kind", found.kind.name().into()),
            ("location", found.location.into()),
            ("reason", found.reason.into()),
            ("signer", found.signer.into()),
            ("signingTime", found.signing_time.into()),
            ("timestampTime", found.timestamp_time.into()),
        ])
    }

    /// Checks the signature with `crls`, `ocsp`, `roots` and `time`; names as in the core.
    ///
    /// # Errors
    ///
    /// The core's, as details; a `TypeError` for a wrong option.
    #[wasm_bindgen(
        unchecked_return_type = "{ changes: import(\"../index.js\").ChangeStatus; intact: boolean; revocation: import(\"../index.js\").Revocation; trusted: boolean }"
    )]
    pub fn verify(&self, options: &JsValue) -> Result<JsValue, JsValue> {
        let made = options!(|key| VerifyOptions {
            crls: bytes(options, key)?,
            ocsp: bytes(options, key)?,
            roots: bytes(options, key)?,
            time: text(options, key)?.unwrap_or_default(),
        });
        let found = self.0.verify(&made).map_err(|error| to_js(&error))?;
        record([
            ("changes", found.changes.name().into()),
            ("intact", found.intact.into()),
            ("revocation", found.revocation.name().into()),
            ("trusted", found.trusted.into()),
        ])
    }
}

/// A cursor over a document's signatures.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Signatures(signatures::Signatures);

#[wasm_bindgen]
impl Signatures {
    /// The next signature; `undefined` after the last.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    pub fn next(&self) -> Result<Option<Signature>, JsValue> {
        self.0
            .next()
            .map(|found| found.map(Signature))
            .map_err(|error| to_js(&error))
    }
}

/// Output that only appends.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Sink(output::Sink);

#[wasm_bindgen]
impl Sink {
    /// A sink over callback `id` of the JavaScript table.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(js_name = fromAppend)]
    pub fn from_append(id: u32) -> Result<Self, JsValue> {
        let append: Arc<dyn Append> = Arc::new(Callback { id });
        output::Sink::from_append(&append, &AppendSinkOptions::default())
            .map(Self)
            .map_err(|error| to_js(&error))
    }

    /// A sink that holds its bytes in memory.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(js_name = inMemory)]
    pub fn in_memory() -> Result<Self, JsValue> {
        output::Sink::in_memory(&MemorySinkOptions::default())
            .map(Self)
            .map_err(|error| to_js(&error))
    }

    /// Takes the bytes appended so far, leaving the sink empty.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(js_name = takeBytes)]
    pub fn take_bytes(&self) -> Result<Vec<u8>, JsValue> {
        self.0.take_bytes().map_err(|error| to_js(&error))
    }
}

/// Input with a size and reads at an offset.
#[wasm_bindgen]
#[derive(Debug)]
pub struct Source(input::Source);

#[wasm_bindgen]
impl Source {
    /// A source over input `id` of the JavaScript table, `size` bytes long.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(js_name = fromTable)]
    pub fn from_table(id: u32, size: u64) -> Result<Self, JsValue> {
        let read_at: Arc<dyn ReadAt> = Arc::new(Input {
            id,
            size,
            windows: Mutex::new(Vec::new()),
        });
        input::Source::from_read_at(&read_at, &ReadAtSourceOptions::default())
            .map(Self)
            .map_err(|error| to_js(&error))
    }

    /// The same source, for a call that takes it.
    #[must_use = "it has no effect but its result"]
    pub fn share(&self) -> Self {
        Self(self.0.clone())
    }
}

/// A cursor over a page's text spans.
#[wasm_bindgen]
#[derive(Debug)]
pub struct TextSpans(extract::TextSpans);

#[wasm_bindgen]
impl TextSpans {
    /// The next span; `undefined` after the last.
    ///
    /// # Errors
    ///
    /// The core's, as details.
    #[wasm_bindgen(
        unchecked_return_type = "{ color: string; font: string; fontSize: number; height: number; layer: null; opacity: number; text: string; width: number; x: number; y: number } | undefined"
    )]
    pub fn next(&self) -> Result<JsValue, JsValue> {
        self.0
            .next()
            .map_err(|error| to_js(&error))?
            .map_or(Ok(JsValue::UNDEFINED), |span| {
                record([
                    ("color", span.color.into()),
                    ("font", span.font.into()),
                    ("fontSize", span.font_size.into()),
                    ("height", span.height.into()),
                    ("layer", JsValue::NULL),
                    ("opacity", span.opacity.into()),
                    ("text", span.text.into()),
                    ("width", span.width.into()),
                    ("x", span.x.into()),
                    ("y", span.y.into()),
                ])
            })
    }
}

/// A copy of the `Uint8Array` `key` of `options`; empty when undefined.
///
/// # Errors
///
/// As [`field`]; a `TypeError` unless a `Uint8Array`.
fn bytes(options: &JsValue, key: &str) -> Result<Vec<u8>, JsValue> {
    field(options, key)?.map_or_else(
        || Ok(Vec::new()),
        |value| {
            value
                .dyn_ref::<Uint8Array>()
                .map(Uint8Array::to_vec)
                .ok_or_else(|| wrong(key, "a Uint8Array"))
        },
    )
}

/// `operation` in JavaScript's casing: `Document::page_count` as `Document.pageCount`.
fn camel_case(operation: &str) -> String {
    let mut upper = false;
    operation
        .replace("::", ".")
        .chars()
        .filter_map(|letter| {
            if letter == '_' {
                upper = true;
                return None;
            }
            let cased = if upper {
                letter.to_ascii_uppercase()
            } else {
                letter
            };
            upper = false;
            Some(cased)
        })
        .collect()
}

/// Field `field` in camel case, as its option is named: the bytes and how many are used.
///
/// # Panics
///
/// For a name over [`NAME_BYTES`], which in a constant fails the build.
const fn camel_name(field: &str) -> ([u8; NAME_BYTES], usize) {
    let mut name = [0; NAME_BYTES];
    let mut free: &mut [u8] = &mut name;
    let mut rest = field.as_bytes();
    let (mut upper, mut used) = (false, 0_usize);
    while let Some((&letter, others)) = rest.split_first() {
        rest = others;
        if letter == b'_' {
            upper = true;
            continue;
        }
        // A compile error where the table expands.
        assert!(!free.is_empty(), "an option name over NAME_BYTES");
        let Some((first, after)) = free.split_first_mut() else {
            break;
        };
        *first = if upper {
            letter.to_ascii_uppercase()
        } else {
            letter
        };
        free = after;
        upper = false;
        used = used.saturating_add(1);
    }
    (name, used)
}

/// Calls `starlightpdf::capabilities`; each capability's name.
#[wasm_bindgen(unchecked_return_type = "import(\"../index.js\").Capability[]")]
#[must_use = "it has no effect but its result"]
pub fn capabilities() -> Vec<String> {
    starlightpdf::capabilities()
        .into_iter()
        .map(|capability| capability.name().into())
        .collect()
}

/// String `key` of `options` as the value it names; `None` when undefined.
///
/// # Errors
///
/// As [`text`]; a `TypeError` for a string naming no `T`.
fn choice<T>(options: &JsValue, key: &str) -> Result<Option<T>, JsValue>
where
    T: FromStr<Err = starlightpdf::PdfError>,
{
    text(options, key)?
        .map(|name| parsed(key, &name))
        .transpose()
}

/// How many items the array `key` of `options` has, not copying them; 0 when unset.
///
/// # Errors
///
/// As [`field`]; a `TypeError` unless an array.
fn count(options: &JsValue, key: &str) -> Result<u32, JsValue> {
    field(options, key)?.map_or(Ok(0), |value| {
        value
            .dyn_ref::<Array>()
            .map(Array::length)
            .ok_or_else(|| wrong(key, "an array"))
    })
}

/// A plain object of `error`'s details, failing in JavaScript's `operation`; `offset` a `BigInt`.
fn details(error: &starlightpdf::PdfError, operation: &str) -> JsValue {
    // This binding's reads fail with these two kinds only.
    let io_cause = error.io_cause().map(|kind| {
        if kind == ErrorKind::NotFound {
            "NotFound"
        } else {
            "Other"
        }
    });
    let fields: [(&str, JsValue); 7] = [
        ("code", error.code().name().into()),
        ("number", error.code().number().into()),
        ("message", error.message().into()),
        ("operation", operation.into()),
        (
            "offset",
            error.offset().map_or(JsValue::NULL, JsValue::from),
        ),
        (
            "objectNumber",
            error.object_number().map_or(JsValue::NULL, JsValue::from),
        ),
        ("ioCause", io_cause.map_or(JsValue::NULL, JsValue::from)),
    ];
    record(fields).unwrap_or_else(|failure| failure)
}

/// Option `key` of `options`; `None` when undefined.
///
/// # Errors
///
/// What `Reflect.get` throws, such as a `TypeError` when `options` is not an object.
fn field(options: &JsValue, key: &str) -> Result<Option<JsValue>, JsValue> {
    let value = Reflect::get(options, &key.into())?;
    Ok((!value.is_undefined()).then_some(value))
}

/// Flag `key` of `options`; `unset` when undefined.
///
/// # Errors
///
/// As [`field`]; a `TypeError` unless a boolean.
fn flag(options: &JsValue, key: &str, unset: bool) -> Result<bool, JsValue> {
    field(options, key)?.map_or(Ok(unset), |value| {
        value.as_bool().ok_or_else(|| wrong(key, "a boolean"))
    })
}

/// Calls `starlightpdf::header_version`; `[major, minor]`.
///
/// # Errors
///
/// The core's, as details.
#[wasm_bindgen(js_name = headerVersion)]
pub fn header_version(bytes: &[u8]) -> Result<Vec<u8>, JsValue> {
    starlightpdf::header_version(bytes)
        .map(|version| vec![version.major, version.minor])
        .map_err(|error| to_js(&error))
}

/// A plain object of `id`'s fields.
///
/// # Errors
///
/// As [`record()`].
fn id_record(id: ObjectId) -> Result<JsValue, JsValue> {
    record([
        ("generation", id.generation.into()),
        ("number", id.number.into()),
    ])
}

/// The frames of the image file `image`.
///
/// # Errors
///
/// The core's, as details.
#[wasm_bindgen(js_name = imageFrames)]
pub fn image_frames(image: &Source) -> Result<ImageFrames, JsValue> {
    images::image_frames(&image.0)
        .map(ImageFrames)
        .map_err(|error| to_js(&error))
}

/// `value`, `key` of JavaScript's `operation`, as an integer `T`: a `TypeError` for no integer,
/// `InvalidArgument` for one `T` cannot hold.
///
/// # Errors
///
/// A `TypeError` for no integer, [`ErrorCode::InvalidArgument`] details for one a `T` cannot hold.
fn integer<T>(value: &JsValue, key: &str, operation: &str) -> Result<T, JsValue>
where
    T: TryFrom<i128>,
{
    if !Number::is_integer(value) {
        return Err(wrong(key, "an integer"));
    }
    BigInt::new(value)
        .ok()
        .and_then(|big| i128::try_from(big).ok())
        .and_then(|held| T::try_from(held).ok())
        .ok_or_else(|| {
            let shown = value.as_f64().unwrap_or_default();
            refusal(
                ErrorCode::InvalidArgument,
                operation,
                &format!("{key} {shown} is out of range"),
            )
        })
}

/// The error a read or callback threw as an I/O error.
fn io_error(error: &JsValue) -> io::Error {
    let (name, message) = error.dyn_ref::<Error>().map_or_else(
        || (String::new(), String::from("a callback failed")),
        |thrown| (String::from(thrown.name()), String::from(thrown.message())),
    );
    let kind = if name == "NotFoundError" {
        ErrorKind::NotFound
    } else {
        ErrorKind::Other
    };
    io::Error::new(kind, message)
}

/// Calls `starlightpdf::library_version`.
#[wasm_bindgen(js_name = libraryVersion)]
#[must_use = "it has no effect but its result"]
pub fn library_version() -> String {
    starlightpdf::library_version().into()
}

/// The items of array `key` of `options`; none when undefined.
///
/// # Errors
///
/// As [`field`]; a `TypeError` unless an array.
fn list(options: &JsValue, key: &str) -> Result<Vec<JsValue>, JsValue> {
    field(options, key)?.map_or_else(
        || Ok(Vec::new()),
        |value| {
            value
                .dyn_ref::<Array>()
                .map(Array::to_vec)
                .ok_or_else(|| wrong(key, "an array"))
        },
    )
}

/// The text of `name`, from [`camel_name`].
const fn name_text(name: &'static ([u8; NAME_BYTES], usize)) -> &'static str {
    let Some((text, _)) = name.0.split_at_checked(name.1) else {
        return "";
    };
    match str::from_utf8(text) {
        Ok(found) => found,
        Err(_) => "",
    }
}

/// The values the strings of array `key` of `options` name.
///
/// # Errors
///
/// As [`list`]; a `TypeError` for an item that is not a string naming a `T`.
fn names<T>(options: &JsValue, key: &str) -> Result<Vec<T>, JsValue>
where
    T: FromStr<Err = starlightpdf::PdfError>,
{
    list(options, key)?
        .iter()
        .map(|item| {
            let name = item
                .as_string()
                .ok_or_else(|| wrong(key, "an array of strings"))?;
            parsed(key, &name)
        })
        .collect()
}

/// Integer `key` of `options` of JavaScript's `operation`; a `TypeError` when undefined.
///
/// # Errors
///
/// As [`whole`]; a `TypeError` when undefined.
fn needed<T>(options: &JsValue, key: &str, operation: &str) -> Result<T, JsValue>
where
    T: TryFrom<i128>,
{
    whole(options, key, operation)?.ok_or_else(|| wrong(key, "an integer"))
}

/// No layers from array `key` of `options`, counted, not copied; `NotImplemented` from JavaScript's `operation` for
/// any, as none can be made yet.
///
/// # Errors
///
/// As [`count`]; [`ErrorCode::NotImplemented`] details for any layer.
fn no_layers<T>(options: &JsValue, key: &str, operation: &str) -> Result<Vec<T>, JsValue> {
    if count(options, key)? > 0 {
        return Err(refusal(
            ErrorCode::NotImplemented,
            operation,
            "no implementation yet",
        ));
    }
    Ok(Vec::new())
}

/// Object id `{ generation, number }` of JavaScript's `operation`.
///
/// # Errors
///
/// As [`needed`]: a `TypeError` unless `id` is an object with integers `generation` and `number`, [`ErrorCode::InvalidArgument`] details for one out of range.
fn object_id(id: &JsValue, operation: &str) -> Result<ObjectId, JsValue> {
    let mut made = ObjectId::default();
    made.generation = needed(id, "generation", operation)?;
    made.number = needed(id, "number", operation)?;
    Ok(made)
}

/// The page indices of array `key` of `options` of JavaScript's `operation`; `None` when undefined.
///
/// # Errors
///
/// As [`list`] and [`integer`].
fn pages(options: &JsValue, key: &str, operation: &str) -> Result<Option<Vec<u32>>, JsValue> {
    if field(options, key)?.is_none() {
        return Ok(None);
    }
    list(options, key)?
        .iter()
        .map(|page| integer(page, key, operation))
        .collect::<Result<_, _>>()
        .map(Some)
}

/// The value `name`, given as `key`, names; a `TypeError` for none.
///
/// # Errors
///
/// A `TypeError` when `name` names no `T`.
fn parsed<T>(key: &str, name: &str) -> Result<T, JsValue>
where
    T: FromStr<Err = starlightpdf::PdfError>,
{
    name.parse().map_err(|error: starlightpdf::PdfError| {
        TypeError::new(&format!("{key}: {}", error.message())).into()
    })
}

/// Number `key` of `options`; `None` when undefined.
///
/// # Errors
///
/// As [`field`]; a `TypeError` unless a number.
fn real(options: &JsValue, key: &str) -> Result<Option<f64>, JsValue> {
    field(options, key)?
        .map(|value| value.as_f64().ok_or_else(|| wrong(key, "a number")))
        .transpose()
}

/// The numbers of array `key` of `options`.
///
/// # Errors
///
/// As [`list`]; a `TypeError` for an item that is not a number.
fn reals(options: &JsValue, key: &str) -> Result<Vec<f64>, JsValue> {
    list(options, key)?
        .iter()
        .map(|item| {
            item.as_f64()
                .ok_or_else(|| wrong(key, "an array of numbers"))
        })
        .collect()
}

/// A plain object of `fields`.
///
/// # Errors
///
/// What `Reflect.set` throws, which only a setter on `Object.prototype` can.
fn record<const N: usize>(fields: [(&str, JsValue); N]) -> Result<JsValue, JsValue> {
    let object = Object::new();
    fields
        .into_iter()
        .try_for_each(|(key, value)| Reflect::set(&object, &key.into(), &value).map(drop))?;
    Ok(object.into())
}

/// The details of `operation` failing with `code` and `message`, found before the core runs.
fn refusal(code: ErrorCode, operation: &str, message: &str) -> JsValue {
    record([
        ("code", code.name().into()),
        ("number", code.number().into()),
        ("message", message.into()),
        ("operation", operation.into()),
        ("offset", JsValue::NULL),
        ("objectNumber", JsValue::NULL),
        ("ioCause", JsValue::NULL),
    ])
    .unwrap_or_else(|failure| failure)
}

/// The `RenderOptions` fields of `options`; `NotImplemented` for hidden layers, as none can be made yet.
///
/// # Errors
///
/// As [`choice`], [`whole`] and [`no_layers`]: a `TypeError` for a wrong option, [`ErrorCode::InvalidArgument`] details for an integer out of range, [`ErrorCode::NotImplemented`] details for hidden layers.
fn render_options(options: &JsValue) -> Result<RenderOptions, JsValue> {
    /// The operation, as JavaScript names it.
    const RENDER: &str = "Page.render";
    Ok(options!(|key| RenderOptions {
        color_space: choice(options, key)?.unwrap_or_default(),
        fit: whole(options, key, RENDER)?,
        format: choice(options, key)?.unwrap_or_default(),
        quality: whole(options, key, RENDER)?,
        resolution: whole(options, key, RENDER)?,
        usage: choice(options, key)?.unwrap_or_default(),
        hidden_layers: no_layers(options, key, RENDER)?,
    }))
}

/// The `SaveOptions` fields of `options`.
///
/// # Errors
///
/// As [`flag`], [`bytes`], [`choice`], [`whole`], [`names`], [`text`] and [`version`]: a `TypeError` for a wrong option, [`ErrorCode::InvalidArgument`] details for an integer out of range.
fn save_options(options: &JsValue) -> Result<SaveOptions, JsValue> {
    /// The operation, as JavaScript names it.
    const SAVE: &str = "Document.save";
    Ok(options!(|key| SaveOptions {
        allow_loss: flag(options, key, false)?,
        break_signatures: flag(options, key, false)?,
        cipher: choice(options, key)?,
        color_space: choice(options, key)?,
        image_quality: whole(options, key, SAVE)?,
        image_resolution: whole(options, key, SAVE)?,
        mode: choice(options, key)?.unwrap_or_default(),
        optimizations: names(options, key)?,
        owner_password: text(options, key)?.unwrap_or_default(),
        recipients: bytes(options, key)?,
        restrictions: names(options, key)?,
        standards: names(options, key)?,
        user_password: text(options, key)?.unwrap_or_default(),
        version: version(options, key, SAVE)?,
    }))
}

/// The sources of array `key` of `options`, which it takes.
///
/// # Errors
///
/// As [`list`]; a `TypeError` for an item that is not a `Source`.
fn sources(options: &JsValue, key: &str) -> Result<Vec<input::Source>, JsValue> {
    list(options, key)?
        .iter()
        .map(|item| {
            Source::try_from_js_value_ref(item)
                .map(|held| held.0)
                .ok_or_else(|| wrong(key, "an array of Sources"))
        })
        .collect()
}

/// The strings of array `key` of `options`.
///
/// # Errors
///
/// As [`list`]; a `TypeError` for an item that is not a string.
fn strings(options: &JsValue, key: &str) -> Result<Vec<String>, JsValue> {
    list(options, key)?
        .iter()
        .map(|item| {
            item.as_string()
                .ok_or_else(|| wrong(key, "an array of strings"))
        })
        .collect()
}

/// String `key` of `options`; `None` when undefined.
///
/// # Errors
///
/// As [`field`]; a `TypeError` unless a string.
fn text(options: &JsValue, key: &str) -> Result<Option<String>, JsValue> {
    field(options, key)?
        .map(|value| value.as_string().ok_or_else(|| wrong(key, "a string")))
        .transpose()
}

/// A plain object of `error`'s details, its operation in JavaScript's casing; `offset` a `BigInt`.
fn to_js(error: &starlightpdf::PdfError) -> JsValue {
    details(error, &camel_case(error.operation()))
}

/// The details of `operation` failing `Unsupported` with `message`, found before the core runs.
#[wasm_bindgen]
#[must_use = "it makes the error without raising it"]
pub fn unsupported(operation: &str, message: &str) -> JsValue {
    refusal(ErrorCode::Unsupported, operation, message)
}

/// Version `[major, minor]` `key` of `options` of JavaScript's `operation`; `None` when undefined.
///
/// # Errors
///
/// As [`field`]; a `TypeError` unless `[major, minor]` of integers, [`ErrorCode::InvalidArgument`] details for a part outside 0 to 255.
fn version(options: &JsValue, key: &str, operation: &str) -> Result<Option<Version>, JsValue> {
    field(options, key)?
        .map(|value| {
            let parts = value
                .dyn_ref::<Array>()
                .filter(|parts| parts.length() == 2)
                .ok_or_else(|| wrong(key, "[major, minor]"))?;
            let mut made = Version::default();
            made.major = integer(&parts.get(0), key, operation)?;
            made.minor = integer(&parts.get(1), key, operation)?;
            Ok(made)
        })
        .transpose()
}

/// Integer `key` of `options` of JavaScript's `operation`; `None` when undefined.
///
/// # Errors
///
/// As [`field`] and [`integer`]: a `TypeError` for no integer, [`ErrorCode::InvalidArgument`] details for one a `T` cannot hold.
fn whole<T>(options: &JsValue, key: &str, operation: &str) -> Result<Option<T>, JsValue>
where
    T: TryFrom<i128>,
{
    field(options, key)?
        .map(|value| integer(&value, key, operation))
        .transpose()
}

/// A `TypeError`: `key` must be `kind`.
fn wrong(key: &str, kind: &str) -> JsValue {
    TypeError::new(&format!("{key} must be {kind}")).into()
}
