//! Copies of forms and resources that content which changes draws instead
//! (ISO 32000-2:2020, 7.8.3, 8.10).

use alloc::collections::BTreeMap;
use alloc::collections::btree_map::Entry;
use alloc::sync::Arc;

use crate::PdfError;
use crate::objects::ObjectId;
use crate::overlay::{Data, Object};
use crate::render::data::{self, Category, Resolved};
use crate::render::interpret::Run;
use crate::render::job::Job;
use crate::render::rewrite::content::{Edit, emit};
use crate::render::rewrite::stage::Stage;
use crate::syntax::write_name;

/// Keys of a stream copy leaves out: its data is new, and what describes or holds the original
/// goes (7.3.8.2, 8.10.4, 14.3.2, 14.5, 14.11.7, 14.13).
const UNFILTERED: [&[u8]; 13] = [
    b"AF",
    b"DL",
    b"DecodeParms",
    b"F",
    b"FDecodeParms",
    b"FFilter",
    b"Filter",
    b"Length",
    b"Metadata",
    b"OPI",
    b"PieceInfo",
    b"PtData",
    b"Ref",
];

/// A resource a copy adds: its category, name and value.
pub(crate) type Added = (&'static [u8], Vec<u8>, Object);

/// `resources` with those `added`, each category copied once.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn adding(
    job: &Job<'_>,
    resources: Object,
    added: &[Added],
) -> Result<Object, PdfError> {
    let mut made = if matches!(resources, Object::Dictionary(_)) {
        resources
    } else {
        Object::Dictionary(Vec::new())
    };
    // Read in the order of the first resource each gets, set in that of the last.
    let mut held = BTreeMap::new();
    for &(key, _, _) in added {
        if let Entry::Vacant(place) = held.entry(key) {
            let stored = made.get(key).unwrap_or(Object::Null);
            let _new: &mut Object = place.insert(job.overlay.direct(job.objects, stored)?);
        }
    }
    let mut categories = Vec::new();
    for &(key, _, _) in added.iter().rev() {
        if let Some(found) = held.remove(key) {
            categories.push((key, found));
        }
    }
    for (key, found) in categories.into_iter().rev() {
        let given = || added.iter().enumerate().filter(|entry| entry.1.0 == key);
        // The last of a name stays.
        let last: BTreeMap<&[u8], usize> = given()
            .map(|(at, entry)| (entry.1.as_slice(), at))
            .collect();
        let mut entries = match found {
            Object::Dictionary(entries) => entries,
            Object::Array(_)
            | Object::Boolean(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Null
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_) => Vec::new(),
        };
        entries.retain(|entry| !last.contains_key(entry.0.as_slice()));
        entries.extend(
            given()
                .filter(|&(at, entry)| last.get(entry.1.as_slice()) == Some(&at))
                .map(|(_, entry)| (entry.1.clone(), entry.2.clone())),
        );
        made.set(key, Some(Object::Dictionary(entries)));
    }
    Ok(made)
}

/// The stream `owner` with `data`, Flate-coded, and `resources`.
fn copied(owner: &Object, data: Vec<u8>, resources: Object) -> Object {
    let entries = data::pairs(owner).map_or_else(Vec::new, |listed| {
        listed
            .iter()
            .filter(|pair| !UNFILTERED.contains(&pair.0.as_slice()))
            .cloned()
            .collect()
    });
    let mut made = Object::Stream(entries, Box::new(Data::Bytes(Arc::from(data))));
    made.set(b"Filter", Some(Object::Name(b"FlateDecode".to_vec())));
    made.set(b"Resources", Some(resources));
    made
}

/// `Do` of the `XObject` `made`, under a name of `prefix` past `named` that `added` gets.
///
/// # Errors
///
/// As [`fresh`].
pub(crate) fn drawn(
    run: &Run<'_, '_>,
    prefix: &str,
    (named, added): (&mut u32, &mut Vec<Added>),
    made: ObjectId,
) -> Result<String, PdfError> {
    let name = fresh(run, prefix, named, Category::XObject)?;
    let mut text = String::new();
    write_name(&mut text, &name);
    text.push_str(" Do");
    added.push((b"XObject", name, Object::Reference(made)));
    Ok(text)
}

/// Stages a copy of the form `found`, whose content `edits` change, with the resources `resources`
/// gives (8.10.1).
///
/// # Errors
///
/// `resources`'s; [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged data, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past the room `stage` has left or a limit, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn form<F>(
    run: &mut Run<'_, '_>,
    stage: &mut Stage,
    (found, edits): (&Resolved, &[Edit]),
    resources: F,
) -> Result<ObjectId, PdfError>
where
    F: FnOnce(&mut Run<'_, '_>) -> Result<Object, PdfError>,
{
    let job = run.job;
    let data = data::open(job, &mut run.caches.streams, found)?;
    let bytes = emit(job, data, (edits, 0, u64::MAX), (0, 0), stage.room(job))?;
    let own = resources(run)?;
    stage.add(job, copied(found.value(), bytes, own))
}

/// A name of `category` that `run`'s resources lack: `prefix` and a number past `named`, which
/// becomes it.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or when names run out, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn fresh(
    run: &Run<'_, '_>,
    prefix: &str,
    named: &mut u32,
    category: Category,
) -> Result<Vec<u8>, PdfError> {
    let job = run.job;
    while let Some(number) = named.checked_add(1) {
        *named = number;
        let name = format!("{prefix}{number}").into_bytes();
        if data::named(job, &run.scope, category, &name)?.is_none() {
            return Ok(name);
        }
    }
    Err(job.limit())
}
