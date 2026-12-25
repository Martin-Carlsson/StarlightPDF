//! Content extraction.

use alloc::collections::VecDeque;
use alloc::sync::Arc;
use std::sync::{Mutex, PoisonError};

use crate::layers::Layer;
use crate::names::names;
use crate::overlay::Overlay;
use crate::store::Held;
use crate::{ErrorCode, PdfError};

/// A character, word, line, paragraph or column; the text of a line, paragraph or column is its
/// words joined by U+0020.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Block {
    /// Of a line or paragraph, 1 to 6 ranking its size among those larger than the page's most
    /// common, largest first; else 0.
    pub heading: u8,
    /// Height in points.
    pub height: f64,
    /// The text.
    pub text: String,
    /// Width in points.
    pub width: f64,
    /// Left edge in points.
    pub x: f64,
    /// Top edge in points.
    pub y: f64,
}

/// The unit of a block.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum BlockUnit {
    /// Characters: one per character code shown, in content order, its box the glyph's advance
    /// from the font's descent to its ascent (ISO 32000-2:2020, 9.4.3, 9.8, 9.10).
    Character,
    /// Columns: paragraphs one below another whose horizontal extents overlap by more than half
    /// the wider.
    Column,
    /// Lines: characters in one direction that overlap across it by more than half the smaller
    /// height, at most 2 × size apart, size being the font size as displayed.
    Line,
    /// Paragraphs: lines one below another that overlap horizontally, have the same size and lie
    /// at most 1.5 × size apart.
    #[default]
    Paragraph,
    /// Words: a line cut at each space and each gap wider than 0.25 × size.
    Word,
}

names!(BlockUnit {
    Character,
    Column,
    Line,
    Paragraph,
    Word
});

/// Layout blocks.
#[derive(Clone, Debug)]
pub struct Blocks {
    /// Their bytes, given back once every clone is dropped.
    _taken: Arc<Held>,
    /// The document's changes.
    overlay: Arc<Overlay>,
    /// Those not yet taken, shared by clones.
    rest: Arc<Mutex<VecDeque<Block>>>,
}

impl Blocks {
    /// Blocks that yield `found` in order while `overlay`'s document is open, `held` while they
    /// live.
    #[cfg(feature = "rendering")]
    pub(crate) fn new(found: Vec<Block>, held: Held, overlay: Arc<Overlay>) -> Self {
        Self {
            _taken: Arc::new(held),
            overlay,
            rest: Arc::new(Mutex::new(VecDeque::from(found))),
        }
    }

    /// The next block, or `None` after the last.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::DocumentClosed`].
    pub fn next(&self) -> Result<Option<Block>, PdfError> {
        self.overlay.ensure_open("Blocks::next")?;
        let mut rest = self.rest.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(rest.pop_front())
    }
}

/// Options for [`Page::blocks`](crate::page::Page::blocks).
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct BlocksOptions {
    /// The unit of each block.
    pub unit: BlockUnit,
}

/// Options for [`Document::convert_to`](crate::document::Document::convert_to).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct ConvertToOptions {
    /// The format to write.
    pub format: OutputFormat,
    /// The pages to write, in this order, one listed twice written twice; `None`: all pages.
    pub pages: Option<Vec<u32>>,
}

/// A match, one per line it spans.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Hit {
    /// Height in points.
    pub height: f64,
    /// The page index.
    pub page: u32,
    /// The matched text.
    pub text: String,
    /// Width in points.
    pub width: f64,
    /// Left edge in points.
    pub x: f64,
    /// Top edge in points.
    pub y: f64,
}

/// Search hits.
#[derive(Clone, Debug)]
pub struct Hits {
    /// Reference to the shared state.
    _shared: Arc<()>,
}

impl Hits {
    /// The next hit, or `None` after the last.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn next(&self) -> Result<Option<Hit>, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Hits::next"))
    }
}

/// A format to convert a document to.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum OutputFormat {
    /// Word (DOCX).
    Docx,
    /// HTML.
    Html,
    /// JSON.
    Json,
    /// Markdown.
    Markdown,
    /// Plain text.
    #[default]
    Text,
    /// Excel (XLSX).
    Xlsx,
    /// XML.
    Xml,
}

names!(OutputFormat {
    Docx,
    Html,
    Json,
    Markdown,
    Text,
    Xlsx,
    Xml
});

/// Options for [`Document::recognize`](crate::document::Document::recognize).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct RecognizeOptions {
    /// BCP 47 tags; empty: `en`.
    pub languages: Vec<String>,
    /// `None`: all pages.
    pub pages: Option<Vec<u32>>,
    /// Pixels per inch to recognize at; `None`: 300.
    pub resolution: Option<u32>,
}

/// Options for [`Document::search`](crate::document::Document::search).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct SearchOptions {
    /// Match case.
    pub case_sensitive: bool,
    /// `None`: all pages.
    pub pages: Option<Vec<u32>>,
    /// The text to find.
    pub query: String,
    /// `query` is a regular expression.
    pub regex: bool,
    /// Match whole words only.
    pub whole_words: bool,
}

/// A table.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Table {
    /// Row after row.
    pub cells: Vec<String>,
    /// The number of columns.
    pub columns: u32,
    /// Height in points.
    pub height: f64,
    /// The number of rows.
    pub rows: u32,
    /// Width in points.
    pub width: f64,
    /// Left edge in points.
    pub x: f64,
    /// Top edge in points.
    pub y: f64,
}

/// Tables.
#[derive(Clone, Debug)]
pub struct Tables {
    /// Reference to the shared state.
    _shared: Arc<()>,
}

impl Tables {
    /// The next table, or `None` after the last.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn next(&self) -> Result<Option<Table>, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Tables::next"))
    }
}

/// Options for [`Page::tables`](crate::page::Page::tables).
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct TablesOptions;

/// Options for [`Page::text`](crate::page::Page::text).
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct TextOptions {
    /// Reconstruct reading order instead of content order.
    pub reading_order: bool,
}

/// Text in one font and color.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct TextSpan {
    /// A [color](crate::drawing#colors).
    pub color: String,
    /// The [font name](crate::fonts#font-names).
    pub font: String,
    /// Font size in points.
    pub font_size: f64,
    /// Height in points.
    pub height: f64,
    /// The layer it is drawn on, or `None`.
    pub layer: Option<Layer>,
    /// The opacity.
    pub opacity: f64,
    /// The text.
    pub text: String,
    /// Width in points.
    pub width: f64,
    /// Left edge in points.
    pub x: f64,
    /// Top edge in points.
    pub y: f64,
}

/// Text spans.
#[derive(Clone, Debug)]
pub struct TextSpans {
    /// Reference to the shared state.
    _shared: Arc<()>,
}

impl TextSpans {
    /// The next span, or `None` after the last.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn next(&self) -> Result<Option<TextSpan>, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "TextSpans::next"))
    }
}
