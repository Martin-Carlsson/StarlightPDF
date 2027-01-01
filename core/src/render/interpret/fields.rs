//! Values of form fields whose widgets have no appearance (ISO 32000-2:2020, 12.7.4.3).

use alloc::rc::Rc;

use crate::forms::{self, FieldKind};
use crate::limits::Charge;
use crate::overlay::Object;
use crate::render::data::{self, Resolved};
use crate::render::fill::{self, Scopes};
use crate::render::fixed::Fixed;
use crate::render::interpret::Run;
use crate::render::job::Job;
use crate::{ErrorCode, PdfError};

/// The warning of a value a fallback face draws.
const FALLBACK: &str = "a field's default appearance names a font its form lacks";

/// The warning of a value not drawn.
const LEFT_OUT: &str = "a field without an appearance has a value that cannot be drawn";

/// `Password`.
const PASSWORD: i64 = 0x2000;

/// The form's dictionary, null without one; none where it is damaged.
type Form = Option<Resolved>;

/// What a pass keeps for its fields.
#[derive(Default)]
pub(crate) struct Kept {
    /// The form, once read.
    form: Option<Form>,
    /// Its fonts.
    scopes: Scopes,
}

/// A field with a value.
struct Valued<'doc> {
    /// What its value takes of the memory budget.
    charge: Charge<'doc>,
    /// It and its ancestors.
    field: forms::Resolved<'doc>,
    /// Its flags.
    flags: i64,
    /// The form's dictionary.
    form: Resolved,
    /// Its kind.
    kind: FieldKind,
    /// Its object's number, where indirect.
    number: Option<u32>,
    /// Whether its value cannot be read, is of the wrong type or is a password.
    unshown: bool,
    /// Its value, empty where it cannot be read or is of the wrong type.
    value: String,
}

/// A normal appearance of the value of the field of `widget`, which has none, without `Resources`:
/// `run` is left with them. The form and its fonts are `kept`.
///
/// None without a value to draw or where the field or form is damaged, and, with one warning per
/// field, where the value cannot be drawn (ISO 32000-2:2020, 12.5.5, 12.7.4.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] under strict for a warning, else those of reading and laying out: [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn appearance(
    run: &mut Run<'_, '_>,
    widget: &Resolved,
    kept: &mut Kept,
) -> Result<Option<Resolved>, PdfError> {
    let job = run.job;
    let found = valued(job, widget, &mut kept.form);
    let Some(field) = readable(job, found)?.flatten() else {
        return Ok(None);
    };
    let number = field.number;
    let xfa = data::entry(job, field.form.value(), b"XFA");
    let Some(listed) = readable(job, xfa)? else {
        return Ok(None);
    };
    let clause = if !matches!(*listed.value(), Object::Null) {
        "12.7.9"
    } else if matches!(field.kind, FieldKind::Checkbox | FieldKind::Radio) {
        "12.7.5.2"
    } else if field.unshown && field.kind != FieldKind::Text {
        "12.7.5.4"
    } else if field.unshown || forms::is_special(field.kind, field.flags) {
        "12.7.5.3"
    } else if rectangle(job, widget.value())?.is_none() {
        "12.5.5"
    } else {
        let made = drawn(run, &mut kept.scopes, widget.value(), field);
        if let Some((stream, lacking)) = readable(job, made)? {
            if lacking {
                job.warn_in("12.7.4.3", FALLBACK, number)?;
            }
            return Ok(Some(stream));
        }
        "12.7.4.3"
    };
    job.warn_in(clause, LEFT_OUT, number)?;
    Ok(None)
}

/// A normal appearance of `widget` of the text or choice field `valued`, as [`fill::appearance`]
/// makes it with `scopes`, counted while alive, and whether a fallback face draws it.
///
/// # Errors
///
/// As [`fill::appearance`]: [`ErrorCode::Unsupported`] or [`ErrorCode::Malformed`] where it cannot be drawn, [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn drawn(
    run: &mut Run<'_, '_>,
    scopes: &mut Scopes,
    widget: &Object,
    mut valued: Valued<'_>,
) -> Result<(Resolved, bool), PdfError> {
    let (job, objects) = (run.job, run.job.objects);
    let (field, form) = (&valued.field, valued.form.value());
    let (kind, flags) = (valued.kind, valued.flags);
    let read = |owner: &Object, key: &[u8]| looked(job, owner, key);
    let (mut listed, mut selected) = (Vec::new(), Vec::new());
    if kind != FieldKind::Text {
        let length = data::wide(valued.value.len());
        job.spend(length)?;
        // Its lines as text strings.
        valued
            .charge
            .take(length.saturating_mul(4), objects.operation())?;
        let choices = read(field.dictionary(), b"Opt")?;
        let from = (objects, &*job.overlay);
        (_, listed, selected) = forms::picked(
            from,
            (&mut valued.charge, true),
            (&choices, flags, true),
            &valued.value,
        )?;
    }
    let (top, given, fonts) = field.style(&read, form, objects.operation())?;
    let quadding = field.quadding(&read, form)?;
    let shown = forms::shown((kind, flags), &valued.value, (&listed, &selected, top));
    let drawing = (given.as_slice(), &*fonts, quadding);
    let (made, lacking) = fill::appearance(run, scopes, drawing, widget, shown)?;
    let size = made.held();
    let stream = data::made(job, made, None)?;
    job.lend(&stream.shared(), size)?;
    Ok((stream, lacking))
}

/// The value of `key` of `owner`, resolved and counted while alive; null when missing.
///
/// # Errors
///
/// As [`data::entry`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn looked(job: &Job<'_>, owner: &Object, key: &[u8]) -> Result<Rc<Object>, PdfError> {
    data::entry(job, owner, key).map(|found| found.shared())
}

/// Whether the pass is a band that the `Rect` of `widget`, not turned upright, does not reach: what
/// is wrong with its value was told in the pass that measures.
///
/// # Errors
///
/// As [`data::numbers`], but none for a damaged `Rect`: [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn passed(run: &Run<'_, '_>, widget: &Object) -> Result<bool, PdfError> {
    let job = run.job;
    if job.planes.measuring() {
        return Ok(false);
    }
    Ok(rectangle(job, widget)?.is_some_and(|found| {
        let reached = job.device.bounds(found);
        reached.intersect(run.surface.area()).is_empty()
    }))
}

/// What `read` gives; none where what it read is damaged or cannot be drawn.
///
/// # Errors
///
/// `read`'s, but [`ErrorCode::Malformed`] only of a warning under strict, and neither [`ErrorCode::Unsupported`] nor [`ErrorCode::LimitExceeded`] for references that do not end.
fn readable<T>(job: &Job<'_>, read: Result<T, PdfError>) -> Result<Option<T>, PdfError> {
    match read {
        Err(error)
            if !job.refused.get()
                && (error.is_unended()
                    || matches!(error.code(), ErrorCode::Malformed | ErrorCode::Unsupported)) =>
        {
            Ok(None)
        }
        other => other.map(Some),
    }
}

/// The `Rect` of `widget`; none where missing or damaged (ISO 32000-2:2020, 12.5.2).
///
/// # Errors
///
/// As [`passed`].
fn rectangle(job: &Job<'_>, widget: &Object) -> Result<Option<[Fixed; 4]>, PdfError> {
    readable(job, data::numbers(job, widget, b"Rect")).map(Option::flatten)
}

/// Whether `given` is null, an empty array or a value of a text or choice field of `kind`; true for
/// other kinds (ISO 32000-2:2020, 12.7.5.3, 12.7.5.4).
///
/// # Errors
///
/// As [`data::resolve`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn typed(job: &Job<'_>, kind: FieldKind, given: &Object) -> Result<bool, PdfError> {
    if !matches!(
        kind,
        FieldKind::Text | FieldKind::Dropdown | FieldKind::List
    ) {
        return Ok(true);
    }
    Ok(match *given {
        Object::Null | Object::String(_) => true,
        Object::Stream(..) => kind == FieldKind::Text,
        Object::Array(ref items) if kind == FieldKind::Text => items.is_empty(),
        Object::Array(ref items) => {
            for item in items {
                if !matches!(*data::resolve(job, item)?.value(), Object::String(_)) {
                    return Ok(false);
                }
            }
            true
        }
        Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Real(_)
        | Object::Reference(_) => false,
    })
}

/// The field of `widget`, itself where it has a name or no parent, else its parent, and its value.
///
/// None without a value, for a push button or signature, or a checkbox or radio button whose value
/// cannot be read, where the form is damaged, or below a `Parent` chain that is damaged or longer
/// than the depth limit, as one in a cycle is (ISO 32000-2:2020, 12.7.4.1, 12.7.4.2, 12.7.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] or [`ErrorCode::Unsupported`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] when memory runs out, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn valued<'doc>(
    job: &Job<'doc>,
    widget: &Resolved,
    form: &mut Option<Form>,
) -> Result<Option<Valued<'doc>>, PdfError> {
    let (objects, mut held) = (job.objects, job.objects.memory());
    let parent = data::entry(job, widget.value(), b"Parent")?;
    let named = !matches!(*data::stored(widget.value(), b"T"), Object::Null);
    let mut next = if named || matches!(*parent.value(), Object::Null) {
        widget.clone()
    } else {
        parent
    };
    let number = next.id().map(|id| id.number);
    let most = usize::try_from(objects.depth_limit()).unwrap_or(usize::MAX);
    let mut chain = Vec::new();
    while !matches!(*next.value(), Object::Null) {
        if chain.len() > most || !matches!(*next.value(), Object::Dictionary(_)) {
            return Ok(None);
        }
        held.reserve(&mut chain, 1, objects.operation())?;
        chain.push((next.id().unwrap_or_default(), next.shared()));
        next = data::entry(job, next.value(), b"Parent")?;
    }
    let field = forms::Resolved {
        chain: (chain, held),
    };
    let read = |owner: &Object, key: &[u8]| looked(job, owner, key);
    let flags = forms::bits(&*field.looked(&read, b"Ff")?);
    let kind = match forms::kind(&*field.looked(&read, b"FT")?, flags) {
        None | Some(FieldKind::Button | FieldKind::Signature) => return Ok(None),
        Some(found) => found,
    };
    let mut charge = objects.memory();
    let text = field.looked(&read, b"V").and_then(|given| {
        if !typed(job, kind, &given)? {
            return Err(job.objects.malformed());
        }
        forms::value((objects, &*job.overlay), &given, Some(&mut charge))
    });
    let (value, unshown) = match readable(job, text)? {
        Some(found) if !found.is_empty() => {
            (found, kind == FieldKind::Text && flags & PASSWORD != 0)
        }
        None if !matches!(kind, FieldKind::Checkbox | FieldKind::Radio) => (String::new(), true),
        None | Some(_) => return Ok(None),
    };
    if form.is_none() {
        let listed = forms::acro_form(objects, &job.overlay)
            .and_then(|dictionary| data::made(job, dictionary, None));
        *form = Some(
            readable(job, listed)?
                .filter(|found| matches!(*found.value(), Object::Dictionary(_) | Object::Null)),
        );
    }
    Ok(form.clone().flatten().map(|dictionary| Valued {
        charge,
        field,
        flags,
        form: dictionary,
        kind,
        number,
        unshown,
        value,
    }))
}
