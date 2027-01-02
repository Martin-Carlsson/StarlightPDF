//! Interactive forms: fields listed, read and deleted (ISO 32000-2:2020, 12.7).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::sync::Arc;
use core::mem;
use core::ops::ControlFlow;
use core::str;
use std::sync::{Mutex, PoisonError};

use crate::annotations::{UNREAD, kept, page_dictionary, placed, real, tolerated};
use crate::limits::{Charge, OBJECT_SPARE, mapped, reserved};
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
use crate::store::{Bounds, Held, Meter, Objects, Store, work_limit};
use crate::stream::{as_stored, filters, staged};
use crate::syntax::Value;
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

/// Most bytes [`Room`] has, per document.
const SHARED: u64 = 0x200_0000;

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
        self,
        appearances: Vec<(u32, Object)>,
        operation: &'static str,
    ) -> Result<(), PdfError> {
        self.overlay
            .change(self.changed, appearances, operation, |widget, id| {
                let normal = vec![(b"N".to_vec(), Object::Reference(id))];
                widget.set(b"AP", Some(Object::Dictionary(normal)));
            })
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

/// The choices of a field as they are read.
struct Choices<'doc, 'shared> {
    /// What they take of the memory budget.
    charge: Charge<'doc>,
    /// The choices.
    found: Vec<String>,
    /// Whether each comes once.
    once: bool,
    /// Those given that [`Self::shared`] has no room for.
    seen: BTreeSet<String>,
    /// What the listing's fields share.
    shared: &'shared mut Shared,
}

impl Choices<'_, '_> {
    /// Gives `name`, at `place` in the names shared where there.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where it does not fit.
    fn give(
        &mut self,
        name: &str,
        place: Option<u32>,
        operation: &'static str,
    ) -> Result<(), PdfError> {
        if self.once {
            let first = place.map_or_else(
                || !self.seen.contains(name),
                |at| self.shared.names.first(at),
            );
            if !first {
                return Ok(());
            }
            let size = u64::try_from(name.len()).unwrap_or(u64::MAX);
            let entry = mapped::<String, ()>(1).saturating_add(size.saturating_mul(2));
            self.charge.take(entry, operation)?;
            if place.is_none() {
                let _new: bool = self.seen.insert(String::from(name));
            }
        }
        self.charge.reserve(&mut self.found, 1, operation)?;
        self.found.push(String::from(name));
        Ok(())
    }

    /// Gives the names of `found`: an `Opt`'s export values, or the states of normal appearances but
    /// `Off` and those not in UTF-8, which text cannot give (ISO 32000-2:2020, 7.3.5, 12.7.5.2.3,
    /// 12.7.5.4).
    ///
    /// Returns their places, where shared and there is room.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] when memory runs out; as [`options`], [`states`] and [`shows`].
    fn list(
        &mut self,
        from: (Objects<'_>, &Overlay),
        found: Object,
        shared: bool,
    ) -> Result<Option<Vec<u32>>, PdfError> {
        let operation = from.0.operation();
        // In no charge nor room until kept: 4 bytes a name, less than `found` takes.
        let mut list = shared.then(Vec::new);
        let mut one = |choices: &mut Self, name: &str| {
            // Once the room is full no name gains a place, so one in `seen` never has one.
            let place = if shared || choices.once {
                choices.shared.names.place(name, &mut choices.shared.room)
            } else {
                None
            };
            choices.give(name, place, operation)?;
            list = list.take().zip(place).map(|(mut places, at)| {
                places.push(at);
                places
            });
            Ok(())
        };
        if self.once {
            for state in states(from.0, found)? {
                if state.0 != OFF
                    && let Ok(name) = str::from_utf8(&state.0)
                    && shows(from, &state.1)?
                {
                    one(self, name)?;
                }
            }
        } else {
            options(from, &found, |export, _shown| one(self, &export))?;
        }
        Ok(list)
    }

    /// Gives the names of the shared list at `at`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] where they do not fit, [`ErrorCode::LimitExceeded`] out of work.
    fn repeat(&mut self, at: usize, objects: Objects<'_>) -> Result<(), PdfError> {
        let list = self
            .shared
            .names
            .lists
            .get_mut(at)
            .map_or_else(Vec::new, mem::take);
        // A unit a name, no more than reading them took.
        let paid = spend(objects, u64::try_from(list.len()).unwrap_or(u64::MAX));
        let mut names = list.iter();
        let given = paid.and_then(|()| {
            names.try_for_each(|&place| {
                let name = usize::try_from(place)
                    .ok()
                    .and_then(|found| self.shared.names.texts.get(found))
                    .map(|entry| Arc::clone(&entry.0));
                name.map_or(Ok(()), |shown| {
                    self.give(&shown, Some(place), objects.operation())
                })
            })
        });
        if let Some(emptied) = self.shared.names.lists.get_mut(at) {
            *emptied = list;
        }
        given
    }

    /// Gives the states [`toggled`] sets the checkbox or radio group `field` to, but `Off`.
    ///
    /// The names of its widgets' normal appearances, in widget order, each once; none in a form
    /// with `XFA` (ISO 32000-2:2020, 12.7.5.2.3, 12.7.5.2.4, 12.7.9).
    ///
    /// # Errors
    ///
    /// As [`appearing`].
    fn states(
        &mut self,
        (objects, overlay): (Objects<'_>, &Overlay),
        field: &Resolved<'_>,
    ) -> Result<(), PdfError> {
        let xfa = if let Some(known) = self.shared.xfa.as_ref() {
            again(known)
        } else {
            let read = acro_form(objects, overlay)
                .and_then(|form| overlay.entry(objects, &form, b"XFA"))
                .map(|found| !matches!(found, Object::Null));
            if lasts(objects, &read) {
                self.shared.xfa = Some(again(&read));
            }
            read
        };
        if !xfa? {
            let _widgets = appearing((objects, overlay), field, self)?;
        }
        Ok(())
    }
}

impl Reading<()> for Choices<'_, '_> {
    fn read(&mut self, from: (Objects<'_>, &Overlay), found: Object) -> Result<(), PdfError> {
        self.list(from, found, false).map(|_list| ())
    }

    fn step(&mut self, from: (Objects<'_>, &Overlay), place: Place) -> Result<Step<()>, PdfError> {
        let (objects, overlay) = from;
        if let Some(known) = self.shared.steps.get(&place) {
            return Ok(match again(known)? {
                Step::End(list) => {
                    self.repeat(list, objects)?;
                    Step::End(())
                }
                Step::Next(next) => Step::Next(next),
                Step::Past => Step::Past,
            });
        }
        let made = overlay
            .resolve(objects, target(place))
            .and_then(|found| lead((place.0, found), |end| self.list(from, end, true)));
        let lasting = lasts(objects, &made);
        let (kept, given) = match made {
            Ok(Step::End(list)) => (
                list.and_then(|places| self.shared.keep(places))
                    .map(|at| Ok(Step::End(at))),
                Ok(Step::End(())),
            ),
            Ok(Step::Next(next)) => (Some(Ok(Step::Next(next))), Ok(Step::Next(next))),
            Ok(Step::Past) => (Some(Ok(Step::Past)), Ok(Step::Past)),
            Err(error) => (Some(Err(error.again())), Err(error)),
        };
        if let Some(step) = kept.filter(|_| lasting)
            && self
                .shared
                .room
                .take(mapped::<Place, Result<Step<usize>, PdfError>>(1))
        {
            let _older = self.shared.steps.insert(place, step);
        }
        given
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

/// Where a reference stands, which says how what it leads to reads.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Entry {
    /// A widget's `AP`, whose `N` it leads on to.
    Appearances,
    /// The `N` of an `AP`.
    Normal,
    /// A choice field's `Opt`.
    Options,
    /// Any, as far past the others as the depth limit lets a chain lead.
    Past,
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

/// Why [`walk`] or what it gives the fields to fails.
pub(crate) enum Fault {
    /// Anything else.
    Read(PdfError),
    /// The tree loops, under strict, or is nested past the depth limit.
    Tree(PdfError),
}

impl Fault {
    /// Its error.
    fn error(self) -> PdfError {
        match self {
            Self::Read(error) | Self::Tree(error) => error,
        }
    }

    /// The error of pages that would lose the form: [`ErrorCode::LossRefused`], unless `allow_loss`,
    /// for one that cannot be read or runs out of work or memory; else its own.
    pub(crate) fn refused(self, allow_loss: bool) -> PdfError {
        match self {
            Self::Read(error)
                if !allow_loss
                    && matches!(
                        error.code,
                        ErrorCode::BudgetExceeded
                            | ErrorCode::LimitExceeded
                            | ErrorCode::Malformed
                            | ErrorCode::Unsupported
                    ) =>
            {
                PdfError::new(ErrorCode::LossRefused, error.operation)
            }
            Self::Read(_) | Self::Tree(_) => self.error(),
        }
    }
}

impl From<PdfError> for Fault {
    fn from(error: PdfError) -> Self {
        Self::Read(error)
    }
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
    /// The choices of `field`, this one, of `kind`, read with what the document's fields share.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] when memory runs out; as [`led`], but none for an appearance that cannot be read unless strict.
    fn choices(
        &self,
        objects: Objects<'_>,
        field: &Resolved<'_>,
        kind: FieldKind,
    ) -> Result<Vec<String>, PdfError> {
        let button = match kind {
            FieldKind::Button | FieldKind::Signature | FieldKind::Text => return Ok(Vec::new()),
            FieldKind::Checkbox | FieldKind::Radio => true,
            FieldKind::Dropdown | FieldKind::List => false,
        };
        let from = (objects, &*self.overlay);
        let now = (self.overlay.changes(), objects.rebuilt());
        // Not locked while reading, as a source may read a field too.
        let mut shared = self
            .overlay
            .take_fields(now)
            .unwrap_or_else(|| Shared::new(objects));
        shared.names.turn = shared.names.turn.wrapping_add(1);
        let mut choices = Choices {
            charge: objects.memory(),
            found: Vec::new(),
            once: button,
            seen: BTreeSet::new(),
            shared: &mut shared,
        };
        let read = if button {
            choices.states(from, field)
        } else {
            let listed = (Entry::Options, field.dictionary().get(b"Opt"));
            led(from, listed, &mut Met::new(objects), &mut choices)
        };
        let found = read.map(|()| choices.found);
        // One full starts over: what filled it may be of no use to others.
        if !shared.room.full
            && let Some(counted) = objects.counted(shared.room.taken(objects))
        {
            self.overlay.keep_fields(now, shared, counted);
        }
        if button {
            // Out of work is no deviation.
            spend(objects, 1)?;
            tolerated(objects, found, Vec::new())
        } else {
            found
        }
    }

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
    /// UTF-8 as a checkbox's or radio group's, without a damaged one, and none where they cannot be
    /// read within the limits or the form has `XFA`, the JavaScript of `AA`'s `C`, `F` and `V`
    /// actions as text, never run, and the page and displayed rectangle of its first widget
    /// (ISO 32000-2:2020, 12.5.2, 12.6.3, 12.6.4.17, 12.7.4, 12.7.5).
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
            let choices = self.choices(objects, &field, kind)?;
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
            let info = FieldInfo {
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
                value: value(
                    (objects, overlay),
                    &field.inherited(objects, overlay, b"V")?,
                    None,
                )?,
                width: real(x1.saturating_sub(x0)),
                x: real(x0),
                y: real(y0),
            };
            // A page passed over for want of work is no answer.
            spend(objects, 1)?;
            Ok(info)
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
            charge.reserve_as(
                &mut chain,
                1,
                (OBJECT_SPARE, objects.operation(), ErrorCode::BudgetExceeded),
            )?;
            chain.push((id, Rc::new(dictionary)));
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
        // It takes of the memory budget, and a value set outdates it.
        self.listing.0.forget();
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
}

impl Form {
    /// Gives up the page index kept.
    fn forget(&self) {
        *self.pages.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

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
        // One read as work ran out may lack pages.
        spend(objects, 1)?;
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

/// What reads the value of a key of a dictionary, resolved; null when missing.
pub(crate) type Lookup<'read> = dyn Fn(&Object, &[u8]) -> Result<Rc<Object>, PdfError> + 'read;

/// The steps one call took, so that it takes none twice.
struct Met<T> {
    /// Room for them.
    room: Room,
    /// What each reference led to.
    steps: BTreeMap<Place, Step<T>>,
}

impl<T> Met<T> {
    /// None yet.
    fn new(objects: Objects<'_>) -> Self {
        Self {
            room: Room::new(objects),
            steps: BTreeMap::new(),
        }
    }
}

/// Lists of names, each name kept once.
#[derive(Debug)]
struct Names {
    /// Each name's place in [`Self::texts`].
    index: BTreeMap<Arc<str>, u32>,
    /// Each list, as places in [`Self::texts`].
    lists: Vec<Vec<u32>>,
    /// The names, each with the turn that gave it last.
    texts: Vec<(Arc<str>, u64)>,
    /// The turn: one a call.
    turn: u64,
}

impl Names {
    /// Whether this turn gives the name at `place` first.
    fn first(&mut self, place: u32) -> bool {
        usize::try_from(place)
            .ok()
            .and_then(|at| self.texts.get_mut(at))
            .is_some_and(|entry| mem::replace(&mut entry.1, self.turn) != self.turn)
    }

    /// The place of `name`, added where `room` has some for it.
    fn place(&mut self, name: &str, room: &mut Room) -> Option<u32> {
        if let Some(&found) = self.index.get(name) {
            return Some(found);
        }
        let next = u32::try_from(self.texts.len()).ok()?;
        // Twice an entry of `texts`, as it grows, and the counts before a shared name.
        let size = size_of::<[(Arc<str>, u64); 2]>()
            .saturating_add(size_of::<[usize; 2]>())
            .saturating_add(name.len());
        if !room.take(
            mapped::<Arc<str>, u32>(1).saturating_add(u64::try_from(size).unwrap_or(u64::MAX)),
        ) {
            return None;
        }
        let shared = Arc::<str>::from(name);
        self.texts.push((Arc::clone(&shared), 0));
        let _none: Option<u32> = self.index.insert(shared, next);
        Some(next)
    }
}

/// A choice field's value as `V`, its choices, export value and text, and the sorted places of
/// those the value selects.
pub(crate) type Picked = (Object, Vec<(String, String)>, Vec<usize>);

/// A reference: where it stands, and its object's number and generation.
type Place = (Entry, u32, u16);

/// A field [`walk`] reaches.
pub(crate) struct Reached<'walk> {
    /// Its dictionary.
    pub field: &'walk Object,
    /// Its object.
    pub id: ObjectId,
    /// Its `Kids`, where an array.
    pub kids: Option<&'walk [Object]>,
    /// The kind its inherited `FT` and `Ff` give, where known.
    pub kind: Option<FieldKind>,
    /// Its level, 1 at the top.
    pub level: usize,
    /// Its parent's place.
    pub parent: Option<usize>,
    /// How many were reached before it.
    pub place: usize,
    /// Whether none of its `Kids` has a `T`.
    pub terminal: bool,
}

/// What reads the end of a chain of references, for [`led`].
trait Reading<T> {
    /// What it makes of `found`.
    ///
    /// # Errors
    ///
    /// As it reads.
    fn read(&mut self, from: (Objects<'_>, &Overlay), found: Object) -> Result<T, PdfError>;

    /// What the reference at `place` leads to.
    ///
    /// # Errors
    ///
    /// As [`Overlay::resolve`] and [`Self::read`].
    fn step(&mut self, from: (Objects<'_>, &Overlay), place: Place) -> Result<Step<T>, PdfError>;
}

/// A field as it is now: its object and dictionary, then its ancestors', nearest first, and what
/// they take of the memory budget.
pub(crate) struct Resolved<'doc> {
    /// The field and its ancestors, and their charge.
    pub chain: (Vec<(ObjectId, Rc<Object>)>, Charge<'doc>),
}

impl Resolved<'_> {
    /// The field's dictionary.
    pub(crate) fn dictionary(&self) -> &Object {
        self.chain
            .0
            .first()
            .map_or(&Object::Null, |entry| &*entry.1)
    }

    /// Its inherited `Ff`, 0 when none or not an integer (ISO 32000-2:2020, 12.7.4.1).
    ///
    /// # Errors
    ///
    /// As [`Self::inherited`].
    pub(crate) fn flags(&self, objects: Objects<'_>, overlay: &Overlay) -> Result<i64, PdfError> {
        Ok(bits(&self.inherited(objects, overlay, b"Ff")?))
    }

    /// The dictionary of the field, or else of its nearest ancestor, that has `key`; null for none
    /// (ISO 32000-2:2020, 12.7.4.1).
    fn given(&self, key: &[u8]) -> &Object {
        let has = |found: &Object| {
            matches!(*found, Object::Dictionary(ref entries)
                if entries.iter().any(|entry| entry.0 == key))
        };
        self.chain
            .0
            .iter()
            .map(|entry| &*entry.1)
            .find(|&found| has(found))
            .unwrap_or(&Object::Null)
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
        overlay.entry(objects, self.given(key), key)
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

    /// [`Self::inherited`], as `read` reads it.
    ///
    /// # Errors
    ///
    /// As `read`.
    pub(crate) fn looked(&self, read: &Lookup<'_>, key: &[u8]) -> Result<Rc<Object>, PdfError> {
        read(self.given(key), key)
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

    /// Its `Q`, its own, inherited or that of the form `form` (ISO 32000-2:2020, 12.7.4.3).
    ///
    /// # Errors
    ///
    /// As `read`.
    pub(crate) fn quadding(&self, read: &Lookup<'_>, form: &Object) -> Result<i64, PdfError> {
        Ok(bits(&*self.styled(read, form, b"Q")?))
    }

    /// The place of the first line of a list, its `TI`; its `DA`, its own, inherited or that of the
    /// form `form`; and the fonts of the form's `DR` (ISO 32000-2:2020, 12.7.3, 12.7.4.3, 12.7.5.4).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`] for no `DA`; as `read`.
    pub(crate) fn style(
        &self,
        read: &Lookup<'_>,
        form: &Object,
        operation: &'static str,
    ) -> Result<(usize, Vec<u8>, Rc<Object>), PdfError> {
        let top = usize::try_from(bits(&*read(self.dictionary(), b"TI")?)).unwrap_or_default();
        let Object::String(appearance) = Rc::unwrap_or_clone(self.styled(read, form, b"DA")?)
        else {
            return Err(PdfError::new(ErrorCode::Unsupported, operation));
        };
        let fonts = read(&*read(form, b"DR")?, b"Font")?;
        Ok((top, appearance, fonts))
    }

    /// The value of `key` inherited, or else of the form `form` (ISO 32000-2:2020, 12.7.4.3).
    ///
    /// # Errors
    ///
    /// As `read`.
    fn styled(&self, read: &Lookup<'_>, form: &Object, key: &[u8]) -> Result<Rc<Object>, PdfError> {
        let own = self.looked(read, key)?;
        if matches!(*own, Object::Null) {
            read(form, key)
        } else {
            Ok(own)
        }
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

/// Room for what reads keep to save work.
///
/// Outside the memory budget, so that keeping it never makes a call fail.
#[derive(Debug)]
struct Room {
    /// Whether something did not fit; then nothing more does.
    full: bool,
    /// The bytes left.
    left: u64,
}

impl Room {
    /// A quarter of the memory budget, at most [`SHARED`].
    fn new(objects: Objects<'_>) -> Self {
        Self {
            full: false,
            left: SHARED.min(objects.memory().budget() >> 2_u32),
        }
    }

    /// Takes `bytes`; false where they do not fit.
    const fn take(&mut self, bytes: u64) -> bool {
        match self.left.checked_sub(bytes) {
            Some(left) if !self.full => self.left = left,
            Some(_) | None => self.full = true,
        }
        !self.full
    }

    /// The bytes taken, of the room `objects` gave.
    fn taken(&self, objects: Objects<'_>) -> u64 {
        Self::new(objects).left.saturating_sub(self.left)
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

/// What reading a document's fields keeps for the others, on any listing: objects many of them refer
/// to, each read once.
///
/// A call that succeeds gives the same with it as without; near a limit, whether one succeeds may
/// depend on it. It lapses once the document changes or its cross-reference table is rebuilt.
#[derive(Debug)]
pub(crate) struct Shared {
    /// The choices.
    names: Names,
    /// Room for it all.
    room: Room,
    /// What each reference led to, a list by its place in [`Self::names`].
    steps: BTreeMap<Place, Result<Step<usize>, PdfError>>,
    /// Whether the form has `XFA`, once read.
    xfa: Option<Result<bool, PdfError>>,
}

impl Shared {
    /// Keeps `list`; returns its place, where there is room.
    fn keep(&mut self, mut list: Vec<u32>) -> Option<usize> {
        list.shrink_to_fit();
        // Twice an entry of `lists`, as it grows.
        let size = reserved::<u32>(list.len()).saturating_add(reserved::<Vec<u32>>(2));
        self.room.take(size).then(|| {
            self.names.lists.push(list);
            self.names.lists.len().saturating_sub(1)
        })
    }

    /// Nothing yet.
    fn new(objects: Objects<'_>) -> Self {
        Self {
            names: Names {
                index: BTreeMap::new(),
                lists: Vec::new(),
                texts: Vec::new(),
                turn: 0,
            },
            room: Room::new(objects),
            steps: BTreeMap::new(),
            xfa: None,
        }
    }
}

/// Whether a widget's normal appearances have this state.
struct Showing<'state>(&'state [u8]);

impl Reading<bool> for Showing<'_> {
    fn read(&mut self, from: (Objects<'_>, &Overlay), found: Object) -> Result<bool, PdfError> {
        for state in states(from.0, found)? {
            if state.0 == self.0 && shows(from, &state.1)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn step(
        &mut self,
        from: (Objects<'_>, &Overlay),
        place: Place,
    ) -> Result<Step<bool>, PdfError> {
        let found = from.1.resolve(from.0, target(place))?;
        lead((place.0, found), |end| self.read(from, end))
    }
}

/// What a reference leads to.
#[derive(Clone, Copy, Debug)]
enum Step<T> {
    /// The end of the chain, and what was made of it.
    End(T),
    /// The next reference.
    Next(Place),
    /// Past the depth limit.
    Past,
}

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

/// `read` once more.
///
/// # Errors
///
/// As `read`.
fn again<T>(read: &Result<T, PdfError>) -> Result<T, PdfError>
where
    T: Copy,
{
    match *read {
        Ok(found) => Ok(found),
        Err(ref error) => Err(error.again()),
    }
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

/// What `reading` makes of each widget of `field`, in order, from its normal appearances
/// (ISO 32000-2:2020, 12.5.5).
///
/// Each widget comes once however often listed, and what widgets share is read once, so the work
/// grows with the file.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] when memory runs out; as [`led`].
fn appearing<T>(
    from: (Objects<'_>, &Overlay),
    field: &Resolved<'_>,
    reading: &mut impl Reading<T>,
) -> Result<Vec<(ObjectId, T)>, PdfError>
where
    T: Copy,
{
    let (objects, overlay) = from;
    let operation = objects.operation();
    let (mut found, mut listed, mut charge) = (Vec::new(), BTreeSet::new(), objects.memory());
    let mut met = Met::new(objects);
    for widget in field.widgets(objects, overlay)? {
        if listed.contains(&(widget.number, widget.generation)) {
            continue;
        }
        charge.take(mapped::<(u32, u16), ()>(1), operation)?;
        let _new: bool = listed.insert((widget.number, widget.generation));
        let given = overlay.resolve(objects, widget)?.get(b"AP");
        let made = led(from, (Entry::Appearances, given), &mut met, reading)?;
        charge.reserve(&mut found, 1, operation)?;
        found.push((widget, made));
    }
    Ok(found)
}

/// `value` as `Ff` bits: an integer, else 0 (ISO 32000-2:2020, 12.7.4.1).
pub(crate) const fn bits(value: &Object) -> i64 {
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
    limited(store.objects(operation), read)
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
        let mut above = Vec::new();
        for (number, generation) in parents {
            let parent = ObjectId { generation, number };
            let mut node = edits.get(parent)?;
            if !matches!(node, Object::Dictionary(_)) {
                continue;
            }
            if detached(edits, &mut node, (b"Kids", &gone))? {
                let next = match node.get(b"Parent") {
                    Some(Object::Reference(found)) => Some(found),
                    Some(_) | None => None,
                };
                above.push((parent, next));
            }
            edits.set(parent, node)?;
        }
        gone.extend(above.iter().map(|field| held(field.0)));
        level = above;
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
    let read = |owner: &Object, key: &[u8]| overlay.entry(objects, owner, key).map(Rc::new);
    let (stored, listed, selected) = if kind == FieldKind::Text {
        if is_special(kind, flags) {
            return Err(PdfError::new(ErrorCode::Unsupported, operation));
        }
        if let Object::Integer(most) = field.inherited(objects, overlay, b"MaxLen")?
            && usize::try_from(most).is_ok_and(|limit| value.chars().count() > limit)
        {
            return Err(PdfError::new(ErrorCode::InvalidArgument, operation));
        }
        (Object::String(text_string(value)), Vec::new(), Vec::new())
    } else {
        let any = kind == FieldKind::Dropdown && flags & EDIT != 0;
        let choices = read(field.dictionary(), b"Opt")?;
        picked(
            (objects, overlay),
            (&mut changes.charge, false),
            (&choices, flags, any),
            value,
        )?
    };
    let (top, appearance, fonts) = field.style(&read, form, operation)?;
    let mut widgets = field.widgets(objects, overlay)?;
    let mut seen = BTreeSet::new();
    let entries = mapped::<(u32, u16), ()>(widgets.len());
    changes.charge.take(entries, operation)?;
    // Each once however often listed, as each gets an appearance.
    widgets.retain(|widget| seen.insert((widget.number, widget.generation)));
    let mut dictionaries = Vec::new();
    changes
        .charge
        .reserve(&mut dictionaries, widgets.len(), operation)?;
    for &widget in &widgets {
        dictionaries.push(overlay.resolve(objects, widget)?);
    }
    let drawn = appearances(
        document,
        (&appearance, &fonts, field.quadding(&read, form)?),
        &dictionaries,
        shown((kind, flags), value, (&listed, &selected, top)),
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

/// Takes `size` bytes of text read of the memory budget for `charge`, and as much work.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] where they do not fit; as [`spend`].
fn hold(objects: Objects<'_>, charge: &mut Charge<'_>, size: u64) -> Result<(), PdfError> {
    spend(objects, size)?;
    charge.take(size, objects.operation())
}

/// Whether a field of `kind` and `flags` is comb or rich text (ISO 32000-2:2020, 12.7.5.3).
pub(crate) fn is_special(kind: FieldKind, flags: i64) -> bool {
    kind == FieldKind::Text && flags & (COMB | RICH_TEXT) != 0
}

/// The kind of a field whose type is `named` and flags `flags`; none for another type
/// (ISO 32000-2:2020, 12.7.4.1, 12.7.5).
pub(crate) const fn kind(named: &Object, flags: i64) -> Option<FieldKind> {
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

/// Whether reading once more would give `read` again: not where work, memory or the source failed.
fn lasts<T>(objects: Objects<'_>, read: &Result<T, PdfError>) -> bool {
    read.as_ref().err().is_none_or(|error| {
        matches!(
            error.code(),
            ErrorCode::LimitExceeded | ErrorCode::Malformed
        ) && left(objects) > 0
    })
}

/// Where `value`, standing at `entry`, leads: from an `AP` on to its `N`, and from the end as `read`
/// makes it (ISO 32000-2:2020, 12.5.5).
///
/// # Errors
///
/// As `read`.
fn lead<T>(
    (entry, value): (Entry, Object),
    read: impl FnOnce(Object) -> Result<T, PdfError>,
) -> Result<Step<T>, PdfError> {
    if entry == Entry::Past {
        return Ok(Step::Past);
    }
    if let Object::Reference(id) = value {
        return Ok(Step::Next((entry, id.number, id.generation)));
    }
    if entry == Entry::Appearances {
        return lead(
            (Entry::Normal, value.get(b"N").unwrap_or(Object::Null)),
            read,
        );
    }
    read(value).map(Step::End)
}

/// What `reading` makes of what `value`, standing at `entry`, leads to, through references and from
/// an `AP` on to its `N`, each chain as long as [`Overlay::direct`] follows (ISO 32000-2:2020,
/// 7.3.10, 12.5.5).
///
/// # Errors
///
/// As [`Overlay::direct`] and `reading`.
fn led<T>(
    from: (Objects<'_>, &Overlay),
    (entry, value): (Entry, Option<Object>),
    met: &mut Met<T>,
    reading: &mut impl Reading<T>,
) -> Result<T, PdfError>
where
    T: Copy,
{
    let objects = from.0;
    let mut step = lead((entry, value.unwrap_or(Object::Null)), |end| {
        reading.read(from, end)
    })?;
    // The references followed of the chain at `at`.
    let (mut at, mut hops) = (entry, 0_u32);
    loop {
        let mut place = match step {
            Step::End(made) => return Ok(made),
            Step::Next(next) => next,
            Step::Past => return Err(PdfError::unended(objects.operation())),
        };
        if place.0 != at {
            (at, hops) = (place.0, 0);
        }
        if hops == objects.depth_limit() {
            place.0 = Entry::Past;
        }
        hops = hops.saturating_add(1);
        spend(objects, 1)?;
        step = if let Some(&known) = met.steps.get(&place) {
            known
        } else {
            let made = reading.step(from, place)?;
            if met.room.take(mapped::<Place, Step<T>>(1)) {
                let _none: Option<Step<T>> = met.steps.insert(place, made);
            }
            made
        };
    }
}

/// The work left to `objects`.
fn left(objects: Objects<'_>) -> u64 {
    objects.work().map_or(u64::MAX, Meter::left)
}

/// [`bounded`]'s `read` of the objects `unbounded`.
///
/// # Errors
///
/// As [`bounded`].
pub(crate) fn limited<T, E>(
    unbounded: Objects<'_>,
    read: impl FnOnce(Objects<'_>) -> Result<T, E>,
) -> Result<T, E> {
    let bounds = Bounds::lookups();
    bounds.work.set(work_limit(unbounded, 0));
    let objects = unbounded.unchecked().within(&bounds);
    let found = read(objects);
    objects.keep_unpacked();
    found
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

/// Gives `each` the choices `listed`, a choice field's `Opt`.
///
/// Each is a text string, its export value and text, or an array of the export value and the text;
/// the text is null unless given (ISO 32000-2:2020, 12.7.5.4).
///
/// # Errors
///
/// As `each` and [`Overlay::direct`]: [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
fn options(
    (objects, overlay): (Objects<'_>, &Overlay),
    listed: &Object,
    mut each: impl FnMut(String, Object) -> Result<(), PdfError>,
) -> Result<(), PdfError> {
    let Object::Array(ref items) = *listed else {
        return Ok(());
    };
    for item in items {
        spend(objects, 1)?;
        let direct = overlay.direct(objects, item.clone())?;
        let (export, shown) = if let Object::Array(pair) = direct {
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
            each(text(&bytes), shown)?;
        }
    }
    Ok(())
}

/// `error`, met once the fields that pages keep were read; where they are not to be lost, `refused`,
/// [`ErrorCode::LossRefused`] for memory that they ran out of.
pub(crate) fn outgrown(error: PdfError, refused: bool) -> PdfError {
    if refused && error.code == ErrorCode::BudgetExceeded {
        PdfError::new(ErrorCode::LossRefused, error.operation)
    } else {
        error
    }
}

/// The value `value` of a choice field of `flags` and the `Opt` `choices`, as [`Picked`].
///
/// Each line of a multi-select list's value, else the value, must be an export value of `Opt`,
/// unless the field takes `any` (ISO 32000-2:2020, 12.7.5.4). What it takes of the memory budget is
/// `charge`'s, the choices themselves only where `counted`, as [`Field::set_value`] leaves them out.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a value not among the choices; as [`options`].
pub(crate) fn picked(
    (objects, overlay): (Objects<'_>, &Overlay),
    (charge, counted): (&mut Charge<'_>, bool),
    (choices, flags, any): (&Object, i64, bool),
    value: &str,
) -> Result<Picked, PdfError> {
    let operation = objects.operation();
    let (mut listed, mut slots) = (Vec::new(), objects.memory());
    options((objects, overlay), choices, |exported, given| {
        let shown = if let Object::String(own) = given {
            text(&own)
        } else {
            exported.clone()
        };
        if counted {
            let texts = exported.len().saturating_add(shown.len());
            let size = reserved::<(String, String)>(1).saturating_add(reserved::<u8>(texts));
            hold(objects, charge, size)?;
        }
        slots.reserve(&mut listed, 1, operation)?;
        listed.push((exported, shown));
        Ok(())
    })?;
    drop(slots);
    let mut index = BTreeMap::new();
    charge.take(mapped::<&str, usize>(listed.len()), operation)?;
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
                charge.reserve(&mut selected, 1, operation)?;
                selected.push(at);
            }
            None if any => {}
            None => return Err(PdfError::new(ErrorCode::InvalidArgument, operation)),
        }
        charge.reserve(&mut values, 1, operation)?;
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

/// The field tree of the document of `objects` and `overlay`, as [`walk`] reaches it, taken from
/// the memory budget of `store`.
///
/// A terminal field without a known `FT`, inherited, records a deviation and is left out
/// (ISO 32000-2:2020, 12.7.4.1).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for those under strict; as [`walk`].
fn read(objects: Objects<'_>, overlay: &Overlay, store: &Arc<Store>) -> Result<Form, PdfError> {
    let operation = objects.operation();
    let listed = kept(objects, overlay);
    let (mut nodes, mut terminals, mut held) = (Vec::new(), Vec::new(), store.hold(0, operation)?);
    let form = acro_form(objects, overlay)?;
    walk((objects, overlay), &form, false, &mut |reached| {
        held.reserve(&mut nodes, 1, operation)?;
        nodes.push((reached.id, reached.parent));
        if reached.terminal && reached.kind.is_some() {
            held.reserve(&mut terminals, 1, operation)?;
            terminals.push(reached.place);
            Ok(())
        } else {
            typed(objects, reached)
        }
    })
    .map_err(Fault::error)?;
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

/// What the appearances of a field of `kind` and `flags` show of its value `value` and its choices
/// `listed`: text, and whether it wraps, or a list.
///
/// A dropdown shows the text of the choice selected, else its value (ISO 32000-2:2020, 12.7.5.3,
/// 12.7.5.4).
pub(crate) fn shown<'value>(
    (kind, flags): (FieldKind, i64),
    value: &'value str,
    listed: Listed<'value>,
) -> ((&'value str, bool), Option<Listed<'value>>) {
    let (choices, selected, _) = listed;
    let text = selected
        .first()
        .and_then(|&at| choices.get(at))
        .map_or(value, |choice| choice.1.as_str());
    let multiline = kind == FieldKind::Text && flags & MULTILINE != 0;
    (
        (text, multiline),
        (kind == FieldKind::List).then_some(listed),
    )
}

/// Whether the state whose appearance is `value` is one.
///
/// Not where that is null or leads to null or a free or missing object, the same as no entry, nor
/// where it leads to a damaged object or past the depth limit, a deviation (ISO 32000-2:2020,
/// 7.3.7, 7.3.10).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a deviation under strict; reading, as [`stop`], but none for damage.
fn shows(from: (Objects<'_>, &Overlay), value: &Object) -> Result<bool, PdfError> {
    let Object::Reference(mut id) = *value else {
        return Ok(!matches!(*value, Object::Null));
    };
    let objects = from.0;
    // One met before, moved on at each power of two, finds a loop early (Brent, 1980).
    let mut met = id;
    for hop in 1..=objects.depth_limit().saturating_add(1) {
        match stop(from, id) {
            Ok(ControlFlow::Break(shown)) => return Ok(shown),
            Ok(ControlFlow::Continue(next)) if next == met => break,
            Ok(ControlFlow::Continue(next)) => {
                id = next;
                if hop.is_power_of_two() {
                    met = next;
                }
            }
            Err(error) if error.code() == ErrorCode::Malformed && !objects.strict() => break,
            Err(error) => return Err(error),
        }
    }
    objects.deviation("7.3.10", UNREAD, Some(id.number), None)?;
    Ok(false)
}

/// The normal appearances `found` by state; none unless a dictionary of them (ISO 32000-2:2020,
/// 12.5.5).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] out of work.
fn states(objects: Objects<'_>, found: Object) -> Result<Dictionary, PdfError> {
    let Object::Dictionary(states) = found else {
        return Ok(Dictionary::new());
    };
    spend(objects, u64::try_from(states.len()).unwrap_or(u64::MAX))?;
    Ok(states)
}

/// The reference object `id` is, else whether it is one other than null, free or missing
/// (ISO 32000-2:2020, 7.3.10).
///
/// Not read whole, as an appearance may be long.
///
/// # Errors
///
/// As [`Overlay::direct`].
fn stop(
    (objects, overlay): (Objects<'_>, &Overlay),
    id: ObjectId,
) -> Result<ControlFlow<bool, ObjectId>, PdfError> {
    Ok(match overlay.get_entries(objects, id.number, &[])? {
        Some((generation, _)) if generation != id.generation => ControlFlow::Break(false),
        Some((_, Object::Reference(next))) => ControlFlow::Continue(next),
        Some((_, found)) => ControlFlow::Break(!matches!(found, Object::Null)),
        None => match objects.resolve(id)? {
            Value::Reference(next) => ControlFlow::Continue(next),
            Value::Null => ControlFlow::Break(false),
            Value::Array(_)
            | Value::Boolean(_)
            | Value::Dictionary(_)
            | Value::Integer(_)
            | Value::Name(_)
            | Value::Real(_)
            | Value::String(_) => ControlFlow::Break(true),
        },
    })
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

/// The object the reference at `place` is to.
const fn target(place: Place) -> ObjectId {
    ObjectId {
        generation: place.2,
        number: place.1,
    }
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
    let widgets = appearing((objects, overlay), field, &mut Showing(state))?;
    if state != OFF && !widgets.iter().any(|widget| widget.1) {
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

/// Records a deviation where `reached` is a terminal field without a known `FT`
/// (ISO 32000-2:2020, 12.7.4.1).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for one under strict.
pub(crate) fn typed(objects: Objects<'_>, reached: &Reached<'_>) -> Result<(), PdfError> {
    if reached.terminal && reached.kind.is_none() {
        objects.deviation("12.7.4.1", UNTYPED, Some(reached.id.number), None)?;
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
                let counted = (OBJECT_SPARE, operation, ErrorCode::BudgetExceeded);
                chain.1.reserve_as(&mut chain.0, 1, counted)?;
                chain.0.push((id, Rc::new(overlay.resolve(objects, id)?)));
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
/// feeds; empty for anything else. Its texts are taken of the memory budget for `held`, where given.
///
/// # Errors
///
/// As [`Overlay::direct`]: [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once a part's source changed.
pub(crate) fn value(
    (objects, overlay): (Objects<'_>, &Overlay),
    given: &Object,
    mut held: Option<&mut Charge<'_>>,
) -> Result<String, PdfError> {
    let mut count = |found: &str| {
        held.as_mut().map_or(Ok(()), |charge| {
            hold(objects, charge, reserved::<u8>(found.len()))
        })
    };
    let found = match *given {
        Object::String(ref bytes) => text(bytes),
        Object::Stream(ref entries, ref data) => streamed(objects, overlay, (entries, data))?,
        Object::Name(ref bytes) => String::from_utf8_lossy(bytes).into_owned(),
        Object::Array(ref items) => {
            let (mut lines, mut charge) = (Vec::new(), objects.memory());
            for item in items {
                spend(objects, 1)?;
                if let Object::String(bytes) = overlay.direct(objects, item.clone())? {
                    charge.reserve(&mut lines, 1, objects.operation())?;
                    let line = text(&bytes);
                    count(&line)?;
                    lines.push(line);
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
    };
    count(&found)?;
    Ok(found)
}

/// Gives `each` the fields of the document of `objects` and `overlay` whose form is `form`, each
/// once, in tree order.
///
/// From the form's `Fields`, a field is terminal when none of its `Kids` has a `T`. A field reached
/// again is left out and records a deviation, unless `quiet` and not strict (ISO 32000-2:2020,
/// 12.7.3, 12.7.4.1, 12.7.4.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for such a field under strict or a damaged object, [`ErrorCode::LimitExceeded`] for nesting past the depth limit, past a limit or out of work; as `each`; reading, [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::StaleHandle`].
pub(crate) fn walk(
    (objects, overlay): (Objects<'_>, &Overlay),
    form: &Object,
    quiet: bool,
    each: &mut dyn FnMut(&Reached<'_>) -> Result<(), PdfError>,
) -> Result<(), Fault> {
    let operation = objects.operation();
    let top = if let Object::Array(items) = overlay.entry(objects, form, b"Fields")? {
        items
    } else {
        Vec::new()
    };
    let (mut place, mut seen, mut charge) = (0_usize, BTreeSet::new(), objects.memory());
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
            if !quiet || objects.strict() {
                objects
                    .deviation("12.7.4.1", CYCLE, Some(id.number), None)
                    .map_err(Fault::Tree)?;
            }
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
            Some(items)
        } else {
            None
        };
        let mut holds_fields = false;
        for kid in kids.iter().flatten() {
            spend(objects, 1)?;
            if let Object::Reference(found) = *kid
                && overlay.resolve(objects, found)?.get(b"T").is_some()
            {
                holds_fields = true;
                break;
            }
        }
        each(&Reached {
            field: &field,
            id,
            kids: kids.as_deref(),
            kind: kind(&named, bits(&flags)),
            level: stack.len(),
            parent,
            place,
            terminal: !holds_fields,
        })?;
        if holds_fields {
            if stack.len() > depth {
                let error = PdfError::new(ErrorCode::LimitExceeded, operation);
                return Err(Fault::Tree(error));
            }
            let spare = OBJECT_SPARE.saturating_mul(2);
            charge.reserve_as(&mut stack, 1, (spare, operation, ErrorCode::BudgetExceeded))?;
            let below = kids.unwrap_or_default().into_iter();
            stack.push((below, Some(place), named, flags));
        }
        place = place.saturating_add(1);
    }
    Ok(())
}
