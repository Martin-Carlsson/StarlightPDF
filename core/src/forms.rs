//! Interactive forms: fields listed, read and deleted (ISO 32000-2:2020, 12.7).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use std::sync::{Mutex, PoisonError};

use crate::annotations::{kept, page_dictionary, placed, real, tolerated};
use crate::limits::{Charge, mapped};
use crate::metadata::{text, text_string};
use crate::names::names;
use crate::objects::ObjectId;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::page::display::display;
use crate::page::tree;
use crate::part::Pages;
use crate::pull::Pull as _;
#[cfg(feature = "rendering")]
use crate::render::fill::appearances;
use crate::store::{Bounds, Held, Objects, Store, work_limit};
use crate::stream::{as_stored, filters, staged};
use crate::used::spend;
use crate::{ErrorCode, PdfError};

/// `Ff` bit 25, Comb (ISO 32000-2:2020, 12.7.5.3).
const COMB: i64 = 0x100_0000;

/// `Ff` bit 18, Combo: a choice field is a dropdown (ISO 32000-2:2020, 12.7.5.4).
const COMBO: i64 = 0x2_0000;

/// A field reached again.
const CYCLE: &str = "field reached twice";

/// `Ff` bit 19, Edit: a dropdown takes any text (ISO 32000-2:2020, 12.7.5.4).
const EDIT: i64 = 0x4_0000;

/// `Ff` bit 13, Multiline (ISO 32000-2:2020, 12.7.5.3).
const MULTILINE: i64 = 0x1000;

/// `Ff` bit 22, `MultiSelect` (ISO 32000-2:2020, 12.7.5.4).
const MULTI_SELECT: i64 = 0x20_0000;

/// A button's off state (ISO 32000-2:2020, 12.7.5.2.3).
const OFF: &[u8] = b"Off";

/// `Ff` bit 17, Pushbutton (ISO 32000-2:2020, 12.7.5.2.1).
const PUSHBUTTON: i64 = 0x1_0000;

/// `Ff` bit 16, Radio (ISO 32000-2:2020, 12.7.5.2.1).
const RADIO: i64 = 0x8000;

/// `Ff` bit 1, `ReadOnly` (ISO 32000-2:2020, 12.7.4.1).
const READ_ONLY: i64 = 1;

/// `Ff` bit 2, Required (ISO 32000-2:2020, 12.7.4.1).
const REQUIRED: i64 = 2;

/// `Ff` bit 26, `RichText` (ISO 32000-2:2020, 12.7.5.3).
const RICH_TEXT: i64 = 0x200_0000;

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
    /// Adds `appearances`, each the normal appearance of the changed widget it is paired with,
    /// and sets the changes in the overlay, all or none (ISO 32000-2:2020, 12.5.5).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where they do not fit, [`ErrorCode::LimitExceeded`] once
    /// object numbers run out.
    fn commit(
        mut self,
        appearances: Vec<(u32, Object)>,
        operation: &'static str,
    ) -> Result<(), PdfError> {
        // Paid first, so that a failure changes nothing.
        self.overlay.room(
            self.changed.len().saturating_add(appearances.len()),
            operation,
        )?;
        for (number, stream) in appearances {
            let id = self.overlay.add(stream, operation)?;
            if let Some(widget) = self.changed.get_mut(&number) {
                let normal = vec![(b"N".to_vec(), Object::Reference(id))];
                widget.1.set(b"AP", Some(Object::Dictionary(normal)));
            }
        }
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
            changes.commit(Vec::new(), DELETE)
        })
    }

    /// The field's properties and value: the kind from `FT` and `Ff`, the value and flags
    /// inherited, the export values of `Opt` as a dropdown's or list's choices, the on states in
    /// UTF-8 as a checkbox's or radio group's, none where an appearance cannot be read or the form
    /// has `XFA`, the JavaScript of `AA`'s `C`, `F` and `V` actions as text, never run, and the
    /// page and displayed rectangle of its first widget (ISO 32000-2:2020, 12.5.2, 12.6.3,
    /// 12.6.4.17, 12.7.4, 12.7.5).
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
            let choices = match kind {
                FieldKind::Checkbox | FieldKind::Radio => {
                    tolerated(objects, self.on_states(objects, &field), Vec::new())?
                }
                FieldKind::Dropdown | FieldKind::List => options(objects, overlay, own(b"Opt")?)?
                    .into_iter()
                    .map(|option| option.0)
                    .collect(),
                FieldKind::Button | FieldKind::Signature | FieldKind::Text => Vec::new(),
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

    /// The states [`toggled`] sets the checkbox or radio group `field`, this one, to, but `Off`.
    ///
    /// The names of its widgets' normal appearances, in widget order, each once, without those not
    /// in UTF-8, which text cannot give; none in a form with `XFA` (ISO 32000-2:2020, 7.3.5,
    /// 12.7.5.2.3, 12.7.5.2.4, 12.7.9).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] when memory runs out; as [`appearing`].
    fn on_states(
        &self,
        objects: Objects<'_>,
        field: &Resolved<'_>,
    ) -> Result<Vec<String>, PdfError> {
        let (operation, overlay, form) = (objects.operation(), &*self.overlay, &self.listing.0);
        let xfa = if form.fresh(objects, overlay) {
            form.xfa.clone()
        } else {
            acro_form(objects, overlay)?.get(b"XFA")
        };
        if !matches!(
            overlay.direct(objects, xfa.unwrap_or(Object::Null))?,
            Object::Null
        ) {
            return Ok(Vec::new());
        }
        let (mut found, mut seen, mut charge) = (Vec::new(), BTreeSet::new(), objects.memory());
        let mut walked = objects.memory();
        let _widgets: Vec<(ObjectId, ())> =
            appearing(objects, overlay, (field, &mut walked), |states| {
                for (name, _) in states {
                    let Ok(state) = String::from_utf8(name) else {
                        continue;
                    };
                    if state.as_bytes() == OFF || seen.contains(&state) {
                        continue;
                    }
                    let size = u64::try_from(state.len()).unwrap_or(u64::MAX);
                    charge.take(
                        mapped::<String, ()>(1).saturating_add(size.saturating_mul(2)),
                        operation,
                    )?;
                    charge.reserve(&mut found, 1, operation)?;
                    let _new: bool = seen.insert(state.clone());
                    found.push(state);
                }
                Ok(())
            })?;
        Ok(found)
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

    /// Fills the field, its value in `V`; runs none of its scripts.
    ///
    /// A checkbox or radio group takes an on state of its widgets' normal appearances, or `Off`:
    /// each widget's `AS` is that state where it has it, else `Off`. Text takes at most `MaxLen`
    /// characters; a dropdown or list an export value of `Opt`, a dropdown that allows editing any
    /// text, a multi-select list several separated by line feeds. Each widget of text or a choice
    /// gets a new normal appearance in the font, size, colour and alignment of `DA` and `Q`,
    /// the size fitted where 0, wrapped where multiline, a list's selection highlighted
    /// (ISO 32000-2:2020, 12.7.4.3, 12.7.5.2, 12.7.5.3, 12.7.5.4).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::CapabilityMissing`] for text or a choice without rendering built in, [`ErrorCode::Unsupported`] for a form with `XFA`, a comb or rich text field, a `DA` font that cannot be read or a character it cannot show, [`ErrorCode::InvalidArgument`] for a push button, a signature or a value the field does not take, [`ErrorCode::BudgetExceeded`], [`ErrorCode::DocumentClosed`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::StaleHandle`].
    pub fn set_value(&self, options: &SetValueOptions) -> Result<(), PdfError> {
        /// The operation.
        const SET: &str = "Field::set_value";
        self.overlay.ensure_open(SET)?;
        bounded(&self.store, SET, |objects| {
            let overlay = &*self.overlay;
            let field = self.resolved(objects)?;
            let kind = field.kind(objects, overlay)?;
            let drawn = matches!(
                kind,
                FieldKind::Dropdown | FieldKind::List | FieldKind::Text
            );
            if drawn && !cfg!(feature = "rendering") {
                return Err(PdfError::new(ErrorCode::CapabilityMissing, SET));
            }
            let form = acro_form(objects, overlay)?;
            if !matches!(overlay.entry(objects, &form, b"XFA")?, Object::Null) {
                return Err(PdfError::new(ErrorCode::Unsupported, SET));
            }
            let mut changes = Changes {
                changed: BTreeMap::new(),
                charge: objects.memory(),
                objects,
                overlay,
            };
            let value = options.value.as_str();
            let appearances = match kind {
                FieldKind::Button | FieldKind::Signature => {
                    return Err(PdfError::new(ErrorCode::InvalidArgument, SET));
                }
                FieldKind::Checkbox | FieldKind::Radio => {
                    toggled(&mut changes, &field, value)?;
                    Vec::new()
                }
                FieldKind::Dropdown | FieldKind::List | FieldKind::Text => filled(
                    &mut changes,
                    (&field, kind, &form),
                    value,
                    (&self.store, &self.overlay),
                )?,
            };
            changes.commit(appearances, SET)
        })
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
    /// The export values of a dropdown or list; what a checkbox or radio group takes but `Off`.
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
    /// The form's `XFA`, as given.
    xfa: Option<Object>,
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

/// What a list shows: its choices, export value and text, the sorted places of those selected and
/// the place of the first line, `TI` (ISO 32000-2:2020, 12.7.5.4).
pub(crate) type Listed<'value> = (&'value [(String, String)], &'value [usize], usize);

/// A choice field's value as `V`, its choices, export value and text, and the sorted places of
/// those the value selects.
type Picked = (Object, Vec<(String, String)>, Vec<usize>);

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
    /// A checkbox's or radio group's on state or `Off`; a multi-select list's values separated by
    /// line feeds.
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

/// Without rendering, no appearances: [`ErrorCode::CapabilityMissing`].
///
/// # Errors
///
/// [`ErrorCode::CapabilityMissing`].
#[cfg(not(feature = "rendering"))]
fn appearances(
    _document: (&Store, &Arc<Overlay>),
    _style: (&[u8], &Object, i64),
    _widgets: &[Object],
    _shown: ((&str, bool), Option<Listed<'_>>),
) -> Result<Vec<Object>, PdfError> {
    Err(PdfError::new(
        ErrorCode::CapabilityMissing,
        "Field::set_value",
    ))
}

/// What `read` makes of each widget of `field`, in order, from its normal appearances by state,
/// none without a dictionary of them (ISO 32000-2:2020, 12.5.5).
///
/// Each widget comes once however often listed, and each `AP` or `N` that widgets share is read
/// once, so the work grows with the file. `charge` pays for what is kept of them.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::LimitExceeded`] out of work; as [`Overlay::direct`] and `read`.
fn appearing<T>(
    objects: Objects<'_>,
    overlay: &Overlay,
    (field, charge): (&Resolved<'_>, &mut Charge<'_>),
    mut read: impl FnMut(Dictionary) -> Result<T, PdfError>,
) -> Result<Vec<(ObjectId, T)>, PdfError>
where
    T: Copy,
{
    let operation = objects.operation();
    let (mut found, mut listed, mut known) = (Vec::new(), BTreeSet::new(), BTreeMap::new());
    for widget in field.widgets(objects, overlay)? {
        if listed.contains(&(widget.number, widget.generation)) {
            continue;
        }
        charge.take(mapped::<(u32, u16), ()>(1), operation)?;
        let _new: bool = listed.insert((widget.number, widget.generation));
        let mut value = overlay.resolve(objects, widget)?.get(b"AP");
        // Whether at `N` rather than `AP`, the references followed there and all of them.
        let (mut normal, mut hops, mut path) = (false, 0_u32, Vec::new());
        let made = loop {
            match value.unwrap_or(Object::Null) {
                Object::Reference(id) => {
                    let place = (normal, id.number, id.generation);
                    if let Some(&made) = known.get(&place) {
                        break made;
                    }
                    if hops >= objects.depth_limit() {
                        return Err(PdfError::unended(operation));
                    }
                    hops = hops.saturating_add(1);
                    charge.take(mapped::<(bool, u32, u16), T>(1), operation)?;
                    charge.reserve(&mut path, 1, operation)?;
                    path.push(place);
                    value = Some(overlay.resolve(objects, id)?);
                }
                appearances if !normal => {
                    (value, normal, hops) = (appearances.get(b"N"), true, 0);
                }
                Object::Dictionary(states) => {
                    spend(objects, u64::try_from(states.len()).unwrap_or(u64::MAX))?;
                    break read(states)?;
                }
                Object::Array(_)
                | Object::Boolean(_)
                | Object::Integer(_)
                | Object::Name(_)
                | Object::Null
                | Object::Real(_)
                | Object::Stream(..)
                | Object::String(_) => break read(Dictionary::new())?,
            }
        };
        known.extend(path.into_iter().map(|place| (place, made)));
        charge.reserve(&mut found, 1, operation)?;
        found.push((widget, made));
    }
    Ok(found)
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

/// Sets the text or choice field `field`, of `kind`, in the form `form`, to `value` in `changes`;
/// gives each widget's number with its new normal appearance.
///
/// `V` holds the value; a choice field's `I` goes (ISO 32000-2:2020, 12.7.4.3, 12.7.5.3,
/// 12.7.5.4).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for a comb or rich text field, no `DA`, a `DA` font that cannot be read or a character it does not show, [`ErrorCode::InvalidArgument`] for more characters than `MaxLen` or a value not among the choices, [`ErrorCode::CapabilityMissing`] without rendering; reading and changing, as [`Edits`].
fn filled(
    changes: &mut Changes<'_, '_>,
    (field, kind, form): (&Resolved<'_>, FieldKind, &Object),
    value: &str,
    document: (&Store, &Arc<Overlay>),
) -> Result<Vec<(u32, Object)>, PdfError> {
    let (objects, overlay) = (changes.objects, changes.overlay);
    let operation = objects.operation();
    let flags = field.flags(objects, overlay)?;
    let length = u64::try_from(value.len()).unwrap_or(u64::MAX);
    spend(objects, length)?;
    // The value as a text string, and its lines.
    changes.charge.take(length.saturating_mul(4), operation)?;
    let (stored, listed, selected) = if kind == FieldKind::Text {
        if flags & (COMB | RICH_TEXT) != 0 {
            return Err(PdfError::new(ErrorCode::Unsupported, operation));
        }
        if let Object::Integer(most) = field.inherited(objects, overlay, b"MaxLen")?
            && usize::try_from(most).is_ok_and(|limit| value.chars().count() > limit)
        {
            return Err(PdfError::new(ErrorCode::InvalidArgument, operation));
        }
        (Object::String(text_string(value)), Vec::new(), Vec::new())
    } else {
        picked(changes, (field, kind, flags), value)?
    };
    let shown = selected
        .first()
        .and_then(|&at| listed.get(at))
        .map_or(value, |option| option.1.as_str());
    let top = if let Object::Integer(found) = overlay.entry(objects, field.dictionary(), b"TI")? {
        usize::try_from(found).unwrap_or_default()
    } else {
        0
    };
    let list = (kind == FieldKind::List).then_some((listed.as_slice(), selected.as_slice(), top));
    let style = |key: &[u8]| {
        let own = field.inherited(objects, overlay, key)?;
        if matches!(own, Object::Null) {
            overlay.entry(objects, form, key)
        } else {
            Ok(own)
        }
    };
    let Object::String(appearance) = style(b"DA")? else {
        return Err(PdfError::new(ErrorCode::Unsupported, operation));
    };
    let fonts = overlay.entry(objects, &overlay.entry(objects, form, b"DR")?, b"Font")?;
    let widgets = field.widgets(objects, overlay)?;
    let mut dictionaries = Vec::new();
    changes
        .charge
        .reserve(&mut dictionaries, widgets.len(), operation)?;
    for &widget in &widgets {
        dictionaries.push(overlay.resolve(objects, widget)?);
    }
    let multiline = kind == FieldKind::Text && flags & MULTILINE != 0;
    let drawn = appearances(
        document,
        (&appearance, &fonts, bits(&style(b"Q")?)),
        &dictionaries,
        ((shown, multiline), list),
    )?;
    let mut own = changes.get(field.id())?;
    own.set(b"V", Some(stored));
    if kind != FieldKind::Text {
        own.set(b"I", None);
    }
    changes.set(field.id(), own)?;
    for &widget in &widgets {
        let found = changes.get(widget)?;
        changes.set(widget, found)?;
    }
    Ok(widgets
        .iter()
        .map(|widget| widget.number)
        .zip(drawn)
        .collect())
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

/// The choices `listed`, a choice field's `Opt`: each a text string, its export value and text, or
/// an array of the export value and the text (ISO 32000-2:2020, 12.7.5.4).
///
/// # Errors
///
/// As [`Overlay::direct`]: [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
fn options(
    objects: Objects<'_>,
    overlay: &Overlay,
    listed: Object,
) -> Result<Vec<(String, String)>, PdfError> {
    let Object::Array(items) = listed else {
        return Ok(Vec::new());
    };
    let (mut found, mut charge) = (Vec::new(), objects.memory());
    for item in items {
        spend(objects, 1)?;
        let direct = overlay.direct(objects, item)?;
        let (export, display) = if let Object::Array(pair) = direct {
            let mut parts = pair.into_iter();
            let export = overlay.direct(objects, parts.next().unwrap_or(Object::Null))?;
            (
                export,
                overlay.direct(objects, parts.next().unwrap_or(Object::Null))?,
            )
        } else {
            (direct, Object::Null)
        };
        if let Object::String(bytes) = export {
            let exported = text(&bytes);
            let shown = if let Object::String(own) = display {
                text(&own)
            } else {
                exported.clone()
            };
            charge.reserve(&mut found, 1, objects.operation())?;
            found.push((exported, shown));
        }
    }
    Ok(found)
}

/// The value `value` of the choice field `field`, of `kind` and `flags`, as [`Picked`].
///
/// Each line of a multi-select list's value, else the value, must be an export value of `Opt`,
/// but in a dropdown that allows editing (ISO 32000-2:2020, 12.7.5.4).
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a value not among the choices; as [`options`].
fn picked(
    changes: &mut Changes<'_, '_>,
    (field, kind, flags): (&Resolved<'_>, FieldKind, i64),
    value: &str,
) -> Result<Picked, PdfError> {
    let (objects, overlay) = (changes.objects, changes.overlay);
    let operation = objects.operation();
    let listed = options(
        objects,
        overlay,
        overlay.entry(objects, field.dictionary(), b"Opt")?,
    )?;
    let mut index = BTreeMap::new();
    changes
        .charge
        .take(mapped::<&str, usize>(listed.len()), operation)?;
    for (at, option) in listed.iter().enumerate() {
        spend(objects, 1)?;
        let _first: &mut usize = index.entry(option.0.as_str()).or_insert(at);
    }
    let several = flags & MULTI_SELECT != 0;
    let (mut values, mut selected) = (Vec::new(), Vec::new());
    for one in value.split(|character| several && character == '\n') {
        spend(objects, 1)?;
        match index.get(one) {
            Some(&at) => {
                changes.charge.reserve(&mut selected, 1, operation)?;
                selected.push(at);
            }
            None if kind == FieldKind::Dropdown && flags & EDIT != 0 => {}
            None => return Err(PdfError::new(ErrorCode::InvalidArgument, operation)),
        }
        changes.charge.reserve(&mut values, 1, operation)?;
        values.push(Object::String(text_string(one)));
    }
    selected.sort_unstable();
    selected.dedup();
    let stored = if values.len() == 1 {
        values.pop().unwrap_or(Object::Null)
    } else {
        Object::Array(values)
    };
    Ok((stored, listed, selected))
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
    let form = acro_form(objects, overlay)?;
    let top = if let Object::Array(items) = overlay.entry(objects, &form, b"Fields")? {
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
        xfa: form.get(b"XFA"),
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
    match overlay.entry(objects, &action, b"JS")? {
        Object::String(bytes) => Ok(text(&bytes)),
        Object::Stream(entries, data) => streamed(objects, overlay, (&entries, &data)),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_) => Ok(String::new()),
    }
}

/// The text of the text stream of `entries` and `data`, decoded (ISO 32000-2:2020, 7.9.2.2,
/// 7.9.3).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Malformed`] for a damaged object or data, [`ErrorCode::LimitExceeded`] past the decoded limit or a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::StaleHandle`] once a part's source changed.
fn streamed(
    objects: Objects<'_>,
    overlay: &Overlay,
    (entries, data): (&Dictionary, &Data),
) -> Result<String, PdfError> {
    let (mut decoded, _held) = staged(
        objects,
        overlay,
        as_stored(objects, data)?,
        filters(objects, overlay, entries)?,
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

/// Sets the checkbox or radio group `field` to the state `value` in `changes`: `V`, and each
/// widget's `AS` that state where its normal appearances have it, else `Off`
/// (ISO 32000-2:2020, 12.7.5.2.3, 12.7.5.2.4).
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a state no widget has, other than `Off`; reading and changing, as [`Edits`].
fn toggled(
    changes: &mut Changes<'_, '_>,
    field: &Resolved<'_>,
    value: &str,
) -> Result<(), PdfError> {
    let (objects, overlay) = (changes.objects, changes.overlay);
    let operation = objects.operation();
    let state = value.as_bytes();
    let mut known = state == OFF;
    let widgets = appearing(objects, overlay, (field, &mut changes.charge), |states| {
        let holds = states.iter().any(|entry| entry.0 == state);
        known |= holds;
        Ok(holds)
    })?;
    if !known {
        return Err(PdfError::new(ErrorCode::InvalidArgument, operation));
    }
    let written = u64::try_from(widgets.len())
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let size = u64::try_from(state.len()).unwrap_or(u64::MAX);
    changes
        .charge
        .take(size.saturating_mul(written), operation)?;
    let named = |on: bool| Object::Name(if on { state } else { OFF }.to_vec());
    let mut own = changes.get(field.id())?;
    own.set(b"V", Some(named(true)));
    changes.set(field.id(), own)?;
    for (widget, on) in widgets {
        let mut found = changes.get(widget)?;
        found.set(b"AS", Some(named(on)));
        changes.set(widget, found)?;
    }
    Ok(())
}

/// The unsigned signature field `name`: its object and dictionary (ISO 32000-2:2020, 12.7.5.5).
///
/// The terminal field of that fully qualified name in the document of `store` and `overlay`, as
/// [`list`] lists it, for `operation`; `None` unless a signature field without a value
/// (12.7.4.1, 12.7.4.2).
///
/// # Errors
///
/// As [`read`].
#[cfg(feature = "signing")]
pub(crate) fn unsigned(
    (store, overlay): (&Arc<Store>, &Overlay),
    name: &str,
    operation: &'static str,
) -> Result<Option<(ObjectId, Object)>, PdfError> {
    bounded(store, operation, |objects| {
        let form = read(objects, overlay, store)?;
        for &place in &form.terminals {
            let mut chain = (Vec::new(), objects.memory());
            let mut at = Some(place);
            while let Some(found) = at {
                let &(id, parent) = form.nodes.0.get(found).ok_or_else(|| objects.malformed())?;
                chain.1.reserve(&mut chain.0, 1, operation)?;
                chain.0.push((id, overlay.resolve(objects, id)?));
                at = parent;
            }
            let field = Resolved { chain };
            if field.name(objects, overlay)? == name {
                let open = field.kind(objects, overlay)? == FieldKind::Signature
                    && matches!(field.inherited(objects, overlay, b"V")?, Object::Null);
                return Ok(open.then(|| (field.id(), field.dictionary().clone())));
            }
        }
        Ok(None)
    })
}

/// `given`, a field's value, as text (ISO 32000-2:2020, 7.9.2.2, 7.9.3, 12.7.4.1, 12.7.5).
///
/// A text string's or text stream's, a name's, the text strings of an array joined by line
/// feeds; empty for anything else.
///
/// # Errors
///
/// As [`Overlay::direct`]: [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
fn value(objects: Objects<'_>, overlay: &Overlay, given: Object) -> Result<String, PdfError> {
    Ok(match given {
        Object::String(bytes) => text(&bytes),
        Object::Stream(entries, data) => streamed(objects, overlay, (&entries, &data))?,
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
        | Object::Reference(_) => String::new(),
    })
}
