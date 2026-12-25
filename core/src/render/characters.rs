//! The characters a page shows, each with its text and box as displayed (ISO 32000-2:2020, 9.4.3,
//! 9.10).

use alloc::rc::Rc;
use core::cell::{Cell, RefCell};
use core::mem;
use core::ops::ControlFlow;

use crate::PdfError;
use crate::extract::{Block, BlockUnit};
use crate::overlay::{Object, Reading};
use crate::page::display::{self, SCALE};
use crate::page::tree;
use crate::pull::Pull;
use crate::render::data::{self, Category, Scope};
use crate::render::fixed::{Fixed, quotient};
use crate::render::geometry::Area;
use crate::render::grouping::{self, Glyph};
use crate::render::interpret::state::{self, State};
use crate::render::interpret::{
    self, Caches, Run, Taken, content, inline, name_operand, numbers, taken,
};
use crate::render::job::{self, Job, Pace};
use crate::render::plane::Planes;
use crate::render::surface::Surface;
use crate::render::text::{self, font};
use crate::render::{Subject, device, stored};
use crate::rendering::RenderUsage;
use crate::store::{Bounds, Held, Objects, work_limit};

/// Work of a character.
const GLYPH_WORK: u64 = 256;

/// The operation [`list`] names in errors.
const OPERATION: &str = "Page::blocks";

/// The characters found, charged to the memory budget.
struct Found<'held> {
    /// A block for each, where not grouped.
    blocks: Vec<Block>,
    /// The characters, where grouped.
    glyphs: Vec<Glyph>,
    /// Whether they are grouped.
    grouped: bool,
    /// What they take.
    held: &'held mut Held,
    /// The operation errors name.
    operation: &'static str,
}

impl Found<'_> {
    /// Adds `glyph`, as a block unless grouped.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) where it does not fit.
    fn add(&mut self, glyph: Glyph) -> Result<(), PdfError> {
        let text = u64::try_from(glyph.text.capacity()).unwrap_or(u64::MAX);
        if self.grouped {
            self.held.reserve(&mut self.glyphs, 1, self.operation)?;
            self.held.take(text, self.operation)?;
            self.glyphs.push(glyph);
            return Ok(());
        }
        let [left, top, right, bottom] = glyph.extent;
        let block = Block {
            heading: 0,
            height: real(bottom.minus(top)),
            text: glyph.text,
            width: real(right.minus(left)),
            x: real(left),
            y: real(top),
        };
        self.held.reserve(&mut self.blocks, 1, self.operation)?;
        self.held.take(text, self.operation)?;
        self.blocks.push(block);
        Ok(())
    }
}

/// What lasts as long as one stream.
struct Frame<'found, 'held> {
    /// How deep `BX` nests.
    compatibility: u32,
    /// The blocks found.
    found: &'found mut Found<'held>,
    /// The saved states.
    saved: Vec<State>,
    /// The text object.
    text: Option<text::Block>,
}

impl content::Walker for Frame<'_, '_> {
    type Stepped = Result<(), PdfError>;

    fn operation(
        &mut self,
        run: &mut Run<'_, '_>,
        operations: &mut content::Operations<'_>,
        (name, operands): (&[u8], &[Object]),
    ) -> Self::Stepped {
        step(run, self, operations, (name, operands))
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
        _operations: &mut content::Operations<'_>,
        _name: &[u8],
        stepped: Self::Stepped,
    ) -> Result<ControlFlow<()>, PdfError> {
        let _ran: Option<()> = run.job.tolerate(stepped, "7.8.2", content::UNRUN)?;
        Ok(ControlFlow::Continue(()))
    }
}

/// Adds a block for each code of `bytes` at `text`'s matrix, moving past it (9.4.3, 9.4.4).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for a Type 3 font's code without a width and for a font that writes downwards, under strict also where `render` fails and for a font it cannot read; [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a deviation, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
fn codes(
    run: &mut Run<'_, '_>,
    found: &mut Found<'_>,
    text: &mut text::Block,
    bytes: &[u8],
) -> Result<(), PdfError> {
    let job = run.job;
    let Some(shown) = run.state.text.font.clone() else {
        return job.warn("9.3.1", "text without a font");
    };
    if bytes.is_empty() {
        return Ok(());
    }
    if text::skipped(job, text, &shown)? {
        return Ok(());
    }
    if !shown.is_readable() || shown.is_vertical() {
        return Err(job.unsupported());
    }
    let texts = shown.texts(run)?;
    let [descent, ascent] = texts.extent();
    let divisor = shown.divisor();
    let mut rest = bytes;
    while !rest.is_empty() {
        job.spend(GLYPH_WORK)?;
        let Some(code) = shown.next(job, rest)? else {
            job.warn("9.7.6.3", "a string ends within a code")?;
            break;
        };
        text::refused(run, text, &shown, &code)?;
        // It has no box.
        if !code.placed {
            return Err(job.unsupported());
        }
        let settings = &run.state.text;
        let shape = text::scaled(settings, code.origin)
            .then(&text.matrix())
            .then(&run.state.matrix);
        let wide = code.advance.over(divisor).unwrap_or_default();
        let corners = [Fixed::default(), descent, wide, ascent];
        found.add(Glyph {
            corners,
            extent: shape.extent(corners),
            shape,
            text: texts.text(rest.get(..code.length).unwrap_or_default()),
        })?;
        let mut spacing = settings.character;
        if code.spaced {
            spacing = spacing.plus(settings.word);
        }
        text::advance(
            text,
            settings,
            false,
            [code.advance, code.rise, divisor, spacing],
        );
        rest = rest.get(code.length..).unwrap_or_default();
    }
    Ok(())
}

/// Walks the form `XObject` resource `key` where it is one, as `Do` draws it, on any layer (8.10).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict where content nests too deep or runs itself, else those of walking it: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn form(run: &mut Run<'_, '_>, found: &mut Found<'_>, key: &[u8]) -> Result<(), PdfError> {
    let job = run.job;
    let Some(stream) = data::named(job, &run.scope, Category::XObject, key)? else {
        return job.warn("7.8.3", "an XObject is missing");
    };
    let owner = stream.value();
    let kind = data::entry(job, owner, b"Subtype")?;
    if !matches!(kind.value(), Object::Name(name) if name == b"Form") {
        return Ok(());
    }
    let id = stream.id();
    let again = id.and_then(|number| {
        let entry = run.active.iter().find(|entry| entry.0 == number)?;
        Some(entry.1)
    });
    if run.depth >= job::NESTING || again.is_some() {
        if job.objects.strict() {
            return Err(job.limit());
        }
        let clause = again.unwrap_or("8.10.1");
        return job.warn(clause, "content nests too deep or runs itself");
    }
    job.spend(job::NESTING_WORK)?;
    // Required, as drawing requires it.
    let _bounds: [Fixed; 4] =
        data::numbers(job, owner, b"BBox")?.ok_or_else(|| job.objects.malformed())?;
    let resources = data::entry(job, owner, b"Resources")?;
    let listed = (!matches!(*resources.value(), Object::Null)).then_some(resources);
    let matrix = data::matrix(job, owner, b"Matrix")?.then(&run.state.matrix);
    let opened = data::open(job, &mut run.caches.streams, &stream)?;
    let active = id.map(|number| (number, "8.10.1"));
    interpret::enter(run, (matrix, listed.as_ref()), (active, 1), |inside| {
        walk(inside, found, opened)
    })
}

/// The blocks in `unit` of the page `target`, characters in content order, others in reading
/// order, their bytes in `held`.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for a Type 3 font's code without a width and for text in a font that writes downwards, under strict also where `render` fails on text and for text in a font it cannot read; [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged page or, under strict, a deviation, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) when cancelled, [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
pub(crate) fn list(
    target: &Subject<'_>,
    unit: BlockUnit,
    held: &mut Held,
) -> Result<Vec<Block>, PdfError> {
    let bounds = Bounds::default();
    let start = work_limit(target.store.objects(OPERATION), 0);
    let pace = Pace::new(&bounds, target.overlay, None, (start, OPERATION));
    paced(target, (&bounds, &pace), (unit, false), held)
}

/// [`list`] within `bounds` at `pace`, whose operation errors name; where `apart`, a paragraph's
/// lines apart by U+000A and each U+0009 to U+000D within them a space.
///
/// # Errors
///
/// As [`list`].
pub(crate) fn paced(
    target: &Subject<'_>,
    (bounds, pace): (&Bounds, &Pace<'_>),
    (unit, apart): (BlockUnit, bool),
    held: &mut Held,
) -> Result<Vec<Block>, PdfError> {
    if unit == BlockUnit::Character {
        return walked(
            target,
            (bounds, pace),
            (held, false),
            |_job, blocks, _glyphs, _held| Ok(blocks),
        );
    }
    // Holds the characters while they are grouped.
    let mut scratch = held.hold(0, pace.operation)?;
    walked(
        target,
        (bounds, pace),
        (&mut scratch, true),
        |job, _blocks, glyphs, kept| grouping::blocks(job, glyphs, (unit, apart), (kept, held)),
    )
}

/// Walks the page `target`, read through `objects` at `pace`, into `found`, then gives `then` the
/// job, the blocks, the characters and what holds them (7.8.2).
///
/// # Errors
///
/// As [`list`], and those of `then`.
fn page<T, F>(
    target: &Subject<'_>,
    objects: Objects<'_>,
    pace: &Pace<'_>,
    (found, then): (&mut Found<'_>, F),
) -> Result<T, PdfError>
where
    F: FnOnce(&Job<'_>, Vec<Block>, &[Glyph], &mut Held) -> Result<T, PdfError>,
{
    let reading = Reading::new(target.overlay);
    let value = if reading.is_changed() {
        reading.resolve(objects, target.id)?
    } else {
        stored(objects, &reading, target.id)?
    };
    if !matches!(value, Object::Dictionary(_)) {
        return Err(objects.malformed());
    }
    let shown = display::display(objects, &reading, &value)?;
    // To points as displayed.
    let points = quotient(shown.unit << 32_u32, SCALE).ok_or_else(|| objects.malformed())?;
    let displayed = device(&shown, points).ok_or_else(|| objects.malformed())?;
    let job = Job {
        area: Area::default(),
        beside: Cell::new(0),
        damaged: Cell::new(false),
        device: displayed,
        known: RefCell::default(),
        lent: RefCell::default(),
        objects,
        overlay: reading,
        pace,
        page: Area::default(),
        planes: Planes::new(true, pace.operation),
        refused: Cell::new(false),
        sharing: Cell::new(false),
        usage: RenderUsage::Display,
        work: pace.work,
    };
    let inherited = job.tolerate(
        display::inherited(objects, &job.overlay, &value, b"Resources"),
        "7.7.3.4",
        "the page's Resources are damaged",
    )?;
    let resources = data::made(&job, inherited.unwrap_or(Object::Null), None)?;
    let contents = job.tolerate(
        display::streams(
            objects,
            &job.overlay,
            Some(data::stored(&value, b"Contents").clone()),
        ),
        "7.7.3.3",
        "Contents is neither a stream nor an array",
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
        scope: Rc::new(Scope::new(resources)),
        state: State::new(displayed, Area::default()),
        surface: &mut surface,
    };
    let listed = data::made(&job, Object::Array(contents.unwrap_or_default()), None)?;
    let joined = content::Joined::new(&job, listed);
    walk(&mut run, found, Box::new(joined))?;
    let blocks = mem::take(&mut found.blocks);
    then(&job, blocks, &found.glyphs, found.held)
}

/// The value of `number`, through its decimal as other numbers leave the library.
pub(crate) fn real(number: Fixed) -> f64 {
    let units = i128::from(number.bits())
        .checked_mul(SCALE)
        .and_then(|scaled| quotient(scaled, 1_i128 << 32_u32))
        .unwrap_or_default();
    display::decimal(units).parse().unwrap_or_default()
}

/// Runs a text operator `name` within `text` (9.4).
///
/// # Errors
///
/// As [`codes`], and [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for operands of the wrong count or type.
fn shown(
    run: &mut Run<'_, '_>,
    found: &mut Found<'_>,
    text: &mut text::Block,
    (name, operands): (&[u8], &[Object]),
) -> Result<(), PdfError> {
    let job = run.job;
    match name {
        b"T*" | b"Td" | b"TD" | b"Tm" => text::operator(run, text, name, operands),
        b"TJ" => {
            let items = operands.first().and_then(data::items);
            for item in items.ok_or_else(|| job.objects.malformed())? {
                if let Some(number) = Fixed::from_object(item) {
                    job.spend(1)?;
                    let none = Fixed::default();
                    let moved = [none.minus(number), none, font::THOUSAND, none];
                    text::advance(text, &run.state.text, false, moved);
                } else if let Some(bytes) = data::text(item) {
                    codes(run, found, text, bytes)?;
                } else {
                    job.warn("9.4.3", "TJ holds neither a string nor a number")?;
                }
            }
            Ok(())
        }
        _ => {
            if name == b"\"" {
                let [word, character] = numbers(job, operands.get(..2).unwrap_or_default())?;
                run.state.text.word = word;
                run.state.text.character = character;
            }
            if name != b"Tj" {
                text::operator(run, text, b"T*", &[])?;
            }
            let bytes = operands.last().and_then(data::text);
            codes(
                run,
                found,
                text,
                bytes.ok_or_else(|| job.objects.malformed())?,
            )
        }
    }
}

/// Runs the operator `name` as far as characters need.
///
/// # Errors
///
/// As [`codes`] and [`form`], and [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for wrong operands or, under strict, a deviation.
fn step(
    run: &mut Run<'_, '_>,
    frame: &mut Frame<'_, '_>,
    operations: &mut content::Operations<'_>,
    (name, operands): (&[u8], &[Object]),
) -> Result<(), PdfError> {
    let job = run.job;
    let given = match taken(name, operands) {
        Taken::Given(given, surplus) => {
            if surplus {
                job.warn("7.8.2", "an operator has too many operands")?;
            }
            given
        }
        Taken::Short => return job.warn("7.8.2", "an operator has too few operands"),
        Taken::Unknown if frame.compatibility == 0 => {
            return job.warn("7.8.2", "an unknown operator");
        }
        Taken::Unknown => return Ok(()),
    };
    match name {
        b"BT" if frame.text.is_some() => job.warn("9.4.1", "BT within a text object")?,
        b"BT" => frame.text = Some(text::begin(run, (None, 0))?),
        b"ET" => {
            if frame.text.take().is_none() {
                job.warn("9.4.1", "ET without BT")?;
            }
        }
        b"T*" | b"Td" | b"TD" | b"Tj" | b"TJ" | b"Tm" | b"'" | b"\"" => match frame.text.as_mut() {
            Some(block) => shown(run, frame.found, block, (name, given))?,
            None => job.warn("9.4.1", "a text operator outside a text object")?,
        },
        b"BI" => {
            let _image: Option<Vec<u8>> = inline::pass(run, operations)?;
        }
        b"BX" => frame.compatibility = frame.compatibility.saturating_add(1),
        b"EX" => frame.compatibility = frame.compatibility.saturating_sub(1),
        b"Do" => form(run, frame.found, name_operand(job, given, 0)?)?,
        b"gs" => {
            let key = name_operand(job, given, 0)?;
            let Some(found) = data::named(job, &run.scope, Category::ExtGState, key)? else {
                return job.warn("7.8.3", "a graphics state dictionary is missing");
            };
            if let Some(listed) = found.value().get(b"Font") {
                state::parameter(run, found.id(), b"Font", &listed)?;
            }
        }
        b"cm" | b"q" | b"Q" | b"Tc" | b"Tf" | b"TL" | b"Tr" | b"Ts" | b"Tw" | b"Tz" => {
            state::operator(run, &mut frame.saved, name, given)?;
        }
        _ => {}
    }
    Ok(())
}

/// Walks the content `data` into `found`.
///
/// # Errors
///
/// As [`step`].
fn walk(
    run: &mut Run<'_, '_>,
    found: &mut Found<'_>,
    data: Box<dyn Pull + '_>,
) -> Result<(), PdfError> {
    let mut operations = content::read(run.job, data);
    // Boxed: content nests, and the stack is small on WebAssembly.
    let mut frame = Box::new(Frame {
        compatibility: 0,
        found,
        saved: Vec::new(),
        text: None,
    });
    content::drive(run, &mut operations, &mut *frame)
}

/// Walks the page `target` within `bounds` at `pace`, then gives `then` the job, the blocks, the
/// characters and `held`.
///
/// The operation of `pace` names errors; the characters are held in `held` and grouped where
/// `grouped` asks, else each a block.
///
/// # Errors
///
/// As [`list`], and those of `then`.
pub(crate) fn walked<T, F>(
    target: &Subject<'_>,
    (bounds, pace): (&Bounds, &Pace<'_>),
    (held, grouped): (&mut Held, bool),
    then: F,
) -> Result<T, PdfError>
where
    F: FnOnce(&Job<'_>, Vec<Block>, &[Glyph], &mut Held) -> Result<T, PdfError>,
{
    let operation = pace.operation;
    let objects = target.store.objects(operation).within(bounds).paced(pace);
    let mut found = Found {
        blocks: Vec::new(),
        glyphs: Vec::new(),
        grouped,
        held,
        operation,
    };
    let listed = page(target, objects, pace, (&mut found, then));
    // Its page found once, within the work left, for a walk that kept a deviation.
    if !bounds.noted.borrow().is_empty()
        && let Ok(Some(index)) = tree::index(objects, target.overlay, target.id)
        && let Ok(page) = u32::try_from(index)
    {
        target.store.paged(bounds, page);
    }
    listed
}
