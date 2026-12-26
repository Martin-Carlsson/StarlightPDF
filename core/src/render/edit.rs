//! Changing a paragraph's text where it stands: the page is read, the text laid out, then the content
//! written with what changes, staged and set at once (ISO 32000-2:2020, 9.4).

mod change;
mod follow;
mod fonts;
mod frame;
mod host;
mod layout;
mod paint;
mod plan;
mod request;
mod structure;
mod tokens;
mod view;
mod walk;

use alloc::collections::{BTreeMap, BTreeSet};
use core::cell::RefCell;

use crate::drawing::EditTextOptions;
use crate::embedding::Codes;
use crate::objects::ObjectId;
use crate::overlay::{Object, fonts as added};
use crate::page::display;
use crate::render::Subject;
use crate::render::characters::recorded;
use crate::render::edit::change::{Change, compared, inside, selected};
use crate::render::edit::follow::followed;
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
use crate::render::job::Pace;
use crate::render::origins::Origins;
use crate::render::rewrite::content::{Parts, rewritten};
use crate::render::rewrite::stage::Stage;
use crate::render::rewrite::structure::key;
use crate::store::{Bounds, Held, allowed, work_limit};
use crate::{ErrorCode, PdfError};

/// The operation errors name.
const OPERATION: &str = "Page::edit_text";

/// The codes drawn of the added fonts and the fonts' objects, each by the font's index.
type Drawn = (BTreeMap<usize, Codes>, Vec<Option<ObjectId>>);

/// Changes the text of the page `target` as `options` say, what it reads held in `held`; all or
/// nothing.
///
/// # Errors
///
/// As [`Request::new`]; [`ErrorCode::InvalidArgument`] for a box without a character, [`ErrorCode::NotImplemented`] for text read from the right or downwards, [`ErrorCode::Unsupported`] for a character no font has, text or a color it cannot set again or lines to lay out anew two of which share a baseline, [`ErrorCode::Malformed`] for a damaged object or, under strict, a deviation, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn apply(
    target: &Subject<'_>,
    options: &EditTextOptions,
    held: &mut Held,
) -> Result<(), PdfError> {
    let request = Request::new(target.overlay, options)?;
    let objects = target.store.objects(OPERATION);
    let bounds = Bounds::default();
    // Changed content may be read twice more: walked, then copied.
    let decoded = objects.decoded_limit().saturating_mul(2);
    let work = allowed(objects, work_limit(objects, 0).saturating_add(decoded));
    let pace = Pace::new(&bounds, target.overlay, None, (work, OPERATION));
    let first = target.overlay.next();
    let mut stage = Stage::budgeted(held, OPERATION)?;
    let made = recorded(
        target,
        (&bounds, &pace),
        held,
        |run, glyphs, origins, kept| {
            changed(
                run,
                (glyphs, origins),
                (target.id, &request),
                (&mut stage, kept),
            )
        },
    );
    let reserved = stage.reserved();
    let done = made.and_then(|drawn| {
        let Some((codes, ids)) = drawn else {
            return Ok(());
        };
        let embedded: Vec<(&str, &Codes, Option<ObjectId>)> = codes
            .iter()
            .filter_map(|(index, own)| {
                let id = ids.get(*index).copied().flatten();
                Some((request.fonts.get(*index)?.name(), own, id))
            })
            .collect();
        // Unpaced, as its pace would ask for the lock the fonts are made under.
        let reading = objects.within(&bounds);
        let embed = |edits: &mut _| added::embed(edits, reading, &embedded);
        stage.commit(&pace.overlay, (false, true, &embed), OPERATION)
    });
    if done.is_err() {
        target.overlay.give_back(first, reserved);
    }
    done
}

/// Changes the page `id`, which shows `glyphs`, as `request` asks, in `stage`; none where nothing
/// changes.
///
/// # Errors
///
/// As [`apply`].
fn changed(
    run: &mut Run<'_, '_>,
    (glyphs, origins): (&[Glyph], &Origins),
    (id, request): (ObjectId, &Request),
    (stage, held): (&mut Stage, &mut Held),
) -> Result<Option<Drawn>, PdfError> {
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
            insert: None,
            replaced: 0..0,
        },
    };
    // Blanks of no line have no place for text.
    if change.elements.is_empty() && request.text.as_ref().is_some_and(|text| !text.is_empty()) {
        return Err(PdfError::new(ErrorCode::InvalidArgument, OPERATION));
    }
    let mut maker = Maker {
        change: &change,
        fonts: Fonts::new(&request.fonts),
        plan: Plan::default(),
        request,
        view: &view,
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
                &view,
                (index, &tokens, request),
                (&mut maker.plan, held),
            )?;
        }
    }
    let (mut fonts, mut plan) = (maker.fonts, maker.plan);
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
    plan.finish(job, origins, held)?;
    if plan.shows.is_empty() {
        return Ok(None);
    }
    let shown: BTreeSet<(usize, [u8; 4])> = plan
        .placed
        .iter()
        .filter_map(|placed| Some((placed.mark.font?, placed.mark.given)))
        .collect();
    fonts.keep(&shown);
    let ids = written(run, (origins, &plan), (id, request), (&mut *stage, held))?;
    followed(job, &view, (id, request, &plan), (stage, held))?;
    Ok(Some((fonts.codes, ids)))
}

/// Writes the content of the page `id` as `plan` says, in `stage`, its text held beside `held`: the
/// objects of the fonts to draw in, by index, where used.
///
/// # Errors
///
/// As [`apply`].
fn written(
    run: &mut Run<'_, '_>,
    (origins, plan): (&Origins, &Plan),
    (id, request): (ObjectId, &Request),
    (stage, held): (&mut Stage, &Held),
) -> Result<Vec<Option<ObjectId>>, PdfError> {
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
        fonts: vec![None; request.fonts.len()],
        held,
        kept: held.hold(0, OPERATION)?,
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
    cx.stage.set(job, id, dictionary)?;
    Ok(cx.fonts)
}
