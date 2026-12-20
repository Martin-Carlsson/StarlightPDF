//! Bookmarks, destinations, viewer settings and actions.
//!
//! # Targets
//!
//! A target is a URI, `javascript:` and a script, or `#` and a fragment as in RFC 8118, such as `#page=3&zoom=150`
//! or `#nameddest=intro`, its page numbers 1-based. Bookmarks take no `javascript:`.

use alloc::sync::Arc;
use std::sync::{Mutex, PoisonError};

use crate::names::names;
use crate::objects::ObjectId;
use crate::outline::{self, Outline};
use crate::overlay::Overlay;
use crate::store::Store;
use crate::{ErrorCode, PdfError};

/// Options for [`Document::add_article`](crate::document::Document::add_article).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct AddArticleOptions {
    /// Each bead's page index.
    pub bead_pages: Vec<u32>,
    /// Each bead's x, y, width and height, in [page coordinates](crate::page#coordinates).
    pub beads: Vec<f64>,
    /// The title.
    pub title: String,
}

/// Options for [`Document::add_bookmark`](crate::document::Document::add_bookmark).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct AddBookmarkOptions {
    /// Bold title.
    pub bold: bool,
    /// The title's [color](crate::drawing#colors).
    pub color: String,
    /// Position among siblings; `None`: last.
    pub index: Option<u32>,
    /// Italic title.
    pub italic: bool,
    /// Children shown.
    pub open: bool,
    /// Where it goes, a [target](crate::navigation#targets).
    pub target: String,
    /// The title.
    pub title: String,
}

/// An article: beads read in sequence (ISO 32000-2:2020, 12.4.3).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Article {
    /// Each bead's page index.
    pub bead_pages: Vec<u32>,
    /// Each bead's x, y, width and height, in [page coordinates](crate::page#coordinates).
    pub beads: Vec<f64>,
    /// The title.
    pub title: String,
}

/// A document's articles.
#[derive(Clone, Debug)]
pub struct Articles {
    /// Reference to the shared state.
    _shared: Arc<()>,
}

impl Articles {
    /// The next article, or `None` after the last.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn next(&self) -> Result<Option<Article>, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Articles::next"))
    }
}

/// A bookmark (outline item).
#[derive(Clone, Debug)]
pub struct Bookmark {
    /// Its object.
    id: ObjectId,
    /// The outline it was listed in and its place there.
    listing: Option<(Arc<Outline>, usize)>,
    /// The document's changes.
    overlay: Arc<Overlay>,
    /// The document's shared state.
    store: Arc<Store>,
}

impl Bookmark {
    /// The nested bookmarks, as listed when the document has not changed since, else read again
    /// (ISO 32000-2:2020, 12.3.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn children(&self) -> Result<Bookmarks, PdfError> {
        /// The operation.
        const CHILDREN: &str = "Bookmark::children";
        self.overlay.ensure_open(CHILDREN)?;
        self.store.looked_up(CHILDREN, |objects| {
            let (outline, at) = match self.listing {
                Some((ref outline, at)) if outline.fresh(objects, &self.overlay) => {
                    (Arc::clone(outline), at)
                }
                _ => {
                    let outline = outline::read(objects, &self.overlay)?;
                    let at = outline
                        .find(self.id)
                        .ok_or_else(|| PdfError::new(ErrorCode::StaleHandle, CHILDREN))?;
                    (Arc::new(outline), at)
                }
            };
            Ok(Bookmarks {
                next: Arc::new(Mutex::new(outline.first(Some(at)))),
                outline,
                overlay: Arc::clone(&self.overlay),
                store: Arc::clone(&self.store),
            })
        })
    }

    /// Removes the bookmark and its children.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn delete(&self, options: &DeleteBookmarkOptions) -> Result<(), PdfError> {
        let _: &DeleteBookmarkOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Bookmark::delete"))
    }

    /// The bookmark's properties; a destination's page outside the page tree goes nowhere and a
    /// malformed page box counts as absent, each a warning unless strict (ISO 32000-2:2020,
    /// 7.7.3.3, 12.3.2.2, 12.3.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn info(&self) -> Result<BookmarkInfo, PdfError> {
        /// The operation.
        const INFO: &str = "Bookmark::info";
        self.overlay.ensure_open(INFO)?;
        self.store.looked_up(INFO, |objects| {
            let outline = self.listing.as_ref().map(|listing| &*listing.0);
            outline::info((objects, &self.store), &self.overlay, self.id, outline)
        })
    }

    /// Sets the bookmark's properties.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn set_info(&self, options: &SetBookmarkInfoOptions) -> Result<(), PdfError> {
        let _: &SetBookmarkInfoOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Bookmark::set_info",
        ))
    }
}

/// A bookmark's properties.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct BookmarkInfo {
    /// Bold title.
    pub bold: bool,
    /// The title's [color](crate::drawing#colors).
    pub color: String,
    /// Italic title.
    pub italic: bool,
    /// Children shown.
    pub open: bool,
    /// Where it goes, a [target](crate::navigation#targets).
    pub target: String,
    /// The title.
    pub title: String,
}

/// Bookmarks at one level, as listed.
#[derive(Clone, Debug)]
pub struct Bookmarks {
    /// The place of the next, shared by clones.
    next: Arc<Mutex<Option<usize>>>,
    /// The outline listed.
    outline: Arc<Outline>,
    /// The document's changes.
    overlay: Arc<Overlay>,
    /// The document's shared state.
    store: Arc<Store>,
}

impl Bookmarks {
    /// The next bookmark, or `None` after the last.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::DocumentClosed`].
    pub fn next(&self) -> Result<Option<Bookmark>, PdfError> {
        self.overlay.ensure_open("Bookmarks::next")?;
        let mut next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
        let Some((at, (id, after))) = next.and_then(|at| Some((at, self.outline.item(at)?))) else {
            return Ok(None);
        };
        *next = after;
        // Required by clippy::significant_drop_tightening.
        drop(next);
        Ok(Some(Bookmark {
            id,
            listing: Some((Arc::clone(&self.outline), at)),
            overlay: Arc::clone(&self.overlay),
            store: Arc::clone(&self.store),
        }))
    }
}

/// Options for [`Bookmark::delete`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct DeleteBookmarkOptions;

/// Options for [`Document::delete_label_range`](crate::document::Document::delete_label_range).
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct DeleteLabelRangeOptions {
    /// First page of the range.
    pub start: u32,
}

/// A named destination.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Destination {
    /// The name.
    pub name: String,
    /// Where it goes, a [target](crate::navigation#targets).
    pub target: String,
}

/// A document's named destinations.
#[derive(Clone, Debug)]
pub struct Destinations {
    /// Reference to the shared state.
    _shared: Arc<()>,
}

impl Destinations {
    /// The next destination, or `None` after the last.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn next(&self) -> Result<Option<Destination>, PdfError> {
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Destinations::next",
        ))
    }
}

/// A page label range (ISO 32000-2:2020, 12.4.2).
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct LabelRange {
    /// The first page's number.
    pub first_number: u32,
    /// Text before the number.
    pub prefix: String,
    /// First page of the range.
    pub start: u32,
    /// The numbering style.
    pub style: LabelStyle,
}

/// A document's page label ranges.
#[derive(Clone, Debug)]
pub struct LabelRanges {
    /// Reference to the shared state.
    _shared: Arc<()>,
}

impl LabelRanges {
    /// The next range, or `None` after the last.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn next(&self) -> Result<Option<LabelRange>, PdfError> {
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "LabelRanges::next",
        ))
    }
}

/// A page label numbering style.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum LabelStyle {
    /// 1, 2, 3.
    #[default]
    Decimal,
    /// a, b, c.
    LowerLetters,
    /// i, ii, iii.
    LowerRoman,
    /// Prefix only.
    Prefix,
    /// A, B, C.
    UpperLetters,
    /// I, II, III.
    UpperRoman,
}

names!(LabelStyle {
    Decimal,
    LowerLetters,
    LowerRoman,
    Prefix,
    UpperLetters,
    UpperRoman
});

/// How pages are laid out when opened.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum PageLayout {
    /// One continuous column.
    OneColumn,
    /// One page at a time.
    #[default]
    SinglePage,
    /// Two continuous columns, odd pages left.
    TwoColumnLeft,
    /// Two continuous columns, odd pages right.
    TwoColumnRight,
    /// Two pages at a time, odd pages left.
    TwoPageLeft,
    /// Two pages at a time, odd pages right.
    TwoPageRight,
}

names!(PageLayout {
    OneColumn,
    SinglePage,
    TwoColumnLeft,
    TwoColumnRight,
    TwoPageLeft,
    TwoPageRight
});

/// The panel shown when opened.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum PageMode {
    /// Attachments.
    Attachments,
    /// Full screen.
    FullScreen,
    /// Layers.
    Layers,
    /// Bookmarks.
    Outline,
    /// None.
    #[default]
    Plain,
    /// Page thumbnails.
    Thumbnails,
}

names!(PageMode {
    Attachments,
    FullScreen,
    Layers,
    Outline,
    Plain,
    Thumbnails
});

/// A document-level script.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Script {
    /// The JavaScript.
    pub code: String,
    /// The name.
    pub name: String,
}

/// A document's scripts.
#[derive(Clone, Debug)]
pub struct Scripts {
    /// Reference to the shared state.
    _shared: Arc<()>,
}

impl Scripts {
    /// The next script, or `None` after the last.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`].
    pub fn next(&self) -> Result<Option<Script>, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Scripts::next"))
    }
}

/// Options for [`Bookmark::set_info`]; `None` leaves a property unchanged.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct SetBookmarkInfoOptions {
    /// Bold title.
    pub bold: Option<bool>,
    /// The title's [color](crate::drawing#colors).
    pub color: Option<String>,
    /// Italic title.
    pub italic: Option<bool>,
    /// Children shown.
    pub open: Option<bool>,
    /// Where it goes, a [target](crate::navigation#targets); empty removes it.
    pub target: Option<String>,
    /// The title.
    pub title: Option<String>,
}

/// Options for [`Document::set_destination`](crate::document::Document::set_destination).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct SetDestinationOptions {
    /// The name.
    pub name: String,
    /// Where it goes, a [target](crate::navigation#targets); empty removes it.
    pub target: String,
}

/// Options for [`Document::set_label_range`](crate::document::Document::set_label_range).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct SetLabelRangeOptions {
    /// `None`: 1.
    pub first_number: Option<u32>,
    /// Text before the number.
    pub prefix: String,
    /// First page of the range.
    pub start: u32,
    /// The numbering style.
    pub style: LabelStyle,
}

/// Options for [`Document::set_script`](crate::document::Document::set_script).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct SetScriptOptions {
    /// The JavaScript; empty removes it.
    pub code: String,
    /// The name.
    pub name: String,
}

/// Options for [`Document::set_viewer_settings`](crate::document::Document::set_viewer_settings); `None` leaves a
/// property unchanged.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct SetViewerSettingsOptions {
    /// How pages are laid out.
    pub layout: Option<PageLayout>,
    /// The panel shown.
    pub mode: Option<PageMode>,
    /// Opening page, layout and zoom, a [target](crate::navigation#targets).
    pub open_target: Option<String>,
    /// The viewer preferences turned on; the rest are turned off.
    pub preferences: Option<Vec<ViewerPreference>>,
}

/// A viewer preference (ISO 32000-2:2020, 12.2).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ViewerPreference {
    /// Center the window on the screen.
    CenterWindow,
    /// Show the document title, not the file name.
    DisplayDocTitle,
    /// Fit the window to the first page.
    FitWindow,
    /// Hide the menu bar.
    HideMenubar,
    /// Hide the toolbars.
    HideToolbar,
    /// Hide window controls.
    HideWindowUi,
    /// Read right to left.
    RightToLeft,
}

names!(ViewerPreference {
    CenterWindow,
    DisplayDocTitle,
    FitWindow,
    HideMenubar,
    HideToolbar,
    HideWindowUi,
    RightToLeft
});

/// How viewers open the document.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct ViewerSettings {
    /// How pages are laid out.
    pub layout: PageLayout,
    /// The panel shown.
    pub mode: PageMode,
    /// Opening page, layout and zoom, a [target](crate::navigation#targets).
    pub open_target: String,
    /// Viewer preferences turned on.
    pub preferences: Vec<ViewerPreference>,
}

/// Adds the bookmark `options` describe under `parent`, or at the top level, to the document of
/// `store` and `overlay`; `parent` of another document is [`ErrorCode::InvalidArgument`]
/// (ISO 32000-2:2020, 12.3.3).
///
/// # Errors
///
/// As [`outline::add`].
pub(crate) fn add_bookmark(
    (store, overlay): (&Arc<Store>, &Arc<Overlay>),
    parent: Option<&Bookmark>,
    options: &AddBookmarkOptions,
) -> Result<Bookmark, PdfError> {
    /// The operation.
    const ADD: &str = "Document::add_bookmark";
    overlay.ensure_open(ADD)?;
    if parent.is_some_and(|found| !Arc::ptr_eq(&found.overlay, overlay)) {
        return Err(PdfError::new(ErrorCode::InvalidArgument, ADD));
    }
    let id = outline::add(
        store.objects(ADD),
        overlay,
        parent.map(|found| found.id),
        options,
    )?;
    Ok(Bookmark {
        id,
        listing: None,
        overlay: Arc::clone(overlay),
        store: Arc::clone(store),
    })
}

/// The top-level bookmarks of the document of `store` and `overlay`, its outline read once
/// (ISO 32000-2:2020, 12.3.3).
///
/// # Errors
///
/// As [`outline::read`].
pub(crate) fn bookmarks(store: &Arc<Store>, overlay: &Arc<Overlay>) -> Result<Bookmarks, PdfError> {
    /// The operation.
    const BOOKMARKS: &str = "Document::bookmarks";
    overlay.ensure_open(BOOKMARKS)?;
    let outline = store.looked_up(BOOKMARKS, |objects| outline::read(objects, overlay))?;
    Ok(Bookmarks {
        next: Arc::new(Mutex::new(outline.first(None))),
        outline: Arc::new(outline),
        overlay: Arc::clone(overlay),
        store: Arc::clone(store),
    })
}
