//! Content walked for what lies under the marks, keeping the graphics state as the renderer does
//! but painting nothing (ISO 32000-2:2020, 7.8.2, 8, 9).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use core::mem;
use core::ops::ControlFlow;

use crate::limits::OBJECT_SPARE;
use crate::metadata;
use crate::objects::ObjectId;
use crate::overlay::Object;
use crate::pull::Pull;
use crate::render::data::{self, Category, Resolved, Scope};
use crate::render::fixed::Fixed;
use crate::render::geometry::{Matrix, Point};
use crate::render::interpret::state::State;
use crate::render::interpret::{
    self, Run, Taken, content, inline, name_operand, numbers, paint, state, taken,
};
use crate::render::job;
use crate::render::redact::cut::{self, Outline};
use crate::render::redact::gap::Gap;
use crate::render::redact::glyph::{self, Outcome};
use crate::render::redact::marks::{self, Marks};
use crate::render::redact::shared;
use crate::render::redact::stretch::{Kind, Parameter, Step, Stretch};
use crate::render::redact::structure::told;
use crate::render::redact::{image, mesh};
use crate::render::rewrite::content::{Edit, Edits, Listed};
use crate::render::rewrite::copy::{self, Added, adding, fresh};
use crate::render::rewrite::number;
use crate::render::rewrite::stage::Stage;
use crate::render::rewrite::structure::{self, Level};
use crate::render::text::{self, Block};
use crate::syntax::write_name;
use crate::{ErrorCode, PdfError};

/// What names of resources copies add start with.
pub(super) const PREFIX: &str = "Redacted";

/// The resource categories copies replace entries of.
const REPLACED: [&[u8]; 3] = [b"ExtGState", b"Properties", b"XObject"];

/// What a walk needs beside the run.
pub(super) struct Context<'cx> {
    /// A space stayed for the replacement text of marked content a mark then touched.
    pub again: bool,
    /// The objects and property lists content draws as they are.
    pub drawn: shared::Keys,
    /// The marked-content levels opened in content that is rewritten.
    pub levels: u32,
    /// The marks.
    pub marks: &'cx Marks,
    /// The `XObject` names content that is measured draws, which no copy leaves out.
    pub measured: BTreeSet<(&'static [u8], Vec<u8>)>,
    /// The copies of meshes made.
    pub meshes: mesh::Decided,
    /// The `StructParents` key of the stream walked.
    pub parents: Option<i64>,
    /// Where the resources of the stream walked are.
    pub place: shared::Place,
    /// Where each glyph procedure paints, in glyph space, by its stream's number, where its
    /// resources are, and the line width and miter limit it starts with.
    pub procedures: BTreeMap<(u32, (u32, u8), i64, i64), Ink>,
    /// What is changed.
    pub stage: &'cx mut Stage,
    /// The marked content with replacement text a mark touches, by [`Marking::number`], as far as known.
    pub touched: BTreeSet<u32>,
}

/// What became of a form walked.
enum Copied {
    /// It stays.
    Kept,
    /// Its copy, which a mark changed.
    Made(ObjectId),
    /// It is left out.
    Out,
}

/// An operator that names a copy of a resource, which stands for it only where it stays.
struct Copy {
    /// What comes before the name.
    before: String,
    /// The resource's category.
    category: (&'static [u8], Category),
    /// What comes after the name.
    operator: &'static str,
    /// Where the operator is.
    span: (u64, u64),
    /// The copy.
    value: Object,
}

/// What walking a stream found.
#[derive(Default)]
pub(super) struct Found {
    /// Resources its copy adds.
    pub added: Vec<Added>,
    /// Damage ended it.
    pub damaged: bool,
    /// Its changes, in order.
    pub edits: Edits,
    /// The `StructParent` keys of the forms a mark touched in it (14.7.5.3).
    pub elements: Vec<i64>,
    /// Where it paints, when measured.
    pub ink: Ink,
    /// The property lists in resources a mark touched in it and the forms it draws.
    pub lists: Vec<shared::Key>,
    /// The marked-content levels open at its end.
    pub marked: usize,
    /// The forms and images a mark touched, their copies or none where left out, and their
    /// parent tree keys (14.7.4.4).
    pub moved: Vec<(ObjectId, Option<ObjectId>, Vec<i64>)>,
    /// The number of the last name its copy adds.
    pub named: u32,
    /// The `q` open at its end.
    pub open: usize,
    /// The resources its copy leaves out, by category and name: only used where it uses copies.
    pub removed: Vec<(&'static [u8], Vec<u8>)>,
    /// The `Q` without a `q`.
    pub stray: usize,
    /// The marked content a mark touched in it and the forms it draws: `StructParents` keys and
    /// `MCID`s.
    pub struck: Vec<(i64, i64)>,
    /// A text object is open at its end.
    pub texting: bool,
    /// Content a mark meets is in it, which was drawn within marked content structure keeps.
    pub touched: bool,
    /// The resources it uses unchanged, by category and name.
    pub used: BTreeSet<(&'static [u8], Vec<u8>)>,
}

impl Found {
    /// Whether its stream must be copied.
    pub(super) const fn changed(&self) -> bool {
        self.damaged || !self.edits.list.is_empty() || !self.added.is_empty()
    }
}

/// What lasts as long as one stream.
struct Frame {
    /// The box of the clip; none: unclipped.
    clip: Option<[Fixed; 4]>,
    /// `W` or `W*` came: the path clips.
    clipping: bool,
    /// In the text object, a show that clips had glyphs, and one still has.
    clips: (bool, bool),
    /// The operators that name copies.
    copies: Listed<Copy>,
    /// What it found.
    found: Found,
    /// What moved the text's place since a glyph last held it.
    gap: Gap,
    /// What operators become that only told how much was removed, in place of other changes there.
    gone: Edits,
    /// A box of default user space the clip surely keeps, empty where none is known; none: all.
    held: Option<[Fixed; 4]>,
    /// It runs within marked content that structure keeps.
    inside: bool,
    /// The leading a reader of the copy has if [`Self::passed`] stays or goes.
    leading: [Fixed; 2],
    /// The `TL` to add if [`Self::passed`] stays.
    led: Edits,
    /// The marked-content levels open.
    marked: Vec<Marking>,
    /// Whether it changes content or measures it.
    mode: Mode,
    /// A `BT` came in the text object: its lines stay as they are.
    nested: bool,
    /// The path, held to be cut.
    outline: Outline,
    /// The removal of the operators that only moved the text's place since a glyph last held it.
    passed: Edits,
    /// The box of the path, in default user space.
    path: Option<[Fixed; 4]>,
    /// Where the path's construction and clipping operators are.
    pieces: Vec<(u64, u64)>,
    /// The names its copy adds for copies of patterns and shadings, by category and name, and
    /// their meshes' copy.
    renamed: BTreeMap<Renamed, Vec<u8>>,
    /// The resources it uses copies of, by category and name.
    replaced: Vec<(&'static [u8], Vec<u8>)>,
    /// What `q` saved.
    saved: Vec<Saved>,
    /// The shading patterns of meshes it selects before a copy of their mesh is known.
    selections: Vec<Selection>,
    /// The path's box where it is one rectangle in default user space.
    solid: Option<[Fixed; 4]>,
    /// Where the operator run is.
    span: (u64, u64),
    /// What came since something painted.
    stretch: Stretch,
    /// What the last show becomes if no glyph is removed before one next holds the place, and if one
    /// is: without the numbers after its last glyph.
    tail: Option<(Option<Edit>, Edit)>,
    /// The text object.
    text: Option<Block>,
}

impl Frame {
    /// A path ended: whether it `paints` and `clips`.
    ///
    /// # Errors
    ///
    /// As [`Edits::add`].
    fn drew(&mut self, job: &job::Job<'_>, (paints, clips): (bool, bool)) -> Result<(), PdfError> {
        if paints {
            return self.settle(job, &[], false);
        }
        if clips {
            self.note(job, Kind::Place)?;
        }
        Ok(())
    }

    /// The text object ends or a glyph holds its place: where glyphs were removed since the last,
    /// what only moved the place goes, `line` coming in its stead (9.4.2).
    ///
    /// # Errors
    ///
    /// As [`Edits::add`].
    fn hold(
        &mut self,
        job: &job::Job<'_>,
        open: bool,
        mut line: Option<Edit>,
    ) -> Result<(), PdfError> {
        let settled = |[stays, goes]: [Fixed; 2]| [if open { goes } else { stays }; 2];
        let (passed, led) = (mem::take(&mut self.passed), mem::take(&mut self.led));
        self.leading = settled(self.leading);
        if !passed.list.is_empty() {
            job.spend(u64::try_from(self.saved.len()).unwrap_or(u64::MAX))?;
            for saved in &mut self.saved {
                saved.leading = settled(saved.leading);
            }
        }
        if let Some((whole, less)) = self.tail.take()
            && let Some(edit) = if open { Some(less) } else { whole }
        {
            self.found.edits.add(job, edit)?;
        }
        for edit in if open { passed.list } else { led.list } {
            // Before the glyphs that paint nothing the operator there shows.
            if let Some(found) = line.take_if(|found| found.from == edit.from) {
                self.found.edits.add(job, found)?;
            }
            self.found.edits.add(job, edit)?;
        }
        line.map_or(Ok(()), |found| self.found.edits.add(job, found))
    }

    /// Whether the content is within marked content that structure keeps.
    fn kept(&self) -> bool {
        self.inside || self.marked.iter().any(Marking::kept)
    }

    /// What the operator run draws moves by the leading, `leading`: a reader of the copy has it
    /// (8.10.1, 9.6.4).
    ///
    /// # Errors
    ///
    /// As [`Edits::add`].
    fn lead(&mut self, job: &job::Job<'_>, leading: Fixed) -> Result<(), PdfError> {
        if self.mode == Mode::Measure || self.leading == [leading; 2] {
            return Ok(());
        }
        self.leading = [leading; 2];
        self.note(job, Kind::Set(Parameter::Leading))?;
        self.found.edits.add(job, led(self.span.0, leading))
    }

    /// The operator run moves the text's place as `kind` does; its own changes are apart.
    ///
    /// # Errors
    ///
    /// As [`Self::step`].
    fn moves(&mut self, job: &job::Job<'_>, kind: Kind) -> Result<(), PdfError> {
        let (from, _) = self.span;
        self.step(job, Step::new((from, from), kind))
    }

    /// The operator `name` of `given`, run, begins a line under the leading `leading` (9.4.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for operands that are not the operator's numbers, else as [`Edits::add`].
    fn next_line(
        &mut self,
        job: &job::Job<'_>,
        (name, given): (&[u8], &[Object]),
        leading: Fixed,
    ) -> Result<(), PdfError> {
        let at = self.span.0;
        let by = match name {
            b"Td" | b"TD" => Some(numbers::<2>(job, given)?),
            b"Tm" => None,
            _ => {
                self.found.ink.leads = true;
                if self.nested || !self.gap.is_open() {
                    self.moves(job, Kind::Line)?;
                }
                if self.mode == Mode::Rewrite && self.leading[0] != leading {
                    let listed = if self.nested {
                        &mut self.found.edits
                    } else {
                        &mut self.led
                    };
                    listed.add(job, led(at, leading))?;
                }
                Some([Fixed::default(), Fixed::default().minus(leading)])
            }
        };
        if !matches!(name, b"Td" | b"Tm") {
            self.leading[0] = leading;
        }
        if self.nested {
            self.leading = [self.leading[0]; 2];
            self.gap.restart();
        } else {
            self.gap.next_line(at, by);
        }
        Ok(())
    }

    /// The operator run does `kind`.
    ///
    /// # Errors
    ///
    /// As [`Self::step`].
    fn note(&mut self, job: &job::Job<'_>, kind: Kind) -> Result<(), PdfError> {
        self.step(job, Step::new(self.span, kind))
    }

    /// The line the operator run began is written anew.
    fn open(&mut self) {
        self.gap.open();
        self.stretch.open();
    }

    /// The operator run, `text` without its moves, only moves the text's place.
    ///
    /// # Errors
    ///
    /// As [`Edits::add`].
    fn pass(&mut self, job: &job::Job<'_>, text: String) -> Result<(), PdfError> {
        if self.mode == Mode::Measure {
            return Ok(());
        }
        let (from, to) = self.span;
        self.passed.add(job, Edit { from, text, to })
    }

    /// Whether what paints `shape`, none being anywhere, meets a mark; measuring, it is counted.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past the work limit, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
    fn reach(
        &mut self,
        job: &job::Job<'_>,
        marks: &Marks,
        shape: Option<&[Point]>,
    ) -> Result<bool, PdfError> {
        if self.mode == Mode::Measure {
            self.found.ink.add(shape);
            return Ok(false);
        }
        shape.map_or_else(
            || Ok(!marks.list().is_empty()),
            |found| marks.meets(job, found),
        )
    }

    /// Something paints after the operators noted, or may not go with them, or at `end` nothing more
    /// does; those at `pins` read the text state.
    ///
    /// # Errors
    ///
    /// As [`Edits::add`].
    fn settle(&mut self, job: &job::Job<'_>, pins: &[u64], end: bool) -> Result<(), PdfError> {
        self.found.ink.paints |= !end;
        let changes = (&mut self.found.edits, &mut self.gone);
        self.stretch.settle(job, changes, pins, end)?;
        if self.gap.is_open() {
            self.stretch.remove();
        }
        Ok(())
    }

    /// Notes `step`.
    ///
    /// # Errors
    ///
    /// As [`Edits::add`].
    fn step(&mut self, job: &job::Job<'_>, step: Step) -> Result<(), PdfError> {
        if self.mode == Mode::Measure {
            return Ok(());
        }
        self.stretch.add(job, step)
    }
}

/// Where content paints.
#[derive(Clone, Copy, Default)]
pub(super) struct Ink {
    /// It may paint anywhere.
    pub all: bool,
    /// The box of what it paints: left, bottom, right and top.
    pub area: Option<[Fixed; 4]>,
    /// Text in it moves by the leading, maybe that it starts with.
    pub leads: bool,
    /// Something may paint in it, or structure refers to marked content in it.
    pub paints: bool,
}

impl Ink {
    /// Adds `shape`, none being anywhere.
    pub(super) fn add(&mut self, shape: Option<&[Point]>) {
        let Some(found) = shape else {
            self.all = true;
            return;
        };
        for point in found {
            self.area = Some(joined(
                self.area,
                [point.across, point.down, point.across, point.down],
            ));
        }
    }

    /// Adds `other`.
    pub(super) fn merge(&mut self, other: Self) {
        self.all |= other.all;
        self.leads |= other.leads;
        self.paints |= other.paints;
        if let Some(area) = other.area {
            self.area = Some(joined(self.area, area));
        }
    }
}

/// A marked-content level open.
struct Marking {
    /// A space after removed glyphs stayed for its replacement text.
    held: bool,
    /// The level.
    level: Level,
    /// Which of the page's it is, as they are walked; 0 in content only measured.
    number: u32,
    /// Its replacement text is more than white space (14.9.4).
    replaces: bool,
}

impl Marking {
    /// Whether structure reads it.
    const fn kept(&self) -> bool {
        self.level.id.is_some() || self.level.properties.is_some()
    }
}

/// Whether a walk changes content or measures where it paints.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Mode {
    /// Measures.
    Measure,
    /// Changes what the marks meet.
    Rewrite,
}

/// A pattern or shading by category and name, and the copy of its mesh.
type Renamed = (&'static [u8], Vec<u8>, shared::Id);

/// What `q` saves.
struct Saved {
    /// [`Frame::clip`] and [`Frame::held`].
    clips: [Option<[Fixed; 4]>; 2],
    /// [`Frame::leading`].
    leading: [Fixed; 2],
    /// The state.
    state: State,
}

/// A shading pattern of a mesh `scn` or `SCN` selects.
struct Selection {
    /// What a copy of its mesh is made for.
    key: mesh::Placed,
    /// The operator and its operands before the name, written.
    operator: (String, &'static str),
    /// The pattern, and its name.
    pattern: (Resolved, Vec<u8>),
    /// Where the operator is.
    span: (u64, u64),
}

/// A stream walked: what the walk needs, and what lasts as long as the stream.
struct Walking<'walk, 'cx> {
    /// What the walk needs.
    cx: &'walk mut Context<'cx>,
    /// What lasts as long as the stream.
    frame: Box<Frame>,
}

impl content::Walker for Walking<'_, '_> {
    /// Where the operation begins, and what its copy is.
    type Stepped = (u64, Result<Option<String>, PdfError>);

    fn operation(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut content::Operations<'_>,
        named: (&[u8], &[Object]),
    ) -> Self::Stepped {
        let frame = &mut *self.frame;
        let begun = operations.begun();
        frame.span = (begun, operations.input().position());
        (begun, step(run, self.cx, frame, operations, named))
    }

    fn read(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut content::Operations<'_>,
        read: content::Read,
    ) -> Result<ControlFlow<()>, PdfError> {
        let Some(next) = run.job.tolerate(read, "7.8.2", content::UNREAD)? else {
            // The renderer passes over it; its copy leaves it out.
            let to = operations.input().position();
            if self.frame.mode == Mode::Rewrite {
                let edit = Edit {
                    from: operations.begun(),
                    text: String::new(),
                    to,
                };
                self.frame.found.edits.add(run.job, edit)?;
                self.frame.stretch.remove();
            }
            return Ok(ControlFlow::Continue(()));
        };
        Ok(if next.is_some() {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    }

    fn stepped(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut content::Operations<'_>,
        _name: &[u8],
        (begun, stepped): Self::Stepped,
    ) -> Result<ControlFlow<()>, PdfError> {
        let frame = &mut *self.frame;
        let changed = run.job.tolerate(stepped, "7.8.2", content::UNRUN)?;
        let to = operations.input().position();
        // An unreadable operator is dropped: what it shows is not known.
        if frame.mode == Mode::Rewrite
            && let Some(text) = changed.unwrap_or_else(|| {
                frame.stretch.remove();
                Some(String::new())
            })
        {
            frame.found.edits.add(
                run.job,
                Edit {
                    from: begun,
                    text,
                    to,
                },
            )?;
        }
        Ok(ControlFlow::Continue(()))
    }
}

/// `area` within `held`, a box a clip surely keeps, none being all.
pub(super) fn clipped(held: Option<[Fixed; 4]>, area: [Fixed; 4]) -> [Fixed; 4] {
    held.map_or(area, |found| intersected(found, area))
}

/// A colour operator `name` of `operands`, run: where `scn` or `SCN` selects a shading pattern of
/// a mesh, a copy of which stands for it, the copy, else as it is once that is known (8.7.3.1,
/// 8.7.4.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, outside strict, a pattern too large to copy, [`ErrorCode::LimitExceeded`] past a limit or when names run out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn coloured(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    operations: &content::Operations<'_>,
    (name, given): (&[u8], &[Object]),
) -> Result<Option<String>, PdfError> {
    let job = run.job;
    paint::color(run, name, given)?;
    if let Some(set) = Parameter::of(name) {
        frame.note(job, Kind::Set(set))?;
    }
    // The others took the operands given, so only the setters leave some out.
    let left = given.len().saturating_sub(paint::taken(run, name, given));
    trimmed(job, frame, operations, left)?;
    let operands = given.get(left..).unwrap_or_default();
    let paint = match name {
        b"scn" => &run.state.fill,
        b"SCN" => &run.state.stroke,
        _ => return Ok(None),
    };
    // What cannot be read paints nothing.
    let (pattern, shading, matrix) = match mesh::selected(job, paint) {
        Ok(Some(found)) => found,
        Err(error) if error.code() != ErrorCode::Malformed => return Err(error),
        Ok(None) | Err(_) => return Ok(None),
    };
    let (Some(key), Some((last, before))) =
        (mesh::placed(&shading, &matrix), operands.split_last())
    else {
        cx.drawn.extend(shared::referenced(job, &pattern)?);
        return Ok(None);
    };
    let mut written = String::new();
    for operand in before {
        operand.syntax(&mut written);
        written.push(' ');
    }
    let found = Selection {
        key,
        operator: (written, if name == b"scn" { "scn" } else { "SCN" }),
        pattern: (pattern, data::name(last).unwrap_or_default().to_vec()),
        span: frame.span,
    };
    if frame.mode == Mode::Rewrite && !matches!(cx.meshes.get(&key), Some(&None)) {
        frame.selections.push(found);
    } else {
        cx.drawn.extend(shared::referenced(job, &found.pattern.0)?);
    }
    Ok(None)
}

/// The corners of the rectangle `corners` under `matrix`.
pub(super) fn corners(matrix: &Matrix, corners: [Fixed; 4]) -> Vec<Point> {
    marks::rectangle(corners)
        .into_iter()
        .map(|point| matrix.apply(point))
        .collect()
}

/// An image, a form or a shading drawn, `name`; what it becomes, when changed (8.7.4.2, 8.8).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, under strict, damaged content, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter or content it cannot cut, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn drawing(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    operations: &mut content::Operations<'_>,
    (name, given): (&[u8], &[Object]),
) -> Result<Option<String>, PdfError> {
    let job = run.job;
    let changed = match name {
        b"BI" => {
            let shape = corners(&run.state.matrix, unit());
            if frame.reach(job, cx.marks, Some(&shape))? {
                touched(run, frame)?;
                let using = (cx.marks, &mut *cx.stage, &mut cx.meshes);
                let made = image::inline(run, using, operations)?;
                Some(made.map_or_else(|| Ok(String::new()), |copy| draws(run, frame, copy))?)
            } else {
                inline::pass(run, operations).map(|_named| None)?
            }
        }
        b"Do" => xobject(run, cx, frame, name_operand(job, given, 0)?)?,
        _ => sh(run, cx, frame, given)?,
    };
    if changed.as_ref().is_some_and(String::is_empty) {
        frame.stretch.remove();
    } else {
        frame.settle(job, &[], false)?;
    }
    Ok(changed)
}

/// `Do` of the `XObject` `made`, under a name `frame`'s copy adds.
///
/// # Errors
///
/// As [`copy::drawn`].
fn draws(run: &Run<'_, '_>, frame: &mut Frame, made: ObjectId) -> Result<String, PdfError> {
    let found = &mut frame.found;
    copy::drawn(run, PREFIX, (&mut found.named, &mut found.added), made)
}

/// The marked-content level `marking` closed: where content a mark meets is in it, its property
/// list without its words, and its `MCID` struck (14.6, 14.7.4.4, 14.9.3 to 14.9.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or when names run out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn ended(
    run: &Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    marking: Marking,
) -> Result<(), PdfError> {
    let mut level = marking.level;
    if level.touched && marking.replaces {
        cx.again |= marking.held;
        let _new: bool = cx.touched.insert(marking.number);
    }
    let listed = match (level.name.as_deref(), level.properties.as_ref()) {
        (Some(key), Some(list)) => listed(run, cx, key, list)?,
        _ => None,
    };
    let named = level.name.take().map(|key| (&b"Properties"[..], key));
    if level.touched
        && let (Some(key), Some(id)) = (cx.parents, level.id)
    {
        frame.found.struck.push((key, id));
    }
    let relisted = match level.properties.take() {
        Some(list) if level.touched && frame.mode == Mode::Rewrite => {
            structure::relisted(run.job, cx.stage, (&level, &list), &told())?
        }
        Some(_) | None => None,
    };
    let Some((mut text, made)) = relisted else {
        let _new: Option<bool> = named.map(|entry| frame.found.used.insert(entry));
        cx.drawn.extend(listed);
        return Ok(());
    };
    frame.found.lists.extend(listed);
    if let Some(entry) = named {
        frame.replaced.push(entry);
        let copy = Copy {
            before: text,
            category: (b"Properties", Category::Properties),
            operator: " BDC",
            span: level.span,
            value: made,
        };
        return frame.copies.push(run.job, copy, (OBJECT_SPARE, 0));
    }
    made.syntax(&mut text);
    text.push_str(" BDC");
    let (from, to) = level.span;
    frame.found.edits.add(run.job, Edit { from, text, to })?;
    Ok(())
}

/// The form `found` drawn, or not itself `drawn` but a mask: walked under its matrix (8.10.1).
///
/// Where a mark meets it, its copy, or none where it is left out, as one drawn is that no longer
/// paints; nothing where it stays.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, under strict, damaged content, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter or content it cannot cut, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn form(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    (found, drawn): (&Resolved, bool),
) -> Result<Copied, PdfError> {
    let job = run.job;
    let owner = found.value();
    let id = found.id();
    let again = id.is_some_and(|reached| run.active.iter().any(|entry| entry.0 == reached));
    if run.depth >= job::NESTING || again {
        if job.objects.strict() {
            return Err(job.limit());
        }
        job.warn("8.10.1", "content nests too deep or runs itself")?;
        if frame.mode == Mode::Measure {
            return Ok(Copied::Kept);
        }
        // Not drawn, so left out: nothing unread stays.
        left_out(job, frame, found)?;
        return Ok(Copied::Out);
    }
    job.spend(job::NESTING_WORK)?;
    let matrix = data::matrix(job, owner, b"Matrix")?;
    let resources = data::entry(job, owner, b"Resources")?;
    let own_parents = structure::key(job, owner, b"StructParents")?;
    let element = structure::key(job, owner, b"StructParent")?;
    let bounds = match data::numbers::<4>(job, owner, b"BBox") {
        Err(error) if error.code() == ErrorCode::Malformed => None,
        other => other?,
    };
    let opened = data::open(job, &mut run.caches.streams, found)?;
    let placed = matrix.then(&run.state.matrix);
    // It clips to its box (8.10.2).
    let boxed = bounds
        .filter(|_| cut::upright(&placed))
        .map(|[one, two, three, four]| placed.extent([one, two, three, four]));
    let held = clipped(frame.held, boxed.unwrap_or_default());
    let (place, scope) = (cx.place, Rc::clone(&run.scope));
    let parents = mem::replace(&mut cx.parents, own_parents);
    let given = Some(&resources).filter(|listed| !matches!(*listed.value(), Object::Null));
    let result = interpret::enter(
        run,
        (placed, given),
        (id.map(|reached| (reached, "8.10.1")), 1),
        |inside| {
            let inner = Rc::clone(&inside.scope);
            if !Rc::ptr_eq(&inner, &scope) {
                cx.place = shared::own_place(&resources, id);
            }
            let within = (frame.kept(), Some(held));
            stream(inside, cx, opened, frame.mode, within).map(|walked| (walked, inner))
        },
    );
    (cx.parents, cx.place) = (parents, place);
    let (walked, inner) = result?;
    let shared = Rc::ptr_eq(&inner, &scope);
    frame.found.struck.extend_from_slice(&walked.struck);
    frame.found.elements.extend_from_slice(&walked.elements);
    frame.found.lists.extend(walked.lists.iter().cloned());
    frame.found.moved.extend(walked.moved.iter().cloned());
    if walked.touched {
        touched(run, frame)?;
    }
    if shared {
        frame.found.used.extend(walked.used.iter().cloned());
        frame.replaced.extend(walked.removed.iter().cloned());
    }
    if frame.mode == Mode::Measure {
        frame.found.ink.merge(walked.ink);
        return Ok(Copied::Kept);
    }
    let leaves = drawn && walked.changed() && !walked.ink.paints && !walked.damaged;
    if walked.ink.leads && !leaves {
        frame.lead(job, run.state.text.leading)?;
    }
    if !walked.changed() {
        return Ok(Copied::Kept);
    }
    frame.found.elements.extend(element);
    if leaves {
        left_out(job, frame, found)?;
        return Ok(Copied::Out);
    }
    let made = copy::form(run, cx.stage, (found, &walked.edits.list), |inside| {
        resources_with(inside, (&inner, &[]), &walked, &cx.measured)
    })?;
    if let Some(reached) = id {
        let keys = element.into_iter().chain(own_parents).collect();
        frame.found.moved.push((reached, Some(made), keys));
    }
    Ok(Copied::Made(made))
}

/// `gs` of the `ExtGState` resource `key`: its parameters, and its soft mask's group walked as a
/// form, in a copy where a mark meets it or without the mask where the group cannot be walked
/// (8.4.5, 11.6.5.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, under strict, damaged content, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter or content it cannot cut, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn graphics(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    key: &[u8],
) -> Result<(), PdfError> {
    let job = run.job;
    let Some(found) = data::named(job, &run.scope, Category::ExtGState, key)? else {
        job.warn("7.8.3", "a graphics state dictionary is missing")?;
        return Ok(());
    };
    // Each as the renderer sets it, but the soft mask, which is walked.
    let entries = data::pairs(found.value()).ok_or_else(|| job.objects.malformed())?;
    for pair in entries.iter().filter(|pair| pair.0 != b"SMask") {
        job.spend(1)?;
        let done = state::parameter(run, found.id(), &pair.0, &pair.1);
        let _set: Option<()> =
            job.tolerate(done, "8.4.5", "a graphics state parameter is malformed")?;
    }
    let mask = data::entry(job, found.value(), b"SMask")?;
    // Where a soft mask may hide it is not known.
    if !matches!(*mask.value(), Object::Null | Object::Name(_)) {
        frame.held = Some([Fixed::default(); 4]);
    }
    let group = data::entry(job, mask.value(), b"G")?;
    let walked = if frame.mode == Mode::Rewrite && matches!(*group.value(), Object::Stream(..)) {
        // As the renderer, which then has no soft mask.
        let done = form(run, cx, frame, (&group, false));
        job.tolerate(done, "8.4.5", "a graphics state parameter is malformed")?
            .unwrap_or(Copied::Out)
    } else {
        Copied::Kept
    };
    let changed_mask = match walked {
        Copied::Kept => {
            cx.drawn.extend(shared::referenced(job, &found)?);
            let _new: bool = frame.found.used.insert((b"ExtGState", key.to_vec()));
            return Ok(());
        }
        Copied::Made(made) => {
            let mut copy = mask.value().clone();
            copy.set(b"G", Some(Object::Reference(made)));
            copy
        }
        Copied::Out => Object::Name(b"None".to_vec()),
    };
    frame.replaced.push((b"ExtGState", key.to_vec()));
    let mut state = found.value().clone();
    state.set(b"SMask", Some(changed_mask));
    let copy = Copy {
        before: String::new(),
        category: (b"ExtGState", Category::ExtGState),
        operator: " gs",
        span: frame.span,
        value: state,
    };
    frame.copies.push(job, copy, (OBJECT_SPARE, 0))
}

/// The box both `first` and `second` hold, empty where none.
fn intersected(first: [Fixed; 4], second: [Fixed; 4]) -> [Fixed; 4] {
    let [left, bottom, right, top] = first;
    let [other_left, other_bottom, other_right, other_top] = second;
    let (low_x, low_y) = (left.max(other_left), bottom.max(other_bottom));
    [
        low_x,
        low_y,
        right.min(other_right).max(low_x),
        top.min(other_top).max(low_y),
    ]
}

/// The least box holding `area` and `more`.
pub(super) fn joined(area: Option<[Fixed; 4]>, more: [Fixed; 4]) -> [Fixed; 4] {
    let Some([left, bottom, right, top]) = area else {
        return more;
    };
    let [other_left, other_bottom, other_right, other_top] = more;
    [
        left.min(other_left),
        bottom.min(other_bottom),
        right.max(other_right),
        top.max(other_top),
    ]
}

/// Sets the leading `leading` before the operator at `at` (9.3.1).
fn led(at: u64, leading: Fixed) -> Edit {
    let mut text = String::new();
    number::decimal(&mut text, leading);
    text.push_str(" TL ");
    Edit {
        from: at,
        text,
        to: at,
    }
}

/// The copy leaves out the form `found` (14.7.4.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn left_out(job: &job::Job<'_>, frame: &mut Frame, found: &Resolved) -> Result<(), PdfError> {
    if let Some(reached) = found.id() {
        let keys = [
            structure::key(job, found.value(), b"StructParent")?,
            structure::key(job, found.value(), b"StructParents")?,
        ];
        let listed = keys.into_iter().flatten().collect();
        frame.found.moved.push((reached, None, listed));
    }
    Ok(())
}

/// The property list `name`, `list`, of the resources walked.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn listed(
    run: &Run<'_, '_>,
    cx: &Context<'_>,
    name: &[u8],
    list: &Resolved,
) -> Result<Option<shared::Key>, PdfError> {
    let lists = data::entry(run.job, run.scope.resources.value(), b"Properties")?;
    Ok(shared::list(&lists, cx.place, (name, list.id())))
}

/// A marked-content operator (14.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, under strict, an `EMC` without a level, [`ErrorCode::LimitExceeded`] past [`job::SAVED`] levels or another limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn marked(
    run: &Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    name: &[u8],
    operands: &[Object],
) -> Result<(), PdfError> {
    match name {
        b"EMC" => match frame.marked.pop() {
            Some(marking) => {
                ended(run, cx, frame, marking)?;
                frame.note(run.job, Kind::Unmark)?;
            }
            None => run.job.warn("14.6", "EMC without BMC or BDC")?,
        },
        b"DP" => {
            if let Some(key) = operands.get(1).and_then(data::name) {
                let _new: bool = frame.found.used.insert((b"Properties", key.to_vec()));
                if let Some(list) = structure::named(run, key)? {
                    cx.drawn.extend(listed(run, cx, key, &list)?);
                }
            }
        }
        b"BDC" | b"BMC" => {
            // As deep as states are saved.
            if frame.marked.len() >= job::SAVED {
                return Err(run.job.limit());
            }
            let (level, list) = structure::level(run, (name, operands), frame.span)?;
            let mut marking = Marking {
                held: false,
                level,
                number: 0,
                replaces: false,
            };
            if let Some(found) = list {
                if let Object::String(ref text) =
                    *data::entry(run.job, found.value(), b"ActualText")?.value()
                {
                    marking.replaces =
                        metadata::text(text).contains(|shown: char| !shown.is_whitespace());
                }
                marking.level.properties =
                    Some(found).filter(|held| structure::worded(held.value(), &told()));
            }
            if frame.mode == Mode::Rewrite {
                cx.levels = cx.levels.saturating_add(1);
                marking.number = cx.levels;
                marking.level.touched = marking.replaces && cx.touched.contains(&marking.number);
            }
            let kept = marking.level.id.is_some();
            frame.found.ink.paints |= kept;
            frame.marked.push(marking);
            frame.note(run.job, Kind::Mark(kept))?;
        }
        _ => {}
    }
    Ok(())
}

/// A path painted, clipped or ended: `name` (8.5.3, 8.5.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, under strict, a mesh's damaged data, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, a pattern [`cut::cell`] refuses or a matrix with no inverse, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn painted(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    name: &[u8],
) -> Result<Option<String>, PdfError> {
    let outline = mem::take(&mut frame.outline);
    let pieces = mem::take(&mut frame.pieces);
    let solid = frame.solid.take();
    let Some(area) = frame.path.take() else {
        frame.clipping = false;
        return Ok(None);
    };
    let clips = frame.clipping;
    if mem::take(&mut frame.clipping) {
        frame.clip = Some(frame.clip.map_or(area, |clip| intersected(clip, area)));
        frame.held = Some(clipped(frame.held, solid.unwrap_or_default()));
    }
    let stroked = matches!(name, b"b" | b"B" | b"b*" | b"B*" | b"s" | b"S");
    let inked = if stroked {
        widened(&run.state, area)
    } else {
        area
    };
    let shape = marks::rectangle(inked);
    // Under a singular matrix only a stroke paints, as a hairline (8.4.4).
    let singular = !stroked && run.state.matrix.inverse().is_none();
    if (name == b"n" && frame.mode == Mode::Measure) || singular {
        return frame.drew(run.job, (name != b"n", clips)).map(|()| None);
    }
    if !frame.reach(run.job, cx.marks, Some(&shape))? {
        return frame.drew(run.job, (name != b"n", clips)).map(|()| None);
    }
    if name != b"n" {
        touched(run, frame)?;
        let filled = !matches!(name, b"S" | b"s");
        // A fill surely paints its rectangle where the clip surely keeps it; a stroke, nothing known.
        let paints = [
            filled.then(|| {
                (
                    run.state.fill.clone(),
                    solid.map(|found| clipped(frame.held, found)),
                )
            }),
            stroked.then(|| (run.state.stroke.clone(), None)),
        ];
        for &(ref paint, surely) in paints.iter().flatten() {
            cut::cell(
                run,
                (cx.marks, paint),
                surely,
                (&mut *cx.stage, &mut cx.meshes),
            )?;
        }
    }
    let (text, paints) = cut::path(run, (cx.marks, &shape), outline, name)?;
    if !paints && name != b"n" {
        frame.stretch.remove();
    }
    frame.drew(run.job, (paints, clips))?;
    for (from, to) in pieces {
        let edit = Edit {
            from,
            text: String::new(),
            to,
        };
        frame.found.edits.add(run.job, edit)?;
    }
    Ok(Some(text))
}

/// The copy leaves out the operands the renderer passes over as too long (7.8.2).
///
/// # Errors
///
/// As [`Edits::add`]: [`ErrorCode::LimitExceeded`] past the decoded limit or the work limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn passed_over(
    job: &job::Job<'_>,
    frame: &mut Frame,
    operations: &content::Operations<'_>,
) -> Result<(), PdfError> {
    if frame.mode == Mode::Rewrite {
        for &(from, to) in operations.long() {
            let edit = Edit {
                from,
                text: String::new(),
                to,
            };
            frame.found.edits.add(job, edit)?;
        }
    }
    Ok(())
}

/// A path construction operator `name`: its points widen the path's box (8.5.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for operands that are not the operator's numbers.
fn path(
    run: &Run<'_, '_>,
    frame: &mut Frame,
    name: &[u8],
    operands: &[Object],
) -> Result<(), PdfError> {
    let job = run.job;
    let given: Vec<Fixed> = match name {
        b"m" | b"l" => numbers::<2>(job, operands)?.to_vec(),
        b"v" | b"y" => numbers::<4>(job, operands)?.to_vec(),
        b"c" => numbers::<6>(job, operands)?.to_vec(),
        b"re" => {
            let [x, y, width, height] = numbers::<4>(job, operands)?;
            let (right, top) = (x.plus(width), y.plus(height));
            vec![x, y, right, y, right, top, x, top]
        }
        _ => Vec::new(),
    };
    let matrix = run.state.matrix;
    frame.solid = match *given.as_slice() {
        [left, bottom, right, _, _, top, _, _]
            if name == b"re" && frame.path.is_none() && cut::upright(&matrix) =>
        {
            Some(matrix.extent([left, bottom, right, top]))
        }
        _ => None,
    };
    if frame.mode == Mode::Rewrite {
        frame.outline.add(job, &run.state.matrix, name, operands)?;
        if frame.outline.holds() {
            frame.pieces.push(frame.span);
        }
    }
    for &[across, down] in given.as_chunks::<2>().0 {
        let point = run.state.matrix.apply(Point { across, down });
        frame.path = Some(joined(
            frame.path,
            [point.across, point.down, point.across, point.down],
        ));
    }
    Ok(())
}

/// A path operator `name` of `given`; none where another, which ends no path (8.5).
fn pathed(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    (name, given): (&[u8], &[Object]),
) -> Option<Result<Option<String>, PdfError>> {
    Some(match name {
        b"b" | b"B" | b"b*" | b"B*" | b"f" | b"F" | b"f*" | b"n" | b"s" | b"S" => {
            painted(run, cx, frame, name)
        }
        b"c" | b"h" | b"l" | b"m" | b"re" | b"v" | b"y" => {
            path(run, frame, name, given).map(|()| None)
        }
        b"W" | b"W*" => {
            frame.clipping = true;
            frame.outline.clip(name == b"W*");
            if frame.mode == Mode::Rewrite && frame.outline.holds() {
                frame.pieces.push(frame.span);
            }
            Ok(None)
        }
        _ if frame.path.is_some() => {
            // It goes on past what may go.
            frame.settle(run.job, &[], false).err().map(Err)?
        }
        _ => return None,
    })
}

/// A text positioning operator `name` of `given` (9.4.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for operands that are not its numbers, [`ErrorCode::LimitExceeded`] past the decoded limit or the work limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn placed(
    run: &mut Run<'_, '_>,
    frame: &mut Frame,
    (name, given): (&[u8], &[Object]),
) -> Result<(), PdfError> {
    let job = run.job;
    let Some(block) = frame.text.as_mut() else {
        return job.warn("9.4.1", "a text operator outside a text object");
    };
    text::operator(run, block, name, given)?;
    frame.next_line(job, (name, given), run.state.text.leading)?;
    if frame.nested {
        return Ok(());
    }
    frame.pass(job, String::new())
}

/// The operator of `found` selecting the copy of its pattern that the copy `made` of its mesh
/// stands in, under a name `frame`'s copy adds (8.7.4.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, outside strict, a pattern too large to copy, [`ErrorCode::LimitExceeded`] past a limit or when names run out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn renamed(
    run: &Run<'_, '_>,
    frame: &mut Frame,
    found: &Selection,
    made: ObjectId,
) -> Result<String, PdfError> {
    let (ref pattern, ref label) = found.pattern;
    let key = (&b"Pattern"[..], label.clone(), shared::held(made));
    let name = if let Some(known) = frame.renamed.get(&key) {
        known.clone()
    } else {
        let name = fresh(run, PREFIX, &mut frame.found.named, Category::Pattern)?;
        let mut copy = pattern.small(run.job)?;
        copy.set(b"Shading", Some(Object::Reference(made)));
        frame.found.added.push((b"Pattern", name.clone(), copy));
        let _none: Option<Vec<u8>> = frame.renamed.insert(key, name.clone());
        name
    };
    let (ref before, operator) = found.operator;
    let mut text = before.clone();
    write_name(&mut text, &name);
    text.push(' ');
    text.push_str(operator);
    Ok(text)
}

/// Puts the changes of [`Frame::gone`] in place of others there; where they are, in order.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past the decoded limit or the work limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn replaced(job: &job::Job<'_>, frame: &mut Frame) -> Result<Vec<(u64, u64)>, PdfError> {
    let mut gone = mem::take(&mut frame.gone).list;
    gone.sort_by_key(|edit| edit.from);
    let edits = &mut frame.found.edits;
    edits.list.sort_by_key(|edit| edit.from);
    let mut next = gone.iter().peekable();
    edits.list.retain(|edit| {
        while next.next_if(|found| found.to <= edit.from).is_some() {}
        next.peek().is_none_or(|found| edit.from < found.from)
    });
    let spans = gone.iter().map(|edit| (edit.from, edit.to)).collect();
    for edit in gone {
        edits.add(job, edit)?;
    }
    Ok(spans)
}

/// The resources of `scope` with what `found` adds.
///
/// Of the categories copies replace, it keeps only what it uses unchanged, `measured` holds, or
/// the appearances `shown` or content of `scope` without resources of its own names (7.8.3,
/// 8.7.3.1, 9.6.4, 12.5.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(super) fn resources_with(
    run: &mut Run<'_, '_>,
    (scope, shown): (&Rc<Scope>, &[shared::Shown]),
    found: &Found,
    measured: &BTreeSet<(&'static [u8], Vec<u8>)>,
) -> Result<Object, PdfError> {
    let job = run.job;
    let base = scope.resources.value();
    let mut made = if matches!(*base, Object::Dictionary(_)) {
        base.clone()
    } else {
        Object::Dictionary(Vec::new())
    };
    let direct = |owner: &Object, key: &[u8]| {
        job.overlay
            .direct(job.objects, owner.get(key).unwrap_or(Object::Null))
    };
    let mut dropped = BTreeSet::new();
    for key in REPLACED {
        let listed = direct(&made, key)?;
        for entry in data::pairs(&listed).map_or(&[][..], Vec::as_slice) {
            let named = (key, entry.0.clone());
            if !found.used.contains(&named) && !measured.contains(&named) {
                let _new: bool = dropped.insert(named);
            }
        }
    }
    if !dropped.is_empty() {
        let damaged = job.damaged.get();
        let outer = mem::replace(&mut run.scope, Rc::clone(scope));
        let listed: Vec<_> = dropped.iter().cloned().collect();
        let result = shared::inheriting(job, base).and_then(|mut all| {
            all.extend_from_slice(shown);
            shared::drawn(run, (&all, &listed))
        });
        run.scope = outer;
        job.damaged.set(damaged);
        for entry in result? {
            let _was: bool = dropped.remove(&entry);
        }
    }
    for key in REPLACED {
        let listed = direct(&made, key)?;
        let Some(entries) = data::pairs(&listed) else {
            continue;
        };
        let kept = entries
            .iter()
            .filter(|entry| !dropped.contains(&(key, entry.0.clone())))
            .cloned()
            .collect();
        made.set(key, Some(Object::Dictionary(kept)));
    }
    adding(job, made, &found.added)
}

/// `q`, or `Q` (8.4.2).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past [`job::SAVED`] levels, the decoded limit or the work limit, [`ErrorCode::Malformed`] under strict for `Q` without `q`, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn saves(run: &mut Run<'_, '_>, frame: &mut Frame, saving: bool) -> Result<(), PdfError> {
    let job = run.job;
    let kind = if saving {
        // Fewer deeper, so nesting does not multiply them.
        if frame.saved.len() >= job::SAVED >> run.depth.min(6) {
            return Err(job.capped());
        }
        frame.saved.push(Saved {
            clips: [frame.clip, frame.held],
            leading: frame.leading,
            state: run.state.clone(),
        });
        Kind::Open
    } else if let Some(saved) = frame.saved.pop() {
        [frame.clip, frame.held] = saved.clips;
        (run.state, frame.leading) = (saved.state, saved.leading);
        Kind::Close
    } else {
        frame.found.stray = frame.found.stray.saturating_add(1);
        job.warn("8.4.2", "Q without q")?;
        return frame.settle(job, &[], false);
    };
    // Text goes on past it where within a text object.
    if frame.text.is_some() {
        return frame.settle(job, &[], false);
    }
    frame.note(job, kind)
}

/// An operator `name` of `given`, run, sets the state (8.3.4, 9.3.1).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for operands that are not the operator's numbers, [`ErrorCode::LimitExceeded`] past the decoded limit or the work limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn set(
    run: &Run<'_, '_>,
    frame: &mut Frame,
    (name, given): (&[u8], &[Object]),
) -> Result<(), PdfError> {
    if name == b"cm" {
        let terms = numbers::<6>(run.job, given)?;
        let step = Step::new(frame.span, Kind::Matrix).placing(Matrix { terms });
        return frame.step(run.job, step);
    }
    if name == b"TL" {
        frame.leading = [run.state.text.leading; 2];
    }
    Parameter::of(name).map_or(Ok(()), |found| frame.note(run.job, Kind::Set(found)))
}

/// `sh` of `operands` (8.7.4.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or operand or, under strict, a mesh's damaged data, [`ErrorCode::LimitExceeded`] past a limit or when names run out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter or a mesh it cannot copy, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn sh(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    operands: &[Object],
) -> Result<Option<String>, PdfError> {
    let job = run.job;
    let shape = frame.clip.map(marks::rectangle);
    // Under a singular matrix it paints nothing (8.7.4.2).
    if run.state.matrix.inverse().is_some() && frame.reach(job, cx.marks, shape.as_deref())? {
        touched(run, frame)?;
        let key = name_operand(job, operands, 0)?;
        return shaded(run, cx, frame, key, shape.as_deref()).map(Some);
    }
    // A mesh drawn as it is; what cannot be read draws nothing.
    let Some(key) = operands.first().and_then(data::name) else {
        return Ok(None);
    };
    let found = data::named(job, &run.scope, Category::Shading, key).and_then(|named| {
        let Some(shading) = named else {
            return Ok(None);
        };
        Ok(mesh::is(job, shading.value())?.then_some(shading))
    });
    match found {
        Ok(Some(shading)) => cx.drawn.extend(shared::referenced(job, &shading)?),
        Err(error) if error.code() != ErrorCode::Malformed => return Err(error),
        Ok(None) | Err(_) => {}
    }
    Ok(None)
}

/// `sh` of the shading `key`, as [`cut::shading`] writes it, of the copy of a mesh without what the
/// marks meet where they meet it (8.7.4.2, 8.7.4.5.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, under strict, a mesh's damaged data, [`ErrorCode::LimitExceeded`] past a limit or when names run out, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter or a mesh it cannot copy, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn shaded(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    key: &[u8],
    clip: Option<&[Point]>,
) -> Result<String, PdfError> {
    let job = run.job;
    let mut name = key.to_vec();
    if let Some(found) = data::named(job, &run.scope, Category::Shading, key)?
        && mesh::is(job, found.value())?
    {
        let matrix = run.state.matrix;
        let given = (cx.marks, &mut *cx.stage, &mut cx.meshes);
        match mesh::decide(run, given, (&found, &matrix))? {
            Some(made) => {
                let reused = (&b"Shading"[..], key.to_vec(), shared::held(made));
                if let Some(known) = frame.renamed.get(&reused) {
                    name.clone_from(known);
                } else {
                    name = fresh(run, PREFIX, &mut frame.found.named, Category::Shading)?;
                    let value = Object::Reference(made);
                    frame.found.added.push((b"Shading", name.clone(), value));
                    let _none: Option<Vec<u8>> = frame.renamed.insert(reused, name.clone());
                }
            }
            None => cx.drawn.extend(shared::referenced(job, &found)?),
        }
    }
    cut::shading(run, (cx.marks, clip), &name)
}

/// A text showing operator `name` within the text object `block`, as the renderer runs it.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, under strict, damaged content, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter or content it cannot cut, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn showing(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    block: &mut Block,
    (name, operands): (&[u8], &[Object]),
) -> Result<Option<String>, PdfError> {
    let job = run.job;
    let mut before = [String::new(), String::new()];
    if name == b"\"" {
        let [word, character] = numbers(job, operands.get(..2).unwrap_or_default())?;
        run.state.text.word = word;
        run.state.text.character = character;
        let values = [(word, " Tw "), (character, " Tc ")];
        for (text, (value, operator)) in before.iter_mut().zip(values) {
            number::decimal(text, value);
            text.push_str(operator);
        }
    }
    let begins = matches!(name, b"'" | b"\"");
    if begins {
        text::operator(run, block, b"T*", &[])?;
        frame.next_line(job, (name, &[]), run.state.text.leading)?;
    }
    let items = if name == b"TJ" {
        operands
            .first()
            .and_then(data::items)
            .ok_or_else(|| job.objects.malformed())?
            .to_vec()
    } else {
        let Some(string) = operands.last().filter(|item| data::text(item).is_some()) else {
            // What it set stays, and its line, written anew; it shows nothing.
            if begins {
                frame.open();
            }
            let malformed = Err::<(), _>(job.objects.malformed());
            let _shown: Option<()> = job.tolerate(
                malformed,
                "7.8.2",
                "an operator or its objects are malformed",
            )?;
            return Ok(Some(before.concat()));
        };
        vec![string.clone()]
    };
    let marks = (frame.mode == Mode::Rewrite).then_some(cx.marks);
    // What a glyph clip keeps is not known.
    if run.state.text.mode >= 4 {
        frame.held = Some([Fixed::default(); 4]);
    }
    // Kept as it was where the operator fails.
    let mut gap = frame.gap.clone();
    let mut replaces = false;
    for marking in &mut frame.marked {
        let own = marking.replaces && !marking.level.touched;
        marking.held |= own && gap.is_open();
        replaces |= own;
    }
    let given = (&*items, replaces);
    let shown = match glyph::show(run, cx, block, given, (marks, &mut gap, frame.span.0)) {
        Ok(found) => found,
        Err(error) => {
            // Left out, but the line it began stays.
            if begins {
                frame.open();
            }
            return Err(error);
        }
    };
    frame.gap = gap;
    if shown.closed.unwrap_or(shown.removed) {
        frame.stretch.open();
    }
    if shown.removed {
        touched(run, frame)?;
    }
    let nonempty = |item| data::text(item).is_some_and(|bytes| !bytes.is_empty());
    let font = run.state.text.font.as_ref();
    if run.state.text.mode >= 4
        && shown.glyphs
        && font.is_some_and(|found| found.procedures().is_none())
        && items.iter().any(nonempty)
    {
        frame.clips = (true, frame.clips.1 || shown.kept);
    }
    wrote(run, frame, (name, before), shown)
}

/// A text showing operator `name` (9.4.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, under strict, damaged content, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter or content it cannot cut, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn shown(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    name: &[u8],
    operands: &[Object],
) -> Result<Option<String>, PdfError> {
    let job = run.job;
    let Some(mut block) = frame.text.take() else {
        job.warn("9.4.1", "a text operator outside a text object")?;
        if frame.mode == Mode::Measure {
            return Ok(None);
        }
        // Drawn nowhere here, and where others would draw it is not known.
        touched(run, frame)?;
        frame.stretch.remove();
        return Ok(Some(String::new()));
    };
    let result = showing(run, cx, frame, &mut block, (name, operands));
    frame.text = Some(block);
    result
}

/// Runs the operator `name`; what it becomes, when changed.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, under strict, damaged content, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter or content it cannot cut, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn step(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    operations: &mut content::Operations<'_>,
    (name, operands): (&[u8], &[Object]),
) -> Result<Option<String>, PdfError> {
    let job = run.job;
    let given = match taken(name, operands) {
        Taken::Given(given, _) => given,
        Taken::Short => {
            job.warn("7.8.2", "an operator has too few operands")?;
            frame.stretch.remove();
            return Ok(Some(String::new()));
        }
        // What it shows is not known.
        Taken::Unknown => {
            frame.stretch.remove();
            return Ok(Some(String::new()));
        }
    };
    trimmed(
        job,
        frame,
        operations,
        operands.len().saturating_sub(given.len()),
    )?;
    passed_over(job, frame, operations)?;
    if let Some(done) = pathed(run, cx, frame, (name, given)) {
        return done;
    }
    match name {
        b"q" | b"Q" => saves(run, frame, name == b"q")?,
        b"BDC" | b"BMC" | b"DP" | b"EMC" | b"MP" => marked(run, cx, frame, name, given)?,
        b"BT" => text_begun(run, frame)?,
        b"ET" => return text_ended(run, frame),
        b"T*" | b"Td" | b"TD" | b"Tm" => placed(run, frame, (name, given))?,
        b"'" | b"\"" | b"Tj" | b"TJ" => return shown(run, cx, frame, name, given),
        b"BI" | b"Do" | b"sh" => return drawing(run, cx, frame, operations, (name, given)),
        b"gs" => {
            graphics(run, cx, frame, name_operand(job, given, 0)?)?;
            frame.note(job, Kind::Fence)?;
        }
        b"cs" | b"CS" | b"g" | b"G" | b"k" | b"K" | b"rg" | b"RG" | b"sc" | b"SC" | b"scn"
        | b"SCN" => return coloured(run, cx, frame, operations, (name, given)),
        b"d0" | b"d1" => frame.settle(job, &[], false)?,
        b"BX" | b"EX" => {}
        _ => {
            state::operator(run, &mut Vec::new(), name, given)?;
            set(run, frame, (name, given))?;
        }
    }
    Ok(None)
}

/// Walks the content `data`, within marked content structure keeps when `inside`, its clip surely
/// keeping `surely`, a box of default user space, none being all.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, under strict, damaged content, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter or content it cannot cut, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
pub(super) fn stream(
    run: &mut Run<'_, '_>,
    context: &mut Context<'_>,
    data: Box<dyn Pull + '_>,
    mode: Mode,
    (inside, surely): (bool, Option<[Fixed; 4]>),
) -> Result<Found, PdfError> {
    let job = run.job;
    let outer = job.damaged.replace(false);
    // Patterns it selects paint in its space (8.7.3.1).
    run.state.begin(run.active.len(), run.caches.number());
    let mut operations = content::read(job, data);
    // Boxed: content nests, and the stack is small on WebAssembly.
    let mut walking = Walking {
        cx: context,
        frame: Box::new(Frame {
            clip: None,
            clipping: false,
            clips: (false, false),
            copies: Listed::default(),
            found: Found::default(),
            gap: Gap::default(),
            gone: Edits::default(),
            held: surely,
            inside,
            leading: [run.state.text.leading; 2],
            led: Edits::default(),
            marked: Vec::new(),
            mode,
            nested: false,
            outline: Outline::default(),
            passed: Edits::default(),
            path: None,
            pieces: Vec::new(),
            renamed: BTreeMap::new(),
            replaced: Vec::new(),
            saved: Vec::new(),
            selections: Vec::new(),
            solid: None,
            span: (0, 0),
            stretch: Stretch::default(),
            tail: None,
            text: None,
        }),
    };
    content::drive(run, &mut operations, &mut walking)?;
    let Walking { cx, mut frame } = walking;
    frame.found.damaged |= job.damaged.replace(outer);
    let open = frame.gap.is_open();
    frame.hold(job, open, None)?;
    // An operator past damage may read what is set.
    let end = !frame.found.damaged;
    frame.settle(job, &[], end)?;
    frame.found.marked = frame.marked.len();
    while let Some(marking) = frame.marked.pop() {
        ended(run, cx, &mut frame, marking)?;
    }
    let gone = replaced(job, &mut frame)?;
    let stays = |from: u64| {
        let next = gone.partition_point(|span| span.1 <= from);
        gone.get(next).is_none_or(|span| from < span.0)
    };
    for copy in mem::take(&mut frame.copies).list {
        let (from, to) = copy.span;
        if stays(from) {
            let name = fresh(run, PREFIX, &mut frame.found.named, copy.category.1)?;
            let mut text = copy.before;
            write_name(&mut text, &name);
            text.push_str(copy.operator);
            let added = (copy.category.0, name, copy.value);
            frame.found.added.push(added);
            frame.found.edits.add(job, Edit { from, text, to })?;
        }
    }
    for found in mem::take(&mut frame.selections) {
        if !stays(found.span.0) {
            continue;
        }
        if let Some(&Some(made)) = cx.meshes.get(&found.key) {
            let text = renamed(run, &mut frame, &found, made)?;
            let (from, to) = found.span;
            frame.found.edits.add(job, Edit { from, text, to })?;
        } else {
            cx.drawn.extend(shared::referenced(job, &found.pattern.0)?);
        }
    }
    frame.found.edits.list.sort_by_key(|edit| edit.from);
    let replaced = mem::take(&mut frame.replaced);
    frame.found.removed = replaced
        .into_iter()
        .filter(|name| !frame.found.used.contains(name) && !cx.measured.contains(name))
        .collect();
    frame.found.open = frame.saved.len();
    frame.found.texting = frame.text.is_some();
    Ok(frame.found)
}

/// `BT` (9.4.1).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] under strict for one within a text object, [`ErrorCode::LimitExceeded`] past the decoded limit or the work limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn text_begun(run: &Run<'_, '_>, frame: &mut Frame) -> Result<(), PdfError> {
    let job = run.job;
    let Some(block) = frame.text.as_ref() else {
        frame.text = Some(text::begin(run, (None, 0))?);
        frame.clips = (false, false);
        return frame.note(job, Kind::Begin);
    };
    // As the renderer, which keeps the text object open.
    job.warn("9.4.1", "BT within a text object")?;
    let line = frame.gap.split(&block.line());
    let open = frame.gap.is_open();
    frame.hold(job, open, line)?;
    frame.nested = true;
    frame.settle(job, &[], false)
}

/// `ET`; what it becomes, when changed (9.4.1).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past the decoded limit or the work limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn text_ended(run: &Run<'_, '_>, frame: &mut Frame) -> Result<Option<String>, PdfError> {
    let job = run.job;
    if frame.text.take().is_none() {
        frame.settle(job, &[], false)?;
        return Ok(None);
    }
    let open = frame.gap.is_open();
    frame.hold(job, open, None)?;
    frame.gap = frame.gap.since();
    frame.nested = false;
    // The glyphs that clipped are gone: their clip keeps nothing (9.3.6).
    if mem::take(&mut frame.clips) == (true, false) && frame.mode == Mode::Rewrite {
        let mut text = String::new();
        cut::nowhere(&mut text, &run.state.matrix);
        text.push_str(" W n");
        let step = Step::new(frame.span, Kind::End(open)).written(text.clone());
        frame.step(job, step)?;
        frame.note(job, Kind::Place)?;
        text.insert_str(0, "ET");
        return Ok(Some(text));
    }
    frame.note(job, Kind::End(open))?;
    Ok(None)
}

/// Content a mark meets: the marked content around it is touched, and that around the form it
/// is in where structure keeps that.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past the work limit, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn touched(run: &Run<'_, '_>, frame: &mut Frame) -> Result<(), PdfError> {
    run.job
        .spend(u64::try_from(frame.marked.len()).unwrap_or(u64::MAX))?;
    for marking in &mut frame.marked {
        marking.level.touched = true;
    }
    frame.found.touched |= frame.inside;
    Ok(())
}

/// The copy leaves out the first `left` operands, which the renderer passes over (7.8.2).
///
/// # Errors
///
/// As [`Edits::add`]: [`ErrorCode::LimitExceeded`] past the decoded limit or the work limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn trimmed(
    job: &job::Job<'_>,
    frame: &mut Frame,
    operations: &content::Operations<'_>,
    left: usize,
) -> Result<(), PdfError> {
    if frame.mode == Mode::Rewrite && left > 0 {
        let edit = Edit {
            from: operations.begun(),
            text: String::new(),
            to: operations.from(left),
        };
        frame.found.edits.add(job, edit)?;
    }
    Ok(())
}

/// The unit square, where images are (8.9.4).
fn unit() -> [Fixed; 4] {
    let (none, one) = (Fixed::default(), Fixed::from_i64(1));
    [none, none, one, one]
}

/// The box `area` of a path stroked in `state`: wider by the most a stroke reaches (8.5.3.2).
fn widened(state: &State, area: [Fixed; 4]) -> [Fixed; 4] {
    let style = &state.style;
    let [aa, bb, cc, dd, _, _] = state.matrix.terms;
    let size = |term: Fixed| term.max(Fixed::default().minus(term));
    let scale = size(aa).plus(size(cc)).max(size(bb).plus(size(dd)));
    let reach = style
        .width
        .times(style.miter.max(Fixed::from_i64(2)))
        .times(scale.max(Fixed::from_i64(1)));
    let [left, bottom, right, top] = area;
    [
        left.minus(reach),
        bottom.minus(reach),
        right.plus(reach),
        top.plus(reach),
    ]
}

/// What the show `name` that found `shown` becomes, when changed, `before` setting the spacing it
/// does.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for a font without a blank, [`ErrorCode::LimitExceeded`] past the decoded limit or the work limit, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn wrote(
    run: &Run<'_, '_>,
    frame: &mut Frame,
    (name, mut before): (&[u8], [String; 2]),
    shown: Outcome,
) -> Result<Option<String>, PdfError> {
    let job = run.job;
    let begins = matches!(name, b"'" | b"\"");
    // What a glyph that goes set is noted apart, as later content may not need it.
    let apart = shown.closed.is_none() && !shown.kept && !frame.nested && frame.gap.is_open();
    if name == b"\"" {
        let parameters = [Parameter::Word, Parameter::Character];
        for (text, set) in before.iter_mut().zip(parameters) {
            let (from, _) = frame.span;
            let mut step = Step::new((from, from), Kind::Set(set));
            if apart {
                step = step.written(mem::take(text));
            }
            frame.step(job, step)?;
        }
    }
    let [word, character] = before;
    let mut text = word;
    text.push_str(&character);
    let Some(open) = shown.closed else {
        frame.found.ink.merge(shown.ink);
        if frame.nested && begins {
            text.push_str("T* ");
            return Ok(shown.text.map(|found| [text, found].concat()));
        }
        // Its line may yet come before it.
        if begins || !shown.glyphs {
            if !frame.gap.is_open() {
                frame.moves(job, Kind::Number)?;
            }
            text.push_str(shown.text.as_deref().unwrap_or_default());
            frame.pass(job, text)?;
            return Ok(None);
        }
        return Ok(shown.text);
    };
    frame.hold(job, open, shown.line)?;
    if shown.ink.leads {
        frame.lead(job, run.state.text.leading)?;
    }
    frame.found.ink.merge(shown.ink);
    let mut pins = Vec::new();
    for edit in shown.edits {
        pins.push(edit.from);
        frame.found.edits.add(job, edit)?;
    }
    pins.sort_unstable();
    frame.settle(job, &pins, false)?;
    if begins && (frame.nested || !open) {
        text.push_str("T* ");
    }
    let whole = shown.text.map(|found| [text, found].concat());
    let Some(less) = shown.tail else {
        return Ok(whole);
    };
    let (from, to) = frame.span;
    let edit = |written| Edit {
        from,
        text: written,
        to,
    };
    frame.tail = Some((whole.map(edit), edit(less)));
    Ok(None)
}

/// `Do` of the `XObject` resource `key` (8.8).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or, under strict, damaged content, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Unsupported`] for an unknown filter or content it cannot cut, [`ErrorCode::Cancelled`] when cancelled, [`ErrorCode::StaleHandle`] once the document changed.
fn xobject(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    key: &[u8],
) -> Result<Option<String>, PdfError> {
    let job = run.job;
    let Some(found) = data::named(job, &run.scope, Category::XObject, key)? else {
        job.warn("7.8.3", "an XObject is missing")?;
        return Ok(None);
    };
    let kind = data::entry(job, found.value(), b"Subtype")?;
    let shape = corners(&run.state.matrix, unit());
    let copy = if matches!(*kind.value(), Object::Name(ref name) if name == b"Image")
        && frame.reach(job, cx.marks, Some(&shape))?
    {
        touched(run, frame)?;
        let made = image::painted(run, (cx.marks, &mut *cx.stage, &mut cx.meshes), &found)?;
        let element = structure::key(job, found.value(), b"StructParent")?;
        frame.found.elements.extend(element);
        if let Some(reached) = found.id() {
            frame
                .found
                .moved
                .push((reached, made, element.into_iter().collect()));
        }
        made.map_or(Copied::Out, Copied::Made)
    } else if matches!(*kind.value(), Object::Name(ref name) if name == b"Form") {
        form(run, cx, frame, (&found, true))?
    } else if matches!(*kind.value(), Object::Name(ref name) if name == b"Image") {
        Copied::Kept
    } else {
        job.warn("8.8", "an XObject is neither an image nor a form")?;
        // Drawn by none, so left out where content is changed.
        if frame.mode == Mode::Measure {
            Copied::Kept
        } else {
            touched(run, frame)?;
            Copied::Out
        }
    };
    let entry = (&b"XObject"[..], key.to_vec());
    let copied = match copy {
        Copied::Kept => {
            cx.drawn.extend(shared::referenced(job, &found)?);
            if frame.mode == Mode::Measure {
                let _new: bool = cx.measured.insert(entry);
            } else {
                let _new: bool = frame.found.used.insert(entry);
            }
            return Ok(None);
        }
        Copied::Made(made) => made,
        Copied::Out => {
            frame.replaced.push(entry);
            return Ok(Some(String::new()));
        }
    };
    frame.replaced.push(entry);
    draws(run, frame, copied).map(Some)
}
