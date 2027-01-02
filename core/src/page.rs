//! Pages.
//!
//! # Coordinates
//!
//! Positions and sizes are in points on the page as displayed, origin top-left, y down;
//! [`Page::user_space_matrix`] maps them to user space. Page boundaries are in default user space
//! (ISO 32000-2:2020, 14.11.2).

pub(crate) mod append;
#[cfg(feature = "rendering")]
pub(crate) mod bidi;
mod boundary;
pub(crate) mod display;
mod image;
pub(crate) mod path;
mod scale;
pub(crate) mod stamp;
#[cfg(feature = "rendering")]
pub(crate) mod text;
pub(crate) mod tree;

use alloc::collections::BTreeMap;
use alloc::collections::btree_map::Entry;
use alloc::sync::Arc;

use crate::annotations::{self, AddAnnotationOptions, Annotation, Annotations};
use crate::drawing::{
    DrawBarcodeOptions, DrawChartOptions, DrawImageOptions, DrawPathOptions, DrawTextOptions,
    EditTextOptions,
};
use crate::extract::{Blocks, BlocksOptions, Tables, TablesOptions, TextOptions, TextSpans};
use crate::forms::{AddFieldOptions, Field};
use crate::images::Images;
use crate::input::Source;
use crate::layers::Layer;
use crate::limits::mapped;
use crate::names::names;
use crate::objects::ObjectId;
use crate::output::Sink;
use crate::overlay::{Object, Overlay};
use crate::progress::Progress;
#[cfg(feature = "rendering")]
use crate::render::{self, Subject};
use crate::rendering::{ExportVectorOptions, RenderOptions};
use crate::shapes::Shapes;
use crate::store::{Bounds, Descent, Held, Objects, Store};
use crate::syntax::{At, Located, Reader, Token, Value};
use crate::{ErrorCode, PdfError};

/// The least bytes of a node whose `Kids` and `Count` page lookups keep: a smaller one is read again
/// for little.
const KEPT_NODE: u32 = 0x400;

/// The media box of a page without one: US Letter, as viewers show it.
const LETTER: [f64; 4] = [0.0, 0.0, 612.0, 792.0];

/// The kids of a node page lookups keep no [`Ladders`] entry for: scanning them is bounded work,
/// so trees of ordinary fan-out keep nothing.
const UNLADDERED: usize = 64;

/// A page boundary (ISO 32000-2:2020, 14.11.2).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum Boundary {
    /// The art box: the meaningful content.
    Art,
    /// The bleed box: the clip region in production.
    Bleed,
    /// The crop box: the region displayed or printed.
    #[default]
    Crop,
    /// The media box: the physical medium.
    Media,
    /// The trim box: the finished page after trimming.
    Trim,
}

names!(Boundary {
    Art,
    Bleed,
    Crop,
    Media,
    Trim
});

/// Options for [`Page::boundary`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct BoundaryOptions {
    /// Which boundary.
    pub kind: Boundary,
}

/// Options for [`Page::delete`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct DeletePageOptions;

/// Whether the store was rebuilt when a page lookup began, the page tree root's id where
/// indirect, and where the lookup stopped in each `Kids` array.
type Kept = (bool, Option<ObjectId>, Descent);

/// The kids of a page tree node, read in order from a place.
enum Kids<'store> {
    /// Those of the root node written in the catalog, and the index of the next.
    Direct(Vec<Object>, usize),
    /// Those of a node the overlay holds, and the index of the next.
    Held(ObjectId, usize),
    /// Those of a node read in place: the node, its `Kids` array, a reader at the next and its
    /// index.
    Stored(At, At, Box<Reader<Located<'store>>>, usize),
}

impl<'store> Kids<'store> {
    /// The index of the next kid.
    const fn index(&self) -> usize {
        match *self {
            Self::Direct(_, at) | Self::Held(_, at) | Self::Stored(.., at) => at,
        }
    }

    /// The next kid, a reference; none after the last; anything else is malformed.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a kid not a reference or a damaged node, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    fn next(
        &mut self,
        objects: Objects<'store>,
        overlay: &Overlay,
    ) -> Result<Option<ObjectId>, PdfError> {
        let kid = match *self {
            Self::Direct(ref items, ref mut at) => {
                let found = items.get(*at).cloned();
                *at = at.saturating_add(1);
                found
            }
            Self::Held(id, ref mut at) => {
                let found = overlay.kid(objects, id, *at)?;
                *at = at.saturating_add(1);
                found
            }
            Self::Stored(_, _, ref mut reader, ref mut at) => {
                *at = at.saturating_add(1);
                return match reader.item()? {
                    Token::Reference(id) => Ok(Some(id)),
                    Token::ArrayEnd => Ok(None),
                    Token::ArrayStart
                    | Token::DictionaryEnd
                    | Token::DictionaryStart
                    | Token::Integer(_)
                    | Token::Keyword(_)
                    | Token::Name(_)
                    | Token::Real(_)
                    | Token::String(_) => Err(objects.malformed()),
                };
            }
        };
        match kid {
            Some(Object::Reference(id)) => Ok(Some(id)),
            None => Ok(None),
            Some(_) => Err(objects.malformed()),
        }
    }

    /// The node.
    const fn node(&self) -> Node {
        match *self {
            Self::Direct(..) => Node::Held(None),
            Self::Held(id, _) => Node::Held(Some(id.number)),
            Self::Stored(node, kids, ..) => Node::Stored(node, kids),
        }
    }

    /// The kids of node `id`, held by `overlay` or read in place from their start; `Kids` not
    /// read again where [`known_kids`] gives them.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a node not a dictionary, `Kids` not an array or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory.
    fn open(
        objects: Objects<'store>,
        overlay: &Overlay,
        id: ObjectId,
        known: Known<'_>,
    ) -> Result<Self, PdfError> {
        if overlay.holds(id.number) {
            return Ok(Self::Held(id, 0));
        }
        let node = objects.dictionary(Some(Value::Reference(id)))?;
        let kids = match known_kids(known, node) {
            Some(kids) => kids,
            None => match objects.get(node, b"Kids")? {
                // An array the overlay holds is read through it.
                Some(Value::Reference(array)) if overlay.holds(array.number) => {
                    return Ok(Self::Held(id, 0));
                }
                Some(Value::Reference(array)) => objects.resolve(array)?.array(),
                found => found.as_ref().and_then(Value::array),
            }
            .ok_or_else(|| objects.malformed())?,
        };
        Self::read(objects, node, kids)
    }

    /// Where the next kid is: its index, or its place in the source.
    fn place(&self) -> u64 {
        match *self {
            Self::Direct(_, at) | Self::Held(_, at) => u64::try_from(at).unwrap_or(u64::MAX),
            Self::Stored(_, _, ref reader, _) => reader.position(),
        }
    }

    /// The kids in the array at `kids` of the node at `node`, read in place from their start.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] where no array starts at `kids` or for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory.
    fn read(objects: Objects<'store>, node: At, kids: At) -> Result<Self, PdfError> {
        let mut reader = objects.reader(kids)?;
        if reader.token()? != Token::ArrayStart {
            return Err(objects.malformed());
        }
        Ok(Self::Stored(node, kids, Box::new(reader), 0))
    }

    /// The kids of `node`, of id `id`, from kid `index` on, at `place` as [`Self::place`] gives it
    /// and [`Self::window`] there `window`, read as a reader of all of them goes on; by `opened`,
    /// at their start, where it holds them.
    ///
    /// # Errors
    ///
    /// As [`Self::seek`].
    #[cfg(feature = "rendering")]
    fn resume(
        objects: Objects<'store>,
        (node, id): (Node, ObjectId),
        opened: Option<Self>,
        (index, place, window): (usize, u64, u64),
    ) -> Result<Self, PdfError> {
        let Node::Stored(at, kids) = node else {
            return Ok(Self::Held(id, index));
        };
        if let Some(Self::Stored(.., mut reader, _)) = opened
            && reader.window().0 == window
        {
            reader.seek(place);
            return Ok(Self::Stored(at, kids, reader, index));
        }
        let start = if kids.packed().is_some() {
            place
        } else {
            window
        };
        let mut reader = objects.reader(At::new(start, kids.packed()))?;
        if start != place {
            reader.prime()?;
            reader.seek(place);
        }
        Ok(Self::Stored(at, kids, Box::new(reader), index))
    }

    /// Goes on from kid `index`, at `place` as [`Self::place`] gives it.
    ///
    /// # Errors
    ///
    /// For kids read in place, as [`Objects::reader`]: [`ErrorCode::Malformed`] for a damaged object stream, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for one in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory.
    fn seek(
        &mut self,
        objects: Objects<'store>,
        (index, place): (usize, u64),
    ) -> Result<(), PdfError> {
        match *self {
            Self::Direct(_, ref mut at) | Self::Held(_, ref mut at) => *at = index,
            Self::Stored(_, kids, ref mut reader, ref mut at) => {
                **reader = objects.reader(At::new(place, kids.packed()))?;
                *at = index;
            }
        }
        Ok(())
    }

    /// Where the bytes of the source held at the next kid start; its place where none are.
    #[cfg(feature = "rendering")]
    fn window(&self) -> u64 {
        match *self {
            Self::Direct(..) | Self::Held(..) => self.place(),
            Self::Stored(_, _, ref reader, _) => match reader.window() {
                (_, 0) => reader.position(),
                (start, _) => start,
            },
        }
    }
}

/// A node a lookup read, and the ladders page lookups keep, where any.
type Known<'kept> = (Option<Node>, Option<&'kept Ladders>);

/// What page lookups keep so that each reads few kids again (ISO 32000-2:2020, 7.7.3.2).
///
/// Per node, for each kid past the first [`UNLADDERED`] to the furthest read, where it is, from
/// where [`Node::start`] gives, and the pages of the kids before it; per node below the root of
/// [`KEPT_NODE`] bytes read in place, its `Kids` and `Count`; their bytes taken from the memory
/// budget.
#[derive(Debug)]
pub(crate) struct Ladders {
    /// The ladders, by node.
    kept: BTreeMap<Node, Vec<(u32, u32)>>,
    /// The `Kids` arrays and `Count`s of large nodes.
    nodes: BTreeMap<At, (At, u64)>,
    /// The bytes of `kept` and `nodes`; after them, so given back once they are freed.
    taken: Held,
}

impl Ladders {
    /// Where to go on in `node`'s kids, `left` pages on: the last kid kept with no more pages
    /// before it, by place, those pages and its index.
    fn from(&self, node: Node, left: u64) -> Option<(u64, u64, usize)> {
        let steps = self.kept.get(&node)?;
        let index = steps
            .partition_point(|&(_, before)| u64::from(before) <= left)
            .checked_sub(1)?;
        let &(place, before) = steps.get(index)?;
        let start = node.start().saturating_add(u64::from(place));
        Some((start, u64::from(before), index.saturating_add(UNLADDERED)))
    }

    /// Keeps in `ladders`, made of `store`'s budget where none, that kid `index` of `node` is at
    /// `place` with `before` pages before it, where it is the next of its node to keep and both
    /// fit 32 bits.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where it does not fit.
    fn keep(
        (ladders, store): (&mut Option<Self>, &Arc<Store>),
        (node, index, place, before): (Node, usize, u64, u64),
        operation: &'static str,
    ) -> Result<(), PdfError> {
        let next = ladders
            .as_ref()
            .and_then(|kept| kept.kept.get(&node))
            .map_or(UNLADDERED, |steps| steps.len().saturating_add(UNLADDERED));
        if index == next
            && let (Ok(at), Ok(pages)) = (
                u32::try_from(place.saturating_sub(node.start())),
                u32::try_from(before),
            )
        {
            let ladder = Self::made((ladders, store), operation)?;
            let steps = match ladder.kept.entry(node) {
                Entry::Occupied(found) => found.into_mut(),
                Entry::Vacant(empty) => {
                    ladder
                        .taken
                        .take(mapped::<Node, Vec<(u32, u32)>>(1), operation)?;
                    empty.insert(Vec::new())
                }
            };
            ladder.taken.reserve(steps, 1, operation)?;
            steps.push((at, pages));
        }
        Ok(())
    }

    /// Keeps in `ladders`, as [`Self::keep`], the `Kids` array and `Count` of the node at `node`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where they do not fit.
    fn keep_node(
        ladders: (&mut Option<Self>, &Arc<Store>),
        (node, kids, count): (At, At, u64),
        operation: &'static str,
    ) -> Result<(), PdfError> {
        let ladder = Self::made(ladders, operation)?;
        ladder.taken.take(mapped::<At, (At, u64)>(1), operation)?;
        let _none = ladder.nodes.insert(node, (kids, count));
        Ok(())
    }

    /// `ladders`, made of `store`'s budget where none.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn made<'kept>(
        (ladders, store): (&'kept mut Option<Self>, &Arc<Store>),
        operation: &'static str,
    ) -> Result<&'kept mut Self, PdfError> {
        Ok(match *ladders {
            Some(ref mut found) => found,
            None => ladders.insert(Self {
                kept: BTreeMap::new(),
                nodes: BTreeMap::new(),
                taken: store.hold(0, operation)?,
            }),
        })
    }

    /// The `Kids` array and `Count` of the node at `node`, where kept.
    fn node(&self, node: At) -> Option<(At, u64)> {
        self.nodes.get(&node).copied()
    }
}

/// An affine transform: x' = m11·x + m21·y + dx, y' = m12·x + m22·y + dy.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Matrix {
    /// Horizontal translation.
    pub dx: f64,
    /// Vertical translation.
    pub dy: f64,
    /// Scale of x into x'.
    pub m11: f64,
    /// Share of x in y'.
    pub m12: f64,
    /// Share of y in x'.
    pub m21: f64,
    /// Scale of y into y'.
    pub m22: f64,
}

/// A page tree node a lookup read: one the overlay holds, by number, none for the catalog's root
/// written there, or one read in place, by its `Kids` array.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Node {
    /// A node the overlay holds, by number; none for the root written in the catalog.
    Held(Option<u32>),
    /// A node read in place, and its `Kids` array.
    Stored(At, At),
}

impl Node {
    /// Where its kids' places count from: its `Kids` array's start where read in place, else 0.
    const fn start(self) -> u64 {
        match self {
            Self::Held(_) => 0,
            Self::Stored(_, kids) => kids.offset(),
        }
    }
}

/// A page; it follows the page when others move, and fails with [`ErrorCode::StaleHandle`] once deleted.
#[derive(Clone, Debug)]
pub struct Page {
    /// The page object.
    id: ObjectId,
    /// The document's changes.
    overlay: Arc<Overlay>,
    /// The document's shared state.
    store: Arc<Store>,
}

impl Page {
    /// Adds an annotation, with a normal appearance unless a link or redaction mark; `data` is the
    /// file, media, 3D model or rubber stamp image, which no kind added yet takes.
    ///
    /// Markup and redaction marks take `quads`, else the rectangle; a note its top-left corner,
    /// 20 by 20, `icon` and `popup`; a rectangle, ellipse or link the rectangle, a link a `target`;
    /// a line, polyline, polygon or ink `path`, a line or polyline `line_ending`. Each takes
    /// `author`, `contents`, `color` and `opacity`; any other property is
    /// [`ErrorCode::InvalidArgument`] (ISO 32000-2:2020, 12.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`] for free text, stamps, file attachments, media, 3D models and `javascript:` targets, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn add_annotation(
        &self,
        data: Option<&Source>,
        options: &AddAnnotationOptions,
    ) -> Result<Annotation, PdfError> {
        self.overlay.ensure_open("Page::add_annotation")?;
        annotations::add(self.id, (&self.store, &self.overlay), data, options)
    }

    /// Adds a form field with a widget on this page.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn add_field(&self, options: &AddFieldOptions) -> Result<Field, PdfError> {
        let _: &AddFieldOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Page::add_field"))
    }

    /// The annotations, links included.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn annotations(&self) -> Result<Annotations, PdfError> {
        self.overlay.ensure_open("Page::annotations")?;
        annotations::list(self.id, (&self.store, &self.overlay))
    }

    /// Characters, words, lines, paragraphs or columns, each with its Unicode text and its box, on
    /// every layer and in form `XObjects` where drawn (ISO 32000-2:2020, 8.10, 9.4.3, 9.10); all
    /// but characters in reading order.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::CapabilityMissing`] without rendering built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`] also past the work limit, [`ErrorCode::Malformed`] also for a warning under strict, [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`] for a Type 3 font's code without a width in `Widths` that are given, and under strict vertical writing and text that makes [`Page::render`] fail so.
    pub fn blocks(&self, options: &BlocksOptions) -> Result<Blocks, PdfError> {
        /// The operation.
        const BLOCKS: &str = "Page::blocks";
        self.overlay.ensure_open(BLOCKS)?;
        #[cfg(feature = "rendering")]
        {
            let mut held = self.store.hold(0, BLOCKS)?;
            let target = Subject {
                id: self.id,
                overlay: &self.overlay,
                store: &self.store,
            };
            let found = render::characters::list(&target, options.unit, &mut held)?;
            Ok(Blocks::new(found, held, Arc::clone(&self.overlay)))
        }
        #[cfg(not(feature = "rendering"))]
        {
            let _: &BlocksOptions = options;
            Err(PdfError::new(ErrorCode::CapabilityMissing, BLOCKS))
        }
    }

    /// A page boundary, in default user space: `MediaBox` and `CropBox` inherited, `CropBox`
    /// defaulting to the media box and the others to the crop box, each with corners normalized
    /// and clipped to the media box (ISO 32000-2:2020, 7.7.3.4, 7.9.5 and 14.11.2). A missing
    /// media box is US Letter, with a warning unless strict.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn boundary(&self, options: &BoundaryOptions) -> Result<Rect, PdfError> {
        /// The operation.
        const BOUNDARY: &str = "Page::boundary";
        self.overlay.ensure_open(BOUNDARY)?;
        let (_call, objects) = self.store.call(BOUNDARY);
        let number = self.id.number;
        let media = if let Some(found) = self.rectangle(objects, b"MediaBox", true)? {
            found
        } else {
            objects.deviation("7.7.3.3", "MediaBox missing", Some(number), None)?;
            LETTER
        };
        let crop = self
            .rectangle(objects, b"CropBox", true)?
            .map_or(media, |found| clip(found, media));
        let key: &[u8] = match options.kind {
            Boundary::Art => b"ArtBox",
            Boundary::Bleed => b"BleedBox",
            Boundary::Crop => return Ok(rect(crop)),
            Boundary::Media => return Ok(rect(media)),
            Boundary::Trim => b"TrimBox",
        };
        Ok(rect(
            self.rectangle(objects, key, false)?
                .map_or(crop, |found| clip(found, media)),
        ))
    }

    /// Deletes the page.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn delete(&self, options: &DeletePageOptions) -> Result<(), PdfError> {
        let _: &DeletePageOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Page::delete"))
    }

    /// The page as displayed.
    ///
    /// # Errors
    ///
    /// As [`Page::user_space_matrix`].
    fn displayed(&self, objects: Objects<'_>) -> Result<display::Display, PdfError> {
        let numbered = |error: PdfError| error.in_object(self.id.number);
        let dictionary = self.overlay.resolve(objects, self.id).map_err(numbered)?;
        if !matches!(dictionary, Object::Dictionary(_)) {
            return Err(numbered(objects.malformed()));
        }
        display::display(objects, &self.overlay, &dictionary).map_err(numbered)
    }

    /// Draws a barcode or QR code.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn draw_barcode(
        &self,
        layer: Option<&Layer>,
        options: &DrawBarcodeOptions,
    ) -> Result<(), PdfError> {
        let _: Option<&Layer> = layer;
        let _: &DrawBarcodeOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Page::draw_barcode",
        ))
    }

    /// Draws a chart.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn draw_chart(
        &self,
        layer: Option<&Layer>,
        options: &DrawChartOptions,
    ) -> Result<(), PdfError> {
        let _: Option<&Layer> = layer;
        let _: &DrawChartOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Page::draw_chart"))
    }

    /// Draws a JPEG, PNG or TIFF image with its top-left corner at `x`, `y`, at `width` × `height`
    /// points, one given keeping the ratio, none at 72 DPI, as its Exif or TIFF orientation shows
    /// it unless ignored; the file is read again at save (ISO 32000-2:2020, 8.9).
    ///
    /// A TIFF is uncompressed or in `PackBits`, LZW, Deflate, CCITT Group 3 or 4 or JPEG, in strips,
    /// bilevel, grey, palette, RGB or CMYK without extra samples; fax and JPEG strips are stored
    /// undecoded. `mask` and `layer` are not implemented; a `frame` the file has not is invalid.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`] for a forward-only `image`, [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn draw_image(
        &self,
        image: &Source,
        mask: Option<&Source>,
        layer: Option<&Layer>,
        options: &DrawImageOptions,
    ) -> Result<(), PdfError> {
        if mask.is_some() || layer.is_some() {
            return Err(PdfError::new(ErrorCode::NotImplemented, "Page::draw_image"));
        }
        image::draw(self, image, options)
    }

    /// Draws lines, shapes and curves, numbers at most 1,000,000 (ISO 32000-2:2020, 8.5).
    /// Gradients, `pattern` and `layer` are not implemented; over 64 `dash` lengths are invalid.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn draw_path(
        &self,
        layer: Option<&Layer>,
        options: &DrawPathOptions,
    ) -> Result<(), PdfError> {
        self.overlay.ensure_open("Page::draw_path")?;
        if layer.is_some() {
            return Err(PdfError::new(ErrorCode::NotImplemented, "Page::draw_path"));
        }
        path::draw(self, options)
    }

    /// Draws text, its lines starting and numbers at most 1,000,000, ordered by UAX #9, in fonts added
    /// with [`Document::add_font`](crate::document::Document::add_font), embedded and shaped
    /// (OpenType 1.9.1), or in standard ones, neither, in `WinAnsiEncoding` (ISO 32000-2:2020, 9.4,
    /// 9.6.2.2, 9.7). Vertical text, other fonts, gradients and `layer` are not implemented.
    ///
    /// A character no font has, or of a script that needs its own shaping engine, is
    /// [`ErrorCode::Unsupported`]; a damaged glyph [`ErrorCode::Malformed`]. A failure changes nothing.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::CapabilityMissing`] without rendering built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn draw_text(
        &self,
        layer: Option<&Layer>,
        options: &DrawTextOptions,
    ) -> Result<(), PdfError> {
        /// The operation.
        const DRAW: &str = "Page::draw_text";
        self.overlay.ensure_open(DRAW)?;
        #[cfg(feature = "rendering")]
        {
            if layer.is_some() {
                return Err(PdfError::new(ErrorCode::NotImplemented, DRAW));
            }
            text::draw(self, options)
        }
        #[cfg(not(feature = "rendering"))]
        {
            let _: Option<&Layer> = layer;
            let _: &DrawTextOptions = options;
            Err(PdfError::new(ErrorCode::CapabilityMissing, DRAW))
        }
    }

    /// Replaces or restyles the text whose characters' centers lie in a box, keeping its look and
    /// place in the content; a paragraph of several lines wraps again between its edges.
    ///
    /// An incremental save keeps the old words in the file's earlier bytes; only
    /// [redaction](crate::document::Document::apply_redactions) removes text for good.
    ///
    /// Vertical text is not implemented. A box holding no character, or a control character other
    /// than U+000A in `text`, is [`ErrorCode::InvalidArgument`]; a new character neither its font nor
    /// a fallback has, or of a script that needs its own shaping engine, text or a color that cannot
    /// be set again, a paragraph to wrap again two of whose lines share a baseline, and text on the
    /// page in a Type 3 font without `Widths`, [`ErrorCode::Unsupported`]. A failure changes nothing.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::CapabilityMissing`] without rendering built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn edit_text(&self, options: &EditTextOptions) -> Result<(), PdfError> {
        /// The operation.
        const EDIT: &str = "Page::edit_text";
        self.overlay.ensure_open(EDIT)?;
        #[cfg(feature = "rendering")]
        {
            let mut held = self.store.hold(0, EDIT)?;
            let target = Subject {
                id: self.id,
                overlay: &self.overlay,
                store: &self.store,
            };
            render::edit::apply(&target, options, &mut held)
        }
        #[cfg(not(feature = "rendering"))]
        {
            let _: &EditTextOptions = options;
            Err(PdfError::new(ErrorCode::CapabilityMissing, EDIT))
        }
    }

    /// Writes the page as SVG or PostScript.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::CapabilityMissing`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn export_vector(
        &self,
        sink: &Sink,
        progress: Option<&dyn Progress>,
        options: &ExportVectorOptions,
    ) -> Result<(), PdfError> {
        let _: &Sink = sink;
        let _: Option<&dyn Progress> = progress;
        let _: &ExportVectorOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Page::export_vector",
        ))
    }

    /// The page's object, for [`Document::object`](crate::document::Document::object).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::DocumentClosed`].
    pub fn id(&self) -> Result<ObjectId, PdfError> {
        self.overlay.ensure_open("Page::id")?;
        Ok(self.id)
    }

    /// The images drawn on the page.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn images(&self) -> Result<Images, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Page::images"))
    }

    /// The page's position.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn index(&self) -> Result<u32, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Page::index"))
    }

    /// The page label a viewer shows.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn label(&self) -> Result<String, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Page::label"))
    }

    /// The page object `id` of the document of `store` and `overlay`.
    pub(crate) fn new(id: ObjectId, store: &Arc<Store>, overlay: &Arc<Overlay>) -> Self {
        Self {
            id,
            overlay: Arc::clone(overlay),
            store: Arc::clone(store),
        }
    }

    /// The page object.
    pub(crate) const fn object(&self) -> ObjectId {
        self.id
    }

    /// The rectangle `key` of the page, `inherit`ed or its own, normalized (ISO 32000-2:2020,
    /// 7.7.3.4, 7.9.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a value not four numbers, a damaged object or page tree or, under strict, a page tree node its own ancestor, [`ErrorCode::LimitExceeded`] past a limit, under strict also for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
    fn rectangle(
        &self,
        objects: Objects<'_>,
        key: &[u8],
        inherit: bool,
    ) -> Result<Option<[f64; 4]>, PdfError> {
        let page = Object::Reference(self.id);
        let found = display::attribute(objects, &self.overlay, &page, key, inherit)?;
        if matches!(found, Object::Null) {
            return Ok(None);
        }
        held_rectangle(objects, &self.overlay, found)
            .map(Some)
            .map_err(|error| error.in_object(self.id.number))
    }

    /// Rasterizes the page with its annotations and fields, as displayed, on opaque white. Sides
    /// round to whole pixels, at least 1 and at most 65,536, in JPEG 65,535. What is damaged,
    /// missing or past a cap in the content, or an image in a coding not read, is left out with a
    /// warning. `progress` counts the image's rows, 0 of 0 while the page is prepared and its rows
    /// not yet known.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`] while the sink is in use, [`ErrorCode::Cancelled`], [`ErrorCode::CapabilityMissing`] without rendering built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`] also past the work limit, a size, 8 levels of supplied `CMap` files, or under strict a cap, [`ErrorCode::Malformed`] also for a warning under strict or a supplied `CMap` file that is none, [`ErrorCode::NotImplemented`] for CMYK, TIFF, HEIF and hidden layers, [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`] for a Type 3 font's code without a width in `Widths` that are given, and under strict an image in a coding not read and text in a simple font that is not embedded without `Widths` or a standard font's name, in a composite one that is not embedded or of a predefined `CMap` other than Identity not supplied, or of a glyph its fallback font lacks.
    pub fn render(
        &self,
        sink: &Sink,
        progress: Option<&dyn Progress>,
        options: &RenderOptions,
    ) -> Result<(), PdfError> {
        /// The operation.
        const RENDER: &str = "Page::render";
        let _in_use = sink.take(RENDER)?;
        let open = self.overlay.ensure_open(RENDER);
        #[cfg(feature = "rendering")]
        let result = open.and_then(|()| {
            render::page(
                &Subject {
                    id: self.id,
                    overlay: &self.overlay,
                    store: &self.store,
                },
                sink,
                progress,
                options,
            )
        });
        #[cfg(not(feature = "rendering"))]
        let result = {
            let _: Option<&dyn Progress> = progress;
            let _: &RenderOptions = options;
            open.and_then(|()| Err(PdfError::new(ErrorCode::CapabilityMissing, RENDER)))
        };
        sink.finish(result, RENDER)
    }

    /// Rotates clockwise by `degrees`, from [`Page::rotation`], writing the page's own `Rotate`
    /// (ISO 32000-2:2020, 7.7.3.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`] for `degrees` not a multiple of 90, [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn rotate_by(&self, options: &RotateByOptions) -> Result<(), PdfError> {
        /// The operation.
        const ROTATE_BY: &str = "Page::rotate_by";
        self.overlay.ensure_open(ROTATE_BY)?;
        if options.degrees.checked_rem(90_i32) != Some(0_i32) {
            return Err(PdfError::new(ErrorCode::InvalidArgument, ROTATE_BY));
        }
        // 0 to 270 plus an i32 never wraps.
        let turned = self
            .turned(ROTATE_BY)?
            .wrapping_add(i64::from(options.degrees))
            .wrapping_rem_euclid(360);
        self.write_rotation(turned, ROTATE_BY)
    }

    /// The rotation in degrees clockwise: `Rotate`, inherited, as 0, 90, 180 or 270
    /// (ISO 32000-2:2020, 7.7.3.3); a real multiple of 90 is that integer and one not a multiple
    /// of 90 is 0, each with a warning unless strict.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn rotation(&self) -> Result<u16, PdfError> {
        /// The operation.
        const ROTATION: &str = "Page::rotation";
        self.overlay.ensure_open(ROTATION)?;
        Ok(u16::try_from(self.turned(ROTATION)?).unwrap_or_default())
    }

    /// Scales the page, its boundaries, content and annotations about the origin of default user
    /// space; `Rotate` and `UserUnit` stay (ISO 32000-2:2020, 14.11.2). A failure changes nothing.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`] for a scale not above 0 or not finite or a result that cannot be written, [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn scale_by(&self, options: &ScaleByOptions) -> Result<(), PdfError> {
        scale::by(self, options.scale)
    }

    /// Sets a page boundary (crop, resize), in default user space, as the page's own. Another box
    /// is stored clipped to the media box; a media box set keeps the page's other boxes within it,
    /// removing one wholly outside, and a crop box inherited wholly outside gives way to it
    /// (ISO 32000-2:2020, 7.7.3.4, 14.11.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`] for a width or height not above 0, a number not finite or out of range, or a box other than the media box sharing no area with it, [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn set_boundary(&self, options: &SetBoundaryOptions) -> Result<(), PdfError> {
        self.overlay.ensure_open("Page::set_boundary")?;
        boundary::set(self, options)
    }

    /// Moves the page to `index`.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn set_index(&self, options: &SetIndexOptions) -> Result<(), PdfError> {
        let _: &SetIndexOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Page::set_index"))
    }

    /// Sets the page's own `Rotate` (ISO 32000-2:2020, 7.7.3.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`] for `degrees` not 0, 90, 180 or 270, [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn set_rotation(&self, options: &SetRotationOptions) -> Result<(), PdfError> {
        /// The operation.
        const SET_ROTATION: &str = "Page::set_rotation";
        self.overlay.ensure_open(SET_ROTATION)?;
        if !matches!(options.degrees, 0 | 90 | 180 | 270) {
            return Err(PdfError::new(ErrorCode::InvalidArgument, SET_ROTATION));
        }
        self.write_rotation(i64::from(options.degrees), SET_ROTATION)
    }

    /// Sets the transition shown when the page opens.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn set_transition(&self, options: &SetTransitionOptions) -> Result<(), PdfError> {
        let _: &SetTransitionOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Page::set_transition",
        ))
    }

    /// The vector graphics drawn on the page.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn shapes(&self) -> Result<Shapes, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Page::shapes"))
    }

    /// The size as displayed, in points: the crop box clipped to the media box, turned by `Rotate`,
    /// times `UserUnit` (ISO 32000-2:2020, 7.7.3.3, 14.11.2); 0 by 0 with the crop box wholly
    /// outside. Unless strict, a missing `MediaBox` is US Letter, a wrong `Rotate` is as in
    /// [`Page::rotation`] and a wrong `UserUnit` is 1, each with a warning.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`] also for a size out of range, [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn size(&self) -> Result<Size, PdfError> {
        /// The operation.
        const SIZE: &str = "Page::size";
        self.overlay.ensure_open(SIZE)?;
        let (_call, objects) = self.store.call(SIZE);
        let shown = self.displayed(objects)?;
        for message in shown.flaws() {
            objects.deviation("7.7.3.3", message, Some(self.id.number), None)?;
        }
        let points = |side: i128| {
            display::product(side, shown.unit)
                .map(|units| display::decimal(units).parse().unwrap_or_default())
                .ok_or_else(|| {
                    PdfError::new(ErrorCode::LimitExceeded, SIZE).in_object(self.id.number)
                })
        };
        let [width, height] = shown.visible;
        Ok(Size {
            height: points(height)?,
            width: points(width)?,
        })
    }

    /// Places `other` over or under this page.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::LossRefused`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn superimpose(&self, other: &Self, options: &SuperimposeOptions) -> Result<(), PdfError> {
        let _: &Self = other;
        let _: &SuperimposeOptions = options;
        Err(PdfError::new(
            ErrorCode::NotImplemented,
            "Page::superimpose",
        ))
    }

    /// The tables found, as rows and columns.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn tables(&self, options: &TablesOptions) -> Result<Tables, PdfError> {
        let _: &TablesOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Page::tables"))
    }

    /// The text as spans: each line [`Page::blocks`] gives in unit [`BlockUnit::Line`](crate::extract::BlockUnit::Line)
    /// cut where font, size, color or opacity changes, a U+0020 between two spans ending the
    /// earlier; line by line with `reading_order`, else by each span's first character in content
    /// order. The color is the fill's, or the stroke's for text only stroked (ISO 32000-2:2020,
    /// 9.3.6); the layer is not yet read.
    ///
    /// # Errors
    ///
    /// As [`Page::blocks`]: [`ErrorCode::BudgetExceeded`], [`ErrorCode::CapabilityMissing`] without rendering built in, [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`] also past the work limit, [`ErrorCode::Malformed`] also for a warning under strict, [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`] for a Type 3 font's code without a width in `Widths` that are given, and under strict vertical writing and text that makes [`Page::render`] fail so.
    pub fn text(&self, options: &TextOptions) -> Result<TextSpans, PdfError> {
        /// The operation.
        const TEXT: &str = "Page::text";
        self.overlay.ensure_open(TEXT)?;
        #[cfg(feature = "rendering")]
        {
            let mut held = self.store.hold(0, TEXT)?;
            let target = Subject {
                id: self.id,
                overlay: &self.overlay,
                store: &self.store,
            };
            let found = render::spans::list(&target, options.reading_order, &mut held)?;
            Ok(TextSpans::new(found, held, Arc::clone(&self.overlay)))
        }
        #[cfg(not(feature = "rendering"))]
        {
            let _: &TextOptions = options;
            Err(PdfError::new(ErrorCode::CapabilityMissing, TEXT))
        }
    }

    /// The transition shown when the page opens.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn transition(&self) -> Result<Transition, PdfError> {
        Err(PdfError::new(ErrorCode::NotImplemented, "Page::transition"))
    }

    /// As [`Page::rotation`], for `operation`.
    ///
    /// # Errors
    ///
    /// As [`Page::rotation`].
    fn turned(&self, operation: &'static str) -> Result<i64, PdfError> {
        let (_call, objects) = self.store.call(operation);
        let (degrees, wrong) =
            display::rotation(objects, &self.overlay, &Object::Reference(self.id))?;
        if wrong {
            objects.deviation("7.7.3.3", display::ROTATE, Some(self.id.number), None)?;
        }
        Ok(degrees)
    }

    /// Maps displayed coordinates to default user space, with rotation, crop offset and
    /// `UserUnit`; a `Rotate` not a multiple of 90 counts as 0 and a `UserUnit` not positive as 1
    /// (ISO 32000-2:2020, 7.7.3.3, 8.3.2.3, 14.11.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn user_space_matrix(&self) -> Result<Matrix, PdfError> {
        /// The operation.
        const USER_SPACE_MATRIX: &str = "Page::user_space_matrix";
        self.overlay.ensure_open(USER_SPACE_MATRIX)?;
        let (_call, objects) = self.store.call(USER_SPACE_MATRIX);
        let [m11, m12, m21, m22, dx, dy] = self
            .displayed(objects)?
            .matrix
            .map(|units| display::decimal(units).parse().unwrap_or_default());
        Ok(Matrix {
            dx,
            dy,
            m11,
            m12,
            m21,
            m22,
        })
    }

    /// Sets the page's own `Rotate` to `degrees`, even 0, so none is inherited.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged page object or one not a dictionary, [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::StaleHandle`].
    fn write_rotation(&self, degrees: i64, operation: &'static str) -> Result<(), PdfError> {
        let (_call, objects) = self.store.call(operation);
        let numbered = |error: PdfError| error.in_object(self.id.number);
        let mut dictionary = self.overlay.resolve(objects, self.id).map_err(numbered)?;
        if !matches!(dictionary, Object::Dictionary(_)) {
            return Err(numbered(objects.malformed()));
        }
        dictionary.set(b"Rotate", Some(Object::Integer(degrees)));
        self.overlay.set_aside(self.id, dictionary, operation)
    }
}

/// Where a lookup's descent by `Count` ended: at what it found, or where a `Count` showed wrong:
/// negative, missing or not an integer, or a node's `Kids` ran out first.
enum Reached<T> {
    /// A `Count` showed wrong.
    Doubt,
    /// What it found.
    Found(T),
}

/// A rectangle in default user space, y up.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Rect {
    /// The height.
    pub height: f64,
    /// The width.
    pub width: f64,
    /// The left edge.
    pub x: f64,
    /// The bottom edge.
    pub y: f64,
}

/// Options for [`Page::rotate_by`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct RotateByOptions {
    /// Clockwise; a multiple of 90.
    pub degrees: i32,
}

/// Options for [`Page::scale_by`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct ScaleByOptions {
    /// Greater than 0.
    pub scale: f64,
}

/// Options for [`Page::set_boundary`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct SetBoundaryOptions {
    /// The height.
    pub height: f64,
    /// Which boundary.
    pub kind: Boundary,
    /// The width.
    pub width: f64,
    /// The left edge.
    pub x: f64,
    /// The bottom edge.
    pub y: f64,
}

/// Options for [`Page::set_index`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct SetIndexOptions {
    /// The new position.
    pub index: u32,
}

/// Options for [`Page::set_rotation`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct SetRotationOptions {
    /// Clockwise: 0, 90, 180 or 270.
    pub degrees: u16,
}

/// Options for [`Page::set_transition`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct SetTransitionOptions {
    /// Seconds; `None`: 1.
    pub duration: Option<f64>,
    /// The effect.
    pub style: TransitionStyle,
}

/// A page's size in points.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Size {
    /// The height.
    pub height: f64,
    /// The width.
    pub width: f64,
}

/// Where a lookup through the overlay stopped in a node (ISO 32000-2:2020, 7.7.3.2).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Stop {
    /// The pages of the kids before the kid taken.
    before: u64,
    /// The kid's index in `Kids`.
    index: usize,
    /// The node.
    node: Node,
    /// Where the kid is, as [`Kids::place`] gives it.
    place: u64,
}

/// Options for [`Page::superimpose`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct SuperimposeOptions {
    /// Let `other`'s annotations and fields drop.
    pub allow_loss: bool,
    /// Scale of `other`; `None`: 1.
    pub scale: Option<f64>,
    /// Place `other` beneath this page's content.
    pub under: bool,
    /// Where `other`'s left edge goes.
    pub x: f64,
    /// Where `other`'s top edge goes.
    pub y: f64,
}

/// A page transition.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Transition {
    /// Seconds.
    pub duration: f64,
    /// The effect.
    pub style: TransitionStyle,
}

/// A transition effect (ISO 32000-2:2020, 12.4.4.1).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum TransitionStyle {
    /// Lines sweep across the page.
    Blinds,
    /// A rectangle grows or shrinks.
    Box,
    /// The new page slides over the old.
    Cover,
    /// The old page dissolves into the new.
    Dissolve,
    /// The new page fades in.
    Fade,
    /// Changes fly in or out.
    Fly,
    /// Squares sweep across the page.
    Glitter,
    /// The new page pushes the old away.
    Push,
    /// The new page replaces the old at once.
    #[default]
    Replace,
    /// Lines split across the page.
    Split,
    /// The old page slides away.
    Uncover,
    /// A line sweeps across the page.
    Wipe,
}

names!(TransitionStyle {
    Blinds,
    Box,
    Cover,
    Dissolve,
    Fade,
    Fly,
    Glitter,
    Push,
    Replace,
    Split,
    Uncover,
    Wipe
});

/// [`find`] by each kid's `Count`, keeping where it stopped unless `bounds` saw a deviation.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] past the last page, [`ErrorCode::Malformed`] for a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn by_count(
    objects: Objects<'_>,
    bounds: &Bounds,
    (store, overlay): (&Arc<Store>, &Arc<Overlay>),
    index: u32,
) -> Result<Page, PdfError> {
    let key = (overlay.tree_changes(), objects.rebuilt());
    let mut ladders = overlay.ladders(key.1);
    let found = if overlay.is_changed() {
        descend(objects, (store, overlay), &mut ladders, u64::from(index)).map(|(page, stops)| {
            // Not where reading recorded a deviation, as reading again records it again.
            if let Some(kept) = stops
                && bounds.warned.borrow().is_empty()
            {
                overlay.keep_descent(key.0, key.1, kept);
            }
            Page::new(page, store, overlay)
        })
    } else {
        find_stored(objects, (store, overlay), &mut ladders, index).map(|(page, kept)| {
            if let Some((rebuilt, root, descent)) = kept {
                objects.keep_descent(rebuilt, root, descent);
            }
            page
        })
    };
    if let Some(kept) = ladders
        && bounds.warned.borrow().is_empty()
    {
        overlay.keep_ladders(key, kept);
    }
    found
}

/// `rectangle`, normalized, reduced to its intersection with `media` (ISO 32000-2:2020, 14.11.2).
const fn clip(rectangle: [f64; 4], media: [f64; 4]) -> [f64; 4] {
    let [left, bottom, right, top] = rectangle;
    let [media_left, media_bottom, media_right, media_top] = media;
    let low_x = left.max(media_left);
    let low_y = bottom.max(media_bottom);
    [
        low_x,
        low_y,
        right.min(media_right).max(low_x),
        top.min(media_top).max(low_y),
    ]
}

/// The page at `index` through `overlay`, and where the descent stopped in each node, none where
/// a `Count` showed wrong; past the last page is [`ErrorCode::InvalidArgument`].
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] past the last page, [`ErrorCode::Malformed`] for a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn descend(
    objects: Objects<'_>,
    (store, overlay): (&Arc<Store>, &Overlay),
    ladders: &mut Option<Ladders>,
    index: u64,
) -> Result<(ObjectId, Option<Vec<Stop>>), PdfError> {
    match descend_once(objects, (store, overlay), ladders, index)? {
        Reached::Found((page, stops)) => Ok((page, Some(stops))),
        Reached::Doubt => doubted(objects, overlay, index).map(|page| (page, None)),
    }
}

/// The page at `index` through `overlay` and where it stopped in each node, by each kid's pages as
/// [`tree::taken`] takes them.
///
/// Kids before where the last lookup kept stopped, or the last `ladders` keep with no more pages
/// before them, are not read again while the page tree does not change, as they give what they gave
/// then. A node the overlay does not hold is read in place, one it holds an item of `Kids` at a
/// time, and of each kid only `Kids` and `Count` (ISO 32000-2:2020, 7.7.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or page tree, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn descend_once(
    objects: Objects<'_>,
    (store, overlay): (&Arc<Store>, &Overlay),
    ladders: &mut Option<Ladders>,
    index: u64,
) -> Result<Reached<(ObjectId, Vec<Stop>)>, PdfError> {
    let kept = overlay.descent(objects.rebuilt());
    let limit = overlay.walk_limit(objects)?;
    let mut link = overlay
        .catalog(objects)?
        .1
        .take(b"Pages")
        .unwrap_or(Object::Null);
    // The nodes descended through; the root, when direct, is not among them.
    let mut path = Vec::new();
    let mut stops: Vec<Stop> = Vec::new();
    let mut left = index;
    for depth in 0..objects.depth_limit() {
        let level = stops.len();
        let mut kids = match link {
            Object::Reference(named) => {
                let last_node = kept.get(level).map(|stop| stop.node);
                let id = if depth == 0 {
                    top(objects, overlay, named, last_node)?
                } else {
                    named
                };
                path.push(id);
                Kids::open(objects, overlay, id, (last_node, ladders.as_ref()))
                    .map_err(|error| error.in_object(id.number))?
            }
            Object::Dictionary(_) if depth == 0 => {
                let Object::Array(items) = overlay.entry(objects, &link, b"Kids")? else {
                    return Err(objects.malformed());
                };
                Kids::Direct(items, 0)
            }
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Stream(..)
            | Object::String(_) => return Err(objects.malformed()),
        };
        let node = kids.node();
        // A stop counts only its node's kids, so holds whichever path reached the node.
        let last = kept
            .get(level)
            .filter(|stop| stop.node == node)
            .map(|stop| (stop.place, stop.before, stop.index));
        let from = resume(ladders.as_ref(), (node, last), left);
        let mut before = if let Some((place, pages, at)) = from {
            kids.seek(objects, (at, place))?;
            left = left.saturating_sub(pages);
            pages
        } else {
            0
        };
        loop {
            let (place, at) = (kids.place(), kids.index());
            let numbered = |error: PdfError| match path.last() {
                Some(parent) => error.in_object(parent.number),
                None => error,
            };
            let Some(kid) = kids.next(objects, overlay).map_err(numbered)? else {
                return Ok(Reached::Doubt);
            };
            objects.within_walk(limit)?;
            let known = Some((&mut *ladders, store));
            let Some((branch, pages)) = tree::taken(objects, overlay, known, kid)? else {
                return Ok(Reached::Doubt);
            };
            Ladders::keep(
                (ladders, store),
                (node, at, place, before),
                objects.operation(),
            )?;
            let stop = Stop {
                before,
                index: at,
                node,
                place,
            };
            if !branch && left == 0 {
                stops.push(stop);
                return Ok(Reached::Found((kid, stops)));
            }
            if left < pages {
                if path.iter().any(|id| id.number == kid.number) {
                    return Err(objects.malformed().in_object(kid.number));
                }
                stops.push(stop);
                link = Object::Reference(kid);
                break;
            }
            left = left.saturating_sub(pages);
            before = before.saturating_add(pages);
        }
    }
    Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()))
}

/// `left` less `right`, both `width` digits, most significant first, modulo 10 to the `width`.
fn difference(left: &[u8], right: &[u8]) -> Vec<u8> {
    let mut borrow = 0_u8;
    let mut digits: Vec<u8> = left
        .iter()
        .rev()
        .zip(right.iter().rev())
        .map(|(&minuend, &subtrahend)| {
            let taken = subtrahend.saturating_add(borrow);
            borrow = u8::from(minuend < taken);
            minuend
                .saturating_add(borrow.saturating_mul(10))
                .saturating_sub(taken)
        })
        .collect();
    digits.reverse();
    digits
}

/// The page at `index` through `overlay` as [`tree::find`] finds it; past the last page is
/// [`ErrorCode::InvalidArgument`].
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] past the last page, [`ErrorCode::Malformed`] for a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn doubted(objects: Objects<'_>, overlay: &Overlay, index: u64) -> Result<ObjectId, PdfError> {
    tree::find(objects, overlay, index)?
        .ok_or_else(|| PdfError::new(ErrorCode::InvalidArgument, objects.operation()))
}

/// The page at `index` of the page tree (ISO 32000-2:2020, 7.7.3).
///
/// Found by descending through each kid's `Count`, else as [`tree::find`] finds it where one shows
/// wrong; where [`tree::wrong`] finds one wrong, as [`tree::walked`] finds it, recording a
/// deviation.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] past the last page, [`ErrorCode::Malformed`] for a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(crate) fn find(
    store: &Arc<Store>,
    overlay: &Arc<Overlay>,
    index: u32,
) -> Result<Page, PdfError> {
    // Object streams kept decoded while kids are read, the last in the store for later lookups:
    // each would be decoded again (7.5.7).
    let bounds = Bounds::lookups();
    let objects = store.objects("Document::page").unchecked().within(&bounds);
    let found = tree::settled(objects, || {
        looked_up(objects, &bounds, (store, overlay), index)
    });
    objects.keep_unpacked();
    found
}

/// [`find`] in the stored document's tree, and what it keeps, none where a `Count` showed wrong.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] past the last page, [`ErrorCode::Malformed`] for a damaged object or page tree or, under strict, a wrong `Count`, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory.
fn find_stored(
    objects: Objects<'_>,
    (store, overlay): (&Arc<Store>, &Arc<Overlay>),
    ladders: &mut Option<Ladders>,
    index: u32,
) -> Result<(Page, Option<Kept>), PdfError> {
    match find_stored_once(objects, (store, overlay), ladders, index)? {
        Reached::Found((page, kept)) => Ok((page, Some(kept))),
        Reached::Doubt => doubted(objects, overlay, u64::from(index))
            .map(|page| (Page::new(page, store, overlay), None)),
    }
}

/// [`find_stored`] by each kid's pages as [`tree::taken`] takes them (ISO 32000-2:2020, 7.7.3).
///
/// Kids before where the last lookup kept stopped, or the last `ladders` keep with no more pages
/// before them, are not read again while the store is not rebuilt, as they give what they gave
/// then.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or page tree, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory.
fn find_stored_once(
    objects: Objects<'_>,
    (store, overlay): (&Arc<Store>, &Arc<Overlay>),
    ladders: &mut Option<Ladders>,
    index: u32,
) -> Result<Reached<(Page, Kept)>, PdfError> {
    let ((rebuilt, kept_root, last), limit) = (objects.descent(), overlay.walk_limit(objects)?);
    // The root as the last lookup kept it: each would read the trailer and catalog again.
    let (root, mut dictionary) = if let Some(&(node, ..)) = last.first() {
        (kept_root, node)
    } else {
        stored_root(objects, overlay)?
    };
    // The nodes descended through, by id; the root, when direct, has none.
    let mut path: Vec<ObjectId> = root.into_iter().collect();
    let mut depth: u32 = 0;
    let mut left = u64::from(index);
    let mut descent = Descent::new();
    loop {
        if depth >= objects.depth_limit() {
            return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
        }
        let kept = usize::try_from(depth)
            .ok()
            .filter(|_| objects.rebuilt() == rebuilt)
            .and_then(|level| last.get(level))
            .copied();
        depth = depth.saturating_add(1);
        let last_node = kept.map(|stop| Node::Stored(stop.0, stop.1));
        let kids = match known_kids((last_node, ladders.as_ref()), dictionary) {
            Some(array) => array,
            None => objects
                .get(dictionary, b"Kids")?
                .as_ref()
                .and_then(Value::array)
                .ok_or_else(|| objects.malformed())?,
        };
        let stored = Node::Stored(dictionary, kids);
        let stopped = kept.filter(|stop| stop.0 == dictionary).map(|stop| {
            let at = usize::try_from(stop.4).unwrap_or(usize::MAX);
            (stop.2, u64::from(stop.3), at)
        });
        let from = resume(ladders.as_ref(), (stored, stopped), left);
        let (mut reader, mut before, mut at) = if let Some((place, pages, at)) = from {
            left = left.saturating_sub(pages);
            (objects.reader(At::new(place, kids.packed()))?, pages, at)
        } else {
            let mut reader = objects.reader(kids)?;
            drop(reader.token()?);
            (reader, 0, 0)
        };
        loop {
            let place = reader.position();
            Ladders::keep(
                (ladders, store),
                (stored, at, place, before),
                objects.operation(),
            )?;
            let kid = match reader.item()? {
                Token::Reference(kid) => kid,
                Token::ArrayEnd => return Ok(Reached::Doubt),
                Token::ArrayStart
                | Token::DictionaryEnd
                | Token::DictionaryStart
                | Token::Integer(_)
                | Token::Keyword(_)
                | Token::Name(_)
                | Token::Real(_)
                | Token::String(_) => {
                    return Err(path.last().map_or_else(
                        || objects.malformed(),
                        |node| objects.malformed().in_object(node.number),
                    ));
                }
            };
            objects.within_walk(limit)?;
            let numbered = |error: PdfError| error.in_object(kid.number);
            // The pages before, at most the index looked up, and the index, saturated.
            let stop = (dictionary, kids, place, saturated(before), saturated(at));
            let known = Some((&mut *ladders, store));
            let Some((branch, pages)) = tree::taken(objects, overlay, known, kid)? else {
                return Ok(Reached::Doubt);
            };
            if !branch && left == 0 {
                descent.push(stop);
                return Ok(Reached::Found((
                    Page::new(kid, store, overlay),
                    (rebuilt, root, descent),
                )));
            }
            if left < pages {
                if path.contains(&kid) {
                    return Err(numbered(objects.malformed()));
                }
                path.push(kid);
                descent.push(stop);
                dictionary = objects
                    .dictionary(Some(Value::Reference(kid)))
                    .map_err(numbered)?;
                break;
            }
            left = left.saturating_sub(pages);
            before = before.saturating_add(pages);
            at = at.saturating_add(1);
        }
    }
}

/// The digits of `text`, a shortest decimal, with `scale` fraction digits, as `width` digits
/// modulo 10 to the `width`, most significant first.
fn fixed(text: &str, scale: usize, width: usize) -> Vec<u8> {
    let magnitude = text.trim_start_matches('-');
    let (whole, fraction) = magnitude.split_once('.').unwrap_or((magnitude, ""));
    let mut digits = vec![0; width.saturating_sub(whole.len()).saturating_sub(scale)];
    digits.extend(
        whole
            .bytes()
            .chain(fraction.bytes())
            .map(|byte| byte.saturating_sub(b'0')),
    );
    digits.resize(width, 0);
    if text.starts_with('-') {
        difference(&vec![0; width], &digits)
    } else {
        digits
    }
}

/// The rectangle array `value`, its elements direct or indirect, through `overlay`, corners
/// normalized to `[left, bottom, right, top]` (ISO 32000-2:2020, 7.9.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for other than an array of four numbers or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn held_rectangle(
    objects: Objects<'_>,
    overlay: &Overlay,
    value: Object,
) -> Result<[f64; 4], PdfError> {
    let Object::Array(items) = value else {
        return Err(objects.malformed());
    };
    if items.len() != 4 {
        return Err(objects.malformed());
    }
    let mut numbers = [0.0_f64; 4];
    for (number, item) in numbers.iter_mut().zip(items) {
        *number = match overlay.direct(objects, item)? {
            Object::Integer(integer) => integer.to_string().parse().ok(),
            Object::Real(real) => Some(real),
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Name(_)
            | Object::Null
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => None,
        }
        .ok_or_else(|| objects.malformed())?;
    }
    let [x0, y0, x1, y1] = numbers;
    Ok([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)])
}

/// The `Kids` array of the node at `node`, where `known` gives it.
fn known_kids((read, ladders): Known<'_>, node: At) -> Option<At> {
    match read {
        Some(Node::Stored(at, kids)) if at == node => Some(kids),
        Some(_) | None => ladders?.node(node).map(|found| found.0),
    }
}

/// [`find`] with `objects`, which reads under `bounds`.
///
/// # Errors
///
/// As [`find`].
fn looked_up(
    objects: Objects<'_>,
    bounds: &Bounds,
    (store, overlay): (&Arc<Store>, &Arc<Overlay>),
    index: u32,
) -> Result<Page, PdfError> {
    if let Some(wrong) = tree::wrong(objects, overlay)? {
        return walked(objects, (store, overlay), index, wrong);
    }
    let page = by_count(objects, bounds, (store, overlay), index)?;
    // Unless it skipped a kid, which leaves the `Count`s above it wrong.
    tree::wrong(objects, overlay)?.map_or(Ok(page), |wrong| {
        walked(objects, (store, overlay), index, wrong)
    })
}

/// `[left, bottom, right, top]` as a [`Rect`].
fn rect(rectangle: [f64; 4]) -> Rect {
    let [left, bottom, right, top] = rectangle;
    Rect {
        height: span(top, bottom),
        width: span(right, left),
        x: left,
        y: bottom,
    }
}

/// Where a lookup `left` pages on goes on in `node`'s kids, by place, pages before and index:
/// the nearer of `last`, where the last lookup stopped there, unless before it, and where
/// `ladders` lead.
fn resume(
    ladders: Option<&Ladders>,
    (node, last): (Node, Option<(u64, u64, usize)>),
    left: u64,
) -> Option<(u64, u64, usize)> {
    last.filter(|&(_, before, _)| left >= before)
        .into_iter()
        .chain(ladders.and_then(|kept| kept.from(node, left)))
        .max_by_key(|&(_, before, _)| before)
}

/// `value`, or [`u32::MAX`] past it.
fn saturated(value: impl TryInto<u32>) -> u32 {
    value.try_into().unwrap_or(u32::MAX)
}

/// `high` less `low`, not above it, exact from their shortest decimals and then rounded once.
fn span(high: f64, low: f64) -> f64 {
    let (high_text, low_text) = (high.to_string(), low.to_string());
    let scale = |text: &str| {
        text.split_once('.')
            .map_or(0, |(_, fraction)| fraction.len())
    };
    let places = scale(&high_text).max(scale(&low_text));
    let width = high_text
        .len()
        .max(low_text.len())
        .saturating_add(places)
        .saturating_add(1);
    let digits = difference(
        &fixed(&high_text, places, width),
        &fixed(&low_text, places, width),
    );
    let point = width.saturating_sub(places);
    let mut text = String::with_capacity(width.saturating_add(1));
    for (at, &digit) in digits.iter().enumerate() {
        if at == point {
            text.push('.');
        }
        text.push(char::from(b'0'.saturating_add(digit)));
    }
    text.parse().unwrap_or_default()
}

/// The page tree root of the stored document, its id where indirect, read in place
/// (ISO 32000-2:2020, 7.7.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for no trailer nor catalog found, a catalog or root not a dictionary or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory.
fn stored_root(
    objects: Objects<'_>,
    overlay: &Overlay,
) -> Result<(Option<ObjectId>, At), PdfError> {
    let catalog = objects.dictionary(objects.root()?)?;
    let root = match objects.get(catalog, b"Pages")? {
        Some(Value::Reference(named)) => {
            Some(Value::Reference(tree::top(objects, overlay, named)?))
        }
        found => found,
    };
    Ok((
        root.as_ref().and_then(Value::reference),
        objects.dictionary(root)?,
    ))
}

/// [`tree::top`], a root read in place not read again where it is `last`, whose `Kids` the last
/// lookup read: with those it is no page.
///
/// # Errors
///
/// As [`tree::top`].
fn top(
    objects: Objects<'_>,
    overlay: &Overlay,
    named: ObjectId,
    last: Option<Node>,
) -> Result<ObjectId, PdfError> {
    if let Some(Node::Stored(node, _)) = last
        && !overlay.holds(named.number)
        && objects.dictionary(Some(Value::Reference(named))).ok() == Some(node)
    {
        return Ok(named);
    }
    tree::top(objects, overlay, named)
}

/// [`find`] once a walk found a wrong `Count` or skipped a kid: as [`tree::walked`] finds it
/// (ISO 32000-2:2020, 7.7.3.2).
///
/// Records again the deviation of `message`, at node or kid `number`, 0 for a root written in the
/// catalog.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] under strict, else for a damaged object or page tree, [`ErrorCode::InvalidArgument`] past the last page, [`ErrorCode::LimitExceeded`] past a limit or for a tree deeper than the depth limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn walked(
    objects: Objects<'_>,
    (store, overlay): (&Arc<Store>, &Arc<Overlay>),
    index: u32,
    (number, message): (u32, &'static str),
) -> Result<Page, PdfError> {
    objects.deviation("7.7.3.2", message, (number != 0).then_some(number), None)?;
    match tree::walked(objects, overlay, u64::from(index))? {
        tree::Walked::Found(cursor) => Ok(Page::new(cursor.page(), store, overlay)),
        tree::Walked::Past(_) => Err(PdfError::new(
            ErrorCode::InvalidArgument,
            objects.operation(),
        )),
    }
}
