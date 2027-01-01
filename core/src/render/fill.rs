//! Normal appearances of filled text and choice fields, in the font, size, colour and alignment of
//! their default appearance (ISO 32000-2:2020, 12.7.4.3).

use alloc::rc::Rc;
use alloc::sync::Arc;
use core::cell::{Cell, RefCell};
use core::slice;

use crate::annotations::number;
use crate::forms::Listed;
use crate::limits::Charge;
use crate::overlay::{Data, Object, Overlay, Reading};
use crate::page::display::decimal;
use crate::render::data::{self, Category, Scope};
use crate::render::fixed::{Fixed, quotient};
use crate::render::geometry::{Area, Matrix};
use crate::render::interpret::content::OPERAND_WORK;
use crate::render::interpret::state::State;
use crate::render::interpret::{Caches, Run, enter};
use crate::render::job::{Job, Pace};
use crate::render::plane::Planes;
use crate::render::surface::Surface;
use crate::render::text;
use crate::rendering::RenderUsage;
use crate::store::{Bounds, Store, work_limit};
use crate::stream::Feeder;
use crate::syntax::{Keyword, Reader, Token, write_name, write_string};
use crate::{ErrorCode, PdfError};

/// Work of a character laid out or a code read.
const CHARACTER_WORK: u64 = 16;

/// The font a fallback face draws, and its name in [`fallback`].
const FALLBACK: &[u8] = b"Helvetica";

/// The fill of a list's selected lines.
const HIGHLIGHT: &str = "0.6 0.75 0.85 rg";

/// The size of a list's text where `DA` gives 0, and the largest wrapped text is fitted to.
const LARGEST: i64 = 12;

/// The operation errors of [`appearances`] name.
const OPERATION: &str = "Field::set_value";

/// Space kept inside a widget's box, in points.
const PADDING: i64 = 2;

/// The smallest size wrapped text is fitted to.
const SMALLEST: i64 = 4;

/// The font of a default appearance as text in it is laid out.
struct Face {
    /// Each character it shows, by character, its lowest code that shows it.
    codes: Vec<Glyph>,
    /// Descent and ascent at size 1.
    extent: [Fixed; 2],
}

impl Face {
    /// `text` as codes; where `breaks`, a carriage return, line feed or both as one line feed
    /// (ISO 32000-2:2020, 7.2.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Unsupported`] for a character the font does not show, [`ErrorCode::BudgetExceeded`] when memory runs out, as [`Job::spend`].
    fn encoded(
        &self,
        job: &Job<'_>,
        charge: &mut Charge<'_>,
        (text, breaks): (&str, bool),
    ) -> Result<Vec<Glyph>, PdfError> {
        let mut found = Vec::new();
        let mut after_return = false;
        for character in text.chars() {
            job.spend(CHARACTER_WORK)?;
            let returned = after_return;
            after_return = breaks && character == '\r';
            if returned && character == '\n' {
                continue;
            }
            let glyph = if breaks && (character == '\n' || character == '\r') {
                ('\n', 0, Fixed::default())
            } else {
                let at = self
                    .codes
                    .binary_search_by_key(&character, |glyph| glyph.0)
                    .map_err(|_absent| job.unsupported())?;
                *self.codes.get(at).ok_or_else(|| job.unsupported())?
            };
            charge.reserve(&mut found, 1, job.objects.operation())?;
            found.push(glyph);
        }
        Ok(found)
    }

    /// Height from descent to ascent at size 1; 1 where it has none.
    fn span(&self) -> Fixed {
        let [descent, ascent] = self.extent;
        let span = ascent.minus(descent);
        if span > Fixed::default() {
            span
        } else {
            Fixed::from_i64(1)
        }
    }
}

/// A character as a code of the font, and its advance at size 1.
type Glyph = (char, u8, Fixed);

/// A line drawn: its codes, its advance at size 1 and its baseline.
type Line = (Vec<u8>, Fixed, Fixed);

/// An operand of a default appearance.
enum Operand {
    /// A name.
    Name(Vec<u8>),
    /// A number.
    Number(Fixed),
}

/// The resources appearances are drawn with in a pass, so that each font given directly is loaded
/// once; none until needed.
#[derive(Default)]
pub(crate) struct Scopes {
    /// Those of [`fallback`].
    fallback: Option<Rc<Scope>>,
    /// Those of the form's `DR` `Font`.
    fonts: Option<Rc<Scope>>,
}

/// What an appearance shows: text and whether it is multiline, or else a list.
type Shown<'shown> = ((&'shown str, bool), Option<Listed<'shown>>);

/// What a default appearance sets: its font's name and size and its colour operator.
struct Style {
    /// The colour operator and its operands, written.
    colour: String,
    /// The font's name in the form's `DR`.
    name: Vec<u8>,
    /// The size; 0 to be fitted.
    size: Fixed,
}

/// The sum of the advances of `glyphs` at size 1.
///
/// # Errors
///
/// As [`Job::spend`].
fn advance(job: &Job<'_>, glyphs: &[Glyph]) -> Result<Fixed, PdfError> {
    job.spend(u64::try_from(glyphs.len()).unwrap_or(u64::MAX))?;
    Ok(glyphs
        .iter()
        .fold(Fixed::default(), |sum, glyph| sum.plus(glyph.2)))
}

/// A normal appearance of `widget` alone, as [`appearances`] makes it but without `Resources`, in
/// `run`, which reads and counts it and is left with them, kept in `scopes`.
///
/// And whether a fallback face stands in for a font `fonts` lacks (ISO 32000-2:2020, 12.7.4.3).
///
/// # Errors
///
/// As [`appearances`], but [`ErrorCode::Malformed`] and, where references do not end, [`ErrorCode::LimitExceeded`] for a damaged font; [`ErrorCode::Cancelled`] when cancelled.
pub(crate) fn appearance(
    run: &mut Run<'_, '_>,
    scopes: &mut Scopes,
    (given, fonts, quadding): (&[u8], &Object, i64),
    widget: &Object,
    shown: Shown<'_>,
) -> Result<(Object, bool), PdfError> {
    let job = run.job;
    let mut style = parsed(job, given, OPERAND_WORK)?;
    let lacking = matches!(*data::entry(job, fonts, &style.name)?.value(), Object::Null);
    let kept = if lacking {
        style.name = FALLBACK.to_vec();
        &mut scopes.fallback
    } else {
        &mut scopes.fonts
    };
    let scope = if let Some(ref found) = *kept {
        Rc::clone(found)
    } else {
        let listed = if lacking { fallback() } else { fonts.clone() };
        let resources = Object::Dictionary(vec![(b"Font".to_vec(), listed)]);
        let made = Rc::new(Scope::new(data::made(job, resources, None)?));
        Rc::clone(kept.insert(made))
    };
    run.scope = Rc::clone(&scope);
    let listed = data::listed(job, &scope, Category::Font)?;
    let placed = (run.state.matrix, None);
    let face = enter(run, placed, (None, 0), |inside| {
        face(inside, listed.value(), &style.name)
    })?;
    let widgets = slice::from_ref(widget);
    let mut made = drawn_all(job, widgets, (&face, &style, quadding), (None, shown))?;
    let found = made.pop().ok_or_else(|| job.unsupported())?;
    Ok((found, lacking))
}

/// A new normal appearance for each of `widgets`, showing `shown`: text, wrapped where multiline,
/// else a list.
///
/// In the default appearance `given`, its font one of `fonts`, the form's `DR` `Font`, aligned by
/// `quadding` (ISO 32000-2:2020, 12.5.5, 12.7.4.3, 12.7.5.3, 12.7.5.4).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for a font `given` does not set, a font that cannot be read, composite or Type 3, or a character it does not show; [`ErrorCode::Malformed`] for a widget without a `Rect`, [`ErrorCode::LimitExceeded`] past a limit or the work, [`ErrorCode::Io`] when the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn appearances(
    (store, overlay): (&Store, &Arc<Overlay>),
    (given, fonts, quadding): (&[u8], &Object, i64),
    widgets: &[Object],
    shown: Shown<'_>,
) -> Result<Vec<Object>, PdfError> {
    let bounds = Bounds::default();
    let unbounded = store.objects(OPERATION);
    let start = work_limit(unbounded, 0);
    let pace = Pace::new(&bounds, overlay, None, (start, OPERATION));
    let objects = unbounded.within(&bounds).paced(&pace);
    let job = Job {
        area: Area::default(),
        beside: Cell::new(0),
        damaged: Cell::new(false),
        device: Matrix::identity(),
        known: RefCell::default(),
        lent: RefCell::default(),
        objects,
        overlay: Reading::new(overlay),
        pace: &pace,
        page: Area::default(),
        planes: Planes::new(true, OPERATION),
        refused: Cell::new(false),
        sharing: Cell::new(false),
        usage: RenderUsage::Display,
        work: pace.work,
    };
    let style = parsed(&job, given, 1)?;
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
    let face = face(&mut run, fonts, &style.name).map_err(|error| {
        if error.code() == ErrorCode::Malformed || error.is_unended() {
            job.unsupported()
        } else {
            error
        }
    })?;
    let font = fonts.get(&style.name).unwrap_or(Object::Null);
    drawn_all(
        &job,
        widgets,
        (&face, &style, quadding),
        (Some(&font), shown),
    )
}

/// The colour operator `fill` (`g`, `rg`, `k`), else its stroking one, of the colour array
/// `value` of 1, 3 or 4 numbers; none for another (ISO 32000-2:2020, 12.5.6.19).
fn colour(value: &Object, fill: bool) -> Option<String> {
    let Object::Array(ref items) = *value else {
        return None;
    };
    let operator = match (items.len(), fill) {
        (1, true) => "g",
        (1, false) => "G",
        (3, true) => "rg",
        (3, false) => "RG",
        (4, true) => "k",
        (4, false) => "K",
        _ => return None,
    };
    let mut made = String::new();
    for item in items {
        put(&mut made, Fixed::from_object(item)?);
    }
    made.push_str(operator);
    Some(made)
}

/// The content of the normal appearance of `widget`, its width and height and quarter turns.
///
/// Its frame, then within padding, as variable text, the lines of `encoded`, wrapped where
/// multiline, or of a list, in `face` and `style`, aligned by `quadding`
/// (ISO 32000-2:2020, 12.7.4.3).
///
/// # Errors
///
/// As [`frame`], [`list_lines`] and [`text_lines`].
fn drawn(
    job: &Job<'_>,
    widget: &Object,
    (face, style, quadding): (&Face, &Style, i64),
    (encoded, multiline, listed): (&[Glyph], bool, Option<Listed<'_>>),
) -> Result<(String, [Fixed; 2], i64), PdfError> {
    let (mut out, [width, height], turns) = frame(job, widget)?;
    let padding = Fixed::from_i64(PADDING);
    let inner = [width, height].map(|side| side.minus(padding).minus(padding));
    let [inner_width, inner_height] = inner;
    out.push_str("/Tx BMC\nq\n");
    rectangle(&mut out, [padding, padding, inner_width, inner_height]);
    out.push_str("W n\n");
    let mut charge = job.objects.memory();
    let (size, lines) = if let Some(list) = listed {
        let size = if style.size == Fixed::default() {
            Fixed::from_i64(LARGEST)
        } else {
            style.size
        };
        let box_size = (inner, height);
        let lines = list_lines(job, (&mut charge, &mut out), (face, size), box_size, list)?;
        (size, lines)
    } else {
        text_lines(
            job,
            &mut charge,
            (face, style),
            (inner, height),
            (encoded, multiline),
        )?
    };
    out.push_str("BT\n");
    write_name(&mut out, &style.name);
    out.push(' ');
    put(&mut out, size);
    out.push_str("Tf\n");
    out.push_str(&style.colour);
    out.push('\n');
    for line in &lines {
        let across = line.1.times(size);
        let x = match quadding {
            1 => width
                .minus(across)
                .over(Fixed::from_i64(2))
                .unwrap_or_default(),
            2 => width.minus(padding).minus(across),
            _ => padding,
        };
        out.push_str("1 0 0 1 ");
        put(&mut out, x);
        put(&mut out, line.2);
        out.push_str("Tm ");
        write_string(&mut out, &line.0);
        out.push_str(" Tj\n");
    }
    out.push_str("ET\nQ\nEMC\n");
    Ok((out, [width, height], turns))
}

/// The normal appearance of each of `widgets`, showing `shown` as [`drawn`] does, as [`stream`]
/// makes it with `font`.
///
/// # Errors
///
/// As [`Face::encoded`] and [`drawn`].
fn drawn_all(
    job: &Job<'_>,
    widgets: &[Object],
    drawing: (&Face, &Style, i64),
    (font, (text, listed)): (Option<&Object>, Shown<'_>),
) -> Result<Vec<Object>, PdfError> {
    let (operation, mut charge) = (job.objects.operation(), job.objects.memory());
    let encoded = if listed.is_none() {
        drawing.0.encoded(job, &mut charge, text)?
    } else {
        Vec::new()
    };
    let mut made = Vec::new();
    charge.reserve(&mut made, widgets.len(), operation)?;
    for widget in widgets {
        let content = drawn(job, widget, drawing, (&encoded, text.1, listed))?;
        charge.take(
            u64::try_from(content.0.len()).unwrap_or(u64::MAX),
            operation,
        )?;
        made.push(stream(content, font, &drawing.1.name));
    }
    Ok(made)
}

/// The font named `name` in `fonts` as text in it is laid out.
///
/// Each character one of its 256 codes shows, as `ToUnicode` or its encoding gives it, with a
/// glyph and an advance (ISO 32000-2:2020, 9.6.5, 9.10.2).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for a font missing, not a dictionary, composite or Type 3; [`ErrorCode::Malformed`] for a damaged font; as loading it.
fn face(run: &mut Run<'_, '_>, fonts: &Object, name: &[u8]) -> Result<Face, PdfError> {
    let job = run.job;
    let font = data::entry(job, fonts, name)?;
    let kind = data::entry(job, font.value(), b"Subtype")?;
    let composite = matches!(kind.value(), Object::Name(subtype)
        if subtype.as_slice() == b"Type0" || subtype.as_slice() == b"Type3");
    if composite || !matches!(*font.value(), Object::Dictionary(_)) {
        return Err(job.unsupported());
    }
    text::set_font(run, (&font, Some(name)), Fixed::from_i64(1))?;
    let loaded = run
        .state
        .text
        .font
        .clone()
        .ok_or_else(|| job.unsupported())?;
    let texts = loaded.texts(run)?;
    let divisor = loaded.divisor();
    let mut charge = job.objects.memory();
    let mut codes = Vec::new();
    charge.reserve(&mut codes, 256, job.objects.operation())?;
    for byte in 0..=u8::MAX {
        job.spend(CHARACTER_WORK)?;
        let Some(code) = loaded.next(job, &[byte])? else {
            continue;
        };
        let shows = match loaded.glyph(&code) {
            // Glyph 0, .notdef, stands in for one the program lacks.
            Some((_, glyph)) => glyph.is_some_and(|found| found != 0),
            None => loaded.has_glyphs() && !loaded.lacks(&code),
        };
        let mapped = texts.text(&[byte]);
        let mut characters = mapped.chars();
        if let (Some(character), None) = (characters.next(), characters.next())
            && shows
            && code.placed
            && character != char::REPLACEMENT_CHARACTER
        {
            codes.push((
                character,
                byte,
                code.advance.over(divisor).unwrap_or_default(),
            ));
        }
    }
    codes.sort_unstable_by_key(|glyph| (glyph.0, glyph.1));
    codes.dedup_by_key(|glyph| glyph.0);
    Ok(Face {
        codes,
        extent: texts.extent(),
    })
}

/// Fonts of one named [`FALLBACK`] that a fallback face draws, in `WinAnsiEncoding`
/// (ISO 32000-2:2020, 9.6.2.2, 9.6.5).
fn fallback() -> Object {
    let named = |key: &[u8], name: &[u8]| (key.to_vec(), Object::Name(name.to_vec()));
    let font = Object::Dictionary(vec![
        named(b"Type", b"Font"),
        named(b"Subtype", b"Type1"),
        named(b"BaseFont", FALLBACK),
        named(b"Encoding", b"WinAnsiEncoding"),
    ]);
    Object::Dictionary(vec![(FALLBACK.to_vec(), font)])
}

/// The largest size from [`LARGEST`] down to [`SMALLEST`] at which `encoded`, wrapped to the
/// width of `inner`, fits its height; else the smallest (ISO 32000-2:2020, 12.7.4.3).
///
/// # Errors
///
/// As [`wrapped`].
fn fitted(job: &Job<'_>, encoded: &[Glyph], inner: [Fixed; 2]) -> Result<Fixed, PdfError> {
    let [inner_width, inner_height] = inner;
    for whole in (SMALLEST..=LARGEST).rev() {
        let size = Fixed::from_i64(whole);
        let mut charge = job.objects.memory();
        let count = wrapped(job, &mut charge, encoded, inner_width.over(size))?.len();
        if Fixed::from_i64(i64::try_from(count).unwrap_or(i64::MAX)).times(size) <= inner_height {
            return Ok(size);
        }
    }
    Ok(Fixed::from_i64(SMALLEST))
}

/// The start of the appearance of `widget`: its `MK` background and border, `BS` `W` wide; its
/// width and height, turned as `MK` `R`, and quarter turns (ISO 32000-2:2020, 12.5.4, 12.5.6.19).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a `Rect` not four numbers; as [`data::entry`].
fn frame(job: &Job<'_>, widget: &Object) -> Result<(String, [Fixed; 2], i64), PdfError> {
    let [left, bottom, right, top] =
        data::numbers::<4>(job, widget, b"Rect")?.ok_or_else(|| job.objects.malformed())?;
    let characteristics = data::entry(job, widget, b"MK")?;
    let entry = |key: &[u8]| data::entry(job, characteristics.value(), key);
    let turned = Fixed::from_object(entry(b"R")?.value()).map_or(0, Fixed::floor);
    let turns = match turned.rem_euclid(360) {
        90 => 1,
        180 => 2,
        270 => 3,
        _ => 0,
    };
    let sides = [right.minus(left), top.minus(bottom)].map(magnitude);
    let [width, height] = if turns == 1 || turns == 3 {
        let [wide, high] = sides;
        [high, wide]
    } else {
        sides
    };
    let none = Fixed::default();
    let mut out = String::new();
    if let Some(fill) = colour(entry(b"BG")?.value(), true) {
        out.push_str("q ");
        out.push_str(&fill);
        out.push(' ');
        rectangle(&mut out, [none, none, width, height]);
        out.push_str("f Q\n");
    }
    let styled = data::entry(job, widget, b"BS")?;
    let given = data::entry(job, styled.value(), b"W")?;
    let border = Fixed::from_object(given.value()).unwrap_or_else(|| Fixed::from_i64(1));
    if let Some(stroke) = colour(entry(b"BC")?.value(), false)
        && border > none
    {
        let half = border.over(Fixed::from_i64(2)).unwrap_or_default();
        out.push_str("q ");
        out.push_str(&stroke);
        out.push(' ');
        put(&mut out, border);
        out.push_str("w ");
        let inside = [width.minus(border), height.minus(border)];
        let [inside_width, inside_height] = inside;
        rectangle(&mut out, [half, half, inside_width, inside_height]);
        out.push_str("S Q\n");
    }
    Ok((out, [width, height], turns))
}

/// `codes` as a line at `baseline`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] when memory runs out, as [`Job::spend`].
fn line(
    job: &Job<'_>,
    charge: &mut Charge<'_>,
    codes: &[Glyph],
    baseline: Fixed,
) -> Result<Line, PdfError> {
    let mut bytes = Vec::new();
    charge.reserve(&mut bytes, codes.len(), job.objects.operation())?;
    bytes.extend(codes.iter().map(|glyph| glyph.1));
    Ok((bytes, advance(job, codes)?, baseline))
}

/// The lines of the list `listed` at `size` in a box `height` high and `inner` within padding.
///
/// From `TI`, or else so the first selected shows; each selected line's highlight written to `out`
/// (ISO 32000-2:2020, 12.7.5.4).
///
/// # Errors
///
/// As [`Face::encoded`].
fn list_lines(
    job: &Job<'_>,
    (charge, out): (&mut Charge<'_>, &mut String),
    (face, size): (&Face, Fixed),
    (inner, height): ([Fixed; 2], Fixed),
    (options, selected, top): Listed<'_>,
) -> Result<Vec<Line>, PdfError> {
    let [inner_width, inner_height] = inner;
    let padding = Fixed::from_i64(PADDING);
    let fit = inner_height.over(size).map_or(0, Fixed::floor).max(1);
    let visible = usize::try_from(fit).unwrap_or(usize::MAX);
    let mut first = top;
    if let Some(&chosen) = selected.first()
        && (chosen < first || chosen >= first.saturating_add(visible))
    {
        first = chosen;
    }
    let [_, ascent] = face.extent;
    let mut line_top = height.minus(padding);
    let mut lines = Vec::new();
    for (at, option) in options.iter().enumerate().skip(first) {
        if line_top <= padding {
            break;
        }
        job.spend(CHARACTER_WORK)?;
        if selected.binary_search(&at).is_ok() {
            out.push_str("q ");
            out.push_str(HIGHLIGHT);
            out.push(' ');
            rectangle(out, [padding, line_top.minus(size), inner_width, size]);
            out.push_str("f Q\n");
        }
        let codes = face.encoded(job, charge, (&option.1, false))?;
        let made = line(job, charge, &codes, line_top.minus(ascent.times(size)))?;
        charge.reserve(&mut lines, 1, job.objects.operation())?;
        lines.push(made);
        line_top = line_top.minus(size);
    }
    Ok(lines)
}

/// `value` made not negative.
fn magnitude(value: Fixed) -> Fixed {
    if value < Fixed::default() {
        Fixed::default().minus(value)
    } else {
        value
    }
}

/// The font, size and colour the default appearance `given` sets, its last `Tf` and colour
/// operator; a malformed end ends it; each token is `cost` work (ISO 32000-2:2020, 12.7.4.3).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for no `Tf`, as [`Job::spend`].
fn parsed(job: &Job<'_>, given: &[u8], cost: u64) -> Result<Style, PdfError> {
    let mut reader = Reader::new(Feeder::new(Box::new(given)), 0, job.objects.operation());
    reader.set_content();
    let (mut operands, mut font, mut colour) = (Vec::new(), None, String::new());
    while reader.skip_space().is_ok() {
        let Ok(Some(token)) = reader.next_token() else {
            break;
        };
        job.spend(cost)?;
        match token {
            Token::Integer(found) => operands.push(Operand::Number(Fixed::from_i64(found))),
            Token::Real(found) => operands.push(Operand::Number(Fixed::from_f64(found))),
            Token::Name(found) => operands.push(Operand::Name(found)),
            Token::Keyword(Keyword::Other) => {
                let word = reader.word();
                if let [Operand::Name(ref name), Operand::Number(size)] = *operands.as_slice()
                    && word == b"Tf"
                {
                    font = Some((name.clone(), size));
                }
                if let Some(made) = set_colour(word, &operands) {
                    colour = made;
                }
                operands.clear();
            }
            Token::ArrayEnd
            | Token::ArrayStart
            | Token::DictionaryEnd
            | Token::DictionaryStart
            | Token::Keyword(_)
            | Token::Reference(_)
            | Token::String(_) => operands.clear(),
        }
        if operands.len() > 4 {
            drop(operands.remove(0));
        }
    }
    let (name, size) = font.ok_or_else(|| job.unsupported())?;
    Ok(Style { colour, name, size })
}

/// Appends `number` and a space, rounded to 4 decimals.
fn put(out: &mut String, number: Fixed) {
    out.push_str(&decimal(units(number)));
    out.push(' ');
}

/// Appends the rectangle `x y width height` and `re`.
fn rectangle(out: &mut String, corner_and_size: [Fixed; 4]) {
    for value in corner_and_size {
        put(out, value);
    }
    out.push_str("re ");
}

/// The colour operator `word` of the numbers that end `operands`: `g`, `rg` or `k`, written;
/// none for another.
fn set_colour(word: &[u8], operands: &[Operand]) -> Option<String> {
    let count = match word {
        b"g" => 1,
        b"rg" => 3,
        b"k" => 4,
        _ => return None,
    };
    let given = operands.get(operands.len().checked_sub(count)?..)?;
    let mut made = String::new();
    for operand in given {
        let Operand::Number(value) = *operand else {
            return None;
        };
        put(&mut made, value);
    }
    made.push_str(&String::from_utf8_lossy(word));
    Some(made)
}

/// A form `XObject` of the content, size and quarter turns `drawn`, its font `font` named `name`;
/// without `Resources` where there is none (ISO 32000-2:2020, 8.10.2, 12.5.5).
fn stream(
    (content, size, turns): (String, [Fixed; 2], i64),
    font: Option<&Object>,
    name: &[u8],
) -> Object {
    let none = Object::Integer(0);
    let [width, height] = size.map(|side| number(units(side)));
    let mut entries = vec![
        (b"Type".to_vec(), Object::Name(b"XObject".to_vec())),
        (b"Subtype".to_vec(), Object::Name(b"Form".to_vec())),
        (
            b"BBox".to_vec(),
            Object::Array(vec![none.clone(), none.clone(), width, height]),
        ),
    ];
    if let Some(given) = font {
        entries.push((
            b"Resources".to_vec(),
            Object::Dictionary(vec![(
                b"Font".to_vec(),
                Object::Dictionary(vec![(name.to_vec(), given.clone())]),
            )]),
        ));
    }
    let terms: Option<[i64; 4]> = match turns {
        1 => Some([0, 1, -1, 0]),
        2 => Some([-1, 0, 0, -1]),
        3 => Some([0, -1, 1, 0]),
        _ => None,
    };
    if let Some(found) = terms {
        let mut matrix: Vec<Object> = found.into_iter().map(Object::Integer).collect();
        matrix.extend([none.clone(), none]);
        entries.push((b"Matrix".to_vec(), Object::Array(matrix)));
    }
    Object::Stream(entries, Box::new(Data::Bytes(content.into_bytes().into())))
}

/// The size `style` gives, fitted to `inner` where 0, and the lines of `encoded`.
///
/// In a box `height` high and `inner` within padding: wrapped from the top where `multiline`, else
/// one centred (ISO 32000-2:2020, 12.7.4.3, 12.7.5.3).
///
/// # Errors
///
/// As [`wrapped`].
fn text_lines(
    job: &Job<'_>,
    charge: &mut Charge<'_>,
    (face, style): (&Face, &Style),
    (inner, height): ([Fixed; 2], Fixed),
    (encoded, multiline): (&[Glyph], bool),
) -> Result<(Fixed, Vec<Line>), PdfError> {
    let [inner_width, inner_height] = inner;
    let none = Fixed::default();
    let span = face.span();
    let size = if style.size != none {
        style.size
    } else if multiline {
        fitted(job, encoded, inner)?
    } else {
        let across = advance(job, encoded)?;
        let tall = inner_height.over(span).unwrap_or_default();
        inner_width.over(across).map_or(tall, |wide| wide.min(tall))
    };
    let breaks = if multiline {
        wrapped(job, charge, encoded, inner_width.over(size))?
    } else {
        vec![(0, encoded.len())]
    };
    let [descent, ascent] = face.extent;
    let padding = Fixed::from_i64(PADDING);
    let mut baseline = if multiline {
        height.minus(padding).minus(ascent.times(size))
    } else {
        let room = height.minus(span.times(size));
        room.over(Fixed::from_i64(2))
            .unwrap_or_default()
            .minus(descent.times(size))
    };
    let lowest = none.minus(size);
    let mut lines = Vec::new();
    for (from, to) in breaks {
        if baseline < lowest {
            break;
        }
        let codes = encoded.get(from..to).unwrap_or_default();
        let made = line(job, charge, codes, baseline)?;
        charge.reserve(&mut lines, 1, job.objects.operation())?;
        lines.push(made);
        baseline = baseline.minus(size);
    }
    Ok((size, lines))
}

/// `number` in fixed-point units of a point, rounded to 4 decimals.
fn units(number: Fixed) -> i128 {
    let ten_thousandths = quotient(
        i128::from(number.bits()).saturating_mul(10_000),
        1_i128 << 32_u32,
    );
    ten_thousandths
        .unwrap_or_default()
        .saturating_mul(100_000_000)
}

/// The lines `glyphs` break into within `limit` at size 1, each the range of its codes.
///
/// At line feeds, else at the last space that fits, which is left out, else between characters
/// (ISO 32000-2:2020, 12.7.5.3).
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`] when memory runs out, as [`Job::spend`].
fn wrapped(
    job: &Job<'_>,
    charge: &mut Charge<'_>,
    glyphs: &[Glyph],
    limit: Option<Fixed>,
) -> Result<Vec<(usize, usize)>, PdfError> {
    let mut lines = Vec::new();
    let (mut start, mut at, mut width) = (0_usize, 0_usize, Fixed::default());
    // The last space on the line, and the width through it.
    let mut space: Option<(usize, Fixed)> = None;
    while let Some(&(character, _, across)) = glyphs.get(at) {
        job.spend(CHARACTER_WORK)?;
        let next = at.saturating_add(1);
        if character == '\n' {
            charge.reserve(&mut lines, 1, job.objects.operation())?;
            lines.push((start, at));
            (start, at, width, space) = (next, next, Fixed::default(), None);
            continue;
        }
        if limit.is_some_and(|most| width.plus(across) > most) && at > start {
            charge.reserve(&mut lines, 1, job.objects.operation())?;
            if let Some((place, through)) = space.take() {
                lines.push((start, place));
                start = place.saturating_add(1);
                width = width.minus(through);
            } else {
                lines.push((start, at));
                (start, width) = (at, Fixed::default());
            }
            continue;
        }
        width = width.plus(across);
        if character == ' ' {
            space = Some((at, width));
        }
        at = next;
    }
    charge.reserve(&mut lines, 1, job.objects.operation())?;
    lines.push((start, glyphs.len()));
    Ok(lines)
}
