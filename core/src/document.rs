//! Documents: open, inspect, change and save.

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use core::fmt::{self, Debug, Formatter};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::analysis::{CompareOptions, Differences};
use crate::annotations::GenerateAppearancesOptions;
use crate::arrange::{
    ImposeOptions, Imposition, InsertBlankPageOptions, InsertPagesOptions, InsertTocOptions,
    SplitBy, SplitOptions,
};
use crate::attachments::{
    AddAttachmentOptions, Attachment, Attachments, Collection, SetCollectionOptions,
};
use crate::carry::{self, Tree};
use crate::compliance::{
    Deviations, Elements, OutputIntent, SetLanguageOptions, SetOutputIntentOptions, Standard,
    TagOptions, ValidateOptions,
};
use crate::decryption::Protection;
use crate::edit::{
    ApplyRedactionsOptions, FlattenOptions, REPLACE, ReplaceTextOptions, StampOptions,
};
use crate::extract::{
    ConvertToOptions, Hits, OutputFormat, RecognizeOptions, SEARCH, Search, SearchOptions,
};
use crate::fonts::{self, AddFontOptions, Font, Fonts};
use crate::forms::{
    self, ExportDataOptions, Fault, Fields, ImportDataOptions, SetXfaOptions, XfaOptions,
};
use crate::impose::{self, Grid};
use crate::input::Source;
use crate::insert;
use crate::layers::{AddLayerOptions, Layer, Layers};
use crate::limits::ResourcePolicy;
use crate::metadata::{
    InfoDictionary, SetInfoDictionaryOptions, SetXmpOptions, iso_date, pdf_date, text, text_string,
};
use crate::names::names;
use crate::navigation::{
    self, AddArticleOptions, AddBookmarkOptions, Articles, Bookmark, Bookmarks,
    DeleteLabelRangeOptions, Destinations, LabelRanges, Scripts, SetDestinationOptions,
    SetLabelRangeOptions, SetScriptOptions, SetViewerSettingsOptions, ViewerSettings,
};
use crate::objects::{
    AddObjectOptions, ObjectId, ObjectOptions, SetObjectOptions, SetStreamDataOptions,
    StreamDataOptions, XrefEntries,
};
use crate::output::Sink;
use crate::overlay::{Dictionary, Object, Overlay, Reading};
use crate::page::{self, Page};
use crate::part::{self, Pages, Part};
use crate::progress::Progress;
#[cfg(feature = "rendering")]
use crate::render;
use crate::rendering::{ColorSpace, PrintOptions};
use crate::security::{Cipher, Encryption, Permission, SanitizeOptions};
use crate::signatures::{
    self, AddVerificationDataOptions, PendingSignature, PrepareSignatureOptions, Signatures,
    VerificationItems,
};
#[cfg(feature = "rendering")]
use crate::store::Leads;
use crate::store::{Objects, Store};
use crate::stream;
use crate::writer::{self, Rewrite};
use crate::{ErrorCode, PdfError, Version};

/// A4, 210 × 297 mm, in points to 4 decimals (ISO 216; ISO 32000-2:2020, 8.3.2.3).
const A4: [f64; 2] = [595.2756, 841.8898];

/// The information dictionary's keys, as [`InfoDictionary`]'s fields are ordered, and whether
/// each holds a date (ISO 32000-2:2020, 14.3.3).
const INFO_KEYS: [(&[u8], bool); 8] = [
    (b"Author", false),
    (b"CreationDate", true),
    (b"Creator", false),
    (b"Keywords", false),
    (b"ModDate", true),
    (b"Producer", false),
    (b"Subject", false),
    (b"Title", false),
];

/// A part of fewer than one in this many of the source's pages is saved with a table of only the
/// objects it reaches.
const SPARSE: u64 = 8;

/// Options for [`Document::close`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct CloseOptions;

/// Options for [`Document::convert_from`].
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct ConvertFromOptions {
    /// Directory relative resources load from; `None`: no external resources.
    pub base: Option<PathBuf>,
    /// Text columns; `None`: 1.
    pub columns: Option<u32>,
    /// JSON that fills a [`InputFormat::Template`].
    pub data: String,
    /// HTML repeated at each page's foot; `{page}` and `{pages}` become numbers.
    pub footer: String,
    /// The input's format.
    pub format: InputFormat,
    /// As `footer`, at the head.
    pub header: String,
    /// Page margin in points; `None`: 36.
    pub margin: Option<f64>,
    /// Page height in points; `None`: A4.
    pub page_height: Option<f64>,
    /// Page width in points; `None`: A4.
    pub page_width: Option<f64>,
}

/// Options for [`Document::create`].
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct CreateOptions {
    /// As [`OpenOptions::cmap_names`].
    pub cmap_names: Vec<String>,
    /// As [`OpenOptions::cmaps`].
    pub cmaps: Vec<Source>,
    /// The PDF version; `None`: 2.0.
    pub version: Option<Version>,
}

/// An open PDF: its source plus an overlay of changes.
#[derive(Clone, Debug)]
pub struct Document {
    /// The changes.
    overlay: Arc<Overlay>,
    /// Whether a part of a split: a new file, whose saves write the source decrypted and a new
    /// file identifier (ISO 32000-2:2020, 7.6, 14.4).
    part: bool,
    /// Whether a part of few of the source's pages, whose saves keep a table of only the objects
    /// they reach.
    sparse: bool,
    /// The shared state.
    store: Arc<Store>,
}

impl Document {
    /// Adds an article (ISO 32000-2:2020, 12.4.3).
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn add_article(&self, options: &AddArticleOptions) -> Result<(), PdfError> {
        let _: &AddArticleOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::add_article",
        ))
    }

    /// Embeds `source` as a file.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`].
    pub fn add_attachment(
        &self,
        source: &Source,
        options: &AddAttachmentOptions,
    ) -> Result<Attachment, PdfError> {
        let _: &Source = source;
        let _: &AddAttachmentOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::add_attachment",
        ))
    }

    /// Adds a bookmark under `parent`, or at the top level, at `index` among its siblings; past
    /// their count, a colour other than RGB or a target not valid or past the last page is
    /// [`ErrorCode::InvalidArgument`]; a malformed page box counts as absent, a warning
    /// unless strict; a failure changes nothing (ISO 32000-2:2020, 7.7.3.3, 12.3.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn add_bookmark(
        &self,
        parent: Option<&Bookmark>,
        options: &AddBookmarkOptions,
    ) -> Result<Bookmark, PdfError> {
        navigation::add_bookmark((&self.store, &self.overlay), parent, options)
    }

    /// Adds the TrueType or OpenType font file in `source`, read whole, for drawing text by its
    /// PostScript name, `name` ID 6; the document changes, and the font is embedded, once text is
    /// drawn in it (ISO 32000-2:2020, 9.7, 9.9). The same file added again is the same font.
    ///
    /// Another font of the name is [`ErrorCode::InvalidArgument`]; a damaged one, or one without
    /// a table or name needed, [`ErrorCode::Malformed`]; a collection, WOFF, Type 1, a bare CFF
    /// or `CFF2`, bitmaps alone, or one whose `OS/2` `fsType` forbids embedding outlines,
    /// [`ErrorCode::Unsupported`]; one past 256 MiB or the decoded limit,
    /// [`ErrorCode::LimitExceeded`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`] inside a read of `source`, [`ErrorCode::CapabilityMissing`] without rendering built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`].
    pub fn add_font(&self, source: &Source, options: &AddFontOptions) -> Result<Font, PdfError> {
        self.overlay.ensure_open(fonts::ADD)?;
        #[cfg(feature = "rendering")]
        {
            fonts::add((&self.store, &self.overlay), source, options)
        }
        #[cfg(not(feature = "rendering"))]
        {
            let _: &Source = source;
            let _: &AddFontOptions = options;
            Err(PdfError::new(ErrorCode::CapabilityMissing, fonts::ADD))
        }
    }

    /// Adds a layer (optional content group).
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn add_layer(&self, options: &AddLayerOptions) -> Result<Layer, PdfError> {
        let _: &AddLayerOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::add_layer",
        ))
    }

    /// Adds an object from PDF syntax.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn add_object(&self, options: &AddObjectOptions) -> Result<ObjectId, PdfError> {
        let _: &AddObjectOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::add_object",
        ))
    }

    /// Adds certificates and revocation data for long-term validation.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn add_verification_data(
        &self,
        options: &AddVerificationDataOptions,
    ) -> Result<(), PdfError> {
        let _: &AddVerificationDataOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::add_verification_data",
        ))
    }

    /// Removes the content under the redaction marks of the pages `options` name; what describes
    /// those pages and the forms and images it changes (thumbnails, metadata, private data,
    /// associated files); and the words structure gives for what it removes. Fills each mark's
    /// area with its interior colour, then removes the marks (ISO 32000-2:2020, 12.5.6.23).
    /// Bookmarks, the document's information and metadata, embedded files, and what other pages
    /// show stay as they are. All or nothing: a failure leaves the document unchanged. Once
    /// applied, only a rewrite saves.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::CapabilityMissing`] without rendering built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`] for a page past the last, [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`] for what cannot be removed, such as text in a composite font the file does not embed.
    pub fn apply_redactions(
        &self,
        progress: Option<&dyn Progress>,
        options: &ApplyRedactionsOptions,
    ) -> Result<(), PdfError> {
        /// The operation.
        const APPLY: &str = "Document::apply_redactions";
        self.overlay.ensure_open(APPLY)?;
        let count = self.page_count()?;
        let pages = options.pages.as_deref();
        if pages.is_some_and(|listed| listed.iter().any(|index| *index >= count)) {
            return Err(PdfError::new(ErrorCode::InvalidArgument, APPLY));
        }
        if pages.is_some_and(<[u32]>::is_empty) {
            return Ok(());
        }
        #[cfg(feature = "rendering")]
        return render::redact::page::apply(&self.store, &self.overlay, progress, (pages, count));
        #[cfg(not(feature = "rendering"))]
        {
            let _: Option<&dyn Progress> = progress;
            let (_call, objects) = self.store.call(APPLY);
            let overlay = &*self.overlay;
            let mut all = if pages.is_none() {
                Some(part::Leaves::new(objects, overlay)?)
            } else {
                None
            };
            let mut listed = pages.map(<[u32]>::iter);
            loop {
                let next = match (listed.as_mut(), all.as_mut()) {
                    (Some(indices), _) => indices
                        .next()
                        .map(|&index| page::find(&self.store, &self.overlay, index))
                        .transpose()?
                        .map(|found| found.object()),
                    (None, Some(leaves)) => leaves.next(objects, overlay)?,
                    (None, None) => None,
                };
                let Some(id) = next else {
                    return Ok(());
                };
                if marks(objects, overlay, id)? {
                    return Err(PdfError::new(ErrorCode::CapabilityMissing, APPLY));
                }
            }
        }
    }

    /// The articles.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn articles(&self) -> Result<Articles, PdfError> {
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::articles",
        ))
    }

    /// The embedded files.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn attachments(&self) -> Result<Attachments, PdfError> {
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::attachments",
        ))
    }

    /// The top-level bookmarks, the outline read once: an item reached twice or without a title,
    /// or a wrong `Count`, is a warning unless strict; nesting past the depth limit is
    /// [`ErrorCode::LimitExceeded`] (ISO 32000-2:2020, 12.3.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn bookmarks(&self) -> Result<Bookmarks, PdfError> {
        navigation::bookmarks(&self.store, &self.overlay)
    }

    /// The document catalog's object: the trailer's `Root`, or without a trailer, or a damaged one
    /// without it before the damage, the catalog last in the file (ISO 32000-2:2020, 7.5.5, 7.7.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn catalog(&self) -> Result<ObjectId, PdfError> {
        /// The operation.
        const CATALOG: &str = "Document::catalog";
        self.overlay.ensure_open(CATALOG)?;
        let (_call, objects) = self.store.call(CATALOG);
        if !self.overlay.is_changed() {
            return objects.catalog();
        }
        self.overlay
            .catalog(objects)?
            .0
            .ok_or_else(|| objects.malformed())
    }

    /// Invalidates the document, its clones, pages and annotations: each later call fails with
    /// [`ErrorCode::DocumentClosed`], one already running finishes or fails likewise; never writes.
    /// Its changes and source are freed with the last handle. Closing again does nothing.
    ///
    /// # Errors
    ///
    /// None.
    pub fn close(&self, options: &CloseOptions) -> Result<(), PdfError> {
        let _: &CloseOptions = options;
        self.overlay.close();
        Ok(())
    }

    /// The collection settings; `view` is `None` for a plain document.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn collection(&self) -> Result<Collection, PdfError> {
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::collection",
        ))
    }

    /// Compares with `other`.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::CapabilityMissing`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn compare(
        &self,
        other: &Self,
        progress: Option<&dyn Progress>,
        options: &CompareOptions,
    ) -> Result<Differences, PdfError> {
        let _: &Self = other;
        let _: Option<&dyn Progress> = progress;
        let _: &CompareOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::compare",
        ))
    }

    /// A new document laid out from HTML, Markdown, a template, Office files or images.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::CapabilityMissing`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`], [`ErrorCode::Unsupported`].
    pub fn convert_from(
        sources: &[Source],
        policy: Option<&ResourcePolicy>,
        progress: Option<&dyn Progress>,
        options: &ConvertFromOptions,
    ) -> Result<Self, PdfError> {
        let _: &[Source] = sources;
        let _: Option<&ResourcePolicy> = policy;
        let _: Option<&dyn Progress> = progress;
        let _: &ConvertFromOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::convert_from",
        ))
    }

    /// Writes the text of the pages as plain text, Markdown (`CommonMark` 0.31.2) or HTML, a page
    /// at a time: the paragraphs and headings [`Page::blocks`] gives in
    /// [`BlockUnit::Paragraph`](crate::extract::BlockUnit::Paragraph). Progress counts pages.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`] while another operation has `sink`, [`ErrorCode::Cancelled`], [`ErrorCode::CapabilityMissing`] without conversion built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`] for a page past the last, [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotImplemented`] for Word, Excel, JSON and XML, [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`] as [`Page::blocks`].
    pub fn convert_to(
        &self,
        sink: &Sink,
        progress: Option<&dyn Progress>,
        options: &ConvertToOptions,
    ) -> Result<(), PdfError> {
        /// The operation.
        const CONVERT: &str = "Document::convert_to";
        self.overlay.ensure_open(CONVERT)?;
        let count = self.page_count()?;
        let pages = options.pages.as_deref();
        if pages.is_some_and(|listed| listed.iter().any(|index| *index >= count)) {
            return Err(PdfError::new(ErrorCode::InvalidArgument, CONVERT));
        }
        let format = options.format;
        if !matches!(
            format,
            OutputFormat::Html | OutputFormat::Markdown | OutputFormat::Text
        ) {
            return Err(PdfError::new(ErrorCode::NotImplemented, CONVERT));
        }
        #[cfg(feature = "conversion")]
        {
            let _in_use = sink.take(CONVERT)?;
            let (_call, objects) = self.store.call(CONVERT);
            let title = if format == OutputFormat::Html {
                self.info(objects)
                    .and_then(|(.., info)| self.overlay.entry(objects, &info, b"Title"))
                    .map(|found| {
                        if let Object::String(bytes) = found {
                            text(&bytes)
                        } else {
                            String::new()
                        }
                    })
            } else {
                Ok(String::new())
            };
            let written = title.and_then(|found| {
                render::convert::write(
                    (&self.store, &self.overlay),
                    (sink, progress),
                    (format, &found),
                    (pages, count),
                )
            });
            sink.finish(written, CONVERT)
        }
        #[cfg(not(feature = "conversion"))]
        {
            let _: (&Sink, Option<&dyn Progress>) = (sink, progress);
            Err(PdfError::new(ErrorCode::CapabilityMissing, CONVERT))
        }
    }

    /// A new document with no pages.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::InvalidArgument`].
    pub fn create(
        policy: Option<&ResourcePolicy>,
        options: &CreateOptions,
    ) -> Result<Self, PdfError> {
        /// The operation.
        const CREATE: &str = "Document::create";
        let version = options.version.unwrap_or(Version { major: 2, minor: 0 });
        if !matches!((version.major, version.minor), (1, 0..=7) | (2, 0)) {
            return Err(PdfError::new(ErrorCode::InvalidArgument, CREATE));
        }
        let cmaps = supplied(&options.cmap_names, &options.cmaps, CREATE)?;
        let store = Arc::new(Store::create(policy, version, cmaps)?);
        let overlay = Overlay::new(1, store.hold(0, CREATE)?);
        let pages = overlay.add(
            Object::Dictionary(vec![
                (b"Type".to_vec(), Object::Name(b"Pages".to_vec())),
                (b"Kids".to_vec(), Object::Array(Vec::new())),
                (b"Count".to_vec(), Object::Integer(0)),
            ]),
            CREATE,
        )?;
        let catalog = overlay.add(
            Object::Dictionary(vec![
                (b"Type".to_vec(), Object::Name(b"Catalog".to_vec())),
                (b"Pages".to_vec(), Object::Reference(pages)),
            ]),
            CREATE,
        )?;
        overlay.set_trailer(vec![(b"Root".to_vec(), Object::Reference(catalog))]);
        Ok(Self {
            overlay: Arc::new(overlay),
            part: false,
            sparse: false,
            store,
        })
    }

    /// Removes the label range that begins at `start`; its pages join the range before.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn delete_label_range(&self, options: &DeleteLabelRangeOptions) -> Result<(), PdfError> {
        let _: &DeleteLabelRangeOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::delete_label_range",
        ))
    }

    /// The named destinations.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn destinations(&self) -> Result<Destinations, PdfError> {
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::destinations",
        ))
    }

    /// How many warnings the policy's limit kept out of `warnings`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::DocumentClosed`].
    pub fn dropped_warnings(&self) -> Result<u64, PdfError> {
        self.overlay.ensure_open("Document::dropped_warnings")?;
        Ok(self.store.dropped_warnings())
    }

    /// The structure elements, in reading order.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn elements(&self) -> Result<Elements, PdfError> {
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::elements",
        ))
    }

    /// How the document is protected: the cipher, what `P` denies and whether certificates are
    /// used (ISO 32000-2:2020, 7.6.2 and 7.6.4.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::DocumentClosed`].
    pub fn encryption(&self) -> Result<Encryption, PdfError> {
        self.overlay.ensure_open("Document::encryption")?;
        Ok(self.store.encryption())
    }

    /// Writes form values or annotations as FDF, XFDF, XML or JSON.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn export_data(&self, sink: &Sink, options: &ExportDataOptions) -> Result<(), PdfError> {
        let _: &Sink = sink;
        let _: &ExportDataOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::export_data",
        ))
    }

    /// The terminal form fields, each once, in field tree order, as the form's `Fields` and their
    /// `Kids` give them; a field reached again, or a terminal one without a known `FT`, is left out,
    /// a warning unless strict (ISO 32000-2:2020, 12.7.3, 12.7.4).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::Unsupported`].
    pub fn fields(&self) -> Result<Fields, PdfError> {
        forms::list((&self.store, &self.overlay))
    }

    /// Merges annotations, fields, layers or transparency into the page content.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn flatten(
        &self,
        progress: Option<&dyn Progress>,
        options: &FlattenOptions,
    ) -> Result<(), PdfError> {
        let _: Option<&dyn Progress> = progress;
        let _: &FlattenOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::flatten",
        ))
    }

    /// The fonts used.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn fonts(&self) -> Result<Fonts, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Document::fonts"))
    }

    /// Generates appearance streams for annotations and fields.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn generate_appearances(
        &self,
        progress: Option<&dyn Progress>,
        options: &GenerateAppearancesOptions,
    ) -> Result<(), PdfError> {
        let _: Option<&dyn Progress> = progress;
        let _: &GenerateAppearancesOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::generate_appearances",
        ))
    }

    /// Whether the document differs from its source: an edit, or made by [`Self::create`] or a
    /// split.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::DocumentClosed`].
    pub fn has_changes(&self) -> Result<bool, PdfError> {
        self.overlay.ensure_open("Document::has_changes")?;
        Ok(self.overlay.is_changed())
    }

    /// Reads form values or annotations from FDF, XFDF, XML or JSON.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`].
    pub fn import_data(
        &self,
        source: &Source,
        options: &ImportDataOptions,
    ) -> Result<(), PdfError> {
        let _: &Source = source;
        let _: &ImportDataOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::import_data",
        ))
    }

    /// A new document whose sheets hold the pages in order, `columns` × `rows` a sheet, left to
    /// right, then top to bottom, in equal cells with `margin` around the sheet and between them.
    /// Each page shows as displayed, cut to its crop box, scaled by one factor to fit its cell and
    /// centred there; layers keep their default visibility (ISO 32000-2:2020, 7.7.3.3, 8.10,
    /// 8.11.4.3). Its annotations, form fields and page actions, and whatever a split part leaves
    /// out, fail with [`ErrorCode::LossRefused`] unless `allow_loss`, which leaves them out.
    /// `progress` is told each sheet. No cell, 0 `columns` or `rows`, or a number negative or not
    /// finite fail with [`ErrorCode::InvalidArgument`]; [`Imposition::Booklet`],
    /// [`Imposition::Poster`] and [`Imposition::Tile`] with [`ErrorCode::NotImplemented`]. The
    /// result reads this document: after its next edit, it fails with
    /// [`ErrorCode::StaleHandle`]. Its save fails with [`ErrorCode::LimitExceeded`] once decoding
    /// the pages' content takes more work than this file's size gives.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::LossRefused`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn impose(
        &self,
        progress: Option<&dyn Progress>,
        options: &ImposeOptions,
    ) -> Result<Self, PdfError> {
        /// The operation.
        const IMPOSE: &str = "Document::impose";
        self.overlay.ensure_open(IMPOSE)?;
        if options.kind != Imposition::NUp {
            return Err(PdfError::new(ErrorCode::NotImplemented, IMPOSE));
        }
        let [width, height] = A4;
        let grid = Grid::new(options, [height, width])
            .ok_or_else(|| PdfError::new(ErrorCode::InvalidArgument, IMPOSE))?;
        let (_call, objects) = self.store.call(IMPOSE);
        let reading = Reading::new(&self.overlay);
        if !options.allow_loss {
            let _fields: bool = part::refuse(objects, &self.overlay, (self.part, false, false))?;
        }
        let pages = Arc::new(Pages::read(objects, &self.overlay, &self.store)?);
        reading.fresh(IMPOSE)?;
        if pages.annotated() && !options.allow_loss {
            return Err(PdfError::new(ErrorCode::LossRefused, IMPOSE));
        }
        let overlay = impose::impose((&self.store, &reading), &pages, &grid, progress)?;
        Ok(Self {
            overlay: Arc::new(overlay),
            part: true,
            sparse: false,
            store: Arc::clone(&self.store),
        })
    }

    /// The trailer, the information dictionary's id when indirect, and the dictionary, empty
    /// when there is none (ISO 32000-2:2020, 14.3.3).
    ///
    /// # Errors
    ///
    /// Reading, [`ErrorCode::Malformed`] for a damaged trailer or object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    fn info(
        &self,
        objects: Objects<'_>,
    ) -> Result<(Dictionary, Option<ObjectId>, Object), PdfError> {
        let trailer = self.overlay.trailer(objects)?;
        let entry = Object::Dictionary(trailer.clone())
            .take(b"Info")
            .unwrap_or(Object::Null);
        // Reused only as the dictionary in use under that number (7.3.10).
        let id = match entry {
            Object::Reference(found)
                if self.overlay.generation(objects, found.number)? == Some(found.generation)
                    && matches!(self.overlay.resolve(objects, found)?, Object::Dictionary(_)) =>
            {
                Some(found)
            }
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => None,
        };
        let info = match self.overlay.direct(objects, entry)? {
            found @ Object::Dictionary(_) => found,
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => Object::Dictionary(Vec::new()),
        };
        Ok((trailer, id, info))
    }

    /// The document information dictionary: text strings as text, dates as ISO 8601, a date that
    /// is not one empty (ISO 32000-2:2020, 7.9.2.2, 7.9.4, 14.3.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn info_dictionary(&self) -> Result<InfoDictionary, PdfError> {
        /// The operation.
        const INFO: &str = "Document::info_dictionary";
        self.overlay.ensure_open(INFO)?;
        let (_call, objects) = self.store.call(INFO);
        let info = self.info(objects)?.2;
        let mut values = Vec::new();
        for (key, date) in INFO_KEYS {
            values.push(match self.overlay.entry(objects, &info, key)? {
                Object::String(bytes) if date => iso_date(&text(&bytes)).unwrap_or_default(),
                Object::String(bytes) => text(&bytes),
                Object::Array(_)
                | Object::Boolean(_)
                | Object::Dictionary(_)
                | Object::Integer(_)
                | Object::Name(_)
                | Object::Null
                | Object::Real(_)
                | Object::Reference(_)
                | Object::Stream(..) => String::new(),
            });
        }
        let mut fields = values.into_iter();
        let mut next = || fields.next().unwrap_or_default();
        Ok(InfoDictionary {
            author: next(),
            created: next(),
            creator: next(),
            keywords: next(),
            modified: next(),
            producer: next(),
            subject: next(),
            title: next(),
        })
    }

    /// Inserts a blank page of `width` × `height` points, A4 for one not given, before the page at
    /// `index` or after the last (ISO 32000-2:2020, 7.7.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn insert_blank_page(&self, options: &InsertBlankPageOptions) -> Result<Page, PdfError> {
        /// The operation.
        const INSERT: &str = "Document::insert_blank_page";
        self.overlay.ensure_open(INSERT)?;
        let invalid = || PdfError::new(ErrorCode::InvalidArgument, INSERT);
        let [width, height] = [(options.width, A4[0]), (options.height, A4[1])]
            .map(|(given, default)| given.unwrap_or(default));
        if ![width, height]
            .iter()
            .all(|side| side.is_finite() && *side > 0.0_f64)
        {
            return Err(invalid());
        }
        let (_call, objects) = self.store.call(INSERT);
        let overlay = &*self.overlay;
        let Some(Object::Reference(named)) = overlay.catalog(objects)?.1.take(b"Pages") else {
            return Err(objects.malformed());
        };
        let top = page::tree::top(objects, overlay, named)?;
        let node = overlay.resolve(objects, top)?;
        let rebuilt = objects.rebuilt();
        // The pages, where a walk found every Count right, which this insert keeps so (7.7.3.2).
        let right = || {
            overlay
                .counted(rebuilt)
                .filter(|_| overlay.wrong(rebuilt).is_none())
        };
        let counted = right();
        let (mut path, position) = if let Some(at) = options.index {
            place(objects, overlay, (top, node), (u64::from(at), counted))?.ok_or_else(invalid)?
        } else {
            last(objects, overlay, vec![(top, node)])?
        };
        // Counted before the changes, which would count them again. Appending reads no page: a
        // Count is taken where a whole number, as where a walk found every Count right (7.7.3.2).
        let totals = if options.index.is_some() && counted.is_none() {
            let ids: Vec<ObjectId> = path.iter().map(|entry| entry.0).collect();
            page::tree::path_pages(objects, overlay, &ids)?
        } else {
            let mut found = Vec::new();
            for &(id, _) in &path {
                found.push(page::tree::under(objects, overlay, id)?);
            }
            found
        };
        let pages = right();
        let (parent, edits) = grown(objects, overlay, (&mut path, position), overlay.next())?;
        let media = Object::Array(vec![
            Object::Integer(0),
            Object::Integer(0),
            Object::Real(width),
            Object::Real(height),
        ]);
        let mut entries = vec![
            (b"Type".to_vec(), Object::Name(b"Page".to_vec())),
            (b"Parent".to_vec(), Object::Reference(parent)),
            (b"Resources".to_vec(), Object::Dictionary(Vec::new())),
            (b"MediaBox".to_vec(), media.clone()),
        ];
        // Its own values where an ancestor would give others (7.7.3.4).
        for (key, own) in [
            (b"CropBox".as_slice(), media),
            (b"Rotate", Object::Integer(0)),
        ] {
            if path.iter().any(|ancestor| {
                ancestor
                    .1
                    .get(key)
                    .is_some_and(|found| !matches!(found, Object::Null))
            }) {
                entries.push((key.to_vec(), own));
            }
        }
        // Paid first, so that a failure changes nothing.
        overlay.room(
            path.len().saturating_add(edits.len()).saturating_add(1),
            INSERT,
        )?;
        let page = overlay.add(Object::Dictionary(entries), INSERT)?;
        for (id, object) in edits {
            overlay.set(id, object, INSERT)?;
        }
        for ((id, mut changed), pages_under) in path.into_iter().zip(totals) {
            let total = pages_under
                .checked_add(1)
                .and_then(|total| i64::try_from(total).ok())
                .ok_or_else(|| objects.malformed())?;
            changed.set(b"Count", Some(Object::Integer(total)));
            overlay.set(id, changed, INSERT)?;
        }
        if let Some(found) = pages {
            overlay.keep_count((overlay.changes(), rebuilt), found.saturating_add(1));
        }
        Ok(Page::new(page, &self.store, &self.overlay))
    }

    /// Inserts the pages of `from`, which may be this document, or those at `pages` in that order,
    /// one per mention, before the page at `index` or after the last, each with its content, boxes,
    /// rotation and resources, of those at `pages` only those it uses; links between them lead to
    /// them. `from` is read as it is now, and later changing or closing it changes nothing here
    /// (ISO 32000-2:2020, 7.7.3, 7.8.3, 12.3.2).
    ///
    /// Form fields come along as [`Document::split`] keeps them, drawn as in `from`; each further
    /// mention of a page has its own. A top-level one that has, or has a field under it that has,
    /// the full name of one here gets `+` and the lowest free number after its name
    /// (ISO 32000-2:2020, 12.7.4.2). Where a form here that is to get some cannot be read, they
    /// fail with [`ErrorCode::LossRefused`], or with `allow_loss` are left out.
    ///
    /// What [`Document::split`] refuses to lose, fields where this document has an XFA form, and a
    /// link, `IRT` or `Popup` to a page not inserted or its annotation, fail with
    /// [`ErrorCode::LossRefused`] unless `allow_loss`, which leaves them out as split does, but
    /// adds the fields. From this document, which keeps them, its encryption, bookmarks, document
    /// actions, open action, and embedded file and JavaScript name trees do not fail; the rest of
    /// what split refuses does. Its copies use its optional content groups. A page or `index` past
    /// the last fails with [`ErrorCode::InvalidArgument`]. A failure changes nothing.
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::LossRefused`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn insert_pages(&self, from: &Self, options: &InsertPagesOptions) -> Result<(), PdfError> {
        insert::insert(
            (&self.store, &self.overlay),
            (&from.store, &from.overlay, from.part),
            options,
        )
    }

    /// Inserts table-of-contents pages built from the bookmarks.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn insert_toc(&self, options: &InsertTocOptions) -> Result<(), PdfError> {
        let _: &InsertTocOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::insert_toc",
        ))
    }

    /// The page label ranges (ISO 32000-2:2020, 12.4.2).
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn label_ranges(&self) -> Result<LabelRanges, PdfError> {
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::label_ranges",
        ))
    }

    /// The document's language, BCP 47; empty when unset.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn language(&self) -> Result<String, PdfError> {
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::language",
        ))
    }

    /// The layers.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn layers(&self) -> Result<Layers, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Document::layers"))
    }

    /// An object as PDF syntax, as changed, from the body, an object stream or a later update; a
    /// stream gives its dictionary, with the `Length` a save writes when changed; a free or
    /// missing object is `null`, and in a part so are the source's page tree nodes and other
    /// parts' pages; a part's page gives its resources as the part saves them
    /// (ISO 32000-2:2020, 7.3, 7.5.6, 7.5.7).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn object(&self, options: &ObjectOptions) -> Result<String, PdfError> {
        /// The operation.
        const OBJECT: &str = "Document::object";
        self.overlay.ensure_open(OBJECT)?;
        let (_call, objects) = self.store.call(OBJECT);
        let id = options.id;
        let Some((generation, found)) = self.overlay.get(objects, id.number)? else {
            return objects.object(id);
        };
        if generation != id.generation {
            return Ok(String::from("null"));
        }
        let object = match found {
            Object::Stream(mut entries, data) => {
                let length = i64::try_from(stream::length(objects, *data)?)
                    .map_err(|_error| objects.malformed())?;
                entries.retain(|entry| entry.0 != b"Length");
                entries.push((b"Length".to_vec(), Object::Integer(length)));
                Object::Dictionary(entries)
            }
            other @ (Object::Array(_)
            | Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::String(_)) => other,
        };
        let mut text = String::new();
        object.syntax(&mut text);
        Ok(text)
    }

    /// Opens `source`, reading its header and cross-reference data (ISO 32000-2:2020, 7.5); a
    /// damaged table is rebuilt, a damaged trailer read up to the damage, bytes before the header
    /// tolerated, each with a warning, unless `strict`. An encrypted file opens with its user or owner password, or none when the user
    /// password is empty (ISO 32000-2:2020, 7.6.4); the private key is not used yet.
    ///
    /// A forward-only source fails with [`ErrorCode::NotSeekable`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::InvalidArgument`], [`ErrorCode::InvalidHeader`], [`ErrorCode::InvalidPassword`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`], [`ErrorCode::Unsupported`].
    pub fn open(
        source: &Source,
        policy: Option<&ResourcePolicy>,
        options: &OpenOptions,
    ) -> Result<Self, PdfError> {
        if source.forward_only() {
            return Err(PdfError::new(ErrorCode::NotSeekable, "Document::open"));
        }
        let cmaps = supplied(&options.cmap_names, &options.cmaps, "Document::open")?;
        let store = Arc::new(Store::open(
            source,
            policy,
            options.strict,
            (&options.password, cmaps),
        )?);
        let next = store.objects("Document::open").size();
        Ok(Self {
            overlay: Arc::new(Overlay::new(next, store.hold(0, "Document::open")?)),
            part: false,
            sparse: false,
            store,
        })
    }

    /// The output intent, when there is one.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn output_intent(&self) -> Result<Option<OutputIntent>, PdfError> {
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::output_intent",
        ))
    }

    /// The page at `index` of the page tree (ISO 32000-2:2020, 7.7.3); past the last is
    /// [`ErrorCode::InvalidArgument`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn page(&self, options: &PageOptions) -> Result<Page, PdfError> {
        self.overlay.ensure_open("Document::page")?;
        page::find(&self.store, &self.overlay, options.index)
    }

    /// The number of pages: those the page tree's `Kids` reach, a kid missing, free or no
    /// dictionary skipped; that, or a node's `Count` other than its pages, is a warning, unless
    /// strict (ISO 32000-2:2020, 7.7.3.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn page_count(&self) -> Result<u32, PdfError> {
        /// The operation.
        const COUNT: &str = "Document::page_count";
        self.overlay.ensure_open(COUNT)?;
        let (_call, objects) = self.store.call(COUNT);
        u32::try_from(page::tree::pages(objects, &self.overlay)?)
            .map_err(|_error| objects.malformed())
    }

    /// Saves incrementally with room for a signature, for the caller to sign.
    ///
    /// Writes the document's changes and a signature dictionary of `SubFilter`
    /// `ETSI.CAdES.detached` whose `ByteRange` leaves out only `Contents`: zeros, room for
    /// `certificates` and 16,384 bytes. Its field is `field` or a new invisible one on the first
    /// page, `Signature1` or the next number free; the form's `SigFlags` becomes 3, and a
    /// certification writes a `DocMDP` (ISO 32000-2:2020, 7.5.6, 12.7.3, 12.7.5.5, 12.8). Only
    /// `M`, the time of the call, depends on the clock.
    ///
    /// A sink that is no file fails with [`ErrorCode::NotSeekable`], before any option is checked;
    /// [`SignatureKind::DocumentTimestamp`](crate::signatures::SignatureKind::DocumentTimestamp)
    /// with [`ErrorCode::NotImplemented`]; [`Digest::Sha1`](crate::signatures::Digest::Sha1),
    /// `certificates` empty or not DER certificates, a `field` not an unsigned terminal signature
    /// field, and certifying a document with a signature with [`ErrorCode::InvalidArgument`]; a
    /// signer key not RSA or ECDSA on P-256 or P-384 with [`ErrorCode::Unsupported`]; where
    /// [`Self::save`] refuses an incremental save, with [`ErrorCode::IncrementalRefused`]. A
    /// failure leaves the file as it was.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`] while the sink is in use, [`ErrorCode::Cancelled`], [`ErrorCode::CapabilityMissing`] without signing built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::IncrementalRefused`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotImplemented`], [`ErrorCode::NotSeekable`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn prepare_signature(
        &self,
        sink: &Sink,
        progress: Option<&dyn Progress>,
        options: &PrepareSignatureOptions,
    ) -> Result<PendingSignature, PdfError> {
        #[cfg(feature = "signing")]
        {
            let _in_use = sink.take(signatures::PREPARE)?;
            self.overlay.ensure_open(signatures::PREPARE)?;
            let (_call, objects) = self.store.call(signatures::PREPARE);
            let refused = self.overlay.redacted() || self.unkept(objects);
            let encrypted = objects.security().is_some() && !self.part;
            // Told no less done than before, by the digest after the write too.
            let onward = progress.map(writer::Onward::new);
            let told = onward.as_ref().map(|found| -> &dyn Progress { found });
            let result = signatures::prepare(
                (&self.store, &self.overlay),
                (refused, encrypted),
                (sink, told),
                options,
            );
            sink.finish(result, signatures::PREPARE)
        }
        #[cfg(not(feature = "signing"))]
        {
            let _: (&Sink, Option<&dyn Progress>) = (sink, progress);
            let _: &PrepareSignatureOptions = options;
            Err(PdfError::new(
                ErrorCode::CapabilityMissing,
                "Document::prepare_signature",
            ))
        }
    }

    /// Sends pages to a printer.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::CapabilityMissing`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn print(
        &self,
        progress: Option<&dyn Progress>,
        options: &PrintOptions,
    ) -> Result<(), PdfError> {
        let _: Option<&dyn Progress> = progress;
        let _: &PrintOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Document::print"))
    }

    /// Recognizes text in scanned pages and adds it as invisible, searchable text.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::CapabilityMissing`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn recognize(
        &self,
        progress: Option<&dyn Progress>,
        options: &RecognizeOptions,
    ) -> Result<(), PdfError> {
        let _: Option<&dyn Progress> = progress;
        let _: &RecognizeOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::recognize",
        ))
    }

    /// Replaces each match of `query`, those of [`Document::search`] but one over several lines a
    /// single match, as [`Page::edit_text`] does, in the look of its first character and where it
    /// starts, a character matched in part whole; returns how many. With `regex`, `$1`, `${name}` and
    /// `$$` in `replacement` are as the `regex` crate expands them, over the text searched. All or
    /// nothing.
    ///
    /// # Errors
    ///
    /// Those of [`Document::search`] and, for a page with a match, of [`Page::edit_text`] with `replacement` as `text`: [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::CapabilityMissing`] without rendering built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`] also past a page's work limit, [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn replace_text(
        &self,
        progress: Option<&dyn Progress>,
        options: &ReplaceTextOptions,
    ) -> Result<u64, PdfError> {
        self.overlay.ensure_open(REPLACE)?;
        let asked = SearchOptions {
            case_sensitive: options.case_sensitive,
            pages: options.pages.clone(),
            query: options.query.clone(),
            regex: options.regex,
            whole_words: options.whole_words,
        };
        let search = Search::new(&asked, self.page_count()?, REPLACE)?;
        if search.total() == 0 {
            return Ok(0);
        }
        #[cfg(feature = "rendering")]
        return render::edit::replace((&self.store, &self.overlay), progress, options, search);
        #[cfg(not(feature = "rendering"))]
        {
            let _: Option<&dyn Progress> = progress;
            Err(PdfError::new(ErrorCode::CapabilityMissing, REPLACE))
        }
    }

    /// Drops unsaved changes.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::DocumentClosed`].
    pub fn revert(&self, options: &RevertOptions) -> Result<(), PdfError> {
        let _: &RevertOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Document::revert"))
    }

    /// Removes hidden data, scripts, metadata or attachments.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn sanitize(
        &self,
        progress: Option<&dyn Progress>,
        options: &SanitizeOptions,
    ) -> Result<(), PdfError> {
        let _: Option<&dyn Progress> = progress;
        let _: &SanitizeOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::sanitize",
        ))
    }

    /// Writes the document; the session stays open. [`SaveMode::Rewrite`] writes only the objects
    /// reachable from the trailer, renumbered, unchanged streams byte for byte, with a file
    /// identifier from the content (ISO 32000-2:2020, 7.5, 14.4); an encrypted source is written
    /// decrypted with [`Cipher::Unencrypted`], with new passwords with another `cipher`, else with
    /// its encryption, key and passwords kept (7.6). [`SaveMode::Incremental`] writes the
    /// source's bytes, then the changed and new objects under their own numbers, encrypted as the
    /// source, a cross-reference section of the source's last kind and a trailer with `Prev`, so
    /// signatures stay valid (7.5.6, 12.8); unchanged, the source's bytes only.
    ///
    /// An `image_quality` outside 1 to 100, an `image_resolution` of 0, a rewrite without pages,
    /// a password or restriction without a cipher that encrypts, and such a cipher without a
    /// password or with one it does not take fail with [`ErrorCode::InvalidArgument`]; an
    /// incremental save after redaction, of a document made by `create` or a split, of a source
    /// rebuilt from damage, or with an option but `allow_loss`, `break_signatures` and `mode`,
    /// with [`ErrorCode::IncrementalRefused`] before writing; [`SaveMode::InPlace`],
    /// [`Optimization::Linearize`], a `color_space` but [`ColorSpace::Gray`], `allow_loss`,
    /// `standards`, `version` and `recipients` with
    /// [`ErrorCode::NotImplemented`]; colour, image and font work without the rendering feature
    /// with [`ErrorCode::CapabilityMissing`].
    ///
    /// A failed save to a file leaves the previous file intact.
    ///
    /// A save of the same document with the same options and library version gives the same
    /// bytes on every platform, native or WebAssembly, unless the output is AES-encrypted (its
    /// initialization vectors are random, and a new AES-256 key).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`] while the sink is in use, [`ErrorCode::Cancelled`], [`ErrorCode::CapabilityMissing`], [`ErrorCode::DocumentClosed`], [`ErrorCode::IncrementalRefused`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::SignaturesWouldBreak`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn save(
        &self,
        sink: &Sink,
        progress: Option<&dyn Progress>,
        options: &SaveOptions,
    ) -> Result<SaveReport, PdfError> {
        /// The operation.
        const SAVE: &str = "Document::save";
        let _in_use = sink.take(SAVE)?;
        let (_call, objects) = self.store.call(SAVE);
        let encrypted = objects.security().is_some() && !self.part;
        let unkept = self.unkept(objects);
        // Image and colour work and subsetting need the renderer's decoders.
        let rendered = options.color_space.is_some()
            || options.image_quality.is_some()
            || options.image_resolution.is_some()
            || options.optimizations.contains(&Optimization::SubsetFonts);
        // Told no less done than before, by the passes before the rewrite too.
        let onward = progress.map(writer::Onward::new);
        let told = onward.as_ref().map(|found| -> &dyn Progress { found });
        let result = if let Err(error) = self.overlay.ensure_open(SAVE) {
            Err(error)
        } else if options
            .image_quality
            .is_some_and(|quality| !(1..=100).contains(&quality))
            || options.image_resolution == Some(0)
        {
            Err(PdfError::new(ErrorCode::InvalidArgument, SAVE))
        } else if options.mode != SaveMode::Rewrite && self.overlay.redacted() {
            // The source's bytes still hold what was redacted (7.5.6).
            Err(PdfError::new(ErrorCode::IncrementalRefused, SAVE))
        } else if options.mode == SaveMode::Incremental && (unkept || options.rewrites()) {
            Err(PdfError::new(ErrorCode::IncrementalRefused, SAVE))
        } else if options.mode == SaveMode::Incremental && !options.allow_loss {
            writer::append(objects, &self.overlay, (encrypted, told), (sink, None))
                .map(|(length, _)| (Vec::new(), length))
        } else if !options.implemented() {
            Err(PdfError::new(ErrorCode::NotImplemented, SAVE))
        } else if rendered && !cfg!(feature = "rendering") {
            Err(PdfError::new(ErrorCode::CapabilityMissing, SAVE))
        } else {
            Protection::new(options, SAVE).and_then(|protection| {
                let version = self.version()?;
                // Before any optimization's walk.
                let broken = writer::check(objects, &self.overlay, options.break_signatures)?;
                // One for the walks, the changes and finding duplicates.
                let bounds = writer::bounds(objects);
                #[cfg(feature = "rendering")]
                let _leads = Leads::new(objects.within(&bounds));
                #[cfg(feature = "rendering")]
                let made = render::optimize::changes::Changes::new(
                    &self.store,
                    &bounds,
                    &self.overlay,
                    told,
                    (
                        options.color_space.is_some(),
                        options.image_quality,
                        options.image_resolution,
                        options.optimizations.contains(&Optimization::SubsetFonts),
                    ),
                )?;
                #[cfg(feature = "rendering")]
                let changes = made.as_ref().map(|found| -> &dyn writer::Change { found });
                #[cfg(feature = "rendering")]
                let lookup = |old: u32| made.as_ref()?.owner(&bounds, old);
                #[cfg(feature = "rendering")]
                let owner: Option<&dyn Fn(u32) -> Option<u64>> = Some(&lookup);
                #[cfg(not(feature = "rendering"))]
                let (changes, owner) = (None, None);
                let mut run = Rewrite {
                    bounds: &bounds,
                    changes,
                    encrypt: encrypted && options.cipher.is_none(),
                    objects,
                    optimizations: &options.optimizations,
                    overlay: &self.overlay,
                    owner,
                    part: self.part,
                    progress: told,
                    protection: None,
                    sparse: self.sparse,
                    version,
                };
                let protected;
                if let Some(found) = protection {
                    protected = found.protected(writer::identifier(&run)?, SAVE)?;
                    run.protection = Some(&protected);
                    run.version = found.version(version);
                }
                writer::rewrite(&run, sink).map(|length| (broken, length))
            })
        };
        let (broken_signatures, length) = sink.finish(result, SAVE)?;
        Ok(SaveReport {
            broken_signatures,
            length,
        })
    }

    /// The document-level JavaScript; never run.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn scripts(&self) -> Result<Scripts, PdfError> {
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::scripts",
        ))
    }

    /// Finds text or a regular expression, without reading a page: [`Hits::next`] reads them, in
    /// ascending order, each once.
    ///
    /// The text of a page is its lines as [`Page::blocks`] gives them in unit
    /// [`BlockUnit::Line`](crate::extract::BlockUnit::Line), joined by U+0020. It is compared in
    /// Normalization Form KC (UAX #15), as is a `query` that is no regular expression; with
    /// `regex`, `query` is in the `regex` crate's syntax. Without `case_sensitive`, letters match
    /// by Unicode simple case folding. A match gives a hit per line it spans, in reading order,
    /// holding the page's own characters; one of no characters gives none. With `whole_words`, a
    /// match counts only where it starts at a word's start and ends at a word's end.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`] for a `query` empty or past 1,024 bytes, a regular expression that does not parse, compiles past 1 MiB or has more than 32 groups, and a page past the last, [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn search(&self, options: &SearchOptions) -> Result<Hits, PdfError> {
        self.overlay.ensure_open(SEARCH)?;
        let count = self.page_count()?;
        Hits::new((&self.store, &self.overlay), options, count)
    }

    /// Makes the document a collection (ISO 32000-2:2020, 12.3.5), or a plain document again.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn set_collection(&self, options: &SetCollectionOptions) -> Result<(), PdfError> {
        let _: &SetCollectionOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::set_collection",
        ))
    }

    /// Sets or removes a named destination.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn set_destination(&self, options: &SetDestinationOptions) -> Result<(), PdfError> {
        let _: &SetDestinationOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::set_destination",
        ))
    }

    /// Sets the document information dictionary (ISO 32000-2:2020, 14.3.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn set_info_dictionary(&self, options: &SetInfoDictionaryOptions) -> Result<(), PdfError> {
        /// The operation.
        const SET: &str = "Document::set_info_dictionary";
        self.overlay.ensure_open(SET)?;
        let given = [
            &options.author,
            &options.created,
            &options.creator,
            &options.keywords,
            &options.modified,
            &options.producer,
            &options.subject,
            &options.title,
        ];
        let mut changes = Vec::new();
        for (&(key, date), value) in INFO_KEYS.iter().zip(given) {
            let Some(found) = value.as_deref() else {
                continue;
            };
            let bytes = match (found.is_empty(), date) {
                (true, _) => None,
                (false, true) => Some(
                    pdf_date(found)
                        .ok_or_else(|| PdfError::new(ErrorCode::InvalidArgument, SET))?
                        .into_bytes(),
                ),
                (false, false) => Some(text_string(found)),
            };
            changes.push((key, bytes.map(Object::String)));
        }
        let (_call, objects) = self.store.call(SET);
        let (mut trailer, id, mut info) = self.info(objects)?;
        for (key, value) in changes {
            info.set(key, value);
        }
        let empty = matches!(&info, Object::Dictionary(entries) if entries.is_empty());
        match id {
            Some(found) if !empty => self.overlay.set(found, info, SET)?,
            _ if empty && trailer.iter().all(|entry| entry.0 != b"Info") => {}
            _ => {
                trailer.retain(|entry| entry.0 != b"Info");
                if !empty {
                    let added = self.overlay.add(info, SET)?;
                    trailer.push((b"Info".to_vec(), Object::Reference(added)));
                }
                self.overlay.set_trailer(trailer);
            }
        }
        Ok(())
    }

    /// Labels pages from `start` up to the next label range.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn set_label_range(&self, options: &SetLabelRangeOptions) -> Result<(), PdfError> {
        let _: &SetLabelRangeOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::set_label_range",
        ))
    }

    /// Sets or removes the document's language.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn set_language(&self, options: &SetLanguageOptions) -> Result<(), PdfError> {
        let _: &SetLanguageOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::set_language",
        ))
    }

    /// Replaces an object from PDF syntax.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn set_object(&self, options: &SetObjectOptions) -> Result<(), PdfError> {
        let _: &SetObjectOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::set_object",
        ))
    }

    /// Sets the output intent from an ICC profile.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`], [`ErrorCode::Unsupported`].
    pub fn set_output_intent(
        &self,
        profile: &Source,
        options: &SetOutputIntentOptions,
    ) -> Result<(), PdfError> {
        let _: &Source = profile;
        let _: &SetOutputIntentOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::set_output_intent",
        ))
    }

    /// Sets or removes a document-level script.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn set_script(&self, options: &SetScriptOptions) -> Result<(), PdfError> {
        let _: &SetScriptOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::set_script",
        ))
    }

    /// Replaces a stream's data.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`].
    pub fn set_stream_data(
        &self,
        source: &Source,
        options: &SetStreamDataOptions,
    ) -> Result<(), PdfError> {
        let _: &Source = source;
        let _: &SetStreamDataOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::set_stream_data",
        ))
    }

    /// Sets how viewers open the document.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn set_viewer_settings(&self, options: &SetViewerSettingsOptions) -> Result<(), PdfError> {
        let _: &SetViewerSettingsOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::set_viewer_settings",
        ))
    }

    /// Sets the XFA form's XML from `source`; `None` removes the form.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`].
    pub fn set_xfa(
        &self,
        source: Option<&Source>,
        options: &SetXfaOptions,
    ) -> Result<(), PdfError> {
        let _: Option<&Source> = source;
        let _: &SetXfaOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::set_xfa",
        ))
    }

    /// Sets or removes the XMP metadata.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn set_xmp(&self, options: &SetXmpOptions) -> Result<(), PdfError> {
        let _: &SetXmpOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::set_xmp",
        ))
    }

    /// The signatures: the signed signature fields in field tree order (ISO 32000-2:2020,
    /// 12.7.5.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn signatures(&self) -> Result<Signatures, PdfError> {
        self.overlay.ensure_open("Document::signatures")?;
        signatures::list(&self.store, &self.overlay)
    }

    /// Splits the pages into parts of `count` pages, or from each of `starts` to the next, the
    /// last to the end; pages before the first start are in no part. A part holds only its pages,
    /// their inherited attributes made their own and their resources cut to those they use, under
    /// a page tree of its own, with the info dictionary, output intents and layers; links between
    /// its pages lead to them (ISO 32000-2:2020, 7.7.3, 7.8.3, 8.11.4, 12.3.2, 14.3.3, 14.11.5).
    /// It keeps the form fields that are on its pages or have a widget there, with those widgets
    /// alone; one of all pages keeps every field (ISO 32000-2:2020, 12.7). Fields that cannot be
    /// read, of which one is no object of its own, or of a document without pages fail with
    /// [`ErrorCode::LossRefused`]; with `allow_loss` they, or that one, are left out. So do fields
    /// that do not fit the memory budget, with `allow_loss` with [`ErrorCode::BudgetExceeded`].
    ///
    /// Encryption, an XFA form, a structure tree, bookmarks, attachments, document scripts,
    /// threads, associated files, any other catalog entry a part neither keeps nor rewrites, a
    /// signed field a part would keep, a link or a page's or annotation's `GoTo` action to a page
    /// in another part, and an annotation's `IRT` or `Popup` to that page's annotation fail with
    /// [`ErrorCode::LossRefused`] unless `allow_loss`, which leaves them out, such an action giving
    /// way to its next one; such a link keeps its appearance. So does an open action other than a
    /// destination or a `GoTo` action without a next one; one to a page in another part is view
    /// state, left out. A `count` of 0 and `starts` empty, not ascending or past the last page fail
    /// with [`ErrorCode::InvalidArgument`]; [`SplitBy::Bookmarks`] and [`SplitBy::Size`] with
    /// [`ErrorCode::NotImplemented`]. The parts read this document: after its next edit, they and
    /// the returned [`Documents`] fail with [`ErrorCode::StaleHandle`].
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::LossRefused`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn split(&self, options: &SplitOptions) -> Result<Documents, PdfError> {
        /// The operation.
        const SPLIT: &str = "Document::split";
        self.overlay.ensure_open(SPLIT)?;
        let invalid = || PdfError::new(ErrorCode::InvalidArgument, SPLIT);
        let (count, starts) = match options.by {
            SplitBy::Pages if options.count == 0 => return Err(invalid()),
            SplitBy::Pages => (options.count, Vec::new()),
            SplitBy::Ranges => (0, options.starts.clone()),
            SplitBy::Bookmarks | SplitBy::Size => {
                return Err(PdfError::new(ErrorCode::NotImplemented, SPLIT));
            }
        };
        if count == 0 && (starts.is_empty() || !starts.is_sorted_by(|before, after| before < after))
        {
            return Err(invalid());
        }
        let (_call, objects) = self.store.call(SPLIT);
        let reading = Reading::new(&self.overlay);
        let formed =
            !options.allow_loss && part::refuse(objects, &self.overlay, (self.part, false, true))?;
        let refused = |error: PdfError| Fault::from(error).refused(!formed);
        // Counted as read, as counting first would walk the page tree twice (7.7.3.2).
        let pages = Pages::read(objects, &self.overlay, &self.store).map_err(refused)?;
        reading.fresh(SPLIT)?;
        if starts.last().is_some_and(|&last| last >= pages.count()) {
            return Err(invalid());
        }
        if formed && pages.count() == 0 {
            return Err(PdfError::new(ErrorCode::LossRefused, SPLIT));
        }
        let reads = (objects, &*self.overlay, &self.store);
        let form = Tree::read(reads, None, options.allow_loss)?
            .map(|tree| {
                let owners = pages.owners(objects, &self.overlay, &self.store)?;
                let from = (objects, &*self.overlay);
                carry::Source::new(Arc::new(tree), from, &owners.0, &self.store)
            })
            .transpose()
            .map_err(refused)?;
        reading.fresh(SPLIT)?;
        Ok(Documents {
            parts: Arc::new(Mutex::new(Parts {
                allow_loss: options.allow_loss,
                count,
                form,
                formed,
                next: 0,
                pages: Arc::new(pages),
                reading,
                source: self.clone(),
                starts,
            })),
            store: Arc::clone(&self.store),
        })
    }

    /// Stamps text or `image` on pages, one of both, as [`Page::draw_text`] or
    /// [`Page::draw_image`] draws it, marked as an artifact: watermarks, headers, footers, page and
    /// Bates numbers. The box of its characters or image sits at `anchor`, `margin` from the edges
    /// it touches, then turns about its centre. A page listed twice is stamped twice. `progress` is
    /// told each page. All or nothing: a failure leaves every page unchanged (ISO 32000-2:2020,
    /// 14.8.2.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::CapabilityMissing`] for text without rendering built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn stamp(
        &self,
        image: Option<&Source>,
        progress: Option<&dyn Progress>,
        options: &StampOptions,
    ) -> Result<(), PdfError> {
        self.overlay.ensure_open("Document::stamp")?;
        page::stamp::stamp((&self.store, &self.overlay), image, progress, options)
    }

    /// Writes a stream's stored bytes, as a save writes them when changed, or with `decode` its
    /// data with its filters undone (ISO 32000-2:2020, 7.4); [`ErrorCode::InvalidArgument`] when
    /// `id` is missing or not a stream, [`ErrorCode::Unsupported`] for an image filter.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`] while the sink is in use, [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn stream_data(&self, sink: &Sink, options: &StreamDataOptions) -> Result<(), PdfError> {
        /// The operation.
        const STREAM_DATA: &str = "Document::stream_data";
        let _in_use = sink.take(STREAM_DATA)?;
        let (_call, objects) = self.store.call(STREAM_DATA);
        let id = options.id;
        let written = match self
            .overlay
            .ensure_open(STREAM_DATA)
            .and_then(|()| self.overlay.get(objects, id.number))
        {
            Err(error) => Err(error),
            Ok(None) => stream::write(objects, id, options.decode, sink),
            Ok(Some((generation, Object::Stream(entries, data))))
                if generation == id.generation =>
            {
                stream::held(
                    objects,
                    &self.overlay,
                    (entries, *data),
                    options.decode,
                    sink,
                    id.number,
                )
            }
            Ok(Some(_)) => Err(PdfError::new(ErrorCode::InvalidArgument, STREAM_DATA)),
        };
        sink.finish(written, STREAM_DATA)
    }

    /// Builds a structure tree with reading order from the layout.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::LossRefused`], [`ErrorCode::Malformed`].
    pub fn tag(
        &self,
        progress: Option<&dyn Progress>,
        options: &TagOptions,
    ) -> Result<(), PdfError> {
        let _: Option<&dyn Progress> = progress;
        let _: &TagOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Document::tag"))
    }

    /// Whether there is no source whose objects and trailer an update keeps: a part, or a source
    /// rebuilt from damage (ISO 32000-2:2020, 7.5.6).
    fn unkept(&self, objects: Objects<'_>) -> bool {
        self.part || objects.rebuilt() || objects.salvaged_trailer()
    }

    /// Reads everything and reports each deviation from a standard.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn validate(&self, options: &ValidateOptions) -> Result<Deviations, PdfError> {
        let _: &ValidateOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::validate",
        ))
    }

    /// The certificates and revocation data stored for long-term validation.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn verification_data(&self) -> Result<VerificationItems, PdfError> {
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::verification_data",
        ))
    }

    /// The effective version: the header's, or the catalog's `Version` when later
    /// (ISO 32000-2:2020, 7.5.2, 7.7.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn version(&self) -> Result<Version, PdfError> {
        /// The operation.
        const VERSION: &str = "Document::version";
        self.overlay.ensure_open(VERSION)?;
        let (_call, objects) = self.store.call(VERSION);
        let header = objects.version();
        // A file without a catalog opens; its header tells.
        let catalog = match self.overlay.catalog(objects) {
            Ok(found) => found.1,
            Err(error) if error.code() == ErrorCode::Malformed => return Ok(header),
            Err(error) => return Err(error),
        };
        let named = match self.overlay.entry(objects, &catalog, b"Version")? {
            Object::Name(name) => match *name.as_slice() {
                [major @ (b'1' | b'2'), b'.', minor @ b'0'..=b'9'] => Some(Version {
                    major: major.wrapping_sub(b'0'),
                    minor: minor.wrapping_sub(b'0'),
                }),
                _ => None,
            },
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => None,
        };
        Ok(named
            .filter(|found| (found.major, found.minor) > (header.major, header.minor))
            .unwrap_or(header))
    }

    /// How viewers open the document.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn viewer_settings(&self) -> Result<ViewerSettings, PdfError> {
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::viewer_settings",
        ))
    }

    /// The deviations tolerated so far, up to the policy's limit.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::DocumentClosed`].
    pub fn warnings(&self) -> Result<Deviations, PdfError> {
        self.overlay.ensure_open("Document::warnings")?;
        Ok(Deviations::new(
            self.store.warnings(),
            Arc::clone(&self.overlay),
        ))
    }

    /// Writes the XFA form's XML; nothing when there is none.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn xfa(&self, sink: &Sink, options: &XfaOptions) -> Result<(), PdfError> {
        let _: &Sink = sink;
        let _: &XfaOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Document::xfa"))
    }

    /// The XMP metadata packet; empty when there is none.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn xmp(&self) -> Result<String, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Document::xmp"))
    }

    /// The cross-reference entries.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn xref_entries(&self) -> Result<XrefEntries, PdfError> {
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Document::xref_entries",
        ))
    }
}

/// Documents, one at a time.
#[derive(Clone, Debug)]
pub struct Documents {
    /// The split giving them.
    parts: Arc<Mutex<Parts>>,
    /// The state of the document split.
    store: Arc<Store>,
}

impl Documents {
    /// The next document, or `None` after the last; a part is made only when asked for, and
    /// unsaved, never encrypted.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::LossRefused`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn next(&self) -> Result<Option<Document>, PdfError> {
        self.store.objects("Documents::next").ensure_free()?;
        // Held until the part is made, so a failed part is not skipped.
        let parts = self.parts.lock().unwrap_or_else(PoisonError::into_inner);
        parts.source.overlay.ensure_open("Documents::next")?;
        parts.reading.fresh("Documents::next")?;
        let Some(range) = parts.range() else {
            return Ok(None);
        };
        let formed = parts.formed;
        Self::part(parts, range)
            .map(Some)
            .map_err(|error| Fault::from(error).refused(!formed))
    }

    /// The part of `parts` of the pages `range`, first and one past the last.
    ///
    /// # Errors
    ///
    /// As [`Self::next`].
    fn part(mut parts: MutexGuard<'_, Parts>, range: (u32, u32)) -> Result<Document, PdfError> {
        let source = parts.source.clone();
        let (_call, objects) = source.store.call("Documents::next");
        let mut part = Part::new((&parts.reading, &source.store), &parts.pages, range)?;
        part.prepare(parts.form.as_ref(), parts.allow_loss)?;
        let (mut catalog, next, form) = (part.catalog()?, part.next(), part.form());
        parts.next = parts.next.saturating_add(1);
        let sparse = u64::from(range.1.saturating_sub(range.0)).saturating_mul(SPARSE)
            < u64::from(parts.pages.count());
        drop(parts);
        let info = Object::Dictionary(source.overlay.trailer(objects)?).take(b"Info");
        let held = source.store.hold(0, "Documents::next")?;
        let overlay = Overlay::with_view(Box::new(part), next, held);
        if let Some(fields) = form {
            overlay.pay(&fields, None, "Documents::next")?;
            let added = overlay.add(fields, "Documents::next")?;
            catalog.push((b"AcroForm".to_vec(), Object::Reference(added)));
        }
        let root = overlay.add(Object::Dictionary(catalog), "Documents::next")?;
        let mut trailer = vec![(b"Root".to_vec(), Object::Reference(root))];
        trailer.extend(info.map(|found| (b"Info".to_vec(), found)));
        overlay.set_trailer(trailer);
        Ok(Document {
            overlay: Arc::new(overlay),
            part: true,
            sparse,
            store: Arc::clone(&source.store),
        })
    }
}

/// The format [`Document::convert_from`] reads.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum InputFormat {
    /// HTML and CSS.
    #[default]
    Html,
    /// One page per image; formats as [`ImageFormat`](crate::images::ImageFormat).
    Image,
    /// Markdown.
    Markdown,
    /// Word, Excel and `PowerPoint` files.
    Office,
    /// HTML with placeholders filled from `data`.
    Template,
}

names!(InputFormat {
    Html,
    Image,
    Markdown,
    Office,
    Template
});

/// Options for [`Document::open`]; `Debug` leaves out the password and private key.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct OpenOptions {
    /// The names of `cmaps`, one each (ISO 32000-2:2020, 9.7.5.2); a name given twice: the last.
    pub cmap_names: Vec<String>,
    /// Predefined `CMap` files, which text in a font naming one needs; Identity-H and Identity-V
    /// are built in.
    pub cmaps: Vec<Source>,
    /// The user or owner password.
    pub password: String,
    /// For certificate-encrypted files, the recipient's private key (PKCS #8, DER).
    pub private_key: Vec<u8>,
    /// Fail at the first deviation instead of tolerating it.
    pub strict: bool,
}

impl Debug for OpenOptions {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenOptions")
            .field("strict", &self.strict)
            .finish_non_exhaustive()
    }
}

/// A whole-file optimization applied when saving.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Optimization {
    /// Store each stream with no filters, or only ASCII, LZW or run-length ones, with
    /// `FlateDecode` where smaller, but metadata, in PDF 1.2 and later (ISO 32000-2:2020, 7.4.4,
    /// 14.3.2).
    CompressStreams,
    /// Store identical streams and identical fonts, font descriptors, encodings, graphics states,
    /// functions, shadings and colour spaces once.
    Deduplicate,
    /// Fast web view.
    Linearize,
    /// Pack objects that are not streams into object streams behind a cross-reference stream
    /// where smaller or encrypted, in PDF 1.5 and later (ISO 32000-2:2020, 7.5.7, 7.5.8).
    ObjectStreams,
    /// Empty the glyphs no content shows from embedded TrueType and CFF programs, each glyph
    /// keeping its number, and name their fonts as subsets; the fonts of form fields and those added
    /// to this document whole stay whole (ISO 32000-2:2020, 9.9, 9.9.2, 12.7.4.3).
    SubsetFonts,
}

names!(Optimization {
    CompressStreams,
    Deduplicate,
    Linearize,
    ObjectStreams,
    SubsetFonts
});

/// Options for [`Document::page`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct PageOptions {
    /// The page index.
    pub index: u32,
}

/// A split's state: its document, pages, where parts start and the next part.
#[derive(Debug)]
struct Parts {
    /// Leave out what a part cannot keep.
    allow_loss: bool,
    /// Pages per part; 0 for parts at `starts`.
    count: u32,
    /// The document's form fields; none without any.
    form: Option<carry::Source>,
    /// Whether the document's form lists fields, not to be lost.
    formed: bool,
    /// The next part's index.
    next: u32,
    /// The document's pages.
    pages: Arc<Pages>,
    /// The document split, as when split.
    reading: Reading,
    /// The document split.
    source: Document,
    /// The first pages of the parts, when not `count` pages each.
    starts: Vec<u32>,
}

impl Parts {
    /// The pages of the next part, first and one past the last; `None` after the last.
    fn range(&self) -> Option<(u32, u32)> {
        let total = self.pages.count();
        if self.count > 0 {
            let first = self.next.checked_mul(self.count)?;
            return (first < total).then(|| (first, first.saturating_add(self.count).min(total)));
        }
        let at = usize::try_from(self.next).ok()?;
        let first = *self.starts.get(at)?;
        let end = self
            .starts
            .get(at.saturating_add(1))
            .copied()
            .unwrap_or(total);
        Some((first, end))
    }
}

/// Page tree nodes from the top down and a place among the last one's kids.
pub(crate) type Placed = (Vec<(ObjectId, Object)>, usize);

/// Options for [`Document::revert`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct RevertOptions;

/// How [`Document::save`] writes.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum SaveMode {
    /// Append only the changes to the opened file, unchanged since open; no atomic guarantee.
    InPlace,
    /// The source's bytes, then the changes appended.
    Incremental,
    /// A streamed full rewrite of the reachable objects.
    #[default]
    Rewrite,
}

names!(SaveMode {
    InPlace,
    Incremental,
    Rewrite
});

/// Options for [`Document::save`]; whole-file work happens here. `Debug` leaves out the passwords.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct SaveOptions {
    /// Let `standards` or `version` drop what they forbid.
    pub allow_loss: bool,
    /// Allow a rewrite to invalidate signatures.
    pub break_signatures: bool,
    /// The encryption; `None`: keep the current protection, a source's encryption with its key
    /// and passwords; [`Cipher::Unencrypted`] removes it; another encrypts with 128-bit RC4 or AES
    /// and the passwords here, in at least PDF 1.4 for RC4, 1.6 for AES-128 and 2.0 for AES-256
    /// (ISO 32000-2:2020, 7.6).
    pub cipher: Option<Cipher>,
    /// Convert to this space every colour the pages draw and those of annotation, outline and form
    /// dictionaries; resources no page draws stay as they are (ISO 32000-2:2020, 10.4.2.2).
    pub color_space: Option<ColorSpace>,
    /// Code 8-bit grey and colour images as JPEG at this quality, 1 to 100; an image that would
    /// not shrink keeps its bytes (ISO 32000-2:2020, 7.4.8).
    pub image_quality: Option<u8>,
    /// Downsample each image drawn above this many pixels per inch at its largest use, its masks
    /// with it; an image that would not shrink keeps its bytes (ISO 32000-2:2020, 8.9.5).
    pub image_resolution: Option<u32>,
    /// How to write.
    pub mode: SaveMode,
    /// Whole-file optimizations to apply.
    pub optimizations: Vec<Optimization>,
    /// The owner password; empty: the user password. RC4 and AES-128 take characters of
    /// `PDFDocEncoding`, AES-256 what `SASLprep` allows (ISO 32000-2:2020, 7.6.4.3).
    pub owner_password: String,
    /// [Certificates](crate::signatures#certificates) to encrypt for, instead of passwords.
    pub recipients: Vec<u8>,
    /// What the user password denies, and what follows from it: no [`Permission::Print`], no
    /// [`Permission::PrintHighQuality`]; no [`Permission::FillForms`], no [`Permission::Annotate`]
    /// (ISO 32000-2:2020, 7.6.4.2).
    pub restrictions: Vec<Permission>,
    /// Make the file conform: PDF/A, PDF/UA, PDF/X, PDF/E, PDF/VT, Factur-X; PDF/UA and PDF/A level a need
    /// [`Document::tag`] first.
    pub standards: Vec<Standard>,
    /// The user password, prepared as `owner_password`; empty with an owner password: the file
    /// opens without one.
    pub user_password: String,
    /// Write this PDF version.
    pub version: Option<Version>,
}

impl SaveOptions {
    /// Whether they ask for a rewrite [`Document::save`] implements.
    fn implemented(&self) -> bool {
        !self.allow_loss
            && self
                .color_space
                .is_none_or(|space| space == ColorSpace::Gray)
            && self.mode == SaveMode::Rewrite
            && self.optimizations.iter().all(|optimization| {
                matches!(
                    optimization,
                    Optimization::CompressStreams
                        | Optimization::Deduplicate
                        | Optimization::ObjectStreams
                        | Optimization::SubsetFonts
                )
            })
            && self.recipients.is_empty()
            && self.standards.is_empty()
            && self.version.is_none()
    }

    /// Whether an option rewrites the source's objects, which an incremental save keeps (ISO
    /// 32000-2:2020, 7.5.6).
    const fn rewrites(&self) -> bool {
        self.cipher.is_some()
            || self.color_space.is_some()
            || self.image_quality.is_some()
            || self.image_resolution.is_some()
            || !self.optimizations.is_empty()
            || !self.owner_password.is_empty()
            || !self.recipients.is_empty()
            || !self.restrictions.is_empty()
            || !self.standards.is_empty()
            || !self.user_password.is_empty()
            || self.version.is_some()
    }
}

impl Debug for SaveOptions {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("SaveOptions")
            .field("allow_loss", &self.allow_loss)
            .field("break_signatures", &self.break_signatures)
            .field("cipher", &self.cipher)
            .field("color_space", &self.color_space)
            .field("image_quality", &self.image_quality)
            .field("image_resolution", &self.image_resolution)
            .field("mode", &self.mode)
            .field("optimizations", &self.optimizations)
            .field("recipients", &self.recipients)
            .field("restrictions", &self.restrictions)
            .field("standards", &self.standards)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

/// What a save did.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct SaveReport {
    /// Fields of signatures the save invalidated.
    pub broken_signatures: Vec<String>,
    /// Bytes written.
    pub length: u64,
}

/// The parent of a page numbered `first` appended at `position` under the last of `path`, and
/// the objects to set; `path` cut to the nodes counting it, the last with it among its kids.
///
/// Appended to a full node, the page goes under new nodes as deep, numbered after it, hung on
/// the deepest node with room, or on a new root above the old one while the path is under the
/// depth limit, else into the full node (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a node without a `Kids` array or a direct catalog, [`ErrorCode::LimitExceeded`] past the last object number; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn grown(
    objects: Objects<'_>,
    overlay: &Overlay,
    (path, position): (&mut Vec<(ObjectId, Object)>, usize),
    first: u32,
) -> Result<(ObjectId, Vec<(ObjectId, Object)>), PdfError> {
    let kids_of = |node: &Object| {
        let Object::Array(kids) = overlay.entry(objects, node, b"Kids")? else {
            return Err(objects.malformed());
        };
        Ok(kids)
    };
    let full = usize::try_from(part::FANOUT).unwrap_or(usize::MAX);
    let mut kids = kids_of(&path.last().ok_or_else(|| objects.malformed())?.1)?;
    let mut keep = path.len();
    let mut at = position.min(kids.len());
    if position >= kids.len() && kids.len() >= full {
        if keep < usize::try_from(objects.depth_limit()).unwrap_or(usize::MAX) {
            keep = 0;
        }
        for (index, entry) in path.iter().enumerate().rev().skip(1) {
            let held = kids_of(&entry.1)?;
            if held.len() < full {
                keep = index.saturating_add(1);
                at = held.len();
                kids = held;
                break;
            }
        }
    }
    let below = path.split_off(keep);
    let made = u32::try_from(below.len()).map_err(|_error| objects.malformed())?;
    let added = made
        .saturating_add(1)
        .saturating_add(u32::from(path.is_empty()));
    let _: u32 = first
        .checked_add(added)
        .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, objects.operation()))?;
    let nodes = first.saturating_add(1);
    let mut changed = Vec::new();
    if let (true, Some((top, mut old))) = (path.is_empty(), below.into_iter().next()) {
        let root = insert::numbered(nodes, made);
        let (Some(id), mut catalog) = overlay.catalog(objects)? else {
            return Err(objects.malformed());
        };
        old.set(b"Parent", Some(Object::Reference(root)));
        catalog.set(b"Pages", Some(Object::Reference(root)));
        changed.extend([(top, old), (id, catalog)]);
        path.push((
            root,
            Object::Dictionary(vec![(b"Type".to_vec(), Object::Name(b"Pages".to_vec()))]),
        ));
        kids = vec![Object::Reference(top)];
        at = 1;
    }
    let last = path.last_mut().ok_or_else(|| objects.malformed())?;
    let page = vec![Object::Reference(insert::numbered(first, 0))];
    drop(kids.splice(
        at..at,
        insert::chained(page, (nodes, made, last.0), 1, &mut changed),
    ));
    last.1.set(b"Kids", Some(Object::Array(kids)));
    let parent = made
        .checked_sub(1)
        .map_or(last.0, |lowest| insert::numbered(nodes, lowest));
    Ok((parent, changed))
}

/// The page tree nodes from the last of `path` down along last kids to the one a page appended
/// goes into, and its place after that node's kids, reading only last kids (ISO 32000-2:2020,
/// 7.7.3.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a node without a `Kids` array, a last kid no reference or a node within itself, [`ErrorCode::LimitExceeded`] deeper than the depth limit; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn last(
    objects: Objects<'_>,
    overlay: &Overlay,
    mut path: Vec<(ObjectId, Object)>,
) -> Result<Placed, PdfError> {
    loop {
        if path.len() > usize::try_from(objects.depth_limit()).unwrap_or(usize::MAX) {
            return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
        }
        let node = path.last().map_or(Object::Null, |entry| entry.1.clone());
        let Object::Array(kids) = overlay.entry(objects, &node, b"Kids")? else {
            return Err(objects.malformed());
        };
        let length = kids.len();
        let Some(kid) = kids.into_iter().next_back() else {
            return Ok((path, length));
        };
        let Object::Reference(id) = kid else {
            return Err(objects.malformed());
        };
        // After a kid skipped as after a page.
        if !matches!(
            page::tree::kid(objects, overlay, id, &[b"Kids"])?,
            Some((_, true))
        ) {
            return Ok((path, length));
        }
        let child = overlay.resolve(objects, id)?;
        if path.iter().any(|entry| entry.0 == id) {
            return Err(objects.malformed());
        }
        path.push((id, child));
    }
}

/// Whether page `id` has a redaction mark among its annotations (ISO 32000-2:2020, 12.5.6.23).
///
/// # Errors
///
/// Reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
#[cfg(not(feature = "rendering"))]
fn marks(objects: Objects<'_>, overlay: &Overlay, id: ObjectId) -> Result<bool, PdfError> {
    let page = overlay.resolve(objects, id)?;
    let Object::Array(listed) = overlay.entry(objects, &page, b"Annots")? else {
        return Ok(false);
    };
    for item in listed {
        let annotation = overlay.direct(objects, item)?;
        if matches!(overlay.entry(objects, &annotation, b"Subtype")?, Object::Name(kind) if kind == b"Redact")
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Where a page inserted before the page at `index`, or after the last, goes: the page tree nodes
/// from `top` down to its parent and its place among that node's kids; none past the last.
///
/// Found by each kid's `Count` where a walk found the `counted` pages and every `Count` right,
/// else by walking `Kids` (ISO 32000-2:2020, 7.7.3.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged page tree, or a `Count` wrong in strict mode, [`ErrorCode::LimitExceeded`] deeper than the depth limit; reading, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn place(
    objects: Objects<'_>,
    overlay: &Overlay,
    top: (ObjectId, Object),
    (index, counted): (u64, Option<u64>),
) -> Result<Option<Placed>, PdfError> {
    let found = match counted {
        Some(pages) if index == pages => None,
        Some(pages) if index > pages => return Ok(None),
        Some(_) => Some(
            page::tree::placed(objects, overlay, top.0, index)?
                .ok_or_else(|| objects.malformed())?,
        ),
        None => match page::tree::walked(objects, overlay, index)? {
            page::tree::Walked::Found(cursor) => Some((cursor.path(), cursor.position())),
            page::tree::Walked::Past(pages) if pages == index => None,
            page::tree::Walked::Past(_) => return Ok(None),
        },
    };
    let Some((ids, position)) = found else {
        return last(objects, overlay, vec![top]).map(Some);
    };
    if ids.first() != Some(&top.0) {
        return Err(objects.malformed());
    }
    let mut path = vec![top];
    for id in ids.into_iter().skip(1) {
        path.push((id, overlay.resolve(objects, id)?));
    }
    Ok(Some((path, position)))
}

/// `cmaps` by their `names`; lengths that differ are [`ErrorCode::InvalidArgument`].
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`].
fn supplied(
    names: &[String],
    cmaps: &[Source],
    operation: &'static str,
) -> Result<BTreeMap<Vec<u8>, Source>, PdfError> {
    if names.len() != cmaps.len() {
        return Err(PdfError::new(ErrorCode::InvalidArgument, operation));
    }
    Ok(names
        .iter()
        .map(|name| name.as_bytes().to_vec())
        .zip(cmaps.iter().cloned())
        .collect())
}
