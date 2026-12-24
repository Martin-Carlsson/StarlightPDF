//! Annotations.

mod appearance;

use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use core::str;
use std::sync::{Mutex, PoisonError};

use appearance::{ICONS, appearance, arrow};

use crate::input::Source;
use crate::metadata::{iso_date, text, text_string};
use crate::names::names;
use crate::objects::ObjectId;
use crate::outline::{aim, target};
use crate::output::Sink;
use crate::overlay::{Dictionary, Object, Overlay};
use crate::page::append::opacity;
use crate::page::display::{Affine, SCALE, decimal, display, fixed, product, units};
use crate::page::path::data::{Segment, segments};
use crate::part::Pages;
use crate::store::{Objects, Store};
use crate::{ErrorCode, PdfError};

/// The operation adding errors name.
const ADD: &str = "Page::add_annotation";

/// Half a point in fixed point, for rounding.
const HALF: i128 = SCALE >> 1_u32;

/// A note's width and height (ISO 32000-2:2020, 12.5.6.4).
const NOTE: i128 = 20 * SCALE;

/// A popup's width and height (ISO 32000-2:2020, 12.5.6.14).
const POPUP: [i128; 2] = [200 * SCALE, 120 * SCALE];

/// The operation setting errors name.
const SET: &str = "Annotation::set_info";

/// An entry damaged or in a cycle.
const UNREAD: &str = "annotation entry unreadable";

/// Options for [`Page::add_annotation`](crate::page::Page::add_annotation).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct AddAnnotationOptions {
    /// The author.
    pub author: String,
    /// A [color](crate::drawing#colors), a redaction mark's interior colour: `#rgb`, `#rrggbb` or
    /// `device-cmyk()`; empty for yellow on a highlight or note, none on a link or redaction mark,
    /// else red.
    pub color: String,
    /// The note or text.
    pub contents: String,
    /// The height.
    pub height: f64,
    /// A note's icon: `Comment`, `Help`, `Insert`, `Key`, `NewParagraph`, `Note` (empty) or
    /// `Paragraph` (ISO 32000-2:2020, 12.5.6.4).
    pub icon: String,
    /// The kind.
    pub kind: AnnotationKind,
    /// At a line's or polyline's end point.
    pub line_ending: LineEnding,
    /// File name of attached data.
    pub name: String,
    /// The opacity, 0 to 1; `None`: 1.
    pub opacity: Option<f64>,
    /// SVG path data of straight segments, `M`, `L`, `H`, `V` and `Z`, for a line (one segment),
    /// polyline, polygon or ink.
    pub path: String,
    /// Add a note's popup.
    pub popup: bool,
    /// Markup and redaction marks: eight numbers per quadrilateral (ISO 32000-2:2020, 12.5.6.10), in [page coordinates](crate::page#coordinates); empty for the rectangle.
    pub quads: Vec<f64>,
    /// A link's [target](crate::navigation#targets).
    pub target: String,
    /// The width.
    pub width: f64,
    /// The left edge.
    pub x: f64,
    /// The top edge.
    pub y: f64,
}

/// An annotation on a page; fails with [`ErrorCode::StaleHandle`] once its page no longer lists it.
#[derive(Clone, Debug)]
pub struct Annotation {
    /// Where the page's `Annots` lists it, shared by clones.
    key: Arc<Mutex<Key>>,
    /// The listing it came from, and its index there.
    listing: (Arc<Listing>, usize),
    /// The document's changes.
    overlay: Arc<Overlay>,
    /// The page object.
    page: ObjectId,
    /// The document's shared state.
    store: Arc<Store>,
}

impl Annotation {
    /// Removes the annotation and its popup from the page; a popup or a form field's widget,
    /// which its parent or field names, is [`ErrorCode::InvalidArgument`] (ISO 32000-2:2020,
    /// 12.5.6.14, 12.7.4.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn delete(&self, options: &DeleteAnnotationOptions) -> Result<(), PdfError> {
        /// The operation.
        const DELETE: &str = "Annotation::delete";
        let _: &DeleteAnnotationOptions = options;
        self.overlay.ensure_open(DELETE)?;
        let (mut page, mut annots, removed, subtype) = self.store.looked_up(DELETE, |objects| {
            let (page, mut annots, at) = self.listed(objects)?;
            let (removed, subtype) = self
                .overlay
                .direct(objects, annots.remove(at))
                .and_then(|found| {
                    let named = self.overlay.entry(objects, &found, b"Subtype")?;
                    Ok((found, named))
                })
                .map_err(|error| error.in_object(self.number()))?;
            Ok::<_, PdfError>((page, annots, removed, subtype))
        })?;
        if matches!(
            subtype,
            Object::Name(ref name) if matches!(kind(name), AnnotationKind::Popup | AnnotationKind::Widget)
        ) {
            return Err(PdfError::new(ErrorCode::InvalidArgument, DELETE));
        }
        if let Some(Object::Reference(popup)) = removed.get(b"Popup") {
            annots.retain(|item| !matches!(*item, Object::Reference(id) if id == popup));
        }
        page.set(b"Annots", Some(Object::Array(annots)));
        self.overlay.set(self.page, page, DELETE)
    }

    /// The annotation's properties; `name` is empty (ISO 32000-2:2020, 12.5.2, 12.5.6).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn info(&self) -> Result<AnnotationInfo, PdfError> {
        /// The operation.
        const INFO: &str = "Annotation::info";
        self.overlay.ensure_open(INFO)?;
        self.store.looked_up(INFO, |objects| {
            let (annotation, matrix) = self.read(objects)?;
            self.info_of(objects, &annotation, &matrix)
                .map_err(|error| error.in_object(self.number()))
        })
    }

    /// [`Self::info`] of `annotation`, on a page displayed through `matrix`; an entry read first
    /// here damaged or in a cycle, as [`tolerated`] reads it.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, a `Rect` not four numbers or, under strict, such an entry or a link to a page outside the page tree, [`ErrorCode::LimitExceeded`] past a limit or for coordinates that overflow, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
    fn info_of(
        &self,
        objects: Objects<'_>,
        annotation: &Object,
        matrix: &Affine,
    ) -> Result<AnnotationInfo, PdfError> {
        let overlay = &*self.overlay;
        let kind = kind_of(objects, overlay, annotation)?;
        let shape = shape(objects, overlay, annotation, kind, matrix)?;
        let written = |key: &[u8]| {
            let found = overlay
                .entry(objects, annotation, key)
                .map(|found| match found {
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
            tolerated(objects, found, String::new())
        };
        let author = if matches!(kind, AnnotationKind::Media | AnnotationKind::Widget) {
            String::new()
        } else {
            written(b"T")?
        };
        let target = if kind == AnnotationKind::Link {
            let listing = &self.listing.0;
            let index = Some((listing.kept, &listing.pages));
            let found = target((objects, &self.store), overlay, annotation, index);
            tolerated(objects, found, String::new())?
        } else {
            String::new()
        };
        let mut path = String::new();
        for run in &shape.runs {
            for (index, pair) in run.as_chunks::<2>().0.iter().enumerate() {
                let [x, y] = pair.map(decimal);
                if !path.is_empty() {
                    path.push(' ');
                }
                path.push_str(if index > 0 { "L " } else { "M " });
                path.push_str(&x);
                path.push(' ');
                path.push_str(&y);
            }
        }
        if kind == AnnotationKind::Polygon && !path.is_empty() {
            path.push_str(" Z");
        }
        let [x0, y0, x1, y1] = shape.rect;
        Ok(AnnotationInfo {
            author,
            color: shape.colour,
            contents: written(b"Contents")?,
            height: real(y1.saturating_sub(y0)),
            icon: String::from_utf8_lossy(&shape.icon).into_owned(),
            kind,
            line_ending: shape.ending,
            modified: iso_date(&written(b"M")?).unwrap_or_default(),
            name: String::new(),
            opacity: shape.opacity,
            path,
            popup: !matches!(
                tolerated(
                    objects,
                    overlay.entry(objects, annotation, b"Popup"),
                    Object::Null
                )?,
                Object::Null
            ),
            quads: shape.quads.into_iter().map(real).collect(),
            target,
            width: real(x1.saturating_sub(x0)),
            x: real(x0),
            y: real(y0),
        })
    }

    /// Where the page's `Annots` lists it.
    fn key(&self) -> Key {
        self.key
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The page, its `Annots` and where they list this, looked for first where the listing had
    /// it; [`ErrorCode::StaleHandle`] once they do not.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, a page not a dictionary or `Annots` not an array, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once the page no longer lists it or a part's source changed.
    fn listed(&self, objects: Objects<'_>) -> Result<(Object, Vec<Object>, usize), PdfError> {
        let page = page_dictionary(objects, &self.overlay, self.page)?;
        let annots = annots(objects, &self.overlay, &page)?;
        let key = self.key();
        let lists = |item: &Object| match key {
            Key::Direct(ref annotation) => same(item, annotation),
            Key::Indirect(id) => matches!(*item, Object::Reference(found) if found == id),
        };
        let hint = self.listing.1;
        let at = if annots.get(hint).is_some_and(lists) {
            Some(hint)
        } else {
            annots.iter().position(lists)
        };
        at.map(|found| (page, annots, found))
            .ok_or_else(|| PdfError::new(ErrorCode::StaleHandle, objects.operation()))
    }

    /// The object errors about the annotation name: its own, or its page's when written there.
    fn number(&self) -> u32 {
        match self.key() {
            Key::Direct(_) => self.page.number,
            Key::Indirect(id) => id.number,
        }
    }

    /// The annotation and its page's display matrix: as listed, the matrix computed once, while
    /// the document has not changed since, else read again (ISO 32000-2:2020, 12.5.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, a page not a dictionary or `Annots` not an array, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once the page no longer lists it or a part's source changed.
    fn read(&self, objects: Objects<'_>) -> Result<(Object, Affine), PdfError> {
        let overlay = &*self.overlay;
        let (listing, at) = (&self.listing.0, self.listing.1);
        let shown = |page: &Object| {
            display(objects, overlay, page)
                .map(|found| found.matrix)
                .map_err(|error| error.in_object(self.page.number))
        };
        if listing.kept != kept(objects, overlay) {
            let (page, annots, found) = self.listed(objects)?;
            let annotation = annots.into_iter().nth(found).unwrap_or(Object::Null);
            let direct = overlay
                .direct(objects, annotation)
                .map_err(|error| error.in_object(self.number()))?;
            return Ok((direct, shown(&page)?));
        }
        let item = listing.annots.get(at).cloned().unwrap_or(Object::Null);
        let annotation = overlay
            .direct(objects, item)
            .map_err(|error| error.in_object(self.number()))?;
        let kept = *listing
            .matrix
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let matrix = if let Some(found) = kept {
            found
        } else {
            let found = shown(&page_dictionary(objects, overlay, self.page)?)?;
            *listing
                .matrix
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(found);
            found
        };
        Ok((annotation, matrix))
    }

    /// Sets the annotation's properties, each as [`Page::add_annotation`](crate::page::Page::add_annotation)
    /// takes it; a new place maps the rectangle, quadrilaterals and path onto it from the top-left
    /// corner. A new colour, opacity or place of a kind added there redraws its appearance; a
    /// colour, opacity or size of another kind with an appearance is [`ErrorCode::Unsupported`]
    /// (ISO 32000-2:2020, 12.5.2, 12.5.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`] for a `javascript:` target, [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn set_info(&self, options: &SetAnnotationInfoOptions) -> Result<(), PdfError> {
        let overlay = &*self.overlay;
        overlay.ensure_open(SET)?;
        let (mut page, mut annots, at, mut annotation, look) =
            self.store.looked_up(SET, |objects| {
                let (page, annots, at) = self.listed(objects)?;
                let matrix = display(objects, overlay, &page)
                    .map_err(|error| error.in_object(self.page.number))?
                    .matrix;
                let item = annots.get(at).cloned().unwrap_or(Object::Null);
                let (annotation, look) = overlay
                    .direct(objects, item)
                    .and_then(|found| edited(objects, overlay, (found, &matrix), options))
                    .map_err(|error| error.in_object(self.number()))?;
                Ok::<_, PdfError>((page, annots, at, annotation, look))
            })?;
        let added = usize::from(look.is_some());
        // Paid first, so that a failure changes nothing.
        let _: u32 = overlay
            .next()
            .checked_add(u32::from(look.is_some()))
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, SET))?;
        overlay.room(added.saturating_add(1), SET)?;
        if let Some(stream) = look {
            let id = overlay.add(stream, SET)?;
            annotation.set(b"AP", Some(appearances(id)));
            annotation.set(b"AS", None);
        }
        let mut key = self.key.lock().unwrap_or_else(PoisonError::into_inner);
        match *key {
            Key::Direct(_) => {
                if let Some(slot) = annots.get_mut(at) {
                    slot.clone_from(&annotation);
                }
                page.set(b"Annots", Some(Object::Array(annots)));
                overlay.set(self.page, page, SET)?;
                *key = Key::Direct(annotation);
                drop(key);
                Ok(())
            }
            Key::Indirect(id) => overlay.set(id, annotation, SET),
        }
    }

    /// Writes the file, media, 3D model or rubber stamp image; nothing when there is none.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn write_to(&self, sink: &Sink, options: &WriteAnnotationOptions) -> Result<(), PdfError> {
        let _: &Sink = sink;
        let _: &WriteAnnotationOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Annotation::write_to",
        ))
    }
}

/// An annotation's properties.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AnnotationInfo {
    /// The author.
    pub author: String,
    /// A [color](crate::drawing#colors).
    pub color: String,
    /// The note or text.
    pub contents: String,
    /// The height.
    pub height: f64,
    /// A note's icon.
    pub icon: String,
    /// The kind.
    pub kind: AnnotationKind,
    /// At a line's or polyline's end point.
    pub line_ending: LineEnding,
    /// When it last changed, a [date](crate#dates).
    pub modified: String,
    /// File name of attached data.
    pub name: String,
    /// The opacity.
    pub opacity: f64,
    /// A line's, polyline's, polygon's or ink's SVG path data: `M x y L x y`, a polygon's closed by
    /// `Z`.
    pub path: String,
    /// Has a popup.
    pub popup: bool,
    /// Markup: eight numbers per quadrilateral (ISO 32000-2:2020, 12.5.6.10), in [page coordinates](crate::page#coordinates).
    pub quads: Vec<f64>,
    /// For a link, a [target](crate::navigation#targets).
    pub target: String,
    /// The width.
    pub width: f64,
    /// The left edge.
    pub x: f64,
    /// The top edge.
    pub y: f64,
}

/// The kind of an annotation.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum AnnotationKind {
    /// An ellipse.
    Ellipse,
    /// An attached file.
    FileAttachment,
    /// Text on the page.
    FreeText,
    /// A highlight.
    Highlight,
    /// Freehand ink.
    Ink,
    /// A line.
    Line,
    /// A link.
    Link,
    /// Sound and video.
    Media,
    /// A 3D model.
    Model3d,
    /// A sticky note.
    #[default]
    Note,
    /// Any other subtype; read only.
    Other,
    /// A polygon.
    Polygon,
    /// A polyline.
    Polyline,
    /// A popup (ISO 32000-2:2020, 12.5.6.14); read only, added through [`AddAnnotationOptions::popup`].
    Popup,
    /// A rectangle.
    Rectangle,
    /// A redaction mark.
    Redact,
    /// A rubber stamp (ISO 32000-2:2020, 12.5.6.12).
    RubberStamp,
    /// A squiggly underline.
    Squiggly,
    /// A strikeout.
    Strikeout,
    /// An underline.
    Underline,
    /// A form field's; read only.
    Widget,
}

names!(AnnotationKind {
    Ellipse,
    FileAttachment,
    FreeText,
    Highlight,
    Ink,
    Line,
    Link,
    Media,
    Model3d,
    Note,
    Other,
    Polygon,
    Polyline,
    Popup,
    Rectangle,
    Redact,
    RubberStamp,
    Squiggly,
    Strikeout,
    Underline,
    Widget
});

/// A page's annotations, as its `Annots` listed them when read; those not dictionaries are left
/// out (ISO 32000-2:2020, 12.5.2).
#[derive(Clone, Debug)]
pub struct Annotations {
    /// The listing.
    listing: Arc<Listing>,
    /// The index of the next, shared by clones.
    next: Arc<Mutex<usize>>,
    /// The document's changes.
    overlay: Arc<Overlay>,
    /// The page object.
    page: ObjectId,
    /// The document's shared state.
    store: Arc<Store>,
}

impl Annotations {
    /// The next annotation, or `None` after the last.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn next(&self) -> Result<Option<Annotation>, PdfError> {
        /// The operation.
        const NEXT: &str = "Annotations::next";
        self.overlay.ensure_open(NEXT)?;
        self.store.looked_up(NEXT, |objects| {
            loop {
                let at = {
                    let mut next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
                    let at = *next;
                    *next = at.saturating_add(1);
                    at
                };
                let Some(item) = self.listing.annots.get(at) else {
                    return Ok(None);
                };
                let key = match *item {
                    Object::Dictionary(_) => Key::Direct(item.clone()),
                    Object::Reference(id)
                        if matches!(
                            self.overlay
                                .resolve(objects, id)
                                .map_err(|error| error.in_object(id.number))?,
                            Object::Dictionary(_)
                        ) =>
                    {
                        Key::Indirect(id)
                    }
                    Object::Array(_)
                    | Object::Boolean(_)
                    | Object::Integer(_)
                    | Object::Name(_)
                    | Object::Null
                    | Object::Real(_)
                    | Object::Reference(_)
                    | Object::Stream(..)
                    | Object::String(_) => continue,
                };
                return Ok(Some(Annotation {
                    key: Arc::new(Mutex::new(key)),
                    listing: (Arc::clone(&self.listing), at),
                    overlay: Arc::clone(&self.overlay),
                    page: self.page,
                    store: Arc::clone(&self.store),
                }));
            }
        })
    }
}

/// Options for [`Annotation::delete`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct DeleteAnnotationOptions;

/// Options for [`Document::generate_appearances`](crate::document::Document::generate_appearances).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct GenerateAppearancesOptions {
    /// Only where none exists.
    pub missing_only: bool,
    /// `None`: all pages.
    pub pages: Option<Vec<u32>>,
}

/// Where a page's `Annots` lists an annotation.
#[derive(Clone, Debug)]
enum Key {
    /// Directly, as this dictionary.
    Direct(Object),
    /// By reference.
    Indirect(ObjectId),
}

/// How a line ends.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum LineEnding {
    /// A closed arrowhead.
    ClosedArrow,
    /// An open arrowhead.
    OpenArrow,
    /// No ending.
    #[default]
    Plain,
}

names!(LineEnding {
    ClosedArrow,
    OpenArrow,
    Plain
});

/// A page's `Annots` as read, what [`kept`] gave then, and its display matrix and page index once
/// computed.
#[derive(Debug)]
struct Listing {
    /// The items.
    annots: Vec<Object>,
    /// What [`kept`] gave when read.
    kept: Option<(u64, bool)>,
    /// The page's display matrix, once computed.
    matrix: Mutex<Option<Affine>>,
    /// The page index, once a link's target needs it.
    pages: Mutex<Option<Pages>>,
}

/// An annotation's rectangle, left, top, right and bottom, quadrilaterals and runs of points, in
/// page coordinates as displayed.
type Outlined = ([i128; 4], Vec<i128>, Vec<Vec<i128>>);

/// Options for [`Annotation::set_info`]; `None` leaves a property unchanged.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct SetAnnotationInfoOptions {
    /// The author; empty removes it.
    pub author: Option<String>,
    /// A [color](crate::drawing#colors); empty for the kind's default.
    pub color: Option<String>,
    /// The note or text; empty removes it.
    pub contents: Option<String>,
    /// The height.
    pub height: Option<f64>,
    /// The opacity, 0 to 1.
    pub opacity: Option<f64>,
    /// A link's [target](crate::navigation#targets).
    pub target: Option<String>,
    /// The width.
    pub width: Option<f64>,
    /// The left edge.
    pub x: Option<f64>,
    /// The top edge.
    pub y: Option<f64>,
}

/// What an annotation shows, in page coordinates as displayed.
#[derive(Debug)]
struct Shape {
    /// Its colour, CSS; empty for none.
    colour: String,
    /// At a line's end point.
    ending: LineEnding,
    /// A note's icon.
    icon: Vec<u8>,
    /// Its kind.
    kind: AnnotationKind,
    /// Its opacity.
    opacity: f64,
    /// Its quadrilaterals, eight numbers each.
    quads: Vec<i128>,
    /// Its rectangle: left, top, right, bottom.
    rect: [i128; 4],
    /// Its path's runs of x, y pairs.
    runs: Vec<Vec<i128>>,
}

/// Options for [`Annotation::write_to`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct WriteAnnotationOptions;

/// Adds to page `page` the annotation `options` describe, with its appearance and, for a note
/// with `popup`, its popup after it (ISO 32000-2:2020, 12.5); `data` must be `None`.
///
/// # Errors
///
/// [`ErrorCode::NotImplemented`] for a kind not added here or a `javascript:` target, [`ErrorCode::InvalidArgument`] for `data`, a property the kind does not take or one not valid, [`ErrorCode::Malformed`] for a damaged object, a page not a dictionary or `Annots` not an array, [`ErrorCode::LimitExceeded`] past a limit, for coordinates that overflow or once object numbers run out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
pub(crate) fn add(
    page: ObjectId,
    (store, overlay): (&Arc<Store>, &Arc<Overlay>),
    data: Option<&Source>,
    options: &AddAnnotationOptions,
) -> Result<Annotation, PdfError> {
    let too_large = || PdfError::new(ErrorCode::LimitExceeded, ADD);
    taken(options, data.is_some())?;
    let (place, quads, runs) = outlined(options)?;
    let objects = store.objects(ADD);
    let mut dictionary = page_dictionary(objects, overlay, page)?;
    let matrix = display(objects, overlay, &dictionary)?.matrix;
    let mut entries = described(
        objects,
        overlay,
        (page, &matrix),
        options,
        (place, &quads, &runs),
    )?;
    let look = if drawn(options.kind) {
        let made = Object::Dictionary(entries.clone());
        Some(drawing(objects, overlay, &made, options.kind, &matrix)?)
    } else {
        None
    };
    let popup = if options.popup {
        let [_, top, right, _] = place;
        let [width, height] = POPUP;
        let far = right.checked_add(width).ok_or_else(too_large)?;
        let low = top.checked_add(height).ok_or_else(too_large)?;
        let corners = [right, top, far, top, right, low, far, low];
        Some(bounds(
            &transformed(&matrix, &corners, false).ok_or_else(too_large)?,
        ))
    } else {
        None
    };
    let mut annots = annots(objects, overlay, &dictionary)?;
    let count = 1_u8
        .saturating_add(u8::from(look.is_some()))
        .saturating_add(u8::from(popup.is_some()));
    // Both numbers checked and the entries paid first, so that a failure adds nothing.
    let _: u32 = overlay
        .next()
        .checked_add(u32::from(count))
        .ok_or_else(too_large)?;
    overlay.room(usize::from(count).saturating_add(1), ADD)?;
    if let Some(stream) = look {
        let made = overlay.add(stream, ADD)?;
        entries.push((b"AP".to_vec(), appearances(made)));
    }
    let id = if let Some(shown) = popup {
        let note = overlay.add(Object::Null, ADD)?;
        let made = overlay.add(
            Object::Dictionary(vec![
                (b"Type".to_vec(), Object::Name(b"Annot".to_vec())),
                (b"Subtype".to_vec(), Object::Name(b"Popup".to_vec())),
                (b"Rect".to_vec(), array(&shown)),
                (b"Parent".to_vec(), Object::Reference(note)),
                (b"Open".to_vec(), Object::Boolean(false)),
                (b"P".to_vec(), Object::Reference(page)),
            ]),
            ADD,
        )?;
        entries.push((b"Popup".to_vec(), Object::Reference(made)));
        overlay.set(note, Object::Dictionary(entries), ADD)?;
        annots.extend([Object::Reference(note), Object::Reference(made)]);
        note
    } else {
        let made = overlay.add(Object::Dictionary(entries), ADD)?;
        annots.push(Object::Reference(made));
        made
    };
    let at = annots
        .iter()
        .rposition(|item| matches!(*item, Object::Reference(found) if found == id))
        .unwrap_or_default();
    dictionary.set(b"Annots", Some(Object::Array(annots.clone())));
    overlay.set(page, dictionary, ADD)?;
    let listing = Listing {
        annots,
        kept: kept(objects, overlay),
        matrix: Mutex::new(Some(matrix)),
        pages: Mutex::new(None),
    };
    Ok(Annotation {
        key: Arc::new(Mutex::new(Key::Indirect(id))),
        listing: (Arc::new(listing), at),
        overlay: Arc::clone(overlay),
        page,
        store: Arc::clone(store),
    })
}

/// The `Annots` of the page `dictionary`; none when missing (ISO 32000-2:2020, 7.7.3.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or `Annots` not an array, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
fn annots(
    objects: Objects<'_>,
    overlay: &Overlay,
    dictionary: &Object,
) -> Result<Vec<Object>, PdfError> {
    match overlay.entry(objects, dictionary, b"Annots")? {
        Object::Array(items) => Ok(items),
        Object::Null => Ok(Vec::new()),
        Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => Err(objects.malformed()),
    }
}

/// An `AP` dictionary of the normal appearance `id` (ISO 32000-2:2020, 12.5.5).
fn appearances(id: ObjectId) -> Object {
    Object::Dictionary(vec![(b"N".to_vec(), Object::Reference(id))])
}

/// The fixed-point `values` as an array of numbers.
fn array(values: &[i128]) -> Object {
    Object::Array(values.iter().map(|value| number(*value)).collect())
}

/// The least x and y and the greatest of the x, y pairs `points`.
fn bounds(points: &[i128]) -> [i128; 4] {
    let mut found = [i128::MAX, i128::MAX, i128::MIN, i128::MIN];
    for pair in points.as_chunks::<2>().0 {
        let [x, y] = *pair;
        let [left, bottom, right, top] = found;
        found = [left.min(x), bottom.min(y), right.max(x), top.max(y)];
    }
    found
}

/// The components, in fixed point, of the colour `text`: `#rgb`, `#rrggbb` or `device-cmyk()`
/// (CSS Color Module Level 5, 5.2 and 15.2).
pub(crate) fn colour(text: &str) -> Option<Vec<i128>> {
    if let Some(digits) = text.strip_prefix('#') {
        let bytes = digits.as_bytes();
        if !bytes.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        let pairs: Vec<[u8; 2]> = match bytes.len() {
            3 => bytes.iter().map(|&digit| [digit, digit]).collect(),
            6 => bytes.as_chunks::<2>().0.to_vec(),
            _ => return None,
        };
        return pairs
            .iter()
            .map(|pair| {
                let byte = u8::from_str_radix(str::from_utf8(pair).ok()?, 16).ok()?;
                i128::from(byte).checked_mul(SCALE)?.checked_div(255)
            })
            .collect();
    }
    let inner = text.strip_prefix("device-cmyk(")?.strip_suffix(')')?;
    let components = inner
        .split(|character: char| character == ',' || character.is_ascii_whitespace())
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (value, per) = part
                .strip_suffix('%')
                .map_or((part, 1), |found| (found, 100));
            Some(
                fixed(value.parse().ok()?)?
                    .checked_div(per)?
                    .clamp(0, SCALE),
            )
        })
        .collect::<Option<Vec<i128>>>()?;
    (components.len() == 4).then_some(components)
}

/// The colour of `components` in fixed point, gray, RGB or CMYK, as `#rrggbb` or
/// `device-cmyk()`; empty for any other count (ISO 32000-2:2020, 12.5.2).
pub(crate) fn css(components: &[i128]) -> String {
    let byte = |units: i128| {
        units
            .clamp(0, SCALE)
            .checked_mul(255)
            .and_then(|scaled| scaled.checked_add(HALF))
            .and_then(|scaled| scaled.checked_div(SCALE))
            .unwrap_or_default()
    };
    match *components {
        [gray] => {
            let level = byte(gray);
            format!("#{level:02x}{level:02x}{level:02x}")
        }
        [red, green, blue] => format!("#{:02x}{:02x}{:02x}", byte(red), byte(green), byte(blue)),
        [cyan, magenta, yellow, black] => {
            let [cyan_text, magenta_text, yellow_text, black_text] =
                [cyan, magenta, yellow, black].map(|value| decimal(value.clamp(0, SCALE)));
            format!("device-cmyk({cyan_text} {magenta_text} {yellow_text} {black_text})")
        }
        _ => String::new(),
    }
}

/// The colour of `kind` when none is given: none for a link or redaction mark.
const fn default_colour(kind: AnnotationKind) -> &'static str {
    match kind {
        AnnotationKind::Highlight | AnnotationKind::Note => "#ffff00",
        AnnotationKind::Link | AnnotationKind::Redact => "",
        AnnotationKind::Ellipse
        | AnnotationKind::FileAttachment
        | AnnotationKind::FreeText
        | AnnotationKind::Ink
        | AnnotationKind::Line
        | AnnotationKind::Media
        | AnnotationKind::Model3d
        | AnnotationKind::Other
        | AnnotationKind::Polygon
        | AnnotationKind::Polyline
        | AnnotationKind::Popup
        | AnnotationKind::Rectangle
        | AnnotationKind::RubberStamp
        | AnnotationKind::Squiggly
        | AnnotationKind::Strikeout
        | AnnotationKind::Underline
        | AnnotationKind::Widget => "#ff0000",
    }
}

/// The entries of the annotation `options` describe, at `place` with `quads` and `runs` on page
/// `page` displayed through `matrix`, without its appearance and popup (ISO 32000-2:2020, 12.5).
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a colour, icon, opacity or target not valid, [`ErrorCode::LimitExceeded`] for coordinates that overflow; for a target, as [`aim`].
fn described(
    objects: Objects<'_>,
    overlay: &Overlay,
    (page, matrix): (ObjectId, &Affine),
    options: &AddAnnotationOptions,
    (place, quads, runs): ([i128; 4], &[i128], &[Vec<i128>]),
) -> Result<Dictionary, PdfError> {
    let kind = options.kind;
    let invalid = || PdfError::new(ErrorCode::InvalidArgument, ADD);
    let user = |points: &[i128]| {
        transformed(matrix, points, false)
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, ADD))
    };
    let shown = opacity(options.opacity, ADD)?;
    let paint = if options.color.is_empty() {
        default_colour(kind)
    } else {
        &options.color
    };
    let [left, top, right, bottom] = place;
    let rect = user(&[left, top, right, top, left, bottom, right, bottom])?;
    let mut entries = vec![
        (b"Type".to_vec(), Object::Name(b"Annot".to_vec())),
        (
            b"Subtype".to_vec(),
            Object::Name(subtype(kind).unwrap_or_default().to_vec()),
        ),
        (b"Rect".to_vec(), array(&bounds(&rect))),
    ];
    if !options.quads.is_empty() || kind != AnnotationKind::Redact && !quads.is_empty() {
        entries.push((b"QuadPoints".to_vec(), array(&user(quads)?)));
    }
    let placed = runs
        .iter()
        .map(|run| user(run).map(|found| array(&found)))
        .collect::<Result<Vec<_>, _>>()?;
    let line = placed.first().cloned().unwrap_or(Object::Null);
    match kind {
        AnnotationKind::Ink => entries.push((b"InkList".to_vec(), Object::Array(placed))),
        AnnotationKind::Line => entries.push((b"L".to_vec(), line)),
        AnnotationKind::Polygon | AnnotationKind::Polyline => {
            entries.push((b"Vertices".to_vec(), line));
        }
        AnnotationKind::Ellipse
        | AnnotationKind::FileAttachment
        | AnnotationKind::FreeText
        | AnnotationKind::Highlight
        | AnnotationKind::Link
        | AnnotationKind::Media
        | AnnotationKind::Model3d
        | AnnotationKind::Note
        | AnnotationKind::Other
        | AnnotationKind::Popup
        | AnnotationKind::Rectangle
        | AnnotationKind::Redact
        | AnnotationKind::RubberStamp
        | AnnotationKind::Squiggly
        | AnnotationKind::Strikeout
        | AnnotationKind::Underline
        | AnnotationKind::Widget => {}
    }
    if !paint.is_empty() {
        let key: &[u8] = if kind == AnnotationKind::Redact {
            b"IC"
        } else {
            b"C"
        };
        entries.push((key.to_vec(), array(&colour(paint).ok_or_else(invalid)?)));
    }
    if shown < 1.0_f64 {
        entries.push((b"CA".to_vec(), Object::Real(shown)));
    }
    for (key, value) in [
        (b"T".as_slice(), &options.author),
        (b"Contents", &options.contents),
    ] {
        if !value.is_empty() {
            entries.push((key.to_vec(), Object::String(text_string(value))));
        }
    }
    if kind == AnnotationKind::Note {
        let icon = if options.icon.is_empty() {
            "Note"
        } else {
            options.icon.as_str()
        };
        if ICONS.iter().all(|entry| entry.0 != icon) {
            return Err(invalid());
        }
        entries.push((b"Name".to_vec(), Object::Name(icon.as_bytes().to_vec())));
    }
    if options.line_ending != LineEnding::Plain {
        let ends = [b"None".as_slice(), options.line_ending.name().as_bytes()];
        let named = ends.iter().map(|end| Object::Name(end.to_vec())).collect();
        entries.push((b"LE".to_vec(), Object::Array(named)));
    }
    entries.extend(aim(objects, overlay, &options.target)?);
    if kind == AnnotationKind::Link && paint.is_empty() {
        entries.push((b"Border".to_vec(), unbordered()));
    }
    if kind != AnnotationKind::Redact {
        entries.push((b"F".to_vec(), Object::Integer(4)));
    }
    entries.push((b"P".to_vec(), Object::Reference(page)));
    Ok(entries)
}

/// The normal appearance of `annotation` of kind `kind`, on a page displayed through `matrix`
/// (ISO 32000-2:2020, 12.5.5).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] for coordinates that overflow; as [`shape`].
fn drawing(
    objects: Objects<'_>,
    overlay: &Overlay,
    annotation: &Object,
    kind: AnnotationKind,
    matrix: &Affine,
) -> Result<Object, PdfError> {
    let found = shape(objects, overlay, annotation, kind, matrix)?;
    let Some(rect) = numbers(objects, overlay, annotation.get(b"Rect"))?
        .and_then(|values| <[i128; 4]>::try_from(values).ok())
    else {
        return Err(objects.malformed());
    };
    appearance(&found, matrix, &rect)
        .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, objects.operation()))
}

/// Whether an annotation of `kind` added here has an appearance.
const fn drawn(kind: AnnotationKind) -> bool {
    !matches!(kind, AnnotationKind::Link | AnnotationKind::Redact) && subtype(kind).is_some()
}

/// `annotation`, on a page displayed through `matrix`, with the properties `options` give, and
/// its new appearance where drawn (ISO 32000-2:2020, 12.5.2, 12.5.5).
///
/// # Errors
///
/// [`ErrorCode::NotImplemented`] for a `javascript:` target, [`ErrorCode::InvalidArgument`] for a property the kind does not take or one not valid, [`ErrorCode::Unsupported`] for the colour, opacity or size of another kind with an appearance, [`ErrorCode::LimitExceeded`] for coordinates that overflow; reading, as [`shape`] and [`aim`].
fn edited(
    objects: Objects<'_>,
    overlay: &Overlay,
    (mut annotation, matrix): (Object, &Affine),
    options: &SetAnnotationInfoOptions,
) -> Result<(Object, Option<Object>), PdfError> {
    let invalid = || PdfError::new(ErrorCode::InvalidArgument, SET);
    let kind = kind_of(objects, overlay, &annotation)?;
    let added = kind != AnnotationKind::Redact && subtype(kind).is_some();
    let sized = options.width.is_some() || options.height.is_some();
    let moved = sized || options.x.is_some() || options.y.is_some();
    if kind == AnnotationKind::Link && options.target.as_deref().is_some_and(scripted) {
        return Err(PdfError::new(ErrorCode::NotImplemented, SET));
    }
    if options.target.is_some() && kind != AnnotationKind::Link
        || options.author.is_some()
            && matches!(kind, AnnotationKind::Media | AnnotationKind::Widget)
        || sized && kind == AnnotationKind::Note
    {
        return Err(invalid());
    }
    let held = !matches!(overlay.entry(objects, &annotation, b"AP")?, Object::Null);
    if !added && held && (options.color.is_some() || options.opacity.is_some() || sized) {
        return Err(PdfError::new(ErrorCode::Unsupported, SET));
    }
    let shown = options
        .opacity
        .map(|value| opacity(Some(value), SET))
        .transpose()?;
    for (key, given) in [
        (b"T".as_slice(), &options.author),
        (b"Contents", &options.contents),
    ] {
        if let Some(value) = given.as_deref() {
            let written = (!value.is_empty()).then(|| Object::String(text_string(value)));
            annotation.set(key, written);
        }
    }
    if let Some(given) = options.color.as_deref() {
        let paint = if given.is_empty() && added {
            default_colour(kind)
        } else {
            given
        };
        let components = if paint.is_empty() {
            None
        } else {
            Some(colour(paint).ok_or_else(invalid)?)
        };
        if kind == AnnotationKind::Link {
            let border = annotation.get(b"Border").unwrap_or(Object::Null);
            let bare = same(&border, &unbordered());
            if components.is_some() && bare
                || components.is_none() && matches!(border, Object::Null)
            {
                annotation.set(b"Border", components.is_none().then(unbordered));
            }
        }
        let key: &[u8] = if kind == AnnotationKind::Redact {
            b"IC"
        } else {
            b"C"
        };
        annotation.set(key, components.map(|found| array(&found)));
    }
    if let Some(value) = shown {
        annotation.set(b"CA", (value < 1.0_f64).then_some(Object::Real(value)));
    }
    if let Some(given) = options.target.as_deref() {
        let (key, value) = aim(objects, overlay, given)?.ok_or_else(invalid)?;
        annotation.set(b"Dest", None);
        annotation.set(b"A", None);
        annotation.set(&key, Some(value));
    }
    if moved {
        refitted(objects, overlay, (&mut annotation, kind, matrix), options)?;
    }
    let look = if drawn(kind) && (moved || options.color.is_some() || shown.is_some()) {
        Some(drawing(objects, overlay, &annotation, kind, matrix)?)
    } else {
        None
    };
    Ok((annotation, look))
}

/// The runs of points of the `InkList` of `annotation`, each array read once; none when one is
/// not an even count of numbers (ISO 32000-2:2020, 12.5.6.13).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
fn inked(
    objects: Objects<'_>,
    overlay: &Overlay,
    annotation: &Object,
) -> Result<Vec<Vec<i128>>, PdfError> {
    let Object::Array(items) = overlay.entry(objects, annotation, b"InkList")? else {
        return Ok(Vec::new());
    };
    let mut seen = BTreeSet::new();
    let mut runs = Vec::new();
    for item in items {
        let (value, id) = overlay.ended(objects, item)?;
        let once = id.is_none_or(|found| seen.insert(found.number));
        match numbers(objects, overlay, Some(value))? {
            Some(run) if once && !run.is_empty() && run.len().is_multiple_of(2) => runs.push(run),
            Some(_) | None => return Ok(Vec::new()),
        }
    }
    Ok(runs)
}

/// The document's changes and whether the store was rebuilt, under which a listing holds; none
/// through a view, which its source's changes make stale.
pub(crate) fn kept(objects: Objects<'_>, overlay: &Overlay) -> Option<(u64, bool)> {
    (!overlay.viewed()).then(|| (overlay.changes(), objects.rebuilt()))
}

/// The kind of the annotation subtype `subtype` (ISO 32000-2:2020, 12.5.6.1).
const fn kind(subtype: &[u8]) -> AnnotationKind {
    match subtype {
        b"3D" => AnnotationKind::Model3d,
        b"Circle" => AnnotationKind::Ellipse,
        b"FileAttachment" => AnnotationKind::FileAttachment,
        b"FreeText" => AnnotationKind::FreeText,
        b"Highlight" => AnnotationKind::Highlight,
        b"Ink" => AnnotationKind::Ink,
        b"Line" => AnnotationKind::Line,
        b"Link" => AnnotationKind::Link,
        b"Movie" | b"RichMedia" | b"Screen" | b"Sound" => AnnotationKind::Media,
        b"PolyLine" => AnnotationKind::Polyline,
        b"Polygon" => AnnotationKind::Polygon,
        b"Popup" => AnnotationKind::Popup,
        b"Redact" => AnnotationKind::Redact,
        b"Square" => AnnotationKind::Rectangle,
        b"Squiggly" => AnnotationKind::Squiggly,
        b"Stamp" => AnnotationKind::RubberStamp,
        b"StrikeOut" => AnnotationKind::Strikeout,
        b"Text" => AnnotationKind::Note,
        b"Underline" => AnnotationKind::Underline,
        b"Widget" => AnnotationKind::Widget,
        _ => AnnotationKind::Other,
    }
}

/// The kind of `annotation`, by its `Subtype`.
///
/// # Errors
///
/// As [`Overlay::entry`].
fn kind_of(
    objects: Objects<'_>,
    overlay: &Overlay,
    annotation: &Object,
) -> Result<AnnotationKind, PdfError> {
    Ok(
        if let Object::Name(subtype) = overlay.entry(objects, annotation, b"Subtype")? {
            kind(&subtype)
        } else {
            AnnotationKind::Other
        },
    )
}

/// The annotations page `page` lists in `Annots`, each read when taken (ISO 32000-2:2020,
/// 12.5.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, a page not a dictionary or `Annots` not an array, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
pub(crate) fn list(
    page: ObjectId,
    (store, overlay): (&Arc<Store>, &Arc<Overlay>),
) -> Result<Annotations, PdfError> {
    let (read, items) = store.looked_up("Page::annotations", |objects| {
        let read = kept(objects, overlay);
        page_dictionary(objects, overlay, page)
            .and_then(|dictionary| annots(objects, overlay, &dictionary))
            .map(|items| (read, items))
            .map_err(|error| error.in_object(page.number))
    })?;
    Ok(Annotations {
        listing: Arc::new(Listing {
            annots: items,
            kept: read,
            matrix: Mutex::new(None),
            pages: Mutex::new(None),
        }),
        next: Arc::new(Mutex::new(0)),
        overlay: Arc::clone(overlay),
        page,
        store: Arc::clone(store),
    })
}

/// `point` in displayed page coordinates mapped by `matrix` to default user space.
fn map(matrix: &Affine, point: [i128; 2]) -> Option<[i128; 2]> {
    let [ma, mb, mc, md, me, mf] = *matrix;
    let [x, y] = point;
    Some([
        product(ma, x)?
            .checked_add(product(mc, y)?)?
            .checked_add(me)?,
        product(mb, x)?
            .checked_add(product(md, y)?)?
            .checked_add(mf)?,
    ])
}

/// The fixed-point `units` as a PDF number: an integer when whole.
pub(crate) fn number(units: i128) -> Object {
    let text = decimal(units);
    text.parse().map_or_else(
        |_error| Object::Real(text.parse().unwrap_or_default()),
        Object::Integer,
    )
}

/// The numbers of the array `value` in fixed point; `None` when it is not an array of numbers.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
pub(crate) fn numbers(
    objects: Objects<'_>,
    overlay: &Overlay,
    value: Option<Object>,
) -> Result<Option<Vec<i128>>, PdfError> {
    let Object::Array(items) = overlay.direct(objects, value.unwrap_or(Object::Null))? else {
        return Ok(None);
    };
    let mut found = Vec::with_capacity(items.len());
    for item in items {
        let Some(number) = units(&overlay.direct(objects, item)?) else {
            return Ok(None);
        };
        found.push(number);
    }
    Ok(Some(found))
}

/// The rectangle, left, top, right and bottom, quadrilaterals and runs of points of the
/// annotation `options` describe, in page coordinates as displayed.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a rectangle, quadrilaterals or path not valid.
fn outlined(options: &AddAnnotationOptions) -> Result<Outlined, PdfError> {
    let kind = options.kind;
    let invalid = || PdfError::new(ErrorCode::InvalidArgument, ADD);
    let corner = || match [options.x, options.y].map(fixed) {
        [Some(x), Some(y)] => Ok((x, y)),
        _ => Err(invalid()),
    };
    if !options.path.is_empty() {
        let runs = runs_of(&options.path, kind).ok_or_else(invalid)?;
        let [left, top, right, bottom] =
            padded(bounds(&runs.concat()), padding(options.line_ending)).ok_or_else(invalid)?;
        let ending = runs
            .last()
            .and_then(|run| run.last_chunk::<4>())
            .map_or(Some(Vec::new()), |&[from_x, from_y, to_x, to_y]| {
                arrow(options.line_ending, [from_x, from_y], [to_x, to_y])
            })
            .ok_or_else(invalid)?;
        // An arrowhead longer than its segment reaches past the points' bounds.
        let place = if ending.is_empty() {
            [left, top, right, bottom]
        } else {
            let [near, high, far, low] = padded(bounds(&ending), HALF).ok_or_else(invalid)?;
            [
                left.min(near),
                top.min(high),
                right.max(far),
                bottom.max(low),
            ]
        };
        return Ok((place, Vec::new(), runs));
    }
    if kind == AnnotationKind::Note {
        let (x, y) = corner()?;
        let far = x.checked_add(NOTE).ok_or_else(invalid)?;
        let low = y.checked_add(NOTE).ok_or_else(invalid)?;
        return Ok(([x, y, far, low], Vec::new(), Vec::new()));
    }
    let quads = if options.quads.is_empty() {
        let (x, y) = corner()?;
        let [Some(width), Some(height)] = [options.width, options.height].map(fixed) else {
            return Err(invalid());
        };
        if width <= 0 || height <= 0 {
            return Err(invalid());
        }
        let right = x.checked_add(width).ok_or_else(invalid)?;
        let bottom = y.checked_add(height).ok_or_else(invalid)?;
        vec![x, y, right, y, x, bottom, right, bottom]
    } else {
        let found = options
            .quads
            .iter()
            .map(|value| fixed(*value))
            .collect::<Option<Vec<i128>>>()
            .ok_or_else(invalid)?;
        if !found.len().is_multiple_of(8) || !found.chunks(8).all(spread) {
            return Err(invalid());
        }
        found
    };
    let marked = matches!(
        kind,
        AnnotationKind::Highlight
            | AnnotationKind::Redact
            | AnnotationKind::Squiggly
            | AnnotationKind::Strikeout
            | AnnotationKind::Underline
    );
    let place = bounds(&quads);
    Ok((place, if marked { quads } else { Vec::new() }, Vec::new()))
}

/// The rectangle `rect`, left, top, right and bottom, grown by `by` on each side.
fn padded(rect: [i128; 4], by: i128) -> Option<[i128; 4]> {
    let [left, top, right, bottom] = rect;
    Some([
        left.checked_sub(by)?,
        top.checked_sub(by)?,
        right.checked_add(by)?,
        bottom.checked_add(by)?,
    ])
}

/// What a path's rectangle bounds beyond its points: half its stroke, or an arrowhead `ending`.
const fn padding(ending: LineEnding) -> i128 {
    match ending {
        LineEnding::ClosedArrow | LineEnding::OpenArrow => 5 * SCALE,
        LineEnding::Plain => HALF,
    }
}

/// The page object `page`, a dictionary.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or one not a dictionary, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
pub(crate) fn page_dictionary(
    objects: Objects<'_>,
    overlay: &Overlay,
    page: ObjectId,
) -> Result<Object, PdfError> {
    let found = overlay.resolve(objects, page)?;
    if matches!(found, Object::Dictionary(_)) {
        Ok(found)
    } else {
        Err(objects.malformed())
    }
}

/// The least x and y and the greatest of `annotation`'s `Rect` in displayed page coordinates, on a
/// page displayed through `matrix` (ISO 32000-2:2020, 12.5.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or a `Rect` not four numbers, [`ErrorCode::LimitExceeded`] past a limit or for coordinates that overflow, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
pub(crate) fn placed(
    objects: Objects<'_>,
    overlay: &Overlay,
    annotation: &Object,
    matrix: &Affine,
) -> Result<[i128; 4], PdfError> {
    let Some([left, bottom, right, top]) = numbers(objects, overlay, annotation.get(b"Rect"))?
        .and_then(|found| <[i128; 4]>::try_from(found).ok())
    else {
        return Err(objects.malformed());
    };
    let corners = [left, bottom, right, bottom, left, top, right, top];
    transformed(matrix, &corners, true)
        .map(|found| bounds(&found))
        .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, objects.operation()))
}

/// The fixed-point `units` as a float, from their shortest decimal.
pub(crate) fn real(units: i128) -> f64 {
    decimal(units).parse().unwrap_or_default()
}

/// Moves `annotation` of kind `kind`, on a page displayed through `matrix`, to the place `options`
/// give.
///
/// Its rectangle and points map from the old one onto it, a path's from its bounds onto it less
/// the padding unless only moved; entries damaged or in a cycle stay (ISO 32000-2:2020, 12.5.2,
/// 12.5.6).
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a place not valid, [`ErrorCode::LimitExceeded`] for coordinates that overflow; reading, as [`shape`].
fn refitted(
    objects: Objects<'_>,
    overlay: &Overlay,
    (annotation, kind, matrix): (&mut Object, AnnotationKind, &Affine),
    options: &SetAnnotationInfoOptions,
) -> Result<(), PdfError> {
    let invalid = || PdfError::new(ErrorCode::InvalidArgument, SET);
    let too_large = || PdfError::new(ErrorCode::LimitExceeded, SET);
    let shown = shape(objects, overlay, annotation, kind, matrix)?;
    let [left, top, right, bottom] = shown.rect;
    let place = |value: Option<f64>, old: i128| value.map_or(Some(old), fixed).ok_or_else(invalid);
    let (x, y) = (place(options.x, left)?, place(options.y, top)?);
    let width = place(options.width, right.saturating_sub(left))?;
    let height = place(options.height, bottom.saturating_sub(top))?;
    if options.width.is_some() && width <= 0 || options.height.is_some() && height <= 0 {
        return Err(invalid());
    }
    let rect = [
        x,
        y,
        x.checked_add(width).ok_or_else(invalid)?,
        y.checked_add(height).ok_or_else(invalid)?,
    ];
    // A path's points map from their bounds, its rectangle's from it; a move alone moves them.
    let sized = options.width.is_some() || options.height.is_some();
    let (from, to) = if shown.runs.is_empty() || !sized {
        (shown.rect, rect)
    } else {
        let inset = padding(shown.ending).checked_neg().ok_or_else(too_large)?;
        (
            bounds(&shown.runs.concat()),
            padded(rect, inset).ok_or_else(invalid)?,
        )
    };
    let [from_x, from_y, from_right, from_bottom] = from;
    let [to_x, to_y, to_right, to_bottom] = to;
    let scaled = |value: i128, (start, end): (i128, i128), (onto, past): (i128, i128)| {
        let offset = value.checked_sub(start)?;
        let across = end.checked_sub(start)?;
        let moved_by = if across == 0 {
            offset
        } else {
            offset
                .checked_mul(past.checked_sub(onto)?)?
                .checked_div(across)?
        };
        onto.checked_add(moved_by)
    };
    let fitted = |points: &[i128]| {
        let mut placed = transformed(matrix, points, true)?;
        for pair in placed.as_chunks_mut::<2>().0 {
            let [x_at, y_at] = *pair;
            *pair = [
                scaled(x_at, (from_x, from_right), (to_x, to_right))?,
                scaled(y_at, (from_y, from_bottom), (to_y, to_bottom))?,
            ];
        }
        transformed(matrix, &placed, false).map(|values| array(&values))
    };
    for key in [b"CL".as_slice(), b"L", b"QuadPoints", b"Vertices"] {
        let found = numbers(objects, overlay, annotation.get(key));
        if let Some(values) = tolerated(objects, found, None)?
            .filter(|values| !values.is_empty() && values.len().is_multiple_of(2))
        {
            annotation.set(key, Some(fitted(&values).ok_or_else(too_large)?));
        }
    }
    let runs = tolerated(objects, inked(objects, overlay, annotation), Vec::new())?;
    if !runs.is_empty() {
        let placed = runs
            .iter()
            .map(|run| fitted(run))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(too_large)?;
        annotation.set(b"InkList", Some(Object::Array(placed)));
    }
    let [x0, y0, x1, y1] = rect;
    let corners =
        transformed(matrix, &[x0, y0, x1, y0, x0, y1, x1, y1], false).ok_or_else(too_large)?;
    annotation.set(b"Rect", Some(array(&bounds(&corners))));
    Ok(())
}

/// The runs of points of the SVG path data `data` for kind `kind`; `None` unless straight.
///
/// A line takes one segment, a polyline a run of two points or more, a polygon of three or more,
/// which `Z` does not repeat, ink one or more runs of two or more (ISO 32000-2:2020, 12.5.6.7,
/// 12.5.6.9, 12.5.6.13).
fn runs_of(data: &str, kind: AnnotationKind) -> Option<Vec<Vec<i128>>> {
    let (found, curved) = segments(data)?;
    if curved {
        return None;
    }
    let mut runs: Vec<Vec<i128>> = Vec::new();
    for segment in found {
        match segment {
            Segment::Close => {
                let run = runs.last_mut()?;
                if kind != AnnotationKind::Polygon {
                    let first = run.first_chunk::<2>().copied()?;
                    run.extend(first);
                }
            }
            Segment::Curve(_) => return None,
            Segment::Line(point) => runs.last_mut()?.extend(point),
            Segment::Move(point) => runs.push(point.to_vec()),
        }
    }
    let least = if kind == AnnotationKind::Polygon {
        6
    } else {
        4
    };
    let fits = match kind {
        AnnotationKind::Ink => !runs.is_empty(),
        AnnotationKind::Line => runs.first().is_some_and(|run| run.len() == 4),
        AnnotationKind::Ellipse
        | AnnotationKind::FileAttachment
        | AnnotationKind::FreeText
        | AnnotationKind::Highlight
        | AnnotationKind::Link
        | AnnotationKind::Media
        | AnnotationKind::Model3d
        | AnnotationKind::Note
        | AnnotationKind::Other
        | AnnotationKind::Polygon
        | AnnotationKind::Polyline
        | AnnotationKind::Popup
        | AnnotationKind::Rectangle
        | AnnotationKind::Redact
        | AnnotationKind::RubberStamp
        | AnnotationKind::Squiggly
        | AnnotationKind::Strikeout
        | AnnotationKind::Underline
        | AnnotationKind::Widget => runs.len() == 1,
    };
    (fits && runs.iter().all(|run| run.len() >= least)).then_some(runs)
}

/// Whether the direct objects `first` and `second` are equal; streams never are.
pub(crate) fn same(first: &Object, second: &Object) -> bool {
    match *first {
        Object::Array(ref left) => matches!(*second, Object::Array(ref right)
            if left.len() == right.len() && left.iter().zip(right).all(|(one, other)| same(one, other))),
        Object::Boolean(left) => matches!(*second, Object::Boolean(right) if left == right),
        Object::Dictionary(ref left) => matches!(*second, Object::Dictionary(ref right)
            if left.len() == right.len()
                && left.iter().zip(right).all(|(one, other)| one.0 == other.0 && same(&one.1, &other.1))),
        Object::Integer(left) => matches!(*second, Object::Integer(right) if left == right),
        Object::Name(ref left) => matches!(*second, Object::Name(ref right) if left == right),
        Object::Null => matches!(*second, Object::Null),
        Object::Real(left) => {
            matches!(*second, Object::Real(right) if left.to_bits() == right.to_bits())
        }
        Object::Reference(left) => matches!(*second, Object::Reference(right) if left == right),
        Object::Stream(..) => false,
        Object::String(ref left) => matches!(*second, Object::String(ref right) if left == right),
    }
}

/// Whether the target `text` runs a script: a `javascript:` URI (ISO 32000-2:2020, 12.6.4.16).
fn scripted(text: &str) -> bool {
    text.split_once(':')
        .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("javascript"))
}

/// What `annotation` of kind `kind` shows, on a page displayed through `matrix`, in page
/// coordinates as displayed; quadrilaterals or a path not valid are none (ISO 32000-2:2020,
/// 12.5.2, 12.5.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or a `Rect` not four numbers, [`ErrorCode::LimitExceeded`] past a limit or for coordinates that overflow, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
fn shape(
    objects: Objects<'_>,
    overlay: &Overlay,
    annotation: &Object,
    kind: AnnotationKind,
    matrix: &Affine,
) -> Result<Shape, PdfError> {
    let read = |key: &[u8]| numbers(objects, overlay, annotation.get(key));
    let Some([left, bottom, right, top]) =
        read(b"Rect")?.and_then(|found| <[i128; 4]>::try_from(found).ok())
    else {
        return Err(objects.malformed());
    };
    let too_large = || PdfError::new(ErrorCode::LimitExceeded, objects.operation());
    let shown = |points: &[i128]| transformed(matrix, points, true).ok_or_else(too_large);
    let corners = [left, bottom, right, bottom, left, top, right, top];
    let quads = match read(b"QuadPoints")? {
        Some(found) if !found.is_empty() && found.len().is_multiple_of(8) => shown(&found)?,
        Some(_) | None => Vec::new(),
    };
    let even = |found: &Vec<i128>| !found.is_empty() && found.len().is_multiple_of(2);
    let tolerant = |key: &[u8]| tolerated(objects, read(key), None);
    let runs = if kind == AnnotationKind::Ink {
        tolerated(objects, inked(objects, overlay, annotation), Vec::new())?
    } else if kind == AnnotationKind::Line {
        tolerant(b"L")?
            .filter(|found| found.len() == 4)
            .into_iter()
            .collect()
    } else if matches!(kind, AnnotationKind::Polygon | AnnotationKind::Polyline) {
        tolerant(b"Vertices")?.filter(even).into_iter().collect()
    } else {
        Vec::new()
    };
    let colour = read(if kind == AnnotationKind::Redact {
        b"IC"
    } else {
        b"C"
    })?;
    let opacity = match overlay.entry(objects, annotation, b"CA")? {
        number @ (Object::Integer(_) | Object::Real(_)) => units(&number).map_or(1.0_f64, real),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Name(_)
        | Object::Null
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => 1.0_f64,
    };
    let named = |key: &[u8]| {
        tolerated(
            objects,
            overlay.entry(objects, annotation, key),
            Object::Null,
        )
    };
    let icon = if kind != AnnotationKind::Note {
        Vec::new()
    } else if let Object::Name(name) = named(b"Name")? {
        name
    } else {
        b"Note".to_vec()
    };
    let ending = if matches!(kind, AnnotationKind::Line | AnnotationKind::Polyline)
        && let Object::Array(names) = named(b"LE")?
        && let Some(last) = names.into_iter().nth(1)
        && let Object::Name(name) = tolerated(objects, overlay.direct(objects, last), Object::Null)?
    {
        match name.as_slice() {
            b"ClosedArrow" => LineEnding::ClosedArrow,
            b"OpenArrow" => LineEnding::OpenArrow,
            _ => LineEnding::Plain,
        }
    } else {
        LineEnding::Plain
    };
    Ok(Shape {
        colour: colour.map_or_default(|found| css(&found)),
        ending,
        icon,
        kind,
        opacity,
        quads,
        rect: bounds(&shown(&corners)?),
        runs: runs
            .iter()
            .map(|run| shown(run))
            .collect::<Result<_, _>>()?,
    })
}

/// Whether the quadrilateral `quad`, four points, has an area: they are not all on one line.
fn spread(quad: &[i128]) -> bool {
    let &[first, second, third, fourth] = quad.as_chunks::<2>().0 else {
        return false;
    };
    let crossed = |[ax, ay]: [i128; 2], [bx, by]: [i128; 2], [cx, cy]: [i128; 2]| {
        let along = bx.checked_sub(ax)?.checked_mul(cy.checked_sub(ay)?)?;
        along.checked_sub(by.checked_sub(ay)?.checked_mul(cx.checked_sub(ax)?)?)
    };
    [
        crossed(first, second, third),
        crossed(first, second, fourth),
        crossed(first, third, fourth),
    ]
    .iter()
    .any(|found| *found != Some(0))
}

/// The subtype of an annotation of `kind` added here; none for a kind not added here
/// (ISO 32000-2:2020, 12.5.6.1).
const fn subtype(kind: AnnotationKind) -> Option<&'static [u8]> {
    match kind {
        AnnotationKind::Ellipse => Some(b"Circle"),
        AnnotationKind::Highlight => Some(b"Highlight"),
        AnnotationKind::Ink => Some(b"Ink"),
        AnnotationKind::Line => Some(b"Line"),
        AnnotationKind::Link => Some(b"Link"),
        AnnotationKind::Note => Some(b"Text"),
        AnnotationKind::Polygon => Some(b"Polygon"),
        AnnotationKind::Polyline => Some(b"PolyLine"),
        AnnotationKind::Rectangle => Some(b"Square"),
        AnnotationKind::Redact => Some(b"Redact"),
        AnnotationKind::Squiggly => Some(b"Squiggly"),
        AnnotationKind::Strikeout => Some(b"StrikeOut"),
        AnnotationKind::Underline => Some(b"Underline"),
        AnnotationKind::FileAttachment
        | AnnotationKind::FreeText
        | AnnotationKind::Media
        | AnnotationKind::Model3d
        | AnnotationKind::Other
        | AnnotationKind::Popup
        | AnnotationKind::RubberStamp
        | AnnotationKind::Widget => None,
    }
}

/// Fails unless `options` hold only properties their kind takes.
///
/// # Errors
///
/// [`ErrorCode::NotImplemented`] for a kind not added here or a `javascript:` target, [`ErrorCode::InvalidArgument`] for `data`, a colour not valid, any other property or a link without target.
fn taken(options: &AddAnnotationOptions, data: bool) -> Result<(), PdfError> {
    let kind = options.kind;
    if subtype(kind).is_none() || kind == AnnotationKind::Link && scripted(&options.target) {
        return Err(PdfError::new(ErrorCode::NotImplemented, ADD));
    }
    let marked = matches!(
        kind,
        AnnotationKind::Highlight
            | AnnotationKind::Redact
            | AnnotationKind::Squiggly
            | AnnotationKind::Strikeout
            | AnnotationKind::Underline
    );
    let traced = matches!(
        kind,
        AnnotationKind::Ink
            | AnnotationKind::Line
            | AnnotationKind::Polygon
            | AnnotationKind::Polyline
    );
    let ended = matches!(kind, AnnotationKind::Line | AnnotationKind::Polyline);
    let given = |value: f64| fixed(value) != Some(0);
    let sized = given(options.width) || given(options.height);
    if data
        || !options.color.is_empty() && colour(&options.color).is_none()
        || !options.name.is_empty()
        || (!options.icon.is_empty() || options.popup) && kind != AnnotationKind::Note
        || options.target.is_empty() == (kind == AnnotationKind::Link)
        || options.path.is_empty() == traced
        || options.line_ending != LineEnding::Plain && !ended
        || !options.quads.is_empty() && !marked
        || (sized || given(options.x) || given(options.y)) && traced
        || sized && kind == AnnotationKind::Note
    {
        return Err(PdfError::new(ErrorCode::InvalidArgument, ADD));
    }
    Ok(())
}

/// What `found` read of an entry; for one damaged or in a cycle, `empty` and a deviation
/// (ISO 32000-2:2020, 7.3.10).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for such an entry under strict; `found`'s other errors.
fn tolerated<T>(objects: Objects<'_>, found: Result<T, PdfError>, empty: T) -> Result<T, PdfError> {
    match found {
        Err(error) if error.code() == ErrorCode::Malformed && objects.strict() => Err(error),
        Err(error)
            if matches!(
                error.code(),
                ErrorCode::LimitExceeded | ErrorCode::Malformed
            ) =>
        {
            objects.deviation("7.3.10", UNREAD, None, None)?;
            Ok(empty)
        }
        Ok(_) | Err(_) => found,
    }
}

/// The x, y pairs `points` mapped by `matrix`, or with `inverse` by its inverse.
fn transformed(matrix: &Affine, points: &[i128], inverse: bool) -> Option<Vec<i128>> {
    let mut found = Vec::with_capacity(points.len());
    for pair in points.as_chunks::<2>().0 {
        found.extend(if inverse {
            unmap(matrix, *pair)?
        } else {
            map(matrix, *pair)?
        });
    }
    Some(found)
}

/// A link's `Border` of no width (ISO 32000-2:2020, 12.5.2).
fn unbordered() -> Object {
    Object::Array(vec![Object::Integer(0); 3])
}

/// `point` in default user space mapped back by `matrix` to displayed page coordinates.
fn unmap(matrix: &Affine, point: [i128; 2]) -> Option<[i128; 2]> {
    let [ma, mb, mc, md, me, mf] = *matrix;
    let [x, y] = point;
    let (across, up) = (x.checked_sub(me)?, y.checked_sub(mf)?);
    let determinant = product(ma, md)?.checked_sub(product(mb, mc)?)?;
    let solve = |first: i128, second: i128| {
        first
            .checked_sub(second)?
            .checked_mul(SCALE)?
            .checked_div(determinant)
    };
    Some([
        solve(product(md, across)?, product(mc, up)?)?,
        solve(product(ma, up)?, product(mb, across)?)?,
    ])
}
