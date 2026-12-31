//! Stream data: reading it raw, undoing its filters and consuming it in constant memory
//! (ISO 32000-2:2020, 7.3.8 and 7.4).

use alloc::sync::Arc;
use core::borrow::Borrow;

use crate::ascii_hex::AsciiHex;
use crate::ascii85::Ascii85;
use crate::decryption::Method;
use crate::inflate::Inflate;
use crate::input::{Reads, Source};
use crate::lzw::Lzw;
use crate::objects::{ObjectId, XrefKind};
use crate::output::Sink;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::predictor::Predictor;
use crate::pull::{Held, Pull};
use crate::run_length::RunLength;
use crate::store::{Lengths, Meter, Objects};
use crate::syntax::{At, Input, Keyword, Token, Value};
use crate::{ErrorCode, PdfError};

/// Filters one stream may chain.
pub(crate) const FILTERS: usize = 16;

/// The most work a byte of deflated data takes, that of what it inflates to aside: a block may take
/// 10 bits (RFC 1951, 3.2.6).
#[cfg(feature = "rendering")]
const INFLATE_WORK: u64 = 207;

/// Bytes discarded or read at a time.
const STEP: usize = 4096;

impl Pull for Box<dyn Pull + '_> {
    fn pass(&mut self, count: u64) -> Result<u64, PdfError> {
        (**self).pass(count)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        (**self).pull(buf)
    }
}

/// A stream's stored bytes, decrypted, and how, with the crypt filter it names, where encrypted.
type Decrypted<'work> = (Box<dyn Pull + 'work>, Option<(Method, Option<Vec<u8>>)>);

/// Decoded stream data as bytes at an offset that only moves forward.
pub(crate) struct Feeder<'data> {
    /// The data.
    data: Box<dyn Pull + 'data>,
    /// The offset of the next byte to pull.
    end: u64,
}

impl<'data> Feeder<'data> {
    /// A feeder of `data`, whose next byte is at offset `end`.
    pub(crate) const fn at(data: Box<dyn Pull + 'data>, end: u64) -> Self {
        Self { data, end }
    }

    /// A feeder at the start of `data`.
    pub(crate) const fn new(data: Box<dyn Pull + 'data>) -> Self {
        Self { data, end: 0 }
    }

    /// Pulls into `buffer`; returns the count.
    ///
    /// # Errors
    ///
    /// As `data`'s [`Pull::pull`]: [`ErrorCode::Malformed`] for damaged data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn pull(&mut self, buffer: &mut [u8]) -> Result<usize, PdfError> {
        let count = self.data.pull(buffer)?;
        self.end = self
            .end
            .saturating_add(u64::try_from(count).unwrap_or_default());
        Ok(count)
    }
}

impl Input for Feeder<'_> {
    fn fill(
        &mut self,
        offset: u64,
        buffer: &mut [u8],
        operation: &'static str,
    ) -> Result<usize, PdfError> {
        if offset < self.end {
            return Err(PdfError::new(ErrorCode::Malformed, operation));
        }
        let passed = self.data.pass(offset.saturating_sub(self.end))?;
        self.end = self.end.saturating_add(passed);
        let mut scratch = [0; STEP];
        while self.end < offset {
            let wanted = usize::try_from(offset.saturating_sub(self.end)).unwrap_or(STEP);
            let step = scratch.get_mut(..wanted.min(STEP)).unwrap_or_default();
            if self.pull(step)? == 0 {
                return Ok(0);
            }
        }
        let mut filled: usize = 0;
        while let Some(rest) = buffer.get_mut(filled..).filter(|rest| !rest.is_empty()) {
            match self.pull(rest)? {
                0 => break,
                count => filled = filled.saturating_add(count),
            }
        }
        Ok(filled)
    }

    fn in_source(&self) -> bool {
        false
    }
}

/// Which indirect references a stream's `Filter` and `DecodeParms` may hold.
#[derive(Clone, Copy)]
enum Indirect {
    /// Any.
    Any,
    /// None.
    Never,
    /// Those to objects outside object streams: an object stream's.
    Outside,
}

/// Data that fails with [`ErrorCode::LimitExceeded`] past a count of bytes or the work left.
struct Limited<'data> {
    /// The data.
    data: Box<dyn Pull + 'data>,
    /// Bytes still allowed.
    left: u64,
    /// The operation errors name.
    operation: &'static str,
    /// The work left, a unit a byte, where it is bounded.
    work: Option<Meter<'data>>,
}

impl Pull for Limited<'_> {
    // Bytes passed count toward the limit, but not as work: they are neither decoded nor read.
    fn pass(&mut self, count: u64) -> Result<u64, PdfError> {
        let passed = self.data.pass(count)?;
        let limit = || PdfError::new(ErrorCode::LimitExceeded, self.operation);
        self.left = self.left.checked_sub(passed).ok_or_else(limit)?;
        Ok(passed)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let count = self.data.pull(buf)?;
        let bytes = u64::try_from(count).unwrap_or(u64::MAX);
        let limit = || PdfError::new(ErrorCode::LimitExceeded, self.operation);
        self.left = self.left.checked_sub(bytes).ok_or_else(limit)?;
        if let Some(work) = self.work {
            work.take(bytes, self.operation)?;
        }
        Ok(count)
    }
}

/// Stream data opened up to an image filter.
#[cfg(feature = "rendering")]
pub(crate) struct Opened<'store> {
    /// The data, the filters before an image filter undone.
    pub data: Box<dyn Pull + 'store>,
    /// The bytes its reader holds whole.
    pub held: u64,
    /// The image filter left and its parameters.
    pub image: Option<(Vec<u8>, Object)>,
    /// The most work reading its stored data takes, beside what a byte of `data` does; `None` where
    /// not known.
    pub most: Option<u64>,
}

/// A filter's integer parameter by key, or the default given.
type Parameter<'lookup> = dyn Fn(&[u8], i64) -> Result<i64, PdfError> + 'lookup;

/// The raw bytes of a stream, of `source`, held or borrowed.
struct Raw<'work, S> {
    /// The operation errors name.
    operation: &'static str,
    /// The offset of the next byte.
    position: u64,
    /// Bytes left.
    remaining: u64,
    /// The source.
    source: S,
    /// The work left, where it is bounded.
    work: Option<Meter<'work>>,
}

impl<S> Pull for Raw<'_, S>
where
    S: Borrow<Source>,
{
    fn pass(&mut self, count: u64) -> Result<u64, PdfError> {
        let passed = count.min(self.remaining);
        self.position = self.position.saturating_add(passed);
        self.remaining = self.remaining.saturating_sub(passed);
        Ok(passed)
    }

    fn pull(&mut self, buf: &mut [u8]) -> Result<usize, PdfError> {
        let wanted = usize::try_from(self.remaining)
            .unwrap_or(usize::MAX)
            .min(buf.len());
        let Some(part) = buf.get_mut(..wanted).filter(|part| !part.is_empty()) else {
            return Ok(0);
        };
        let count = Reads::new(self.source.borrow(), self.work).read(
            self.position,
            part,
            self.operation,
        )?;
        let step = u64::try_from(count).unwrap_or_default();
        self.position = self.position.saturating_add(step);
        self.remaining = self.remaining.saturating_sub(step);
        Ok(count)
    }
}

/// A source, held or borrowed, and the work its reads take, where bounded.
pub(crate) type Reading<'work, S> = (S, Option<Meter<'work>>);

/// A stream's stored bytes, when known their count, and the crypt filter it names.
pub(crate) type Stored<'data> = (Box<dyn Pull + 'data>, Option<u64>, Option<Vec<u8>>);

/// Stream data `data` as stored, read from the start (ISO 32000-2:2020, 7.3.8).
///
/// # Errors
///
/// For stored data, [`ErrorCode::Malformed`] for a damaged object, one no stream, a key the cipher does not take, stored data shorter than declared or, when strict, a crypt filter missing from `CF`, [`ErrorCode::Unsupported`] for an object stream in an unknown filter or a crypt filter it cannot use, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn as_stored<'store>(
    store: Objects<'store>,
    data: &Data,
) -> Result<Box<dyn Pull + 'store>, PdfError> {
    Ok(match *data {
        Data::Bytes(ref bytes) => Box::new(Held::new(Arc::clone(bytes))),
        Data::Produced(ref producer) => producer.reader(store)?,
        Data::Stored(id) => stored_data(store, id)?.ok_or_else(|| store.malformed())?.0,
    })
}

/// `data` with the filters of the stream whose dictionary is at `dictionary`, numbered `number`
/// where known, undone, each stage at most the policy's decoded limit.
///
/// An image or unknown filter is [`ErrorCode::Unsupported`] (ISO 32000-2:2020, 7.4).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for an image or unknown filter or an object stream in an unknown filter, [`ErrorCode::Malformed`] for a damaged object, a filter no name, parameters no dictionary or out of range, or a reference `indirect` does not allow, [`ErrorCode::LimitExceeded`] past [`FILTERS`] filters, a predictor's limits, the room for its rows, a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn chain<'store>(
    store: Objects<'store>,
    stored: Box<dyn Pull + 'store>,
    dictionary: At,
    (indirect, number): (Indirect, Option<u32>),
) -> Result<Box<dyn Pull + 'store>, PdfError> {
    let operation = store.operation();
    // More than `FILTERS` is too many.
    let list = |key: &[u8]| {
        let values = entries(
            store,
            store.get(dictionary, key)?,
            indirect,
            FILTERS.wrapping_add(1),
        )?;
        if values.len() > FILTERS {
            return Err(PdfError::new(ErrorCode::LimitExceeded, operation));
        }
        Ok(values)
    };
    let names = list(b"Filter")?;
    let mut parameters = list(b"DecodeParms")?.into_iter();
    if names.is_empty() {
        return Ok(limited(store, stored));
    }
    let mut data = stored;
    // The rows of all its predictors, which are alive together.
    let mut held = 0;
    for name in names {
        let found = match parameters.next() {
            None | Some(Value::Null) => None,
            Some(Value::Dictionary(at)) => Some(at),
            Some(_) => return Err(store.malformed()),
        };
        let Value::Name(filter) = name else {
            return Err(store.malformed());
        };
        let integer = |key: &[u8], default: i64| -> Result<i64, PdfError> {
            let Some(at) = found else {
                return Ok(default);
            };
            match store.get(at, key)? {
                None => Ok(default),
                Some(value) => resolve(store, value, indirect)?
                    .integer()
                    .ok_or_else(|| store.malformed()),
            }
        };
        data = limited(
            store,
            stage(store, data, (&filter, number), (&integer, &mut held))?,
        );
    }
    Ok(data)
}

/// The crypt filter stream `id` names, as [`stored_data`] gives it, its data left unread.
///
/// # Errors
///
/// As [`stored_data`]: [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn crypt_filter(store: Objects<'_>, id: ObjectId) -> Result<Option<Vec<u8>>, PdfError> {
    let named = || -> Result<Option<Vec<u8>>, PdfError> {
        let Some(mut reader) = store.located(id)? else {
            return Ok(None);
        };
        reader
            .value(store.depth_limit())?
            .dictionary()
            .map_or(Ok(None), |dictionary| {
                crypt_name(store, dictionary, Indirect::Any)
            })
    };
    named().map_err(|error| error.in_object(id.number))
}

/// The crypt filter the stream whose dictionary is at `dictionary` names in its first filter,
/// `Crypt`, `Identity` when its parameters name none; none without one (ISO 32000-2:2020, 7.4.10).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or a reference `indirect` does not allow, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
fn crypt_name(
    store: Objects<'_>,
    dictionary: At,
    indirect: Indirect,
) -> Result<Option<Vec<u8>>, PdfError> {
    let first = |key: &[u8]| -> Result<Option<Value>, PdfError> {
        Ok(entries(store, store.get(dictionary, key)?, indirect, 1)?
            .into_iter()
            .next())
    };
    if !first(b"Filter")?.is_some_and(|found| found.is_name(b"Crypt")) {
        return Ok(None);
    }
    let parameters = first(b"DecodeParms")?.as_ref().and_then(Value::dictionary);
    let name = parameters
        .map(|at| store.get(at, b"Name"))
        .transpose()?
        .flatten();
    Ok(Some(if let Some(Value::Name(found)) = name {
        found
    } else {
        b"Identity".to_vec()
    }))
}

/// The data of stream `id`, decrypted unless `id` is none, at `start`, decoded as [`chain`] does.
///
/// An indirect `Filter` or `DecodeParms` is [`ErrorCode::Malformed`] when `direct_only`
/// (ISO 32000-2:2020, 7.5.8.2), and one in an object stream otherwise, so object streams never
/// need each other.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for an image or unknown filter, an object stream in an unknown filter or a crypt filter it cannot use, [`ErrorCode::Malformed`] for a damaged object, a key the cipher does not take, an indirect `Filter` or `DecodeParms` it does not allow, a filter no name, parameters no dictionary or out of range or, when strict, a crypt filter missing from `CF`, [`ErrorCode::LimitExceeded`] past [`FILTERS`] filters, a predictor's limits, the room for its rows, a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn decoder<'store>(
    store: Objects<'store>,
    id: Option<ObjectId>,
    start: u64,
    length: u64,
    dictionary: At,
    direct_only: bool,
) -> Result<Box<dyn Pull + 'store>, PdfError> {
    let indirect = if direct_only {
        Indirect::Never
    } else {
        Indirect::Outside
    };
    chain(
        store,
        stored(
            store,
            id,
            (start, length, (store.input(), store.work())),
            dictionary,
            indirect,
        )?
        .0,
        dictionary,
        (indirect, None),
    )
}

/// The first `most` elements of `entry` when it is an array, else `entry` itself, none when
/// absent, references resolved as `indirect` allows.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or a reference `indirect` does not allow, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn entries(
    store: Objects<'_>,
    entry: Option<Value>,
    indirect: Indirect,
    most: usize,
) -> Result<Vec<Value>, PdfError> {
    let Some(value) = entry
        .map(|found| resolve(store, found, indirect))
        .transpose()?
    else {
        return Ok(Vec::new());
    };
    let Some(start) = value.array() else {
        return Ok(vec![value]);
    };
    let mut reader = store.reader(start)?;
    drop(reader.token()?);
    let mut values = Vec::new();
    while values.len() < most {
        let token = reader.item()?;
        if token == Token::ArrayEnd {
            break;
        }
        values.push(reader.complete(token, store.depth_limit(), true)?);
    }
    values
        .into_iter()
        .map(|found| resolve(store, found, indirect))
        .collect()
}

/// The filters of the stream whose dictionary is `entries` and their parameters, resolved
/// through `overlay`; more than [`FILTERS`] is too many (ISO 32000-2:2020, 7.3.8, 7.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, a filter no name or parameters no dictionary, [`ErrorCode::LimitExceeded`] past [`FILTERS`] filters, a limit, references that never end or out of work, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn filters(
    store: Objects<'_>,
    overlay: &Overlay,
    entries: &Dictionary,
) -> Result<Vec<(Vec<u8>, Object)>, PdfError> {
    let malformed = || store.malformed();
    let list = |key: &[u8]| -> Result<Vec<Object>, PdfError> {
        let given = entries.iter().find(|entry| entry.0 == key);
        let value = given.map_or(Object::Null, |entry| entry.1.clone());
        let items = match overlay.direct(store, value)? {
            Object::Null => Vec::new(),
            Object::Array(items) if items.len() > FILTERS => {
                return Err(PdfError::new(ErrorCode::LimitExceeded, store.operation()));
            }
            Object::Array(items) => items,
            other @ (Object::Boolean(_)
            | Object::Dictionary(_)
            | Object::Integer(_)
            | Object::Name(_)
            | Object::Real(_)
            | Object::Reference(_)
            | Object::Stream(..)
            | Object::String(_)) => vec![other],
        };
        items
            .into_iter()
            .map(|item| overlay.direct(store, item))
            .collect()
    };
    let mut parameters = list(b"DecodeParms")?.into_iter();
    let mut found = Vec::new();
    for name in list(b"Filter")? {
        let Object::Name(filter) = name else {
            return Err(malformed());
        };
        let given = parameters.next().unwrap_or(Object::Null);
        if !matches!(given, Object::Dictionary(_) | Object::Null) {
            return Err(malformed());
        }
        found.push((filter, given));
    }
    Ok(found)
}

/// Writes `data`, of stream `number` held in memory whose dictionary is `entries`, to `sink`,
/// decoded when `decode` by its filters resolved through `overlay`.
///
/// The source's stream as [`write()`] writes it (ISO 32000-2:2020, 7.3.8, 7.4).
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for stored data of a missing object or one no stream, [`ErrorCode::Unsupported`] for an image or unknown filter, an object stream in an unknown filter or a crypt filter it cannot use, [`ErrorCode::Malformed`] for a damaged object or data, a key the cipher does not take, a filter no name, parameters no dictionary or out of range or, when strict, a crypt filter missing from `CF`, [`ErrorCode::LimitExceeded`] past [`FILTERS`] filters, a predictor's limits, the room for its rows, the decoded limit, a limit or out of work, [`ErrorCode::Io`] if the source or `sink` fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn held(
    store: Objects<'_>,
    overlay: &Overlay,
    (entries, data): (Dictionary, Data),
    decode: bool,
    sink: &Sink,
    number: u32,
) -> Result<(), PdfError> {
    let operation = store.operation();
    let undo = || {
        if decode {
            filters(store, overlay, &entries)
        } else {
            Ok(Vec::new())
        }
    };
    match data {
        Data::Stored(id) => write(store, id, decode, sink),
        Data::Bytes(bytes) => pour(
            store,
            overlay,
            (Box::new(&*bytes), decode),
            undo()?,
            (sink, number),
        ),
        Data::Produced(producer) => {
            let undone = undo()?;
            if undone.is_empty() {
                return producer.write(store, &mut |bytes| sink.write(bytes, operation));
            }
            pour(
                store,
                overlay,
                (producer.reader(store)?, true),
                undone,
                (sink, number),
            )
        }
    }
}

/// Takes the image filter off the end of `listed`, the only place it may be.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for an image filter before another.
#[cfg(feature = "rendering")]
fn image_filter(
    store: Objects<'_>,
    listed: &mut Vec<(Vec<u8>, Object)>,
) -> Result<Option<(Vec<u8>, Object)>, PdfError> {
    match listed.iter().position(|filter| {
        matches!(
            filter.0.as_slice(),
            b"CCITTFaxDecode" | b"DCTDecode" | b"JBIG2Decode" | b"JPXDecode"
        )
    }) {
        Some(at) if at.saturating_add(1) < listed.len() => Err(store.malformed()),
        Some(_) => Ok(listed.pop()),
        None => Ok(None),
    }
}

/// The bytes of `data`, of a stream held in memory; the source's stream's read through to count
/// them when encrypted (ISO 32000-2:2020, 7.3.8).
///
/// # Errors
///
/// For stored or produced data, [`ErrorCode::Malformed`] for a damaged object, one no stream, a key the cipher does not take, stored data shorter than declared or, when strict, a crypt filter missing from `CF`, [`ErrorCode::Unsupported`] for an object stream in an unknown filter or a crypt filter it cannot use, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn length(store: Objects<'_>, data: Data) -> Result<u64, PdfError> {
    match data {
        Data::Bytes(bytes) => u64::try_from(bytes.len()).map_err(|_error| store.malformed()),
        Data::Produced(producer) => producer.length(store),
        Data::Stored(id) => {
            let (mut stored, known, _) =
                stored_data(store, id)?.ok_or_else(|| store.malformed())?;
            if let Some(found) = known {
                return Ok(found);
            }
            let mut scratch = [0; STEP];
            let mut total = 0_u64;
            loop {
                match stored.pull(&mut scratch)? {
                    0 => return Ok(total),
                    count => {
                        total = total.saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
                    }
                }
            }
        }
    }
}

/// `data`, failing past the policy's decoded limit.
fn limited<'data>(store: Objects<'data>, data: Box<dyn Pull + 'data>) -> Box<dyn Pull + 'data> {
    Box::new(Limited {
        data,
        left: store.decoded_limit(),
        operation: store.operation(),
        work: store.work(),
    })
}

/// The data of a stream whose dictionary is `entries` with its filters undone up to an image
/// filter, which must be the last, as a reader that borrows the store only
/// (ISO 32000-2:2020, 7.4, 8.9.5).
///
/// Its decoders' deviations name `number`, where known.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for an unknown filter, an object stream in an unknown filter or a crypt filter it cannot use, [`ErrorCode::Malformed`] for a damaged object, one no stream, a key the cipher does not take, stored data shorter than declared, an image filter before another, a filter no name, parameters no dictionary or out of range or, when strict, a crypt filter missing from `CF`, [`ErrorCode::LimitExceeded`] past [`FILTERS`] filters, a predictor's limits, the room for its rows, a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
#[cfg(feature = "rendering")]
pub(crate) fn opened<'store>(
    store: Objects<'store>,
    overlay: &Overlay,
    (entries, data): (Dictionary, Data),
    number: Option<u32>,
) -> Result<Opened<'store>, PdfError> {
    let held = match data {
        Data::Produced(ref producer) => producer.held(),
        Data::Bytes(_) | Data::Stored(_) => 0,
    };
    let (stored, length) = if let Data::Stored(id) = data {
        let (stored, length, _) = stored_data(store, id)?.ok_or_else(|| store.malformed())?;
        (stored, length.filter(|_| store.security().is_none()))
    } else {
        (as_stored(store, &data)?, None)
    };
    let mut found = undone(store, overlay, &entries, (stored, number))?;
    found.most = found.most.zip(length).map(|(each, bytes)| {
        // A unit in 4 bytes and 32 a read, which the first and the last add.
        bytes.saturating_mul(each).saturating_add(0x200)
    });
    found.held = found.held.saturating_add(held);
    Ok(found)
}

/// Writes `stored`, of stream `number`, to `sink`, when decoding with `filters` and their
/// parameters undone, each stage at most the policy's decoded limit (ISO 32000-2:2020, 7.4).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for an image or unknown filter or an object stream in an unknown filter, [`ErrorCode::Malformed`] for a damaged object or data or a filter parameter out of range, [`ErrorCode::LimitExceeded`] past a predictor's limits, the room for its rows, the decoded limit, a limit or out of work, [`ErrorCode::Io`] if the source or `sink` fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn pour<'data>(
    store: Objects<'data>,
    overlay: &Overlay,
    (stored, decode): (Box<dyn Pull + 'data>, bool),
    filters: Vec<(Vec<u8>, Object)>,
    (sink, number): (&Sink, u32),
) -> Result<(), PdfError> {
    let operation = store.operation();
    let first = if decode {
        limited(store, stored)
    } else {
        stored
    };
    let (mut data, _held) = staged(store, overlay, first, filters, Some(number))?;
    let mut buffer = [0; STEP];
    loop {
        let count = data.pull(&mut buffer)?;
        let Some(bytes) = buffer.get(..count).filter(|bytes| !bytes.is_empty()) else {
            return Ok(());
        };
        sink.write(bytes, operation)?;
    }
}

/// `value`, or the object it refers to as `indirect` allows; a reference it does not allow is
/// [`ErrorCode::Malformed`].
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object or a reference `indirect` does not allow, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn resolve(store: Objects<'_>, value: Value, indirect: Indirect) -> Result<Value, PdfError> {
    let Value::Reference(id) = value else {
        return Ok(value);
    };
    let allowed = match indirect {
        Indirect::Any => true,
        Indirect::Never => false,
        Indirect::Outside => store
            .entry(id.number)?
            .is_none_or(|entry| entry.kind != XrefKind::Compressed),
    };
    if allowed {
        store.resolve(id)
    } else {
        Err(store.malformed())
    }
}

/// `data` with filter `name` undone, with the integer parameters `integer` gives by key and
/// default; `Crypt` was undone with the stored data (ISO 32000-2:2020, 7.4.2 to 7.4.5 and 7.4.10).
///
/// Its decoders' warnings name stream `number`, where known.
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for an image or unknown filter, [`ErrorCode::Malformed`] for a filter parameter out of range, [`ErrorCode::LimitExceeded`] past a predictor's limits or the room for its rows; reading parameters through `integer`, also [`ErrorCode::Malformed`] for a damaged object, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn stage<'store>(
    store: Objects<'store>,
    data: Box<dyn Pull + 'store>,
    (name, number): (&[u8], Option<u32>),
    (integer, held): (&Parameter<'_>, &mut u64),
) -> Result<Box<dyn Pull + 'store>, PdfError> {
    let decoded: Box<dyn Pull + 'store> = match name {
        b"ASCIIHexDecode" => return Ok(Box::new(AsciiHex::new(data))),
        b"ASCII85Decode" => return Ok(Box::new(Ascii85::new(data))),
        b"RunLengthDecode" => return Ok(Box::new(RunLength::new(data))),
        b"Crypt" => return Ok(data),
        b"FlateDecode" => Box::new(Inflate::new(data).within(store, number)),
        b"LZWDecode" => {
            let early_change = match integer(b"EarlyChange", 1)? {
                0 => false,
                1 => true,
                _ => return Err(store.malformed()),
            };
            Box::new(Lzw::new(data, early_change))
        }
        _ => return Err(PdfError::new(ErrorCode::Unsupported, store.operation())),
    };
    let predictor = integer(b"Predictor", 1)?;
    if predictor == 1 {
        return Ok(decoded);
    }
    let predicted = Predictor::with_parameters(
        decoded,
        predictor,
        integer(b"Colors", 1)?,
        integer(b"BitsPerComponent", 8)?,
        integer(b"Columns", 1)?,
    )?
    .within(store, number);
    // Its rows, held once it reads beside those of the stages before, must fit the room a render
    // leaves.
    let rows = predicted.held();
    store.fits_room(held.saturating_add(rows))?;
    *held = held.saturating_add(rows);
    Ok(Box::new(predicted))
}

/// `first`, the data of stream `number` where known, with `filters` and their parameters undone,
/// each stage at most the policy's decoded limit (ISO 32000-2:2020, 7.4).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for an image or unknown filter or an object stream in an unknown filter, [`ErrorCode::Malformed`] for a damaged object or a filter parameter out of range, [`ErrorCode::LimitExceeded`] past a predictor's limits, the room for its rows, a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn staged<'data>(
    store: Objects<'data>,
    overlay: &Overlay,
    first: Box<dyn Pull + 'data>,
    filters: Vec<(Vec<u8>, Object)>,
    number: Option<u32>,
) -> Result<(Box<dyn Pull + 'data>, u64), PdfError> {
    let mut data = first;
    let mut held = 0;
    for (name, parameters) in filters {
        let integer = |key: &[u8], default: i64| -> Result<i64, PdfError> {
            match overlay.entry(store, &parameters, key)? {
                Object::Null => Ok(default),
                Object::Integer(value) => Ok(value),
                Object::Array(_)
                | Object::Boolean(_)
                | Object::Dictionary(_)
                | Object::Name(_)
                | Object::Real(_)
                | Object::Reference(_)
                | Object::Stream(..)
                | Object::String(_) => Err(store.malformed()),
            }
        };
        data = limited(
            store,
            stage(store, data, (&name, number), (&integer, &mut held))?,
        );
    }
    Ok((data, held))
}

/// The stored bytes of stream `id`, decrypted unless `id` is none, and how, where decrypted, and
/// the crypt filter it names, `Identity` when its parameters name none.
///
/// Its data is `length` bytes at `start` and its dictionary at `dictionary`; the crypt filter is
/// the one its first `Crypt` filter names, else the default (ISO 32000-2:2020, 7.4.10 and 7.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, a reference `indirect` does not allow, a key the cipher does not take or, when strict, a crypt filter missing from `CF`, [`ErrorCode::Unsupported`] for an object stream in an unknown filter or a crypt filter it cannot use, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn stored<'work, S>(
    store: Objects<'_>,
    id: Option<ObjectId>,
    (start, length, (source, work)): (u64, u64, Reading<'work, S>),
    dictionary: At,
    indirect: Indirect,
) -> Result<Decrypted<'work>, PdfError>
where
    S: Borrow<Source> + 'work,
{
    let raw = Box::new(Raw {
        operation: store.operation(),
        position: start,
        remaining: length,
        source,
        work,
    });
    let (Some(object), Some(handler)) = (id, store.security()) else {
        return Ok((raw, None));
    };
    let crypt = crypt_name(store, dictionary, indirect)?;
    let packed = matches!(indirect, Indirect::Outside);
    let (data, method) =
        handler.stream(store, (object, packed), dictionary, crypt.as_deref(), raw)?;
    Ok((data, Some((method, crypt))))
}

/// The stored bytes of stream `id`, decrypted, their count, known without decrypting them, and
/// the crypt filter it names; `None` when `id` is not a stream (ISO 32000-2:2020, 7.3.8, 7.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged object, a key the cipher does not take, stored data shorter than declared or, when strict, a crypt filter missing from `CF`, [`ErrorCode::Unsupported`] for an object stream in an unknown filter or a crypt filter it cannot use, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn stored_data(
    store: Objects<'_>,
    id: ObjectId,
) -> Result<Option<Stored<'_>>, PdfError> {
    stored_within(store, id, (store.input(), store.work()))
}

/// [`stored_data`], its errors without the object number.
///
/// # Errors
///
/// As [`stored_data`]: [`ErrorCode::Malformed`] for a damaged object, a key the cipher does not take, stored data shorter than declared or, when strict, a crypt filter missing from `CF`, [`ErrorCode::Unsupported`] for an object stream in an unknown filter or a crypt filter it cannot use, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn stored_unnumbered<'work, S>(
    store: Objects<'_>,
    id: ObjectId,
    reading: Reading<'work, S>,
) -> Result<Option<Stored<'work>>, PdfError>
where
    S: Borrow<Source> + 'work,
{
    let Some(mut reader) = store.located(id)? else {
        return Ok(None);
    };
    let Some(dictionary) = reader.value(store.depth_limit())?.dictionary() else {
        return Ok(None);
    };
    let after = reader.position();
    if reader.next_token()? != Some(Token::Keyword(Keyword::Stream)) {
        return Ok(None);
    }
    reader.seek(after);
    let (start, length) = store.extent(&mut reader, dictionary, Lengths::Any, Some(id.number))?;
    let (data, how) = stored(
        store,
        Some(id),
        (start, length, reading),
        dictionary,
        Indirect::Any,
    )?;
    let (known, crypt) = match (how, store.security()) {
        (Some((used, crypt)), Some(handler)) => (
            handler.plain_length(store, id, used, (start, length))?,
            crypt,
        ),
        (Some(_) | None, _) => (length, None),
    };
    Ok(Some((data, Some(known), crypt)))
}

/// [`stored_data`], read as `reading` gives: from its source, taking its work.
///
/// # Errors
///
/// As [`stored_data`].
pub(crate) fn stored_within<'work, S>(
    store: Objects<'_>,
    id: ObjectId,
    reading: Reading<'work, S>,
) -> Result<Option<Stored<'work>>, PdfError>
where
    S: Borrow<Source> + 'work,
{
    stored_unnumbered(store, id, reading).map_err(|error| error.in_object(id.number))
}

/// `stored`, the data as stored of a stream, numbered `number` where known, or inline image whose
/// dictionary is `entries`, as [`opened`] gives a stream's (ISO 32000-2:2020, 7.4, 8.9.7).
///
/// # Errors
///
/// [`ErrorCode::Unsupported`] for an unknown filter or an object stream in an unknown filter, [`ErrorCode::Malformed`] for a damaged object, an image filter before another, a filter no name, or parameters no dictionary or out of range, [`ErrorCode::LimitExceeded`] past [`FILTERS`] filters, a predictor's limits, the room for its rows, a limit, references that never end or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
#[cfg(feature = "rendering")]
pub(crate) fn undone<'data>(
    store: Objects<'data>,
    overlay: &Overlay,
    entries: &Dictionary,
    (stored, number): (Box<dyn Pull + 'data>, Option<u32>),
) -> Result<Opened<'data>, PdfError> {
    let mut listed = filters(store, overlay, entries)?;
    let image = image_filter(store, &mut listed)?;
    let most = match *listed.as_slice() {
        [] => Some(1),
        // How long coded data an image filter then takes is not known.
        [(ref name, _)] if name == b"FlateDecode" && image.is_none() => Some(INFLATE_WORK),
        _ => None,
    };
    // What its predictors' rows hold counts while it is read.
    let (data, held) = staged(store, overlay, limited(store, stored), listed, number)?;
    Ok(Opened {
        data,
        held,
        image,
        most,
    })
}

/// Writes the data of stream `id` to `sink`, decoded when `decode`; a missing object or one that
/// is not a stream is [`ErrorCode::InvalidArgument`] (ISO 32000-2:2020, 7.3.8).
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a missing object or one no stream, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, a crypt filter it cannot use or, decoding, an image or unknown filter, [`ErrorCode::Malformed`] for a damaged object or data, a key the cipher does not take, when strict a crypt filter missing from `CF`, or, decoding, a filter no name or parameters no dictionary or out of range, [`ErrorCode::LimitExceeded`] past a limit or out of work, or, decoding, past [`FILTERS`] filters, a predictor's limits, the room for its rows or the decoded limit, [`ErrorCode::Io`] if the source or `sink` fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn write(
    store: Objects<'_>,
    id: ObjectId,
    decode: bool,
    sink: &Sink,
) -> Result<(), PdfError> {
    write_unnumbered(store, id, decode, sink).map_err(|error| error.in_object(id.number))
}

/// [`write()`], its errors without the object number.
///
/// # Errors
///
/// As [`write()`]: [`ErrorCode::InvalidArgument`] for a missing object or one no stream, [`ErrorCode::Unsupported`] for an object stream in an unknown filter, a crypt filter it cannot use or, decoding, an image or unknown filter, [`ErrorCode::Malformed`] for a damaged object or data, a key the cipher does not take, when strict a crypt filter missing from `CF`, or, decoding, a filter no name or parameters no dictionary or out of range, [`ErrorCode::LimitExceeded`] past a limit or out of work, or, decoding, past [`FILTERS`] filters, a predictor's limits, the room for its rows or the decoded limit, [`ErrorCode::Io`] if the source or `sink` fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn write_unnumbered(
    store: Objects<'_>,
    id: ObjectId,
    decode: bool,
    sink: &Sink,
) -> Result<(), PdfError> {
    let operation = store.operation();
    let invalid = || PdfError::new(ErrorCode::InvalidArgument, operation);
    let mut reader = store.located(id)?.ok_or_else(invalid)?;
    let dictionary = reader
        .value(store.depth_limit())?
        .dictionary()
        .ok_or_else(invalid)?;
    let after = reader.position();
    if reader.next_token()? != Some(Token::Keyword(Keyword::Stream)) {
        return Err(invalid());
    }
    reader.seek(after);
    let (start, length) = store.extent(&mut reader, dictionary, Lengths::Any, Some(id.number))?;
    let mut data = stored(
        store,
        Some(id),
        (start, length, (store.input(), store.work())),
        dictionary,
        Indirect::Any,
    )?
    .0;
    if decode {
        data = chain(store, data, dictionary, (Indirect::Any, Some(id.number)))?;
    }
    let mut buffer = [0; STEP];
    loop {
        let count = data.pull(&mut buffer)?;
        let Some(bytes) = buffer.get(..count).filter(|bytes| !bytes.is_empty()) else {
            return Ok(());
        };
        sink.write(bytes, operation)?;
    }
}
