//! Content walked again for the operators an edit writes anew (ISO 32000-2:2020, 7.8.2, 8.10, 9.4,
//! 14.6).

use alloc::rc::Rc;
use core::mem;
use core::ops::ControlFlow;

use crate::PdfError;
use crate::objects::ObjectId;
use crate::overlay::{Object, fonts};
use crate::pull::Pull;
use crate::render::data::{self, Category};
use crate::render::edit::host::{self, Named};
use crate::render::edit::plan::{Plan, located};
use crate::render::edit::request::Request;
use crate::render::fixed::Fixed;
use crate::render::interpret::{self, Run, Taken, content, inline, name_operand, taken};
use crate::render::job::{self, Job};
use crate::render::origins::Origins;
use crate::render::rewrite::content::{Edit, Edits};
use crate::render::rewrite::copy::{self, Added, adding, fresh};
use crate::render::rewrite::stage::Stage;
use crate::render::rewrite::structure::{self, Level};
use crate::render::text::{self, Block};
use crate::syntax::write_name;

/// What names of resources copies add start with.
pub(super) const PREFIX: &str = "Edited";

/// The keys that tell the words of content that changes (14.9.4, 14.9.5).
pub(super) const WORDS: [&[u8]; 2] = [b"ActualText", b"E"];

/// What a walk needs beside the run.
pub(super) struct Context<'cx> {
    /// The `StructParent` keys of the forms whose text changes.
    pub elements: Vec<i64>,
    /// The objects of the fonts to draw in, once used.
    pub fonts: Vec<Option<ObjectId>>,
    /// Forms copied: each, its copy and the parent tree keys that lead to it.
    pub moved: Vec<(ObjectId, Option<ObjectId>, Vec<i64>)>,
    /// Where the characters come from.
    pub origins: &'cx Origins,
    /// The `StructParents` key of the content.
    pub parents: Option<i64>,
    /// What becomes of the operators.
    pub plan: &'cx Plan,
    /// What is asked for.
    pub request: &'cx Request,
    /// What changes.
    pub stage: &'cx mut Stage,
    /// The marked content whose text changes, by `StructParents` key and `MCID`.
    pub struck: Vec<(i64, i64)>,
}

impl Context<'_> {
    /// The operators that set the new color of text in `mode` (9.3.6).
    pub(super) fn color(&self, mode: u8) -> String {
        let set = self.request.color.as_ref();
        set.map_or_else(String::new, |colors| {
            let [ref fill, ref stroke] = *colors;
            if is_stroked(mode) { stroke } else { fill }.clone()
        })
    }

    /// The object of the font to draw in at `index`; an added one's own is made with the others.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when numbers run out, else as [`Stage::add`].
    pub(super) fn font(&mut self, job: &Job<'_>, index: usize) -> Result<ObjectId, PdfError> {
        if let Some(&Some(known)) = self.fonts.get(index) {
            return Ok(known);
        }
        let font = self
            .request
            .fonts
            .get(index)
            .ok_or_else(|| job.unsupported())?;
        let made = if let Some(entries) = font.dictionary() {
            self.stage.add(job, entries)?
        } else {
            let added = fonts::find(&job.overlay, font.name());
            match added.and_then(|found| found.ids().first().copied()) {
                Some(own) => own,
                None => self.stage.reserve(job)?,
            }
        };
        if let Some(slot) = self.fonts.get_mut(index) {
            *slot = Some(made);
        }
        Ok(made)
    }
}

/// What lasts as long as one stream.
pub(super) struct Frame {
    /// The resources its copy adds.
    pub added: Vec<Added>,
    /// The call that runs it; none for the page's content.
    pub call: Option<usize>,
    /// Its text changes.
    pub changed: bool,
    /// Its changes.
    pub edits: Edits,
    /// The fonts it names anew.
    pub fonts: Vec<(Named, Vec<u8>)>,
    /// The marked-content levels.
    pub marked: Vec<Level>,
    /// How many names were tried.
    pub named: u32,
    /// What sets the colors as they are, to fill and to stroke; none where not known.
    pub paints: [Option<Paint>; 2],
    /// The leading and `paints` that `q` saved.
    pub saved: Vec<(Fixed, [Option<Paint>; 2])>,
    /// The text object.
    pub text: Option<Block>,
}

impl Frame {
    /// The operators that set the color of text in `mode` as it is.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) where only the caller names it.
    pub(super) fn paint(&self, job: &Job<'_>, mode: u8) -> Result<String, PdfError> {
        let [ref fill, ref stroke] = self.paints;
        let own = if is_stroked(mode) { stroke } else { fill };
        let paint = own.as_ref().ok_or_else(|| job.unsupported())?;
        Ok([&*paint.space, &*paint.color].concat())
    }
}

/// What set a color.
#[derive(Clone)]
pub(super) struct Paint {
    /// The operator that set it, after its space.
    color: Rc<str>,
    /// It holds in any stream.
    device: bool,
    /// The operator that set its space; empty where `color` does.
    space: Rc<str>,
}

/// What a stream becomes.
pub(super) struct Walked {
    /// The resources its copy adds.
    pub added: Vec<Added>,
    /// Its data is damaged.
    pub damaged: bool,
    /// Its changes.
    pub edits: Edits,
}

/// Walks one stream.
struct Walking<'walk, 'cx> {
    /// What the walk needs.
    cx: &'walk mut Context<'cx>,
    /// What lasts as long as the stream.
    frame: Box<Frame>,
}

impl content::Walker for Walking<'_, '_> {
    type Stepped = (u64, Result<Option<String>, PdfError>);

    fn operation(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut content::Operations<'_>,
        named: (&[u8], &[Object]),
    ) -> Self::Stepped {
        let begun = operations.begun();
        (
            begun,
            step(run, self.cx, &mut self.frame, operations, named),
        )
    }

    fn read(
        &mut self,
        run: &mut Run<'_, '_>,
        _operations: &mut content::Operations<'_>,
        read: content::Read,
    ) -> Result<ControlFlow<()>, PdfError> {
        content::passed(run.job, read)
    }

    fn stepped(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut content::Operations<'_>,
        _name: &[u8],
        (from, stepped): Self::Stepped,
    ) -> Result<ControlFlow<()>, PdfError> {
        let changed = run.job.tolerate(stepped, "7.8.2", content::UNRUN)?;
        if let Some(text) = changed.flatten() {
            let to = operations.input().position();
            let edit = Edit { from, text, to };
            self.frame.edits.add(run.job, edit)?;
        }
        Ok(ControlFlow::Continue(()))
    }
}

/// Follows the color operator `name` of `operands` (8.6.8).
fn colored(frame: &mut Frame, name: &[u8], operands: &[Object]) {
    let [ref mut fill, ref mut stroke] = frame.paints;
    let slot = if name.first().is_some_and(u8::is_ascii_uppercase) {
        stroke
    } else {
        fill
    };
    let mut text = String::new();
    for operand in operands {
        operand.syntax(&mut text);
        text.push(' ');
    }
    text.push_str(&String::from_utf8_lossy(name));
    text.push(' ');
    let numbers = operands.iter().all(|own| Fixed::from_object(own).is_some());
    match name {
        b"cs" | b"CS" => {
            let device = matches!(
                operands.first().and_then(data::name),
                Some(b"DeviceCMYK" | b"DeviceGray" | b"DeviceRGB")
            );
            *slot = Some(Paint {
                color: Rc::from(""),
                device,
                space: Rc::from(text),
            });
        }
        b"sc" | b"SC" | b"scn" | b"SCN" => {
            if let Some(paint) = slot.as_mut() {
                // A device color's space is set by it alone.
                if paint.space.is_empty() {
                    paint.space = Rc::clone(&paint.color);
                }
                paint.color = Rc::from(text);
                paint.device &= numbers;
            }
        }
        _ if numbers => {
            *slot = Some(Paint {
                color: Rc::from(text),
                device: true,
                space: Rc::from(""),
            });
        }
        _ => {}
    }
}

/// The marked-content level `level` closed: where its text changes, its property list without its
/// words, and its `MCID` struck (14.6, 14.7.4.4).
///
/// # Errors
///
/// As [`structure::relisted`] and [`fresh`].
fn ended(
    run: &Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    mut level: Level,
) -> Result<(), PdfError> {
    if !level.touched {
        return Ok(());
    }
    if let (Some(key), Some(id)) = (cx.parents, level.id) {
        cx.struck.push((key, id));
    }
    let Some(list) = level.properties.take() else {
        return Ok(());
    };
    let relisted = structure::relisted(run.job, cx.stage, (&level, &list), &WORDS)?;
    let Some((mut text, made)) = relisted else {
        return Ok(());
    };
    if level.name.is_some() {
        let name = fresh(run, PREFIX, &mut frame.named, Category::Properties)?;
        write_name(&mut text, &name);
        frame.added.push((b"Properties", name, made));
    } else {
        made.syntax(&mut text);
    }
    text.push_str(" BDC");
    let (from, to) = level.span;
    frame.edits.add(run.job, Edit { from, text, to })
}

/// The form `XObject` resource `key` the call `call` draws: `Do` of its copy (8.10.1).
///
/// # Errors
///
/// As [`walk`] and [`copy::form`].
fn form(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    (key, call): (&[u8], usize),
) -> Result<Option<String>, PdfError> {
    let job = run.job;
    let Some(found) = data::named(job, &run.scope, Category::XObject, key)? else {
        return Ok(None);
    };
    job.spend(job::NESTING_WORK)?;
    let (owner, id) = (found.value(), found.id());
    let resources = data::entry(job, owner, b"Resources")?;
    let own = structure::key(job, owner, b"StructParents")?;
    let element = structure::key(job, owner, b"StructParent")?;
    let opened = data::open(job, &mut run.caches.streams, &found)?;
    let given = Some(&resources).filter(|listed| !matches!(*listed.value(), Object::Null));
    let outer = Rc::clone(&run.scope);
    let parents = mem::replace(&mut cx.parents, own);
    let matrix = run.state.matrix;
    let result = interpret::enter(
        run,
        (matrix, given),
        (id.map(|reached| (reached, "8.10.1")), 1),
        |inside| {
            let inner = Rc::clone(&inside.scope);
            let shared = Rc::ptr_eq(&inner, &outer);
            // A name means the same only in the same resources.
            let known = |paint: &Option<Paint>| paint.clone().filter(|held| shared || held.device);
            let paints = [known(&frame.paints[0]), known(&frame.paints[1])];
            walk(inside, cx, opened, (Some(call), paints)).map(|walked| (walked, inner))
        },
    );
    cx.parents = parents;
    let ((walked, changed), inner) = result?;
    if changed {
        touched(frame);
        cx.elements.extend(element);
    }
    if walked.edits.list.is_empty() {
        return Ok(None);
    }
    let made = copy::form(run, cx.stage, (&found, &walked.edits.list), |inside| {
        adding(inside.job, inner.resources.value().clone(), &walked.added)
    })?;
    if let Some(reached) = id {
        let keys = element.into_iter().chain(own).collect();
        cx.moved.push((reached, Some(made), keys));
    }
    copy::drawn(run, PREFIX, (&mut frame.named, &mut frame.added), made).map(Some)
}

/// Whether `mode` strokes text alone (9.3.6).
const fn is_stroked(mode: u8) -> bool {
    matches!(mode, 1 | 5)
}

/// Runs the text operator `name` of `operands` that `block` holds, begun at `at`: what it becomes,
/// where changed.
///
/// # Errors
///
/// As [`text::operator`] and [`host::rewritten`].
fn shown(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    (block, at): (&mut Block, u64),
    (name, operands): (&[u8], &[Object]),
) -> Result<Option<String>, PdfError> {
    if matches!(name, b"T*" | b"Td" | b"TD" | b"Tm") {
        text::operator(run, block, name, operands)?;
        return Ok(None);
    }
    if matches!(name, b"'" | b"\"") {
        text::operator(run, block, b"T*", &[])?;
    }
    let Some(index) = located(&cx.plan.shows, frame.call, at) else {
        return Ok(None);
    };
    if cx.plan.changed.binary_search(&index).is_ok() {
        touched(frame);
    }
    host::rewritten(run, cx, frame, (name, operands), (index, block.line())).map(Some)
}

/// Runs the operator `name` as far as text needs: what it becomes, where changed.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for wrong operands, else as [`shown`], [`form`] and [`ended`].
fn step(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    operations: &mut content::Operations<'_>,
    (name, operands): (&[u8], &[Object]),
) -> Result<Option<String>, PdfError> {
    let job = run.job;
    let Taken::Given(given, _) = taken(name, operands) else {
        return Ok(None);
    };
    let at = operations.begun();
    match name {
        // Fewer deeper, so nesting does not multiply them.
        b"q" if frame.saved.len() >= job::SAVED >> run.depth.min(6) => return Err(job.capped()),
        b"q" => frame
            .saved
            .push((run.state.text.leading, frame.paints.clone())),
        b"Q" => {
            if let Some((leading, paints)) = frame.saved.pop() {
                (run.state.text.leading, frame.paints) = (leading, paints);
            }
        }
        b"TL" => {
            let [leading] = interpret::numbers(job, given)?;
            run.state.text.leading = leading;
        }
        b"BT" if frame.text.is_none() => frame.text = Some(text::begin(run, (None, 0))?),
        b"ET" => drop(frame.text.take()),
        b"T*" | b"Td" | b"TD" | b"Tj" | b"TJ" | b"Tm" | b"'" | b"\"" => {
            if let Some(mut block) = frame.text.take() {
                let done = shown(run, cx, frame, (&mut block, at), (name, given));
                frame.text = Some(block);
                return done;
            }
        }
        b"BI" => {
            let _image: Option<Vec<u8>> = inline::pass(run, operations)?;
        }
        b"Do" => {
            let key = name_operand(job, given, 0)?;
            if let Some(call) = located(&cx.plan.calls, frame.call, at) {
                return form(run, cx, frame, (key, call));
            }
        }
        b"BDC" | b"BMC" => {
            // As deep as states are saved.
            if frame.marked.len() >= job::SAVED {
                return Err(job.limit());
            }
            let span = (at, operations.input().position());
            let read = structure::level(run, (name, given), span, &WORDS);
            let level = match job.tolerate(read, "14.6.2", "a property list is damaged")? {
                Some(found) => found,
                None => structure::level(run, (b"BMC", given), span, &WORDS)?,
            };
            frame.marked.push(level);
        }
        b"EMC" => {
            if let Some(level) = frame.marked.pop() {
                ended(run, cx, frame, level)?;
            }
        }
        b"cs" | b"CS" | b"g" | b"G" | b"k" | b"K" | b"rg" | b"RG" | b"sc" | b"SC" | b"scn"
        | b"SCN"
            if cx.request.color.is_some() =>
        {
            colored(frame, name, given);
        }
        _ => {}
    }
    Ok(None)
}

/// Walks the page's content `data`.
///
/// # Errors
///
/// As [`walk`].
pub(super) fn stream(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    data: Box<dyn Pull + '_>,
) -> Result<Walked, PdfError> {
    // The colors a page begins with (8.4.1).
    let paints = ["0 g ", "0 G "].map(|color| {
        Some(Paint {
            color: Rc::from(color),
            device: true,
            space: Rc::from(""),
        })
    });
    Ok(walk(run, cx, data, (None, paints))?.0)
}

/// Notes that text of the marked content open changes.
fn touched(frame: &mut Frame) {
    frame.changed = true;
    for level in &mut frame.marked {
        level.touched = true;
    }
}

/// Walks the content `data` of `call`, begun with the colors `paints`: what it becomes, and whether
/// its text changes.
///
/// # Errors
///
/// As [`step`].
fn walk(
    run: &mut Run<'_, '_>,
    context: &mut Context<'_>,
    data: Box<dyn Pull + '_>,
    (call, paints): (Option<usize>, [Option<Paint>; 2]),
) -> Result<(Walked, bool), PdfError> {
    let job = run.job;
    let outer = job.damaged.replace(false);
    let mut operations = content::read(job, data);
    // Boxed: content nests, and the stack is small on WebAssembly.
    let mut walking = Walking {
        cx: context,
        frame: Box::new(Frame {
            added: Vec::new(),
            call,
            changed: false,
            edits: Edits::default(),
            fonts: Vec::new(),
            marked: Vec::new(),
            named: 0,
            paints,
            saved: Vec::new(),
            text: None,
        }),
    };
    content::drive(run, &mut operations, &mut walking)?;
    let Walking { cx, mut frame } = walking;
    let damaged = job.damaged.replace(outer);
    while let Some(level) = frame.marked.pop() {
        ended(run, cx, &mut frame, level)?;
    }
    let mut edits = frame.edits;
    edits.list.sort_by_key(|edit| edit.from);
    let walked = Walked {
        added: frame.added,
        damaged,
        edits,
    };
    Ok((walked, frame.changed))
}
