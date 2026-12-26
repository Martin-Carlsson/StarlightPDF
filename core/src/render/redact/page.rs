//! Redacting pages: their content, annotations and thumbnails, then the marks' fill, all staged
//! and set at once (ISO 32000-2:2020, 12.3.4, 12.5.6.23).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};

use crate::forms::{self, Edits};
use crate::objects::ObjectId;
use crate::overlay::{Data, Object, Overlay, Reading};
use crate::page;
use crate::page::display;
use crate::part::Leaves;
use crate::progress::Progress;
use crate::render::data::{self, Category, Scope};
use crate::render::fixed::Fixed;
use crate::render::geometry::{Area, Matrix, Point};
use crate::render::interpret::annotations::{NO_ROTATE, upright};
use crate::render::interpret::state::State;
use crate::render::interpret::{Caches, Run};
use crate::render::job::{Job, Pace, WORK_STEP};
use crate::render::redact::marks::{self, Mark, Marks};
use crate::render::redact::shared::{self, Ids, Released, held};
use crate::render::redact::structure::wordless;
use crate::render::redact::walk::{self, Context, Found, Mode};
use crate::render::rewrite::content::{Parts, rewritten};
use crate::render::rewrite::stage::Stage;
use crate::render::rewrite::{self, copy, number, structure};
use crate::render::surface::Surface;
use crate::store::{Bounds, Objects, Store, allowed, work_limit};
use crate::syntax::write_name;
use crate::{ErrorCode, PdfError};

/// The operation errors name.
const OPERATION: &str = "Document::apply_redactions";

/// Work of a page the last pass reads, beyond that of one redacted.
const SCAN_WORK: u64 = 0x1000;

/// What the annotations of a page become.
struct Kept {
    /// Those left.
    left: Vec<Object>,
    /// The `StructParent` keys of those removed, and them; then of forms a mark touched.
    parents: Vec<(i64, Option<ObjectId>)>,
    /// Those removed that are annotation objects.
    removed: Vec<ObjectId>,
    /// The widgets removed, and their parents.
    widgets: Vec<(ObjectId, Option<ObjectId>)>,
}

/// A job's objects as a stage changes them.
struct Staging<'run, 'doc> {
    /// The job.
    job: &'run Job<'doc>,
    /// The stage.
    stage: &'run mut Stage,
}

impl Edits for Staging<'_, '_> {
    fn get(&mut self, id: ObjectId) -> Result<Object, PdfError> {
        self.stage.get(self.job, id)
    }

    fn reading(&self) -> (Objects<'_>, &Overlay) {
        (self.job.objects, &self.job.overlay)
    }

    fn set(&mut self, id: ObjectId, object: Object) -> Result<(), PdfError> {
        self.stage.set(self.job, id, object)
    }

    fn spend(&self, units: u64) -> Result<(), PdfError> {
        self.job.spend(units)
    }
}

/// What walking a page's content found, its streams where changed, its streams, and the content
/// that draws the marks' overlays.
type Walked = (Found, Option<Vec<Object>>, Vec<Object>, String);

/// The annotations `listed` of a page turned `degrees` less the marks.
///
/// Left out are those whose `Rect`, or where `NoRotate` its turn upright about its top-left
/// corner, meets one and their pop-ups; those left are without their `IRT` and `Popup` where these
/// are gone (12.5.2, 12.5.3, 12.5.6.14).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn annotations(
    (job, stage): (&Job<'_>, &mut Stage),
    (marks, degrees): (&Marks, i64),
    listed: Vec<Object>,
) -> Result<Kept, PdfError> {
    let (objects, overlay) = (job.objects, &*job.overlay);
    // The device map's turn, by which the renderer stands such annotations upright.
    let (across, down) = match degrees {
        90 => (0, 1),
        180 => (-1, 0),
        270 => (0, -1),
        _ => (1, 0),
    };
    let none = Fixed::default();
    let device = Matrix {
        terms: [
            Fixed::from_i64(across),
            Fixed::from_i64(down),
            none,
            none,
            none,
            none,
        ],
    };
    let mut read = Vec::new();
    let mut gone = BTreeSet::new();
    for item in listed {
        let (value, id) = overlay.ended(objects, item.clone())?;
        let kind = overlay.entry(objects, &value, b"Subtype")?;
        let named = |name: &[u8]| matches!(kind, Object::Name(ref found) if found == name);
        let flags =
            Fixed::from_object(&overlay.entry(objects, &value, b"F")?).map_or(0, Fixed::floor);
        let meets = named(b"Redact")
            || match rectangle(objects, overlay, &value)? {
                Some(found) => {
                    let [left, _, _, top] = found;
                    let corner = Point {
                        across: left,
                        down: top,
                    };
                    marks.meets(job, &marks::rectangle(found))?
                        || (flags & NO_ROTATE != 0
                            && marks
                                .meets(job, &walk::corners(&upright(&device, corner), found))?)
                }
                None => false,
            };
        if meets {
            gone.extend(id.map(held));
            if let Some(Object::Reference(popup)) = value.get(b"Popup") {
                let _new: bool = gone.insert(held(popup));
            }
        }
        // Only annotations go null: whatever else Annots lists stays (12.5.2).
        let typed = overlay.entry(objects, &value, b"Type")?;
        let annotation = matches!(value, Object::Dictionary(_))
            && matches!(kind, Object::Name(_))
            && (matches!(typed, Object::Null)
                || matches!(typed, Object::Name(ref found) if found == b"Annot"));
        read.push((
            item,
            value,
            id,
            meets,
            (annotation, meets && named(b"Widget")),
        ));
    }
    let mut kept = Kept {
        left: Vec::new(),
        parents: Vec::new(),
        removed: Vec::new(),
        widgets: Vec::new(),
    };
    for (item, value, id, meets, (annotation, widget)) in read {
        let parent = match value.get(b"Parent") {
            Some(Object::Reference(found)) => Some(found),
            Some(_) | None => None,
        };
        let removed = id.map_or(meets, |found| gone.contains(&held(found)))
            || parent.is_some_and(|found| gone.contains(&held(found)));
        if !removed {
            kept.left
                .push(unlinked((job, &mut *stage), (item, value, id), &gone)?);
            continue;
        }
        if let Object::Integer(key) = overlay.entry(objects, &value, b"StructParent")? {
            kept.parents.push((key, id));
        }
        if annotation {
            kept.removed.extend(id);
        }
        if widget && let Some(found) = id {
            kept.widgets.push((found, parent));
        }
    }
    Ok(kept)
}

/// Redacts the pages of `pages`, of `count`, none being all, and removes their marks; all or
/// nothing.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a page past the last, [`ErrorCode::Malformed`] for a damaged object or, under strict, damaged content, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter or content it cannot cut, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn apply(
    store: &Arc<Store>,
    overlay: &Arc<Overlay>,
    progress: Option<&dyn Progress>,
    (pages, count): (Option<&[u32]>, u32),
) -> Result<(), PdfError> {
    let unbounded = store.objects(OPERATION);
    let bounds = Bounds::default();
    // A page's content may be read twice: walked, then copied.
    let decoded = unbounded.decoded_limit();
    let work = allowed(
        unbounded,
        work_limit(unbounded, 0).saturating_add(decoded.saturating_mul(2)),
    );
    bounds.work.set(work);
    let pace = Pace {
        checkpoint: Cell::new(work.saturating_sub(WORK_STEP)),
        done: Cell::new(0),
        height: Cell::new(pages.map_or_else(
            || u64::from(count),
            |listed| u64::try_from(listed.len()).unwrap_or(u64::MAX),
        )),
        operation: OPERATION,
        overlay: Reading::new(overlay),
        progress,
        work: &bounds.work,
    };
    let objects = unbounded.within(&bounds).paced(&pace);
    pace.report()?;
    let (mut stage, mut released, mut widgets) =
        (Stage::default(), Released::default(), Vec::new());
    let mut listed = pages.map(<[u32]>::iter);
    let mut all = if listed.is_none() {
        Some(Leaves::new(objects, overlay)?)
    } else {
        None
    };
    let mut changed = false;
    loop {
        bounds.work.set(work);
        pace.checkpoint.set(work.saturating_sub(WORK_STEP));
        let next = match (listed.as_mut(), all.as_mut()) {
            (Some(indices), _) => indices
                .next()
                .map(|&index| page::find(store, overlay, index).map(|found| found.object()))
                .transpose()?,
            (None, Some(leaves)) => leaves.next(objects, overlay)?,
            (None, None) => None,
        };
        let Some(id) = next else {
            break;
        };
        let job = rewrite::job(objects, (overlay, &pace));
        changed |= redact(&job, (&mut stage, &mut released, &mut widgets), id)?;
        pace.done.set(pace.done.get().saturating_add(1));
        // A root Count below the pages found raises the total.
        pace.height.set(pace.height.get().max(pace.done.get()));
        pace.report()?;
    }
    if !changed {
        return Ok(());
    }
    // The last pass reads every page as far as its dictionaries.
    let scan = work.saturating_add(u64::from(count).saturating_mul(SCAN_WORK));
    bounds.work.set(scan);
    pace.checkpoint.set(scan.saturating_sub(WORK_STEP));
    let job = rewrite::job(objects, (overlay, &pace));
    forms::detach(
        &mut Staging {
            job: &job,
            stage: &mut stage,
        },
        widgets,
    )?;
    let mut caches = Caches::default();
    let mut surface = Surface::new(&job, Area::default(), None)?;
    let mut run = Run {
        active: Vec::new(),
        caches: &mut caches,
        depth: 0,
        hidden: 0,
        job: &job,
        locked_color: false,
        scope: Rc::new(Scope::new(data::made(&job, Object::Null, None)?)),
        state: State::new(Matrix::identity(), Area::default()),
        surface: &mut surface,
    };
    released.release(&mut run, &mut stage)?;
    stage.commit(&pace.overlay, (true, false, &|_edits| Ok(())), OPERATION)
}

/// Walks the content of the page `id`, `dictionary`, for what `marks` meet: what it found, the
/// content rewritten when changed, and its streams.
///
/// It sets the resources a copy adds, and adds what it touched and draws as it is to `released`.
/// Where it matters which marked content marks touch before all of it is walked, it walks again,
/// `known` telling (14.9.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, under strict, damaged content, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter or content it cannot cut, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn content(
    job: &Job<'_>,
    (marks, stage, released): (&Marks, &mut Stage, &mut Released),
    (id, dictionary, kept): (ObjectId, &mut Object, &[Object]),
    known: Option<BTreeSet<u32>>,
) -> Result<Walked, PdfError> {
    let (objects, reading) = (job.objects, &*job.overlay);
    let (first, work) = (known.is_none(), job.work.get());
    let inherited = job.tolerate(
        display::inherited(objects, reading, dictionary, b"Resources"),
        "7.7.3.4",
        "the page's Resources are damaged",
    )?;
    let resources = data::made(job, inherited.unwrap_or(Object::Null), None)?;
    let place = job
        .tolerate(
            shared::located(job, dictionary, Some(id)),
            "7.7.3.4",
            "the page's Resources are damaged",
        )?
        .flatten();
    let contents = job.tolerate(
        display::streams(objects, reading, dictionary.get(b"Contents")),
        "7.7.3.3",
        "Contents is neither a stream nor an array",
    )?;
    let items = contents.unwrap_or_default();
    let mut caches = Caches::default();
    let mut surface = Surface::new(job, Area::default(), None)?;
    let mut run = Run {
        active: Vec::new(),
        caches: &mut caches,
        depth: 0,
        hidden: 0,
        job,
        locked_color: false,
        scope: Rc::new(Scope::new(resources)),
        state: State::new(Matrix::identity(), Area::default()),
        surface: &mut surface,
    };
    stage.start();
    let mut cx = Context {
        again: false,
        drawn: BTreeSet::new(),
        levels: 0,
        marks,
        measured: BTreeSet::new(),
        meshes: BTreeMap::new(),
        parents: structure::key(job, dictionary, b"StructParents")?,
        place,
        procedures: BTreeMap::new(),
        stage,
        touched: known.unwrap_or_default(),
    };
    let ends = RefCell::new(Vec::new());
    let parts = Box::new(Parts::new(job, &items, &ends));
    let held = Some(visible(job, dictionary)?);
    let mut found = walk::stream(&mut run, &mut cx, parts, Mode::Rewrite, (false, held))?;
    if first && cx.again {
        cx.stage.undo();
        job.work.set(work);
        job.pace.checkpoint.set(work.saturating_sub(WORK_STEP));
        let given = (marks, cx.stage, released);
        return content(job, given, (id, dictionary, kept), Some(cx.touched));
    }
    cx.stage.keep();
    let (made, replaced) = if found.changed() {
        let edits = (&*found.edits.list, found.damaged);
        let (made, replaced) = rewritten(job, cx.stage, edits, (&items, &ends.into_inner()))?;
        (Some(made), replaced)
    } else {
        (None, Vec::new())
    };
    let overlays = overlaid(&run, marks, (&mut found, released))?;
    released.add(id, (&found, &replaced), &cx.drawn);
    released.cut(
        cx.meshes
            .iter()
            .filter(|entry| entry.1.is_some())
            .map(|entry| entry.0.0),
    );
    if !found.added.is_empty() || !found.removed.is_empty() {
        let shown = shared::appearances(job, kept)?;
        let scope = Rc::clone(&run.scope);
        let own = walk::resources_with(&mut run, (&scope, &shown), &found, &cx.measured)?;
        dictionary.set(b"Resources", Some(own));
    }
    Ok((found, made, items, overlays))
}

/// Sets the `Contents` of the page `dictionary`: `rewritten` where changed, else its `items`,
/// then the fill of `marks` in default user space where one has a colour, and `overlays`
/// (12.5.6.23).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past the decoded limit or when object numbers run out, [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn filled(
    (job, stage): (&Job<'_>, &mut Stage),
    dictionary: &mut Object,
    (found, rewritten, items): (&Found, Option<Vec<Object>>, Vec<Object>),
    (marks, overlays): (&[Mark], &str),
) -> Result<(), PdfError> {
    let mut fill = marks::fill(marks);
    fill.push_str(overlays);
    let stream = |bytes: Vec<u8>| Object::Stream(Vec::new(), Data::Bytes(Arc::from(bytes)));
    let mut middle = match rewritten {
        Some(made) => made,
        None if fill.is_empty() => return Ok(()),
        None => items,
    };
    if fill.is_empty() {
        let one = (middle.len() == 1).then(|| middle.pop()).flatten();
        dictionary.set(b"Contents", Some(one.unwrap_or(Object::Array(middle))));
        return Ok(());
    }
    // What the content leaves open is closed first.
    let before = "q\n".repeat(found.stray.saturating_add(1));
    let mut after = String::from(if found.texting { "\nET" } else { "" });
    after.push_str(&"\nEMC".repeat(found.marked));
    after.push_str(&"\nQ".repeat(found.open.saturating_add(1)));
    after.push('\n');
    after.push_str(&fill);
    let mut all = vec![Object::Reference(
        stage.add(job, stream(before.into_bytes()))?,
    )];
    all.append(&mut middle);
    all.push(Object::Reference(
        stage.add(job, stream(after.into_bytes()))?,
    ));
    dictionary.set(b"Contents", Some(Object::Array(all)));
    Ok(())
}

/// Draws the overlays of `marks`, whose names `found` adds, and adds them to `released`
/// (12.5.6.23).
///
/// # Errors
///
/// As [`copy::fresh`].
fn overlaid(
    run: &Run<'_, '_>,
    marks: &Marks,
    (found, released): (&mut Found, &mut Released),
) -> Result<String, PdfError> {
    // Each overlay with its origin at its mark's corner (12.5.6.23).
    let mut overlays = String::new();
    for &(shown, corner) in marks.list().iter().filter_map(|mark| mark.overlay.as_ref()) {
        let name = copy::fresh(run, walk::PREFIX, &mut found.named, Category::XObject)?;
        overlays.push_str("q 1 0 0 1");
        for value in [corner.across, corner.down] {
            overlays.push(' ');
            number::decimal(&mut overlays, value);
        }
        overlays.push_str(" cm ");
        write_name(&mut overlays, &name);
        overlays.push_str(" Do Q\n");
        found
            .added
            .push((b"XObject", name, Object::Reference(shown)));
        released.overlay(shown, Rc::clone(&run.scope));
    }
    Ok(overlays)
}

/// The normalized `Rect` of `annotation`; none when it has none (7.9.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn rectangle(
    objects: Objects<'_>,
    overlay: &Overlay,
    annotation: &Object,
) -> Result<Option<[Fixed; 4]>, PdfError> {
    let Object::Array(items) = overlay.entry(objects, annotation, b"Rect")? else {
        return Ok(None);
    };
    let mut found = Vec::new();
    for item in items {
        let Some(number) = Fixed::from_object(&overlay.direct(objects, item)?) else {
            return Ok(None);
        };
        found.push(number);
    }
    Ok(match *found.as_slice() {
        [left, bottom, right, top] => Some([
            left.min(right),
            bottom.min(top),
            left.max(right),
            bottom.max(top),
        ]),
        _ => None,
    })
}

/// Redacts the page `id` where it has a mark, staging what changes and adding the widgets it
/// removes to `widgets`; whether it had one.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, a page that is no dictionary or, under strict, damaged content, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter or content it cannot cut, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn redact(
    job: &Job<'_>,
    (stage, released, widgets): (
        &mut Stage,
        &mut Released,
        &mut Vec<(ObjectId, Option<ObjectId>)>,
    ),
    id: ObjectId,
) -> Result<bool, PdfError> {
    let (objects, reading) = (job.objects, &*job.overlay);
    let mut dictionary = stage.get(job, id)?;
    if !matches!(dictionary, Object::Dictionary(_)) {
        return Err(objects.malformed());
    }
    let listed = match reading.entry(objects, &dictionary, b"Annots")? {
        Object::Array(items) => items,
        Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => Vec::new(),
    };
    let mut read: Vec<Mark> = Vec::new();
    for item in &listed {
        let value = reading.direct(objects, item.clone())?;
        read.extend(marks::read(job, &value)?);
    }
    if read.is_empty() {
        return Ok(false);
    }
    let marks = Marks::new(read);
    let rotated = job.tolerate(
        display::rotation(objects, reading, &dictionary),
        "7.7.3.4",
        "the page's Rotate is damaged",
    )?;
    let degrees = rotated.map_or(0, |found| found.0);
    let mut kept = annotations((job, &mut *stage), (&marks, degrees), listed)?;
    let walked = content(
        job,
        (&marks, stage, released),
        (id, &mut dictionary, &kept.left),
        None,
    )?;
    // A form a mark touched is one content item, as an annotation is (14.7.5.3).
    kept.parents
        .extend(walked.0.elements.iter().map(|&key| (key, None)));
    structure::clear(job, stage, (&walked.0.struck, &kept.parents), wordless)?;
    structure::moved(job, stage, &walked.0.moved)?;
    widgets.append(&mut kept.widgets);
    // What still refers to them, on any page, finds null (7.3.10).
    for removed in kept.removed {
        stage.set(job, removed, Object::Null)?;
    }
    dictionary.set(
        b"Annots",
        (!kept.left.is_empty()).then_some(Object::Array(kept.left)),
    );
    // What describes the page as it was goes with its thumbnail (14.3.2, 14.5, 14.13).
    for key in [b"AF".as_slice(), b"Metadata", b"PieceInfo", b"Thumb"] {
        dictionary.set(key, None);
    }
    let (found, rewritten, items, overlays) = walked;
    filled(
        (job, stage),
        &mut dictionary,
        (&found, rewritten, items),
        (marks.list(), &overlays),
    )?;
    stage.set(job, id, dictionary)?;
    Ok(true)
}

/// The annotation `item`, `value` read from object `id` where one, without its `IRT` and `Popup`
/// where they refer to one of `gone`; staged where it is its own object (12.5.2, 12.5.6.14).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn unlinked(
    (job, stage): (&Job<'_>, &mut Stage),
    (item, mut value, id): (Object, Object, Option<ObjectId>),
    gone: &Ids,
) -> Result<Object, PdfError> {
    let mut changed = false;
    for key in [&b"IRT"[..], b"Popup"] {
        if let Some(Object::Reference(found)) = value.get(key)
            && gone.contains(&held(found))
        {
            value.set(key, None);
            changed = true;
        }
    }
    match id {
        Some(found) if changed => {
            stage.set(job, found, value)?;
            Ok(item)
        }
        Some(_) | None => Ok(if changed { value } else { item }),
    }
}

/// What of default user space the page `dictionary` shows: its crop box within its media box, US
/// Letter without one; nothing where they cannot be read (7.7.3.3, 14.11.2).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn visible(job: &Job<'_>, dictionary: &Object) -> Result<[Fixed; 4], PdfError> {
    let (objects, reading) = (job.objects, &*job.overlay);
    let mut boxes = Vec::new();
    for key in [&b"MediaBox"[..], b"CropBox"] {
        let found = display::inherited(objects, reading, dictionary, key)
            .map(|value| Object::Dictionary(vec![(key.to_vec(), value)]))
            .and_then(|held| data::numbers::<4>(job, &held, key));
        match found {
            Ok(read) => boxes.push(read.map(|[one, two, three, four]| {
                [one.min(three), two.min(four), one.max(three), two.max(four)]
            })),
            Err(error) if error.code() == ErrorCode::Malformed => return Ok([Fixed::default(); 4]),
            Err(error) => return Err(error),
        }
    }
    let letter = [0, 0, 612, 792].map(Fixed::from_i64);
    let media = boxes.first().copied().flatten().unwrap_or(letter);
    let crop = boxes.get(1).copied().flatten().unwrap_or(media);
    Ok(walk::clipped(Some(media), crop))
}
