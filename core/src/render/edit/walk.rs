//! Content walked again for the operators an edit writes anew (ISO 32000-2:2020, 7.8.2, 8.10, 9.4,
//! 14.6).

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use core::mem;
use core::ops::ControlFlow;

use crate::PdfError;
use crate::objects::ObjectId;
use crate::overlay::{Object, fonts};
use crate::pull::Pull;
use crate::render::data::{self, Category, Resolved, Scope};
use crate::render::edit::host::{self, Named};
use crate::render::edit::paint::{self, Begun, Paint, Parameters, Set, is_stroked};
use crate::render::edit::plan::{Plan, located};
use crate::render::edit::request::Request;
use crate::render::fixed::Fixed;
use crate::render::geometry::Matrix;
use crate::render::interpret::state::Selected;
use crate::render::interpret::{self, Run, Taken, content, inline, name_operand, taken};
use crate::render::job::{self, Job};
use crate::render::origins::Origins;
use crate::render::rewrite::content::{Edit, Edits};
use crate::render::rewrite::copy::{self, Added, adding, fresh};
use crate::render::rewrite::number::decimal;
use crate::render::rewrite::stage::Stage;
use crate::render::rewrite::structure::{self, Level};
use crate::render::text::{self, Block};
use crate::store::Held;
use crate::syntax::write_name;

/// About the bytes a resource added takes beside its value: its entry, among those added as they
/// double, then in the copy, and its name in each.
pub(super) const ADDED: u64 = 0x200;

/// Work of compressing a byte of text.
pub(super) const DEFLATE_WORK: u64 = 8;

/// The most bytes of text a stream's changes write, so that no allocation for them is larger than
/// 256 MiB as it doubles.
pub(super) const MOST: u64 = 1 << 27;

/// What names of resources copies add start with.
pub(super) const PREFIX: &str = "Edited";

/// About the bytes a state `q` saved takes: itself, as their list doubles, and its parameters' list.
const STATE: u64 = 0x800;

/// The keys that tell the words of content that changes (14.9.4, 14.9.5).
pub(super) const WORDS: [&[u8]; 2] = [b"ActualText", b"E"];

/// What a walk needs beside the run.
pub(super) struct Context<'cx> {
    /// The objects made of dictionaries given directly, by syntax.
    pub direct: BTreeMap<String, ObjectId>,
    /// The `StructParent` keys of the forms whose text changes.
    pub elements: Vec<i64>,
    /// The objects of the fonts to draw in, once used.
    pub fonts: &'cx mut Vec<Option<ObjectId>>,
    /// What the edit holds of the memory budget, beside which its text is held.
    pub held: &'cx Held,
    /// What holds `direct`.
    pub kept: Held,
    /// The form last copied, which one that becomes the same shares.
    pub last: Option<Last>,
    /// Forms copied: each, its copy and the parent tree keys that lead to it.
    pub moved: Vec<(ObjectId, ObjectId, Vec<i64>)>,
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

    /// An object that is the dictionary `given`, one for all that are alike.
    ///
    /// # Errors
    ///
    /// As [`Stage::add`].
    pub(super) fn indirect(&mut self, job: &Job<'_>, given: &Object) -> Result<ObjectId, PdfError> {
        job.spend(data::size(given))?;
        let mut text = String::new();
        given.syntax(&mut text);
        if let Some(&known) = self.direct.get(&text) {
            return Ok(known);
        }
        let made = self.stage.add(job, given.clone())?;
        // Staged, it is held again.
        self.kept
            .take(data::wide(text.capacity()), job.objects.operation())?;
        let _none: Option<ObjectId> = self.direct.insert(text, made);
        Ok(made)
    }
}

/// What lasts as long as one stream.
pub(super) struct Frame {
    /// The resources its copy adds.
    pub added: Vec<Added>,
    /// The text line matrix is not what the content before set, but the text matrix.
    pub adrift: bool,
    /// How it began.
    pub begun: Rc<Begun>,
    /// The call that runs it; none for the page's content.
    pub call: Option<usize>,
    /// What color operators of its callers are in it.
    pub carried: Vec<(Rc<Set>, String)>,
    /// Its text changes.
    pub changed: bool,
    /// Its changes.
    pub edits: Edits,
    /// The fonts it names anew.
    pub fonts: Vec<(Named, Vec<u8>)>,
    /// What its changes hold.
    pub held: Held,
    /// The property lists named anew, by name and whether a layer's; none for one staged in place.
    pub lists: BTreeMap<(Vec<u8>, bool), Option<Vec<u8>>>,
    /// The marked-content levels.
    pub marked: Vec<Level>,
    /// How many names were tried.
    pub named: u32,
    /// What sets the colors as they are, to fill and to stroke.
    pub paints: [Paint; 2],
    /// What `q` saved.
    pub saved: Vec<Saved>,
    /// The parameters set, where the color changes.
    pub state: Rc<Parameters>,
    /// The text object.
    pub text: Option<Block>,
}

impl Frame {
    /// Adds `edit`, holding its text.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past [`MOST`] bytes, else as [`Edits::add`].
    fn add(&mut self, job: &Job<'_>, edit: Edit) -> Result<(), PdfError> {
        // The list doubles, old and new held at once.
        let bytes = size_of::<Edit>()
            .saturating_mul(3)
            .saturating_add(edit.text.capacity());
        self.held.take(data::wide(bytes), job.objects.operation())?;
        self.edits.add(job, edit)?;
        if self.edits.texts > MOST {
            return Err(job.limit());
        }
        Ok(())
    }

    /// That of the content of `call`, begun as `begun`, what it holds beside `held`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out.
    pub(super) fn new(
        job: &Job<'_>,
        held: &Held,
        (call, begun): (Option<usize>, Rc<Begun>),
    ) -> Result<Self, PdfError> {
        let paints = begun.paints.clone();
        let state = Rc::clone(&begun.state);
        Ok(Self {
            added: Vec::new(),
            adrift: false,
            begun,
            call,
            carried: Vec::new(),
            changed: false,
            edits: Edits::default(),
            fonts: Vec::new(),
            held: held.hold(0, job.objects.operation())?,
            lists: BTreeMap::new(),
            marked: Vec::new(),
            named: 0,
            paints,
            saved: Vec::new(),
            state,
            text: None,
        })
    }
}

/// A form copied.
pub(super) struct Last {
    /// The form.
    from: ObjectId,
    /// Its copy.
    made: ObjectId,
    /// The resources it ran in.
    scope: Rc<Scope>,
    /// What it became.
    walked: Walked,
}

/// What `q` saves.
pub(super) struct Saved {
    /// The leading.
    leading: Fixed,
    /// From the content's space to the page's.
    matrix: Matrix,
    /// The colors.
    paints: [Paint; 2],
    /// The spaces they are in.
    spaces: [Selected; 2],
    /// The parameters.
    state: Rc<Parameters>,
}

/// What a stream becomes.
pub(super) struct Walked {
    /// The resources its copy adds.
    pub added: Vec<Added>,
    /// Its data is damaged.
    pub damaged: bool,
    /// Its changes.
    pub edits: Edits,
    /// What they hold.
    pub held: Held,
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
            self.frame.add(run.job, edit)?;
        }
        Ok(ControlFlow::Continue(()))
    }
}

/// The marked-content level `level` closed: where its text changes, its property list without its
/// words, and its `MCID` struck (14.6, 14.7.4.4).
///
/// # Errors
///
/// As [`structure::relisted`], [`fresh`] and [`Frame::add`].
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
    let mut text = String::new();
    if let Some(given) = level.name.take() {
        // Each list once, as many levels may name it.
        let key = (given, level.tag == b"OC");
        let name = if let Some(known) = frame.lists.get(&key) {
            known.clone()
        } else {
            let made = named(run, cx, frame, (&level, &list))?;
            let _none: Option<Option<Vec<u8>>> = frame.lists.insert(key, made.clone());
            made
        };
        let Some(own) = name else {
            return Ok(());
        };
        write_name(&mut text, &level.tag);
        text.push(' ');
        write_name(&mut text, &own);
    } else if let Some((tag, made)) =
        structure::relisted(run.job, cx.stage, (&level, &list), &WORDS)?
    {
        text = tag;
        made.syntax(&mut text);
    } else {
        return Ok(());
    }
    text.push_str(" BDC");
    let (from, to) = level.span;
    frame.add(run.job, Edit { from, text, to })
}

/// `resources` with those `added`, the bytes copied charged as work.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) once work runs out, else as [`adding`].
pub(super) fn extended(
    job: &Job<'_>,
    resources: &Object,
    added: &[Added],
) -> Result<Object, PdfError> {
    job.spend(data::size(resources))?;
    let made = adding(job, resources.clone(), added)?;
    job.spend(data::size(&made))?;
    Ok(made)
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
    let parents = mem::replace(&mut cx.parents, own);
    let matrix = data::matrix(job, owner, b"Matrix")?.then(&run.state.matrix);
    let result = interpret::enter(
        run,
        (matrix, given),
        (id.map(|reached| (reached, "8.10.1")), 1),
        |inside| {
            let inner = Rc::clone(&inside.scope);
            let begun = Rc::new(Begun {
                base: matrix,
                paints: frame.paints.clone(),
                scope: Rc::clone(&inner),
                state: Rc::clone(&frame.state),
            });
            walk(inside, cx, opened, (Some(call), begun)).map(|walked| (walked, inner))
        },
    );
    cx.parents = parents;
    let ((mut walked, changed), inner) = result?;
    if changed {
        touched(frame);
        cx.elements.extend(element);
    }
    if walked.edits.list.is_empty() {
        return Ok(None);
    }
    let last = cx.last.as_ref().filter(|last| {
        Some(last.from) == id
            && (given.is_some() || Rc::ptr_eq(&last.scope, &inner))
            && last.walked.added.is_empty()
            && walked.added.is_empty()
            && last.walked.edits.list == walked.edits.list
    });
    let made = if let Some(known) = last {
        known.made
    } else {
        rewriting(job, &mut walked)?;
        let made = copy::form(run, cx.stage, (&found, &walked.edits.list), |inside| {
            extended(inside.job, inner.resources.value(), &walked.added)
        })?;
        cx.last = id.map(|from| Last {
            from,
            made,
            scope: inner,
            walked,
        });
        made
    };
    if let Some(reached) = id {
        let keys = element.into_iter().chain(own).collect();
        cx.moved.push((reached, made, keys));
    }
    frame.held.take(ADDED, job.objects.operation())?;
    copy::drawn(run, PREFIX, (&mut frame.named, &mut frame.added), made).map(Some)
}

/// The name of the property list `list` of `level` without its words, which `frame` adds; none where
/// staged in place.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, else as [`structure::relisted`] and [`fresh`].
fn named(
    run: &Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    (level, list): (&Level, &Resolved),
) -> Result<Option<Vec<u8>>, PdfError> {
    let job = run.job;
    let Some((_, made)) = structure::relisted(job, cx.stage, (level, list), &WORDS)? else {
        return Ok(None);
    };
    let bytes = made.held().saturating_add(ADDED);
    frame.held.take(bytes, job.objects.operation())?;
    let name = fresh(run, PREFIX, &mut frame.named, Category::Properties)?;
    frame.added.push((b"Properties", name.clone(), made));
    Ok(Some(name))
}

/// Holds what writing the changes of `walked` takes: the data they become, at most their text,
/// grown by doubling, then copied.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, else as [`Job::spend`].
pub(super) fn rewriting(job: &Job<'_>, walked: &mut Walked) -> Result<(), PdfError> {
    let texts = walked.edits.texts;
    job.spend(texts.saturating_mul(DEFLATE_WORK))?;
    let bytes = texts.saturating_mul(3);
    walked.held.take(bytes, job.objects.operation())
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
        if !mem::take(&mut frame.adrift) || name == b"Tm" {
            return Ok(None);
        }
        let mut text = String::new();
        if name == b"TD" {
            decimal(&mut text, run.state.text.leading);
            text.push_str(" TL ");
        }
        host::placed(&mut text, &block.line());
        return Ok(Some(text));
    }
    let next = matches!(name, b"'" | b"\"");
    if name == b"\"" {
        let _set: [Fixed; 2] = interpret::numbers(run.job, operands.get(..2).unwrap_or_default())?;
    }
    if next {
        text::operator(run, block, b"T*", &[])?;
    }
    let Some(index) = located(&cx.plan.shows, frame.call, at) else {
        if !next || !mem::take(&mut frame.adrift) {
            return Ok(None);
        }
        let mut text = String::new();
        let line = block.line();
        host::led(&mut text, run.job, (name, operands), (&line, true))?;
        if let Some(string @ &Object::String(_)) = operands.last() {
            string.syntax(&mut text);
            text.push_str(" Tj");
        }
        return Ok(Some(text));
    };
    if cx.plan.changed.binary_search(&index).is_ok() {
        touched(frame);
    }
    let made = host::rewritten(run, cx, frame, (name, operands), (index, block.line()));
    whole(run.job, made).map(Some)
}

/// Runs the operator `name` as far as text needs: what it becomes, where changed.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for wrong operands, else as [`shown`], [`form`], [`ended`], [`paint::stated`] and [`paint::colored`].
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
    if cx.request.color.is_some() && paint::is_stating(name, frame.text.is_some()) {
        paint::stated(run, cx, frame, (name, given))?;
    }
    match name {
        // Fewer deeper, so nesting does not multiply them.
        b"q" if frame.saved.len() >= job::SAVED >> run.depth.min(6) => return Err(job.capped()),
        b"q" => {
            frame.held.take(STATE, job.objects.operation())?;
            frame.saved.push(Saved {
                leading: run.state.text.leading,
                matrix: run.state.matrix,
                paints: frame.paints.clone(),
                spaces: [&run.state.fill_space, &run.state.stroke_space].map(Selected::clone),
                state: Rc::clone(&frame.state),
            });
        }
        b"Q" => {
            if let Some(saved) = frame.saved.pop() {
                (run.state.text.leading, run.state.matrix) = (saved.leading, saved.matrix);
                [run.state.fill_space, run.state.stroke_space] = saved.spaces;
                (frame.paints, frame.state) = (saved.paints, saved.state);
                frame.held.give(STATE);
            }
        }
        b"cm" => {
            let terms = interpret::numbers(job, given)?;
            run.state.matrix = Matrix { terms }.then(&run.state.matrix);
        }
        b"TL" => {
            let [leading] = interpret::numbers(job, given)?;
            run.state.text.leading = leading;
        }
        b"BT" if frame.text.is_none() => {
            frame.text = Some(text::begin(run, (None, 0))?);
            frame.adrift = false;
        }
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
                return whole(job, form(run, cx, frame, (key, call)));
            }
        }
        b"BDC" | b"BMC" => {
            // As deep as states are saved.
            if frame.marked.len() >= job::SAVED {
                return Err(job.limit());
            }
            let span = (at, operations.input().position());
            let read = structure::level(run, (name, given), span);
            let (mut level, list) =
                match job.tolerate(read, "14.6.2", "a property list is damaged")? {
                    Some(found) => found,
                    None => structure::level(run, (b"BMC", given), span)?,
                };
            level.properties = list.filter(|held| structure::worded(held.value(), &WORDS));
            frame.marked.push(level);
        }
        b"EMC" => {
            if let Some(level) = frame.marked.pop() {
                whole(job, ended(run, cx, frame, level))?;
            }
        }
        b"cs" | b"CS" | b"g" | b"G" | b"k" | b"K" | b"rg" | b"RG" | b"sc" | b"SC" | b"scn"
        | b"SCN"
            if cx.request.color.is_some() =>
        {
            paint::colored(run, cx.held, frame, (name, given))?;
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
    let begun = Rc::new(Begun {
        base: run.state.matrix,
        paints: Paint::initial(run.job, cx.held)?,
        scope: Rc::clone(&run.scope),
        state: Rc::default(),
    });
    Ok(walk(run, cx, data, (None, begun))?.0)
}

/// Notes that text of the marked content open changes.
fn touched(frame: &mut Frame) {
    frame.changed = true;
    for level in &mut frame.marked {
        level.touched = true;
    }
}

/// Walks the content `data` of `call`, begun as `begun`: what it becomes, and whether
/// its text changes.
///
/// # Errors
///
/// As [`step`].
fn walk(
    run: &mut Run<'_, '_>,
    context: &mut Context<'_>,
    data: Box<dyn Pull + '_>,
    (call, begun): (Option<usize>, Rc<Begun>),
) -> Result<(Walked, bool), PdfError> {
    let job = run.job;
    // Boxed: content nests, and the stack is small on WebAssembly.
    let made = Box::new(Frame::new(job, context.held, (call, begun))?);
    let outer = job.damaged.replace(false);
    let mut operations = content::read(job, data);
    let mut walking = Walking {
        cx: context,
        frame: made,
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
        held: frame.held,
    };
    Ok((walked, frame.changed))
}

/// `written`, whose error nothing tolerates: a change left out would leave the page half changed.
///
/// # Errors
///
/// Its own.
fn whole<T>(job: &Job<'_>, written: Result<T, PdfError>) -> Result<T, PdfError> {
    written.inspect_err(|_error| job.refused.set(true))
}
