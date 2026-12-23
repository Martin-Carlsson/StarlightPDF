//! The resources a page's content uses (ISO 32000-2:2020, 7.8.3).

use alloc::collections::{BTreeMap, BTreeSet};
use core::mem;
use core::ops::Deref;

use crate::inline::{Data, End, begin, ending, expanded};
use crate::joined::{Joined, Streams};
use crate::overlay::{Dictionary, Object, Overlay};
use crate::page::display::streams;
use crate::pull::Pull;
use crate::store::{Bounds, Objects};
use crate::stream::{Feeder, as_stored, filters, staged};
use crate::syntax::{Keyword, NAME_LIMIT, Reader, Token};
use crate::writer::doubtful;
use crate::{ErrorCode, PdfError};

/// The resource categories content names (ISO 32000-2:2020, 7.8.3).
const CATEGORIES: [&[u8]; 7] = [
    b"ColorSpace",
    b"ExtGState",
    b"Font",
    b"Pattern",
    b"Properties",
    b"Shading",
    b"XObject",
];

/// Colour spaces device colour uses unnamed (ISO 32000-2:2020, 8.6.5.6).
const DEFAULTS: [&[u8]; 3] = [b"DefaultCMYK", b"DefaultGray", b"DefaultRGB"];

/// Tokens of an inline image's entries a render reads as here: their names and objects hold far
/// less than a render lets operands hold.
pub(crate) const ENTRY_TOKENS: usize = 1024;

/// The categories whose resources may run content.
const RUNNING: [&[u8]; 4] = [b"ExtGState", b"Font", b"Pattern", b"XObject"];

/// A page's content streams, read joined as a render reads them (ISO 32000-2:2020, 7.8.2).
pub(crate) struct Listed<'doc, O> {
    /// The streams.
    pub items: Vec<Object>,
    /// The objects.
    pub objects: Objects<'doc>,
    /// The changes.
    pub overlay: O,
}

impl<'doc, O: Deref<Target = Overlay>> Streams<'doc> for Listed<'doc, O> {
    fn begun(&self, _at: u64, _opened: bool) {}

    fn ended(&self, _at: u64) {}

    fn listed(&self) -> &[Object] {
        &self.items
    }

    fn open(&self, item: Object) -> Result<Option<Box<dyn Pull + 'doc>>, PdfError> {
        let (found, _id) = self.overlay.ended(self.objects, item)?;
        opened((self.objects, &*self.overlay), &found)
    }

    fn read(&self, read: Result<usize, PdfError>) -> Result<Option<usize>, PdfError> {
        read.map(Some)
    }
}

/// The streams run in a page's scope left to read, and those met, by number.
#[derive(Default)]
struct Walk {
    /// Left to read.
    queue: Vec<Object>,
    /// Met.
    seen: BTreeSet<u32>,
}

impl Walk {
    /// Adds the stream `value` ends at, once; where `scoped`, only without resources of its own.
    ///
    /// # Errors
    ///
    /// As [`Overlay::direct`]: [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    fn add(
        &mut self,
        (objects, overlay): (Objects<'_>, &Overlay),
        value: Object,
        scoped: bool,
    ) -> Result<(), PdfError> {
        let (found, id) = overlay.ended(objects, value)?;
        if !matches!(found, Object::Stream(..))
            || scoped
                && matches!(
                    overlay.entry(objects, &found, b"Resources")?,
                    Object::Dictionary(_)
                )
        {
            return Ok(());
        }
        if id.is_none_or(|met| self.seen.insert(met.number)) {
            self.queue.push(found);
        }
        Ok(())
    }
}

/// Adds to `walk` the appearance streams of `page`'s annotations without resources of their own
/// (ISO 32000-2:2020, 12.5.5).
///
/// # Errors
///
/// As [`Overlay::direct`]: [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn appearances(
    reading: (Objects<'_>, &Overlay),
    page: &Object,
    walk: &mut Walk,
) -> Result<(), PdfError> {
    let (objects, overlay) = reading;
    let Object::Array(annotations) = overlay.entry(objects, page, b"Annots")? else {
        return Ok(());
    };
    for annotation in annotations {
        let shown = overlay.entry(objects, &overlay.direct(objects, annotation)?, b"AP")?;
        for key in [&b"D"[..], b"N", b"R"] {
            let Some(value) = shown.get(key) else {
                continue;
            };
            if let Object::Dictionary(states) = overlay.direct(objects, value.clone())? {
                for (_, state) in states {
                    walk.add(reading, state, true)?;
                }
            } else {
                walk.add(reading, value, true)?;
            }
        }
    }
    Ok(())
}

/// An inline image's entries after `BI` in `reader` up to `ID`, giving `found` each name among
/// their values; and as [`entry`] tallies them (ISO 32000-2:2020, 8.9.7).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for entries nested twice, not a dictionary's or of over `most` tokens,
/// as [`entry`] and [`named`].
pub(crate) fn entries(
    objects: Objects<'_>,
    reader: &mut Reader<Feeder<'_>>,
    most: usize,
    found: &mut dyn FnMut(&[u8]),
) -> Result<(Dictionary, (usize, bool)), PdfError> {
    let (mut entries, mut tally) = (Dictionary::new(), (0, false));
    let mut entry = |from: &mut Reader<Feeder<'_>>| {
        if tally.0 < most {
            entry(objects, from, &mut tally)
        } else {
            Err(objects.malformed())
        }
    };
    loop {
        let key = match entry(reader)? {
            Token::Name(key) => key,
            Token::Keyword(Keyword::Other) if reader.word() == b"ID" => break,
            Token::ArrayEnd
            | Token::ArrayStart
            | Token::DictionaryEnd
            | Token::DictionaryStart
            | Token::Integer(_)
            | Token::Keyword(_)
            | Token::Real(_)
            | Token::Reference(_)
            | Token::String(_) => return Err(objects.malformed()),
        };
        let value = match entry(reader)? {
            Token::ArrayStart => {
                let mut items = Vec::new();
                loop {
                    match entry(reader)? {
                        Token::ArrayEnd => break Object::Array(items),
                        item @ (Token::ArrayStart
                        | Token::DictionaryEnd
                        | Token::DictionaryStart
                        | Token::Integer(_)
                        | Token::Keyword(_)
                        | Token::Name(_)
                        | Token::Real(_)
                        | Token::Reference(_)
                        | Token::String(_)) => items.push(simple(objects, item, found)?),
                    }
                }
            }
            Token::DictionaryStart => {
                let mut pairs = Dictionary::new();
                loop {
                    match entry(reader)? {
                        Token::DictionaryEnd => break Object::Dictionary(pairs),
                        Token::Name(inner) => {
                            let item = entry(reader)?;
                            pairs.push((inner, simple(objects, item, found)?));
                        }
                        Token::ArrayEnd
                        | Token::ArrayStart
                        | Token::DictionaryStart
                        | Token::Integer(_)
                        | Token::Keyword(_)
                        | Token::Real(_)
                        | Token::Reference(_)
                        | Token::String(_) => return Err(objects.malformed()),
                    }
                }
            }
            other @ (Token::ArrayEnd
            | Token::DictionaryEnd
            | Token::Integer(_)
            | Token::Keyword(_)
            | Token::Name(_)
            | Token::Real(_)
            | Token::Reference(_)
            | Token::String(_)) => simple(objects, other, found)?,
        };
        entries.push((key, value));
    }
    Ok((entries, tally))
}

/// The next token of an inline image's entries, counted in `tally`, which also tells whether a
/// render may read them otherwise: a string, or a container where it nests nothing.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] at the end; reading, [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn entry(
    objects: Objects<'_>,
    reader: &mut Reader<Feeder<'_>>,
    tally: &mut (usize, bool),
) -> Result<Token, PdfError> {
    let token = reader.token()?;
    objects.charge(reader)?;
    tally.0 = tally.0.saturating_add(1);
    tally.1 |= match token {
        Token::String(_) => true,
        Token::ArrayStart | Token::DictionaryStart => objects.depth_limit() == 0,
        Token::ArrayEnd
        | Token::DictionaryEnd
        | Token::Integer(_)
        | Token::Keyword(_)
        | Token::Name(_)
        | Token::Real(_)
        | Token::Reference(_) => false,
    };
    Ok(token)
}

/// Passes over the inline image after `BI` in `reader`, giving `found` each name among its values
/// (ISO 32000-2:2020, 8.6.5.6, 8.9.7).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for entries a render may read otherwise, or a count it may make
/// otherwise; [`ErrorCode::LimitExceeded`] for a name longer than [`NAME_LIMIT`]; reading, [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn image(
    objects: Objects<'_>,
    reader: &mut Reader<Feeder<'_>>,
    defaulted: bool,
    found: &mut dyn FnMut(&[u8]),
) -> Result<(), PdfError> {
    let (read, tally) = entries(objects, reader, usize::MAX, found)?;
    let dictionary = Object::Dictionary(expanded(read));
    let value = |key: &[u8]| Ok(dictionary.get(key).unwrap_or(Object::Null));
    let count = |number: &Object| match *number {
        // A render's fixed point holds these exactly.
        Object::Integer(given) if given <= i64::from(i32::MAX) => Ok(u64::try_from(given).ok()),
        Object::Integer(_) | Object::Real(_) => Err(objects.malformed()),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Name(_)
        | Object::Null
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => Ok(None),
    };
    let end = ending(&value, &count, &mut || match value(b"ColorSpace")? {
        Object::Null => Ok(None),
        Object::Name(name) if !defaulted => match name.as_slice() {
            b"DeviceGray" => Ok(Some(1)),
            b"DeviceRGB" => Ok(Some(3)),
            b"DeviceCMYK" => Ok(Some(4)),
            _ => Err(objects.malformed()),
        },
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => Err(objects.malformed()),
    })?;
    if matches!(end, End::Count(_)) && (tally.0 > ENTRY_TOKENS || tally.1) {
        return Err(objects.malformed());
    }
    begin(reader)?;
    let spend = |units: u64| spend(objects, units);
    Data::new(end, reader, &spend, &|_message| Ok(())).close()
}

/// Gives `found` the name `name` of content.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] for a name longer than [`NAME_LIMIT`].
fn named(objects: Objects<'_>, name: &[u8], found: &mut dyn FnMut(&[u8])) -> Result<(), PdfError> {
    if name.len() > NAME_LIMIT {
        return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
    }
    found(name);
    Ok(())
}

/// Gives `found` each name in content `data`, passing over inline images as [`image`] does
/// given `defaulted` (ISO 32000-2:2020, 7.8.2, 8.9.7).
///
/// # Errors
///
/// As [`image`] and [`named`], those of `found`; reading, [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn names(
    objects: Objects<'_>,
    data: Box<dyn Pull + '_>,
    defaulted: bool,
    found: &mut dyn FnMut(&[u8]),
) -> Result<(), PdfError> {
    let mut reader = Reader::new(Feeder::new(data), 0, objects.operation());
    reader.set_content();
    // Whether operands came since the last operator outside arrays and dictionaries, and those
    // open.
    let (mut operands, mut open) = (false, 0_usize);
    while let Some(token) = reader.next_token()? {
        objects.charge(&mut reader)?;
        match token {
            Token::Keyword(Keyword::Other) if reader.word() == b"BI" => {
                // A render may pass over the operation instead (7.8.2).
                if operands {
                    return Err(objects.malformed());
                }
                image(objects, &mut reader, defaulted, found)?;
            }
            Token::Keyword(Keyword::False | Keyword::Null | Keyword::True) => operands = true,
            Token::Keyword(_) => operands = open > 0,
            Token::Name(name) => named(objects, &name, found)?,
            Token::ArrayStart | Token::DictionaryStart => {
                operands = true;
                open = open.saturating_add(1);
            }
            Token::ArrayEnd | Token::DictionaryEnd => open = open.saturating_sub(1),
            Token::Integer(_) | Token::Real(_) | Token::Reference(_) | Token::String(_) => {
                operands = true;
            }
        }
    }
    Ok(())
}

/// The data of content `stream`; none where no stream.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for an image or unknown filter, [`ErrorCode::Malformed`] for damage, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn opened<'doc>(
    (objects, overlay): (Objects<'doc>, &Overlay),
    stream: &Object,
) -> Result<Option<Box<dyn Pull + 'doc>>, PdfError> {
    let Object::Stream(ref entries, ref stored) = *stream else {
        return Ok(None);
    };
    let (decoded, _held) = staged(
        objects,
        overlay,
        as_stored(objects, stored)?,
        filters(objects, overlay, entries)?,
        None,
    )?;
    Ok(Some(decoded))
}

/// `page`'s `Resources` cut to the names its content and what runs in its scope use; `None` where
/// nothing is cut, or content cannot be read or takes more than `work` (ISO 32000-2:2020, 7.8.3).
///
/// Its inherited attributes are its own.
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn pruned(
    objects: Objects<'_>,
    overlay: &Overlay,
    page: &Object,
    work: u64,
) -> Result<Option<Object>, PdfError> {
    let bounds = Bounds::default();
    bounds.work.set(work);
    match used(objects.within(&bounds), overlay, page) {
        Err(error) if doubtful(&error) => Ok(None),
        other => other,
    }
}

/// Adds to `walk` what `value`, a resource, runs in the scope it is named in.
///
/// That is a form, a tiling pattern, the soft mask group of a graphics state or a shading
/// pattern's, a Type 3 font's glyphs, also a graphics state's font's, each without resources of
/// its own (ISO 32000-2:2020, 8.4.5, 8.7.3.1, 8.7.4.2, 8.10.1, 9.6.4, 11.6.5.2).
///
/// # Errors
///
/// As [`Overlay::direct`]: [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn runs(reading: (Objects<'_>, &Overlay), value: Object, walk: &mut Walk) -> Result<(), PdfError> {
    let (objects, overlay) = reading;
    let entry = |object: &Object, key: &[u8]| overlay.entry(objects, object, key);
    let named = |object: &Object, key: &[u8], name: &[u8]| -> Result<bool, PdfError> {
        Ok(matches!(entry(object, key)?, Object::Name(found) if found == name))
    };
    let found = overlay.direct(objects, value.clone())?;
    let pattern = entry(&found, b"PatternType")?;
    if named(&found, b"Subtype", b"Form")? || matches!(pattern, Object::Integer(1)) {
        walk.add(reading, value, true)?;
    }
    let shading = match pattern {
        Object::Integer(2) => Some(entry(&found, b"ExtGState")?),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => None,
    };
    for owner in [Some(&found), shading.as_ref()].into_iter().flatten() {
        let group = entry(owner, b"SMask")?.get(b"G").unwrap_or(Object::Null);
        walk.add(reading, group, true)?;
    }
    let given = match entry(&found, b"Font")? {
        Object::Array(items) => items.into_iter().next(),
        Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => None,
    };
    for written in [Some(found), given].into_iter().flatten() {
        let font = overlay.direct(objects, written)?;
        if !named(&font, b"Subtype", b"Type3")?
            || matches!(entry(&font, b"Resources")?, Object::Dictionary(_))
        {
            continue;
        }
        if let Object::Dictionary(glyphs) = entry(&font, b"CharProcs")? {
            for (_, glyph) in glyphs {
                walk.add(reading, glyph, false)?;
            }
        }
    }
    Ok(())
}

/// The value `token` is in an inline image's entries, giving `found` a name.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a token no such value is, as [`named`].
fn simple(
    objects: Objects<'_>,
    token: Token,
    found: &mut dyn FnMut(&[u8]),
) -> Result<Object, PdfError> {
    Ok(match token {
        Token::Integer(value) => Object::Integer(value),
        Token::Keyword(Keyword::False) => Object::Boolean(false),
        Token::Keyword(Keyword::Null) => Object::Null,
        Token::Keyword(Keyword::True) => Object::Boolean(true),
        Token::Name(name) => {
            named(objects, &name, found)?;
            Object::Name(name)
        }
        Token::Real(value) => Object::Real(value),
        Token::String(text) => Object::String(text),
        Token::ArrayEnd
        | Token::ArrayStart
        | Token::DictionaryEnd
        | Token::DictionaryStart
        | Token::Keyword(_)
        | Token::Reference(_) => return Err(objects.malformed()),
    })
}

/// Takes `units` of work, where bounded.
///
/// # Errors
///
/// As [`crate::store::Meter::take`]: [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn spend(objects: Objects<'_>, units: u64) -> Result<(), PdfError> {
    objects
        .work()
        .map_or(Ok(()), |work| work.take(units, objects.operation()))
}

/// [`pruned`], failing where content cannot be read.
///
/// # Errors
///
/// [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`] and [`ErrorCode::Unsupported`] where content cannot be read or work runs out, else as [`pruned`].
fn used(
    objects: Objects<'_>,
    overlay: &Overlay,
    page: &Object,
) -> Result<Option<Object>, PdfError> {
    let reading = (objects, overlay);
    let Object::Dictionary(written) = overlay.entry(objects, page, b"Resources")? else {
        return Ok(None);
    };
    // Each category's names, and per name whether used and what it may run.
    let mut listed = Vec::with_capacity(written.len());
    let mut uses: BTreeMap<Vec<u8>, (bool, Vec<Object>)> = BTreeMap::new();
    // Whether the scope lists a default colour space, which may change a device space's
    // components (8.6.5.6).
    let mut defaulted = false;
    for entry in &written {
        let key = entry.0.as_slice();
        let listing = if CATEGORIES.contains(&key)
            && let Object::Dictionary(found) = overlay.direct(objects, entry.1.clone())?
        {
            found
        } else {
            listed.push(None);
            continue;
        };
        defaulted |= key == b"ColorSpace"
            && listing
                .iter()
                .any(|named| DEFAULTS.contains(&named.0.as_slice()));
        for named in &listing {
            let held = uses.entry(named.0.clone()).or_default();
            if RUNNING.contains(&key) {
                held.1.push(named.1.clone());
            }
        }
        listed.push(Some(listing));
    }
    if uses.is_empty() {
        return Ok(None);
    }
    let mut walk = Walk::default();
    appearances(reading, page, &mut walk)?;
    let contents = Listed {
        items: streams(objects, overlay, page.get(b"Contents"))?,
        objects,
        overlay,
    };
    let joined: Box<dyn Pull + '_> = Box::new(Joined::starting(contents, 0));
    let mut next = Some(joined);
    let mut running = Vec::new();
    while let Some(data) = next.take() {
        names(objects, data, defaulted, &mut |name| {
            if let Some(held) = uses.get_mut(name) {
                held.0 = true;
                running.append(&mut held.1);
            }
        })?;
        for value in mem::take(&mut running) {
            runs(reading, value, &mut walk)?;
        }
        while next.is_none()
            && let Some(stream) = walk.queue.pop()
        {
            next = opened(reading, &stream)?;
        }
    }
    let mut cut = false;
    let mut kept = Dictionary::new();
    for ((key, value), listing) in written.into_iter().zip(listed) {
        let Some(all) = listing else {
            kept.push((key, value));
            continue;
        };
        let count = all.len();
        let colour = key == b"ColorSpace";
        let left: Dictionary = all
            .into_iter()
            .filter(|entry| {
                colour && DEFAULTS.contains(&entry.0.as_slice())
                    || uses.get(&entry.0).is_some_and(|held| held.0)
            })
            .collect();
        if left.len() == count {
            kept.push((key, value));
        } else {
            cut = true;
            if !left.is_empty() {
                kept.push((key, Object::Dictionary(left)));
            }
        }
    }
    Ok(cut.then_some(Object::Dictionary(kept)))
}
