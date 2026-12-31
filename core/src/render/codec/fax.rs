//! `CCITTFaxDecode` through hayro-ccitt (ISO 32000-2:2020, 7.4.6).

use alloc::rc::Rc;
use alloc::sync::Arc;
use core::cmp::Ordering;
use core::slice::ChunksExactMut;
use core::sync::atomic::{AtomicBool, Ordering as Memory};

use hayro_ccitt::{CancelHandle, DecodeSettings, Decoder, EncodingMode};

use crate::overlay::Object;
use crate::render::OPERATION;
use crate::render::codec::{self, Held, Info};
use crate::render::data::{self, Bytes};
use crate::render::job::Job;
use crate::{PdfError, pull};

/// The bytes of a decoder's fixed state.
const BASE: u64 = 64;

/// The bytes a change of colour takes: two lists that grow by doubling.
const CHANGE: u64 = 24;

/// The most columns: their positions stay far from overflow.
const COLUMNS: u32 = 0x100_0000;

/// Work of a row beside its bytes: about 80 ns.
pub(crate) const ROW_WORK: u64 = 16;

/// CCITT data whose rows are decoded only as they are read.
pub(crate) struct Coded {
    /// A byte of white.
    blank: u8,
    /// The data.
    data: Rc<Bytes>,
    /// The decoder's settings.
    settings: DecodeSettings,
}

impl Coded {
    /// The columns.
    pub(crate) const fn columns(&self) -> u32 {
        self.settings.columns
    }

    /// `data` of an image of `size` under `parameters`.
    ///
    /// # Errors
    ///
    /// As [`parsed`].
    pub(crate) fn new(
        job: &Job<'_>,
        data: Rc<Bytes>,
        parameters: &Object,
        size: [u32; 2],
    ) -> Result<Self, PdfError> {
        let (settings, blank) = parsed(job, &data, parameters, size)?;
        Ok(Self {
            blank,
            data,
            settings,
        })
    }

    /// Gives `each` the rows as they are decoded, as [`decode`] gives them, holding one: as many
    /// as the image has, those missing white. Where it decodes again, they start again from row 0.
    ///
    /// # Errors
    ///
    /// The first error of `each`, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past
    /// the room or out of work, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when
    /// memory runs out, as [`Job::warn`] under strict for damaged or short data, or
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) by the progress callback or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
    pub(crate) fn rows(&self, job: &Job<'_>, each: &mut Take<'_>) -> Result<(), PdfError> {
        let mut settings = self.settings.clone();
        let [width, height] = [settings.columns, settings.rows];
        let stride = u64::from(width.div_ceil(8));
        let (state, reading) = costs(&self.data, width);
        let lent = Rc::new(());
        job.lend(&lent, stride.saturating_add(state))?;
        let work = stride
            .saturating_add(ROW_WORK)
            .saturating_mul(u64::from(height))
            .saturating_add(reading);
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        settings.cancel = Some(CancelHandle::new(move || stopped.load(Memory::Relaxed)));
        let mut rows = Given {
            blank: self.blank,
            each,
            failed: None,
            row: pull::filled(
                usize::try_from(stride).map_err(|_error| job.limit())?,
                self.blank,
                OPERATION,
            )?,
            stop,
            width,
            written: 0,
        };
        let written = passes(job, settings, &mut |current, _again| {
            rows.written = 0;
            let sound = pass(job, &self.data, current, &mut rows, work)?;
            rows.failed.take().map_or(Ok((sound, rows.written)), Err)
        })?;
        rows.row.fill(self.blank);
        for index in written..height {
            (rows.each)(index, &rows.row)?;
        }
        Ok(())
    }
}

/// Rows given as they are decoded; the first error stops the decoder.
struct Given<'each> {
    /// A byte of white.
    blank: u8,
    /// What takes each row.
    each: &'each mut Take<'each>,
    /// Its first error.
    failed: Option<PdfError>,
    /// The row.
    row: Vec<u8>,
    /// Stops the decoder.
    stop: Arc<AtomicBool>,
    /// The columns.
    width: u32,
    /// The rows given.
    written: u32,
}

impl Decoder for Given<'_> {
    fn push_row(&mut self, changes: &[u32]) {
        self.row.fill(self.blank);
        drawn(&mut self.row, changes, self.width);
        if let Err(error) = (self.each)(self.written, &self.row) {
            self.failed = Some(error);
            self.stop.store(true, Memory::Relaxed);
        }
        self.written = self.written.saturating_add(1);
    }
}

/// What decoding an image takes at most.
pub(crate) struct Most {
    /// The bytes held.
    pub bytes: u64,
    /// The columns decoded.
    pub columns: u32,
    /// The work.
    pub work: u64,
}

/// Decodes from row 0 under the settings, `true` on the second pass: whether sound, and the rows.
type Pass<'pass> = dyn FnMut(&DecodeSettings, bool) -> Result<(bool, u32), PdfError> + 'pass;

/// The rows decoded so far.
struct Rows<'row> {
    /// The rows left.
    left: ChunksExactMut<'row, u8>,
    /// The columns.
    width: u32,
    /// The rows written.
    written: u32,
}

impl Decoder for Rows<'_> {
    fn push_row(&mut self, changes: &[u32]) {
        let Some(row) = self.left.next() else {
            return;
        };
        self.written = self.written.saturating_add(1);
        drawn(row, changes, self.width);
    }
}

/// Takes row `index`, packed.
type Take<'take> = dyn FnMut(u32, &[u8]) -> Result<(), PdfError> + 'take;

/// The bytes of a decoder's state over `data` of `width` columns, and its work beside the samples'.
fn costs(data: &[u8], width: u32) -> (u64, u64) {
    let bits = codec::wide(data.len()).saturating_mul(8);
    // A row changes colour at most once a column and once a bit of the data.
    let changes = u64::from(width).min(bits.saturating_add(4));
    let state = changes.saturating_mul(CHANGE).saturating_add(BASE);
    // A bit can end a run, which costs about two units.
    (state, bits.saturating_mul(2))
}

/// The samples of `data`: as many rows as the image has, those missing white.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) for data, samples or work past a
/// limit, [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for bad parameters or, under
/// strict, damaged data, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown
/// filter or security handler, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when
/// memory runs out, [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) by the progress callback or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed, as
/// [`settings`] and [`codec::filled`].
pub(crate) fn decode(
    job: &Job<'_>,
    data: &[u8],
    parameters: &Object,
    size: [u32; 2],
) -> Result<Held, PdfError> {
    let (settings, blank) = parsed(job, data, parameters, size)?;
    let [width, height] = [settings.columns, settings.rows];
    let stride = u64::from(width.div_ceil(8));
    let output = stride.saturating_mul(u64::from(height));
    let (state, reading) = costs(data, width);
    codec::charged(job, output.saturating_add(state))?;
    let work = output.saturating_add(reading);
    let mut samples = codec::filled(job, output, blank)?;
    let row = usize::try_from(stride).map_err(|_error| job.limit())?;
    let _written: u32 = passes(job, settings, &mut |current, again| {
        if again {
            // In the same room, from blank.
            samples.fill(blank);
        }
        let mut rows = Rows {
            left: samples.chunks_exact_mut(row),
            width,
            written: 0,
        };
        let sound = pass(job, data, current, &mut rows, work)?;
        Ok((sound, rows.written))
    })?;
    Ok(Held {
        alpha: None,
        data: samples,
        implied: None,
        info: Info {
            bits: 1,
            components: 1,
            height,
            width,
        },
        premultiplied: false,
    })
}

/// Draws on `row`, of `width` columns, the black between the `changes` of colour from white.
fn drawn(row: &mut [u8], changes: &[u32], width: u32) {
    for span in changes.chunks(2) {
        let start = span.first().copied().unwrap_or(width);
        let end = span.get(1).copied().unwrap_or(width).min(width);
        if start < end {
            flip(row, start, end);
        }
    }
}

/// The Boolean `key` of `parameters`, `default` when missing.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged value or one not a Boolean,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work,
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or security
/// handler, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) by the progress callback or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed, as
/// [`data::entry`].
fn flag(job: &Job<'_>, parameters: &Object, key: &[u8], default: bool) -> Result<bool, PdfError> {
    match *data::entry(job, parameters, key)?.value() {
        Object::Null => Ok(default),
        Object::Boolean(value) => Ok(value),
        Object::Array(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Name(_)
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => Err(job.objects.malformed()),
    }
}

/// Turns the pixels of `row` from `start` to before `end` to the other colour.
fn flip(row: &mut [u8], start: u32, end: u32) {
    let last_pixel = end.saturating_sub(1);
    let bytes = [start >> 3_u32, last_pixel >> 3_u32].map(usize::try_from);
    let [Ok(first), Ok(last)] = bytes else {
        return;
    };
    let Some(span) = row.get_mut(first..=last) else {
        return;
    };
    let tail = last.saturating_sub(first);
    for (index, byte) in span.iter_mut().enumerate() {
        let mut mask = 0xFF_u8;
        if index == 0 {
            mask &= 0xFF_u8.wrapping_shr(start & 7);
        }
        if index == tail {
            mask &= 0xFF_u8.wrapping_shl(7_u32.saturating_sub(last_pixel & 7));
        }
        *byte ^= mask;
    }
}

/// The integer `key` of `parameters`, `default` when missing.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a damaged value or one not an integer,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit or out of work,
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or security
/// handler, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) by the progress callback or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed, as
/// [`data::entry`].
fn integer(job: &Job<'_>, parameters: &Object, key: &[u8], default: i64) -> Result<i64, PdfError> {
    match *data::entry(job, parameters, key)?.value() {
        Object::Null => Ok(default),
        Object::Integer(value) => Ok(value),
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Name(_)
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => Err(job.objects.malformed()),
    }
}

/// The most that [`decode`] takes under `parameters` for an image of `size`, reading its data and
/// opening it again, one read taking at most `stored`; `None` where a parameter must be resolved or
/// it fails.
pub(crate) fn most(parameters: &Object, size: [u32; 2], stored: u64) -> Option<Most> {
    let mut listed = data::pairs(parameters).into_iter().flatten();
    if listed.any(|pair| matches!(pair.1, Object::Reference(_))) {
        return None;
    }
    let columns = match *data::stored(parameters, b"Columns") {
        Object::Null => 1728,
        Object::Integer(value) => u32::try_from(value)
            .ok()
            .filter(|found| *found <= COLUMNS)?,
        Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Name(_)
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_) => return None,
    };
    let [_, height] = size;
    let output = u64::from(columns.div_ceil(8)).saturating_mul(u64::from(height));
    // Two passes, each two units a bit, and two reads, each a unit a byte beside `stored`.
    let work = output
        .saturating_mul(2)
        .saturating_add(stored.saturating_mul(36));
    // Each parameter read takes a unit an entry and the work of copying it, under its size.
    let read = data::size(parameters).saturating_mul(8);
    // The data, twice while it grows, the samples and the changes.
    let bytes = output
        .saturating_add(stored.saturating_mul(4))
        .saturating_add(u64::from(columns).saturating_mul(CHANGE))
        .saturating_add(BASE);
    Some(Most {
        bytes,
        columns,
        work: work.saturating_add(read),
    })
}

/// The settings of `data` under `parameters` for an image of `size`, and a byte of white.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) for data past what the decoder
/// reads, else as [`settings`] and [`flag`].
fn parsed(
    job: &Job<'_>,
    data: &[u8],
    parameters: &Object,
    size: [u32; 2],
) -> Result<(DecodeSettings, u8), PdfError> {
    codec::admitted(job, data)?;
    let settings = settings(job, parameters, size)?;
    let black_is_one = flag(job, parameters, b"BlackIs1", false)?;
    Ok((settings, if black_is_one { 0 } else { 0xFF }))
}

/// Decodes `data` into `rows` for `work` units: whether it was sound.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) out of work,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) by the progress callback or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
fn pass(
    job: &Job<'_>,
    data: &[u8],
    settings: &DecodeSettings,
    rows: &mut impl Decoder,
    work: u64,
) -> Result<bool, PdfError> {
    job.spend(work)?;
    Ok(hayro_ccitt::decode(data, rows, settings).is_ok())
}

/// Decodes by `pass` under `settings`, warning where the data is damaged or short and, where
/// strict refused it, decoding again leniently (7.4.6): the rows the last pass gave.
///
/// # Errors
///
/// The first error of `pass`, else as [`Job::warn`]:
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) under strict for damaged or short data,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) out of work,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) by the progress callback or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed.
fn passes(
    job: &Job<'_>,
    mut settings: DecodeSettings,
    pass: &mut Pass<'_>,
) -> Result<u32, PdfError> {
    let (sound, written) = pass(&settings, false)?;
    if !sound || written < settings.rows {
        job.warn("7.4.6", "CCITT data damaged or short")?;
    }
    if !sound && settings.strict {
        settings.strict = false;
        return pass(&settings, true).map(|(_sound, again)| again);
    }
    Ok(written)
}

/// The decoder's settings (Table 11). `Rows` gives way to the image's height, which is never 0:
/// without rows the decoder has no end.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for `Columns` below 1, no rows or a
/// damaged or mistyped entry, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past
/// [`COLUMNS`] columns, a limit or the work,
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an unknown filter or security
/// handler, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) when the source fails,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) by the progress callback or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed, as
/// [`integer`] and [`flag`].
fn settings(
    job: &Job<'_>,
    parameters: &Object,
    size: [u32; 2],
) -> Result<DecodeSettings, PdfError> {
    let declared = integer(job, parameters, b"Columns", 1728)?;
    let [_, rows] = size;
    if declared < 1 || rows == 0 {
        return Err(job.objects.malformed());
    }
    let columns = u32::try_from(declared)
        .ok()
        .filter(|found| *found <= COLUMNS)
        .ok_or_else(|| job.limit())?;
    let encoding = match integer(job, parameters, b"K", 0)?.cmp(&0) {
        Ordering::Less => EncodingMode::Group4,
        Ordering::Equal => EncodingMode::Group3_1D,
        Ordering::Greater => EncodingMode::Group3_2D,
    };
    // Strict checks EOLs in Group 3 data that starts with one, which Table 11 need not have.
    let strict = matches!(encoding, EncodingMode::Group4);
    Ok(DecodeSettings {
        cancel: None,
        columns,
        encoding,
        end_of_block: flag(job, parameters, b"EndOfBlock", true)?,
        end_of_line: flag(job, parameters, b"EndOfLine", false)?,
        rows,
        rows_are_byte_aligned: flag(job, parameters, b"EncodedByteAlign", false)?,
        strict,
    })
}
