//! Stream data: opened, read whole or in parts, and kept (ISO 32000-2:2020, 7.3.8, 7.4).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::rc::Rc;
use core::ops::Deref;

use crate::overlay::Object;
use crate::pull::{self, Held, Pull};
use crate::render::data::object::copied;
use crate::render::data::{Resolved, entry, items, name, wide};
use crate::render::job::{self, Job, Pace};
use crate::render::lent::Yielding;
use crate::render::{OPERATION, allocate};
use crate::stream::{self, Opened};
use crate::{ErrorCode, PdfError};

/// The entries of a stream's dictionary that decoding its data reads (ISO 32000-2:2020, 7.3.8.2).
const DECODING: [&[u8]; 7] = [
    b"DL",
    b"DecodeParms",
    b"F",
    b"FDecodeParms",
    b"FFilter",
    b"Filter",
    b"Length",
];

/// Bytes counted for the bookkeeping of one stream held, beside its data.
const ENTRY: usize = 64;

/// The most bytes of data read whole that grow as they are read, by doubling; longer data is
/// measured first.
const GROWN: u64 = 0x10_0000;

/// The most numbers of streams known to open as content.
const OPENED: usize = 4096;

/// The bytes one decoding stage left open holds: its window and buffers.
const STAGE: u64 = 0xC000;

/// Bytes read at a time.
const STEP: usize = 4096;

/// Bytes shared apart from their count, so that what watches them does not keep them.
pub(crate) struct Bytes(Vec<u8>);

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl Deref for Bytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.0
    }
}

/// [`Chunks`] read in order.
pub(crate) struct Chunked {
    /// The next byte of the part.
    at: usize,
    /// The bytes.
    chunks: Rc<Chunks>,
    /// The part read.
    part: usize,
}

impl Chunked {
    /// Reads `chunks` from the first.
    pub(crate) const fn new(chunks: Rc<Chunks>) -> Self {
        Self {
            at: 0,
            chunks,
            part: 0,
        }
    }
}

impl Pull for Chunked {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let mut filled = 0;
        while let Some(part) = self.chunks.parts.get(self.part) {
            let mut rest = part.get(self.at..).unwrap_or_default();
            let into = buf.get_mut(filled..).unwrap_or_default();
            if into.is_empty() {
                break;
            }
            let count = rest.pull(into)?;
            filled = filled.saturating_add(count);
            self.at = self.at.saturating_add(count);
            if self.at >= part.len() {
                (self.part, self.at) = (self.part.saturating_add(1), 0);
            }
        }
        Ok(filled)
    }
}

/// Bytes held in parts, each allocated once.
pub(crate) struct Chunks {
    /// The bytes held.
    length: usize,
    /// The parts.
    parts: Vec<Vec<u8>>,
}

impl Chunks {
    /// The bytes they take.
    pub(crate) fn bytes(&self) -> u64 {
        self.parts.iter().map(|part| wide(part.capacity())).fold(
            wide(size_of_val(self.parts.as_slice())),
            u64::saturating_add,
        )
    }

    /// Them as one, shared and counted while alive.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::LimitExceeded`] if it does not fit or work runs out, [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
    pub(crate) fn joined(&self, job: &Job<'_>) -> Result<Rc<Bytes>, PdfError> {
        job.fits(wide(self.length))?;
        let mut all = allocate::room(self.length, OPERATION)?;
        for part in &self.parts {
            all.extend_from_slice(part);
        }
        let shared = Rc::new(Bytes(all));
        job.lend(&shared, wide(self.length))?;
        Ok(shared)
    }
}

/// A stream's data, which checks progress as it is read.
struct Paced<'doc> {
    /// Alive while the bytes its reader holds are counted.
    _lent: Option<Rc<()>>,
    /// The data.
    data: Box<dyn Pull + 'doc>,
    /// The progress.
    pace: &'doc Pace<'doc>,
}

impl Pull for Paced<'_> {
    fn pass(&mut self, count: u64) -> Result<u64, PdfError> {
        self.data.pass(count)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let count = self.data.pull(buf)?;
        self.pace.check()?;
        Ok(count)
    }
}

/// Data read to its end.
enum Read {
    /// Held, grown to at most [`GROWN`] bytes.
    Grown(Vec<u8>),
    /// Longer, measured: its size.
    Measured(usize),
}

/// Opens data again from its start.
pub(crate) type Reopen<'data> = dyn Fn() -> Result<Box<dyn Pull + 'data>, PdfError> + 'data;

/// The start of a stream read ahead, then the rest of it.
struct Resumed<'doc> {
    /// Alive while what it holds is counted: its start and its decoding stages.
    _lent: Option<Rc<()>>,
    /// The start.
    head: Held<Vec<u8>>,
    /// The rest.
    rest: Box<dyn Pull + 'doc>,
}

impl Pull for Resumed<'_> {
    fn pass(&mut self, _count: u64) -> Result<u64, PdfError> {
        Ok(0)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        match self.head.pull(buf)? {
            0 => self.rest.pull(buf),
            count => Ok(count),
        }
    }
}

/// Small streams, decoded, by object number.
#[derive(Default)]
pub(crate) struct Streams {
    /// Their data.
    held: BTreeMap<u32, Rc<[u8]>>,
    /// Streams of any size that opened as content.
    opened: BTreeSet<u32>,
    /// The bytes held.
    size: usize,
    /// Larger streams held whole for the passes after the first, kept while there is room; none
    /// where there was no room.
    whole: Yielding<BTreeMap<u32, Option<Rc<Bytes>>>>,
}

impl Streams {
    /// Whether the stream `number` opened as content.
    pub(crate) fn opened(&self, number: u32) -> bool {
        self.opened.contains(&number)
    }
}

/// All of `data` after `spare` zeros, charged to the decoded limit; `again` opens it anew. More
/// than `most` bytes fail as [`past`] tells.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] or [`ErrorCode::Malformed`] past `most` bytes, as [`past`] tells, [`ErrorCode::Malformed`] if `again` reads less, else those of reading and holding the data: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn all(
    job: &Job<'_>,
    data: &mut dyn Pull,
    again: &Reopen<'_>,
    (most, spare): (u64, usize),
) -> Result<Vec<u8>, PdfError> {
    match read(job, data, (most, spare))? {
        Read::Grown(mut bytes) => {
            // Doubling left up to as much again unused: a copy of at most `GROWN` bytes.
            bytes.shrink_to_fit();
            Ok(bytes)
        }
        Read::Measured(size) => {
            let mut found = allocate::room(size, OPERATION)?;
            found.resize(size, 0);
            filled(job, again, found.get_mut(spare..).unwrap_or_default())?;
            Ok(found)
        }
    }
}

/// All of `data` in parts of at most [`GROWN`] bytes, read once, each part charged to the decoded
/// limit beside those before; more than `most` bytes fail as [`past`] tells.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] or [`ErrorCode::Malformed`] past `most` bytes, as [`past`] tells, else those of reading and holding the data: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn chunked(job: &Job<'_>, data: &mut dyn Pull, most: u64) -> Result<Chunks, PdfError> {
    let (first, ended) = gathered(job, data, most.min(GROWN), 0)?;
    let (mut length, mut held) = (first.len(), wide(first.capacity()));
    let mut parts = vec![first];
    if ended {
        return Ok(Chunks { length, parts });
    }
    if most <= GROWN {
        return Err(past(job, most));
    }
    let size = usize::try_from(GROWN).map_err(|_error| job.limit())?;
    loop {
        job.fits(held.saturating_add(GROWN))?;
        let mut part = allocate::room(size, OPERATION)?;
        part.resize(size, 0);
        let count = pull::fill(data, &mut part)?;
        if count == 0 {
            break;
        }
        part.truncate(count);
        (length, held) = (length.saturating_add(count), held.saturating_add(GROWN));
        if wide(length) > most {
            return Err(past(job, most));
        }
        parts.push(part);
        if count < size {
            break;
        }
    }
    Ok(Chunks { length, parts })
}

/// The data of `stream` up to an image filter, with that filter, its bytes counted as work; a
/// new reader at each call.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for other than a stream, else as [`stream::opened`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn coded<'doc>(job: &Job<'doc>, stream: &Resolved) -> Result<Opened<'doc>, PdfError> {
    // Only what decoding reads is copied, not the rest of the dictionary.
    let Object::Stream(ref listed, ref shared) = *stream.value else {
        return Err(job.objects.malformed());
    };
    let open = || {
        let wanted = listed
            .iter()
            .filter(|pair| DECODING.contains(&pair.0.as_slice()))
            .cloned()
            .collect();
        let copy = copied(job, Object::Stream(wanted, shared.clone()))?;
        let Object::Stream(entries, data) = copy else {
            return Err(job.objects.malformed());
        };
        stream::opened(job.objects, &job.overlay, (entries, data))
    };
    let mut opened = match open() {
        // The room reads were told may be taken by what is kept for reuse: it gives way, once.
        Err(error) if error.code() == ErrorCode::LimitExceeded && !error.is_unended() => {
            job.give_way()?;
            open()?
        }
        other => other?,
    };
    // What its reader holds whole counts while the reader is alive.
    let lent = if opened.held > 0 {
        let token = Rc::new(());
        job.lend(&token, opened.held)?;
        Some(token)
    } else {
        None
    };
    // Reading checks progress too, so that a long read can be cancelled.
    opened.data = Box::new(Paced {
        _lent: lent,
        data: opened.data,
        pace: job.pace,
    });
    Ok(opened)
}

/// The data of `stream` as content, whose data must not end at an image filter, its bytes
/// counted as work; a new reader at each call.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] where it ends at an image filter, else as [`coded`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn content<'doc>(
    job: &Job<'doc>,
    stream: &Resolved,
) -> Result<Box<dyn Pull + 'doc>, PdfError> {
    let found = coded(job, stream)?;
    if found.image.is_some() {
        return Err(job.objects.malformed());
    }
    Ok(found.data)
}

/// Fills `room` from the start of the data `again` opens.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] if the data is shorter, else the errors of opening and reading it: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn filled(job: &Job<'_>, again: &Reopen<'_>, room: &mut [u8]) -> Result<(), PdfError> {
    if pull::fill(&mut again()?, room)? < room.len() {
        // It was longer when measured.
        return Err(job.objects.malformed());
    }
    Ok(())
}

/// `data` after `spare` zeros, up to its end or one byte past `most`; whether it ended. The
/// room doubles, each counted, so that what grows is copied, at most `most` bytes.
///
/// # Errors
///
/// Those of reading and holding the data: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn gathered(
    job: &Job<'_>,
    data: &mut dyn Pull,
    most: u64,
    spare: usize,
) -> Result<(Vec<u8>, bool), PdfError> {
    let ceiling = usize::try_from(most)
        .unwrap_or(usize::MAX)
        .saturating_add(spare)
        .saturating_add(1);
    let mut bytes = allocate::room(spare, OPERATION)?;
    bytes.resize(spare, 0);
    let mut scratch = vec![0; STEP];
    loop {
        let wanted = ceiling.saturating_sub(bytes.len()).min(STEP);
        if wanted == 0 {
            return Ok((bytes, false));
        }
        let count = data.pull(scratch.get_mut(..wanted).unwrap_or_default())?;
        if count == 0 {
            return Ok((bytes, true));
        }
        let (length, held) = (bytes.len().saturating_add(count), bytes.capacity());
        if length > held {
            let grown = held.saturating_mul(2).max(STEP).min(ceiling).max(length);
            job.fits(wide(grown))?;
            let extra = grown.saturating_sub(bytes.len());
            allocate::reserve(&mut bytes, extra, job.objects.operation())?;
        }
        bytes.extend_from_slice(scratch.get(..count).unwrap_or_default());
    }
}

/// The data of `stream`, held whole and lent for the render's later passes, or read anew.
///
/// Held where it is over [`job::STREAM`] bytes and fits beside all else held and `beside` bytes
/// more, so that each band reads it without decoding it again.
///
/// # Errors
///
/// As [`open`] and [`content`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn kept<'doc>(
    job: &Job<'doc>,
    streams: &mut Streams,
    stream: &Resolved,
    beside: u64,
) -> Result<Box<dyn Pull + 'doc>, PdfError> {
    let Some(number) = stream.id.map(|id| id.number) else {
        return open(job, streams, stream);
    };
    let known = streams.whole.entries().get(&number).cloned();
    match known {
        Some(Some(held)) => {
            job.spend(wide(held.0.len()) >> 2_u32)?;
            return Ok(Box::new(Held::new(held)));
        }
        Some(None) => return content(job, stream),
        None => {}
    }
    let again = || content(job, stream);
    let read = all(job, &mut again()?, &again, (job.objects.decoded_limit(), 0));
    // Kept for the bands, given up when what comes later needs the room. Without room, or damaged,
    // it is read anew in every pass, so that its user keeps what comes before the damage.
    let kept = read.and_then(|bytes| {
        let held = Rc::new(Bytes(bytes));
        if wide(held.0.len()) <= job::STREAM {
            return Ok(Err(held));
        }
        let size = wide(held.0.capacity().saturating_add(ENTRY));
        job.fits(size.saturating_add(beside))?;
        job.lend(&held, size)?;
        Ok(Ok(held))
    });
    let entry = match kept {
        // Small: read again is cheap, and recording it would cost as much.
        Ok(Err(small)) => return Ok(Box::new(Held::new(small))),
        Ok(Ok(held)) => Some(held),
        // Damaged: read anew in each pass, as small data is, recording nothing.
        Err(error) if error.code() == ErrorCode::Malformed => return content(job, stream),
        Err(error) if error.code() == ErrorCode::LimitExceeded => None,
        Err(error) => return Err(error),
    };
    streams.whole.offer(job);
    let _none: Option<Option<Rc<Bytes>>> =
        streams.whole.entries_mut().insert(number, entry.clone());
    entry.map_or_else(
        || content(job, stream),
        |held| Ok(Box::new(Held::new(held))),
    )
}

/// The decoded data of `stream`, its bytes counted as work; small streams are cached by object
/// number, so forms and glyph procedures are not inflated again.
///
/// # Errors
///
/// As [`content`] and [`staged`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn open<'doc>(
    job: &Job<'doc>,
    streams: &mut Streams,
    stream: &Resolved,
) -> Result<Box<dyn Pull + 'doc>, PdfError> {
    let number = stream.id.map(|id| id.number);
    if let Some(held) = number.and_then(|key| streams.held.get(&key)) {
        job.spend(u64::try_from(held.len()).unwrap_or(u64::MAX))?;
        return Ok(Box::new(Held::new(Rc::clone(held))));
    }
    let mut data = content(job, stream)?;
    let Some(key) = number else {
        let lent = staged(job, stream, 0)?;
        return Ok(Box::new(Resumed {
            _lent: lent,
            head: Held::new(Vec::new()),
            rest: data,
        }));
    };
    if streams.opened.len() >= OPENED {
        streams.opened.clear();
    }
    let _new: bool = streams.opened.insert(key);
    let (bytes, ended) = match gathered(job, &mut data, job::STREAM, 0) {
        Ok(read) => read,
        // Damaged: read again, so its user keeps what comes before the damage, its stages counted.
        Err(error) if error.code() == ErrorCode::Malformed => {
            // The first reader goes before the second comes, and what it held is free again.
            drop(data);
            job.recount()?;
            let lent = staged(job, stream, 0)?;
            return Ok(Box::new(Resumed {
                _lent: lent,
                head: Held::new(Vec::new()),
                rest: content(job, stream)?,
            }));
        }
        Err(error) => return Err(error),
    };
    if !ended {
        // Read on while content inside it runs, so counted.
        let lent = staged(job, stream, bytes.capacity())?;
        return Ok(Box::new(Resumed {
            _lent: lent,
            head: Held::new(bytes),
            rest: data,
        }));
    }
    // Each entry counts its bookkeeping too, so that many empty streams are bounded as well.
    let size = bytes.len().saturating_add(ENTRY);
    if streams.size.saturating_add(size) > job::STREAMS {
        streams.held.clear();
        streams.size = 0;
    }
    // A copy of at most `job::STREAM` bytes.
    let shared: Rc<[u8]> = Rc::from(bytes);
    streams.size = streams.size.saturating_add(size);
    let _none: Option<Rc<[u8]>> = streams.held.insert(key, Rc::clone(&shared));
    Ok(Box::new(Held::new(shared)))
}

/// The error of data longer than `most` bytes: [`ErrorCode::LimitExceeded`], or below the decoded
/// limit, where `most` is a cap of this implementation, [`Job::capped`]'s.
fn past(job: &Job<'_>, most: u64) -> PdfError {
    if most < job.objects.decoded_limit() {
        job.capped()
    } else {
        job.limit()
    }
}

/// All of `data`, read to its end; past [`GROWN`] bytes measured, its size then checked.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] or [`ErrorCode::Malformed`] past `most` bytes, as [`past`] tells, else those of reading and holding the data: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn read(job: &Job<'_>, data: &mut dyn Pull, (most, spare): (u64, usize)) -> Result<Read, PdfError> {
    let (head, ended) = gathered(job, data, most.min(GROWN), spare)?;
    if ended {
        return Ok(Read::Grown(head));
    }
    if most <= GROWN {
        return Err(past(job, most));
    }
    // Growing would copy it and hold both: it is measured, then read again into room of its size.
    let mut total = wide(head.len().saturating_sub(spare));
    drop(head);
    let mut scratch = vec![0; STEP];
    loop {
        let count = data.pull(&mut scratch)?;
        if count == 0 {
            break;
        }
        total = total.saturating_add(wide(count));
        if total > most {
            return Err(past(job, most));
        }
    }
    let size = usize::try_from(total)
        .ok()
        .and_then(|found| found.checked_add(spare))
        .ok_or_else(|| job.limit())?;
    job.fits(wide(size))?;
    Ok(Read::Measured(size))
}

/// All of `data`, shared, charged to the decoded limit while alive; `again` opens it anew. More
/// than `most` bytes fail as [`past`] tells.
///
/// # Errors
///
/// As [`all`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn shared(
    job: &Job<'_>,
    data: &mut dyn Pull,
    again: &Reopen<'_>,
    most: u64,
) -> Result<Rc<Bytes>, PdfError> {
    let found = Rc::new(Bytes(all(job, data, again, (most, 0))?));
    job.lend(&found, wide(found.0.capacity()))?;
    Ok(found)
}

/// A token lent for what a reader of `stream` left open holds: `head` bytes read ahead and a
/// window and buffers for each of its filters.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] if they do not fit, else as [`entry`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
fn staged(job: &Job<'_>, stream: &Resolved, head: usize) -> Result<Option<Rc<()>>, PdfError> {
    let filters = entry(job, &stream.value, b"Filter")?;
    let count = items(&filters.value).map_or_else(
        || usize::from(name(&filters.value).is_some()),
        <[Object]>::len,
    );
    let bytes = wide(head).saturating_add(wide(count).saturating_mul(STAGE));
    if bytes == 0 {
        return Ok(None);
    }
    let token = Rc::new(());
    job.lend(&token, bytes)?;
    Ok(Some(token))
}

/// At most `most` bytes of `stream`'s data up to an image filter, charged to the decoded limit,
/// and whether that is all.
///
/// # Errors
///
/// As [`coded`] and [`gathered`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn start(
    job: &Job<'_>,
    stream: &Resolved,
    most: u64,
) -> Result<(Vec<u8>, bool), PdfError> {
    let (mut bytes, ended) = gathered(job, &mut coded(job, stream)?.data, most, 0)?;
    bytes.truncate(usize::try_from(most).unwrap_or(usize::MAX));
    bytes.shrink_to_fit();
    Ok((bytes, ended))
}

/// All of `stream`'s data up to an image filter after `spare` zeros, for what needs random
/// access, charged to the decoded limit; more than `most` bytes fail as [`past`] tells.
///
/// # Errors
///
/// As [`coded`] and [`all`]: [`ErrorCode::Malformed`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Io`], [`ErrorCode::BudgetExceeded`], [`ErrorCode::Unsupported`], [`ErrorCode::Cancelled`], [`ErrorCode::StaleHandle`].
pub(crate) fn whole(
    job: &Job<'_>,
    stream: &Resolved,
    (most, spare): (u64, usize),
) -> Result<Vec<u8>, PdfError> {
    let again = || coded(job, stream).map(|found| found.data);
    all(job, &mut again()?, &again, (most, spare))
}
