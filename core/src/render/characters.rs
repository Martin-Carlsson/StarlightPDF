//! The characters a page shows, each with its text and box as displayed (ISO 32000-2:2020, 9.4.3,
//! 9.10).

use alloc::rc::Rc;
use core::cell::{Cell, RefCell};
use core::mem;
use core::ops::ControlFlow;

use crate::PdfError;
use crate::annotations::css;
use crate::extract::{Block, BlockUnit};
use crate::objects::ObjectId;
use crate::overlay::{Object, Reading};
use crate::page::display::{self, SCALE};
use crate::page::tree;
use crate::pull::Pull;
use crate::render::data::{self, Category, Scope};
use crate::render::fixed::{Fixed, byte, quotient};
use crate::render::geometry::Area;
use crate::render::grouping::{self, Glyph};
use crate::render::interpret::state::{self, Fill, Selected, State};
use crate::render::interpret::{
    self, Caches, Run, Taken, content, inline, name_operand, numbers, paint, taken,
};
use crate::render::job::{self, Job, Pace};
use crate::render::origins::{Level, Origins, Recorder};
use crate::render::plane::Planes;
use crate::render::surface::Surface;
use crate::render::text;
use crate::render::text::font::{self, Font};
use crate::render::{Subject, device, stored};
use crate::rendering::RenderUsage;
use crate::store::{Bounds, Held, Objects, work_limit};

/// Work of a character.
const GLYPH_WORK: u64 = 256;

/// A millionth, in units of `SCALE`: what text's `DeviceCMYK` components round to.
const MILLIONTH: i128 = 1_000_000;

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
    /// Notes where the characters come from, where asked.
    recorder: Option<Recorder>,
    /// The characters' styles, where read.
    styles: Option<Styles>,
}

impl Found<'_> {
    /// Adds `glyph`, of the style at `style` where styles are read, as a block unless grouped.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) where it does not fit.
    fn add(&mut self, glyph: Glyph, style: usize) -> Result<(), PdfError> {
        let text = u64::try_from(glyph.text.capacity()).unwrap_or(u64::MAX);
        if let Some(styles) = self.styles.as_mut() {
            self.held.reserve(&mut styles.of, 1, self.operation)?;
            styles.of.push(style);
        }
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

    /// Where origins are noted, enters the content of the form `id`, drawn by the operation at
    /// `at`; what [`Self::leave`] takes.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) where it does not fit.
    fn enter(&mut self, at: u64, id: Option<ObjectId>) -> Result<Option<Level>, PdfError> {
        let held = (&mut *self.held, self.operation);
        self.recorder
            .as_mut()
            .map(|recorder| recorder.enter((at, id), held))
            .transpose()
    }

    /// Goes back to `outer`, where origins are noted.
    fn leave(&mut self, outer: Option<Level>) {
        if let (Some(recorder), Some(level)) = (self.recorder.as_mut(), outer) {
            recorder.leave(level);
        }
    }

    /// Where origins are noted, notes that of `code`, the first of `bytes`, at `text`'s matrix.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) where it does not fit.
    fn record(
        &mut self,
        run: &Run<'_, '_>,
        text: &text::Block,
        given: (&font::Code, &[u8]),
    ) -> Result<(), PdfError> {
        let held = (&mut *self.held, self.operation);
        self.recorder.as_mut().map_or(Ok(()), |recorder| {
            recorder.add((&run.state, text.matrix()), given, held)
        })
    }

    /// Where styles are read, the place in their table of the style of text in `shown` now,
    /// added where it differs from the last; else 0.
    ///
    /// # Errors
    ///
    /// As [`Font::base_font`].
    fn style(&mut self, run: &Run<'_, '_>, shown: &Font) -> Result<usize, PdfError> {
        let Some(styles) = self.styles.as_mut() else {
            return Ok(0);
        };
        let (job, state) = (run.job, &run.state);
        // Only stroked (9.3.6).
        let (paint, space, alpha) = if matches!(state.text.mode, 1 | 5) {
            (&state.stroke, &state.stroke_space, state.stroke_alpha)
        } else {
            (&state.fill, &state.fill_space, state.fill_alpha)
        };
        let color = colour(paint, space);
        let base = shown.base_font(job)?;
        let named = base.as_ref().and_then(|found| data::name(found.value()));
        let font = String::from_utf8_lossy(named.unwrap_or_default());
        job.spend(u64::try_from(font.len()).unwrap_or(u64::MAX))?;
        let count = styles.table.len();
        if let Some(last) = styles.table.last()
            && last.alpha == alpha
            && last.color == color
            && last.font == font
        {
            return Ok(count.saturating_sub(1));
        }
        let style = Style {
            alpha,
            color,
            font: font.into_owned(),
        };
        let bytes = style.font.capacity().saturating_add(style.color.capacity());
        self.held
            .take(u64::try_from(bytes).unwrap_or(u64::MAX), self.operation)?;
        self.held.reserve(&mut styles.table, 1, self.operation)?;
        styles.table.push(style);
        Ok(count)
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

/// What text reports of a character beside its text, box and size.
#[derive(PartialEq)]
pub(crate) struct Style {
    /// The alpha it is painted with (11.6.4.4).
    pub alpha: u16,
    /// Its colour as `draw_text` takes it; empty where no one colour paints it (8.6, 9.3.6).
    pub color: String,
    /// Its font's `BaseFont`; empty for Type 3 (9.6.4, 9.9.2).
    pub font: String,
}

/// The characters' styles.
#[derive(Default)]
pub(crate) struct Styles {
    /// Each character's place in `table`, in content order.
    pub of: Vec<usize>,
    /// The styles, each where it differs from the one before.
    pub table: Vec<Style>,
}

/// Adds a block for each code of `bytes` at `text`'s matrix, moving past it (9.4.3, 9.4.4).
///
/// # Errors
///
/// [`ErrorCode::NotImplemented`](crate::ErrorCode::NotImplemented) where origins are noted, for a font that writes downwards; [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for a Type 3 font's code without a width and for a font that writes downwards, under strict also where `render` fails and for a font it cannot read; [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged object or, under strict, a deviation, [`ErrorCode::Io`](crate::ErrorCode::Io) when the file cannot be read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as `Job::spend`.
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
    if found.recorder.is_some() && shown.is_vertical() {
        return Err(job.unimplemented());
    }
    if !shown.is_readable() || shown.is_vertical() {
        return Err(job.unsupported());
    }
    let texts = shown.texts(run)?;
    let style = found.style(run, &shown)?;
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
        found.record(run, text, (&code, rest))?;
        found.add(
            Glyph {
                corners,
                extent: shape.extent(corners),
                shape,
                text: texts.text(rest.get(..code.length).unwrap_or_default()),
            },
            style,
        )?;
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

/// The colour `paint`, selected as `space`, as `draw_text` takes it.
///
/// `device-cmyk()` where set in `DeviceCMYK`, to [`MILLIONTH`], else `#rrggbb` as rendered; empty
/// where no one colour paints (8.6.4.4, 8.7).
fn colour(paint: &Fill, space: &Selected) -> String {
    let Fill::Solid(rgb) = *paint else {
        return String::new();
    };
    if let Selected::Space(ref tint) = *space
        && tint.cmyk
        && let Some(values) = tint.values.first_chunk::<4>()
    {
        let components = values.map(|value| {
            let units = i128::from(value.bits())
                .checked_mul(SCALE)
                .and_then(|scaled| quotient(scaled, 1_i128 << 32_u32))
                .unwrap_or_default();
            quotient(units, MILLIONTH)
                .and_then(|rounded| rounded.checked_mul(MILLIONTH))
                .unwrap_or_default()
        });
        return css(&components);
    }
    let [red, green, blue] = rgb.map(byte);
    format!("#{red:02x}{green:02x}{blue:02x}")
}

/// Walks the form `XObject` resource `key` where it is one, as the `Do` at `at` draws it, on any
/// layer (8.10).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) under strict where content nests too deep or runs itself, else those of walking it: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed), [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded), [`ErrorCode::Io`](crate::ErrorCode::Io), [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded), [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported), [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled), [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle).
fn form(
    run: &mut Run<'_, '_>,
    found: &mut Found<'_>,
    (key, at): (&[u8], u64),
) -> Result<(), PdfError> {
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
    let outer = found.enter(at, id)?;
    let walked = interpret::enter(run, (matrix, listed.as_ref()), (active, 1), |inside| {
        if found.styles.is_some() {
            interpret::retint(inside)?;
        }
        walk(inside, found, opened)
    });
    found.leave(outer);
    walked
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
            (held, false, false),
            |_job, blocks, _glyphs, _styles, _held| Ok(blocks),
        );
    }
    // Holds the characters while they are grouped.
    let mut scratch = held.hold(0, pace.operation)?;
    walked(
        target,
        (bounds, pace),
        (&mut scratch, true, false),
        |job, _blocks, glyphs, _styles, kept| {
            grouping::blocks(job, glyphs, (unit, apart), (kept, held))
        },
    )
}

/// Walks the page `target`, read through `objects` at `pace`, into `found`, then gives `then` the
/// run and `found` (7.8.2).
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
    F: FnOnce(&mut Run<'_, '_>, &mut Found<'_>) -> Result<T, PdfError>,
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
    if found.styles.is_some() {
        interpret::retint(&mut run)?;
    }
    walk(&mut run, found, Box::new(joined))?;
    then(&mut run, found)
}

/// The value of `number`, through its decimal as other numbers leave the library.
pub(crate) fn real(number: Fixed) -> f64 {
    let units = i128::from(number.bits())
        .checked_mul(SCALE)
        .and_then(|scaled| quotient(scaled, 1_i128 << 32_u32))
        .unwrap_or_default();
    display::decimal(units).parse().unwrap_or_default()
}

/// Walks the page `target` within `bounds` at `pace`, as [`Page::blocks`](crate::page::Page::blocks)
/// does, noting origins, then gives `then` the run, the characters, each one's origin and `held`,
/// which holds them.
///
/// The operation of `pace` names errors.
///
/// # Errors
///
/// As [`list`], but [`ErrorCode::NotImplemented`](crate::ErrorCode::NotImplemented) for text in a font that writes downwards, and those of `then`.
pub(crate) fn recorded<T, F>(
    target: &Subject<'_>,
    (bounds, pace): (&Bounds, &Pace<'_>),
    held: &mut Held,
    then: F,
) -> Result<T, PdfError>
where
    F: FnOnce(&mut Run<'_, '_>, &[Glyph], &Origins, &mut Held) -> Result<T, PdfError>,
{
    let mut found = Found {
        blocks: Vec::new(),
        glyphs: Vec::new(),
        grouped: true,
        held,
        operation: pace.operation,
        recorder: Some(Recorder::default()),
        styles: None,
    };
    within(target, (bounds, pace), &mut found, |run, walked| {
        let origins = walked.recorder.take().unwrap_or_default().finish();
        then(run, &walked.glyphs, &origins, walked.held)
    })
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
            Some(block) => {
                if let Some(recorder) = frame.found.recorder.as_mut() {
                    recorder.begin(operations.begun());
                }
                shown(run, frame.found, block, (name, given))?;
            }
            None => job.warn("9.4.1", "a text operator outside a text object")?,
        },
        b"BI" => {
            let _image: Option<Vec<u8>> = inline::pass(run, operations)?;
        }
        b"BX" => frame.compatibility = frame.compatibility.saturating_add(1),
        b"EX" => frame.compatibility = frame.compatibility.saturating_sub(1),
        b"Do" => {
            let key = name_operand(job, given, 0)?;
            form(run, frame.found, (key, operations.begun()))?;
        }
        b"gs" => {
            let key = name_operand(job, given, 0)?;
            let Some(found) = data::named(job, &run.scope, Category::ExtGState, key)? else {
                return job.warn("7.8.3", "a graphics state dictionary is missing");
            };
            let keys: &[&[u8]] = if frame.found.styles.is_some() {
                &[b"Font", b"ca", b"CA", b"RI"]
            } else {
                &[b"Font"]
            };
            for &parameter in keys {
                if let Some(listed) = found.value().get(parameter) {
                    state::parameter(run, found.id(), parameter, &listed)?;
                }
            }
        }
        b"cs" | b"CS" | b"g" | b"G" | b"k" | b"K" | b"rg" | b"RG" | b"sc" | b"SC" | b"scn"
        | b"SCN"
            if frame.found.styles.is_some() =>
        {
            paint::color(run, name, given)?;
        }
        b"ri" if frame.found.styles.is_some() => {
            state::operator(run, &mut frame.saved, name, given)?;
        }
        b"cm" | b"q" | b"Q" | b"Tc" | b"Tf" | b"TL" | b"Tr" | b"Ts" | b"Tw" | b"Tz" => {
            state::operator(run, &mut frame.saved, name, given)?;
            if let Some(recorder) = frame.found.recorder.as_mut() {
                recorder.state(&run.state, name, given);
            }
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
/// characters, their styles where `styled` asks and `held`.
///
/// The operation of `pace` names errors; the characters are held in `held` and grouped where
/// `grouped` asks, else each a block. Only where `styled` are colours and opacity set.
///
/// # Errors
///
/// As [`list`], and those of `then`.
pub(crate) fn walked<T, F>(
    target: &Subject<'_>,
    (bounds, pace): (&Bounds, &Pace<'_>),
    (held, grouped, styled): (&mut Held, bool, bool),
    then: F,
) -> Result<T, PdfError>
where
    F: FnOnce(&Job<'_>, Vec<Block>, &[Glyph], Option<&Styles>, &mut Held) -> Result<T, PdfError>,
{
    let mut found = Found {
        blocks: Vec::new(),
        glyphs: Vec::new(),
        grouped,
        held,
        operation: pace.operation,
        recorder: None,
        styles: styled.then(Styles::default),
    };
    within(target, (bounds, pace), &mut found, |run, walked| {
        let blocks = mem::take(&mut walked.blocks);
        then(
            run.job,
            blocks,
            &walked.glyphs,
            walked.styles.as_ref(),
            walked.held,
        )
    })
}

/// Walks the page `target` within `bounds` at `pace` into `found`, then gives `then` the run and
/// `found`.
///
/// # Errors
///
/// As [`list`], and those of `then`.
fn within<T, F>(
    target: &Subject<'_>,
    (bounds, pace): (&Bounds, &Pace<'_>),
    found: &mut Found<'_>,
    then: F,
) -> Result<T, PdfError>
where
    F: FnOnce(&mut Run<'_, '_>, &mut Found<'_>) -> Result<T, PdfError>,
{
    let objects = target
        .store
        .objects(pace.operation)
        .within(bounds)
        .paced(pace);
    let listed = page(target, objects, pace, (found, then));
    // Its page found once, within the work left, for a walk that kept a deviation.
    if !bounds.noted.borrow().is_empty()
        && let Ok(Some(index)) = tree::index(objects, target.overlay, target.id)
        && let Ok(page) = u32::try_from(index)
    {
        target.store.paged(bounds, page);
    }
    listed
}
