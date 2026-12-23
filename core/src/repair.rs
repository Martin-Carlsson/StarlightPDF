//! Rebuilding a damaged or missing cross-reference table by scanning the file
//! (ISO 32000-2:2020, 7.5.4 and 7.5.7).

use crate::input::Reads;
use crate::limits::{Charge, mapped};
use crate::object_stream;
use crate::objects::{ObjectId, XrefEntry, XrefKind};
use crate::pull::Pull;
use crate::store::{Lengths, Meter, Objects};
use crate::stream::decoder;
use crate::xref::{self, TrailerAt};
use alloc::collections::{BTreeMap, VecDeque};
use core::cell::Cell;
use core::cmp::Reverse;
use core::mem;

use crate::syntax::{
    Input, Keyword, Reader, Token, Value, is_regular, is_white_space, matching, word,
};
use crate::{ErrorCode, PdfError};

/// Bytes after a match a chunk must hold to judge it.
const AHEAD: usize = 16;

/// Bytes kept before each chunk, for reading `number generation` back from `obj`.
const BEHIND: usize = 64;

/// Work of a byte that may start a word, where work is bounded.
const CANDIDATE_WORK: u64 = 2;

/// Bytes read at a time.
const CHUNK: usize = 0x1_0000;

/// Bytes after a stream's data `Length` gives read for `endstream`, while scanning.
const PAST: u64 = 256;

/// Trailer candidates kept, the last found.
const TRAILERS: usize = 16;

/// An object stream's decoded data, each byte past the furthest any reader of it reached taken
/// from `left`, so that reading it twice costs once.
struct Capped<'data> {
    /// The data.
    data: Box<dyn Pull + 'data>,
    /// Bytes pulled.
    end: u64,
    /// The most bytes a reader of the stream pulled.
    furthest: &'data Cell<u64>,
    /// Bytes still allowed.
    left: &'data Cell<u64>,
    /// The operation errors name.
    operation: &'static str,
}

impl Pull for Capped<'_> {
    // Never passes, so each byte is pulled and counted.
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let count = self.data.pull(buf)?;
        self.end = self
            .end
            .saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
        let new = self.end.saturating_sub(self.furthest.get());
        self.furthest.set(self.furthest.get().max(self.end));
        let left = self.left.get().checked_sub(new);
        self.left.set(left.unwrap_or(0));
        left.map(|_| count)
            .ok_or_else(|| PdfError::new(ErrorCode::LimitExceeded, self.operation))
    }
}

/// What a scan of the file found.
pub(crate) struct Found<'policy> {
    /// The bytes it holds, and those of members added, taken from the memory budget.
    charge: Charge<'policy>,
    /// Each object defined in the body, in file order, later ones newer, those replaced dropped
    /// a quarter past the object limit; after [`scan`], the newest of each number, sorted by number.
    entries: Vec<XrefEntry>,
    /// The objects that name `/ObjStm`: where and their ids.
    streams: Vec<(u64, ObjectId)>,
    /// The last [`TRAILERS`] trailer dictionaries: after `trailer`, or objects that name `/XRef`,
    /// in file order.
    trailers: VecDeque<Trailer>,
    /// Whether the file has a `xref` keyword or names `/XRef`.
    xref: bool,
}

impl<'policy> Found<'policy> {
    /// Adds to its entries, sorted by number, the objects of object streams `streams`, at most
    /// `limit`, as [`members`], read through its entries, each where its stream is, unless an
    /// object newer or as new has the number.
    ///
    /// # Errors
    ///
    /// As [`members`]: [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget.
    pub(crate) fn add_members(
        &mut self,
        objects: Objects<'_>,
        streams: &[(u64, ObjectId)],
        limit: u64,
        decoded: (&Cell<u64>, &mut BTreeMap<u64, u64>),
    ) -> Result<(), PdfError> {
        if streams.is_empty() {
            return Ok(());
        }
        let (left, marks) = decoded;
        // Held only until added.
        let mut charge = objects.memory();
        let mut members = members(
            objects.through(&self.entries),
            streams,
            limit,
            (left, marks, &mut self.charge),
            &mut charge,
        )?;
        // The newest of each number; of one stream, the first.
        members
            .sort_unstable_by_key(|&(offset, entry)| (entry.number, Reverse(offset), entry.index));
        members.dedup_by_key(|&mut (_, entry)| entry.number);
        let placed = self.entries.len();
        self.charge
            .reserve(&mut self.entries, members.len(), objects.operation())?;
        for (offset, member) in members {
            let found = self
                .entries
                .get(..placed)
                .unwrap_or_default()
                .binary_search_by_key(&member.number, |entry| entry.number);
            match found {
                Ok(at) => {
                    if let Some(entry) = self.entries.get_mut(at)
                        && entry.offset < offset
                    {
                        *entry = member;
                    }
                }
                Err(_) => self.entries.push(member),
            }
        }
        self.entries.sort_unstable_by_key(|entry| entry.number);
        Ok(())
    }

    /// Its entries.
    pub(crate) fn entries(&self) -> &[XrefEntry] {
        &self.entries
    }

    /// Its entries, and the charge of what it held.
    pub(crate) fn into_entries(self) -> (Vec<XrefEntry>, Charge<'policy>) {
        (self.entries, self.charge)
    }

    /// Keeps what starts at `at` of `bytes`, read from `base`: an object, of at most `limit`
    /// numbers, a trailer, a table or a stream of objects or entries.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] past `limit` numbers.
    fn judge(
        &mut self,
        (bytes, at, base, file_start): (&[u8], usize, u64, bool),
        limit: u64,
        operation: &'static str,
    ) -> Result<(), PdfError> {
        let offset = base.saturating_add(u64::try_from(at).unwrap_or_default());
        // One word can start at each byte: `/` must be followed by `O` or `X`.
        let first = bytes.get(at).copied().unwrap_or(0);
        let second = bytes.get(at.saturating_add(1)).copied().unwrap_or(0);
        let slashed = first == b'/' && matches!(second, b'O' | b'X');
        if first == b'/' && !slashed {
            return Ok(());
        }
        if first == b'o'
            && token_at(bytes, at, b"obj", file_start)
            && let Some((start, id)) = object_id(bytes, at, file_start)
        {
            // A quarter past the limit, only the newest of each number is kept.
            let past = limit.saturating_add(limit.checked_div(4).unwrap_or(0));
            if u64::try_from(self.entries.len()).unwrap_or(u64::MAX) >= past {
                self.entries = newest(mem::take(&mut self.entries));
                self.entries.sort_unstable_by_key(|entry| entry.offset);
                let entries = &self.entries;
                self.streams.retain(|&(place, _)| {
                    entries
                        .binary_search_by_key(&place, |entry| entry.offset)
                        .is_ok()
                });
                if u64::try_from(self.entries.len()).unwrap_or(u64::MAX) > limit {
                    return Err(PdfError::new(ErrorCode::LimitExceeded, operation));
                }
            }
            self.charge.reserve(&mut self.entries, 1, operation)?;
            self.entries.push(XrefEntry {
                generation: id.generation,
                index: 0,
                kind: XrefKind::InUse,
                number: id.number,
                offset: base.saturating_add(u64::try_from(start).unwrap_or_default()),
                stream: 0,
            });
        }
        if first == b't' && token_at(bytes, at, b"trailer", file_start) {
            self.trailer(Trailer::Keyword(offset.saturating_add(7)));
        }
        if first == b'x' && token_at(bytes, at, b"xref", file_start) {
            self.xref = true;
        }
        let last = self.entries.last().copied();
        if slashed
            && token_at(bytes, at, b"/ObjStm", file_start)
            && let Some(entry) = last
            && self
                .streams
                .last()
                .is_none_or(|stream| stream.0 != entry.offset)
        {
            self.charge.reserve(&mut self.streams, 1, operation)?;
            self.streams.push((entry.offset, id_of(entry)));
        }
        if slashed
            && token_at(bytes, at, b"/XRef", file_start)
            && let Some(entry) = last
        {
            self.xref = true;
            let named = matches!(
                self.trailers.back(),
                Some(&Trailer::Stream(place, _)) if place == entry.offset
            );
            if !named {
                self.trailer(Trailer::Stream(entry.offset, id_of(entry)));
            }
        }
        Ok(())
    }

    /// The objects that name `/ObjStm`: where and their ids.
    pub(crate) fn streams(&self) -> &[(u64, ObjectId)] {
        &self.streams
    }

    /// Keeps `candidate`, dropping the oldest past [`TRAILERS`].
    fn trailer(&mut self, candidate: Trailer) {
        if self.trailers.len() >= TRAILERS {
            let _oldest = self.trailers.pop_front();
        }
        self.trailers.push_back(candidate);
    }

    /// Where the last trailer dictionaries may be, in file order.
    pub(crate) const fn trailers(&self) -> &VecDeque<Trailer> {
        &self.trailers
    }

    /// Whether the file has a `xref` keyword or names `/XRef`.
    pub(crate) const fn xref(&self) -> bool {
        self.xref
    }
}

/// What a dictionary found by scanning is taken as.
enum Kind {
    /// `Type` `Catalog`.
    Catalog,
    /// No `Type`, and `Producer` or `Creator`: the document information dictionary of a file
    /// without a trailer (ISO 32000-2:2020, 14.3.3).
    Info,
    /// Neither.
    Other,
}

/// Where a trailer dictionary may be.
#[derive(Clone, Copy)]
pub(crate) enum Trailer {
    /// After the `trailer` keyword at this offset's end.
    Keyword(u64),
    /// The dictionary of the object at this offset, with this id, when of type `XRef`.
    Stream(u64, ObjectId),
}

/// The source up to `end`, so that a damaged object read in it ends where the next starts.
struct Upto<'data> {
    /// Where its bytes end.
    end: u64,
    /// The source.
    reads: Reads<'data>,
}

impl Input for Upto<'_> {
    fn fill(
        &mut self,
        offset: u64,
        buffer: &mut [u8],
        operation: &'static str,
    ) -> Result<usize, PdfError> {
        let room = usize::try_from(self.end.saturating_sub(offset)).unwrap_or(usize::MAX);
        let cut = buffer.len().min(room);
        self.reads
            .read(offset, buffer.get_mut(..cut).unwrap_or_default(), operation)
    }

    fn in_source(&self) -> bool {
        true
    }
}

/// Of `entries`, the catalog and the [`Kind::Info`] dictionary last in the file, none if an object
/// is an encryption dictionary (ISO 32000-2:2020, 7.5.6, 7.5.7, 7.6.1 and 7.7.2).
///
/// A member counts at its stream's offset, then its index; an object is read up to where the next
/// starts; object streams decode at most `left` in all, each from where `marks`, by offset, has
/// it decoded to, none once an encryption dictionary is found.
///
/// # Errors
///
/// Reading, but for damaged or unsupported data, which skips the object or object stream.
pub(crate) fn catalog(
    objects: Objects<'_>,
    entries: &[XrefEntry],
    (left, marks): (&Cell<u64>, &BTreeMap<u64, u64>),
) -> Result<(Option<ObjectId>, Option<ObjectId>), PdfError> {
    let (mut placed, mut members, mut charge) = (Vec::new(), Vec::new(), objects.memory());
    for entry in entries {
        match entry.kind {
            XrefKind::InUse => {
                charge.reserve(&mut placed, 1, objects.operation())?;
                placed.push((entry.offset, id_of(*entry)));
            }
            XrefKind::Compressed => {
                charge.reserve(&mut members, 1, objects.operation())?;
                members.push((entry.stream, entry.index, entry.number));
            }
            XrefKind::Free => {}
        }
    }
    placed.sort_unstable_by_key(|&(offset, _)| offset);
    let (mut last, mut info): (Option<((u64, u32), ObjectId)>, _) = (None, None);
    let mut encrypted = false;
    let ends = placed
        .iter()
        .skip(1)
        .map(|&(offset, _)| offset)
        .chain([u64::MAX]);
    for (&(offset, id), end) in placed.iter().zip(ends) {
        let reads = objects.source();
        let mut reader = Reader::new(Upto { end, reads }, offset, objects.operation());
        let read = xref::object_header(&mut reader, objects).and_then(|header| {
            if header == Some((i64::from(id.number), i64::from(id.generation))) {
                kinds(objects, &mut reader)
            } else {
                Ok((Kind::Other, false))
            }
        });
        match read {
            Ok((kind, encryption)) => {
                match kind {
                    Kind::Catalog => last = Some(((offset, 0), id)),
                    Kind::Info => info = Some(((offset, 0), id)),
                    Kind::Other => {}
                }
                encrypted |= encryption;
            }
            Err(error) if skipped(&error) => {}
            Err(error) => return Err(error),
        }
    }
    if encrypted {
        return Ok((None, None));
    }
    members.sort_unstable();
    for group in members.chunk_by(|one, two| one.0 == two.0) {
        let Some(&stream) = group
            .first()
            .and_then(|&(number, _, _)| {
                entries
                    .binary_search_by_key(&number, |entry| entry.number)
                    .ok()
            })
            .and_then(|at| entries.get(at))
        else {
            continue;
        };
        let furthest = Cell::new(marks.get(&stream.offset).copied().unwrap_or(0));
        match stream_catalog(objects, stream, group, (left, &furthest)) {
            Ok(both) => {
                for (found, kept) in both.into_iter().zip([&mut last, &mut info]) {
                    if let Some((index, id)) = found
                        && kept.is_none_or(|(at, _)| at < (stream.offset, index))
                    {
                        *kept = Some(((stream.offset, index), id));
                    }
                }
            }
            Err(error) if skipped(&error) => {}
            Err(error) => return Err(error),
        }
    }
    Ok((last.map(|(_, id)| id), info.map(|(_, id)| id)))
}

/// The id of `entry`.
const fn id_of(entry: XrefEntry) -> ObjectId {
    ObjectId {
        generation: entry.generation,
        number: entry.number,
    }
}

/// Of the dictionary `reader` reads next, if one: its [`Kind`], whether it has a name `Filter`,
/// and `U`, `Recipients` or `CF`, and its `Length`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged syntax; reading, as [`Reader::value`].
fn keys<I>(
    objects: Objects<'_>,
    reader: &mut Reader<I>,
) -> Result<Option<(Kind, bool, Option<Value>)>, PdfError>
where
    I: Input,
{
    if reader.token()? != Token::DictionaryStart {
        return Ok(None);
    }
    let (mut catalog, mut filter, mut keys, mut length) = (None, false, false, None);
    let mut made = false;
    loop {
        let token = reader.token()?;
        if token == Token::DictionaryEnd {
            break;
        }
        let Token::Name(key) = token else {
            return Err(objects.malformed());
        };
        let value = reader.value(objects.depth_limit())?;
        match key.as_slice() {
            b"Type" => catalog = Some(value.is_name(b"Catalog")),
            b"Filter" => filter = matches!(value, Value::Name(_)),
            b"U" | b"Recipients" | b"CF" => keys = true,
            b"Length" => length = Some(value),
            b"Producer" | b"Creator" => made = true,
            _ => {}
        }
    }
    let kind = match catalog {
        Some(true) => Kind::Catalog,
        None if made => Kind::Info,
        Some(false) | None => Kind::Other,
    };
    Ok(Some((kind, filter && keys, length)))
}

/// The [`Kind`] of the dictionary `reader` reads next, [`Kind::Other`] for a stream or none, and
/// whether it is an encryption dictionary: a name `Filter`, and `U`, `Recipients` or `CF`
/// (ISO 32000-2:2020, 7.6.1 and 7.7.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged syntax; reading, as [`Reader::value`].
fn kinds<I>(objects: Objects<'_>, reader: &mut Reader<I>) -> Result<(Kind, bool), PdfError>
where
    I: Input,
{
    let Some((kind, encryption, _)) = keys(objects, reader)? else {
        return Ok((Kind::Other, false));
    };
    let stream = reader.next_token()? == Some(Token::Keyword(Keyword::Stream));
    Ok((
        if stream { Kind::Other } else { kind },
        encryption && !stream,
    ))
}

/// The integer a stream's `Length` `value` is or refers to (ISO 32000-2:2020, 7.3.8.2).
///
/// A referred object is the newest of its number in `by_number`, made of `entries`, the objects
/// found in file order, when first needed, read in `entries` once into `lengths`; both charged to
/// `charge`.
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] out of work,
/// [`ErrorCode::BudgetExceeded`] past the memory budget; damage is `None`.
fn length(
    objects: Objects<'_>,
    value: Option<&Value>,
    (entries, by_number): (&[XrefEntry], &mut Option<Vec<XrefEntry>>),
    (lengths, charge): (&mut BTreeMap<u32, Option<u64>>, &mut Charge<'_>),
) -> Result<Option<u64>, PdfError> {
    let id = match value {
        Some(&Value::Integer(bytes)) => return Ok(u64::try_from(bytes).ok()),
        Some(&Value::Reference(id)) => id,
        Some(_) | None => return Ok(None),
    };
    if by_number.is_none() {
        let mut copy = Vec::new();
        charge.reserve(&mut copy, entries.len(), objects.operation())?;
        copy.extend_from_slice(entries);
        *by_number = Some(newest(copy));
    }
    let sorted = by_number.as_deref().unwrap_or_default();
    let Some(defined) = sorted
        .binary_search_by_key(&id.number, |entry| entry.number)
        .ok()
        .and_then(|at| sorted.get(at))
        .filter(|entry| entry.generation == id.generation)
    else {
        return Ok(None);
    };
    if let Some(&known) = lengths.get(&id.number) {
        return Ok(known);
    }
    let at = entries.partition_point(|entry| entry.offset < defined.offset);
    let read = upto(objects, entries, at).and_then(|reader| {
        reader.map_or(Ok(Value::Null), |mut found| {
            found.value(objects.depth_limit())
        })
    });
    let bytes = match read {
        Ok(found) => found.integer().and_then(|bytes| u64::try_from(bytes).ok()),
        Err(error) if unreadable(objects, &error) => None,
        Err(error) => return Err(error),
    };
    charge.take(mapped::<u32, Option<u64>>(1), objects.operation())?;
    let _old = lengths.insert(id.number, bytes);
    Ok(bytes)
}

/// The objects of object streams `streams`, each placed where its stream is, at most `limit`; a
/// stream that cannot be read is left out, a deviation (ISO 32000-2:2020, 7.5.7).
///
/// Each stream is read up to where the next of `streams` starts, past headers in its dictionary,
/// and decodes at most `left` in all, how far kept in `marks` by offset, charged to `kept`; the
/// objects are charged to `charge`.
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget; other failures leave the stream out.
fn members(
    objects: Objects<'_>,
    streams: &[(u64, ObjectId)],
    limit: u64,
    (left, marks, kept): (&Cell<u64>, &mut BTreeMap<u64, u64>, &mut Charge<'_>),
    charge: &mut Charge<'_>,
) -> Result<Vec<(u64, XrefEntry)>, PdfError> {
    let (mut sorted, mut held) = (Vec::new(), objects.memory());
    held.reserve(&mut sorted, streams.len(), objects.operation())?;
    sorted.extend(streams.iter().map(|&(offset, id)| XrefEntry {
        generation: id.generation,
        index: 0,
        kind: XrefKind::InUse,
        number: id.number,
        offset,
        stream: 0,
    }));
    sorted.sort_unstable_by_key(|entry| entry.offset);
    let mut entries = Vec::new();
    for &(offset, id) in streams {
        let room = limit.saturating_sub(u64::try_from(entries.len()).unwrap_or(u64::MAX));
        let at = sorted.partition_point(|entry| entry.offset < offset);
        let furthest = Cell::new(marks.get(&offset).copied().unwrap_or(0));
        let read = match numbers(objects, (&sorted, at), room, (left, &furthest)) {
            Err(error)
                if matches!(
                    error.code(),
                    ErrorCode::Io | ErrorCode::LimitExceeded | ErrorCode::BudgetExceeded
                ) =>
            {
                return Err(error);
            }
            Err(_) => {
                objects.deviation("7.5.7", "object stream unreadable", Some(id.number), None)?;
                Vec::new()
            }
            Ok(read) => read,
        };
        if !marks.contains_key(&offset) {
            kept.take(mapped::<u64, u64>(1), objects.operation())?;
        }
        let _old = marks.insert(offset, furthest.get());
        charge.reserve(&mut entries, read.len(), objects.operation())?;
        for (number, index) in read.into_iter().zip(0_u32..) {
            entries.push((
                offset,
                XrefEntry {
                    generation: 0,
                    index,
                    kind: XrefKind::Compressed,
                    number,
                    offset: 0,
                    stream: id.number,
                },
            ));
        }
    }
    Ok(entries)
}

/// The newest entry of each object number in `entries`, objects found, sorted by number.
fn newest(mut entries: Vec<XrefEntry>) -> Vec<XrefEntry> {
    // No two objects found start at one offset, so no two keys are equal.
    entries.sort_unstable_by_key(|entry| (entry.number, Reverse(entry.offset)));
    entries.dedup_by_key(|entry| entry.number);
    entries
}

/// The object numbers, at most `limit`, in the object stream `entries`, the objects found in file
/// order, holds at `at`, none if no object stream.
///
/// It is read up to where the next starts; the bytes decoded past `furthest` are taken from
/// `left`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or data, a key the cipher does not take or, when strict, a crypt filter missing from `CF`, [`ErrorCode::Unsupported`] for an unknown filter, an object stream in an unknown filter or a crypt filter it cannot use, [`ErrorCode::LimitExceeded`] for more than `limit` objects, past `left`, a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
fn numbers(
    objects: Objects<'_>,
    (entries, at): (&[XrefEntry], usize),
    limit: u64,
    (left, furthest): (&Cell<u64>, &Cell<u64>),
) -> Result<Vec<u32>, PdfError> {
    let mut reader = upto(objects, entries, at)?.ok_or_else(|| objects.malformed())?;
    objects.bound(&mut reader);
    let id = entries
        .get(at)
        .map(|&entry| id_of(entry))
        .ok_or_else(|| objects.malformed())?;
    let dictionary = reader
        .value(objects.depth_limit())?
        .dictionary()
        .ok_or_else(|| objects.malformed())?;
    if !objects
        .get(dictionary, b"Type")?
        .is_some_and(|kind| kind.is_name(b"ObjStm"))
    {
        return Ok(Vec::new());
    }
    let (start, length) =
        objects.extent(&mut reader, dictionary, Lengths::Body, Some(id.number))?;
    let data = Box::new(Capped {
        data: decoder(objects, Some(id), start, length, dictionary, false)?,
        end: 0,
        furthest,
        left,
        operation: objects.operation(),
    });
    object_stream::numbers(objects, data, dictionary, limit)
}

/// `number generation` ending right before `end` in `bytes`, white-space between and a
/// delimiter or the file's start before; and where it starts.
fn object_id(bytes: &[u8], end: usize, file_start: bool) -> Option<(usize, ObjectId)> {
    let digits_before = |to: usize| {
        let from = bytes
            .get(..to)?
            .iter()
            .rposition(|byte| !byte.is_ascii_digit())
            .map_or(0, |at| at.saturating_add(1));
        let value = bytes
            .get(from..to)
            .filter(|digits| !digits.is_empty() && digits.len() <= 10)?
            .iter()
            .try_fold(0_u64, |value, digit| {
                value
                    .checked_mul(10)?
                    .checked_add(u64::from(digit.wrapping_sub(b'0')))
            })?;
        Some((from, value))
    };
    let space_before = |to: usize| {
        let from = bytes
            .get(..to)?
            .iter()
            .rposition(|byte| !is_white_space(*byte))
            .map_or(0, |at| at.saturating_add(1));
        (from < to).then_some(from)
    };
    let (generation_start, generation) = digits_before(space_before(end)?)?;
    let (start, number) = digits_before(space_before(generation_start)?)?;
    let delimited = start.checked_sub(1).map_or(file_start, |before| {
        bytes.get(before).is_some_and(|byte| !is_regular(*byte))
    });
    delimited.then_some(())?;
    Some((
        start,
        ObjectId {
            generation: u16::try_from(generation).ok()?,
            number: u32::try_from(number).ok()?,
        },
    ))
}

/// Where the data of the stream `entries`, the objects found in file order, holds at `at` lies,
/// as reading it gives it; none for no stream (ISO 32000-2:2020, 7.3.8).
///
/// `Length` is resolved through `by_number` into `lengths`, as [`length`]; `endstream` after it is
/// looked for in [`PAST`] bytes.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for damaged syntax or no `endstream`, [`ErrorCode::Io`] if the source
/// fails, [`ErrorCode::LimitExceeded`] out of work, [`ErrorCode::BudgetExceeded`] past the memory
/// budget.
fn range(
    objects: Objects<'_>,
    (entries, at): (&[XrefEntry], usize),
    by_number: &mut Option<Vec<XrefEntry>>,
    lengths: (&mut BTreeMap<u32, Option<u64>>, &mut Charge<'_>),
    size: u64,
) -> Result<Option<(u64, u64)>, PdfError> {
    let Some(mut reader) = upto(objects, entries, at)? else {
        return Ok(None);
    };
    let Some((_, _, value)) = keys(objects, &mut reader)? else {
        return Ok(None);
    };
    let (start, _) = reader.stream_start()?;
    let bytes = length(objects, value.as_ref(), (entries, by_number), lengths)?;
    let reads = objects.source();
    let end = start
        .saturating_add(bytes.unwrap_or(0))
        .saturating_add(PAST);
    let data_end = match objects.length_end(Upto { end, reads }, start, bytes, size)? {
        Some((found, _)) => found,
        None => objects.find_endstream(start, size)?,
    };
    Ok(Some((start, data_end)))
}

/// Where the data of each stream of `entries`, the objects found in file order, lies, as reading
/// it gives it, in file order; an object inside data found is not read (ISO 32000-2:2020, 7.3.8).
///
/// The result is charged to `charge`.
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] out of work,
/// [`ErrorCode::BudgetExceeded`] past the memory budget.
fn ranges(
    objects: Objects<'_>,
    entries: &[XrefEntry],
    charge: &mut Charge<'_>,
) -> Result<Vec<(u64, u64)>, PdfError> {
    let size = objects.source().size(objects.operation())?;
    let (mut by_number, mut lengths, mut held) = (None, BTreeMap::new(), objects.memory());
    let mut ranges: Vec<(u64, u64)> = Vec::new();
    for (at, entry) in entries.iter().enumerate() {
        if ranges.last().is_some_and(|&(_, end)| entry.offset < end) {
            continue;
        }
        match range(
            objects,
            (entries, at),
            &mut by_number,
            (&mut lengths, &mut held),
            size,
        ) {
            Ok(Some(found)) => {
                charge.reserve(&mut ranges, 1, objects.operation())?;
                ranges.push(found);
            }
            Ok(None) => {}
            Err(error) if unreadable(objects, &error) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(ranges)
}

/// Scans the file outside stream data for `number generation obj`, `trailer`, `xref`, `/ObjStm`
/// and `/XRef`, keeping at most `limit` objects (ISO 32000-2:2020, 7.3.8, 7.3.10, 7.5.4, 7.5.5,
/// 7.5.7 and 7.5.8).
///
/// The entries found are the newest of each number, sorted by number; what it holds is charged
/// to `charge`.
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past `limit` objects or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget.
pub(crate) fn scan<'policy>(
    objects: Objects<'_>,
    charge: Charge<'policy>,
    limit: u64,
) -> Result<Found<'policy>, PdfError> {
    let mut held = objects.memory();
    let first = scan_outside(objects, objects.memory(), limit, &[])?;
    let ranges = ranges(objects, &first.entries, &mut held)?;
    drop(first);
    let mut found = scan_outside(objects, charge, limit, &ranges)?;
    found.entries = newest(mem::take(&mut found.entries));
    if u64::try_from(found.entries.len()).unwrap_or(u64::MAX) > limit {
        return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
    }
    Ok(found)
}

/// As [`scan`], outside `ranges`, sorted and disjoint, in file order.
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past `limit` objects or out of work, [`ErrorCode::BudgetExceeded`] past the memory budget.
fn scan_outside<'policy>(
    objects: Objects<'_>,
    charge: Charge<'policy>,
    limit: u64,
    mut ranges: &[(u64, u64)],
) -> Result<Found<'policy>, PdfError> {
    let source = objects.source();
    let size = source.size(objects.operation())?;
    let mut found = Found {
        charge,
        entries: Vec::new(),
        streams: Vec::new(),
        trailers: VecDeque::new(),
        xref: false,
    };
    let mut buffer = vec![0; CHUNK];
    let mut base: u64 = 0;
    let mut next: u64 = 0;
    loop {
        let count = source.read(base, &mut buffer, objects.operation())?;
        let bytes = buffer.get(..count).unwrap_or_default();
        let at_end = base.saturating_add(u64::try_from(count).unwrap_or(u64::MAX)) >= size
            || count < buffer.len();
        let judged = if at_end {
            count
        } else {
            count.saturating_sub(AHEAD)
        };
        let from = usize::try_from(next.saturating_sub(base)).unwrap_or(usize::MAX);
        let file_start = base == 0;
        let mut at = from;
        let mut candidates = 0_u64;
        let mut jump = None;
        loop {
            // Eight bytes at a time while none starts a word.
            while let Some(group) = bytes.get(at..judged).and_then(<[u8]>::first_chunk) {
                let word = word(*group);
                if matching(word, b'o')
                    | matching(word, b't')
                    | matching(word, b'x')
                    | matching(word, b'/')
                    != 0
                {
                    break;
                }
                at = at.wrapping_add(8);
            }
            let Some(skip) = bytes.get(at..judged).and_then(|rest| {
                rest.iter()
                    .position(|byte| matches!(byte, b'o' | b't' | b'x' | b'/'))
            }) else {
                break;
            };
            at = at.saturating_add(skip);
            // Inside a range, on from its end.
            let offset = base.saturating_add(u64::try_from(at).unwrap_or(u64::MAX));
            let passed = ranges.partition_point(|&(_, end)| end <= offset);
            ranges = ranges.get(passed..).unwrap_or_default();
            if let Some(&(start, end)) = ranges.first()
                && start <= offset
            {
                match usize::try_from(end.saturating_sub(base)) {
                    Ok(to) if to < judged => {
                        at = to;
                        continue;
                    }
                    Ok(_) | Err(_) => {
                        jump = Some(end);
                        break;
                    }
                }
            }
            candidates = candidates.saturating_add(1);
            found.judge((bytes, at, base, file_start), limit, objects.operation())?;
            at = at.saturating_add(1);
        }
        // Each candidate examined, beside the bytes read.
        if let Some(work) = objects.work() {
            work.take(
                candidates.saturating_mul(CANDIDATE_WORK),
                objects.operation(),
            )?;
        }
        if at_end {
            return Ok(found);
        }
        next =
            jump.unwrap_or_else(|| base.saturating_add(u64::try_from(judged).unwrap_or_default()));
        base = next.saturating_sub(u64::try_from(BEHIND).unwrap_or_default());
    }
}

/// Whether the catalog search skips what failed with `error`: damaged or unsupported data.
const fn skipped(error: &PdfError) -> bool {
    matches!(error.code(), ErrorCode::Malformed | ErrorCode::Unsupported)
}

/// The last of `members` of object stream `stream` of [`Kind::Catalog`], and of [`Kind::Info`]:
/// its index and id (ISO 32000-2:2020, 7.5.7).
///
/// Each member is a stream number, index and object number, in index order; the bytes decoded past
/// `furthest` are taken from `left`.
///
/// # Errors
///
/// Reading the object stream, as [`numbers`]; [`ErrorCode::LimitExceeded`] past `left`; a member
/// of damaged data is skipped.
fn stream_catalog(
    objects: Objects<'_>,
    stream: XrefEntry,
    members: &[(u32, u32, u32)],
    (left, furthest): (&Cell<u64>, &Cell<u64>),
) -> Result<[Option<(u32, ObjectId)>; 2], PdfError> {
    let id = id_of(stream);
    let mut reader = objects.direct(stream.offset, id)?;
    let dictionary = reader
        .value(objects.depth_limit())?
        .dictionary()
        .ok_or_else(|| objects.malformed())?;
    let (start, length) =
        objects.extent(&mut reader, dictionary, Lengths::Body, Some(id.number))?;
    let data = || -> Result<Box<dyn Pull + '_>, PdfError> {
        Ok(Box::new(Capped {
            data: decoder(objects, Some(id), start, length, dictionary, false)?,
            end: 0,
            furthest,
            left,
            operation: objects.operation(),
        }))
    };
    let mut sequence = object_stream::sequence(objects, (data()?, data()?), dictionary, id.number)?;
    let (mut last, mut info) = (None, None);
    for &(_, index, number) in members {
        let read = sequence.member(objects, number, index).and_then(|member| {
            member.map_or(Ok((Kind::Other, false)), |mut at| kinds(objects, &mut at))
        });
        let member = ObjectId {
            generation: 0,
            number,
        };
        match read {
            Ok((Kind::Catalog, _)) => last = Some((index, member)),
            Ok((Kind::Info, _)) => info = Some((index, member)),
            Ok((Kind::Other, _)) => {}
            Err(error) if skipped(&error) => {}
            Err(error) => return Err(error),
        }
    }
    Ok([last, info])
}

/// Whether `bytes` holds `word` at `at` as a whole token: delimited before (unless `word` starts
/// with `/`) and after.
fn token_at(bytes: &[u8], at: usize, word: &[u8], file_start: bool) -> bool {
    let after = at.saturating_add(word.len());
    bytes.get(at..after) == Some(word)
        && bytes.get(after).is_none_or(|byte| !is_regular(*byte))
        && (word.first() == Some(&b'/')
            || at.checked_sub(1).map_or(file_start, |before| {
                bytes.get(before).is_some_and(|byte| !is_regular(*byte))
            }))
}

/// The last of `trailers` that is a dictionary with `Root`, else the last that is a dictionary,
/// with the entries before its damage where damaged.
///
/// A damaged one reads as those entries, and without `Root` is left out (ISO 32000-2:2020, 7.5.5).
///
/// # Errors
///
/// [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget;
/// other failures skip the candidate.
pub(crate) fn trailer(
    objects: Objects<'_>,
    trailers: &VecDeque<Trailer>,
) -> Result<Option<TrailerAt>, PdfError> {
    let mut fallback = None;
    for &candidate in trailers.iter().rev() {
        let read = match candidate {
            Trailer::Keyword(offset) => {
                let mut reader = Reader::new(objects.source(), offset, objects.operation());
                reader.head(objects.depth_limit())
            }
            Trailer::Stream(offset, id) => objects
                .direct(offset, id)
                .and_then(|mut reader| reader.head(objects.depth_limit())),
        };
        let at = match read {
            Ok(Value::Dictionary(at)) => at,
            Err(error) if matches!(error.code(), ErrorCode::Io | ErrorCode::BudgetExceeded) => {
                return Err(error);
            }
            Ok(_) | Err(_) => continue,
        };
        if let Trailer::Stream(..) = candidate {
            match objects.get(at, b"Type") {
                Ok(Some(name)) if name.is_name(b"XRef") => {}
                Err(error) if error.code() == ErrorCode::BudgetExceeded => return Err(error),
                Ok(_) | Err(_) => continue,
            }
        }
        let (mut root, mut kept) = (objects.get(at, b"Root"), None);
        if root
            .as_ref()
            .is_err_and(|error| error.code() == ErrorCode::Malformed)
        {
            match objects.salvage(at) {
                Ok(None) => {}
                Ok(Some(count)) => {
                    kept = Some(count);
                    root = objects.get_kept(at, b"Root", kept);
                }
                Err(error) => root = Err(error),
            }
        }
        match root {
            Ok(Some(_)) => return Ok(Some((at, kept))),
            Err(error) if matches!(error.code(), ErrorCode::Io | ErrorCode::BudgetExceeded) => {
                return Err(error);
            }
            // Damaged without it: the catalog is found by scanning.
            Ok(None) if kept.is_some() => {}
            Ok(None) | Err(_) => {
                fallback = fallback.or(Some((at, None)));
            }
        }
    }
    Ok(fallback)
}

/// Whether finding stream data skips what failed with `error`: damaged or unsupported data, or a
/// limit but the work.
fn unreadable(objects: Objects<'_>, error: &PdfError) -> bool {
    skipped(error)
        || (error.code() == ErrorCode::LimitExceeded
            && !objects.work().is_some_and(Meter::exhausted))
}

/// A reader of the object `entries`, the objects found in file order, holds at `at`, past its
/// header, up to where the next starts; none for another header.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged header, [`ErrorCode::Io`] if the source fails,
/// [`ErrorCode::LimitExceeded`] out of work.
fn upto<'data>(
    objects: Objects<'data>,
    entries: &[XrefEntry],
    at: usize,
) -> Result<Option<Reader<Upto<'data>>>, PdfError> {
    let Some(&entry) = entries.get(at) else {
        return Ok(None);
    };
    let end = entries
        .get(at.saturating_add(1))
        .map_or(u64::MAX, |next| next.offset);
    let reads = objects.source();
    let mut reader = Reader::new(Upto { end, reads }, entry.offset, objects.operation());
    let header = xref::object_header(&mut reader, objects)?;
    let id = (i64::from(entry.number), i64::from(entry.generation));
    Ok((header == Some(id)).then_some(reader))
}
