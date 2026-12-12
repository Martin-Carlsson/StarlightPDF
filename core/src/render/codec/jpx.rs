//! `JPXDecode` through hayro-jpeg2000, behind a guard (ISO 32000-2:2020, 7.4.9;
//! ISO/IEC 15444-1).
//!
//! The boxes are read in the core. The codestream's headers, every tile-part's included, are
//! walked as the decoder walks them, then it gets the codestream in empty boxes, so that its
//! palette and colour code never runs.

mod guard;

use alloc::rc::Rc;
use core::mem;

use hayro_jpeg2000::{ComponentData, DecodeSettings, DecodedImage, DecoderContext, Image};

use crate::PdfError;
use crate::render::codec::boxes::{self, Channel};
use crate::render::codec::{self, Held, Info};
use crate::render::fixed::Fixed;
use crate::render::job::Job;
use guard::{guard, sample_work, without_lengths};

/// Work of a byte of the data: the passes read it bit by bit.
const INPUT_WORK: u64 = 8;

/// The spare bytes the data needs before it, for the boxes the decoder reads.
pub(crate) const ROOM: usize = WRAPPER.len();

/// Signature, file type, an empty header, so that nothing is converted, and a box of a codestream
/// to the end.
const WRAPPER: &[u8] =
    b"\0\0\0\x0cjP  \r\n\x87\n\0\0\0\x14ftypjp2 \0\0\0\0jp2 \0\0\0\x08jp2h\0\0\0\0jp2c";

/// The pixels of `stored` as `channels` order them, indices looked up.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for no components or channels,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) for samples past the room or out
/// of work, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) by the progress callback or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed, as
/// [`codec::filled`].
fn arranged(
    job: &Job<'_>,
    decoded: &DecodedImage<'_>,
    stored: &[u8],
    channels: &[Channel],
) -> Result<Vec<u8>, PdfError> {
    let parts = decoded.components();
    let stride = parts.len();
    if stride == 0 || channels.is_empty() {
        return Err(job.objects.malformed());
    }
    // A looked-up channel's table and its component's samples.
    let lookups: Vec<Option<(&[u8], &[f32])>> = channels
        .iter()
        .map(|channel| {
            let samples = parts.get(channel.component).map(ComponentData::samples);
            channel
                .table
                .as_deref()
                .map(|table| (table, samples.unwrap_or_default()))
        })
        .collect();
    let pixels = stored.chunks_exact(stride);
    let total = codec::wide(pixels.len()).saturating_mul(codec::wide(channels.len()));
    let mut found = codec::filled(job, total, 0)?;
    let outputs = found.chunks_exact_mut(channels.len());
    for (index, (pixel, out)) in pixels.zip(outputs).enumerate() {
        // The component last looked up and its index: a palette's channels share one.
        let mut looked: Option<(usize, usize)> = None;
        for ((channel, lookup), slot) in channels.iter().zip(&lookups).zip(out.iter_mut()) {
            let component = channel.component;
            *slot = match *lookup {
                None => pixel.get(component).copied().unwrap_or_default(),
                Some((table, samples)) => {
                    let place = match looked {
                        Some((last, place)) if last == component => place,
                        _ => {
                            let place = samples.get(index).map_or(0, |value| nearest(*value));
                            looked = Some((component, place));
                            place
                        }
                    };
                    let last = table.len().saturating_sub(1);
                    table.get(place.min(last)).copied().unwrap_or_default()
                }
            };
        }
    }
    Ok(found)
}

/// The samples of `data` after its first [`ROOM`] bytes, which are spare, in 8 bits, or fewer
/// where one component has 1, 2 or 4; one of `indices` as they are.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for damaged data or, under strict, data
/// cut short, [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for what the decoder would
/// get wrong or over 255 channels, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded)
/// past the room or work, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when
/// memory runs out, [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) by the progress callback
/// or [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed, as
/// [`guard()`] and [`boxes::layout`].
pub(crate) fn decode(
    job: &Job<'_>,
    data: &mut [u8],
    target: [u32; 2],
    indices: bool,
) -> Result<Held, PdfError> {
    // The data counts while it is decoded.
    let lent = Rc::new(());
    job.lend(&lent, codec::wide(data.len()))?;
    let own = data.get(ROOM..).unwrap_or_default();
    codec::admitted(job, own)?;
    let mut file = boxes::read(job, own)?;
    if indices && file.palette.is_some() {
        // The dictionary's space outranks the file's, and the palette's channels go with it.
        (file.palette, file.mapping, file.definitions) = (None, None, None);
    }
    let frame = guard(job, file.codestream)?;
    let components = frame.depths.len();
    let layout = boxes::layout(job, &file, components)?;
    let channels = &layout.channels;
    let small = frame
        .depths
        .first()
        .copied()
        .filter(|_| components == 1 && file.palette.is_none())
        .and_then(|depth| match depth {
            1 | 2 | 4 => Some(depth),
            // Indices of another depth are not scaled to 8 bits: they stay.
            _ => indices.then_some(8),
        });
    let plain = small.is_none()
        && channels.len() == components
        && channels
            .iter()
            .enumerate()
            .all(|(index, channel)| channel.component == index && channel.table.is_none());
    let pixels = frame
        .samples
        .checked_div(codec::wide(components))
        .unwrap_or(0);
    let made = if plain {
        0
    } else {
        // A copy, and a palette's columns.
        pixels
            .saturating_add(0x1_0000)
            .saturating_mul(codec::wide(channels.len()))
    };
    let input = codec::wide(file.codestream.len());
    let profile = file.profile;
    let bytes = frame
        .bytes
        .saturating_add(frame.samples)
        .saturating_add(profile)
        .saturating_add(made);
    codec::charged(job, bytes)?;
    let work = frame
        .work
        .saturating_add(frame.samples.saturating_mul(sample_work(frame.bitplanes)))
        .saturating_add(input.saturating_mul(INPUT_WORK))
        .saturating_add(made);
    job.spend(work)?;
    if frame.damaged {
        job.warn("7.4.9", "JPX data damaged or short")?;
    }
    let settings = DecodeSettings {
        resolve_palette_indices: false,
        strict: false,
        // Averaged indices would be other colours.
        target_resolution: (file.palette.is_none() && small.is_none()).then(|| target.into()),
    };
    let implied = mem::take(&mut file.implied);
    let (at, length) = (file.at, file.codestream.len());
    let malformed = || job.objects.malformed();
    // The boxes the decoder reads go just before the codestream, in place: no copy is made.
    let end = at.saturating_add(ROOM).saturating_add(length);
    let mut wrapped = data.get_mut(at..end).ok_or_else(malformed)?;
    if frame.lengths {
        let kept = without_lengths(wrapped.get_mut(ROOM..).unwrap_or_default());
        wrapped = wrapped
            .get_mut(..ROOM.saturating_add(kept))
            .ok_or_else(malformed)?;
    }
    wrapped
        .get_mut(..ROOM)
        .ok_or_else(malformed)?
        .copy_from_slice(WRAPPER);
    let image = Image::new(wrapped, &settings).map_err(|_error| malformed())?;
    let mut context = DecoderContext::default();
    let decoded = image.decode(&mut context).map_err(|_error| malformed())?;
    let (width, height) = (image.width(), image.height());
    let size = u64::from(width).saturating_mul(u64::from(height));
    let stored = stored(job, &decoded, size, components)?;
    let samples = if let Some(depth) = small {
        packed(job, &decoded, [width, height], depth)?
    } else if plain {
        stored
    } else {
        arranged(job, &decoded, &stored, channels)?
    };
    Ok(Held {
        alpha: layout.alpha,
        data: samples,
        implied,
        info: Info {
            bits: small.unwrap_or(8),
            components: u8::try_from(channels.len()).map_err(|_error| job.unsupported())?,
            height,
            width,
        },
        premultiplied: layout.premultiplied,
    })
}

/// The integer nearest to a decoded sample; 0 below it.
fn nearest(sample: f32) -> usize {
    let half = Fixed::from_bits(1_i64 << 31_u32);
    let rounded = Fixed::from_f64(f64::from(sample)).plus(half).floor();
    usize::try_from(rounded.max(0)).unwrap_or(usize::MAX)
}

/// The samples of the one component in rows of `depth` bits.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for no component or an empty row,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) for samples past the room or out
/// of work, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) by the progress callback or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed, as
/// [`codec::filled`].
fn packed(
    job: &Job<'_>,
    decoded: &DecodedImage<'_>,
    size: [u32; 2],
    depth: u8,
) -> Result<Vec<u8>, PdfError> {
    let [width, height] = size;
    let bits = u32::from(depth);
    let stride = u64::from(width).saturating_mul(u64::from(bits)).div_ceil(8);
    let total = stride.saturating_mul(u64::from(height));
    let mut found = codec::filled(job, total, 0)?;
    let parts = decoded.components();
    let samples = parts
        .first()
        .ok_or_else(|| job.objects.malformed())?
        .samples();
    let top = usize::from(u8::MAX.wrapping_shr(8_u32.saturating_sub(bits)));
    let across = usize::try_from(width).map_err(|_error| job.limit())?;
    let bytes = usize::try_from(stride).map_err(|_error| job.limit())?;
    if across == 0 || bytes == 0 {
        return Err(job.objects.malformed());
    }
    for (out, row) in found
        .chunks_exact_mut(bytes)
        .zip(samples.chunks_exact(across))
    {
        let mut at = 0_u32;
        for sample in row {
            let value = u8::try_from(nearest(*sample).min(top)).unwrap_or_default();
            let shift = 8_u32.saturating_sub(bits).saturating_sub(at & 7);
            let place = usize::try_from(at >> 3_u32).unwrap_or(usize::MAX);
            if let Some(byte) = out.get_mut(place) {
                *byte |= value.wrapping_shl(shift);
            }
            at = at.saturating_add(bits);
        }
    }
    Ok(found)
}

/// The interleaved 8-bit samples of all `components` as the decoder rounds them.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for components unlike the header's,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) for samples past the room or out
/// of work, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) by the progress callback or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) once the document changed, as
/// [`codec::filled`].
fn stored(
    job: &Job<'_>,
    decoded: &DecodedImage<'_>,
    pixels: u64,
    components: usize,
) -> Result<Vec<u8>, PdfError> {
    let parts = decoded.components();
    let whole = parts.len() == components
        && parts
            .iter()
            .all(|part| codec::wide(part.samples().len()) == pixels);
    if !whole {
        return Err(job.objects.malformed());
    }
    let total = pixels.saturating_mul(codec::wide(components));
    let mut found = codec::filled(job, total, 0)?;
    decoded.store_u8_into(&mut found);
    Ok(found)
}
