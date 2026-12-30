//! Pages imposed on sheets, each a form `XObject` drawn in a cell (ISO 32000-2:2020, 7.7.3.3,
//! 8.10).
//!
//! Numbers are fixed point, [`SCALE`] units per point.

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use core::mem;

use crate::arrange::ImposeOptions;
use crate::joined::{Joined, Streams};
use crate::limits::{Charge, mapped};
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object, Overlay, Produce, Reading};
use crate::page::display::{
    Affine, Display, SCALE, cropped, decimal, display, fixed, nearest, product, streams,
};
use crate::part::{FANOUT, Leaves, Pages, Part, carried};
use crate::progress::Progress;
use crate::pull::Pull;
use crate::raster;
use crate::store::{Objects, Store};
use crate::stream::{self, as_stored, staged};
use crate::writer::size;
use crate::{ErrorCode, PdfError};

/// The operation errors name.
const OPERATION: &str = "Document::impose";

/// A page's content streams joined, read from its document as a form's data (ISO 32000-2:2020,
/// 7.8.2, 8.10).
#[derive(Debug)]
struct Content {
    /// The page's `Contents`, as written.
    contents: Object,
    /// The page's document, as when imposed.
    source: Arc<Overlay>,
    /// Its shared state: another document may read the form.
    store: Arc<Store>,
}

impl Produce for Content {
    // Pages may share content, which each form decodes again.
    fn charged(&self) -> bool {
        true
    }

    #[cfg(feature = "rendering")]
    fn held(&self) -> u64 {
        0
    }

    fn length(&self, asking: Objects<'_>) -> Result<u64, PdfError> {
        // Counted only when asked, so imposing decodes no content.
        let mut length = 0_u64;
        self.write(asking, &mut |bytes| {
            length = length.saturating_add(size(bytes.len()));
            Ok(())
        })?;
        Ok(length)
    }

    fn reader<'asking>(
        &self,
        asking: Objects<'asking>,
    ) -> Result<Box<dyn Pull + 'asking>, PdfError> {
        let from = self.store.objects(OPERATION).charged(asking);
        let read = Read {
            asking,
            items: streams(from, &self.source, Some(self.contents.clone()))?,
            source: Arc::clone(&self.source),
            store: Arc::clone(&self.store),
        };
        Ok(Box::new(Joined::starting(read, 0)))
    }

    fn write(
        &self,
        asking: Objects<'_>,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        raster::copy(&mut *self.reader(asking)?, out)
    }
}

/// Copies of objects that pages share, made once each, by the object's number and whether a
/// group, and what they take of the memory budget.
type Copies<'store> = (BTreeMap<(u32, bool), ObjectId>, Charge<'store>);

/// Cells on a sheet, in fixed point but the sheet's size as given.
#[derive(Debug)]
pub(crate) struct Grid {
    /// A cell's width and height.
    cell: [i128; 2],
    /// Cells across.
    columns: u32,
    /// Cells on a sheet.
    each: u64,
    /// Around the sheet and between cells.
    margin: i128,
    /// The sheet's width and height, as given.
    sheet: [f64; 2],
    /// The sheet's height.
    top: i128,
}

impl Grid {
    /// The top-left corner of cell `at`, left to right, then top to bottom.
    fn corner(&self, at: u64) -> Option<[i128; 2]> {
        let columns = u64::from(self.columns);
        let [width, height] = self.cell;
        let step =
            |index: u64, side: i128| i128::from(index).checked_mul(side.checked_add(self.margin)?);
        Some([
            self.margin
                .checked_add(step(at.checked_rem(columns)?, width)?)?,
            self.top
                .checked_sub(self.margin)?
                .checked_sub(step(at.checked_div(columns)?, height)?)?,
        ])
    }

    /// The cells `options` lay out, on a sheet of `size` unless they give one; `None` for 0
    /// columns or rows, a number negative or not finite, or a cell not above 0 across or down.
    pub(crate) fn new(options: &ImposeOptions, size: [f64; 2]) -> Option<Self> {
        let [width, height] = [
            options.sheet_width.unwrap_or(size[0]),
            options.sheet_height.unwrap_or(size[1]),
        ];
        let [Some(across), Some(down), Some(margin)] = [width, height, options.margin].map(fixed)
        else {
            return None;
        };
        let (columns, rows) = (options.columns.unwrap_or(2), options.rows.unwrap_or(1));
        let fit = |length: i128, cells: u32| {
            let many = i128::from(cells);
            length
                .checked_sub(margin.checked_mul(many.checked_add(1)?)?)?
                .checked_div(many)
                .filter(|cell| *cell > 0)
        };
        Some(Self {
            cell: [fit(across, columns)?, fit(down, rows)?],
            columns,
            each: u64::from(columns).checked_mul(u64::from(rows))?,
            margin: Some(margin).filter(|given| *given >= 0)?,
            sheet: [width, height],
            top: down,
        })
    }
}

/// A page's content streams, read joined from its document as another document reads them
/// (ISO 32000-2:2020, 7.3.10, 7.8.2).
struct Read<'asking> {
    /// The objects of the document reading.
    asking: Objects<'asking>,
    /// The streams.
    items: Vec<Object>,
    /// The page's document, as when imposed.
    source: Arc<Overlay>,
    /// Its shared state.
    store: Arc<Store>,
}

impl<'asking> Streams<'asking> for Read<'asking> {
    fn begun(&self, _at: u64, _opened: bool) {}

    fn ended(&self, _at: u64) {}

    fn listed(&self) -> &[Object] {
        &self.items
    }

    // Read from the page's document, decoded as the document reading decodes.
    fn open(&self, item: Object) -> Result<Option<Box<dyn Pull + 'asking>>, PdfError> {
        let from = self.store.objects(OPERATION).charged(self.asking);
        let Object::Stream(entries, data) = self.source.ended(from, item)?.0 else {
            return Ok(None);
        };
        let stored = match *data {
            Data::Stored(id) => {
                stream::stored_within(from, id, (from.input().clone(), self.asking.work()))?
                    .ok_or_else(|| from.malformed())?
                    .0
            }
            Data::Bytes(_) | Data::Produced(_) => as_stored(self.asking, &data)?,
        };
        let mut filters = stream::filters(from, &self.source, &entries)?;
        for parameters in &mut filters {
            if let Object::Dictionary(ref mut listed) = parameters.1 {
                for entry in listed {
                    entry.1 = self
                        .source
                        .direct(from, mem::replace(&mut entry.1, Object::Null))?;
                }
            }
        }
        Ok(Some(
            staged(self.asking, &self.source, stored, filters, None)?.0,
        ))
    }

    fn read(&self, read: Result<usize, PdfError>) -> Result<Option<usize>, PdfError> {
        read.map(Some)
    }
}

/// Page tree nodes over sheets numbered first, from `first`, then the nodes, per level, the
/// sheets' parents first, the root last, [`FANOUT`] kids each (ISO 32000-2:2020, 7.7.3.2).
struct Tree {
    /// The first number.
    first: u32,
    /// The sheets, then the nodes per level.
    levels: Vec<u32>,
}

impl Tree {
    /// A tree over `sheets` sheets numbered from `first`; `None` past the last object number.
    fn new(first: u32, sheets: u32) -> Option<Self> {
        let mut levels = vec![sheets];
        let mut below = sheets;
        loop {
            let nodes = below.div_ceil(FANOUT).max(1);
            levels.push(nodes);
            if nodes <= 1 {
                break;
            }
            below = nodes;
        }
        let _last: u32 = levels
            .iter()
            .try_fold(first, |sum, &count| sum.checked_add(count))?;
        Some(Self { first, levels })
    }

    /// The first number after the tree.
    fn next(&self) -> u32 {
        self.number(self.levels.len(), 0)
    }

    /// Node `index` of `level`, 1 the sheets' parents (ISO 32000-2:2020, 7.7.3.2).
    fn node(&self, level: usize, index: u32) -> Object {
        let below = self
            .levels
            .get(level.saturating_sub(1))
            .copied()
            .unwrap_or_default();
        let start = index.saturating_mul(FANOUT);
        let kids = (start..start.saturating_add(FANOUT).min(below))
            .map(|kid| reference(self.number(level.saturating_sub(1), kid)))
            .collect();
        let sheets = u64::from(self.levels.first().copied().unwrap_or_default());
        let span = u32::try_from(level)
            .ok()
            .and_then(|power| u64::from(FANOUT).checked_pow(power))
            .unwrap_or(u64::MAX);
        let low = u64::from(index).saturating_mul(span).min(sheets);
        let count = low.saturating_add(span).min(sheets).saturating_sub(low);
        let mut node = vec![
            (b"Type".to_vec(), Object::Name(b"Pages".to_vec())),
            (b"Kids".to_vec(), Object::Array(kids)),
            (
                b"Count".to_vec(),
                Object::Integer(i64::try_from(count).unwrap_or(i64::MAX)),
            ),
        ];
        if level.saturating_add(1) < self.levels.len() {
            node.push((b"Parent".to_vec(), self.parent(level, index)));
        }
        Object::Dictionary(node)
    }

    /// The number of `index` of `level`, 0 the sheets.
    fn number(&self, level: usize, index: u32) -> u32 {
        self.levels
            .get(..level)
            .unwrap_or_default()
            .iter()
            .fold(self.first, |sum, &count| sum.saturating_add(count))
            .saturating_add(index)
    }

    /// The parent of `index` of `level`, 0 the sheets.
    fn parent(&self, level: usize, index: u32) -> Object {
        reference(self.number(
            level.saturating_add(1),
            index.checked_div(FANOUT).unwrap_or_default(),
        ))
    }
}

/// A reference to a copy, made by `build` once per `holder` and whether a `group`, of a dictionary
/// that object `holder` holds and pages share, kept in `copies` (ISO 32000-2:2020, 7.3.10).
///
/// # Errors
///
/// What `build` fails with, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::LimitExceeded`] past the last object number.
fn copied(
    overlay: &Overlay,
    copies: &mut Copies<'_>,
    (holder, group): (ObjectId, bool),
    build: impl FnOnce() -> Result<Option<Object>, PdfError>,
) -> Result<Option<Object>, PdfError> {
    let key = (holder.number, group);
    if let Some(&made) = copies.0.get(&key) {
        return Ok(Some(Object::Reference(made)));
    }
    let Some(value) = build()? else {
        return Ok(None);
    };
    copies
        .1
        .take(mapped::<(u32, bool), ObjectId>(1), OPERATION)?;
    let made = overlay.add(value, OPERATION)?;
    let _new = copies.0.insert(key, made);
    Ok(Some(Object::Reference(made)))
}

/// The form `XObject` of `page` of the document of `objects` and `source`, added to `overlay`.
///
/// It is cut to the page's crop box, with its resources, its transparency group isolated and its
/// content streams joined (ISO 32000-2:2020, 7.7.3.3, 8.10, 11.4.7, 11.6.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged page, box, group or object, [`ErrorCode::LimitExceeded`] past a limit, out of work or past the last object number, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::StaleHandle`] once the document changed.
fn form(
    (objects, source, store): (Objects<'_>, &Arc<Overlay>, &Arc<Store>),
    (overlay, copies): (&Overlay, &mut Copies<'_>),
    page: &Object,
) -> Result<ObjectId, PdfError> {
    let bounds = cropped(objects, source, page, || Err(objects.malformed()))?;
    let real = |units: i128| Object::Real(decimal(units).parse().unwrap_or_default());
    let mut entries = vec![
        (b"Type".to_vec(), Object::Name(b"XObject".to_vec())),
        (b"Subtype".to_vec(), Object::Name(b"Form".to_vec())),
        (b"BBox".to_vec(), Object::Array(bounds.map(real).to_vec())),
    ];
    // A form without its own would use the sheet's (8.10.1).
    let resources = match nearest(objects, source, page, b"Resources", true)? {
        Some((written @ Object::Dictionary(_), _, Some(holder))) => {
            copied(overlay, copies, (holder, false), || Ok(Some(written)))?
        }
        Some((written, ..)) => Some(written),
        None => None,
    };
    entries.push((
        b"Resources".to_vec(),
        resources.unwrap_or_else(|| Object::Dictionary(Vec::new())),
    ));
    // A page group is isolated (11.4.7).
    let isolated = |found: Object| match found {
        mut group @ Object::Dictionary(_) => {
            group.set(b"I", Some(Object::Boolean(true)));
            Some(group)
        }
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => None,
    };
    let group = match source.ended(objects, page.get(b"Group").unwrap_or(Object::Null))? {
        (found, Some(holder)) => copied(overlay, copies, (holder, true), || Ok(isolated(found)))?,
        (found, None) => isolated(found),
    };
    entries.extend(group.map(|found| (b"Group".to_vec(), found)));
    let content = Content {
        contents: page.get(b"Contents").unwrap_or(Object::Null),
        source: Arc::clone(source),
        store: Arc::clone(store),
    };
    overlay.add(
        Object::Stream(entries, Box::new(Data::Produced(Arc::new(content)))),
        OPERATION,
    )
}

/// The document of `store` and `source`, whose pages are `pages`, imposed on sheets of `grid`
/// cells each, as a split part reads it; `progress` is told each sheet (ISO 32000-2:2020, 7.7.2,
/// 7.7.3.2, 8.10).
///
/// # Errors
///
/// [`ErrorCode::Cancelled`] when `progress` cancels, [`ErrorCode::LimitExceeded`] for a placement past the fixed-point range, past a limit, out of work or past the last object number; as [`form`] and [`Leaves::next`].
pub(crate) fn impose(
    (store, source): (&Arc<Store>, &Reading),
    pages: &Arc<Pages>,
    grid: &Grid,
    progress: Option<&dyn Progress>,
) -> Result<Overlay, PdfError> {
    let objects = store.objects(OPERATION);
    let limit = || PdfError::new(ErrorCode::LimitExceeded, OPERATION);
    let total = u64::from(pages.count()).div_ceil(grid.each);
    let sheets = u32::try_from(total).map_err(|_error| limit())?;
    let part = Part::new((source, store), pages, (0, 0))?;
    let tree = Tree::new(part.next(), sheets).ok_or_else(limit)?;
    let overlay = Overlay::with_view(Box::new(part), tree.next(), store.hold(0, OPERATION)?);
    let mut copies: Copies<'_> = (BTreeMap::new(), objects.memory());
    // Read as it is now, so the forms read it so after it changes, as a copy does.
    let kept = &Arc::new(source.snapshot(store, OPERATION)?);
    let mut leaves = Leaves::new(objects, kept)?;
    let [width, height] = grid.sheet;
    for sheet in 0..sheets {
        let mut operators = Vec::new();
        let mut xobjects = Dictionary::new();
        for cell in 0..grid.each {
            let Some(id) = leaves.next(objects, kept)? else {
                break;
            };
            let page = kept.resolve(objects, id)?;
            let shown = display(objects, kept, &page)?;
            let corner = grid.corner(cell).ok_or_else(limit)?;
            if shown.size.contains(&0) {
                continue;
            }
            let placed = place(&shown, grid.cell, corner).ok_or_else(limit)?;
            let label = format!("P{}", cell.saturating_add(1)).into_bytes();
            let made = form((objects, kept, store), (&overlay, &mut copies), &page)?;
            operators.push(b'q');
            for number in placed {
                operators.push(b' ');
                operators.extend_from_slice(decimal(number).as_bytes());
            }
            operators.extend_from_slice(b" cm /");
            operators.extend_from_slice(&label);
            operators.extend_from_slice(b" Do Q\n");
            xobjects.push((label, Object::Reference(made)));
        }
        let mut entries = vec![
            (b"Type".to_vec(), Object::Name(b"Page".to_vec())),
            (b"Parent".to_vec(), tree.parent(0, sheet)),
            (
                b"MediaBox".to_vec(),
                Object::Array(vec![
                    Object::Integer(0),
                    Object::Integer(0),
                    Object::Real(width),
                    Object::Real(height),
                ]),
            ),
            (
                b"Resources".to_vec(),
                Object::Dictionary(vec![(b"XObject".to_vec(), Object::Dictionary(xobjects))]),
            ),
        ];
        if !operators.is_empty() {
            let stream = Object::Stream(Vec::new(), Box::new(Data::Bytes(operators.into())));
            entries.push((
                b"Contents".to_vec(),
                Object::Reference(overlay.add(stream, OPERATION)?),
            ));
        }
        overlay.set(
            numbered(tree.number(0, sheet)),
            Object::Dictionary(entries),
            OPERATION,
        )?;
        if progress.is_some_and(|told| !told.update(u64::from(sheet).saturating_add(1), total)) {
            return Err(PdfError::new(ErrorCode::Cancelled, OPERATION));
        }
    }
    for (level, &nodes) in tree.levels.iter().enumerate().skip(1) {
        for index in 0..nodes {
            overlay.set(
                numbered(tree.number(level, index)),
                tree.node(level, index),
                OPERATION,
            )?;
        }
    }
    let catalog = kept.catalog(objects)?.1;
    let root = reference(tree.number(tree.levels.len().saturating_sub(1), 0));
    let made = overlay.add(
        Object::Dictionary(carried(objects, kept, &catalog, root)?),
        OPERATION,
    )?;
    let info = Object::Dictionary(kept.trailer(objects)?).take(b"Info");
    let mut trailer = vec![(b"Root".to_vec(), Object::Reference(made))];
    trailer.extend(info.map(|found| (b"Info".to_vec(), found)));
    overlay.set_trailer(trailer);
    Ok(overlay)
}

/// Object `number`, generation 0.
const fn numbered(number: u32) -> ObjectId {
    ObjectId {
        generation: 0,
        number,
    }
}

/// The `cm` operands that draw a page as `shown` in a cell; `None` past the fixed-point range.
///
/// The cell is of `size`, its top-left corner at `corner`; the page shows through its `Rotate`
/// and `UserUnit`, scaled by one factor to fit and centred (ISO 32000-2:2020, 7.7.3.3, 8.3.4).
fn place(shown: &Display, size: [i128; 2], corner: [i128; 2]) -> Option<Affine> {
    let [wide, high] = shown.size;
    let [across, tall] = [product(wide, shown.unit)?, product(high, shown.unit)?];
    let [width, height] = size;
    let ratio = |cell: i128, side: i128| cell.checked_mul(SCALE)?.checked_div(side);
    let factor = ratio(width, across)?.min(ratio(height, tall)?);
    let centred = |cell: i128, side: i128| cell.checked_sub(product(factor, side)?)?.checked_div(2);
    let [left, top] = corner;
    let start = left.checked_add(centred(width, across)?)?;
    let raised = top.checked_sub(centred(height, tall)?)?;
    // Points on the sheet per unit of user space. `matrix` turns a displayed point, across and
    // down from the top left, into user space; its transpose turns it back.
    let scale = product(factor, shown.unit)?;
    let [right_x, right_y, down_x, down_y, origin_x, origin_y] = shown.matrix;
    let [rx, ry, dx, dy] = [right_x, right_y, down_x, down_y].map(i128::signum);
    let back = |along_x: i128, along_y: i128| {
        product(
            scale,
            along_x
                .checked_mul(origin_x)?
                .checked_add(along_y.checked_mul(origin_y)?)?,
        )
    };
    Some([
        scale.checked_mul(rx)?,
        scale.checked_mul(dx)?.checked_neg()?,
        scale.checked_mul(ry)?,
        scale.checked_mul(dy)?.checked_neg()?,
        start.checked_sub(back(rx, ry)?)?,
        raised.checked_add(back(dx, dy)?)?,
    ])
}

/// A reference to object `number`, generation 0.
const fn reference(number: u32) -> Object {
    Object::Reference(numbered(number))
}
