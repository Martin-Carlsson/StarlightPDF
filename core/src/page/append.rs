//! Appending a drawing to a page (ISO 32000-2:2020, 7.8.2, 7.8.3, 8.4.2).

mod open;

use alloc::collections::BTreeMap;

use open::Closed;

use super::Page;
use super::display::{Affine, Display, decimal, display, nearest, streams};
use crate::drawing::BlendMode;
use crate::limits::{Charge, mapped};
use crate::overlay::{Data, Dictionary, Embed, Object, Overlay};
use crate::store::{Bounds, Objects, allowed, work_limit};
use crate::{ErrorCode, PdfError};

/// The start of a content stream made here, which leaves the graphics state as the page began it.
const DRAWN: &str = "%drawn\n";

/// Where pages' resources are: the number and generation of their object, or of the page tree node
/// that holds them.
type Holder = (u32, u16, bool);

/// The names a drawing uses: of its graphics state parameters and of its resources.
type Labels = [Vec<String>; 2];

/// The resources of a page, for a drawing to add to.
struct Listing {
    /// They.
    entries: Dictionary,
    /// Where the drawing's resources go.
    resources: Option<Place>,
    /// Where its graphics state parameters go.
    state: Option<Place>,
}

impl Listing {
    /// Adds to `category` the `value` of each name of `place` that no entry it has is of, by the
    /// name's index.
    ///
    /// # Errors
    ///
    /// `value`'s.
    fn add(
        &mut self,
        category: &[u8],
        place: Option<Place>,
        mut value: impl FnMut(usize) -> Result<Object, PdfError>,
    ) -> Result<(), PdfError> {
        let Some((mut listed, labels)) = place else {
            return Ok(());
        };
        let before = listed.len();
        for (index, label) in labels.into_iter().enumerate() {
            if listed.iter().all(|entry| entry.0 != label.as_bytes()) {
                listed.push((label.into_bytes(), value(index)?));
            }
        }
        if listed.len() > before {
            self.entries.retain(|entry| entry.0 != category);
            self.entries
                .push((category.to_vec(), Object::Dictionary(listed)));
        }
        Ok(())
    }

    /// The names.
    fn labels(&self) -> Labels {
        [&self.state, &self.resources].map(|place| {
            place
                .as_ref()
                .map_or_else(Vec::new, |found| found.1.clone())
        })
    }

    /// `entries`, a page's resources, for a drawing in `opacity` and `blend`, `stated` where not the
    /// defaults, that names `resources`, of one category.
    ///
    /// # Errors
    ///
    /// As [`named`].
    fn new(
        (objects, overlay): (Objects<'_>, &Overlay),
        entries: Dictionary,
        (opacity, blend, stated): (f64, BlendMode, bool),
        resources: &[Resource<'_>],
    ) -> Result<Self, PdfError> {
        let equal = |held: &Object| gives(held, opacity, blend);
        let free = |category, wanted: &[_]| named(objects, overlay, &entries, (category, wanted));
        let state = stated
            .then(|| free(b"ExtGState", &[("GS", Some(&equal))]))
            .transpose()?;
        let wanted: Vec<_> = resources
            .iter()
            .map(|given| (given.prefix, given.same))
            .collect();
        let places = resources
            .first()
            .map(|given| free(given.category, &wanted))
            .transpose()?;
        Ok(Self {
            entries,
            resources: places,
            state,
        })
    }
}

/// The operators of a drawing: those before the first name of one of its resources, then the index of
/// each named and those after it.
type Operators<'text> = (&'text str, &'text [(usize, String)]);

/// The entries of a resource category and the names a drawing uses in it.
type Place = (Dictionary, Vec<String>);

/// A resource a drawing names.
pub(super) struct Resource<'making> {
    /// Its category.
    pub category: &'static [u8],
    /// The most objects `make` adds.
    pub count: usize,
    /// Gives it, adding the objects it refers to.
    pub make: &'making dyn Fn() -> Result<Object, PdfError>,
    /// The start of its name.
    pub prefix: &'static str,
    /// Whether an object, direct or added or changed here, serves as it, where one may.
    pub same: Option<Serves<'making>>,
}

/// Whether an object serves as a resource.
type Serves<'making> = &'making dyn Fn(&Object) -> bool;

/// What stamps on several pages share.
pub(super) struct Shared<'doc> {
    /// The memory `resources` takes.
    charge: Charge<'doc>,
    /// The one resource they name, once made.
    made: Option<Object>,
    /// By where pages' resources are, the names stamps use in the copy that has theirs, and it.
    resources: BTreeMap<Holder, (Labels, Object)>,
}

impl<'doc> Shared<'doc> {
    /// Nothing yet, for pages of `objects`.
    pub(super) const fn new(objects: Objects<'doc>) -> Self {
        Self {
            charge: objects.memory(),
            made: None,
            resources: BTreeMap::new(),
        }
    }
}

/// How a drawing is stamped.
pub(super) struct Stamp<'run, 'doc> {
    /// The `cm` operands that put it on a page; none past the fixed-point range.
    pub place: &'run dyn Fn(&Display) -> Option<Affine>,
    /// What it shares with those of other pages.
    pub shared: &'run mut Shared<'doc>,
    /// Beneath the page's content.
    pub under: bool,
}

/// Appends to `page` the operators `before`, then those of `after`, painting with `opacity` and
/// `blend`, once `embed` is done; with `stamp`, an artifact put as it says (14.8.2.2).
///
/// `resources`, which `after` names, are of one category.
///
/// Their user space is in points on the page as displayed, from its top-left corner, y down, and
/// their graphics state otherwise initial, whatever the page's content leaves. A failure leaves
/// the page unchanged.
///
/// # Errors
///
/// `embed`'s and `resources`'; [`ErrorCode::Malformed`] for a damaged page, resources or object, a page tree node its own ancestor under strict, content that ends in an array, dictionary, string or inline image, or other damaged content under strict, [`ErrorCode::LimitExceeded`] past a limit, out of work or object numbers, for content that leaves too much open, or for a stamp past the fixed-point range, [`ErrorCode::Unsupported`] for content or an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
pub(super) fn append(
    page: &Page,
    operation: &'static str,
    (opacity, blend): (f64, BlendMode),
    (before, after): Operators<'_>,
    (resources, embed): (&[Resource<'_>], &Embed<'_>),
    mut stamp: Option<Stamp<'_, '_>>,
) -> Result<(), PdfError> {
    let (_call, objects) = page.store.call(operation);
    let overlay = &*page.overlay;
    let numbered = |error: PdfError| error.in_object(page.id.number);
    let mut dictionary = overlay.resolve(objects, page.id).map_err(numbered)?;
    if !matches!(dictionary, Object::Dictionary(_)) {
        return Err(numbered(objects.malformed()));
    }
    let shown = display(objects, overlay, &dictionary).map_err(numbered)?;
    let stated = opacity < 1.0_f64 || blend != BlendMode::Normal;
    let (found, holder) = if stated || !resources.is_empty() {
        held(objects, overlay, &dictionary).map_err(numbered)?
    } else {
        (Object::Null, None)
    };
    let known = stamp
        .as_ref()
        .zip(holder)
        .and_then(|(given, key)| given.shared.resources.get(&key))
        .cloned();
    let (labels, listing, copy) = if let Some((labels, copy)) = known {
        (labels, None, Some(copy))
    } else {
        let listing = Listing::new(
            (objects, overlay),
            dictionary_entries(objects, overlay, found).map_err(numbered)?,
            (opacity, blend, stated),
            resources,
        )?;
        (listing.labels(), Some(listing), None)
    };
    let mut existing = streams(objects, overlay, dictionary.get(b"Contents"))?;
    let under = stamp.as_ref().is_some_and(|given| given.under);
    let open = if under {
        None
    } else {
        left(objects, overlay, &existing)?
    };
    let wrapped = open.is_some();
    let (copies, closing) = open.unwrap_or_default();
    let [state_labels, names] = labels;
    let cm = |matrix: Affine| format!("{} cm\n", matrix.map(decimal).join(" "));
    let mut operators = format!("{DRAWN}{closing}q {}", cm(shown.matrix));
    for label in state_labels {
        operators.push('/');
        operators.push_str(&label);
        operators.push_str(" gs\n");
    }
    if let Some(given) = stamp.as_ref() {
        let placed = (given.place)(&shown)
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, operation))?;
        operators.push_str("/Artifact BMC\n");
        operators.push_str(&cm(placed));
    }
    operators.push_str(before);
    for &(index, ref part) in after {
        operators.push_str(names.get(index).map_or("", String::as_str));
        operators.push_str(part);
    }
    operators.push_str(if stamp.is_some() { "\nEMC Q\n" } else { " Q\n" });
    // The page and two streams beside, paid first, so that a failure changes nothing.
    let count = resources.iter().map(|given| given.count).sum::<usize>();
    overlay.room(
        copies.len().saturating_add(count).saturating_add(3),
        operation,
    )?;
    overlay.share(copies, &mut existing, embed, operation)?;
    let stamped = stamp.is_some();
    // Stamps copy to many pages what one holds.
    let pay = |object: &Object, replaced| {
        if stamped {
            overlay.pay(object, replaced, operation)
        } else {
            Ok(())
        }
    };
    let content = |bytes: Vec<u8>| {
        let stream = Object::Stream(Vec::new(), Box::new(Data::Bytes(bytes.into())));
        pay(&stream, None)?;
        overlay.add(stream, operation).map(Object::Reference)
    };
    let completed = match listing {
        Some(listed) => {
            let state = stated.then(|| state(opacity, blend));
            let shared = stamp.as_mut().map(|given| &mut *given.shared);
            complete(
                (overlay, operation),
                listed,
                (state, resources),
                (shared, holder),
            )?
        }
        None => copy,
    };
    if completed.is_some() {
        dictionary.set(b"Resources", completed);
    }
    let own = content(operators.into_bytes())?;
    let opening = wrapped.then(|| content(b"q\n".to_vec())).transpose()?;
    let contents = with(existing, own, opening, under);
    dictionary.set(b"Contents", Some(contents));
    pay(&dictionary, Some(page.id.number))?;
    overlay.set_aside(page.id, dictionary, operation)
}

/// The resources `listed` with `state` and `resources`, which `shared`, where given, keeps once made,
/// as it does a copy of those at `holder`; none without any.
///
/// # Errors
///
/// `resources`'; [`ErrorCode::LimitExceeded`] out of object numbers, [`ErrorCode::BudgetExceeded`] out of memory.
fn complete(
    (overlay, operation): (&Overlay, &'static str),
    mut listed: Listing,
    (state, resources): (Option<Object>, &[Resource<'_>]),
    (mut shared, holder): (Option<&mut Shared<'_>>, Option<Holder>),
) -> Result<Option<Object>, PdfError> {
    let labels = listed.labels();
    if let Some(first) = resources.first() {
        let place = listed.resources.take();
        listed.add(first.category, place, |index| {
            let given = resources.get(index).unwrap_or(first);
            let Some(run) = shared.as_deref_mut() else {
                return (given.make)();
            };
            if let Some(ref made) = run.made {
                return Ok(made.clone());
            }
            let made = (given.make)()?;
            run.made = Some(made.clone());
            Ok(made)
        })?;
    }
    if let Some(value) = state {
        let place = listed.state.take();
        listed.add(b"ExtGState", place, |_index| Ok(value.clone()))?;
    }
    if listed.entries.is_empty() {
        return Ok(None);
    }
    let made = Object::Dictionary(listed.entries);
    let Some((run, key)) = shared.zip(holder) else {
        return Ok(Some(made));
    };
    run.charge
        .take(mapped::<Holder, (Labels, Object)>(2), operation)?;
    overlay.pay(&made, None, operation)?;
    let id = overlay.add(made, operation)?;
    let copy = Object::Reference(id);
    // A page stamped again keeps the copy.
    for place in [key, (id.number, id.generation, true)] {
        let _none = run.resources.insert(place, (labels.clone(), copy.clone()));
    }
    Ok(Some(copy))
}

/// The entries of the dictionary `value`; none when null.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for other than null or a dictionary or a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::StaleHandle`] for a part of a document since changed.
fn dictionary_entries(
    objects: Objects<'_>,
    overlay: &Overlay,
    value: Object,
) -> Result<Dictionary, PdfError> {
    match overlay.direct(objects, value)? {
        Object::Null => Ok(Vec::new()),
        Object::Dictionary(entries) => Ok(entries),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => Err(objects.malformed()),
    }
}

/// Whether `found` is as [`state`] gives it.
fn gives(found: &Object, opacity: f64, blend: BlendMode) -> bool {
    let number = |key: &[u8]| matches!(found.get(key), Some(Object::Real(value)) if value.to_bits() == opacity.to_bits());
    matches!(*found, Object::Dictionary(ref entries) if entries.len() == 3)
        && number(b"ca")
        && number(b"CA")
        && matches!(found.get(b"BM"), Some(Object::Name(name)) if name == blend.name().as_bytes())
}

/// The resources of the page `dictionary`, null without any, and where they are, unless in it.
///
/// # Errors
///
/// As [`nearest`].
fn held(
    objects: Objects<'_>,
    overlay: &Overlay,
    dictionary: &Object,
) -> Result<(Object, Option<Holder>), PdfError> {
    Ok(
        match nearest(objects, overlay, dictionary, b"Resources", true)? {
            Some((written, resolved, node)) => {
                let holder = if let Object::Reference(id) = written {
                    Some((id.number, id.generation, true))
                } else {
                    node.map(|id| (id.number, id.generation, false))
                };
                (resolved.unwrap_or(written), holder)
            }
            None => (Object::Null, None),
        },
    )
}

/// What [`open::closed`] gives for the page's content streams `existing`, then the `Q` of a `q`
/// before them; none without any, or where the last was made here.
///
/// # Errors
///
/// As [`open::closed`].
fn left(
    objects: Objects<'_>,
    overlay: &Overlay,
    existing: &[Object],
) -> Result<Option<Closed>, PdfError> {
    let drawn = match existing.last() {
        Some(&Object::Reference(id)) => matches!(
            overlay.get(objects, id.number)?,
            Some((_, Object::Stream(_, data)))
                if matches!(*data, Data::Bytes(ref bytes) if bytes.starts_with(DRAWN.as_bytes()))
        ),
        Some(_) => false,
        None => true,
    };
    if drawn {
        return Ok(None);
    }
    let bounds = Bounds::default();
    // Content may be read twice: scanned, then copied.
    let decoded = objects.decoded_limit();
    bounds.work.set(allowed(
        objects,
        work_limit(objects, 0).saturating_add(decoded.saturating_mul(2)),
    ));
    let (copies, mut closing) = open::closed(objects.within(&bounds), overlay, existing)?;
    closing.push_str("Q\n");
    Ok(Some((copies, closing)))
}

/// The entries of `category` in `resources`, and for each of `wanted`, a prefix and what serves, a
/// name of its own starting so that none has, or that of an object which serves.
///
/// # Errors
///
/// As [`dictionary_entries`].
fn named(
    objects: Objects<'_>,
    overlay: &Overlay,
    resources: &Dictionary,
    (category, wanted): (&[u8], &[(&str, Option<Serves<'_>>)]),
) -> Result<Place, PdfError> {
    let held = resources
        .iter()
        .find(|entry| entry.0 == category)
        .map_or(Object::Null, |entry| entry.1.clone());
    let entries = dictionary_entries(objects, overlay, held)?;
    let taken: BTreeMap<&[u8], &Object> = entries
        .iter()
        .map(|entry| (entry.0.as_slice(), &entry.1))
        .collect();
    let mut labels: Vec<String> = Vec::new();
    for &(prefix, same) in wanted {
        let last = entries.len().saturating_add(labels.len()).saturating_add(1);
        let own = (1_usize..=last)
            .map(|number| format!("{prefix}{number}"))
            .filter(|label| !labels.contains(label))
            .map(|label| {
                let usable = match (taken.get(label.as_bytes()), same) {
                    (None, _) => true,
                    (Some(&&Object::Reference(id)), Some(serves)) => overlay
                        .get(objects, id.number)?
                        .is_some_and(|found| found.0 == id.generation && serves(&found.1)),
                    (Some(&found), Some(serves)) => serves(found),
                    (Some(_), None) => false,
                };
                Ok(usable.then_some(label))
            })
            .find_map(Result::transpose)
            .transpose()?
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, objects.operation()))?;
        labels.push(own);
    }
    Ok((entries, labels))
}

/// The opacity `given`, 1 by default.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] outside 0 to 1.
pub(crate) fn opacity(given: Option<f64>, operation: &'static str) -> Result<f64, PdfError> {
    let value = given.unwrap_or(1.0_f64);
    if (0.0_f64..=1.0_f64).contains(&value) {
        Ok(value)
    } else {
        Err(PdfError::new(ErrorCode::InvalidArgument, operation))
    }
}

/// The graphics state parameters of `opacity` and `blend` (ISO 32000-2:2020, 8.4.5).
pub(crate) fn state(opacity: f64, blend: BlendMode) -> Object {
    Object::Dictionary(vec![
        (b"BM".to_vec(), Object::Name(blend.name().into())),
        (b"CA".to_vec(), Object::Real(opacity)),
        (b"ca".to_vec(), Object::Real(opacity)),
    ])
}

/// `Contents` of the streams `existing` and, `under` or over them, `own`; `opening` before all.
fn with(mut existing: Vec<Object>, own: Object, opening: Option<Object>, under: bool) -> Object {
    if existing.is_empty() {
        return own;
    }
    let end = existing.len();
    existing.insert(if under { 0 } else { end }, own);
    Object::Array(opening.into_iter().chain(existing).collect())
}
