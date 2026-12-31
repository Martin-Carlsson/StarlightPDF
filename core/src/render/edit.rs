//! Changing text where it stands: the page is read, the text laid out, then the content
//! written with what changes, staged and set at once (ISO 32000-2:2020, 9.4).

mod arabic;
mod change;
mod follow;
mod fonts;
mod frame;
mod host;
mod layout;
mod paint;
mod plan;
mod request;
mod shown;
mod structure;
mod tokens;
mod view;
mod walk;

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};

use crate::drawing::EditTextOptions;
use crate::edit::{REPLACE, ReplaceTextOptions};
use crate::embedding::Codes;
use crate::extract::Search;
use crate::objects::ObjectId;
use crate::overlay::{Object, Overlay, Reading, fonts as added};
use crate::page::{self, display};
use crate::progress::Progress;
use crate::render::characters::recorded;
use crate::render::data::wide;
use crate::render::edit::change::{Change, compared, inside, replacing, selected};
use crate::render::edit::follow::{Seen, followed};
use crate::render::edit::fonts::Fonts;
use crate::render::edit::plan::Plan;
use crate::render::edit::request::Request;
use crate::render::edit::tokens::Maker;
use crate::render::edit::view::View;
use crate::render::edit::walk::{Context, extended, rewriting};
use crate::render::geometry::{Area, Matrix};
use crate::render::grouping::{Glyph, groups, push};
use crate::render::interpret::Run;
use crate::render::interpret::state::State;
use crate::render::job::{Pace, WORK_STEP};
use crate::render::origins::Origins;
use crate::render::rewrite::content::{Parts, rewritten};
use crate::render::rewrite::stage::Stage;
use crate::render::rewrite::structure::key;
use crate::render::{Subject, search};
use crate::store::{Bounds, Held, Objects, Store, allowed, work_limit};
use crate::{ErrorCode, PdfError};

/// About the bytes the count of a page's matches and its `Annots` array, as [`followed`] notes it, take.
const COUNTED: u64 = 0x80;

/// The operation errors of an edit name.
const OPERATION: &str = "Page::edit_text";

/// Changes the text of the page `target` as `options` say, what it reads held in `held`; all or
/// nothing.
///
/// # Errors
///
/// As [`Request::new`]; [`ErrorCode::InvalidArgument`] for a box without a character, [`ErrorCode::NotImplemented`] for text read downwards, [`ErrorCode::Unsupported`] for a character no font has, text or a color it cannot set again or lines to lay out anew two of which share a baseline, [`ErrorCode::Malformed`] for a damaged object or, under strict, a deviation, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn apply(
    target: &Subject<'_>,
    options: &EditTextOptions,
    held: &mut Held,
) -> Result<(), PdfError> {
    let request = Request::new(target.overlay, options)?;
    let objects = target.store.objects(OPERATION);
    let bounds = Bounds::default();
    let pace = Pace::new(&bounds, target.overlay, None, (work(objects), OPERATION));
    let first = target.overlay.next();
    let mut stage = Stage::budgeted(held, OPERATION)?;
    let mut fonts = Fonts::new(&request.fonts);
    let made = recorded(
        target,
        (&bounds, &pace),
        (held, ErrorCode::NotImplemented),
        |run, glyphs, origins, kept| {
            changed(
                run,
                (glyphs, origins),
                (target.id, &request, &mut fonts),
                (&mut stage, kept),
            )
        },
    );
    let reserved = stage.reserved();
    let done = made.and_then(|()| {
        // Unpaced, as its pace would ask for the lock the fonts are made under.
        committed(stage, &pace.overlay, (fonts, objects.within(&bounds)))
    });
    if done.is_err() {
        target.overlay.give_back(first, reserved);
    }
    done
}

/// Changes the page `id`, which shows `glyphs`, as `request` asks, in `stage`, drawing in `fonts`.
///
/// # Errors
///
/// As [`apply`].
fn changed<'request>(
    run: &mut Run<'_, '_>,
    (glyphs, origins): (&[Glyph], &Origins),
    (id, request, fonts): (ObjectId, &'request Request, &mut Fonts<'request>),
    (stage, held): (&mut Stage, &mut Held),
) -> Result<(), PdfError> {
    let job = run.job;
    let found = groups(job, glyphs, held)?;
    let view = View {
        glyphs,
        groups: &found,
        origins,
    };
    let elements = selected(job, &view, request, held)?;
    let change = match request.text.as_deref() {
        Some(text) => compared(job, &view, elements, text)?,
        None => Change {
            elements,
            inserts: Vec::new(),
        },
    };
    // Blanks of no line have no place for text.
    if change.elements.is_empty() && request.text.as_ref().is_some_and(|text| !text.is_empty()) {
        return Err(PdfError::new(ErrorCode::InvalidArgument, OPERATION));
    }
    let mut plan = Plan::default();
    // Blanks of no line, which no element is, go too.
    if request.text.as_ref().is_some_and(String::is_empty) {
        job.spend(u64::try_from(glyphs.len()).unwrap_or(u64::MAX))?;
        for (index, _) in glyphs
            .iter()
            .enumerate()
            .filter(|&(_, glyph)| inside(request.area, glyph))
        {
            push(job, held, &mut plan.gone, index)?;
        }
    }
    let mut kept = held.hold(0, OPERATION)?;
    made(
        run,
        (&view, &change, plan),
        (id, request, fonts),
        (stage, held),
        (&mut Seen::new(), &mut kept),
    )
}

/// Sets what `stage` holds in the overlay of `reading`, embedding what is drawn of `fonts` read from
/// `objects`; nothing where it holds nothing.
///
/// # Errors
///
/// As [`Stage::commit`] and [`added::embed`].
fn committed(
    stage: Stage,
    reading: &Reading,
    (mut fonts, objects): (Fonts<'_>, Objects<'_>),
) -> Result<(), PdfError> {
    if stage.is_empty() {
        return Ok(());
    }
    fonts.keep();
    let embedded: Vec<(&str, &Codes, Option<ObjectId>)> = fonts
        .codes
        .iter()
        .filter_map(|(index, own)| {
            let id = fonts.ids.get(*index).copied().flatten();
            Some((fonts.list.get(*index)?.name(), own, id))
        })
        .collect();
    let embed = |edits: &mut _| added::embed(edits, objects, &embedded);
    stage.commit(reading, (false, true, &embed), objects.operation())
}

/// Makes `change` of the text `view` shows of the page `id`, beside what `plan` has go, in `stage`,
/// drawing in `fonts`; `seen` as [`followed`] takes it.
///
/// # Errors
///
/// As [`apply`].
fn made<'request>(
    run: &mut Run<'_, '_>,
    (view, change, plan): (&View<'_>, &Change<'request>, Plan),
    (id, request, fonts): (ObjectId, &'request Request, &mut Fonts<'request>),
    (stage, held): (&mut Stage, &mut Held),
    seen: (&mut Seen, &mut Held),
) -> Result<(), PdfError> {
    let job = run.job;
    let mut maker = Maker {
        change,
        fonts,
        plan,
        request,
        view,
    };
    let mut last = None;
    for element in &change.elements {
        job.spend(1)?;
        let index = element.paragraph;
        if last == Some(index) {
            continue;
        }
        last = Some(index);
        let tokens = maker.tokens(run, index, held)?;
        if tokens.anew || request.color.is_some() {
            layout::laid(
                job,
                view,
                (index, tokens, request),
                (&mut *maker.fonts, &mut maker.plan, held),
            )?;
        }
    }
    let (used, mut whole) = (maker.fonts, maker.plan);
    whole.finish(job, view.origins, held)?;
    if whole.shows.is_empty() {
        return Ok(());
    }
    let codes = whole.placed.iter();
    used.shown
        .extend(codes.filter_map(|placed| Some((placed.mark.font?, placed.mark.given))));
    written(
        run,
        (view.origins, &whole),
        (id, request, &mut used.ids),
        (&mut *stage, held),
    )?;
    followed(job, view, (id, request, &whole), (stage, held), seen)
}

/// The pace of a replacement doing at most `work` in `bounds` on the page after `done` of `total`,
/// told to `progress`, stale once `reading` is.
fn pacing<'run>(
    (bounds, work): (&'run Bounds, u64),
    (done, total): (u64, u64),
    (reading, progress): (&Reading, Option<&'run dyn Progress>),
) -> Pace<'run> {
    bounds.work.set(work);
    Pace {
        checkpoint: Cell::new(work.saturating_sub(WORK_STEP)),
        done: Cell::new(done),
        height: Cell::new(total),
        operation: REPLACE,
        overlay: reading.again(),
        progress,
        work: &bounds.work,
    }
}

/// Replaces the matches of `search`, the search of `options`, in the document of `store` and
/// `overlay`, telling `progress` each page; how many, all or nothing.
///
/// # Errors
///
/// As [`page::find`]; for a page as [`search::hits`] and, where it has a match, as [`Request::replacing`], [`search::covers`] and [`apply`] for a box that holds them; [`ErrorCode::Cancelled`] when cancelled.
pub(crate) fn replace(
    (store, overlay): (&Arc<Store>, &Arc<Overlay>),
    progress: Option<&dyn Progress>,
    options: &ReplaceTextOptions,
    search: Search,
) -> Result<u64, PdfError> {
    let text = options.replacement.as_str();
    let grouped = options.regex && text.contains('$');
    // Its failure counts once there is a match.
    let request = Request::replacing(overlay, &options.fallback, (!grouped).then_some(text))
        .map_err(|error| error.code());
    let (first, reading) = (overlay.next(), Reading::new(overlay));
    let mut stage = Stage::budgeted(&store.hold(0, REPLACE)?, REPLACE)?;
    let listed = request.as_ref().map_or(&[][..], |checked| &checked.fonts);
    let mut fonts = Fonts::new(listed);
    let replaced = replaced(
        (store, overlay, &reading),
        (progress, search),
        (&request, text, grouped),
        (&mut stage, &mut fonts),
    );
    let reserved = stage.reserved();
    let done = replaced.and_then(|count| {
        let (objects, bounds) = (store.objects(REPLACE), Bounds::default());
        bounds.work.set(work(objects));
        committed(stage, &reading, (fonts, objects.within(&bounds)))?;
        Ok(count)
    });
    if done.is_err() {
        overlay.give_back(first, reserved);
    }
    done
}

/// As [`replace`], in `stage`: each match by `text`, where `grouped` with its groups.
///
/// # Errors
///
/// As [`replace`].
fn replaced<'request>(
    (store, overlay, reading): (&Arc<Store>, &Arc<Overlay>, &Reading),
    (progress, mut search): (Option<&dyn Progress>, Search),
    (asked, text, grouped): (&'request Result<Request, ErrorCode>, &'request str, bool),
    (stage, fonts): (&mut Stage, &mut Fonts<'request>),
) -> Result<u64, PdfError> {
    let (total, (_call, objects)) = (search.total(), store.call(REPLACE));
    let mut kept = store.hold(0, REPLACE)?;
    // The matches of each page changed, which a page tree may list twice.
    let mut known: BTreeMap<u32, u64> = BTreeMap::new();
    let mut seen = Seen::new();
    let (mut count, mut done) = (0_u64, 0_u64);
    loop {
        let (at, searched) = ((done, total), Bounds::default());
        // A search's work, so that a page fails as there.
        let limit = work_limit(objects, 0);
        let first = pacing((&searched, limit), at, (reading, progress));
        first.report()?;
        let Some(index) = search.page() else {
            return Ok(count);
        };
        done = done.saturating_add(1);
        let id = page::find(store, overlay, index)?.object();
        if let Some(&found) = known.get(&id.number) {
            count = count.saturating_add(found);
            continue;
        }
        let target = Subject { id, overlay, store };
        let (within, sought) = ((&searched, &first), (search.matcher(), index));
        let (hits, kept_hits) = search::paced(&target, within, sought, store.hold(0, REPLACE)?)?;
        if hits.is_empty() {
            continue;
        }
        drop((hits, kept_hits));
        let request = asked
            .as_ref()
            .map_err(|&code| PdfError::new(code, REPLACE))?;
        kept.take(COUNTED, REPLACE)?;
        let bounds = Bounds::default();
        // Each deviation once.
        bounds.warned.swap(&searched.warned);
        let pace = pacing((&bounds, work(objects)), at, (reading, progress));
        let mut held = store.hold(0, REPLACE)?;
        let found = recorded(
            &target,
            (&bounds, &pace),
            (&mut held, ErrorCode::Unsupported),
            |run, glyphs, origins, own| {
                let job = run.job;
                let template = grouped.then_some(text);
                let covers = search::covers(job, glyphs, (search.matcher(), template), own)?;
                let found = wide(covers.len());
                let groups = groups(job, glyphs, own)?;
                let view = View {
                    glyphs,
                    groups: &groups,
                    origins,
                };
                let change = replacing(job, &view, (covers, text), own)?;
                let plan = Plan::default();
                made(
                    run,
                    (&view, &change, plan),
                    (id, request, &mut *fonts),
                    (&mut *stage, own),
                    (&mut seen, &mut kept),
                )?;
                Ok(found)
            },
        )?;
        let _none: Option<u64> = known.insert(id.number, found);
        count = count.saturating_add(found);
    }
}

/// The work of changing a page of `objects`, whose changed content may be read twice more: walked,
/// then copied.
fn work(objects: Objects<'_>) -> u64 {
    let decoded = objects.decoded_limit().saturating_mul(2);
    allowed(objects, work_limit(objects, 0).saturating_add(decoded))
}

/// Writes the content of the page `id` as `plan` says, in `stage`, its text held beside `held`;
/// `fonts` are the objects of the fonts to draw in, by index, where used.
///
/// # Errors
///
/// As [`apply`].
fn written(
    run: &mut Run<'_, '_>,
    (origins, plan): (&Origins, &Plan),
    (id, request, fonts): (ObjectId, &Request, &mut Vec<Option<ObjectId>>),
    (stage, held): (&mut Stage, &Held),
) -> Result<(), PdfError> {
    let job = run.job;
    run.state = State::new(Matrix::identity(), Area::default());
    let mut dictionary = stage.get(job, id)?;
    let contents = job.tolerate(
        display::streams(job.objects, &job.overlay, dictionary.get(b"Contents")),
        "7.7.3.3",
        "Contents is neither a stream nor an array",
    )?;
    let items = contents.unwrap_or_default();
    let mut cx = Context {
        direct: BTreeMap::new(),
        elements: Vec::new(),
        fonts,
        held,
        kept: held.hold(0, job.objects.operation())?,
        last: None,
        moved: Vec::new(),
        origins,
        parents: key(job, &dictionary, b"StructParents")?,
        plan,
        request,
        stage,
        struck: Vec::new(),
    };
    let ends = RefCell::new(Vec::new());
    let parts = Box::new(Parts::new(job, &items, &ends));
    let mut walked = walk::stream(run, &mut cx, parts)?;
    rewriting(job, &mut walked)?;
    let edits = (&*walked.edits.list, walked.damaged);
    let (mut made, _) = rewritten(job, cx.stage, edits, (&items, &ends.into_inner()))?;
    // A form is one content item, as an annotation is (14.7.5.3).
    structure::clear(job, cx.stage, (&cx.struck, &cx.elements))?;
    structure::moved(job, cx.stage, &cx.moved)?;
    if !walked.added.is_empty() {
        let own = extended(job, run.scope.resources.value(), &walked.added)?;
        dictionary.set(b"Resources", Some(own));
    }
    let one = (made.len() == 1).then(|| made.pop()).flatten();
    dictionary.set(b"Contents", Some(one.unwrap_or(Object::Array(made))));
    cx.stage.set(job, id, dictionary)
}
