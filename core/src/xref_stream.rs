//! Cross-reference streams (ISO 32000-2:2020, 7.5.8).

use alloc::collections::BTreeMap;
use alloc::sync::Arc;

use crate::objects::{XrefEntry, XrefKind};
use crate::pull::{self, Pull};
use crate::store::Objects;
use crate::syntax::{At, Located, Reader, Token, Value};
use crate::{ErrorCode, PdfError};

/// Bytes of the widest entry: three fields of at most 8 bytes.
const ENTRY_MAX: usize = 24;

/// The widest field in bytes.
const FIELD_MAX: i64 = 8;

/// Bytes a [`Section`] takes held beside its rows and runs: itself, its `Arc`'s counts and its
/// place in the store.
const OVERHEAD: usize =
    size_of::<Section>() + 2 * size_of::<usize>() + size_of::<(u64, Arc<Section>)>();

/// Bytes a [`Place`] takes held.
pub(crate) const PLACE: usize = size_of::<Place>();

/// Bytes a [`Run`] takes held.
const RUN: usize = size_of::<Run>();

/// A cross-reference table's subsection: its first object number, its count, where its first
/// entry starts and the bytes each takes (ISO 32000-2:2020, 7.5.4).
pub(crate) type Place = (u64, u64, u64, u64);

/// Entries of a section numbered on from `first`: free, or held as rows from `at`.
#[derive(Clone, Copy, Debug)]
struct Run {
    /// Where their rows start in [`Section::rows`]; none where all are free.
    at: Option<usize>,
    /// How many.
    count: u64,
    /// The first's object number.
    first: u64,
}

/// A cross-reference stream's entries held decoded, long runs of free ones as runs, or a table's
/// subsections, with its dictionary and where its `XRefStm` and `Prev` lead (ISO 32000-2:2020,
/// 7.5.4, 7.5.8).
#[derive(Debug)]
pub(crate) struct Section {
    /// Its dictionary, the trailer.
    dictionary: At,
    /// The widths of the entries' three fields.
    fields: [usize; 3],
    /// Its `XRefStm` and `Prev` offsets.
    links: (Option<u64>, Option<u64>),
    /// A table's subsections, sorted by number; none for a stream.
    places: Option<Box<[Place]>>,
    /// The rows of the entries held, as decoded.
    rows: Box<[u8]>,
    /// Its runs, sorted by number.
    runs: Box<[Run]>,
}

impl Section {
    /// The bytes it holds.
    pub(crate) fn bytes(&self) -> usize {
        let places = self.places.as_ref().map_or(0, |places| places.len());
        self.runs
            .len()
            .saturating_mul(RUN)
            .saturating_add(places.saturating_mul(PLACE))
            .saturating_add(self.rows.len())
            .saturating_add(OVERHEAD)
    }

    /// Its dictionary, the trailer.
    pub(crate) const fn dictionary(&self) -> At {
        self.dictionary
    }

    /// The entry of object `number`; none where it declares none (ISO 32000-2:2020, 7.5.8.3).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a row cut short or a field out of range.
    pub(crate) fn entry(
        &self,
        number: u32,
        operation: &'static str,
    ) -> Result<Option<XrefEntry>, PdfError> {
        let wanted = u64::from(number);
        let Some((run, at)) = self
            .runs
            .partition_point(|run| run.first <= wanted)
            .checked_sub(1)
            .and_then(|place| self.runs.get(place))
            .map(|run| (run, wanted.saturating_sub(run.first)))
            .filter(|&(run, at)| at < run.count)
        else {
            return Ok(None);
        };
        let Some(start) = run.at else {
            return Ok(Some(XrefEntry {
                generation: 0,
                index: 0,
                kind: XrefKind::Free,
                number,
                offset: 0,
                stream: 0,
            }));
        };
        let width = self.fields.iter().sum::<usize>();
        let from = usize::try_from(at)
            .unwrap_or(usize::MAX)
            .saturating_mul(width)
            .saturating_add(start);
        let mut row = self.rows.get(from..).unwrap_or_default();
        entry(&mut row, self.fields, number, operation).map(Some)
    }

    /// Whether a table's.
    pub(crate) const fn is_table(&self) -> bool {
        self.places.is_some()
    }

    /// Its `XRefStm` and `Prev` offsets.
    pub(crate) const fn links(&self) -> (Option<u64>, Option<u64>) {
        self.links
    }

    /// Where a table's entry for object `number` starts, and the bytes it takes; none where it
    /// declares none.
    pub(crate) fn place(&self, number: u32) -> Option<(u64, u64)> {
        let places = self.places.as_ref()?;
        let wanted = u64::from(number);
        let &(first, count, start, step) = places.get(
            places
                .partition_point(|place| place.0 <= wanted)
                .checked_sub(1)?,
        )?;
        let index = wanted.checked_sub(first).filter(|index| *index < count)?;
        Some((index.checked_mul(step)?.checked_add(start)?, step))
    }

    /// The section of the table whose trailer is at `dictionary`, which links on to `links`, of
    /// subsections `places`; none where two overlap, as the first then wins (ISO 32000-2:2020,
    /// 7.5.4).
    pub(crate) fn table(
        dictionary: At,
        links: (Option<u64>, Option<u64>),
        mut places: Vec<Place>,
    ) -> Option<Self> {
        places.sort_unstable();
        places
            .windows(2)
            .all(|pair| matches!(pair, [one, other] if one.0.saturating_add(one.1) <= other.0))
            .then(|| Self {
                dictionary,
                fields: [0; 3],
                links,
                places: Some(places.into_boxed_slice()),
                rows: Box::default(),
                runs: Box::default(),
            })
    }
}

/// The subsections of a cross-reference stream, read from its `Index` on demand.
struct Subsections<'store> {
    /// `0 Size` when there is no `Index`.
    default: Option<(u64, u64)>,
    /// The objects, which its tokens are charged to.
    objects: Objects<'store>,
    /// The operation errors name.
    operation: &'static str,
    /// A reader in `Index`.
    reader: Option<Reader<Located<'store>>>,
}

impl<'store> Subsections<'store> {
    /// The next subsection: its first object number and its count; `None` after the last.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for damaged syntax or a pair not of non-negative integers, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn next(&mut self) -> Result<Option<(u64, u64)>, PdfError> {
        let Some(reader) = self.reader.as_mut() else {
            return Ok(self.default.take());
        };
        let malformed = || PdfError::new(ErrorCode::Malformed, self.operation);
        let start = reader.token()?;
        if start == Token::ArrayEnd {
            return Ok(None);
        }
        let (Token::Integer(first), Token::Integer(count)) = (start, reader.token()?) else {
            return Err(malformed());
        };
        self.objects.charge(reader)?;
        u64::try_from(first)
            .ok()
            .zip(u64::try_from(count).ok())
            .map(Some)
            .ok_or_else(malformed)
    }

    /// The subsections of the stream whose dictionary is at `dictionary`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`] for a damaged dictionary, a `Size` missing or negative, or an `Index` no array, [`ErrorCode::LimitExceeded`] past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
    fn of(objects: Objects<'store>, dictionary: At) -> Result<Self, PdfError> {
        let malformed = || objects.malformed();
        let size = objects
            .get(dictionary, b"Size")?
            .as_ref()
            .and_then(Value::integer)
            .and_then(|size| u64::try_from(size).ok())
            .ok_or_else(malformed)?;
        let reader = match objects.get(dictionary, b"Index")? {
            None => None,
            Some(index) => {
                let mut reader = objects.reader(index.array().ok_or_else(malformed)?)?;
                drop(reader.token()?);
                Some(reader)
            }
        };
        Ok(Self {
            default: Some((0, size)),
            objects,
            operation: objects.operation(),
            reader,
        })
    }
}

/// The entries in use among those of the stream whose dictionary is at `dictionary` and whose
/// decoded data is `data`.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged dictionary or data, a `W`, `Size` or `Index` out of range, or data cut short, [`ErrorCode::LimitExceeded`] past a limit, the decoded limit or a field wider than 8 bytes, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
pub(crate) fn count(
    objects: Objects<'_>,
    dictionary: At,
    data: &mut dyn Pull,
) -> Result<u64, PdfError> {
    let fields = widths(objects, dictionary)?;
    let mut subsections = Subsections::of(objects, dictionary)?;
    let mut used: u64 = 0;
    while let Some((first, entries)) = subsections.next()? {
        for at in 0..entries {
            let number = u32::try_from(first.saturating_add(at)).unwrap_or(u32::MAX);
            if entry(data, fields, number, objects.operation())?.kind != XrefKind::Free {
                used = used.saturating_add(1);
            }
        }
    }
    Ok(used)
}

/// The entries the stream whose dictionary is at `dictionary` declares, the sum of its
/// subsections' counts, and one more than the highest object number they declare.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged dictionary, a `Size` missing or negative, or an `Index` no array of pairs of non-negative integers, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget.
pub(crate) fn declared(objects: Objects<'_>, dictionary: At) -> Result<(u64, u64), PdfError> {
    let mut subsections = Subsections::of(objects, dictionary)?;
    let (mut total, mut size): (u64, u64) = (0, 0);
    while let Some((first, entries)) = subsections.next()? {
        total = total.saturating_add(entries);
        if entries > 0 {
            size = size.max(first.saturating_add(entries));
        }
    }
    Ok((total, size))
}

/// `runs`, of rows `width` bytes each, sorted and cut where they overlap, the later kept; past
/// `bytes` of runs, [`ErrorCode::LimitExceeded`].
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past `bytes` of runs.
fn disjoint(
    runs: Vec<Run>,
    width: usize,
    bytes: usize,
    operation: &'static str,
) -> Result<Vec<Run>, PdfError> {
    // Numbers taken by later runs: from, to.
    let mut taken = BTreeMap::<u64, u64>::new();
    let mut kept = Vec::new();
    for run in runs.into_iter().rev() {
        let end = run.first.saturating_add(run.count);
        let mut piece = |from: u64, to: u64| {
            if from < to {
                reserve(&mut kept, 1, bytes, operation)?;
                let skipped = usize::try_from(from.saturating_sub(run.first)).unwrap_or(usize::MAX);
                kept.push(Run {
                    at: run
                        .at
                        .map(|at| at.saturating_add(skipped.saturating_mul(width))),
                    count: to.saturating_sub(from),
                    first: from,
                });
            }
            Ok::<(), PdfError>(())
        };
        let over: Vec<(u64, u64)> = taken
            .range(..end)
            .rev()
            .map(|(&from, &to)| (from, to))
            .take_while(|&(_, to)| to > run.first)
            .collect();
        let (mut low, mut high, mut gap) = (run.first, end, end);
        for (from, to) in over {
            piece(to, gap)?;
            gap = from;
            low = low.min(from);
            high = high.max(to);
            let _gone = taken.remove(&from);
        }
        piece(run.first, gap)?;
        let _old = taken.insert(low, high);
    }
    kept.sort_unstable_by_key(|run| run.first);
    Ok(kept)
}

/// The entry of object `number`, the next `widths` bytes of `data`; a type but 1 or 2 is free
/// (ISO 32000-2:2020, 7.5.8.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for data that ends before the entry or a field out of range; as `data`'s [`Pull::pull`], [`ErrorCode::Malformed`] for damaged data, [`ErrorCode::LimitExceeded`] past the decoded limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn entry(
    data: &mut dyn Pull,
    widths: [usize; 3],
    number: u32,
    operation: &'static str,
) -> Result<XrefEntry, PdfError> {
    let malformed = || PdfError::new(ErrorCode::Malformed, operation);
    let [kind, middle, last] = widths;
    let mut bytes = [0; ENTRY_MAX];
    let mut filled = 0;
    let total = kind.saturating_add(middle).saturating_add(last);
    while let Some(rest) = bytes.get_mut(filled..total).filter(|rest| !rest.is_empty()) {
        match data.pull(rest)? {
            0 => return Err(malformed()),
            count => filled = filled.saturating_add(count),
        }
    }
    let field = |from: usize, len: usize| {
        bytes
            .get(from..from.saturating_add(len))
            .unwrap_or_default()
            .iter()
            .fold(0_u64, |value, byte| {
                value.wrapping_shl(8) | u64::from(*byte)
            })
    };
    let second = field(kind, middle);
    let third = field(kind.saturating_add(middle), last);
    let version = |value: u64| u16::try_from(value).ok().ok_or_else(malformed);
    let (found, generation, index, offset, stream) =
        match if kind == 0 { 1 } else { field(0, kind) } {
            1 => (XrefKind::InUse, version(third)?, 0, second, 0),
            2 => (
                XrefKind::Compressed,
                0,
                u32::try_from(third).ok().ok_or_else(malformed)?,
                0,
                u32::try_from(second).ok().ok_or_else(malformed)?,
            ),
            _ => (XrefKind::Free, 0, 0, 0, 0),
        };
    Ok(XrefEntry {
        generation,
        index,
        kind: found,
        number,
        offset,
        stream,
    })
}

/// The section of the stream whose dictionary is at `dictionary`, which links on to `links`.
///
/// Its entries are read from its decoded `data` no further than `W` and `Index` declare them,
/// where a later subsection wins over an earlier it overlaps; past `room` bytes held, but for two
/// runs per subsection, is [`ErrorCode::LimitExceeded`] (ISO 32000-2:2020, 7.5.8.2, 7.5.8.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged dictionary or data, a `W`, `Size` or `Index` out of range, data cut short or, when strict, data past the entries, [`ErrorCode::LimitExceeded`] past `room`, the decoded limit, a limit, a field wider than 8 bytes or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
pub(crate) fn hold(
    objects: Objects<'_>,
    (dictionary, links): (At, (Option<u64>, Option<u64>)),
    data: &mut dyn Pull,
    room: usize,
) -> Result<Section, PdfError> {
    let operation = objects.operation();
    let malformed = || PdfError::new(ErrorCode::Malformed, operation);
    let fields = widths(objects, dictionary)?;
    let [kind, ..] = fields;
    let width = fields.iter().sum::<usize>();
    // Free entries past this many cost more as rows than `bytes` of runs.
    let short = |bytes: usize| {
        u64::try_from(bytes.checked_div(width).unwrap_or_default()).unwrap_or(u64::MAX)
    };
    // Rows fit in `room`; runs in one per subsection, bookkeeping as its fixed overhead, bounded
    // by the pairs `Index` holds read, and in what cutting free entries from rows gives them: a
    // room of its decoded size fits it. Overlapping subsections cut one more run each.
    let (mut for_rows, mut for_runs, mut overlaps) = (room, 0_usize, 0_usize);
    let mut subsections = Subsections::of(objects, dictionary)?;
    let (mut rows, mut runs) = (Vec::new(), Vec::<Run>::new());
    // Free entries ending the last run of rows.
    let mut streak = 0_u64;
    let mut row = [0; ENTRY_MAX];
    let bytes = row.get_mut(..width).ok_or_else(malformed)?;
    while let Some((first, count)) = subsections.next()? {
        if count > 0 {
            for_runs = for_runs.saturating_add(RUN);
            overlaps = overlaps.saturating_add(RUN);
        }
        for number in first..first.saturating_add(count) {
            if pull::fill(data, bytes)? < width {
                return Err(malformed());
            }
            let typed = bytes
                .get(..kind)
                .unwrap_or_default()
                .iter()
                .fold(0_u64, |value, byte| {
                    value.wrapping_shl(8) | u64::from(*byte)
                });
            let free = kind > 0 && !matches!(typed, 1 | 2);
            // Whether it follows on a run of rows, or of free entries.
            let joined = runs
                .last()
                .filter(|run| run.first.saturating_add(run.count) == number)
                .map(|run| run.at.is_some());
            if joined == Some(false) && free {
                if let Some(run) = runs.last_mut() {
                    run.count = run.count.saturating_add(1);
                }
                continue;
            }
            reserve(&mut rows, width, for_rows, operation)?;
            if joined != Some(true) {
                reserve(&mut runs, 1, for_runs, operation)?;
                runs.push(Run {
                    at: Some(rows.len()),
                    count: 0,
                    first: number,
                });
                streak = 0;
            }
            rows.extend_from_slice(bytes);
            streak = if free { streak.saturating_add(1) } else { 0 };
            let Some(run) = runs.last_mut() else {
                continue;
            };
            run.count = run.count.saturating_add(1);
            // Cut, they cost the run after them, and from a run's middle a free run too.
            let whole = run.count == streak;
            let cost = if whole { RUN } else { RUN.saturating_mul(2) };
            if streak > short(cost) && rows.capacity().saturating_add(cost) <= for_rows {
                for_rows = for_rows.saturating_sub(cost);
                for_runs = for_runs.saturating_add(cost);
                let cut = usize::try_from(streak).unwrap_or(usize::MAX);
                rows.truncate(rows.len().saturating_sub(cut.saturating_mul(width)));
                if whole {
                    run.at = None;
                } else {
                    run.count = run.count.saturating_sub(streak);
                    reserve(&mut runs, 1, for_runs, operation)?;
                    runs.push(Run {
                        at: None,
                        count: streak,
                        first: number.saturating_add(1).saturating_sub(streak),
                    });
                }
                streak = 0;
            }
        }
    }
    // A byte more reaches the end where the data ends with the entries, so that its checks are
    // made; data past them is left undecoded, and malformed when strict.
    if data.pull(&mut [0])? > 0 && objects.strict() {
        return Err(malformed());
    }
    // Subsections out of order are sorted; overlapping, the later wins (7.5.8.2), cut into at most
    // one more run per subsection.
    if !runs.windows(2).all(
        |pair| matches!(pair, [one, other] if one.first.saturating_add(one.count) <= other.first),
    ) {
        runs = disjoint(runs, width, for_runs.saturating_add(overlaps), operation)?;
    }
    Ok(Section {
        dictionary,
        fields,
        links,
        places: None,
        rows: rows.into_boxed_slice(),
        runs: runs.into_boxed_slice(),
    })
}

/// Makes room in `items` for `more` more, growing it at most twofold and to at most `bytes`; past
/// that, [`ErrorCode::LimitExceeded`].
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past `bytes`.
fn reserve<T>(
    items: &mut Vec<T>,
    more: usize,
    bytes: usize,
    operation: &'static str,
) -> Result<(), PdfError> {
    let needed = items.len().saturating_add(more);
    let most = bytes
        .checked_div(size_of::<T>())
        .unwrap_or(usize::MAX)
        .max(items.capacity());
    if needed > most {
        return Err(PdfError::new(ErrorCode::LimitExceeded, operation));
    }
    if needed > items.capacity() {
        let wanted = needed.max(items.capacity().saturating_mul(2)).min(most);
        items.reserve_exact(wanted.saturating_sub(items.len()));
    }
    Ok(())
}

/// The byte widths of the entries' three fields, `W` (ISO 32000-2:2020, 7.5.8.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`] for a damaged dictionary or a `W` no array of three widths in range, [`ErrorCode::LimitExceeded`] for a field wider than 8 bytes, past a limit or out of work, [`ErrorCode::Io`] if the source fails, [`ErrorCode::BudgetExceeded`] past the memory budget, [`ErrorCode::Cancelled`] when the progress callback cancels, [`ErrorCode::StaleHandle`] once the document changed.
fn widths(objects: Objects<'_>, dictionary: At) -> Result<[usize; 3], PdfError> {
    let malformed = || objects.malformed();
    let mut array = objects.reader(
        objects
            .get(dictionary, b"W")?
            .as_ref()
            .and_then(Value::array)
            .ok_or_else(malformed)?,
    )?;
    let (
        Token::ArrayStart,
        Token::Integer(kind),
        Token::Integer(middle),
        Token::Integer(last),
        Token::ArrayEnd,
    ) = (
        array.token()?,
        array.token()?,
        array.token()?,
        array.token()?,
        array.token()?,
    )
    else {
        return Err(malformed());
    };
    if kind < 0 || middle < 1 || last < 0 {
        return Err(malformed());
    }
    if kind > FIELD_MAX || middle > FIELD_MAX || last > FIELD_MAX {
        return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
    }
    Ok([kind, middle, last].map(|width| usize::try_from(width).unwrap_or_default()))
}
