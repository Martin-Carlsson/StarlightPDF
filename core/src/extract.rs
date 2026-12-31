//! Content extraction.

use alloc::collections::VecDeque;
use alloc::sync::Arc;
use std::sync::{Mutex, PoisonError};

use regex::{Regex, RegexBuilder};

use crate::layers::Layer;
use crate::names::names;
use crate::normalize::nfkc;
use crate::overlay::Overlay;
#[cfg(feature = "rendering")]
use crate::render;
use crate::store::{Call, Held, Store};
use crate::{ErrorCode, PdfError};

/// Work per byte a regular expression's search reads, beside 1 per 256 bytes of its compiled size.
const BYTE_WORK: u64 = 3;

/// The most groups of a regular expression: matching keeps 2 slots for each in each of up to
/// about 40,000 states.
const GROUPS: usize = 32;

/// The most bytes of a query: parsing one takes up to about 15 KB and, at each of up to 4 sizes,
/// 16 µs a byte.
const QUERY: usize = 1024;

/// The operation errors of a search name.
pub(crate) const SEARCH: &str = "Document::search";

/// Compiled sizes a query is tried at, largest first; the least it fits sets the work of a byte.
const SIZES: [usize; 4] = [1 << 20, 1 << 16, 1 << 12, 1 << 10];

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

/// Hits of a page not yet taken.
#[derive(Debug, Default)]
struct Found {
    /// What they hold.
    _kept: Option<Held>,
    /// The hits.
    hits: VecDeque<Hit>,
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
    /// The document's changes.
    overlay: Arc<Overlay>,
    /// The search, shared by clones.
    search: Arc<Mutex<Search>>,
    /// The document's shared state.
    store: Arc<Store>,
}

impl Hits {
    /// The hits of `options` in the `count` pages of the document of `store` and `overlay`.
    ///
    /// # Errors
    ///
    /// As [`Search::new`].
    pub(crate) fn new(
        (store, overlay): (&Arc<Store>, &Arc<Overlay>),
        options: &SearchOptions,
        count: u32,
    ) -> Result<Self, PdfError> {
        Ok(Self {
            overlay: Arc::clone(overlay),
            search: Arc::new(Mutex::new(Search::new(options, count, SEARCH)?)),
            store: Arc::clone(store),
        })
    }

    /// The next hit, or `None` after the last; pages are searched one at a time, none after the
    /// hit's. After a page fails, the next call goes on with the following one.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::CapabilityMissing`] without rendering built in, [`ErrorCode::DocumentClosed`], and for a page as [`Page::blocks`](crate::page::Page::blocks): [`ErrorCode::BudgetExceeded`], [`ErrorCode::InvalidArgument`] for a page the document no longer has, [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`] also past the work limit, whatever the pattern, [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn next(&self) -> Result<Option<Hit>, PdfError> {
        self.overlay.ensure_open(SEARCH)?;
        // One for every page searched.
        let _call = Call::default();
        let mut search = self.search.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(hit) = search.found.hits.pop_front() {
                return Ok(Some(hit));
            }
            let Some(page) = search.page() else {
                return Ok(None);
            };
            search.found = search.searched((&self.store, &self.overlay), page)?;
        }
    }
}

/// A query compiled.
#[cfg(feature = "rendering")]
#[derive(Debug)]
pub(crate) struct Matcher {
    /// Work per byte a search of `regex` reads.
    pub cost: u64,
    /// The query as a regular expression.
    pub regex: Regex,
    /// A match counts only from a word's start to a word's end.
    pub whole_words: bool,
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

/// The state of a search.
#[derive(Debug)]
pub(crate) struct Search {
    /// The document's pages.
    count: u32,
    /// The hits of the page last searched not yet taken.
    found: Found,
    /// The pages asked for and not yet searched, descending; `None`: those from `next` on.
    listed: Option<Vec<u32>>,
    /// The query.
    #[cfg(feature = "rendering")]
    matcher: Matcher,
    /// The first page not yet searched, where `listed` is `None`.
    next: u32,
}

impl Search {
    /// The query.
    #[cfg(feature = "rendering")]
    pub(crate) const fn matcher(&self) -> &Matcher {
        &self.matcher
    }

    /// The search of `options` in `count` pages for `operation`.
    ///
    /// # Errors
    ///
    /// As [`compiled`], and [`ErrorCode::InvalidArgument`] for a page past the last.
    pub(crate) fn new(
        options: &SearchOptions,
        count: u32,
        operation: &'static str,
    ) -> Result<Self, PdfError> {
        let (regex, cost) = compiled(options, operation)?;
        let mut listed = options.pages.clone();
        if let Some(pages) = listed.as_mut() {
            if pages.iter().any(|&index| index >= count) {
                return Err(PdfError::new(ErrorCode::InvalidArgument, operation));
            }
            // Taken from the end.
            pages.sort_unstable_by(|one, other| other.cmp(one));
            pages.dedup();
        }
        #[cfg(not(feature = "rendering"))]
        drop((regex, cost));
        Ok(Self {
            count,
            found: Found::default(),
            listed,
            #[cfg(feature = "rendering")]
            matcher: Matcher {
                cost,
                regex,
                whole_words: options.whole_words,
            },
            next: 0,
        })
    }

    /// The next page to search, taken.
    pub(crate) fn page(&mut self) -> Option<u32> {
        if let Some(pages) = self.listed.as_mut() {
            return pages.pop();
        }
        let page = (self.next < self.count).then_some(self.next);
        self.next = self.next.saturating_add(1).min(self.count);
        page
    }

    /// The hits of page `page` of the document of `store` and `overlay`.
    ///
    /// # Errors
    ///
    /// As [`render::search::hits`].
    #[cfg(feature = "rendering")]
    fn searched(
        &self,
        (store, overlay): (&Arc<Store>, &Arc<Overlay>),
        page: u32,
    ) -> Result<Found, PdfError> {
        let (hits, kept) = render::search::hits((store, overlay), &self.matcher, page)?;
        Ok(Found {
            _kept: Some(kept),
            hits: VecDeque::from(hits),
        })
    }

    /// Fails: pages are searched with rendering only.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::CapabilityMissing`].
    #[cfg(not(feature = "rendering"))]
    fn searched(&self, shared: (&Arc<Store>, &Arc<Overlay>), page: u32) -> Result<Found, PdfError> {
        let _: (&Self, _, u32) = (self, shared, page);
        Err(PdfError::new(ErrorCode::CapabilityMissing, SEARCH))
    }

    /// How many pages it searches, before the first is taken.
    pub(crate) fn total(&self) -> u64 {
        self.listed.as_ref().map_or_else(
            || u64::from(self.count),
            |pages| u64::try_from(pages.len()).unwrap_or(u64::MAX),
        )
    }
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
    /// Their bytes, given back once every clone is dropped.
    _taken: Arc<Held>,
    /// The document's changes.
    overlay: Arc<Overlay>,
    /// Those not yet taken, shared by clones.
    rest: Arc<Mutex<VecDeque<TextSpan>>>,
}

impl TextSpans {
    /// Spans that yield `found` in order while `overlay`'s document is open, `held` while they
    /// live.
    #[cfg(feature = "rendering")]
    pub(crate) fn new(found: Vec<TextSpan>, held: Held, overlay: Arc<Overlay>) -> Self {
        Self {
            _taken: Arc::new(held),
            overlay,
            rest: Arc::new(Mutex::new(VecDeque::from(found))),
        }
    }

    /// The next span, or `None` after the last.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::DocumentClosed`].
    pub fn next(&self) -> Result<Option<TextSpan>, PdfError> {
        self.overlay.ensure_open("TextSpans::next")?;
        let mut rest = self.rest.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(rest.pop_front())
    }
}

/// The query of `options` as a regular expression, and the work of a byte its search reads, for
/// `operation`.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a query empty or past [`QUERY`] bytes, or a regular expression that does not parse, compiles past 1 MiB or has more than [`GROUPS`] groups.
fn compiled(options: &SearchOptions, operation: &'static str) -> Result<(Regex, u64), PdfError> {
    let invalid = || PdfError::new(ErrorCode::InvalidArgument, operation);
    let query = &options.query;
    if query.is_empty() || query.len() > QUERY {
        return Err(invalid());
    }
    let pattern = if options.regex {
        query.clone()
    } else {
        regex::escape(&nfkc(query))
    };
    let mut found = None;
    for size in SIZES {
        let built = RegexBuilder::new(&pattern)
            .case_insensitive(!options.case_sensitive)
            .size_limit(size)
            .build();
        let Ok(regex) = built else {
            break;
        };
        found = Some((regex, size));
    }
    let (regex, size) = found.ok_or_else(invalid)?;
    // The whole match counts as one.
    if regex.captures_len().saturating_sub(1) > GROUPS {
        return Err(invalid());
    }
    let compiled = u64::try_from(size >> 8_u32).unwrap_or(u64::MAX);
    Ok((regex, BYTE_WORK.saturating_add(compiled)))
}
