//! `CCITTFaxDecode` through hayro-ccitt (ISO 32000-2:2020, 7.4.6).

use core::cmp::Ordering;
use core::slice::ChunksExactMut;

use hayro_ccitt::{DecodeSettings, Decoder, EncodingMode};

use crate::PdfError;
use crate::overlay::Object;
use crate::render::codec::{self, Held, Info};
use crate::render::data;
use crate::render::job::Job;

/// The bytes of a decoder's fixed state.
const BASE: u64 = 64;

/// The bytes a change of colour takes: two lists that grow by doubling.
const CHANGE: u64 = 24;

/// The most columns: their positions stay far from overflow.
const COLUMNS: u32 = 0x100_0000;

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
        for span in changes.chunks(2) {
            let start = span.first().copied().unwrap_or(self.width);
            let end = span.get(1).copied().unwrap_or(self.width).min(self.width);
            if start < end {
                flip(row, start, end);
            }
        }
    }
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
    codec::admitted(job, data)?;
    let mut settings = settings(job, parameters, size)?;
    let black_is_one = flag(job, parameters, b"BlackIs1", false)?;
    let [width, height] = [settings.columns, settings.rows];
    let stride = u64::from(width.div_ceil(8));
    let output = stride.saturating_mul(u64::from(height));
    let bits = codec::wide(data.len()).saturating_mul(8);
    // A row changes colour at most once a column and once a bit of the data.
    let changes = u64::from(width).min(bits.saturating_add(4));
    let state = changes.saturating_mul(CHANGE).saturating_add(BASE);
    codec::charged(job, output.saturating_add(state))?;
    // A bit can end a run, which costs about two units.
    let work = output.saturating_add(bits.saturating_mul(2));
    let blank = if black_is_one { 0 } else { 0xFF };
    let mut samples = codec::filled(job, output, blank)?;
    let row = usize::try_from(stride).map_err(|_error| job.limit())?;
    let (sound, written) = pass(job, data, &settings, samples.chunks_exact_mut(row), work)?;
    if !sound || written < height {
        job.warn("7.4.6", "CCITT data damaged or short")?;
    }
    if !sound && settings.strict {
        // Again leniently, in the same room, from blank.
        samples.fill(blank);
        settings.strict = false;
        let (_sound, _written) = pass(job, data, &settings, samples.chunks_exact_mut(row), work)?;
    }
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

/// Decodes `data` into `rows` for `work` units: whether it was sound, and the rows written.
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
    left: ChunksExactMut<'_, u8>,
    work: u64,
) -> Result<(bool, u32), PdfError> {
    job.spend(work)?;
    let mut rows = Rows {
        left,
        width: settings.columns,
        written: 0,
    };
    let sound = hayro_ccitt::decode(data, &mut rows, settings).is_ok();
    Ok((sound, rows.written))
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
