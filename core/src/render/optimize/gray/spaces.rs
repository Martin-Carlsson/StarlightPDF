//! Colour spaces turned grey: their greys, the default spaces that stand for device spaces, and
//! what a space's grey depends on beside it (ISO 32000-2:2020, 8.6.4, 8.6.5.6).

use core::slice;

use crate::PdfError;
use crate::crypto::sha2::sha256;
use crate::objects::ObjectId;
use crate::overlay::{Dictionary, Object};
use crate::render::colour::{self, Intent, Space, Spaces};
use crate::render::data::{self, Category, Resolved, Scope};
use crate::render::fixed::{self, Fixed};
use crate::render::job::Job;
use crate::render::optimize::gray::{ALL, COLOURED, DEFAULTS, Lazy, Resources, rank, scoped};
use crate::render::optimize::readable;
use crate::writer::digest;

/// The grey `tone` as a number, to thousandths.
pub(super) fn decimal(tone: u16) -> String {
    match thousandths(tone) {
        0 => String::from("0"),
        1000.. => String::from("1"),
        part => {
            let text = format!("0.{part:03}");
            String::from(text.trim_end_matches('0'))
        }
    }
}

/// Whether `scope` has one of the default colour spaces `keys` (8.6.5.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for what cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
pub(super) fn defaulted(job: &Job<'_>, scope: &Scope, keys: &[&[u8]]) -> Result<bool, PdfError> {
    for key in keys {
        if data::named(job, scope, Category::ColorSpace, key)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Of the `ColorSpace` dictionary `value`, whether it names a default space but `DefaultGray`,
/// read in `job` as [`data::named`] reads it, one that cannot be read named; none for no
/// dictionary (7.3.10, 8.6.5.6).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
pub(super) fn defaults(job: &Job<'_>, value: &Object) -> Result<Option<bool>, PdfError> {
    let Object::Dictionary(ref listed) = *value else {
        return Ok(None);
    };
    for key in COLOURED {
        let Some(pair) = listed.iter().find(|pair| pair.0 == key) else {
            continue;
        };
        let null = if matches!(pair.1, Object::Reference(_)) {
            readable(data::space(job, &pair.1))?
                .is_some_and(|found| matches!(*found.value(), Object::Null))
        } else {
            matches!(pair.1, Object::Null)
        };
        if !null {
            return Ok(Some(true));
        }
    }
    Ok(Some(false))
}

/// What the grey of a space with `scope` depends on beside it, digested: the default spaces and
/// `intent` (8.6.5.6, 8.6.5.8).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
pub(super) fn depends(job: &Job<'_>, scope: &Scope, intent: Intent) -> Result<[u8; 32], PdfError> {
    let mut text = rank(intent).to_string();
    for key in DEFAULTS {
        text.push(' ');
        match readable(data::named(job, scope, Category::ColorSpace, key))? {
            Some(Some(given)) => given
                .id()
                .map_or_else(|| given.value().clone(), Object::Reference)
                .syntax(&mut text),
            Some(None) => text.push('-'),
            None => text.push('!'),
        }
    }
    Ok(sha256(text.as_bytes()))
}

/// Whether `value` is a device space but `DeviceGray`, or refers to one, ending at `end` (8.6.4).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
pub(super) fn device(
    job: &Job<'_>,
    value: &Object,
    end: Option<ObjectId>,
) -> Result<bool, PdfError> {
    let named = |found: &Object| matches!(data::name(found), Some(b"DeviceCMYK" | b"DeviceRGB"));
    let Some(id) = end else {
        return Ok(named(value));
    };
    let read = readable(data::resolve(job, &Object::Reference(id)))?;
    Ok(read.is_some_and(|found| named(found.value())))
}

/// The device space `name` names, as [`ALL`] tells; all for another (8.6.4).
pub(super) const fn family(name: Option<&[u8]>) -> u8 {
    match name {
        Some(b"DeviceGray") => 1,
        Some(b"DeviceRGB") => 2,
        Some(b"DeviceCMYK") => 4,
        _ => ALL,
    }
}

/// The grey of the opaque colour `colour`, weighed (10.4.2.2).
pub(super) fn grey(colour: [u16; 3]) -> u16 {
    let weighed = colour
        .iter()
        .zip([30_u32, 59, 11])
        .fold(50_u32, |sum, (part, weight)| {
            sum.saturating_add(u32::from(*part).saturating_mul(weight))
        });
    u16::try_from(weighed.checked_div(100).unwrap_or_default()).unwrap_or(u16::MAX)
}

/// The unit value `tone` as a number, to thousandths.
pub(super) fn real(tone: u16) -> Object {
    match thousandths(tone) {
        0 => Object::Integer(0),
        1000.. => Object::Integer(1),
        _ => Object::Real(decimal(tone).parse().unwrap_or_default()),
    }
}

/// The colour space `value` grey, with `resources`' default spaces and `intent`.
///
/// `DeviceGray`, or that as a pattern's or an `Indexed` space's base, or a `Separation` that
/// paints nothing; none for `DeviceGray` and what cannot be read (8.6.5.6, 8.6.6.3 to 8.6.6.5,
/// 8.7.3.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for what cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
pub(super) fn space(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Lazy<'_>, Intent),
    value: &Object,
) -> Result<Option<Object>, PdfError> {
    let Some(read) = readable(data::space(job, value))? else {
        return Ok(None);
    };
    let items = data::items(read.value()).unwrap_or_default();
    let indexed = items.first().and_then(data::name) == Some(b"Indexed".as_slice());
    // One referring to none is quick to turn grey again.
    let referring = items
        .iter()
        .any(|item| matches!(*item, Object::Reference(_)));
    let Some(recalled) = resources.recalled.filter(|_found| indexed && referring) else {
        return space_read(job, (spaces, resources, intent), &read);
    };
    // Alike where its syntax, default spaces and intent are: turned grey once a save.
    let mut text = digest(read.value()).to_vec();
    text.extend_from_slice(&resources.context(job, intent)?);
    recalled.greyed(sha256(&text), || {
        space_read(job, (spaces, resources, intent), &read)
    })
}

/// [`space`] of `read`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for what cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
fn space_read(
    job: &Job<'_>,
    (spaces, resources, intent): (&mut Spaces, &Lazy<'_>, Intent),
    read: &Resolved,
) -> Result<Option<Object>, PdfError> {
    let parts = data::items(read.value()).unwrap_or_else(|| slice::from_ref(read.value()));
    let Some(first) = parts.first() else {
        return Ok(None);
    };
    let family = data::resolve(job, first)?;
    let gray = || Object::Name(b"DeviceGray".to_vec());
    match data::name(family.value()) {
        Some(b"DeviceGray") | None => return Ok(None),
        Some(b"Pattern") => {
            let Some(base) = parts.get(1) else {
                return Ok(None);
            };
            if space(job, (&mut *spaces, resources, intent), base)?.is_none() {
                return Ok(None);
            }
            return Ok(Some(Object::Array(vec![
                Object::Name(b"Pattern".to_vec()),
                gray(),
            ])));
        }
        Some(_) => {}
    }
    let scope = resources.scope(job)?;
    let Some(found) = readable(colour::resolve(job, spaces, scope, read))? else {
        return Ok(None);
    };
    if data::name(family.value()) == Some(b"Indexed".as_slice()) {
        let Some(high) = found.highest() else {
            return Ok(None);
        };
        let mut table = Vec::new();
        for index in 0..=high {
            let tone = found.rgb(job, &[Fixed::from_i64(index)], intent)?;
            table.push(fixed::byte(grey(tone)));
        }
        // A higher index clamps to hival, so a trailing run of one grey ends at its start.
        let last = table.last().copied();
        let end = table
            .iter()
            .rposition(|&tone| Some(tone) != last)
            .map_or(0, |at| at.saturating_add(1));
        table.truncate(end.saturating_add(1));
        return Ok(Some(Object::Array(vec![
            Object::Name(b"Indexed".to_vec()),
            gray(),
            Object::Integer(i64::try_from(end).unwrap_or(high)),
            Object::String(table),
        ])));
    }
    if found.marks() {
        return Ok(Some(gray()));
    }
    // One less the tint: it paints nothing, as `None` (8.6.6.4).
    let tint = Object::Dictionary(vec![
        (b"FunctionType".to_vec(), Object::Integer(2)),
        (
            b"Domain".to_vec(),
            Object::Array(vec![Object::Integer(0), Object::Integer(1)]),
        ),
        (b"C0".to_vec(), Object::Array(vec![Object::Integer(1)])),
        (b"C1".to_vec(), Object::Array(vec![Object::Integer(0)])),
        (b"N".to_vec(), Object::Integer(1)),
    ]);
    Ok(Some(Object::Array(vec![
        Object::Name(b"Separation".to_vec()),
        Object::Name(b"None".to_vec()),
        gray(),
        tint,
    ])))
}

/// `entries`, of an image or shading drawn with `resources` that stays as it is in `family`, where
/// that is `DeviceGray`, in the `DefaultGray` that stands for it there.
///
/// That as the renderer takes it, which grey resources no longer hold; none where none stands
/// (8.6.5.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for what cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
pub(super) fn standing(
    job: &Job<'_>,
    resources: &Resources,
    entries: &Dictionary,
    family: Option<&[u8]>,
) -> Result<Option<Dictionary>, PdfError> {
    if family != Some(b"DeviceGray".as_slice()) {
        return Ok(None);
    }
    let scope = resources.scope(job)?;
    let named = data::named(job, &scope, Category::ColorSpace, b"DefaultGray");
    let Some(found) = readable(named)?.flatten() else {
        return Ok(None);
    };
    // Of one component and not `Indexed`, read without defaults of its own.
    let bare = scoped(job, &Object::Null)?;
    let read = readable(colour::resolve(job, &mut Spaces::default(), &bare, &found))?;
    if !read.is_some_and(|space| space.components() == 1 && space.highest().is_none()) {
        return Ok(None);
    }
    let value = found
        .id()
        .map_or_else(|| found.value().clone(), Object::Reference);
    let mut made: Dictionary = entries
        .iter()
        .filter(|pair| pair.0 != b"ColorSpace")
        .cloned()
        .collect();
    made.push((b"ColorSpace".to_vec(), value));
    Ok(Some(made))
}

/// The unit value `tone` in thousandths, rounded to the nearest.
fn thousandths(tone: u16) -> u32 {
    u32::from(tone)
        .saturating_mul(1000)
        .saturating_add(0x7FFF)
        .checked_div(0xFFFF)
        .unwrap_or_default()
}

/// The colour `values` in `space` grey with `intent`, a number in an array; none where it cannot
/// be read.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or the work,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as progress is checked.
pub(super) fn toned(
    job: &Job<'_>,
    (space, intent): (&Space, Intent),
    values: &[Fixed],
) -> Result<Option<Object>, PdfError> {
    let found = readable(space.rgb(job, values, intent))?;
    Ok(found.map(|tone| Object::Array(vec![real(grey(tone))])))
}
