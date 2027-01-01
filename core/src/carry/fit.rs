//! Carried form fields fitted to the form of the document they are inserted into: names, fonts and
//! defaults (ISO 32000-2:2020, 12.7.3, 12.7.4.2, 12.7.4.3).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use core::ops::Range;

use super::{Carried, Tree, lenient, readable};
use crate::forms::{limited, typed, walk};
use crate::limits::{Charge, mapped};
use crate::metadata::{text, text_string};
use crate::objects::ObjectId;
use crate::overlay::{Dictionary, Object, Overlay};
use crate::store::{Held, Objects, Store};
use crate::stream::Feeder;
use crate::syntax::{Keyword, Reader, Token, write_name};
use crate::used::spend;
use crate::{ErrorCode, PdfError};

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

    /// Renames each top-level field kept whose name `tops` holds to that name, `+` and the lowest
    /// number that makes a name neither `tops` nor the copy holds; adds the copy's names to `tops`
    /// (ISO 32000-2:2020, 12.7.4.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget; reading, as [`Overlay::direct`].
    pub(crate) fn rename(
        &mut self,
        (objects, overlay): (Objects<'_>, &Overlay),
        tops: &mut Taken<'_>,
    ) -> Result<(), PdfError> {
        let operation = objects.operation();
        let (mut charge, mut own) = (objects.memory(), Vec::new());
        for place in self.carried.below(super::TOP) {
            let field = self.carried.tree.field((objects, overlay), place)?;
            if let Object::String(bytes) = lenient(objects, overlay.entry(objects, &field, b"T"))? {
                let name = text(&bytes).into_bytes();
                charge.take(length(&name), operation)?;
                charge.reserve(&mut own, 1, operation)?;
                own.push((place, tops.names.contains(&name), name));
            }
        }
        for entry in &own {
            tops.add(&entry.2, operation)?;
        }
        for (place, _, name) in own.into_iter().filter(|entry| entry.1) {
            let free = tops.free(&name, operation)?;
            let renamed = Object::String(text_string(&String::from_utf8_lossy(&free)));
            self.held.take(
                mapped::<u32, Object>(1).saturating_add(renamed.held()),
                operation,
            )?;
            let _none = self.names.insert(place, renamed);
        }
        Ok(())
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
    ) -> Result<Dictionary, PdfError> {
        let mut found = Dictionary::new();
        let Some(place) = copy.carried.place(number) else {
            return Ok(found);
        };
        for entry in &self.defaults {
            let missing = match field.get(&entry.0) {
                Some(given) => {
                    let value = readable(objects, overlay.direct(objects, given))?;
                    matches!(value, Some(Object::Null))
                }
                None => copy.carried.is_top(place),
            };
            if missing {
                found.push(entry.clone());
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
            let free = taken.free(&name, operation)?;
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

/// Names in use and the next to try for each that is not free.
pub(crate) struct Taken<'doc> {
    /// What these take of the memory budget.
    charge: Charge<'doc>,
    /// The names.
    names: BTreeSet<Vec<u8>>,
    /// The next number to try, by name.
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

    /// `name`, `+` and the lowest number from 1 that makes a name not in use, added.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`] past the memory budget.
    fn free(&mut self, name: &[u8], operation: &'static str) -> Result<Vec<u8>, PdfError> {
        let mut number = self.next.get(name).copied().unwrap_or(1);
        let made = loop {
            let mut tried = name.to_vec();
            tried.extend_from_slice(format!("+{number}").as_bytes());
            number = number.saturating_add(1);
            if !self.names.contains(&tried) {
                break tried;
            }
        };
        self.charge.take(
            mapped::<Vec<u8>, u64>(1).saturating_add(length(name)),
            operation,
        )?;
        let _old = self.next.insert(name.to_vec(), number);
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
    /// The document's catalog.
    pub catalog: (ObjectId, Object),
    /// The names of the fonts of the form and those its `DA`s name.
    pub fonts: Option<Taken<'doc>>,
    /// The form; none without one.
    pub form: Option<Object>,
    /// The names of its top-level fields.
    pub tops: Taken<'doc>,
}

impl<'doc> Target<'doc> {
    /// The form, and the names its fonts take, which it gives away; none without a form.
    pub(crate) fn fonts(&mut self) -> Option<(&Object, Taken<'doc>)> {
        Some((self.form.as_ref()?, self.fonts.take()?))
    }

    /// The form of the document of `objects` and `overlay`, its fields read as
    /// [`Document::fields`](crate::document::Document::fields) reads them, but recording no
    /// deviation.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LossRefused`] for a catalog that is no object or, without `allow_loss`, a form with `XFA`; as [`walk`].
    pub(crate) fn read(
        (objects, overlay): (Objects<'doc>, &Overlay),
        allow_loss: bool,
    ) -> Result<Self, PdfError> {
        let refused = || PdfError::new(ErrorCode::LossRefused, objects.operation());
        let (Some(root), catalog) = overlay.catalog(objects)? else {
            return Err(refused());
        };
        let found = overlay.entry(objects, &catalog, b"AcroForm")?;
        let (mut named, mut tops) = (Taken::new(objects), Taken::new(objects));
        let form = matches!(found, Object::Dictionary(_)).then_some(found);
        if let Some(held) = form.as_ref() {
            if !allow_loss && !matches!(overlay.entry(objects, held, b"XFA")?, Object::Null) {
                return Err(refused());
            }
            limited(objects, |bounded| {
                let reading = (bounded, overlay);
                for (name, _) in listing(reading, held)? {
                    named.add(&name, bounded.operation())?;
                }
                named.name(reading, held)?;
                walk(reading, held, true, &mut |reached| {
                    if bounded.strict() {
                        typed(bounded, reached)?;
                    }
                    named.name(reading, reached.field)?;
                    if reached.parent.is_none()
                        && let Object::String(bytes) =
                            lenient(bounded, overlay.entry(bounded, reached.field, b"T"))?
                    {
                        tops.add(text(&bytes).as_bytes(), bounded.operation())?;
                    }
                    Ok(())
                })
            })?;
        }
        Ok(Self {
            catalog: (root, catalog),
            fonts: Some(named),
            form,
            tops,
        })
    }

    /// The form, as new object `id`, and the catalog it is in: with `fields` after its `Fields`,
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
        id: ObjectId,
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
        let (root, mut catalog) = self.catalog;
        catalog.set(b"AcroForm", Some(Object::Reference(id)));
        Ok([(id, form), (root, catalog)])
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
