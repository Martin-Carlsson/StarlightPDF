//! Cross-reference tables and streams (ISO 32000-2:2020, 7.5.4 to 7.5.8).

use crate::objects::{XrefEntry, XrefKind};

use crate::pull;
use crate::store::{Lengths, Meter, Objects};
use crate::stream::decoder;
use crate::syntax::{At, Input, Keyword, Reader, Token, is_white_space};
use crate::writer::doubtful;
use crate::xref_stream::{self, PLACE, Place, Section};
use crate::{ErrorCode, PdfError};
use alloc::sync::Arc;
use core::ops::ControlFlow;

/// Bytes per entry (ISO 32000-2:2020, 7.5.4).
const ENTRY_LEN: u64 = 20;

/// Bytes of an entry before its end-of-line marker (ISO 32000-2:2020, 7.5.4).
const FIELDS: usize = 18;

/// Object 0's entry, the head of the free list (ISO 32000-2:2020, 7.5.4).
const HEAD: &[u8; FIELDS] = b"0000000000 65535 f";

/// The keyword before the newest section's offset (ISO 32000-2:2020, 7.5.5).
const STARTXREF: &[u8] = b"startxref";

/// Bytes from the end searched for [`STARTXREF`].
const TAIL_LEN: u64 = 1024;

/// The keyword a section starts with (ISO 32000-2:2020, 7.5.4).
const XREF: &[u8] = b"xref";

/// Detects a loop in the `Prev` chain in constant memory (Brent's algorithm).
struct Chain {
    /// Steps before `saved` moves.
    power: u64,
    /// The offset later ones are compared with.
    saved: u64,
    /// Steps since `saved` moved.
    steps: u64,
}

impl Chain {
    /// A chain from `offset`.
    const fn new(offset: u64) -> Self {
        Self {
            power: 1,
            saved: offset,
            steps: 0,
        }
    }

    /// Records the next offset; a repeat fails with [`ErrorCode::Malformed`].
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a repeat.
    fn step(&mut self, offset: u64, operation: &'static str) -> Result<(), PdfError> {
        if offset == self.saved {
            return Err(PdfError::new(ErrorCode::Malformed, operation));
        }
        self.steps = self.steps.saturating_add(1);
        if self.steps == self.power {
            self.saved = offset;
            self.power = self.power.saturating_mul(2);
            self.steps = 0;
        }
        Ok(())
    }
}

/// A cross-reference stream that failed to load for a lookup, so that the next fails as it did
/// without reading it again: the object number and offset its error named (ISO 32000-2:2020,
/// 7.5.8).
pub(crate) type Damaged = (Option<u32>, Option<u64>);

/// A section's trailer and where its `XRefStm` and `Prev` lead (ISO 32000-2:2020, 7.5.5, 7.5.8.4).
#[cfg(feature = "signing")]
pub(crate) type Linked = (At, Option<u64>, Option<u64>);

/// What a section holds for a request.
enum Lookup {
    /// The entry asked for.
    Entry(XrefEntry),
    /// A table's free entry for it, and its trailer.
    Free(XrefEntry, At),
    /// No such entry: the section's trailer, its entries, declared or, for [`Want::Count`], in
    /// use, and one more than the highest object number it declares.
    Trailer(At, u64, u64),
}

/// A trailer dictionary and, where damaged, the entries before the damage, all it holds
/// (ISO 32000-2:2020, 7.5.5).
pub(crate) type TrailerAt = (At, Option<u32>);

/// What is asked of a section.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Want {
    /// Its entries in use, counted.
    Count,
    /// The entry of an object.
    Entry(u32),
    /// Its trailer and declared entries.
    Trailer,
}

/// The value of ASCII decimal `digits`.
fn decimal(digits: &[u8]) -> Option<u64> {
    digits.iter().try_fold(0_u64, |value, digit| {
        if digit.is_ascii_digit() {
            value
                .checked_mul(10)?
                .checked_add(u64::from(digit.wrapping_sub(b'0')))
        } else {
            None
        }
    })
}

/// The newest entry for object `number` along the `Prev` chain from `newest`, and whether the
/// lookup walked past a section or read a stream's.
///
/// With it, a render keeps what it found (ISO 32000-2:2020, 7.5.6 and 7.5.8.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged section, trailer or entry, a loop in the `Prev` chain, [`ErrorCode::Unsupported`] for a stream in an image or unknown filter, [`ErrorCode::LimitExceeded`] past a limit, a field wider than 8 bytes, a stream's entries past the room or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn entry(
    objects: Objects<'_>,
    newest: u64,
    number: u32,
) -> Result<(Option<XrefEntry>, bool), PdfError> {
    let mut chain = Chain::new(newest);
    let mut offset = newest;
    let mut further = false;
    loop {
        let held = objects.held(offset);
        // A stream's section costs a decode unless held: as walking further.
        further |= held.is_none() && !is_table(objects, offset)?;
        let (trailer, free) = match section(objects, offset, Want::Entry(number))? {
            Lookup::Entry(entry) => return Ok((Some(entry), further)),
            Lookup::Free(entry, trailer) => (trailer, Some(entry)),
            Lookup::Trailer(trailer, ..) => (trailer, None),
        };
        let links = match held {
            Some(section) => section.links(),
            None => (
                offset_at(objects, (trailer, None), b"XRefStm")?,
                offset_at(objects, (trailer, None), b"Prev")?,
            ),
        };
        if let Some(hybrid) = links.0 {
            match section(objects, hybrid, Want::Entry(number)) {
                Ok(Lookup::Entry(entry) | Lookup::Free(entry, _)) => {
                    return Ok((Some(entry), true));
                }
                Err(error) if free.is_none() || !doubtful(&error) => {
                    return Err(error);
                }
                // Unreadable, a table's free entry stands.
                Ok(Lookup::Trailer(..)) | Err(_) => {}
            }
        }
        if free.is_some() {
            return Ok((free, further));
        }
        match links.1 {
            Some(prev) => {
                chain.step(prev, objects.operation())?;
                offset = prev;
                further = true;
            }
            None => return Ok((None, further)),
        }
    }
}

/// Whether `read` bytes of an entry end as an entry `step` bytes long does: 20, with an
/// end-of-line marker of two bytes, or 19 or 21, of one or three (ISO 32000-2:2020, 7.5.4).
fn fits(bytes: &[u8; 21], read: usize, step: u64) -> bool {
    let end = bytes.get(FIELDS..read).unwrap_or_default();
    let eol = |byte: &u8| matches!(byte, b'\r' | b'\n');
    match step {
        19 => end.first().is_some_and(eol),
        20 => matches!(*end, [b' ', b'\r' | b'\n', ..] | [b'\r', b'\n', ..]),
        21 => end.get(..3).is_some_and(|marker| {
            marker.len() == 3
                && marker.iter().all(|&byte| is_white_space(byte))
                && marker.iter().any(eol)
        }),
        _ => false,
    }
}

/// The entries in use the sections along the `Prev` chain from `newest` hold, an object
/// counted once per section that lists it.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged section or trailer, a loop in the `Prev` chain, [`ErrorCode::Unsupported`] for a stream in an image or unknown filter, [`ErrorCode::LimitExceeded`] past a limit or a field wider than 8 bytes, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
pub(crate) fn in_use(objects: Objects<'_>, newest: u64) -> Result<u64, PdfError> {
    walk_for(objects, newest, Want::Count).map(|(_, used, ..)| used)
}

/// Whether a cross-reference table or stream starts at `offset` (ISO 32000-2:2020, 7.5.4 and 7.5.8).
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for damaged syntax where an object header may start.
pub(crate) fn is_section(objects: Objects<'_>, offset: u64) -> Result<bool, PdfError> {
    let mut keyword = [0; XREF.len() + 1];
    let read = objects
        .source()
        .read(offset, &mut keyword, objects.operation())?;
    if read == keyword.len()
        && keyword
            .split_last()
            .is_some_and(|(last, start)| start == XREF && is_white_space(*last))
    {
        return Ok(true);
    }
    let mut reader = Reader::new(objects.source(), offset, objects.operation());
    Ok(object_header(&mut reader, objects)?.is_some())
}

/// Whether a cross-reference table, not a stream, starts at `offset` (ISO 32000-2:2020, 7.5.4).
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn is_table(objects: Objects<'_>, offset: u64) -> Result<bool, PdfError> {
    let mut keyword = [0; XREF.len()];
    let read = objects
        .source()
        .read(offset, &mut keyword, objects.operation())?;
    Ok(read == keyword.len() && keyword.as_slice() == XREF)
}

/// `error`, or [`ErrorCode::Malformed`] unless it is that, [`ErrorCode::Io`] or the operation's
/// end: cancelled, past its budget, or past the work of a render.
fn malformed_unless_io(error: PdfError, objects: Objects<'_>) -> PdfError {
    let spent = objects.work().is_some_and(Meter::exhausted);
    let code = error.code();
    let kept = matches!(
        code,
        ErrorCode::BudgetExceeded | ErrorCode::Cancelled | ErrorCode::Io | ErrorCode::Malformed
    ) || (code == ErrorCode::LimitExceeded && spent);
    if kept {
        error
    } else {
        PdfError::new(ErrorCode::Malformed, objects.operation())
    }
}

/// The bytes each of the `entries` of the subsection at `start` takes, measured on its first
/// (ISO 32000-2:2020, 7.5.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a first entry no length fits, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn measure(objects: Objects<'_>, start: u64, entries: u64) -> Result<u64, PdfError> {
    if entries == 0 {
        return Ok(ENTRY_LEN);
    }
    let mut bytes = [0; 21];
    let read = objects
        .source()
        .read(start, &mut bytes, objects.operation())?;
    stride(&bytes, read, entries == 1).ok_or_else(|| PdfError {
        offset: Some(start),
        ..objects.malformed()
    })
}

/// The first object number of a table's subsection at `start`, listed as `first`.
///
/// 0 where it leads the table at `leading`, the file's first, its trailer without `Prev`, is
/// listed as 1 and starts with object 0's entry, recorded where `want` is the trailer
/// (ISO 32000-2:2020, 7.5.4 and 7.5.6).
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] where recorded when strict; as [`table_trailer`] and [`offset_at`].
fn numbered(
    objects: Objects<'_>,
    (first, start): (u64, u64),
    leading: Option<u64>,
    want: Want,
) -> Result<u64, PdfError> {
    let Some(table) = leading.filter(|_| first == 1) else {
        return Ok(first);
    };
    let mut bytes = [0; FIELDS];
    let read = objects
        .source()
        .read(start, &mut bytes, objects.operation())?;
    if read != FIELDS
        || bytes != *HEAD
        || offset_at(objects, (table_trailer(objects, table)?, None), b"Prev")?.is_some()
    {
        return Ok(first);
    }
    if want == Want::Trailer {
        objects.deviation("7.5.4", "table numbered from 1", None, Some(start))?;
    }
    Ok(0)
}

/// `number generation obj` right at the reader, the start of an indirect object
/// (ISO 32000-2:2020, 7.3.10); a failure other than [`ErrorCode::Io`] or the operation's end is
/// [`ErrorCode::Malformed`].
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged syntax or, past the first byte, a failure other than these, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels; reading the first byte, also [`ErrorCode::LimitExceeded`] past the decoded limit and [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn object_header<I>(
    reader: &mut Reader<I>,
    objects: Objects<'_>,
) -> Result<Option<(i64, i64)>, PdfError>
where
    I: Input,
{
    if !reader.at_token()? {
        return Ok(None);
    }
    let mut next = || {
        reader
            .token()
            .map_err(|error| malformed_unless_io(error, objects))
    };
    if let Token::Integer(number) = next()?
        && let Token::Integer(generation) = next()?
        && next()? == Token::Keyword(Keyword::Obj)
    {
        Ok(Some((number, generation)))
    } else {
        Ok(None)
    }
}

/// The non-negative integer at `key` of `trailer`, when present, read as its first `kept` entries
/// where given (ISO 32000-2:2020, 7.5.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged dictionary or a value no non-negative integer, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn offset_at(
    objects: Objects<'_>,
    (trailer, kept): TrailerAt,
    key: &[u8],
) -> Result<Option<u64>, PdfError> {
    objects
        .get_kept(trailer, key, kept)?
        .map_or(Ok(None), |found| {
            found
                .integer()
                .and_then(|offset| u64::try_from(offset).ok())
                .map(Some)
                .ok_or_else(|| objects.malformed())
        })
}

/// The entry at `offset` for object `number`, each entry `step` bytes, if it fits
/// (ISO 32000-2:2020, 7.5.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for an entry that does not fit or is damaged, [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn read_entry(
    objects: Objects<'_>,
    offset: u64,
    number: Option<u32>,
    step: u64,
) -> Result<XrefEntry, PdfError> {
    let malformed = || PdfError {
        object_number: number,
        offset: Some(offset),
        ..objects.malformed()
    };
    let mut bytes = [0; 21];
    let read = objects
        .source()
        .read(offset, &mut bytes, objects.operation())?;
    if !fits(&bytes, read, step) {
        return Err(malformed());
    }
    let [
        offset_digits @ ..,
        b' ',
        g0,
        g1,
        g2,
        g3,
        g4,
        b' ',
        letter,
        _,
        _,
        _,
    ] = bytes
    else {
        return Err(malformed());
    };
    let kind = match letter {
        b'f' => Some(XrefKind::Free),
        b'n' => Some(XrefKind::InUse),
        _ => None,
    };
    let generation = decimal(&[g0, g1, g2, g3, g4]).and_then(|value| u16::try_from(value).ok());
    match (kind, decimal(&offset_digits), generation) {
        (Some(found), Some(at), Some(version)) => Ok(XrefEntry {
            generation: version,
            index: 0,
            kind: found,
            number: number.unwrap_or_default(),
            offset: at,
            stream: 0,
        }),
        _ => Err(malformed()),
    }
}

/// What the section at `offset` holds for `want` (ISO 32000-2:2020, 7.5.4 and 7.5.5).
///
/// Unless counting, reads only the subsection headers, the entry and, for its trailer, the last
/// entry of each other subsection.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged section, trailer or entry or, when strict, table entries not 20 bytes, [`ErrorCode::Unsupported`] for a stream in an image or unknown filter, [`ErrorCode::LimitExceeded`] past a limit, a field wider than 8 bytes, a stream's entries past the room or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn section(objects: Objects<'_>, offset: u64, want: Want) -> Result<Lookup, PdfError> {
    // Held: a table's entry read alone, a stream's nothing.
    if let Want::Entry(number) = want
        && let Some(held) = objects.held(offset)
    {
        let found = if held.is_table() {
            held.place(number)
                .map(|(at, step)| read_entry(objects, at, Some(number), step))
                .transpose()?
                .map(|entry| table_lookup(entry, held.dictionary()))
        } else {
            held.entry(number, objects.operation())?.map(Lookup::Entry)
        };
        return Ok(found.unwrap_or_else(|| Lookup::Trailer(held.dictionary(), 0, 0)));
    }
    let malformed = || objects.malformed();
    let mut keyword = [0; XREF.len() + 1];
    let read = objects
        .source()
        .read(offset, &mut keyword, objects.operation())?;
    let at_xref = read == keyword.len()
        && keyword
            .split_last()
            .is_some_and(|(last, start)| start == XREF && is_white_space(*last));
    if !at_xref {
        return stream_section(objects, offset, want);
    }
    if let Want::Entry(number) = want {
        return table_entry(objects, offset, number);
    }
    let mut reader = Reader::new(
        objects.source(),
        offset.saturating_add(u64::try_from(XREF.len()).unwrap_or_default()),
        objects.operation(),
    );
    let (mut total, mut size, mut leading): (u64, u64, Option<u64>) = (0, 0, Some(offset));
    loop {
        objects.charge(&mut reader)?;
        let first = match reader.token()? {
            Token::Keyword(Keyword::Trailer) => {
                let trailer = reader
                    .head(objects.depth_limit())?
                    .dictionary()
                    .ok_or_else(malformed)?;
                objects.charge(&mut reader)?;
                return Ok(Lookup::Trailer(trailer, total, size));
            }
            Token::Integer(first) => first,
            Token::ArrayEnd
            | Token::ArrayStart
            | Token::DictionaryEnd
            | Token::DictionaryStart
            | Token::Keyword(_)
            | Token::Name(_)
            | Token::Real(_)
            | Token::Reference(_)
            | Token::String(_) => return Err(malformed()),
        };
        let Token::Integer(count) = reader.token()? else {
            return Err(malformed());
        };
        reader.skip_white_space()?;
        let start = reader.position();
        let (Ok(listed), Ok(entries)) = (u64::try_from(first), u64::try_from(count)) else {
            return Err(malformed());
        };
        let first_number = numbered(objects, (listed, start), leading.take(), want)?;
        let step = measure(objects, start, entries)?;
        if step != ENTRY_LEN && want == Want::Trailer {
            objects.deviation(
                "7.5.4",
                "cross-reference entries not 20 bytes",
                None,
                Some(start),
            )?;
        }
        let end = entries
            .checked_mul(step)
            .and_then(|len| start.checked_add(len))
            .ok_or_else(malformed)?;
        if entries > 0 {
            size = size.max(first_number.saturating_add(entries));
        }
        let number_at = |index: u64| u32::try_from(first_number.saturating_add(index));
        if want == Want::Count {
            for index in 0..entries {
                let at = index.saturating_mul(step).saturating_add(start);
                let number = number_at(index).ok().ok_or_else(malformed)?;
                if read_entry(objects, at, Some(number), step)?.kind == XrefKind::InUse {
                    total = total.saturating_add(1);
                }
            }
        } else {
            if let Some(last) = end.checked_sub(step).filter(|_| entries > 0) {
                let number = number_at(entries.saturating_sub(1)).ok();
                let _last = read_entry(objects, last, number, step)?;
            }
            total = total.saturating_add(entries);
        }
        reader.seek(end);
    }
}

/// The offset of the newest section, from `startxref` in the last 1 KiB (ISO 32000-2:2020, 7.5.5).
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for no `startxref` in the last 1 KiB or no offset after it.
pub(crate) fn startxref(objects: Objects<'_>) -> Result<u64, PdfError> {
    let malformed = || objects.malformed();
    let source = objects.source();
    let size = source.size(objects.operation())?;
    let tail_start = size.saturating_sub(TAIL_LEN);
    let mut tail = [0; 1024];
    let count = source.read(tail_start, &mut tail, objects.operation())?;
    let keyword = tail
        .get(..count)
        .and_then(|bytes| {
            bytes
                .windows(STARTXREF.len())
                .rposition(|window| window == STARTXREF)
        })
        .and_then(|index| u64::try_from(index.saturating_add(STARTXREF.len())).ok())
        .ok_or_else(malformed)?;
    let mut reader = Reader::new(
        source,
        tail_start.saturating_add(keyword),
        objects.operation(),
    );
    let Token::Integer(newest) = reader.token()? else {
        return Err(malformed());
    };
    u64::try_from(newest).ok().ok_or_else(malformed)
}

/// The offset of the newest section of the file's first `size` bytes, the digits after the last
/// `startxref` in their last 1 KiB (ISO 32000-2:2020, 7.5.5).
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails, [`ErrorCode::Malformed`] for no `startxref` in that KiB or no offset after it, [`ErrorCode::LimitExceeded`] out of work.
#[cfg(feature = "signing")]
pub(crate) fn startxref_before(objects: Objects<'_>, size: u64) -> Result<u64, PdfError> {
    let tail_start = size.saturating_sub(TAIL_LEN);
    let mut tail = [0; 1024];
    let read = objects
        .source()
        .read(tail_start, &mut tail, objects.operation())?;
    let within = usize::try_from(size.saturating_sub(tail_start)).unwrap_or(usize::MAX);
    let bytes = tail.get(..read.min(within)).unwrap_or_default();
    bytes
        .windows(STARTXREF.len())
        .rposition(|window| window == STARTXREF)
        .and_then(|index| bytes.get(index.saturating_add(STARTXREF.len())..))
        .and_then(|after| {
            let rest = after.get(
                after
                    .iter()
                    .take_while(|&&byte| is_white_space(byte))
                    .count()..,
            )?;
            decimal(rest.get(..rest.iter().take_while(|byte| byte.is_ascii_digit()).count())?)
                .filter(|_| rest.first().is_some_and(u8::is_ascii_digit))
        })
        .ok_or_else(|| objects.malformed())
}

/// What the cross-reference stream at `offset` holds for `want`, or for an entry, its section
/// held and the object number (ISO 32000-2:2020, 7.5.8).
///
/// # Errors
///
/// As [`stream_section`].
fn stream_rows(
    objects: Objects<'_>,
    offset: u64,
    want: Want,
) -> Result<ControlFlow<Lookup, (Arc<Section>, u32)>, PdfError> {
    let operation = objects.operation();
    let mut reader = Reader::new(objects.source(), offset, operation);
    let Some((id, _)) = object_header(&mut reader, objects)? else {
        return Err(objects.malformed());
    };
    let dictionary = reader
        .value(objects.depth_limit())
        .map_err(|error| malformed_unless_io(error, objects))?
        .dictionary()
        .ok_or_else(|| objects.malformed())?;
    objects.charge(&mut reader)?;
    if !objects
        .get(dictionary, b"Type")?
        .is_some_and(|kind| kind.is_name(b"XRef"))
    {
        return Err(objects.malformed());
    }
    if want == Want::Trailer {
        let (declared, size) = xref_stream::declared(objects, dictionary)?;
        return Ok(ControlFlow::Break(Lookup::Trailer(
            dictionary, declared, size,
        )));
    }
    let (start, length) = objects.extent(
        &mut reader,
        dictionary,
        Lengths::Direct,
        u32::try_from(id).ok(),
    )?;
    let Want::Entry(number) = want else {
        let mut data = decoder(objects, None, start, length, dictionary, true)?;
        let used = xref_stream::count(objects, dictionary, &mut *data)?;
        return Ok(ControlFlow::Break(Lookup::Trailer(dictionary, used, 0)));
    };
    let room = objects.section_room();
    if objects.refused_section(offset, room) {
        return Err(PdfError::new(ErrorCode::LimitExceeded, operation));
    }
    // Not paced, as a progress callback may look up an object while the rows' lock is held.
    let unpaced = objects.unpaced();
    let mut data = decoder(unpaced, None, start, length, dictionary, true)?;
    let links = (
        offset_at(objects, (dictionary, None), b"XRefStm")?,
        offset_at(objects, (dictionary, None), b"Prev")?,
    );
    let refuse = |within: usize, error: &PdfError| {
        if error.code() == ErrorCode::LimitExceeded && !objects.work().is_some_and(Meter::exhausted)
        {
            objects.refuse_section(offset, within);
        }
    };
    // Read before waiting, as a source may hold a read until other threads make theirs; the
    // layout first, as `hold` reads it before the data.
    let layout =
        xref_stream::layout(unpaced, dictionary).inspect_err(|error| refuse(room, error))?;
    let mut first = [0; 1];
    let read = pull::fill(&mut *data, &mut first).inspect_err(|error| refuse(room, error))?;
    // Looked in for every object, decoded once by one thread at a time: held, or past the room or
    // the decoded limit refused, also by another meanwhile.
    let rows = objects.hold_rows()?;
    let held = if let Some(held) = objects.held(offset) {
        held
    } else {
        let now = objects.section_room();
        if objects.refused_section(offset, now) {
            return Err(PdfError::new(ErrorCode::LimitExceeded, operation));
        }
        let mut rest = (first.get(..read).unwrap_or_default(), &mut *data);
        let held = xref_stream::hold(unpaced, (dictionary, links, layout), &mut rest, now)
            .inspect_err(|error| refuse(now, error))?;
        objects.keep_section(offset, held)
    };
    drop(rows);
    drop(data);
    Ok(ControlFlow::Continue((held, number)))
}

/// What the cross-reference stream at `offset` holds for `want`; its dictionary is its trailer.
/// Damaged for an entry, it is not read again (ISO 32000-2:2020, 7.5.8).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, dictionary or entry, one no `XRef` stream, an indirect `Filter` or `DecodeParms` or, when strict, data past the entries, [`ErrorCode::Unsupported`] for a stream in an image or unknown filter, [`ErrorCode::LimitExceeded`] past a limit, a field wider than 8 bytes, a stream's entries past the room or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn stream_section(objects: Objects<'_>, offset: u64, want: Want) -> Result<Lookup, PdfError> {
    if let Want::Entry(_) = want
        && let Some((object_number, at)) = objects.damaged(offset)
    {
        return Err(PdfError {
            object_number,
            offset: at,
            ..objects.malformed()
        });
    }
    let (held, number) = match stream_rows(objects, offset, want) {
        Ok(ControlFlow::Break(found)) => return Ok(found),
        Ok(ControlFlow::Continue(rows)) => rows,
        Err(error) => {
            // Damaged, not short of room or work: read once.
            if error.code() == ErrorCode::Malformed && matches!(want, Want::Entry(_)) {
                objects.keep_damaged(offset, (error.object_number(), error.offset()));
            }
            return Err(error);
        }
    };
    let found = held.entry(number, objects.operation())?;
    Ok(found.map_or_else(|| Lookup::Trailer(held.dictionary(), 0, 0), Lookup::Entry))
}

/// The bytes each entry of a subsection takes, as `read` bytes of its first measure, `alone` where
/// it is the only one, so that white space may follow it; none where no length fits
/// (ISO 32000-2:2020, 7.5.4).
fn stride(bytes: &[u8; 21], read: usize, alone: bool) -> Option<u64> {
    let white = |at: usize| at < read && bytes.get(at).copied().is_some_and(is_white_space);
    let next = |step: u64| usize::try_from(step).is_ok_and(|at| alone || !white(at));
    [
        ENTRY_LEN,
        ENTRY_LEN.saturating_sub(1),
        ENTRY_LEN.saturating_add(1),
    ]
    .into_iter()
    .find(|&step| fits(bytes, read, step) && (step > ENTRY_LEN || next(step)))
}

/// The trailer of the section at `offset` and where its `XRefStm` and `Prev` lead
/// (ISO 32000-2:2020, 7.5.4, 7.5.5 and 7.5.8).
///
/// Calls `each` with the first object number and count of each subsection it declares, its
/// entries left unread.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged section or trailer, or one no `XRef` stream, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed; as `each`.
#[cfg(feature = "signing")]
pub(crate) fn subsections(
    objects: Objects<'_>,
    offset: u64,
    each: &mut dyn FnMut(u64, u64) -> Result<(), PdfError>,
) -> Result<Linked, PdfError> {
    let malformed = || objects.malformed();
    let mut keyword = [0; XREF.len() + 1];
    let read = objects
        .source()
        .read(offset, &mut keyword, objects.operation())?;
    let at_xref = read == keyword.len()
        && keyword
            .split_last()
            .is_some_and(|(last, start)| start == XREF && is_white_space(*last));
    let trailer = if at_xref {
        let mut reader = Reader::new(
            objects.source(),
            offset.saturating_add(u64::try_from(XREF.len()).unwrap_or_default()),
            objects.operation(),
        );
        let mut leading = Some(offset);
        loop {
            objects.charge(&mut reader)?;
            let listed = match reader.token()? {
                Token::Keyword(Keyword::Trailer) => {
                    let trailer = reader
                        .head(objects.depth_limit())?
                        .dictionary()
                        .ok_or_else(malformed)?;
                    objects.charge(&mut reader)?;
                    break trailer;
                }
                Token::Integer(first) => u64::try_from(first).ok().ok_or_else(malformed)?,
                Token::ArrayEnd
                | Token::ArrayStart
                | Token::DictionaryEnd
                | Token::DictionaryStart
                | Token::Keyword(_)
                | Token::Name(_)
                | Token::Real(_)
                | Token::Reference(_)
                | Token::String(_) => return Err(malformed()),
            };
            let Token::Integer(count) = reader.token()? else {
                return Err(malformed());
            };
            let entries = u64::try_from(count).ok().ok_or_else(malformed)?;
            reader.skip_white_space()?;
            let start = reader.position();
            let first = numbered(objects, (listed, start), leading.take(), Want::Count)?;
            let step = measure(objects, start, entries)?;
            let end = entries
                .checked_mul(step)
                .and_then(|len| start.checked_add(len))
                .ok_or_else(malformed)?;
            each(first, entries)?;
            reader.seek(end);
        }
    } else {
        let mut reader = Reader::new(objects.source(), offset, objects.operation());
        if object_header(&mut reader, objects)?.is_none() {
            return Err(malformed());
        }
        let dictionary = reader
            .value(objects.depth_limit())
            .map_err(|error| malformed_unless_io(error, objects))?
            .dictionary()
            .ok_or_else(malformed)?;
        objects.charge(&mut reader)?;
        if !objects
            .get(dictionary, b"Type")?
            .is_some_and(|kind| kind.is_name(b"XRef"))
        {
            return Err(malformed());
        }
        xref_stream::subsections(objects, dictionary, each)?;
        dictionary
    };
    Ok((
        trailer,
        offset_at(objects, (trailer, None), b"XRefStm")?,
        offset_at(objects, (trailer, None), b"Prev")?,
    ))
}

/// The entry of object `number` in the table at `offset`, else its trailer.
///
/// Unless its first subsection has it, the subsections are held where they fit, so that later
/// lookups read only their entry (ISO 32000-2:2020, 7.5.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged table, trailer or entry, or neither entry nor trailer, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn table_entry(objects: Objects<'_>, offset: u64, number: u32) -> Result<Lookup, PdfError> {
    let malformed = || objects.malformed();
    let room = objects.section_room();
    let mut places: Option<Vec<Place>> = Some(Vec::new());
    let mut found = None;
    let mut first_read = true;
    let mut reader = Reader::new(
        objects.source(),
        offset.saturating_add(u64::try_from(XREF.len()).unwrap_or_default()),
        objects.operation(),
    );
    let ended = loop {
        objects.charge(&mut reader)?;
        let listed = match reader.token()? {
            Token::Keyword(Keyword::Trailer) => {
                let trailer = reader
                    .head(objects.depth_limit())?
                    .dictionary()
                    .ok_or_else(malformed)?;
                objects.charge(&mut reader)?;
                break Some(trailer);
            }
            Token::Integer(first) => u64::try_from(first).ok().ok_or_else(malformed)?,
            Token::ArrayEnd
            | Token::ArrayStart
            | Token::DictionaryEnd
            | Token::DictionaryStart
            | Token::Keyword(_)
            | Token::Name(_)
            | Token::Real(_)
            | Token::Reference(_)
            | Token::String(_) => return Err(malformed()),
        };
        let Token::Integer(count) = reader.token()? else {
            return Err(malformed());
        };
        let entries = u64::try_from(count).ok().ok_or_else(malformed)?;
        reader.skip_white_space()?;
        let start = reader.position();
        let leading = first_read.then_some(offset);
        let first = numbered(objects, (listed, start), leading, Want::Entry(number))?;
        let step = measure(objects, start, entries)?;
        let end = entries
            .checked_mul(step)
            .and_then(|len| start.checked_add(len))
            .ok_or_else(malformed)?;
        if found.is_none()
            && let Some(index) = u64::from(number)
                .checked_sub(first)
                .filter(|index| *index < entries)
        {
            let at = index.saturating_mul(step).saturating_add(start);
            found = Some(read_entry(objects, at, Some(number), step)?);
        }
        if let Some(list) = places.as_mut().filter(|_| entries > 0) {
            if list.len().saturating_add(1).saturating_mul(PLACE) > room {
                places = None;
            } else {
                list.push((first, entries, start, step));
            }
        }
        // Not held, the first subsection that has it wins, as when held; found in the first, a
        // lookup reads no other, and holding would cost more than it saves. Free, it reads on to
        // the trailer, for `XRefStm`.
        if found.is_some_and(|entry| entry.kind != XrefKind::Free)
            && (places.is_none() || first_read)
        {
            break None;
        }
        first_read = false;
        reader.seek(end);
    };
    if let (Some(trailer), Some(list)) = (ended, places) {
        let links = (
            offset_at(objects, (trailer, None), b"XRefStm")?,
            offset_at(objects, (trailer, None), b"Prev")?,
        );
        if let Some(held) = Section::table(trailer, links, list) {
            let _held = objects.keep_section(offset, held);
        }
    }
    match (found, ended) {
        (Some(entry), Some(trailer)) => Ok(table_lookup(entry, trailer)),
        (Some(entry), None) => Ok(Lookup::Entry(entry)),
        (None, Some(trailer)) => Ok(Lookup::Trailer(trailer, 0, 0)),
        (None, None) => Err(malformed()),
    }
}

/// A table's `entry`, with its `trailer` where free, for `XRefStm` (ISO 32000-2:2020, 7.5.8.4).
fn table_lookup(entry: XrefEntry, trailer: At) -> Lookup {
    if entry.kind == XrefKind::Free {
        Lookup::Free(entry, trailer)
    } else {
        Lookup::Entry(entry)
    }
}

/// The trailer of the table at `offset` (ISO 32000-2:2020, 7.5.4 and 7.5.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged table or trailer, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn table_trailer(objects: Objects<'_>, offset: u64) -> Result<At, PdfError> {
    let malformed = || objects.malformed();
    let mut reader = Reader::new(
        objects.source(),
        offset.saturating_add(u64::try_from(XREF.len()).unwrap_or_default()),
        objects.operation(),
    );
    loop {
        objects.charge(&mut reader)?;
        match reader.token()? {
            Token::Keyword(Keyword::Trailer) => {
                return reader
                    .head(objects.depth_limit())?
                    .dictionary()
                    .ok_or_else(malformed);
            }
            Token::Integer(_) => {}
            Token::ArrayEnd
            | Token::ArrayStart
            | Token::DictionaryEnd
            | Token::DictionaryStart
            | Token::Keyword(_)
            | Token::Name(_)
            | Token::Real(_)
            | Token::Reference(_)
            | Token::String(_) => return Err(malformed()),
        }
        let Token::Integer(count) = reader.token()? else {
            return Err(malformed());
        };
        let entries = u64::try_from(count).ok().ok_or_else(malformed)?;
        reader.skip_white_space()?;
        let start = reader.position();
        let step = measure(objects, start, entries)?;
        let end = entries
            .checked_mul(step)
            .and_then(|len| start.checked_add(len))
            .ok_or_else(malformed)?;
        reader.seek(end);
    }
}

/// The newest trailer, with the entries before its damage where damaged, the entries the sections
/// along the `Prev` chain from `newest` declare and one more than the highest object number they
/// declare.
///
/// Trailers' `Size` is not used (ISO 32000-2:2020, 7.5.4, 7.5.6 and 7.5.8).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged section or trailer, a loop in the `Prev` chain or, when strict, table entries not 20 bytes, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
pub(crate) fn walk(
    objects: Objects<'_>,
    newest: u64,
) -> Result<(TrailerAt, u64, u64, bool), PdfError> {
    walk_for(objects, newest, Want::Trailer)
}

/// What the sections along the `Prev` chain hold together.
///
/// The newest trailer, with the entries before its damage where damaged, the sum of what `want`
/// counts, one more than the highest object number declared, and whether they are one table.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged section or trailer, a loop in the `Prev` chain or, when strict, table entries not 20 bytes, [`ErrorCode::Unsupported`] for a stream in an image or unknown filter, [`ErrorCode::LimitExceeded`] past a limit or a field wider than 8 bytes, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
fn walk_for(
    objects: Objects<'_>,
    newest: u64,
    want: Want,
) -> Result<(TrailerAt, u64, u64, bool), PdfError> {
    let mut chain = Chain::new(newest);
    let mut offset = newest;
    let (mut first, mut kept) = (None, None);
    let (mut total, mut size): (u64, u64) = (0, 0);
    loop {
        let Lookup::Trailer(trailer, entries, end) = section(objects, offset, want)? else {
            return Err(objects.malformed());
        };
        total = total.saturating_add(entries);
        size = size.max(end);
        let newest_trailer = *first.get_or_insert(trailer);
        let at_newest = trailer == newest_trailer;
        // The newest trailer damaged: the entries before the damage (ISO 32000-2:2020, 7.5.5).
        let linked = match offset_at(objects, (trailer, None), b"XRefStm") {
            Err(error) if error.code() == ErrorCode::Malformed && at_newest => {
                kept = objects.salvage(trailer)?;
                if kept.is_none() {
                    return Err(error);
                }
                offset_at(objects, (trailer, kept), b"XRefStm")?
            }
            found => found?,
        };
        if let Some(hybrid) = linked {
            let Lookup::Trailer(_, more, beyond) = section(objects, hybrid, want)? else {
                return Err(objects.malformed());
            };
            total = total.saturating_add(more);
            size = size.max(beyond);
        }
        let Some(prev) = offset_at(objects, (trailer, kept.filter(|_| at_newest)), b"Prev")? else {
            let single = at_newest && linked.is_none() && is_table(objects, newest)?;
            return Ok(((newest_trailer, kept), total, size, single));
        };
        chain.step(prev, objects.operation())?;
        offset = prev;
    }
}
