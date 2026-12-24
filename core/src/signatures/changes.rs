//! What changed in a file after a signature (ISO 32000-2:2020, 12.8.2.2).

use alloc::collections::BTreeSet;
use core::cell::Cell;

use crate::limits::{Charge, mapped};
use crate::objects::{ObjectId, XrefEntry, XrefKind};
use crate::overlay::{Dictionary, Object};
use crate::pull;
use crate::signatures::{ChangeStatus, level};
use crate::store::{self, Objects};
use crate::stream::stored_data;
use crate::syntax::{At, Value};
use crate::xref::{self, Linked};
use crate::{ErrorCode, PdfError};

/// Keys the catalog may change in: the form, as [`FORM`] allows, and the metadata
/// (ISO 32000-2:2020, 7.7.2).
const CATALOG: [&[u8]; 2] = [b"AcroForm", b"Metadata"];

/// Keys a field or widget may change in when filled or signed (ISO 32000-2:2020, 12.5.2,
/// 12.7.4.1).
const FIELD: [&[u8]; 4] = [b"AP", b"AS", b"M", b"V"];

/// Keys the form may change in, `Fields` only gaining signature fields (ISO 32000-2:2020,
/// 12.7.3).
const FORM: [&[u8]; 4] = [b"DR", b"Fields", b"NeedAppearances", b"SigFlags"];

/// Keys a page may change in (ISO 32000-2:2020, 7.7.3.3).
const PAGE: [&[u8]; 1] = [b"Annots"];

/// Bytes of stream data compared at a time.
const PIECE: usize = 4096;

/// Work per cross-reference section a lookup may read.
const SECTION_WORK: u64 = 32;

/// What the later sections change of the signed revision's objects.
struct Changed {
    /// The numbers of objects in use only after it.
    added: BTreeSet<u32>,
    /// The objects in use in it and no longer as they were there, each with its entry there.
    objects: Vec<(u32, XrefEntry)>,
}

/// The signed revision and the file as it is, compared under the `DocMDP` permission
/// `permission`.
#[derive(Clone, Copy)]
struct Comparison<'store> {
    /// The file as it is.
    new: View,
    /// The objects, read from the source.
    objects: Objects<'store>,
    /// The signed revision.
    old: View,
    /// `P`: 2 or 3.
    permission: u8,
}

/// The objects the signed revision names from its trailer, catalog and form, by number.
struct Named {
    /// The catalog.
    catalog: ObjectId,
    /// The form, where indirect.
    form: Option<u32>,
    /// The document information dictionary.
    info: Option<u32>,
    /// The form's `Fields`, where indirect.
    list: Option<u32>,
    /// The metadata stream.
    metadata: Option<u32>,
    /// The form's `DR`, where indirect.
    resources: Option<u32>,
}

/// The file's sections after the signed revision, and its.
struct Revisions {
    /// The trailer of the file as it is.
    current: At,
    /// The subsections the later sections declare: first object number and count.
    ranges: Vec<(u64, u64)>,
    /// The sections, later and signed, a lookup may read.
    sections: u64,
    /// The signed revision's newest section.
    signed: u64,
    /// Its trailer.
    trailer: At,
}

/// The objects the signed revision's field and page trees give a role, by number.
struct Roles<'store> {
    /// Its pages' annotations.
    annotations: BTreeSet<u32>,
    /// Its pages' `Annots` arrays held as objects.
    arrays: BTreeSet<u32>,
    /// Its fields and widgets.
    fields: BTreeSet<u32>,
    /// What the sets take from the memory budget.
    held: Charge<'store>,
    /// Its page tree nodes, pages included.
    nodes: BTreeSet<u32>,
    /// Its pages.
    pages: BTreeSet<u32>,
}

/// Objects as of the section at `newest`, which a lookup reads at most `sections` of, those at or
/// past `end` refused.
#[derive(Clone, Copy)]
struct View {
    /// Where the bytes read end.
    end: Option<u64>,
    /// The newest section.
    newest: u64,
    /// The sections a lookup may read.
    sections: u64,
}

/// Adds to `found` the entries reading object `id` as of `view` needs, its object stream's
/// included: whether it is in use there.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for one at or past the view's end or a damaged section, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for a cross-reference stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
fn add(
    objects: Objects<'_>,
    view: View,
    id: ObjectId,
    found: &mut Vec<XrefEntry>,
) -> Result<bool, PdfError> {
    let Some(entry) = live(objects, view, id.number)? else {
        return Ok(false);
    };
    let inside =
        |at: &XrefEntry| at.kind == XrefKind::InUse && view.end.is_none_or(|end| at.offset < end);
    match entry.kind {
        XrefKind::InUse if entry.generation != id.generation => return Ok(false),
        XrefKind::InUse if !inside(&entry) => return Err(objects.malformed()),
        XrefKind::Compressed if id.generation != 0 => return Ok(false),
        XrefKind::Compressed => {
            let stream = live(objects, view, entry.stream)?
                .filter(inside)
                .ok_or_else(|| objects.malformed())?;
            found.push(stream);
        }
        XrefKind::Free | XrefKind::InUse => {}
    }
    found.push(entry);
    Ok(true)
}

/// Whether the change to object `number`, in use as `old` in the signed revision, is allowed.
///
/// It must be an object the signed revision gives a role, changed or freed as that role may be;
/// `roles` are found once.
///
/// # Errors
///
/// As [`compared`].
fn allowed<'store>(
    comparison: Comparison<'store>,
    named: &Named,
    roles: &mut Option<Roles<'store>>,
    (number, old): (u32, XrefEntry),
) -> Result<bool, PdfError> {
    let objects = comparison.objects;
    let generation = match old.kind {
        XrefKind::Compressed | XrefKind::Free => 0,
        XrefKind::InUse => old.generation,
    };
    let id = ObjectId { generation, number };
    let Some(before) = read(objects, comparison.old, id)? else {
        return Ok(false);
    };
    let after = read(objects, comparison.new, id)?;
    if let Some(ref now) = after {
        if unchanged(comparison, id, (&before, now))? {
            return Ok(true);
        }
        let found = Some(number);
        if (number == named.catalog.number && catalog_allowed(comparison, (&before, now))?)
            || (found == named.form && form_allowed(comparison, (&before, now))?)
            || (found == named.list && gained(comparison, (&before, now), false)?)
            || [named.info, named.metadata, named.resources].contains(&found)
        {
            return Ok(true);
        }
    }
    if roles.is_none() {
        *roles = Some(walked(comparison, named.catalog)?);
    }
    let Some(ref found) = *roles else {
        return Ok(false);
    };
    let field = found.fields.contains(&number);
    let annotation = comparison.permission == 3 && !field && found.annotations.contains(&number);
    let Some(ref now) = after else {
        return Ok(annotation);
    };
    Ok(annotation
        || (field && same_except(objects, (&before, now), &FIELD)?)
        || (found.pages.contains(&number) && page_allowed(comparison, (&before, now))?)
        || (found.arrays.contains(&number)
            && (comparison.permission == 3 || gained(comparison, (&before, now), true)?)))
}

/// The `DocMDP` permission `P` that applies to the signature dictionary, object `signature`.
///
/// It is read as of the signed revision `old`: its own, else that of the signature the catalog,
/// object `catalog`, names in `Perms` as `DocMDP` there (ISO 32000-2:2020, 12.8.2.2, 12.8.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] where the signed revision does not hold the dictionary; as
/// [`compared`].
fn applying(
    objects: Objects<'_>,
    old: View,
    signature: ObjectId,
    catalog: ObjectId,
) -> Result<Option<u8>, PdfError> {
    let own = read(objects, old, signature)?.ok_or_else(|| objects.malformed())?;
    if let Some(found) = permission(objects, old, &own)? {
        return Ok(Some(found));
    }
    let root = read(objects, old, catalog)?.unwrap_or(Object::Null);
    let permissions = resolved(objects, old, root.get(b"Perms").unwrap_or(Object::Null))?;
    let certifying = resolved(
        objects,
        old,
        permissions.get(b"DocMDP").unwrap_or(Object::Null),
    )?;
    permission(objects, old, &certifying)
}

/// Whether the catalog changed only in its form, as [`form_allowed`] allows, and its metadata.
///
/// # Errors
///
/// As [`compared`].
fn catalog_allowed(
    comparison: Comparison<'_>,
    (before, now): (&Object, &Object),
) -> Result<bool, PdfError> {
    let objects = comparison.objects;
    if !same_except(objects, (before, now), &CATALOG)? {
        return Ok(false);
    }
    let (was, is) = (
        before.get(b"AcroForm").unwrap_or(Object::Null),
        now.get(b"AcroForm").unwrap_or(Object::Null),
    );
    if same(objects, (&was, &is))? {
        return Ok(true);
    }
    form_allowed(
        comparison,
        (
            &resolved(objects, comparison.old, was)?,
            &resolved(objects, comparison.new, is)?,
        ),
    )
}

/// The objects the later sections list that were in use in the signed revision and are no longer
/// as they were there, and those in use only now.
///
/// # Errors
///
/// As [`compared`].
fn changed(
    comparison: Comparison<'_>,
    ranges: &mut [(u64, u64)],
    held: &mut Charge<'_>,
) -> Result<Changed, PdfError> {
    let objects = comparison.objects;
    ranges.sort_unstable();
    let mut found = Changed {
        added: BTreeSet::new(),
        objects: Vec::new(),
    };
    let mut next = 0_u64;
    for &(first, count) in &*ranges {
        let end = first.saturating_add(count);
        for listed in first.max(next)..end {
            let Ok(number) = u32::try_from(listed) else {
                return Ok(found);
            };
            let Some(old) = live(objects, comparison.old, number)? else {
                if live(objects, comparison.new, number)?.is_some() {
                    held.take(mapped::<u32, ()>(1), objects.operation())?;
                    let _new = found.added.insert(number);
                }
                continue;
            };
            if live(objects, comparison.new, number)? != Some(old) {
                held.reserve(&mut found.objects, 1, objects.operation())?;
                found.objects.push((number, old));
            }
        }
        next = next.max(end);
    }
    Ok(found)
}

/// What changed in the source of `objects` after the signed bytes, which end at `end`, of the
/// signature dictionary, object `signature` where indirect.
///
/// [`ChangeStatus::Unchanged`] when the signed bytes end the file; else as [`compared`] finds,
/// [`ChangeStatus::Disallowed`] where the signed revision or the dictionary in it cannot be read.
///
/// # Errors
///
/// As [`compared`] but [`ErrorCode::Malformed`].
pub(crate) fn changes(
    objects: Objects<'_>,
    end: Option<u64>,
    signature: Option<ObjectId>,
) -> Result<ChangeStatus, PdfError> {
    let length = objects.file_length()?;
    if end == Some(length) {
        return Ok(ChangeStatus::Unchanged);
    }
    let allowed = match (end, signature) {
        (Some(signed), Some(id)) if signed < length => match compared(objects, signed, id) {
            Err(error) if error.code() == ErrorCode::Malformed => false,
            found => found?,
        },
        (Some(_) | None, _) => false,
    };
    Ok(if allowed {
        ChangeStatus::Allowed
    } else {
        ChangeStatus::Disallowed
    })
}

/// Whether the `DocMDP` permission of the signature dictionary, object `signature`, as of the
/// signed revision allows every change after the signed bytes, which end at `end` (ISO
/// 32000-2:2020, 7.5.6, 12.8.2.2).
///
/// The signed revision is that whose `startxref` the signed bytes end with, which must be the
/// newest section before `end` along the `Prev` chain.
///
/// Without a permission every change is allowed, under `P` 1 none. Under `P` 2 or 3 new objects
/// are free unless an object the signed revision reaches refers to them. Fields and widgets may change in [`FIELD`], the form in [`FORM`] and
/// the catalog in [`CATALOG`], the form's `Fields` and pages' `Annots` only gaining new signature
/// fields and their widgets; the metadata and information dictionary freely. Under `P` 3 also
/// pages in `Annots`, `Annots` arrays freely, and annotations but widgets changed or freed. The
/// trailer's `Root` stays. A repaired file has no signed revision.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged section, trailer or object, or a signed revision that
/// reads past `end`, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
fn compared(objects: Objects<'_>, end: u64, signature: ObjectId) -> Result<bool, PdfError> {
    if objects.rebuilt() {
        return Ok(false);
    }
    let left = Cell::new(store::work_limit(objects, 0));
    let worked = objects.worked(&left);
    let mut held = worked.memory();
    let Some(mut revisions) = revisions(worked, end, &mut held)? else {
        return Ok(false);
    };
    let root = |trailer| {
        worked
            .get(trailer, b"Root")
            .map(|found| found.as_ref().and_then(Value::reference))
    };
    let (Some(catalog), Some(current)) = (root(revisions.trailer)?, root(revisions.current)?)
    else {
        return Ok(false);
    };
    let old = View {
        end: Some(end),
        newest: revisions.signed,
        sections: revisions.sections,
    };
    let permission = match applying(worked, old, signature, catalog)? {
        None => return Ok(true),
        Some(found @ (2 | 3)) => found,
        Some(_) => return Ok(false),
    };
    if catalog != current {
        return Ok(false);
    }
    let comparison = Comparison {
        new: View {
            end: None,
            newest: worked.newest(),
            sections: revisions.sections,
        },
        objects: worked,
        old,
        permission,
    };
    let changes = changed(comparison, &mut revisions.ranges, &mut held)?;
    if !changes.added.is_empty() && filled(comparison, catalog, &changes.added)? {
        return Ok(false);
    }
    if changes.objects.is_empty() {
        return Ok(true);
    }
    let named = named(comparison, revisions.trailer, catalog)?;
    let mut roles = None;
    for &change in &changes.objects {
        if !allowed(comparison, &named, &mut roles, change)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The entries reading object `id` as of `view` needs, sorted, its object stream's and, with
/// `length`, its `Length`'s included; none where it is not in use there.
///
/// # Errors
///
/// As [`add`]; reading, [`ErrorCode::Malformed`] for a damaged object.
fn entries(
    objects: Objects<'_>,
    view: View,
    id: ObjectId,
    length: bool,
) -> Result<Option<Vec<XrefEntry>>, PdfError> {
    let mut found = Vec::new();
    if !add(objects, view, id, &mut found)? {
        return Ok(None);
    }
    if length {
        let through = objects.through(&found);
        let target = if let Some(mut reader) = through.located(id)?
            && let Some(dictionary) = reader.value(objects.depth_limit())?.dictionary()
            && let Some(Value::Reference(named)) = through.get(dictionary, b"Length")?
        {
            Some(named)
        } else {
            None
        };
        if let Some(named) = target {
            let _used = add(objects, view, named, &mut found)?;
        }
    }
    found.sort_unstable_by_key(|entry| entry.number);
    found.dedup_by_key(|entry| entry.number);
    Ok(Some(found))
}

/// Whether an object the signed revision reaches from the catalog, object `catalog`, refers to a
/// number in `added`, of objects in use only after it: a reference that dangled when signed.
///
/// # Errors
///
/// As [`compared`].
fn filled(
    comparison: Comparison<'_>,
    catalog: ObjectId,
    added: &BTreeSet<u32>,
) -> Result<bool, PdfError> {
    let (objects, old) = (comparison.objects, comparison.old);
    let operation = objects.operation();
    let mut held = objects.memory();
    let (mut seen, mut pending, mut found) = (BTreeSet::new(), Vec::new(), Vec::new());
    held.take(mapped::<u32, ()>(1), operation)?;
    let _catalog = seen.insert(catalog.number);
    held.reserve(&mut pending, 1, operation)?;
    pending.push(catalog);
    while let Some(id) = pending.pop() {
        let Some(object) = read(objects, old, id)? else {
            continue;
        };
        found.clear();
        references(&object, &mut found, (&mut held, operation))?;
        for &to in &found {
            if added.contains(&to.number) {
                return Ok(true);
            }
            if seen.contains(&to.number) {
                continue;
            }
            held.take(mapped::<u32, ()>(1), operation)?;
            let _seen = seen.insert(to.number);
            held.reserve(&mut pending, 1, operation)?;
            pending.push(to);
        }
    }
    Ok(false)
}

/// Whether the form, absent as an empty one, changed only in [`FORM`], its `Fields` only gaining
/// new signature fields.
///
/// # Errors
///
/// As [`compared`].
fn form_allowed(
    comparison: Comparison<'_>,
    (before, now): (&Object, &Object),
) -> Result<bool, PdfError> {
    let objects = comparison.objects;
    let empty = Object::Dictionary(Vec::new());
    let absent = |form: &Object| matches!(*form, Object::Null);
    let was = if absent(before) { &empty } else { before };
    let is = if absent(now) { &empty } else { now };
    if !same_except(objects, (was, is), &FORM)? {
        return Ok(false);
    }
    let (old, new) = (
        was.get(b"Fields").unwrap_or(Object::Null),
        is.get(b"Fields").unwrap_or(Object::Null),
    );
    Ok(same(objects, (&old, &new))?
        || gained(
            comparison,
            (
                &resolved(objects, comparison.old, old)?,
                &resolved(objects, comparison.new, new)?,
            ),
            false,
        )?)
}

/// Whether array `now` is array `before`, null as empty, with only new objects added that are
/// signature fields, or with `widgets` their widgets.
///
/// # Errors
///
/// As [`compared`].
fn gained(
    comparison: Comparison<'_>,
    (before, now): (&Object, &Object),
    widgets: bool,
) -> Result<bool, PdfError> {
    let objects = comparison.objects;
    let (Some(was), Some(is)) = (items(before), items(now)) else {
        return Ok(false);
    };
    let mut kept = was.iter().peekable();
    for item in is {
        if let Some(next) = kept.peek()
            && same(objects, (next, item))?
        {
            let _matched = kept.next();
            continue;
        }
        let Object::Reference(id) = *item else {
            return Ok(false);
        };
        if live(objects, comparison.old, id.number)?.is_some() {
            return Ok(false);
        }
        let Some(added) = read(objects, comparison.new, id)? else {
            return Ok(false);
        };
        if !signature(comparison, added, widgets)? {
            return Ok(false);
        }
    }
    Ok(kept.next().is_none())
}

/// The items of `array`, none for null; `None` when it is neither.
fn items(array: &Object) -> Option<&[Object]> {
    match *array {
        Object::Array(ref found) => Some(found),
        Object::Null => Some(&[]),
        Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => None,
    }
}

/// Object `number`'s entry as of `view`, none where free or missing.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged section or a loop in the `Prev` chain, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Unsupported`] for a cross-reference stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
fn live(objects: Objects<'_>, view: View, number: u32) -> Result<Option<XrefEntry>, PdfError> {
    if let Some(work) = objects.work() {
        work.take(
            view.sections.saturating_add(1).saturating_mul(SECTION_WORK),
            objects.operation(),
        )?;
    }
    Ok(xref::entry(objects, view.newest, number)?
        .0
        .filter(|entry| entry.kind != XrefKind::Free))
}

/// The objects the signed revision's trailer `trailer` and catalog `catalog` name.
///
/// # Errors
///
/// As [`compared`].
fn named(comparison: Comparison<'_>, trailer: At, catalog: ObjectId) -> Result<Named, PdfError> {
    let (objects, old) = (comparison.objects, comparison.old);
    let number = |value: Option<Object>| match value {
        Some(Object::Reference(id)) => Some(id.number),
        Some(_) | None => None,
    };
    let root = read(objects, old, catalog)?.ok_or_else(|| objects.malformed())?;
    let form = root.get(b"AcroForm").unwrap_or(Object::Null);
    let resolved_form = resolved(objects, old, form.clone())?;
    Ok(Named {
        catalog,
        form: number(Some(form)),
        info: objects
            .get(trailer, b"Info")?
            .as_ref()
            .and_then(Value::reference)
            .map(|id| id.number),
        list: number(resolved_form.get(b"Fields")),
        metadata: number(root.get(b"Metadata")),
        resources: number(resolved_form.get(b"DR")),
    })
}

/// Whether a page changed only in `Annots`, which under `P` 2 only gains new widgets of new
/// signature fields.
///
/// # Errors
///
/// As [`compared`].
fn page_allowed(
    comparison: Comparison<'_>,
    (before, now): (&Object, &Object),
) -> Result<bool, PdfError> {
    let objects = comparison.objects;
    if !same_except(objects, (before, now), &PAGE)? {
        return Ok(false);
    }
    if comparison.permission == 3 {
        return Ok(true);
    }
    let (old, new) = (
        before.get(b"Annots").unwrap_or(Object::Null),
        now.get(b"Annots").unwrap_or(Object::Null),
    );
    Ok(same(objects, (&old, &new))?
        || gained(
            comparison,
            (
                &resolved(objects, comparison.old, old)?,
                &resolved(objects, comparison.new, new)?,
            ),
            true,
        )?)
}

/// The `P` of the `DocMDP` transform among the signature references of the signature dictionary
/// `dictionary`, read as of the signed revision `old` (ISO 32000-2:2020, 12.8.1, 12.8.2.2).
///
/// # Errors
///
/// As [`compared`].
fn permission(
    objects: Objects<'_>,
    old: View,
    dictionary: &Object,
) -> Result<Option<u8>, PdfError> {
    let entry =
        |value: &Object, key: &[u8]| resolved(objects, old, value.get(key).unwrap_or(Object::Null));
    let references = entry(dictionary, b"Reference")?;
    for item in items(&references).unwrap_or_default() {
        let reference = resolved(objects, old, item.clone())?;
        if matches!(
            entry(&reference, b"TransformMethod")?,
            Object::Name(ref method) if method == b"DocMDP"
        ) {
            let parameters = entry(&reference, b"TransformParams")?;
            return Ok(Some(level(&entry(&parameters, b"P")?)));
        }
    }
    Ok(None)
}

/// Object `id` as of `view`; none where it is not in use there.
///
/// # Errors
///
/// As [`add`]; [`ErrorCode::Malformed`] for a damaged object.
fn read(objects: Objects<'_>, view: View, id: ObjectId) -> Result<Option<Object>, PdfError> {
    entries(objects, view, id, false)?.map_or(Ok(None), |found| {
        objects.through(&found).owned(id).map(Some)
    })
}

/// Adds the references `object` holds, at any depth, to `found`, charged to `held`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] past the memory budget.
fn references(
    object: &Object,
    found: &mut Vec<ObjectId>,
    (held, operation): (&mut Charge<'_>, &'static str),
) -> Result<(), PdfError> {
    match *object {
        Object::Reference(id) => {
            held.reserve(found, 1, operation)?;
            found.push(id);
        }
        Object::Array(ref items) => {
            for item in items {
                references(item, found, (&mut *held, operation))?;
            }
        }
        Object::Dictionary(ref entries) | Object::Stream(ref entries, _) => {
            for entry in entries {
                references(&entry.1, found, (&mut *held, operation))?;
            }
        }
        Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::String(_) => {}
    }
    Ok(())
}

/// `value`, a reference read as of `view`, null where not in use there.
///
/// # Errors
///
/// As [`read`].
fn resolved(objects: Objects<'_>, view: View, value: Object) -> Result<Object, PdfError> {
    match value {
        Object::Reference(id) => Ok(read(objects, view, id)?.unwrap_or(Object::Null)),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Stream(..)
        | Object::String(_) => Ok(value),
    }
}

/// The sections after the signed revision, and its, which the signed bytes, ending at `end`, hold.
///
/// None where the `Prev` chain from the newest does not reach it as its newest before `end`,
/// loops, or leaves those bytes after it. The sets are charged to `held`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for no `startxref` before `end` or a damaged section or trailer, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
fn revisions(
    objects: Objects<'_>,
    end: u64,
    held: &mut Charge<'_>,
) -> Result<Option<Revisions>, PdfError> {
    let signed = xref::startxref_before(objects, end)?;
    let mut ranges = Vec::new();
    let mut seen = BTreeSet::new();
    let mut sections = 0_u64;
    let mut current = None;
    let mut offset = objects.newest();
    while offset >= end {
        let Some((trailer, _, prev)) = section(
            objects,
            offset,
            (&mut seen, &mut sections),
            held,
            Some(&mut ranges),
        )?
        else {
            return Ok(None);
        };
        let _first = current.get_or_insert(trailer);
        let Some(older) = prev else {
            return Ok(None);
        };
        offset = older;
    }
    if offset != signed {
        return Ok(None);
    }
    let mut trailer = None;
    loop {
        if offset >= end {
            return Ok(None);
        }
        let Some((found, _, prev)) =
            section(objects, offset, (&mut seen, &mut sections), held, None)?
                .filter(|&(_, hybrid, _)| hybrid.is_none_or(|stream| stream < end))
        else {
            return Ok(None);
        };
        let _first = trailer.get_or_insert(found);
        match prev {
            Some(older) => offset = older,
            None => break,
        }
    }
    let Some(signed_trailer) = trailer else {
        return Ok(None);
    };
    Ok(Some(Revisions {
        current: current.unwrap_or(signed_trailer),
        ranges,
        sections,
        signed,
        trailer: signed_trailer,
    }))
}

/// Whether `left` and `right` are equal, streams but at the top level never.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] past the memory budget.
fn same(objects: Objects<'_>, (left, right): (&Object, &Object)) -> Result<bool, PdfError> {
    Ok(match *left {
        Object::Array(ref one) => {
            let Object::Array(ref other) = *right else {
                return Ok(false);
            };
            if one.len() != other.len() {
                return Ok(false);
            }
            for pair in one.iter().zip(other) {
                if !same(objects, pair)? {
                    return Ok(false);
                }
            }
            true
        }
        Object::Boolean(one) => matches!(*right, Object::Boolean(other) if one == other),
        Object::Dictionary(_) => same_except(objects, (left, right), &[])?,
        Object::Integer(one) => matches!(*right, Object::Integer(other) if one == other),
        Object::Name(ref one) => matches!(*right, Object::Name(ref other) if one == other),
        Object::Null => matches!(*right, Object::Null),
        Object::Real(one) => {
            matches!(*right, Object::Real(other) if one.to_bits() == other.to_bits())
        }
        Object::Reference(one) => matches!(*right, Object::Reference(other) if one == other),
        Object::Stream(..) => false,
        Object::String(ref one) => matches!(*right, Object::String(ref other) if one == other),
    })
}

/// Whether stream `id` holds the same data in the signed revision as in the file, compared
/// [`PIECE`] bytes at a time.
///
/// # Errors
///
/// As [`compared`].
fn same_data(comparison: Comparison<'_>, id: ObjectId) -> Result<bool, PdfError> {
    let objects = comparison.objects;
    let (Some(was), Some(is)) = (
        entries(objects, comparison.old, id, true)?,
        entries(objects, comparison.new, id, true)?,
    ) else {
        return Ok(false);
    };
    let (Some((mut old, ..)), Some((mut new, ..))) = (
        stored_data(objects.through(&was), id)?,
        stored_data(objects.through(&is), id)?,
    ) else {
        return Ok(false);
    };
    let (mut left, mut right) = ([0_u8; PIECE], [0_u8; PIECE]);
    loop {
        let count = pull::fill(&mut *old, &mut left)?;
        if pull::fill(&mut *new, &mut right)? != count || left.get(..count) != right.get(..count) {
            return Ok(false);
        }
        if count == 0 {
            return Ok(true);
        }
    }
}

/// Whether the entries `one` and `other` are equal but in `keys`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] past the memory budget.
fn same_entries(
    objects: Objects<'_>,
    (one, other): (&Dictionary, &Dictionary),
    keys: &[&[u8]],
) -> Result<bool, PdfError> {
    let mut held = objects.memory();
    let (kept, found) = (
        sorted(one, keys, (&mut held, objects.operation()))?,
        sorted(other, keys, (&mut held, objects.operation()))?,
    );
    if kept.len() != found.len() {
        return Ok(false);
    }
    for (was, is) in kept.iter().zip(&found) {
        if was.0 != is.0 || !same(objects, (&was.1, &is.1))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether dictionaries `left` and `right` are equal but in `keys`; false for other objects.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] past the memory budget.
fn same_except(
    objects: Objects<'_>,
    (left, right): (&Object, &Object),
    keys: &[&[u8]],
) -> Result<bool, PdfError> {
    let Object::Dictionary(ref one) = *left else {
        return Ok(false);
    };
    let Object::Dictionary(ref other) = *right else {
        return Ok(false);
    };
    same_entries(objects, (one, other), keys)
}

/// Reads the section at `offset` and the stream its `XRefStm` names, counted in `sections`.
///
/// Adds each subsection to `ranges` where given; none where `seen` holds it, as the chain then
/// loops. The sets are charged to `held`.
///
/// # Errors
///
/// As [`xref::subsections`].
fn section(
    objects: Objects<'_>,
    offset: u64,
    (seen, sections): (&mut BTreeSet<u64>, &mut u64),
    held: &mut Charge<'_>,
    mut ranges: Option<&mut Vec<(u64, u64)>>,
) -> Result<Option<Linked>, PdfError> {
    let operation = objects.operation();
    if seen.contains(&offset) {
        return Ok(None);
    }
    held.take(mapped::<u64, ()>(1), operation)?;
    let _new = seen.insert(offset);
    let mut each = |first: u64, count: u64| {
        if let Some(list) = ranges.as_deref_mut() {
            held.reserve(list, 1, operation)?;
            list.push((first, count));
        }
        Ok(())
    };
    let (trailer, hybrid, prev) = xref::subsections(objects, offset, &mut each)?;
    *sections = sections.saturating_add(1);
    if let Some(stream) = hybrid {
        let _hybrid = xref::subsections(objects, stream, &mut each)?;
        *sections = sections.saturating_add(1);
    }
    Ok(Some((trailer, hybrid, prev)))
}

/// Whether `object`, new, is a signature field or, with `widget`, a widget of one, its type
/// inherited along `Parent` (ISO 32000-2:2020, 12.5.6.19, 12.7.4.1).
///
/// # Errors
///
/// As [`compared`].
fn signature(comparison: Comparison<'_>, object: Object, widget: bool) -> Result<bool, PdfError> {
    let objects = comparison.objects;
    if widget
        && !matches!(object.get(b"Subtype"), Some(Object::Name(ref kind)) if kind == b"Widget")
    {
        return Ok(false);
    }
    let mut node = object;
    for _ in 0..objects.depth_limit() {
        match node.get(b"FT") {
            Some(Object::Name(kind)) => return Ok(kind == b"Sig"),
            Some(_) => return Ok(false),
            None => {}
        }
        let Some(Object::Reference(parent)) = node.get(b"Parent").filter(|_| widget) else {
            return Ok(false);
        };
        node = read(objects, comparison.new, parent)?.unwrap_or(Object::Null);
    }
    Ok(false)
}

/// The entries of `dictionary` but `keys`, sorted by key, charged to `held`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] past the memory budget.
fn sorted<'entries>(
    dictionary: &'entries Dictionary,
    keys: &[&[u8]],
    (held, operation): (&mut Charge<'_>, &'static str),
) -> Result<Vec<&'entries (Vec<u8>, Object)>, PdfError> {
    let mut found = Vec::new();
    held.reserve(&mut found, dictionary.len(), operation)?;
    found.extend(
        dictionary
            .iter()
            .filter(|entry| !keys.contains(&entry.0.as_slice())),
    );
    found.sort_unstable_by(|one, other| one.0.cmp(&other.0));
    Ok(found)
}

/// Whether object `id` is the same in the signed revision, `before`, as in the file, `now`.
///
/// # Errors
///
/// As [`compared`].
fn unchanged(
    comparison: Comparison<'_>,
    id: ObjectId,
    (before, now): (&Object, &Object),
) -> Result<bool, PdfError> {
    let objects = comparison.objects;
    if let Object::Stream(ref one, _) = *before {
        let Object::Stream(ref other, _) = *now else {
            return Ok(false);
        };
        return Ok(same_entries(objects, (one, other), &[])? && same_data(comparison, id)?);
    }
    same(objects, (before, now))
}

/// Adds field `item`, at most `depth` deep, and its kids, as of the signed revision, to `roles`.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past `depth` or a limit; as [`compared`].
fn visit_field(
    comparison: Comparison<'_>,
    roles: &mut Roles<'_>,
    item: &Object,
    depth: u32,
) -> Result<(), PdfError> {
    let objects = comparison.objects;
    let below = depth
        .checked_sub(1)
        .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, objects.operation()))?;
    let node = match *item {
        Object::Reference(id) => {
            if roles.fields.contains(&id.number) {
                return Ok(());
            }
            roles.held.take(mapped::<u32, ()>(1), objects.operation())?;
            let _new = roles.fields.insert(id.number);
            read(objects, comparison.old, id)?.unwrap_or(Object::Null)
        }
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Stream(..)
        | Object::String(_) => item.clone(),
    };
    let kids = resolved(
        objects,
        comparison.old,
        node.get(b"Kids").unwrap_or(Object::Null),
    )?;
    for kid in items(&kids).unwrap_or_default() {
        visit_field(comparison, roles, kid, below)?;
    }
    Ok(())
}

/// Adds page tree node `item`, at most `depth` deep, its kids, and a page's `Annots` array and
/// annotations, as of the signed revision, to `roles` (ISO 32000-2:2020, 7.7.3).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past `depth` or a limit; as [`compared`].
fn visit_page(
    comparison: Comparison<'_>,
    roles: &mut Roles<'_>,
    item: &Object,
    depth: u32,
) -> Result<(), PdfError> {
    let (objects, old) = (comparison.objects, comparison.old);
    let operation = objects.operation();
    let below = depth
        .checked_sub(1)
        .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, operation))?;
    let Object::Reference(id) = *item else {
        return Ok(());
    };
    if roles.nodes.contains(&id.number) {
        return Ok(());
    }
    roles.held.take(mapped::<u32, ()>(1), operation)?;
    let _new = roles.nodes.insert(id.number);
    let node = read(objects, old, id)?.unwrap_or(Object::Null);
    if let Some(kids) = node.get(b"Kids") {
        for kid in items(&resolved(objects, old, kids)?).unwrap_or_default() {
            visit_page(comparison, roles, kid, below)?;
        }
        return Ok(());
    }
    roles.held.take(mapped::<u32, ()>(1), operation)?;
    let _page = roles.pages.insert(id.number);
    let annotations = node.get(b"Annots").unwrap_or(Object::Null);
    if let Object::Reference(array) = annotations {
        roles.held.take(mapped::<u32, ()>(1), operation)?;
        let _array = roles.arrays.insert(array.number);
    }
    for annotation in items(&resolved(objects, old, annotations)?).unwrap_or_default() {
        if let Object::Reference(found) = *annotation {
            roles.held.take(mapped::<u32, ()>(1), operation)?;
            let _annotation = roles.annotations.insert(found.number);
        }
    }
    Ok(())
}

/// The roles the signed revision's field and page trees, from catalog `catalog`, give objects.
///
/// # Errors
///
/// As [`compared`].
fn walked(comparison: Comparison<'_>, catalog: ObjectId) -> Result<Roles<'_>, PdfError> {
    let (objects, old) = (comparison.objects, comparison.old);
    let mut roles = Roles {
        annotations: BTreeSet::new(),
        arrays: BTreeSet::new(),
        fields: BTreeSet::new(),
        held: objects.memory(),
        nodes: BTreeSet::new(),
        pages: BTreeSet::new(),
    };
    let root = read(objects, old, catalog)?.unwrap_or(Object::Null);
    let form = resolved(objects, old, root.get(b"AcroForm").unwrap_or(Object::Null))?;
    let fields = resolved(objects, old, form.get(b"Fields").unwrap_or(Object::Null))?;
    for field in items(&fields).unwrap_or_default() {
        visit_field(comparison, &mut roles, field, objects.depth_limit())?;
    }
    if let Some(pages) = root.get(b"Pages") {
        visit_page(comparison, &mut roles, &pages, objects.depth_limit())?;
    }
    Ok(roles)
}
