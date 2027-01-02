//! Carried form fields fitted to the form of the document they are inserted into: names, fonts and
//! defaults (ISO 32000-2:2020, 12.7.3, 12.7.4.2, 12.7.4.3).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use core::ops::Range;

use super::{Carried, TOP, Tree, count, index, legible, lenient, readable};
use crate::forms::{Fault, Reached, limited, typed, walk};
use crate::limits::{Charge, mapped, reserved};
use crate::metadata::{text, text_string};
use crate::objects::ObjectId;
use crate::overlay::{Dictionary, Object, Overlay};
use crate::store::{Held, Objects, Store};
use crate::stream::Feeder;
use crate::syntax::{Keyword, Reader, Token, write_name};
use crate::used::spend;
use crate::{ErrorCode, PdfError};

/// Work of looking a name up in a large set, beside its bytes: about 150 ns at 5 ns a unit.
const LOOKUP: u64 = 32;

/// What one copy of inserted pages keeps of the source's form.
#[derive(Debug)]
pub(crate) struct Copy {
    /// Its fields and widgets.
    pub carried: Carried,
    /// What the others take of the memory budget.
    pub held: Held,
    /// The new `T` of each top-level field renamed, by place.
    pub names: BTreeMap<u32, Object>,
    /// The new number of each object kept, by the number the import gives it; none in the first
    /// copy, which the import numbers.
    pub numbers: BTreeMap<u32, ObjectId>,
}

impl Copy {
    /// Adds the full names of the fields kept, whose partial ones are in `names`, the source's, to
    /// those of `target`, for the copies after it (ISO 32000-2:2020, 12.7.4.2).
    ///
    /// # Errors
    ///
    /// As [`Self::rename`].
    pub(crate) fn claim(
        &self,
        (unbounded, names): (Objects<'_>, &[Option<Vec<u8>>]),
        target: &mut Target<'_>,
    ) -> Result<(), PdfError> {
        limited(unbounded, |objects| {
            self.each((objects, names), &mut |_, name, full| match name {
                Some(_) => target.known.add(full, objects.operation()),
                None => Ok(()),
            })
        })
    }

    /// Gives `found` each field kept, in tree order: its place and its parent's, its partial name,
    /// where it has one, in `names` unless renamed, and its full name (ISO 32000-2:2020, 12.7.4.2).
    ///
    /// # Errors
    ///
    /// `found`'s; [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::LimitExceeded`] out of work.
    fn each(
        &self,
        (objects, names): (Objects<'_>, &[Option<Vec<u8>>]),
        found: &mut Found<'_>,
    ) -> Result<(), PdfError> {
        let (mut charge, mut kept, mut path) = (objects.memory(), Vec::new(), Path::default());
        let kids = &self.carried.kids.0;
        charge.reserve(&mut kept, kids.len(), objects.operation())?;
        kept.extend(kids.iter().map(|&(parent, place)| (place, parent)));
        kept.sort_unstable();
        for at in kept {
            let renamed = self.names.get(&at.0).and_then(decoded);
            let own = names.get(index(at.0)).and_then(Option::as_deref);
            let name = renamed.as_deref().or(own);
            let full = path.step(at, name);
            spend(objects, length(full).saturating_add(1))?;
            found(at, name, full)?;
        }
        Ok(())
    }

    /// The copy that keeps `carried`, under the import's numbers and names, charged to the document
    /// of `store`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget.
    pub(crate) fn new(
        carried: Carried,
        store: &Arc<Store>,
        operation: &'static str,
    ) -> Result<Self, PdfError> {
        Ok(Self {
            carried,
            held: store.hold(0, operation)?,
            names: BTreeMap::new(),
            numbers: BTreeMap::new(),
        })
    }

    /// Renames each top-level field kept that is or has under it a field of the full name of one
    /// of `target`: to its name, `+` and the lowest number that makes that name no top-level
    /// field's and that of none under it one of `target`; `names` are the partial names of the
    /// source's (ISO 32000-2:2020, 12.7.4.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::LimitExceeded`] out of work.
    pub(crate) fn rename(
        &mut self,
        (unbounded, names): (Objects<'_>, &[Option<Vec<u8>>]),
        target: &mut Target<'_>,
    ) -> Result<(), PdfError> {
        let (all, tops) = (&target.known.names, &mut target.tops);
        if all.is_empty() {
            return Ok(());
        }
        limited(unbounded, |objects| {
            let operation = objects.operation();
            let (mut charge, mut own, mut path) =
                (objects.memory(), Vec::<Top>::new(), Path::default());
            self.each((objects, names), &mut |(place, parent), name, full| {
                let top = parent == TOP;
                // As under any name; that of a top-level field counts for none.
                let under = path.step((place, parent), if top { Some(b"+") } else { name });
                if top {
                    let given = name.unwrap_or_default();
                    charge.take(length(given), operation)?;
                    charge.reserve(&mut own, 1, operation)?;
                    own.push(Top {
                        clashes: false,
                        name: given.to_vec(),
                        place,
                        under: BTreeSet::new(),
                    });
                }
                if let Some(field) = own.last_mut().filter(|_| name.is_some()) {
                    field.clashes |= all.contains(full);
                    let rest = under.get(1..).unwrap_or_default();
                    if !top && !field.under.contains(rest) {
                        charge.take(
                            mapped::<Vec<u8>, ()>(1).saturating_add(length(rest)),
                            operation,
                        )?;
                        let _new: bool = field.under.insert(rest.to_vec());
                    }
                }
                Ok(())
            })?;
            for field in &own {
                tops.add(&field.name, operation)?;
            }
            for field in own.into_iter().filter(|found| found.clashes) {
                let free = tops.free(objects, &field.name, (all, &field.under))?;
                let renamed = Object::String(text_string(&String::from_utf8_lossy(&free)));
                self.held.take(
                    mapped::<u32, Object>(1).saturating_add(renamed.held()),
                    operation,
                )?;
                let _none = self.names.insert(field.place, renamed);
            }
            Ok(())
        })
    }

    /// Numbers each object kept anew by `fresh`, one the import numbers from `base`.
    ///
    /// # Errors
    ///
    /// `fresh`'s; [`ErrorCode::BudgetExceeded`] past the memory budget.
    pub(crate) fn renumber(
        &mut self,
        base: u32,
        fresh: &mut dyn FnMut() -> Result<ObjectId, PdfError>,
        operation: &'static str,
    ) -> Result<(), PdfError> {
        for (number, _) in self.carried.objects() {
            let moved = base.saturating_add(number);
            if !self.numbers.contains_key(&moved) {
                self.held.take(mapped::<u32, ObjectId>(1), operation)?;
                let _none = self.numbers.insert(moved, fresh()?);
            }
        }
        Ok(())
    }
}

/// How carried fields draw in the form of another document as in their own.
#[derive(Debug)]
pub(crate) struct Fit {
    /// The `DA` and `Q` of a field that took the source form's.
    defaults: Dictionary,
    /// The names of fonts renamed.
    fonts: BTreeMap<Vec<u8>, Vec<u8>>,
    /// What these take of the memory budget.
    held: Held,
}

impl Fit {
    /// The `DA` and `Q` of a field that took the source form's, to change for those of the
    /// document.
    pub(crate) fn defaults(&mut self) -> impl Iterator<Item = &mut Object> + '_ {
        self.defaults.iter_mut().map(|entry| &mut entry.1)
    }

    /// Object `number` of the source of `objects` and `overlay`, which `copy` keeps, as `field`,
    /// its name and the fonts of its `DA` renamed.
    ///
    /// # Errors
    ///
    /// Reading, as [`Overlay::direct`].
    pub(crate) fn fitted(
        &self,
        (objects, overlay): (Objects<'_>, &Overlay),
        copy: &Copy,
        (number, mut field): (u32, Object),
    ) -> Result<Object, PdfError> {
        if !self.fonts.is_empty()
            && let Object::String(given) = lenient(objects, overlay.entry(objects, &field, b"DA"))?
            && let Some(renamed) = self.renamed(objects, &given)?
        {
            field.set(b"DA", Some(Object::String(renamed)));
        }
        if let Some(name) = copy
            .carried
            .place(number)
            .and_then(|place| copy.names.get(&place))
        {
            field.set(b"T", Some(name.clone()));
        }
        Ok(field)
    }

    /// The defaults that `field`, object `number` of the source of `objects` and `overlay`, which
    /// `copy` keeps, took there.
    ///
    /// # Errors
    ///
    /// Reading, as [`Overlay::direct`].
    pub(crate) fn missing(
        &self,
        (objects, overlay): (Objects<'_>, &Overlay),
        copy: &Copy,
        (number, field): (u32, &Object),
    ) -> Result<Vec<&(Vec<u8>, Object)>, PdfError> {
        let mut found = Vec::new();
        let Some(place) = copy.carried.place(number) else {
            return Ok(found);
        };
        for entry in &self.defaults {
            let missing = match field.find(&entry.0) {
                Some(&Object::Reference(id)) => {
                    let value = readable(objects, overlay.direct(objects, Object::Reference(id)))?;
                    matches!(value, Some(Object::Null))
                }
                Some(given) => matches!(*given, Object::Null),
                None => copy.carried.is_top(place),
            };
            if missing {
                found.push(entry);
            }
        }
        Ok(found)
    }

    /// How the fields of `tree`, of the document of `from` and `source`, whose `DA`s name the fonts
    /// `named`, fit the form `form` of the document of `objects` and `overlay`, which takes the font
    /// names `taken`; and the fonts that form gains, under their new names.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget; reading, as [`Overlay::direct`].
    pub(crate) fn new(
        (from, source, tree): (Objects<'_>, &Overlay, &Tree),
        (objects, overlay, form): (Objects<'_>, &Overlay, &Object),
        (mut named, mut taken): (Taken<'_>, Taken<'_>),
        store: &Arc<Store>,
    ) -> Result<(Self, Dictionary), PdfError> {
        let operation = objects.operation();
        let mut made = Self::none(store, operation)?;
        let own = Object::Dictionary(tree.form.clone());
        named.name((from, source), &own)?;
        let listed = listing((from, source), &own)?;
        for entry in &listed {
            named.add(&entry.0, operation)?;
        }
        let clashing: Vec<&Vec<u8>> = named.names.intersection(&taken.names).collect();
        let mut clashes = Vec::new();
        named
            .charge
            .reserve(&mut clashes, clashing.len(), operation)?;
        clashes.extend(clashing.into_iter().cloned());
        for name in &named.names {
            taken.add(name, operation)?;
        }
        for name in clashes {
            let free = taken.free(objects, &name, (&BTreeSet::new(), &BTreeSet::new()))?;
            made.held.take(
                mapped::<Vec<u8>, Vec<u8>>(1)
                    .saturating_add(length(&name))
                    .saturating_add(length(&free)),
                operation,
            )?;
            let _none = made.fonts.insert(name, free);
        }
        for (key, none) in [
            (b"DA".as_slice(), Object::String(Vec::new())),
            (b"Q", Object::Integer(0)),
        ] {
            let default = match lenient(from, source.entry(from, &own, key))? {
                // Not the other form's, which it would take without one.
                Object::Null => {
                    let other = readable(objects, overlay.entry(objects, form, key))?;
                    (!matches!(other, Some(Object::Null))).then_some(none)
                }
                Object::String(given) => {
                    Some(Object::String(made.renamed(from, &given)?.unwrap_or(given)))
                }
                other @ (Object::Array(_)
                | Object::Boolean(_)
                | Object::Dictionary(_)
                | Object::Integer(_)
                | Object::Name(_)
                | Object::Real(_)
                | Object::Reference(_)
                | Object::Stream(..)) => Some(other),
            };
            if let Some(value) = default {
                made.held.take(value.held(), operation)?;
                made.defaults.push((key.to_vec(), value));
            }
        }
        let gained = listed
            .into_iter()
            .map(|(name, font)| (made.fonts.get(&name).cloned().unwrap_or(name), font))
            .collect();
        Ok((made, gained))
    }

    /// Nothing changed, charged to the document of `store`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget.
    pub(crate) fn none(store: &Arc<Store>, operation: &'static str) -> Result<Self, PdfError> {
        Ok(Self {
            defaults: Dictionary::new(),
            fonts: BTreeMap::new(),
            held: store.hold(0, operation)?,
        })
    }

    /// The default appearance `given` with its fonts renamed; none where none is.
    ///
    /// # Errors
    ///
    /// As [`fonts`].
    fn renamed(&self, objects: Objects<'_>, given: &[u8]) -> Result<Option<Vec<u8>>, PdfError> {
        let (mut made, mut done) = (Vec::new(), 0);
        fonts(objects, given, &mut |name, place| {
            if let Some(new) = self.fonts.get(&name) {
                let mut written = String::new();
                write_name(&mut written, new);
                made.extend_from_slice(given.get(done..place.start).unwrap_or_default());
                made.extend_from_slice(written.as_bytes());
                done = place.end;
            }
            Ok(())
        })?;
        Ok((done > 0).then(|| {
            made.extend_from_slice(given.get(done..).unwrap_or_default());
            made
        }))
    }
}

/// What is given each field: its place and its parent's, its partial name and its full one.
type Found<'each> = dyn FnMut((u32, u32), Option<&[u8]>, &[u8]) -> Result<(), PdfError> + 'each;

/// The names in the form of a document whose pages are inserted.
pub(crate) struct Names<'doc> {
    /// The partial name of each field, by place; none without one.
    pub fields: Vec<Option<Vec<u8>>>,
    /// The names of the fonts its `DA`s name, and what all take of the memory budget.
    pub fonts: Taken<'doc>,
}

impl<'doc> Names<'doc> {
    /// Adds the partial name of `field`, the next, of the document of `objects` and `overlay`, and the
    /// fonts its `DA` names.
    ///
    /// # Errors
    ///
    /// As [`Taken::name`] and [`partial`].
    pub(super) fn add(
        &mut self,
        (objects, overlay): (Objects<'_>, &Overlay),
        field: &Object,
    ) -> Result<(), PdfError> {
        let operation = objects.operation();
        let name = partial((objects, overlay), field)?;
        let charge = &mut self.fonts.charge;
        charge.take(
            reserved::<u8>(name.as_ref().map_or(0, Vec::capacity)),
            operation,
        )?;
        charge.reserve(&mut self.fields, 1, operation)?;
        self.fields.push(name);
        self.fonts.name((objects, overlay), field)
    }

    /// None yet, charged as `objects` reads.
    pub(crate) const fn new(objects: Objects<'doc>) -> Self {
        Self {
            fields: Vec::new(),
            fonts: Taken::new(objects),
        }
    }
}

/// The full name of each field of a tree, in its order (ISO 32000-2:2020, 12.7.4.2).
#[derive(Default)]
struct Path {
    /// The places of the last field and its ancestors, and where the name of each ends in `name`.
    above: Vec<(u32, usize)>,
    /// The full name of the last.
    name: Vec<u8>,
}

impl Path {
    /// The full name of the field at `place`, of partial name `own` where it has one, under that at
    /// `parent`, as [`Resolved::name`](crate::forms::Resolved::name) joins it.
    fn step(&mut self, (place, parent): (u32, u32), own: Option<&[u8]>) -> &[u8] {
        while self.above.last().is_some_and(|last| last.0 != parent) {
            let _below = self.above.pop();
        }
        self.name
            .truncate(self.above.last().map_or(0, |last| last.1));
        if let Some(name) = own {
            if !self.name.is_empty() {
                self.name.push(b'.');
            }
            self.name.extend_from_slice(name);
        }
        self.above.push((place, self.name.len()));
        &self.name
    }
}

/// Names in use and the next to try for each that is not free.
pub(crate) struct Taken<'doc> {
    /// What these take of the memory budget.
    charge: Charge<'doc>,
    /// The names.
    names: BTreeSet<Vec<u8>>,
    /// The next number to try, by name, or by name and those under it.
    next: BTreeMap<Vec<u8>, u64>,
}

impl<'doc> Taken<'doc> {
    /// Adds `name`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn add(&mut self, name: &[u8], operation: &'static str) -> Result<(), PdfError> {
        if !self.names.contains(name) {
            self.charge.take(
                mapped::<Vec<u8>, ()>(1).saturating_add(length(name)),
                operation,
            )?;
            let _new: bool = self.names.insert(name.to_vec());
        }
        Ok(())
    }

    /// `name`, `+` and the lowest number from 1 that makes a name neither in use nor in `all`, nor
    /// with one of `under` after it in `all`, added.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::LimitExceeded`] out of work.
    fn free(
        &mut self,
        objects: Objects<'_>,
        name: &[u8],
        (all, under): (&BTreeSet<Vec<u8>>, &BTreeSet<Vec<u8>>),
    ) -> Result<Vec<u8>, PdfError> {
        // 0xFF, which UTF-8 never holds, parts the names.
        let mut family = name.to_vec();
        for rest in under {
            family.push(0xFF);
            family.extend_from_slice(rest);
        }
        let next = |key: &[u8]| self.next.get(key).copied().unwrap_or(1);
        // The numbers below the first are in use whatever is under the name.
        let (mut used, mut number) = (next(name), next(name).max(next(&family)));
        let made = loop {
            let mut tried = name.to_vec();
            tried.extend_from_slice(format!("+{number}").as_bytes());
            spend(objects, LOOKUP.saturating_add(length(&tried)))?;
            let taken = self.names.contains(&tried) || all.contains(&tried);
            let free = !taken && !clashes(objects, &tried, (all, under))?;
            if (taken || free) && used == number {
                used = used.saturating_add(1);
            }
            number = number.saturating_add(1);
            if free {
                break tried;
            }
        };
        let operation = objects.operation();
        let following = [(name, used), (family.as_slice(), number)];
        for (key, after) in following
            .into_iter()
            .take(if number == used { 1 } else { 2 })
        {
            self.charge.take(
                mapped::<Vec<u8>, u64>(1).saturating_add(length(key)),
                operation,
            )?;
            let _old = self.next.insert(key.to_vec(), after);
        }
        self.add(&made, operation)?;
        Ok(made)
    }

    /// Adds the fonts the `DA` of `holder`, of the document of `objects` and `overlay`, names.
    ///
    /// # Errors
    ///
    /// As [`Self::add`] and [`fonts`]; reading, as [`Overlay::direct`].
    pub(super) fn name(
        &mut self,
        (objects, overlay): (Objects<'_>, &Overlay),
        holder: &Object,
    ) -> Result<(), PdfError> {
        if let Object::String(given) = lenient(objects, overlay.entry(objects, holder, b"DA"))? {
            fonts(objects, &given, &mut |name, _| {
                self.add(&name, objects.operation())
            })?;
        }
        Ok(())
    }

    /// None yet, charged as `objects` reads.
    pub(crate) const fn new(objects: Objects<'doc>) -> Self {
        Self {
            charge: objects.memory(),
            names: BTreeSet::new(),
            next: BTreeMap::new(),
        }
    }
}

/// The form of a document that fields are inserted into, and what it takes of names.
pub(crate) struct Target<'doc> {
    /// The document's catalog and its object; none where the trailer holds it.
    pub catalog: (Option<ObjectId>, Object),
    /// The names of the fonts of the form and those its `DA`s name.
    pub fonts: Option<Taken<'doc>>,
    /// The form; none without one.
    pub form: Option<Object>,
    /// The full names of its fields, each with a partial name, and of those of the copies before.
    pub known: Taken<'doc>,
    /// The names of the top-level fields carried.
    pub tops: Taken<'doc>,
}

impl<'doc> Target<'doc> {
    /// The form, and the names its fonts take, which it gives away; none without a form.
    pub(crate) fn fonts(&mut self) -> Option<(&Object, Taken<'doc>)> {
        Some((self.form.as_ref()?, self.fonts.take()?))
    }

    /// The form of the document of `objects` and `overlay`, its fields read as
    /// [`Document::fields`](crate::document::Document::fields) reads them, but recording no
    /// deviation; none, with `allow_loss`, where it cannot be read. Where it is their source too,
    /// `own` are its fields as read and their partial names, so that only strict reads them again.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LossRefused`] without `allow_loss` for a form with `XFA`; as [`walk`], with it none for what cannot be read.
    pub(crate) fn read(
        (objects, overlay): (Objects<'doc>, &Overlay),
        own: Option<(&Tree, &[Option<Vec<u8>>])>,
        allow_loss: bool,
    ) -> Result<Option<Self>, Fault> {
        let (root, catalog) = overlay.catalog(objects)?;
        let entry = overlay.entry(objects, &catalog, b"AcroForm");
        let Some(found) = legible(objects, allow_loss, entry)? else {
            return Ok(None);
        };
        let (mut named, mut known) = (Taken::new(objects), Taken::new(objects));
        let mut path = Path::default();
        let form = matches!(found, Object::Dictionary(_)).then_some(found);
        if let Some(held) = form.as_ref() {
            if !allow_loss && !matches!(overlay.entry(objects, held, b"XFA")?, Object::Null) {
                return Err(PdfError::new(ErrorCode::LossRefused, objects.operation()).into());
            }
            let read = limited(objects, |bounded| {
                let mut fill = || -> Result<(), Fault> {
                    let reading = (bounded, overlay);
                    for (name, _) in listing(reading, held)? {
                        named.add(&name, bounded.operation())?;
                    }
                    named.name(reading, held)?;
                    // The form gains no font that its fields' `DA`s name and it lacks.
                    if let Some((tree, names)) = own.filter(|_| !bounded.strict()) {
                        for (at, (node, name)) in (0..).zip(tree.nodes.iter().zip(names)) {
                            let full = path.step((at, node.parent), name.as_deref());
                            spend(bounded, length(full).saturating_add(1))?;
                            if name.is_some() {
                                known.add(full, bounded.operation())?;
                            }
                        }
                        return Ok(());
                    }
                    let mut each = |reached: &Reached<'_>| {
                        if bounded.strict() {
                            typed(bounded, reached)?;
                        }
                        named.name(reading, reached.field)?;
                        let at = (count(reached.place), reached.parent.map_or(TOP, count));
                        let name = partial(reading, reached.field)?;
                        let full = path.step(at, name.as_deref());
                        spend(bounded, length(full))?;
                        if name.is_some() {
                            known.add(full, bounded.operation())?;
                        }
                        Ok(())
                    };
                    walk(reading, held, true, &mut each, &mut |_| Ok(()))
                };
                legible(bounded, allow_loss, fill())
            })?;
            if read.is_none() {
                return Ok(None);
            }
        }
        Ok(Some(Self {
            catalog: (root, catalog),
            fonts: Some(named),
            form,
            known,
            tops: Taken::new(objects),
        }))
    }

    /// The form, as new object `id`, and the catalog it is in, object `root`: with `fields` after its `Fields`,
    /// `order` after its `CO`, `fonts` and a true `NeedAppearances` of `own`, the form of the
    /// fields; without one, all of `own` (ISO 32000-2:2020, 12.7.3).
    ///
    /// # Errors
    ///
    /// Reading, as [`Overlay::direct`].
    pub(crate) fn with(
        self,
        reading: (Objects<'_>, &Overlay),
        own: &Object,
        (fonts, fields, order): (Object, Vec<Object>, Vec<Object>),
        (id, root): (ObjectId, ObjectId),
    ) -> Result<[(ObjectId, Object); 2], PdfError> {
        let (objects, overlay) = reading;
        let mut form = self.form.unwrap_or_else(|| own.clone());
        if let Some(needed) = own.get(b"NeedAppearances") {
            form.set(b"NeedAppearances", Some(needed));
        }
        for (key, more) in [(b"Fields".as_slice(), fields), (b"CO", order)] {
            if !more.is_empty() {
                let read = overlay.entry(objects, &form, key);
                let had = if key == b"CO" {
                    lenient(objects, read)?
                } else {
                    read?
                };
                let mut items = if let Object::Array(found) = had {
                    found
                } else {
                    Vec::new()
                };
                items.extend(more);
                form.set(key, Some(Object::Array(items)));
            }
        }
        if let Object::Dictionary(more) = fonts
            && !more.is_empty()
        {
            let mut all = listing(reading, &form)?;
            all.extend(more);
            let mut resources = lenient(objects, overlay.entry(objects, &form, b"DR"))?;
            if !matches!(resources, Object::Dictionary(_)) {
                resources = Object::Dictionary(Dictionary::new());
            }
            resources.set(b"Font", Some(Object::Dictionary(all)));
            form.set(b"DR", Some(resources));
        }
        let mut catalog = self.catalog.1;
        catalog.set(b"AcroForm", Some(Object::Reference(id)));
        Ok([(id, form), (root, catalog)])
    }
}

/// A top-level field kept, as it was.
struct Top {
    /// Whether it or a field under it has the full name of one of the target.
    clashes: bool,
    /// Its name; empty for none.
    name: Vec<u8>,
    /// Its place.
    place: u32,
    /// What the full name of each field under it has after its own.
    under: BTreeSet<Vec<u8>>,
}

/// Whether `all` holds `name` with one of `under`, each from a period on, after it; in as many steps
/// as the fewer of `under` and those of `all` under `name`.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] out of work.
fn clashes(
    objects: Objects<'_>,
    name: &[u8],
    (all, under): (&BTreeSet<Vec<u8>>, &BTreeSet<Vec<u8>>),
) -> Result<bool, PdfError> {
    let whole = |rest: &[u8]| [name, rest].concat();
    let from = whole(b".");
    let mut held = all
        .range(from.clone()..)
        .take_while(|found| found.starts_with(&from));
    for rest in under {
        let Some(found) = held.next() else {
            break;
        };
        let tried = whole(rest);
        spend(objects, LOOKUP.saturating_add(length(&tried)))?;
        if all.contains(&tried)
            || found
                .get(name.len()..)
                .is_some_and(|after| under.contains(after))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The partial name that `value`, a `T`, gives; none where no string (ISO 32000-2:2020, 12.7.4.2).
fn decoded(value: &Object) -> Option<Vec<u8>> {
    if let Object::String(ref bytes) = *value {
        Some(text(bytes).into_bytes())
    } else {
        None
    }
}

/// Gives `found` the name of each font a `Tf` of the default appearance `given` sets, and its place
/// there; a malformed end ends it (ISO 32000-2:2020, 12.7.4.3).
///
/// # Errors
///
/// `found`'s; [`ErrorCode::LimitExceeded`] out of work.
fn fonts(
    objects: Objects<'_>,
    given: &[u8],
    found: &mut dyn FnMut(Vec<u8>, Range<usize>) -> Result<(), PdfError>,
) -> Result<(), PdfError> {
    let mut reader = Reader::new(Feeder::new(Box::new(given)), 0, objects.operation());
    reader.set_content();
    // The last name, its place and whether a number, its size, came after it.
    let mut last = None;
    while reader.skip_space().is_ok() {
        let start = reader.position();
        let Ok(Some(token)) = reader.next_token() else {
            break;
        };
        spend(objects, 1)?;
        last = match (token, last.take()) {
            (Token::Name(name), _) => Some((name, (start, reader.position()), false)),
            (Token::Integer(_) | Token::Real(_), Some((name, place, false))) => {
                Some((name, place, true))
            }
            (Token::Keyword(Keyword::Other), Some((name, (from, until), true)))
                if reader.word() == b"Tf" =>
            {
                let place = |at: u64| usize::try_from(at).unwrap_or(usize::MAX);
                found(name, place(from)..place(until))?;
                None
            }
            _ => None,
        };
    }
    Ok(())
}

/// The bytes of `name`.
fn length(name: &[u8]) -> u64 {
    u64::try_from(name.len()).unwrap_or(u64::MAX)
}

/// The fonts of the `DR` of `form`, of the document of `objects` and `overlay`, as written
/// (ISO 32000-2:2020, 12.7.3).
///
/// # Errors
///
/// As [`Overlay::direct`]: [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn listing(
    (objects, overlay): (Objects<'_>, &Overlay),
    form: &Object,
) -> Result<Dictionary, PdfError> {
    let resources = lenient(objects, overlay.entry(objects, form, b"DR"))?;
    Ok(
        match lenient(objects, overlay.entry(objects, &resources, b"Font"))? {
            Object::Dictionary(fonts) => fonts,
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => Dictionary::new(),
        },
    )
}

/// The partial name of `field`, of the document of `objects` and `overlay`; none without one
/// (ISO 32000-2:2020, 12.7.4.2).
///
/// # Errors
///
/// As [`lenient`]; reading, as [`Overlay::direct`].
fn partial(
    (objects, overlay): (Objects<'_>, &Overlay),
    field: &Object,
) -> Result<Option<Vec<u8>>, PdfError> {
    lenient(objects, overlay.entry(objects, field, b"T")).map(|found| decoded(&found))
}
