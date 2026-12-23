//! Interactive forms: fields listed, read and deleted (ISO 32000-2:2020, 12.7).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use std::sync::{Mutex, PoisonError};

use crate::annotations::{kept, page_dictionary, placed, real};
use crate::limits::{Charge, mapped};
use crate::metadata::text;
use crate::names::names;
use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay};
use crate::page::display::display;
use crate::page::tree;
use crate::part::Pages;
use crate::pull::Pull as _;
use crate::store::{Bounds, Held, Objects, Store, work_limit};
use crate::stream::{as_stored, filters, staged};
use crate::used::spend;
use crate::{ErrorCode, PdfError};

/// `Ff` bit 18, Combo: a choice field is a dropdown (ISO 32000-2:2020, 12.7.5.4).
const COMBO: i64 = 0x2_0000;

/// A field reached again.
const CYCLE: &str = "field reached twice";

/// `Ff` bit 17, Pushbutton (ISO 32000-2:2020, 12.7.5.2.1).
const PUSHBUTTON: i64 = 0x1_0000;

/// `Ff` bit 16, Radio (ISO 32000-2:2020, 12.7.5.2.1).
const RADIO: i64 = 0x8000;

/// `Ff` bit 1, `ReadOnly` (ISO 32000-2:2020, 12.7.4.1).
const READ_ONLY: i64 = 1;

/// `Ff` bit 2, Required (ISO 32000-2:2020, 12.7.4.1).
const REQUIRED: i64 = 2;

/// Bytes of a script stream read at a time.
const SCRIPT_CHUNK: usize = 0x1000;

/// A terminal field without a known `FT`.
const UNTYPED: &str = "terminal field without a known FT";

/// Options for [`Page::add_field`](crate::page::Page::add_field).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct AddFieldOptions {
    /// JavaScript that computes the value.
    pub calculation_script: String,
    /// The choices of a dropdown or list.
    pub choices: Vec<String>,
    /// JavaScript that formats the value.
    pub format_script: String,
    /// The height.
    pub height: f64,
    /// The kind.
    pub kind: FieldKind,
    /// Fully qualified; an existing radio field's name adds a button.
    pub name: String,
    /// Not editable.
    pub read_only: bool,
    /// Must be filled.
    pub required: bool,
    /// The tooltip.
    pub tooltip: String,
    /// JavaScript that checks a new value.
    pub validation_script: String,
    /// The value.
    pub value: String,
    /// The width.
    pub width: f64,
    /// The left edge.
    pub x: f64,
    /// The top edge.
    pub y: f64,
}

/// Objects read to change and their changes, set at once.
struct Changes<'doc, 'overlay> {
    /// The changes, by number.
    changed: BTreeMap<u32, (u16, Object)>,
    /// What they take of the memory budget.
    charge: Charge<'doc>,
    /// The objects.
    objects: Objects<'doc>,
    /// The document's changes.
    overlay: &'overlay Overlay,
}

impl Changes<'_, '_> {
    /// Sets the changes in the overlay, all or none.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where they do not fit.
    fn commit(self, operation: &'static str) -> Result<(), PdfError> {
        // Paid first, so that a failure changes nothing.
        self.overlay.room(self.changed.len(), operation)?;
        for (number, (generation, object)) in self.changed {
            self.overlay
                .set(ObjectId { generation, number }, object, operation)?;
        }
        Ok(())
    }
}

impl Edits for Changes<'_, '_> {
    fn get(&mut self, id: ObjectId) -> Result<Object, PdfError> {
        match self.changed.get(&id.number) {
            Some(&(generation, ref object)) if generation == id.generation => Ok(object.clone()),
            Some(_) | None => self.overlay.resolve(self.objects, id),
        }
    }

    fn reading(&self) -> (Objects<'_>, &Overlay) {
        (self.objects, self.overlay)
    }

    fn set(&mut self, id: ObjectId, object: Object) -> Result<(), PdfError> {
        let generation = if let Some(&(found, _)) = self.changed.get(&id.number) {
            Some(found)
        } else {
            self.charge
                .take(mapped::<u32, (u16, Object)>(1), self.objects.operation())?;
            self.overlay.generation(self.objects, id.number)?
        };
        // Not where its number holds another generation, which `id` does not name (7.3.10).
        if generation.is_none_or(|found| found == id.generation) {
            drop(self.changed.insert(id.number, (id.generation, object)));
        }
        Ok(())
    }

    fn spend(&self, units: u64) -> Result<(), PdfError> {
        spend(self.objects, units)
    }
}

/// What form data covers.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum DataScope {
    /// Fields and annotations.
    All,
    /// Annotations.
    Annotations,
    /// Fields.
    #[default]
    Fields,
}

names!(DataScope {
    All,
    Annotations,
    Fields
});

/// Options for [`Field::delete`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct DeleteFieldOptions;

/// Objects read to change and their changes, as [`detach`] makes them.
pub(crate) trait Edits {
    /// Object `id` as changed so far.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn get(&mut self, id: ObjectId) -> Result<Object, PdfError>;

    /// The objects read and the document's changes.
    fn reading(&self) -> (Objects<'_>, &Overlay);

    /// Changes object `id` to `object`; not where its number holds another generation.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::BudgetExceeded`] when memory runs out; reading its generation, as [`Self::get`].
    fn set(&mut self, id: ObjectId, object: Object) -> Result<(), PdfError>;

    /// Takes `units` of work.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] once work runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn spend(&self, units: u64) -> Result<(), PdfError>;
}

/// A form data exchange format.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum ExchangeFormat {
    /// FDF (ISO 32000-2:2020, 12.7.8).
    Fdf,
    /// JSON.
    Json,
    /// XFDF (ISO 19444-1).
    #[default]
    Xfdf,
    /// XML.
    Xml,
}

names!(ExchangeFormat {
    Fdf,
    Json,
    Xfdf,
    Xml
});

/// Options for [`Document::export_data`](crate::document::Document::export_data).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct ExportDataOptions {
    /// Annotations support `Fdf` and `Xfdf`.
    pub format: ExchangeFormat,
    /// `None`: all pages.
    pub pages: Option<Vec<u32>>,
    /// What to export.
    pub scope: DataScope,
}

/// A terminal form field; fails with [`ErrorCode::StaleHandle`] once the form no longer holds it.
#[derive(Clone, Debug)]
pub struct Field {
    /// The listing it came from, and its place among the terminal fields there.
    listing: (Arc<Form>, usize),
    /// The document's changes.
    overlay: Arc<Overlay>,
    /// The document's shared state.
    store: Arc<Store>,
}

impl Field {
    /// Removes the field from its parent's `Kids` or the form's `Fields`, its widgets from their
    /// pages' `Annots` and it from the form's `CO`; parents it leaves without kids go too
    /// (ISO 32000-2:2020, 12.5.2, 12.7.3, 12.7.4.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn delete(&self, options: &DeleteFieldOptions) -> Result<(), PdfError> {
        /// The operation.
        const DELETE: &str = "Field::delete";
        let _: &DeleteFieldOptions = options;
        self.overlay.ensure_open(DELETE)?;
        bounded(&self.store, DELETE, |objects| {
            let overlay = &*self.overlay;
            let field = self.resolved(objects)?;
            let widgets = field.widgets(objects, overlay)?;
            let mut changes = Changes {
                changed: BTreeMap::new(),
                charge: objects.memory(),
                objects,
                overlay,
            };
            changes
                .charge
                .take(mapped::<(u32, u16), ()>(widgets.len()), DELETE)?;
            let gone = widgets
                .iter()
                .map(|id| (id.number, id.generation))
                .collect();
            let pages = self.listing.0.pages(objects, overlay, &self.store)?;
            let owners = pages.owners(objects, overlay, &self.store)?;
            let mut indices = Vec::new();
            for widget in &widgets {
                let from = owners.0.partition_point(|entry| entry.0 < widget.number);
                for entry in owners
                    .0
                    .get(from..)
                    .unwrap_or_default()
                    .iter()
                    .take_while(|entry| entry.0 == widget.number)
                {
                    spend(objects, 1)?;
                    changes.charge.reserve(&mut indices, 1, DELETE)?;
                    indices.push(entry.1);
                }
            }
            indices.sort_unstable();
            indices.dedup();
            for (_, number) in pages.numbers(&indices) {
                let Some(generation) = overlay.generation(objects, number)? else {
                    continue;
                };
                let id = ObjectId { generation, number };
                let mut page = changes.get(id)?;
                let _empty: bool = detached(&mut changes, &mut page, (b"Annots", &gone))?;
                changes.set(id, page)?;
            }
            detach(&mut changes, vec![(field.id(), field.parent())])?;
            changes.commit(DELETE)
        })
    }

    /// The field's properties and value: the kind from `FT` and `Ff`, the value and flags
    /// inherited, the export values of `Opt` as a dropdown's or list's choices, the JavaScript of
    /// `AA`'s `C`, `F` and `V` actions as text, never run, and the page and displayed rectangle of
    /// its first widget (ISO 32000-2:2020, 12.5.2, 12.6.3, 12.6.4.17, 12.7.4, 12.7.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`], [`ErrorCode::Unsupported`].
    pub fn info(&self) -> Result<FieldInfo, PdfError> {
        /// The operation.
        const INFO: &str = "Field::info";
        self.overlay.ensure_open(INFO)?;
        bounded(&self.store, INFO, |objects| {
            let overlay = &*self.overlay;
            let field = self.resolved(objects)?;
            let own = |key: &[u8]| overlay.entry(objects, field.dictionary(), key);
            let kind = field.kind(objects, overlay)?;
            let flags = field.flags(objects, overlay)?;
            let choices = if matches!(kind, FieldKind::Dropdown | FieldKind::List) {
                choices(objects, overlay, own(b"Opt")?)?
            } else {
                Vec::new()
            };
            let tooltip = if let Object::String(bytes) = own(b"TU")? {
                text(&bytes)
            } else {
                String::new()
            };
            let actions = own(b"AA")?;
            let (page, [x0, y0, x1, y1]) = match field.widgets(objects, overlay)?.first() {
                Some(&widget) => self.shown(objects, widget)?,
                None => (None, [0; 4]),
            };
            Ok(FieldInfo {
                calculation_script: script(objects, overlay, &actions, b"C")?,
                choices,
                format_script: script(objects, overlay, &actions, b"F")?,
                height: real(y1.saturating_sub(y0)),
                kind,
                name: field.name(objects, overlay)?,
                page,
                read_only: flags & READ_ONLY != 0,
                required: flags & REQUIRED != 0,
                tooltip,
                validation_script: script(objects, overlay, &actions, b"V")?,
                value: value(objects, overlay, field.inherited(objects, overlay, b"V")?)?,
                width: real(x1.saturating_sub(x0)),
                x: real(x0),
                y: real(y0),
            })
        })
    }

    /// The field as it is now; where the document changed since listed, each of it and its
    /// ancestors checked to be still its parent's kid or in the form's `Fields`
    /// (ISO 32000-2:2020, 12.7.3, 12.7.4.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::StaleHandle`] once the form no longer holds it or a part's source changed; reading, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter.
    pub(crate) fn resolved<'doc>(
        &self,
        objects: Objects<'doc>,
    ) -> Result<Resolved<'doc>, PdfError> {
        let (ref form, at) = self.listing;
        let overlay = &*self.overlay;
        let fresh = form.fresh(objects, overlay);
        let stale = || PdfError::new(ErrorCode::StaleHandle, objects.operation());
        let (mut chain, mut charge) = (Vec::new(), objects.memory());
        let (mut place, mut below) = (form.terminals.get(at).copied(), None);
        while let Some(found) = place {
            let &(id, parent) = form.nodes.0.get(found).ok_or_else(stale)?;
            let dictionary = overlay.resolve(objects, id)?;
            let listed = match below {
                Some(kid) if !fresh => lists(objects, overlay, &dictionary, b"Kids", kid)?,
                Some(_) | None => true,
            };
            if !listed || !matches!(dictionary, Object::Dictionary(_)) {
                return Err(stale());
            }
            charge.reserve(&mut chain, 1, objects.operation())?;
            chain.push((id, dictionary));
            (place, below) = (parent, Some(id));
        }
        let top = below.ok_or_else(stale)?;
        if !fresh
            && !lists(
                objects,
                overlay,
                &acro_form(objects, overlay)?,
                b"Fields",
                top,
            )?
        {
            return Err(stale());
        }
        Ok(Resolved {
            chain: (chain, charge),
        })
    }

    /// Sets the field's properties.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn set_info(&self, options: &SetFieldInfoOptions) -> Result<(), PdfError> {
        let _: &SetFieldInfoOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Field::set_info"))
    }

    /// Fills the field.
    ///
    /// Not implemented: fails with [`ErrorCode::NotImplemented`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::NotImplemented`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Busy`], [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn set_value(&self, options: &SetValueOptions) -> Result<(), PdfError> {
        let _: &SetValueOptions = options;
        Err(PdfError::new(ErrorCode::NotImplemented, "Field::set_value"))
    }

    /// The index of the first page whose `Annots` lists `widget`, none for none, and the least x
    /// and y and the greatest of its `Rect` as that page displays it, zero without a page
    /// (ISO 32000-2:2020, 12.5.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged object or page tree or a `Rect` not four numbers, [`ErrorCode::LimitExceeded`] past a limit or for coordinates that overflow, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
    fn shown(
        &self,
        objects: Objects<'_>,
        widget: ObjectId,
    ) -> Result<(Option<u32>, [i128; 4]), PdfError> {
        let overlay = &*self.overlay;
        let pages = self.listing.0.pages(objects, overlay, &self.store)?;
        let owners = pages.owners(objects, overlay, &self.store)?;
        let at = owners.0.partition_point(|entry| entry.0 < widget.number);
        let Some(index) = owners
            .0
            .get(at)
            .filter(|entry| entry.0 == widget.number)
            .map(|entry| entry.1)
        else {
            return Ok((None, [0; 4]));
        };
        let Some(page) = tree::find(objects, overlay, u64::from(index))? else {
            return Ok((None, [0; 4]));
        };
        let matrix = display(objects, overlay, &page_dictionary(objects, overlay, page)?)?.matrix;
        let annotation = overlay.resolve(objects, widget)?;
        Ok((
            Some(index),
            placed(objects, overlay, &annotation, &matrix)
                .map_err(|error| error.in_object(widget.number))?,
        ))
    }
}

/// A form field's properties.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FieldInfo {
    /// JavaScript that computes the value.
    pub calculation_script: String,
    /// The choices of a dropdown or list.
    pub choices: Vec<String>,
    /// JavaScript that formats the value.
    pub format_script: String,
    /// The first widget's height.
    pub height: f64,
    /// The kind.
    pub kind: FieldKind,
    /// Fully qualified.
    pub name: String,
    /// The first widget's page; `None`: no widget.
    pub page: Option<u32>,
    /// Not editable.
    pub read_only: bool,
    /// Must be filled.
    pub required: bool,
    /// The tooltip.
    pub tooltip: String,
    /// JavaScript that checks a new value.
    pub validation_script: String,
    /// The value.
    pub value: String,
    /// The first widget's width.
    pub width: f64,
    /// The first widget's left edge.
    pub x: f64,
    /// The first widget's top edge.
    pub y: f64,
}

/// The kind of a form field.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub enum FieldKind {
    /// A push button.
    Button,
    /// A checkbox.
    Checkbox,
    /// A dropdown.
    Dropdown,
    /// A list.
    List,
    /// A radio button group.
    Radio,
    /// A signature.
    Signature,
    /// Text.
    #[default]
    Text,
}

names!(FieldKind {
    Button,
    Checkbox,
    Dropdown,
    List,
    Radio,
    Signature,
    Text
});

/// A document's terminal form fields, as listed.
#[derive(Clone, Debug)]
pub struct Fields {
    /// The listing.
    listing: Arc<Form>,
    /// The place of the next, shared by clones.
    next: Arc<Mutex<usize>>,
    /// The document's changes.
    overlay: Arc<Overlay>,
    /// The document's shared state.
    store: Arc<Store>,
}

impl Fields {
    /// The next field, or `None` after the last.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::DocumentClosed`].
    pub fn next(&self) -> Result<Option<Field>, PdfError> {
        self.overlay.ensure_open("Fields::next")?;
        let at = {
            let mut next = self.next.lock().unwrap_or_else(PoisonError::into_inner);
            let at = *next;
            if at < self.listing.terminals.len() {
                *next = at.saturating_add(1);
            }
            at
        };
        Ok((at < self.listing.terminals.len()).then(|| Field {
            listing: (Arc::clone(&self.listing), at),
            overlay: Arc::clone(&self.overlay),
            store: Arc::clone(&self.store),
        }))
    }
}

/// A document's field tree as listed, and the page index last read.
#[derive(Debug)]
struct Form {
    /// What [`kept`] gave when listed.
    kept: Kept,
    /// Each field reached, in tree order, and its parent's place; what they and
    /// [`Self::terminals`] hold of the memory budget.
    nodes: (Vec<(ObjectId, Option<usize>)>, Held),
    /// The page index last read, and what [`kept`] gave then.
    pages: Mutex<Option<(Kept, Arc<Pages>)>>,
    /// The places of the terminal fields, in tree order.
    terminals: Vec<usize>,
}

impl Form {
    /// Whether listed since the document of `objects` and `overlay` last changed.
    fn fresh(&self, objects: Objects<'_>, overlay: &Overlay) -> bool {
        self.kept == kept(objects, overlay)
    }

    /// The page index of the document of `objects` and `overlay`, taken from the memory budget of
    /// `store`: the one kept while the document has not changed since it was read, else read.
    ///
    /// # Errors
    ///
    /// As [`Pages::read`].
    fn pages(
        &self,
        objects: Objects<'_>,
        overlay: &Overlay,
        store: &Arc<Store>,
    ) -> Result<Arc<Pages>, PdfError> {
        let now = kept(objects, overlay);
        let held = || self.pages.lock().unwrap_or_else(PoisonError::into_inner);
        let kept_now = held()
            .as_ref()
            .filter(|entry| entry.0 == now)
            .map(|entry| Arc::clone(&entry.1));
        if let Some(found) = kept_now {
            return Ok(found);
        }
        let read = Arc::new(Pages::read(objects, overlay, store)?);
        *held() = Some((now, Arc::clone(&read)));
        Ok(read)
    }
}

/// Options for [`Document::import_data`](crate::document::Document::import_data).
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct ImportDataOptions {
    /// The data's format.
    pub format: ExchangeFormat,
}

/// What [`kept`] gives: the document's changes and whether its store was rebuilt.
type Kept = Option<(u64, bool)>;

/// A field as it is now: its object and dictionary, then its ancestors', nearest first, and what
/// they take of the memory budget.
pub(crate) struct Resolved<'doc> {
    /// The field and its ancestors, and their charge.
    chain: (Vec<(ObjectId, Object)>, Charge<'doc>),
}

impl Resolved<'_> {
    /// The field's dictionary.
    pub(crate) fn dictionary(&self) -> &Object {
        self.chain.0.first().map_or(&Object::Null, |entry| &entry.1)
    }

    /// Its inherited `Ff`, 0 when none or not an integer (ISO 32000-2:2020, 12.7.4.1).
    ///
    /// # Errors
    ///
    /// As [`Self::inherited`].
    pub(crate) fn flags(&self, objects: Objects<'_>, overlay: &Overlay) -> Result<i64, PdfError> {
        Ok(bits(&self.inherited(objects, overlay, b"Ff")?))
    }

    /// The field's object.
    pub(crate) fn id(&self) -> ObjectId {
        self.chain.0.first().map_or(
            ObjectId {
                generation: 0,
                number: 0,
            },
            |entry| entry.0,
        )
    }

    /// The value of `key` the field, or else its nearest ancestor that has it, gives, resolved;
    /// null for none (ISO 32000-2:2020, 12.7.4.1).
    ///
    /// # Errors
    ///
    /// As [`Overlay::direct`]: [`ErrorCode::LimitExceeded`] for a cycle, a chain longer than the depth limit or past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
    pub(crate) fn inherited(
        &self,
        objects: Objects<'_>,
        overlay: &Overlay,
        key: &[u8],
    ) -> Result<Object, PdfError> {
        let given = self.chain.0.iter().find_map(|entry| entry.1.get(key));
        overlay.direct(objects, given.unwrap_or(Object::Null))
    }

    /// The kind its inherited `FT` and `Ff` give (ISO 32000-2:2020, 12.7.4.1, 12.7.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for none; as [`Self::inherited`].
    pub(crate) fn kind(
        &self,
        objects: Objects<'_>,
        overlay: &Overlay,
    ) -> Result<FieldKind, PdfError> {
        let named = self.inherited(objects, overlay, b"FT")?;
        kind(&named, self.flags(objects, overlay)?).ok_or_else(|| objects.malformed())
    }

    /// Its fully qualified name: the `T` text strings of its ancestors and its own, from the top,
    /// joined by periods (ISO 32000-2:2020, 7.9.2.2, 12.7.4.2).
    ///
    /// # Errors
    ///
    /// As [`Self::inherited`].
    pub(crate) fn name(&self, objects: Objects<'_>, overlay: &Overlay) -> Result<String, PdfError> {
        let mut name = String::new();
        for entry in self.chain.0.iter().rev() {
            if let Object::String(bytes) = overlay.entry(objects, &entry.1, b"T")? {
                if !name.is_empty() {
                    name.push('.');
                }
                name.push_str(&text(&bytes));
            }
        }
        Ok(name)
    }

    /// Its parent's object; none at the top.
    fn parent(&self) -> Option<ObjectId> {
        self.chain.0.get(1).map(|entry| entry.0)
    }

    /// Its widgets: its `Kids`, else itself (ISO 32000-2:2020, 12.7.4.1).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] when memory runs out; as [`Self::inherited`].
    pub(crate) fn widgets(
        &self,
        objects: Objects<'_>,
        overlay: &Overlay,
    ) -> Result<Vec<ObjectId>, PdfError> {
        let Object::Array(kids) = overlay.entry(objects, self.dictionary(), b"Kids")? else {
            return Ok(vec![self.id()]);
        };
        spend(objects, u64::try_from(kids.len()).unwrap_or(u64::MAX))?;
        let mut found = Vec::new();
        let mut charge = objects.memory();
        charge.reserve(&mut found, kids.len(), objects.operation())?;
        found.extend(kids.iter().filter_map(|kid| {
            if let Object::Reference(id) = *kid {
                Some(id)
            } else {
                None
            }
        }));
        Ok(found)
    }
}

/// Options for [`Field::set_info`]; `None` leaves a property unchanged.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct SetFieldInfoOptions {
    /// JavaScript that computes the value.
    pub calculation_script: Option<String>,
    /// The choices of a dropdown or list.
    pub choices: Option<Vec<String>>,
    /// JavaScript that formats the value.
    pub format_script: Option<String>,
    /// Not editable.
    pub read_only: Option<bool>,
    /// Must be filled.
    pub required: Option<bool>,
    /// The tooltip.
    pub tooltip: Option<String>,
    /// JavaScript that checks a new value.
    pub validation_script: Option<String>,
}

/// Options for [`Field::set_value`].
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct SetValueOptions {
    /// A checkbox's export value or `Off`; a multi-select list's values separated by line feeds.
    pub value: String,
}

/// Options for [`Document::set_xfa`](crate::document::Document::set_xfa).
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct SetXfaOptions;

/// Options for [`Document::xfa`](crate::document::Document::xfa).
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct XfaOptions;

/// The form's dictionary of the document of `objects` and `overlay`; null for none
/// (ISO 32000-2:2020, 12.7.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a catalog not a dictionary or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
pub(crate) fn acro_form(objects: Objects<'_>, overlay: &Overlay) -> Result<Object, PdfError> {
    let catalog = overlay.catalog(objects)?.1;
    overlay.entry(objects, &catalog, b"AcroForm")
}

/// `value` as `Ff` bits: an integer, else 0 (ISO 32000-2:2020, 12.7.4.1).
const fn bits(value: &Object) -> i64 {
    if let Object::Integer(found) = *value {
        found
    } else {
        0
    }
}

/// `read` of the objects of `store` for `operation`, as page lookups read them, within the work of
/// a render of no pixels, which a tree that lists kids many times uses up.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] out of work; as `read`.
fn bounded<T>(
    store: &Store,
    operation: &'static str,
    read: impl FnOnce(Objects<'_>) -> Result<T, PdfError>,
) -> Result<T, PdfError> {
    let unbounded = store.objects(operation);
    let bounds = Bounds::lookups();
    bounds.work.set(work_limit(unbounded, 0));
    let objects = unbounded.unchecked().within(&bounds);
    let found = read(objects);
    objects.keep_unpacked();
    found
}

/// The export values of the choices `options`, a choice field's `Opt`: each a text string or an
/// array whose first item is one (ISO 32000-2:2020, 12.7.5.4).
///
/// # Errors
///
/// As [`Overlay::direct`]: [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
fn choices(
    objects: Objects<'_>,
    overlay: &Overlay,
    options: Object,
) -> Result<Vec<String>, PdfError> {
    let Object::Array(items) = options else {
        return Ok(Vec::new());
    };
    let (mut found, mut charge) = (Vec::new(), objects.memory());
    for item in items {
        spend(objects, 1)?;
        let mut export = overlay.direct(objects, item)?;
        if let Object::Array(pair) = export {
            export = overlay.direct(objects, pair.into_iter().next().unwrap_or(Object::Null))?;
        }
        if let Object::String(bytes) = export {
            charge.reserve(&mut found, 1, objects.operation())?;
            found.push(text(&bytes));
        }
    }
    Ok(found)
}

/// Removes `widgets`, each with its parent, from their fields, and fields left without widgets
/// from their parents or the form's `Fields`.
///
/// What is removed leaves the form's `CO`; each array read once a level (ISO 32000-2:2020,
/// 12.7.3.3, 12.7.4).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] for parents past the depth limit; as [`Edits`].
pub(crate) fn detach(
    edits: &mut impl Edits,
    widgets: Vec<(ObjectId, Option<ObjectId>)>,
) -> Result<(), PdfError> {
    let held = |id: ObjectId| (id.number, id.generation);
    let (depth, operation) = {
        let objects = edits.reading().0;
        (objects.depth_limit(), objects.operation())
    };
    let mut gone: BTreeSet<(u32, u16)> = widgets.iter().map(|widget| held(widget.0)).collect();
    let mut tops = BTreeSet::new();
    let mut level = widgets;
    for _ in 0..=depth {
        if level.is_empty() {
            break;
        }
        let mut parents = BTreeSet::new();
        for (kid, parent) in level {
            let (set, id) = parent.map_or((&mut tops, kid), |found| (&mut parents, found));
            let _new: bool = set.insert(held(id));
        }
        level = Vec::new();
        for (number, generation) in parents {
            let parent = ObjectId { generation, number };
            let mut node = edits.get(parent)?;
            if !matches!(node, Object::Dictionary(_)) {
                continue;
            }
            if detached(edits, &mut node, (b"Kids", &gone))? {
                let above = match node.get(b"Parent") {
                    Some(Object::Reference(found)) => Some(found),
                    Some(_) | None => None,
                };
                level.push((parent, above));
            }
            edits.set(parent, node)?;
        }
        gone.extend(level.iter().map(|field| held(field.0)));
    }
    if !level.is_empty() {
        return Err(PdfError::new(ErrorCode::LimitExceeded, operation));
    }
    if gone.is_empty() {
        return Ok(());
    }
    let trailer = {
        let (objects, overlay) = edits.reading();
        Object::Dictionary(overlay.trailer(objects)?)
    };
    let Some(Object::Reference(root)) = trailer.get(b"Root") else {
        return Ok(());
    };
    let mut catalog = edits.get(root)?;
    let (mut form, place) = match catalog.get(b"AcroForm") {
        Some(Object::Reference(found)) => (edits.get(found)?, Some(found)),
        Some(found @ Object::Dictionary(_)) => (found, None),
        Some(_) | None => return Ok(()),
    };
    for (key, removed) in [(&b"Fields"[..], &tops), (b"CO", &gone)] {
        let _empty: bool = detached(edits, &mut form, (key, removed))?;
    }
    if let Some(found) = place {
        edits.set(found, form)
    } else {
        catalog.set(b"AcroForm", Some(form));
        edits.set(root, catalog)
    }
}

/// Removes `removed` from the array `key` of `owner`, changing the array where it is its own
/// object; whether it is empty after.
///
/// # Errors
///
/// As [`Edits`].
pub(crate) fn detached(
    edits: &mut impl Edits,
    owner: &mut Object,
    (key, removed): (&[u8], &BTreeSet<(u32, u16)>),
) -> Result<bool, PdfError> {
    let (array, mut items) = match owner.get(key) {
        Some(Object::Reference(array)) => {
            let Object::Array(items) = edits.get(array)? else {
                return Ok(false);
            };
            (Some(array), items)
        }
        Some(Object::Array(items)) => (None, items),
        Some(_) | None => return Ok(false),
    };
    edits.spend(u64::try_from(items.len()).unwrap_or(u64::MAX))?;
    items.retain(|item| {
        !matches!(*item, Object::Reference(found)
            if removed.contains(&(found.number, found.generation)))
    });
    let empty = items.is_empty();
    if let Some(found) = array {
        edits.set(found, Object::Array(items))?;
    } else {
        owner.set(key, Some(Object::Array(items)));
    }
    Ok(empty)
}

/// The kind of a field whose type is `named` and flags `flags`; none for another type
/// (ISO 32000-2:2020, 12.7.4.1, 12.7.5).
const fn kind(named: &Object, flags: i64) -> Option<FieldKind> {
    let Object::Name(ref name) = *named else {
        return None;
    };
    Some(match name.as_slice() {
        b"Btn" if flags & PUSHBUTTON != 0 => FieldKind::Button,
        b"Btn" if flags & RADIO != 0 => FieldKind::Radio,
        b"Btn" => FieldKind::Checkbox,
        b"Ch" if flags & COMBO != 0 => FieldKind::Dropdown,
        b"Ch" => FieldKind::List,
        b"Sig" => FieldKind::Signature,
        b"Tx" => FieldKind::Text,
        _ => return None,
    })
}

/// The terminal fields of the document of `store` and `overlay`, as [`read`] lists them, [`bounded`].
///
/// # Errors
///
/// [`ErrorCode::DocumentClosed`]; as [`read`].
pub(crate) fn list((store, overlay): (&Arc<Store>, &Arc<Overlay>)) -> Result<Fields, PdfError> {
    /// The operation.
    const FIELDS: &str = "Document::fields";
    overlay.ensure_open(FIELDS)?;
    let listed = bounded(store, FIELDS, |objects| read(objects, overlay, store))?;
    Ok(Fields {
        listing: Arc::new(listed),
        next: Arc::new(Mutex::new(0)),
        overlay: Arc::clone(overlay),
        store: Arc::clone(store),
    })
}

/// Whether the array `key` of `owner` holds a reference to `id`.
///
/// # Errors
///
/// As [`Overlay::direct`]: [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
fn lists(
    objects: Objects<'_>,
    overlay: &Overlay,
    owner: &Object,
    key: &[u8],
    id: ObjectId,
) -> Result<bool, PdfError> {
    let Object::Array(items) = overlay.entry(objects, owner, key)? else {
        return Ok(false);
    };
    spend(objects, u64::try_from(items.len()).unwrap_or(u64::MAX))?;
    Ok(items
        .iter()
        .any(|item| matches!(*item, Object::Reference(found) if found == id)))
}

/// The field tree of the document of `objects` and `overlay`, each field once, in tree order,
/// taken from the memory budget of `store`.
///
/// From the form's `Fields`, a field is terminal when none of its `Kids` has a `T`. A field reached
/// again, and a terminal field without a known `FT`, inherited, each record a deviation and are
/// left out (ISO 32000-2:2020, 12.7.3, 12.7.4.1, 12.7.4.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for those under strict or a damaged object, [`ErrorCode::LimitExceeded`] for nesting past the depth limit, past a limit or out of work; reading, [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::StaleHandle`].
fn read(objects: Objects<'_>, overlay: &Overlay, store: &Arc<Store>) -> Result<Form, PdfError> {
    let operation = objects.operation();
    let listed = kept(objects, overlay);
    let top = if let Object::Array(items) =
        overlay.entry(objects, &acro_form(objects, overlay)?, b"Fields")?
    {
        items
    } else {
        Vec::new()
    };
    let (mut nodes, mut terminals, mut held) = (Vec::new(), Vec::new(), store.hold(0, operation)?);
    let (mut seen, mut charge) = (BTreeSet::new(), objects.memory());
    let depth = usize::try_from(objects.depth_limit()).unwrap_or(usize::MAX);
    // Each level's kids left, their parent's place, and the `FT` and `Ff` they inherit.
    let mut stack = vec![(top.into_iter(), None, Object::Null, Object::Null)];
    while let Some(level) = stack.last_mut() {
        let Some(item) = level.0.next() else {
            drop(stack.pop());
            continue;
        };
        spend(objects, 1)?;
        let Object::Reference(id) = item else {
            continue;
        };
        if seen.contains(&id.number) {
            objects.deviation("12.7.4.1", CYCLE, Some(id.number), None)?;
            continue;
        }
        charge.take(mapped::<u32, ()>(1), operation)?;
        let _new: bool = seen.insert(id.number);
        let field = overlay.resolve(objects, id)?;
        if !matches!(field, Object::Dictionary(_)) {
            continue;
        }
        let given = |key: &[u8], inherited: &Object| {
            field.get(key).map_or_else(
                || Ok(inherited.clone()),
                |found| overlay.direct(objects, found),
            )
        };
        let (named, flags, parent) = (given(b"FT", &level.2)?, given(b"Ff", &level.3)?, level.1);
        let kids = if let Object::Array(items) = overlay.entry(objects, &field, b"Kids")? {
            items
        } else {
            Vec::new()
        };
        let mut holds_fields = false;
        for kid in &kids {
            spend(objects, 1)?;
            if let Object::Reference(found) = *kid
                && overlay.resolve(objects, found)?.get(b"T").is_some()
            {
                holds_fields = true;
                break;
            }
        }
        held.reserve(&mut nodes, 1, operation)?;
        let place = nodes.len();
        nodes.push((id, parent));
        if holds_fields {
            if stack.len() > depth {
                return Err(PdfError::new(ErrorCode::LimitExceeded, operation));
            }
            charge.reserve(&mut stack, 1, operation)?;
            stack.push((kids.into_iter(), Some(place), named, flags));
        } else if kind(&named, bits(&flags)).is_some() {
            held.reserve(&mut terminals, 1, operation)?;
            terminals.push(place);
        } else {
            objects.deviation("12.7.4.1", UNTYPED, Some(id.number), None)?;
        }
    }
    Ok(Form {
        kept: listed,
        nodes: (nodes, held),
        pages: Mutex::new(None),
        terminals,
    })
}

/// The JavaScript of the action `key` of the additional actions `actions`, a text string or
/// stream, as text; empty for none (ISO 32000-2:2020, 7.9.2.2, 7.9.3, 12.6.3, 12.6.4.17).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Malformed`] for a damaged object or data, [`ErrorCode::LimitExceeded`] past the decoded limit or a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::StaleHandle`] once a part's source changed.
fn script(
    objects: Objects<'_>,
    overlay: &Overlay,
    actions: &Object,
    key: &[u8],
) -> Result<String, PdfError> {
    let action = overlay.entry(objects, actions, key)?;
    let (entries, data) = match overlay.entry(objects, &action, b"JS")? {
        Object::String(bytes) => return Ok(text(&bytes)),
        Object::Stream(entries, data) => (entries, data),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_) => return Ok(String::new()),
    };
    let (mut decoded, _held) = staged(
        objects,
        overlay,
        as_stored(objects, &data)?,
        filters(objects, overlay, &entries)?,
        None,
    )?;
    let (mut bytes, mut charge) = (Vec::new(), objects.memory());
    let mut chunk = [0_u8; SCRIPT_CHUNK];
    loop {
        let count = decoded.pull(&mut chunk)?;
        let Some(read) = chunk.get(..count).filter(|read| !read.is_empty()) else {
            break;
        };
        charge.reserve(&mut bytes, read.len(), objects.operation())?;
        bytes.extend_from_slice(read);
    }
    Ok(text(&bytes))
}

/// `given`, a field's value, as text: a text string's, a name's, the text strings of an array
/// joined by line feeds; empty for anything else (ISO 32000-2:2020, 7.9.2.2, 12.7.4.1, 12.7.5).
///
/// # Errors
///
/// As [`Overlay::direct`]: [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
fn value(objects: Objects<'_>, overlay: &Overlay, given: Object) -> Result<String, PdfError> {
    Ok(match given {
        Object::String(bytes) => text(&bytes),
        Object::Name(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Object::Array(items) => {
            let (mut lines, mut charge) = (Vec::new(), objects.memory());
            for item in items {
                spend(objects, 1)?;
                if let Object::String(bytes) = overlay.direct(objects, item)? {
                    charge.reserve(&mut lines, 1, objects.operation())?;
                    lines.push(text(&bytes));
                }
            }
            lines.join("\n")
        }
        Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..) => String::new(),
    })
}
