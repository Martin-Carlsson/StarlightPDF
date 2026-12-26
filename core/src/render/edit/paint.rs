//! Colors set again as they were, in a copy of a form also those its caller set
//! (ISO 32000-2:2020, 8.6, 8.7, 8.10.1).

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use core::ptr;

use crate::PdfError;
use crate::objects::ObjectId;
use crate::overlay::{Dictionary, Object};
use crate::render::characters::real;
use crate::render::data::{self, Category, Resolved, Scope};
use crate::render::edit::walk::{ADDED, Context, DEFLATE_WORK, Frame, PREFIX, extended};
use crate::render::fixed::Fixed;
use crate::render::geometry::Matrix;
use crate::render::interpret::paint::color;
use crate::render::interpret::{self, Run};
use crate::render::job::{self, Job};
use crate::render::rewrite::content::Edit;
use crate::render::rewrite::copy::{self, fresh};
use crate::store::Held;

/// The most color spaces within another: a pattern's, indexed, of a tint.
const DEPTH: u8 = 4;

/// The graphics state parameters a pattern begins with (8.4.5, 8.7.3.1, 11.6.7), each beside what
/// stands in for it and the operator that sets it, empty where nothing does.
const PARAMETERS: [(&[u8], &[u8], &[u8]); 18] = [
    (b"AIS", b"", b""),
    (b"BG2", b"BG", b""),
    (b"D", b"", b"d"),
    (b"FL", b"", b"i"),
    (b"Font", b"", b"Tf"),
    (b"HT", b"", b""),
    (b"LC", b"", b"J"),
    (b"LJ", b"", b"j"),
    (b"LW", b"", b"w"),
    (b"ML", b"", b"M"),
    (b"OP", b"", b""),
    (b"OPM", b"", b""),
    (b"RI", b"", b"ri"),
    (b"SA", b"", b""),
    (b"TK", b"", b""),
    (b"TR2", b"TR", b""),
    (b"UCR2", b"UCR", b""),
    (b"op", b"OP", b""),
];

/// The text state parameters only operators set (9.3).
const TEXT: [&[u8]; 6] = [b"TL", b"Tc", b"Tr", b"Ts", b"Tw", b"Tz"];

/// About the bytes a value kept takes beside what it holds: a parameter, or a color operator and
/// what the renderer reads of it.
const VALUE: u64 = 0x200;

/// How a stream begins, which the patterns it selects build on (8.7.2, 8.7.3.1).
pub(super) struct Begun {
    /// From its space to the page's.
    pub base: Matrix,
    /// The colors, to fill and to stroke.
    pub paints: [Paint; 2],
    /// Its resources.
    pub scope: Rc<Scope>,
    /// The parameters set.
    pub state: Rc<Parameters>,
}

/// What set a color.
#[derive(Clone)]
pub(super) struct Paint {
    /// The operator that set it; none where `space` does.
    color: Option<Rc<Set>>,
    /// The operator that set its space.
    space: Rc<Set>,
}

impl Paint {
    /// The colors a page begins with (8.4.1), held beside `held`.
    ///
    /// # Errors
    ///
    /// As [`Set::new`].
    pub(super) fn initial(job: &Job<'_>, held: &Held) -> Result<[Self; 2], PdfError> {
        let zero = |name| -> Result<Self, PdfError> {
            let set = Set::new(job, held, None, (name, &[Object::Integer(0)]))?;
            Ok(Self {
                color: None,
                space: Rc::new(set),
            })
        };
        Ok([zero(b"g")?, zero(b"G")?])
    }

    /// Whether it is what a page begins with.
    fn is_initial(&self) -> bool {
        self.color.is_none() && self.space.begun.is_none()
    }
}

/// A parameter set.
pub(super) struct Parameter {
    /// What holds it.
    _held: Held,
    /// Its value.
    value: Resolved,
}

/// The parameters of the graphics and text state set since the page began, by key or operator.
pub(super) type Parameters = BTreeMap<&'static [u8], Rc<Parameter>>;

/// A color operator.
pub(super) struct Set {
    /// What holds it.
    _held: Held,
    /// The stream it is in, its names and place; none for the initial color, the same in any.
    begun: Option<Rc<Begun>>,
    /// The operator.
    name: Vec<u8>,
    /// Its operands.
    operands: Vec<Object>,
}

impl Set {
    /// `name` of `operands` in the stream `begun`, held beside `held`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out.
    fn new(
        job: &Job<'_>,
        held: &Held,
        begun: Option<Rc<Begun>>,
        (name, operands): (&[u8], &[Object]),
    ) -> Result<Self, PdfError> {
        let bytes = operands
            .iter()
            .map(|own| own.held().saturating_add(data::wide(size_of::<Object>())))
            .fold(VALUE, u64::saturating_add);
        Ok(Self {
            _held: held.hold(bytes, job.objects.operation())?,
            begun,
            name: name.to_vec(),
            operands: operands.to_vec(),
        })
    }

    /// Writes it, white space after.
    fn write(&self, out: &mut String) {
        written(out, &self.operands, &self.name);
    }
}

/// The operators that set `paint` in the stream of `frame`, which gets the resources they name.
///
/// # Errors
///
/// As [`carried`].
fn again(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    paint: &Paint,
) -> Result<String, PdfError> {
    let mut text = String::new();
    for set in [Some(&paint.space), paint.color.as_ref()]
        .into_iter()
        .flatten()
    {
        match set.begun.as_ref() {
            Some(begun) if !Rc::ptr_eq(begun, &frame.begun) => {
                let known = frame.carried.iter().find(|entry| Rc::ptr_eq(&entry.0, set));
                if let Some(found) = known {
                    text.push_str(&found.1);
                } else {
                    let made = carried(run, cx, frame, (set, begun))?;
                    text.push_str(&made);
                    frame.carried.push((Rc::clone(set), made));
                }
            }
            Some(_) | None => set.write(&mut text),
        }
    }
    Ok(text)
}

/// What `set`, of the stream `begun`, is in that of `frame`.
///
/// # Errors
///
/// As [`space`], [`pattern`] and [`named`].
fn carried(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    (set, begun): (&Set, &Rc<Begun>),
) -> Result<String, PdfError> {
    let job = run.job;
    let (name, operands) = (set.name.as_slice(), set.operands.as_slice());
    let scopes = (&*begun.scope, &*Rc::clone(&frame.begun.scope));
    let key = operands.last().and_then(data::name);
    let mut text = String::new();
    match (name, key) {
        (b"cs" | b"CS", Some(given)) => {
            let direct = matches!(
                given,
                b"DeviceCMYK" | b"DeviceGray" | b"DeviceRGB" | b"Pattern"
            );
            let value = if direct {
                Object::Name(given.to_vec())
            } else {
                stored(job, &begun.scope, (Category::ColorSpace, given))?
            };
            match space(job, &value, scopes, 0)? {
                None if direct => set.write(&mut text),
                found => {
                    let own = found.unwrap_or(value);
                    let made = named(run, frame, (Category::ColorSpace, b"ColorSpace"), own)?;
                    written(&mut text, &[made], name);
                }
            }
        }
        (b"g" | b"G" | b"k" | b"K" | b"rg" | b"RG", _) => {
            let device: &[u8] = match operands.len() {
                1 => b"DeviceGray",
                3 => b"DeviceRGB",
                _ => b"DeviceCMYK",
            };
            let Some(own) = space(job, &Object::Name(device.to_vec()), scopes, 0)? else {
                set.write(&mut text);
                return Ok(text);
            };
            let (selects, sets): (&[u8], &[u8]) =
                if name.first().is_some_and(u8::is_ascii_uppercase) {
                    (b"CS", b"SCN")
                } else {
                    (b"cs", b"scn")
                };
            let made = named(run, frame, (Category::ColorSpace, b"ColorSpace"), own)?;
            written(&mut text, &[made], selects);
            written(&mut text, operands, sets);
        }
        (_, Some(given)) => {
            let own = pattern(run, cx, frame, (begun, given))?;
            let made = named(run, frame, (Category::Pattern, b"Pattern"), own)?;
            let mut all = operands.to_vec();
            if let Some(last) = all.last_mut() {
                *last = made;
            }
            written(&mut text, &all, name);
        }
        _ => set.write(&mut text),
    }
    Ok(text)
}

/// What of the parameters `from` began with `to` did not: those of a graphics state parameter
/// dictionary, and the operators that set the others.
///
/// # Errors
///
/// As [`Job::spend`].
fn changed(job: &Job<'_>, from: &Begun, to: &Begun) -> Result<(Dictionary, String), PdfError> {
    let mut state = Vec::new();
    let mut text = String::new();
    for name in PARAMETERS.iter().map(|entry| entry.0).chain(TEXT) {
        let (first, now) = (from.state.get(name), to.state.get(name));
        if first.map(Rc::as_ptr) == now.map(Rc::as_ptr) {
            continue;
        }
        let Some(set) = first
            .map(|one| one.value.value().clone())
            .or_else(|| default(name))
        else {
            continue;
        };
        if TEXT.contains(&name) {
            written(&mut text, &[set], name);
        } else {
            job.spend(data::size(&set))?;
            state.push((name.to_vec(), set));
        }
    }
    Ok((state, text))
}

/// Follows the color operator `name` of `operands` in `frame`, held beside `held`, where the
/// renderer does (8.6.8).
///
/// # Errors
///
/// As [`color`] and [`Set::new`].
pub(super) fn colored(
    run: &mut Run<'_, '_>,
    held: &Held,
    frame: &mut Frame,
    (name, operands): (&[u8], &[Object]),
) -> Result<(), PdfError> {
    let job = run.job;
    let done = color(run, name, operands);
    let spacing = matches!(name, b"cs" | b"CS");
    // A space that fails is lost, which its operator does again.
    if done.is_err() && !spacing {
        return done;
    }
    let [ref mut fill, ref mut stroke] = frame.paints;
    let slot = if name.first().is_some_and(u8::is_ascii_uppercase) {
        stroke
    } else {
        fill
    };
    let begun = Some(Rc::clone(&frame.begun));
    let set = Rc::new(Set::new(job, held, begun.clone(), (name, operands))?);
    if matches!(name, b"sc" | b"SC" | b"scn" | b"SCN") {
        // The initial space is of the stream that first sets a color in it (8.6.5.6).
        if slot.space.begun.is_none() {
            let given = (slot.space.name.as_slice(), slot.space.operands.as_slice());
            slot.space = Rc::new(Set::new(job, held, begun, given)?);
        }
        slot.color = Some(set);
    } else {
        *slot = Paint {
            color: None,
            space: set,
        };
    }
    done
}

/// The value the graphics or text state parameter `key` begins with; none where that is the
/// device's or none (8.4.1, 9.3.1).
fn default(key: &[u8]) -> Option<Object> {
    Some(match key {
        b"AIS" | b"OP" | b"SA" | b"op" => Object::Boolean(false),
        b"BG2" | b"HT" | b"TR2" | b"UCR2" => Object::Name(b"Default".to_vec()),
        b"D" => Object::Array(vec![Object::Array(Vec::new()), Object::Integer(0)]),
        b"LW" => Object::Integer(1),
        b"ML" => Object::Integer(10),
        b"RI" => Object::Name(b"RelativeColorimetric".to_vec()),
        b"TK" => Object::Boolean(true),
        b"Tz" => Object::Integer(100),
        b"Font" => return None,
        _ => Object::Integer(0),
    })
}

/// Whether the operator `name`, in a text object where `within`, sets parameters of the graphics or
/// text state.
pub(super) fn is_stating(name: &[u8], within: bool) -> bool {
    (within && matches!(name, b"TD" | b"\""))
        || name == b"gs"
        || TEXT.contains(&name)
        || PARAMETERS.iter().any(|entry| entry.2 == name)
}

/// Whether `mode` strokes text alone (9.3.6).
pub(super) const fn is_stroked(mode: u8) -> bool {
    matches!(mode, 1 | 5)
}

/// `own` as a resource of the stream of `frame` under a new name, which is given; where null, one
/// nothing has.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, else as [`fresh`] and [`Job::spend`].
fn named(
    run: &Run<'_, '_>,
    frame: &mut Frame,
    (category, key): (Category, &'static [u8]),
    own: Object,
) -> Result<Object, PdfError> {
    let job = run.job;
    let name = fresh(run, PREFIX, &mut frame.named, category)?;
    if !matches!(own, Object::Null) {
        job.spend(data::size(&own))?;
        let bytes = own.held().saturating_add(ADDED);
        frame.held.take(bytes, job.objects.operation())?;
        frame.added.push((key, name.clone(), own));
    }
    Ok(Object::Name(name))
}

/// The pattern `key` of the stream `begun` as one that paints the same where that of `frame` selects
/// it: a pattern's space and state are those its stream begins with (8.7.2, 8.7.3.1, 8.7.4).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) where the stream of `frame` has no area, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) where they nest too deep, else as [`Stage::add`](crate::render::rewrite::stage::Stage::add) and [`tiled`].
fn pattern(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &Frame,
    (begun, key): (&Rc<Begun>, &[u8]),
) -> Result<Object, PdfError> {
    let job = run.job;
    let Some(found) = data::named(job, &begun.scope, Category::Pattern, key)? else {
        return Ok(Object::Null);
    };
    if run.depth >= job::NESTING {
        return Err(job.limit());
    }
    job.spend(job::NESTING_WORK.saturating_add(data::size(found.value())))?;
    let here = &frame.begun;
    let placed = data::matrix(job, found.value(), b"Matrix")?.then(&begun.base);
    let mut value = found.value().clone();
    let moved = begun.base.terms != here.base.terms;
    if moved {
        let back = here.base.inverse().ok_or_else(|| job.unsupported())?;
        let terms = placed
            .then(&back)
            .terms
            .map(|term| Object::Real(real(term)));
        value.set(b"Matrix", Some(Object::Array(terms.to_vec())));
    }
    let (mut state, text) = changed(job, begun, here)?;
    let kind = data::entry(job, found.value(), b"PatternType")?;
    if matches!(*kind.value(), Object::Integer(2)) {
        if !state.is_empty() {
            let given = data::entry(job, found.value(), b"ExtGState")?;
            let mut entries = data::pairs(given.value()).cloned().unwrap_or_default();
            let stands = |entry: &(Vec<u8>, Object), name: &[u8]| {
                let known = PARAMETERS.iter().find(|other| other.0 == name);
                entry.0 == name || known.is_some_and(|other| entry.0 == other.1)
            };
            state.retain(|entry| !entries.iter().any(|other| stands(other, &entry.0)));
            entries.append(&mut state);
            value.set(b"ExtGState", Some(Object::Dictionary(entries)));
        }
        return Ok(Object::Reference(cx.stage.add(job, value)?));
    }
    tiled(run, cx, begun, (found.id(), value, placed), (state, text))
}

/// The operators that set the color of text in `mode` of `frame` again.
///
/// # Errors
///
/// As [`again`].
pub(super) fn restored(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    mode: u8,
) -> Result<String, PdfError> {
    let [ref fill, ref stroke] = frame.paints;
    let paint = if is_stroked(mode) { stroke } else { fill }.clone();
    again(run, cx, frame, &paint)
}

/// What stands for the color space `value` of the resources `from` in the resources `to`, `depth`
/// deep in another; none where it does itself. A device space is what resources make it (8.6.5.6).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) where `to` alone makes one another, which no name undoes; [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for one too deep, else as [`data::space`].
fn space(
    job: &Job<'_>,
    value: &Object,
    (from, to): (&Scope, &Scope),
    depth: u8,
) -> Result<Option<Object>, PdfError> {
    if ptr::eq(from, to) {
        return Ok(None);
    }
    if depth > DEPTH {
        return Err(job.objects.malformed());
    }
    let found = data::space(job, value)?;
    let items = data::items(found.value()).unwrap_or_default();
    let first = items
        .first()
        .map(|item| data::resolve(job, item))
        .transpose()?;
    let family = first
        .as_ref()
        .map_or_else(|| found.value(), Resolved::value);
    let (key, within): (&[u8], usize) = match data::name(family) {
        Some(b"DeviceCMYK") => (b"DefaultCMYK", 0),
        Some(b"DeviceGray") => (b"DefaultGray", 0),
        Some(b"DeviceRGB") => (b"DefaultRGB", 0),
        Some(b"Indexed" | b"Pattern") => (b"", 1),
        Some(b"DeviceN" | b"Separation") => (b"", 2),
        _ => return Ok(None),
    };
    if within == 0 {
        let given = |scope| stored(job, scope, (Category::ColorSpace, key));
        return match (given(from)?, given(to)?) {
            (Object::Null, Object::Null) => Ok(None),
            (Object::Null, _) => Err(job.unsupported()),
            (own, _) => Ok(Some(own)),
        };
    }
    let Some(base) = items.get(within) else {
        return Ok(None);
    };
    let Some(other) = space(job, base, (from, to), depth.saturating_add(1))? else {
        return Ok(None);
    };
    let mut made = items.to_vec();
    if let Some(slot) = made.get_mut(within) {
        *slot = other;
    }
    Ok(Some(Object::Array(made)))
}

/// Follows the operator `name` of `operands`, which sets parameters of the graphics or text state,
/// in `frame` (8.4.4, 8.4.5, 9.3.1).
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out, else as [`data::named`] and [`data::made`].
pub(super) fn stated(
    run: &Run<'_, '_>,
    cx: &mut Context<'_>,
    frame: &mut Frame,
    (name, operands): (&[u8], &[Object]),
) -> Result<(), PdfError> {
    let job = run.job;
    let mut set: Vec<(&'static [u8], Object)> = Vec::new();
    match name {
        b"gs" => {
            let key = interpret::name_operand(job, operands, 0)?;
            let Some(found) = data::named(job, &run.scope, Category::ExtGState, key)? else {
                return Ok(());
            };
            for (own, other, _) in PARAMETERS {
                job.spend(data::pairs(found.value()).map_or(0, |all| data::wide(all.len())))?;
                let mut value = data::stored(found.value(), own);
                if matches!(*value, Object::Null) && !other.is_empty() {
                    value = data::stored(found.value(), other);
                }
                if !matches!(*value, Object::Null) {
                    job.spend(data::size(value))?;
                    set.push((own, value.clone()));
                }
            }
        }
        b"\"" => {
            for (own, value) in [b"Tw", b"Tc"].into_iter().zip(operands) {
                set.push((own, value.clone()));
            }
        }
        b"d" => set.push((b"D", Object::Array(operands.to_vec()))),
        b"TD" => {
            let [_, down] = interpret::numbers(job, operands)?;
            let leading = Fixed::default().minus(down);
            set.push((b"TL", Object::Real(real(leading))));
        }
        b"Tf" => {
            let key = interpret::name_operand(job, operands, 0)?;
            let given = stored(job, &run.scope, (Category::Font, key))?;
            let font = if matches!(given, Object::Dictionary(_)) {
                Object::Reference(cx.indirect(job, &given)?)
            } else {
                given
            };
            let size = operands.last().cloned().unwrap_or(Object::Null);
            set.push((b"Font", Object::Array(vec![font, size])));
        }
        _ => {
            let graphics = PARAMETERS.iter().find(|entry| entry.2 == name);
            let own = graphics.map(|entry| entry.0);
            let text = || TEXT.into_iter().find(|entry| *entry == name);
            let value = operands.first().cloned();
            set.extend(own.or_else(text).zip(value));
        }
    }
    let state = Rc::make_mut(&mut frame.state);
    for (key, value) in set {
        job.spend(1)?;
        let bytes = value.held().saturating_add(VALUE);
        let made = Parameter {
            _held: cx.held.hold(bytes, job.objects.operation())?,
            value: data::made(job, value, None)?,
        };
        let _old: Option<Rc<Parameter>> = state.insert(key, Rc::new(made));
    }
    Ok(())
}

/// The resource `key` of `category` of `scope` as stored; null where missing.
///
/// # Errors
///
/// As [`data::listed`] and [`Job::spend`].
fn stored(
    job: &Job<'_>,
    scope: &Scope,
    (category, key): (Category, &[u8]),
) -> Result<Object, PdfError> {
    let listed = data::listed(job, scope, category)?;
    let count = data::pairs(listed.value()).map_or(0, |all| data::wide(all.len()));
    let value = data::stored(listed.value(), key);
    job.spend(count.saturating_add(data::size(value)))?;
    Ok(value.clone())
}

/// The copy of the tiling pattern `value`, once `id`, of the stream `begun` and mapped to the page
/// by `base`, that first sets the parameters `state` and `text` tell and its colors.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for one without resources that needs some or whose stream began with a pattern, [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for no stream, else as [`copy::form`].
fn tiled(
    run: &mut Run<'_, '_>,
    cx: &mut Context<'_>,
    begun: &Begun,
    (id, value, base): (Option<ObjectId>, Object, Matrix),
    (state, text): (Dictionary, String),
) -> Result<Object, PdfError> {
    let job = run.job;
    if !matches!(value, Object::Stream(..)) {
        return Err(job.objects.malformed());
    }
    let resources = data::entry(job, &value, b"Resources")?;
    // Without its own, it draws with those of what it paints, which a copy without does too.
    let listed = Some(&resources).filter(|given| !matches!(*given.value(), Object::Null));
    let paint = data::entry(job, &value, b"PaintType")?;
    let colored = matches!(*paint.value(), Object::Integer(1));
    let copied = data::made(job, value, id)?;
    let made = interpret::enter(run, (Matrix::identity(), listed), (None, 1), |inside| {
        let tile = Rc::new(Begun {
            base,
            paints: begun.paints.clone(),
            scope: Rc::clone(&inside.scope),
            state: Rc::clone(&begun.state),
        });
        let mut inner = Frame::new(job, cx.held, (None, tile))?;
        let mut prefix = String::new();
        if !state.is_empty() {
            let own = Object::Dictionary(state);
            let name = named(inside, &mut inner, (Category::ExtGState, b"ExtGState"), own)?;
            written(&mut prefix, &[name], b"gs");
        }
        prefix.push_str(&text);
        if colored {
            for one in &begun.paints {
                // Inside, it would begin anew with each tile.
                let set = one.color.as_ref().and_then(|own| own.operands.last());
                if set.and_then(data::name).is_some() {
                    return Err(job.unsupported());
                }
                prefix.push_str(&again(inside, cx, &mut inner, one)?);
            }
        }
        let plain = !colored || begun.paints.iter().all(Paint::is_initial);
        if listed.is_none() && !(plain && inner.added.is_empty()) {
            return Err(job.unsupported());
        }
        job.spend(data::wide(prefix.len()))?;
        let edit = Edit {
            from: 0,
            text: prefix,
            to: 0,
        };
        let before = job.work.get();
        let made = copy::form(inside, cx.stage, (&copied, &[edit]), |within| {
            listed.map_or(Ok(Object::Null), |given| {
                extended(within.job, given.value(), &inner.added)
            })
        })?;
        // At least a unit a byte decoded, which is then compressed.
        let decoded = before.saturating_sub(job.work.get());
        job.spend(decoded.saturating_mul(DEFLATE_WORK))?;
        Ok(made)
    })?;
    Ok(Object::Reference(made))
}

/// Writes `operands` and `name`, white space after each.
fn written(out: &mut String, operands: &[Object], name: &[u8]) {
    for operand in operands {
        operand.syntax(out);
        out.push(' ');
    }
    if let [only] = *name {
        out.push(char::from(only));
    } else {
        out.push_str(&String::from_utf8_lossy(name));
    }
    out.push(' ');
}
