//! Images turned grey (ISO 32000-2:2020, 7.3.10, 7.4.9, 8.6.6.3, 8.9.5, 8.9.7, 10.4.2.2, 11.6.5.3).
//!
//! Their samples read as the renderer reads them, each colour weighed and coded again, opacity in
//! JPX data a soft mask of its own; of an `Indexed` image, the table alone; of one of few bits a
//! sample, a table of the grey of each combination of them.

use alloc::rc::Rc;
use alloc::sync::Arc;
use core::cell::Cell;

use crate::PdfError;
use crate::inline::scanned_end;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::progress::Progress;
use crate::render::colour::{self, Converter, Intent, Space, Spaces};
use crate::render::data::{self, Resolved, Scope};
use crate::render::fixed::{self, Fixed, quotient, saturated};
use crate::render::function::{self, VALUES};
use crate::render::image::{self, Unpacked};
use crate::render::interpret::content::Operations;
use crate::render::interpret::{Run, inline};
use crate::render::job::Job;
use crate::render::optimize::gray::content::Recalled;
use crate::render::optimize::gray::{
    GRAY, Lazy, Resources, defaulted, grey, lookups, rank, readable, space, standing, streamed,
    toned,
};
use crate::render::optimize::images::device_name;
use crate::render::optimize::resample::{
    Coding, JPEG_SIDE, Resampled, Shrink, Source, cheapest, coder, fewest, jpeg_quality, level,
    sample, soft, stride, taken, zeroed,
};
use crate::store::Objects;
use crate::stream;
use crate::writer::{Body, Make, Rewrite, digits, external, hex_digits, since, size};

/// The entries of an image that its samples coded again replace.
const REPLACED: [&[u8]; 8] = [
    b"BitsPerComponent",
    b"ColorSpace",
    b"DL",
    b"Decode",
    b"DecodeParms",
    b"Filter",
    b"Mask",
    b"SMaskInData",
];

/// Of an image's samples coded again, how its colour key stays, its coding, the length of its
/// data, and what makes it.
type Chosen<'run> = (Key, Coding, u64, Box<dyn Make + 'run>);

/// The columns and rows of an image's data, and the pixels it holds where it ends before its last.
type Extent = ([u32; 2], Option<u64>);

/// An inline image turned grey, to be written.
pub(super) struct Inline {
    /// Its data as stored.
    data: Arc<[u8]>,
    /// Its entries and `ID`.
    head: Vec<u8>,
    /// Its samples coded again are written as hexadecimal digits (7.4.2).
    hex: bool,
    /// The image.
    image: Object,
    /// How its samples are coded again; none: its data stays.
    shape: Option<(Coding, Shape)>,
}

impl Inline {
    /// The bytes it takes, its data staying.
    fn kept(&self) -> u64 {
        size(self.head.len()).saturating_add(size(self.data.len()))
    }

    /// Writes it, drawn in `run`, to `out`, then `EI`.
    ///
    /// # Errors
    ///
    /// What `out` fails with, else as [`coded`]:
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
    pub(super) fn write(
        &self,
        run: &mut Run<'_, '_>,
        out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        out(&self.head)?;
        if let Some(shape) = self.shape {
            let image = data::made(run.job, self.image.clone(), None)?;
            if self.hex {
                let mut text = Vec::new();
                coded(run, &image, shape, &mut |bytes| {
                    text.clear();
                    text.extend(bytes.iter().flat_map(|&byte| hex_digits(byte)));
                    out(&text)
                })?;
                out(b">")?;
            } else {
                coded(run, &image, shape, out)?;
            }
        } else {
            out(&self.data)?;
        }
        out(b"\nEI")
    }
}

/// How the pixels a colour key masks stay unpainted as an image's samples are coded again
/// (8.9.6.4).
#[derive(Clone, Copy, Eq, PartialEq)]
enum Key {
    /// As this grey, which no sample it leaves takes.
    Grey(u8),
    /// As index 0 of 255 greys.
    Indexed,
    /// None masks it.
    None,
}

/// An image's rows turned grey, the same each time.
struct Picture<'run> {
    /// Where its data ends before its last pixel, the pixels it holds, once read.
    ended: Cell<Option<u64>>,
    /// The image.
    image: Object,
    /// The rendering intent it is drawn with, unless its own.
    intent: Intent,
    /// The source's objects.
    objects: Objects<'run>,
    /// The changes.
    overlay: Arc<Overlay>,
    /// Told of progress, and may cancel.
    progress: Option<&'run dyn Progress>,
    /// The resources that draw it.
    resources: Resources,
    /// How its samples are given.
    shape: Shape,
}

impl Source for Picture<'_> {
    fn held(&self) -> bool {
        false
    }

    fn rows(&self, each: &mut dyn FnMut(&[u16]) -> Result<(), PdfError>) -> Result<(), PdfError> {
        let given = (self.objects, &self.overlay, self.progress);
        let ended = drawn(given, (&self.resources, self.intent), |run| {
            let image = data::made(run.job, self.image.clone(), None)?;
            let mut found = image::unpacked(run, &image, false)?;
            sized(run, (&image, &mut found), self.shape, each)
        })?;
        self.ended.set(ended);
        Ok(())
    }
}

/// How an image turns grey, decided before its codings are measured.
enum Plan {
    /// Its entries alone change.
    Entries(Dictionary),
    /// Its samples are coded again, unless these entries alone, given, take fewer bytes; boxed, as
    /// the other variant is small.
    Samples(Box<Recoding>, Option<Dictionary>),
}

/// How far an image's data is known to reach (8.9.5).
#[derive(Clone, Copy)]
enum Reach {
    /// It ends after this many pixels, before its last.
    Cut(u64),
    /// Not read yet; where it ends early, its samples are coded again cut there.
    Cuttable,
    /// Not read yet; where it ends early, it stays.
    Uncuttable,
    /// It holds each pixel.
    Whole,
}

impl Reach {
    /// Once read, its data ending after `held` pixels where given; none where it then stays.
    const fn ending(self, held: Option<u64>) -> Option<Self> {
        match held {
            None => Some(Self::Whole),
            Some(_) if matches!(self, Self::Uncuttable) => None,
            Some(pixels) => Some(Self::Cut(pixels)),
        }
    }

    /// The pixels its data holds where it ends before its last.
    const fn held(self) -> Option<u64> {
        if let Self::Cut(pixels) = self {
            Some(pixels)
        } else {
            None
        }
    }

    /// Whether its data is read.
    const fn read(self) -> bool {
        matches!(self, Self::Cut(_) | Self::Whole)
    }
}

/// An image's samples coded again: its entries, the length of its data, and what makes it.
type Recoded<'run> = (Dictionary, u64, Box<dyn Make + 'run>);

/// How an image's samples are coded again, as far as decided before they are measured.
struct Recoding {
    /// Its samples to the index of each pixel's combination of them in this `Indexed` space, of
    /// these bits.
    combined: Option<(Object, u8)>,
    /// Its samples are of 8 bits.
    eight: bool,
    /// Its filters.
    filters: Vec<(Vec<u8>, Object)>,
    /// A colour key the renderer reads masks it.
    keyed: bool,
    /// Its `Mask` is an array.
    listed: bool,
    /// The soft mask the opacity of its JPX data becomes.
    mask: Option<(Dictionary, Vec<u8>)>,
    /// How far its data is known to reach.
    reach: Reach,
    /// Its dictionary's columns and rows, 0 for a side that cannot be read.
    sides: [u64; 2],
    /// Its data's columns and rows.
    size: [u32; 2],
}

/// The rows of an image grey whose colour key stays as a grey no other pixel takes, the key
/// instead index 0 of 255 greys after it (8.6.6.3, 8.9.6.4).
struct Rekeyed<'run> {
    /// The rows, the key that grey.
    first: Resampled<'run, Picture<'run>>,
    /// That grey.
    free: u8,
}

impl Source for Rekeyed<'_> {
    fn held(&self) -> bool {
        self.first.held()
    }

    fn rows(&self, each: &mut dyn FnMut(&[u16]) -> Result<(), PdfError>) -> Result<(), PdfError> {
        let wide = usize::try_from(self.first.to[0]).unwrap_or(usize::MAX);
        let mut row = zeroed::<u16>(self.first.objects, wide)?;
        self.first.rows(&mut |given| {
            for (slot, &value) in row.iter_mut().zip(given) {
                let tone = u8::try_from(value).unwrap_or(u8::MAX);
                *slot = u16::from(keyed(Key::Indexed, tone, tone == self.free));
            }
            each(row.get(..given.len()).unwrap_or_default())
        })
    }
}

/// How an image's samples are given again.
#[derive(Clone, Copy)]
struct Shape {
    /// The bits of the index of each pixel's combination of samples; none: a grey a pixel.
    depth: Option<u8>,
    /// How the pixels its colour key masks stay unpainted.
    key: Key,
    /// The columns and rows it is resized to; none: its own.
    to: Option<[u32; 2]>,
}

/// What turning an image grey changes.
enum Step {
    /// Its samples, to the index of each pixel's combination of them in this `Indexed` space of
    /// their greys, of these bits (8.6.6.3).
    Combined(Object, u8),
    /// Nothing.
    Keep,
    /// Its soft mask's `Matte`, to this; none: it goes (11.6.5.3).
    Matte(Option<Object>),
    /// Its samples.
    Samples,
    /// Its `Indexed` space, to this.
    Table(Object),
    /// Its space, to this `Indexed` one of the grey of each sample value, which takes in its
    /// `Decode` (8.6.6.3, 8.9.5.2).
    Values(Object),
}

/// An image's rows turned grey.
struct Tones {
    /// The channel of JPX data that is no colour (7.4.9).
    alpha: Option<usize>,
    /// Bits a sample.
    bits: u32,
    /// Colours a pixel.
    components: usize,
    /// The colours, converted.
    converter: Converter,
    /// What each component's samples map to (8.9.5.2).
    decode: Vec<[Fixed; 2]>,
    /// Each component's range masked by a colour key the renderer reads; empty: none (8.9.6.4).
    keys: Vec<[i64; 2]>,
    /// The largest sample.
    most: u32,
    /// Its colours are premultiplied by that channel, which is opacity (11.6.5.3).
    premultiplied: bool,
}

impl Tones {
    /// The grey of each combination of a pixel's samples, the first component's highest, and
    /// whether its colour key masks it (8.6.6.3, 8.9.6.4).
    ///
    /// # Errors
    ///
    /// As [`Converter::rgb`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for too few
    /// values or a failing tint transform,
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when work runs out,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
    fn combinations(&mut self, job: &Job<'_>) -> Result<Vec<(u8, bool)>, PdfError> {
        let count = self.components;
        let width = u32::try_from(count)
            .unwrap_or(u32::MAX)
            .saturating_mul(self.bits);
        let mut values = [Fixed::default(); VALUES];
        let mut table = Vec::new();
        for index in 0..1_u32.checked_shl(width).unwrap_or(0) {
            let (mut left, mut masked) = (index, !self.keys.is_empty());
            for (component, value) in values.iter_mut().take(count).enumerate().rev() {
                let found = left & self.most;
                if let Some(&[low, high]) = self.keys.get(component) {
                    masked &= (low..=high).contains(&i64::from(found));
                }
                *value = self.decoded(component, found);
                left = left.wrapping_shr(self.bits);
            }
            let given = values.get(..count).unwrap_or_default();
            table.push((fixed::byte(grey(self.converter.rgb(job, given)?)), masked));
        }
        Ok(table)
    }

    /// The sample `found` of the component `component` as its `Decode` maps it (8.9.5.2).
    fn decoded(&self, component: usize, found: u32) -> Fixed {
        let [from, to] = self.decode.get(component).copied().unwrap_or_default();
        let span = i128::from(to.bits()).saturating_sub(i128::from(from.bits()));
        let part = quotient(
            span.saturating_mul(i128::from(found)),
            i128::from(self.most),
        );
        let bits = i128::from(from.bits()).saturating_add(part.unwrap_or(0));
        Fixed::from_bits(saturated(bits))
    }

    /// Puts in `out` the index of each pixel's combination of samples of the row `raw`, the first
    /// component's highest.
    fn indices(&self, raw: &[u8], out: &mut [u16]) {
        let count = self.components;
        for (column, slot) in out.iter_mut().enumerate() {
            let first = column.saturating_mul(count);
            let index = (0..count).fold(0_u32, |index, component| {
                let found = sample(raw, first.saturating_add(component), self.bits);
                index.wrapping_shl(self.bits) | found
            });
            *slot = u16::try_from(index).unwrap_or(u16::MAX);
        }
    }

    /// [`Self::combinations`] where a pixel's grey is its samples' alone, of 8 bits at most a
    /// pixel: neither premultiplied nor with an opacity channel; none for others (11.6.5.3).
    ///
    /// # Errors
    ///
    /// As [`Converter::rgb`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for too few
    /// values or a failing tint transform,
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when work runs out,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
    fn lookup(&mut self, job: &Job<'_>) -> Result<Option<Vec<(u8, bool)>>, PdfError> {
        let width = u32::try_from(self.components)
            .unwrap_or(u32::MAX)
            .saturating_mul(self.bits);
        if self.premultiplied || self.alpha.is_some() || width > 8 {
            return Ok(None);
        }
        self.combinations(job).map(Some)
    }

    /// The rows of `image`, unpacked as `found`, its colour key read as the renderer reads it
    /// when `keyed`.
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a colour space not of its data's
    /// colours, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
    fn new(
        run: &mut Run<'_, '_>,
        image: &Object,
        found: &Unpacked<'_>,
        keyed: bool,
    ) -> Result<Self, PdfError> {
        let job = run.job;
        let read = painted(run, image, found)?;
        let components = read.components();
        let most = 1_u32.checked_shl(found.bits).unwrap_or(0).saturating_sub(1);
        let usual = (0..components)
            .map(|component| read.default_decode(component, most))
            .collect();
        let decode = decoding(job, image, found, usual)?;
        let ranges = if keyed {
            readable(function::numbers(job, image, b"Mask"))?.unwrap_or_default()
        } else {
            Vec::new()
        };
        let (pairs, odd) = ranges.as_chunks::<2>();
        let keys = if odd.is_empty() && pairs.len() == components {
            pairs.iter().map(|pair| pair.map(Fixed::floor)).collect()
        } else {
            Vec::new()
        };
        Ok(Self {
            alpha: found.alpha,
            bits: found.bits,
            components,
            converter: Converter::new(job, &read, intent(run, image)?)?,
            decode,
            keys,
            most,
            premultiplied: !found.matte.is_empty(),
        })
    }

    /// The opacity of the pixel `column` of the row `raw` among 255; 255 without (7.4.9).
    fn opacity(&self, raw: &[u8], column: usize) -> u16 {
        self.alpha.map_or(255, |alpha| {
            let count = self.components.saturating_add(1);
            let at = column.saturating_mul(count).saturating_add(alpha);
            level(sample(raw, at, self.bits), self.bits)
        })
    }

    /// The grey of the pixel `column` of the row `raw` as unfiltered data holds it, its colours
    /// in `values`, under `veil` where given, and whether its colour key masks it (11.6.5.3).
    ///
    /// # Errors
    ///
    /// As [`Converter::rgb`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for too few
    /// values or a failing tint transform,
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when work runs out,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
    fn pixel(
        &mut self,
        job: &Job<'_>,
        (raw, column, veil): (&[u8], usize, Option<&Veil<'_>>),
        values: &mut [Fixed; VALUES],
    ) -> Result<(u8, bool), PdfError> {
        let alpha = veil
            .and_then(|found| found.levels.get(column).copied())
            .unwrap_or(u16::MAX);
        let matte = veil.map_or(&[][..], |found| found.matte.as_slice());
        let skipped = self.alpha.unwrap_or(usize::MAX);
        let count = self
            .components
            .saturating_add(usize::from(self.alpha.is_some()));
        let mut masked = !self.keys.is_empty();
        let first = column.saturating_mul(count);
        let opacity = sample(raw, first.saturating_add(skipped), self.bits);
        for (component, value) in values.iter_mut().take(self.components).enumerate() {
            let at = component.saturating_add(usize::from(component >= skipped));
            let found = sample(raw, first.saturating_add(at), self.bits);
            if let Some(&[low, high]) = self.keys.get(component) {
                masked &= (low..=high).contains(&i64::from(found));
            }
            *value = self.decoded(component, found);
            if self.premultiplied && opacity < self.most {
                let [from, _] = self.decode.get(component).copied().unwrap_or_default();
                // The matte, each colour's lowest, undone (11.6.5.3).
                let off =
                    i128::from(value.minus(from).bits()).saturating_mul(i128::from(self.most));
                let way = quotient(off, i128::from(opacity)).map_or(0, saturated);
                *value = from.plus(Fixed::from_bits(way));
            }
            if alpha < u16::MAX
                && let Some(&low) = matte.get(component)
            {
                // The soft mask's matte undone, as the renderer undoes it (11.6.5.3).
                let off = i128::from(value.minus(low).bits()).saturating_mul(i128::from(u16::MAX));
                let way = quotient(off, i128::from(alpha)).map_or(0, saturated);
                *value = low.plus(Fixed::from_bits(way));
            }
        }
        let given = values.get(..self.components).unwrap_or_default();
        let mut tone = grey(self.converter.rgb(job, given)?);
        if let Some(low) = veil.and_then(|found| found.grey) {
            // Premultiplied again by the grey matte, which the renderer undoes.
            let off = i64::from(tone)
                .saturating_sub(i64::from(low))
                .saturating_mul(i64::from(alpha));
            let way = quotient(i128::from(off), i128::from(u16::MAX)).unwrap_or(0);
            let made = i128::from(low)
                .saturating_add(way)
                .clamp(0, i128::from(u16::MAX));
            tone = u16::try_from(made).unwrap_or(u16::MAX);
        }
        Ok((fixed::byte(tone), masked))
    }

    /// Turns the row `raw` as unfiltered data holds it into a grey sample a pixel in `out`, one
    /// masked as `key` keeps it: for index 0, the 254 others for the greys (8.9.6.4).
    ///
    /// # Errors
    ///
    /// As [`Converter::rgb`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for too few
    /// values or a failing tint transform,
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when work runs out,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
    fn row(
        &mut self,
        job: &Job<'_>,
        (raw, key): (&[u8], Key),
        veil: Option<&Veil<'_>>,
        out: &mut [u8],
    ) -> Result<(), PdfError> {
        let mut values = [Fixed::default(); VALUES];
        for (column, slot) in out.iter_mut().enumerate() {
            let (tone, masked) = self.pixel(job, (raw, column, veil), &mut values)?;
            *slot = keyed(key, tone, masked);
        }
        Ok(())
    }

    /// The grey of each combination of a pixel's samples, the first component's highest, a table
    /// (8.6.6.3).
    ///
    /// # Errors
    ///
    /// As [`Converter::rgb`]: [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for too few
    /// values or a failing tint transform,
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) when work runs out,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
    fn table(&mut self, job: &Job<'_>) -> Result<Vec<u8>, PdfError> {
        Ok(self
            .combinations(job)?
            .into_iter()
            .map(|pair| pair.0)
            .collect())
    }
}

/// The soft mask whose `Matte` an image's colours are premultiplied by, which the renderer undoes
/// (11.6.5.3).
struct Veil<'data> {
    /// What its samples map to (8.9.5.2).
    decode: [Fixed; 2],
    /// The grey of the matte written, which the grey of each pixel is premultiplied by again;
    /// none: it is written undone.
    grey: Option<u16>,
    /// Its opacity at each pixel of the row read.
    levels: Vec<u16>,
    /// Each colour's matte.
    matte: Vec<Fixed>,
    /// Its row as unfiltered data holds it.
    raw: Vec<u8>,
    /// Its samples.
    samples: Unpacked<'data>,
}

impl Veil<'_> {
    /// Reads its opacity at each pixel of its row `index` (8.9.5.2, 11.6.5.2).
    ///
    /// # Errors
    ///
    /// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
    /// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for its data that cannot be read,
    /// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
    /// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
    /// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
    /// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
    /// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
    fn read(&mut self, job: &Job<'_>, index: u32) -> Result<(), PdfError> {
        let _present: u32 = self.samples.rows.row(job, index, &mut self.raw)?;
        let bits = self.samples.bits;
        let most = 1_u32.checked_shl(bits).unwrap_or(0).saturating_sub(1);
        let [from, to] = self.decode;
        let span = i128::from(to.bits()).saturating_sub(i128::from(from.bits()));
        let count = self.samples.components.max(1);
        for (column, slot) in self.levels.iter_mut().enumerate() {
            let found = sample(&self.raw, column.saturating_mul(count), bits);
            let part = quotient(span.saturating_mul(i128::from(found)), i128::from(most));
            let value = i128::from(from.bits()).saturating_add(part.unwrap_or(0));
            *slot = Fixed::from_bits(saturated(value)).unit();
        }
        Ok(())
    }
}

/// Whether the renderer reads the colour key of `image`, drawn in `run`: of a pair of numbers a
/// component (8.9.6.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn accepted(run: &mut Run<'_, '_>, image: &Object) -> Result<bool, PdfError> {
    let read = data::made(run.job, image.clone(), None)?;
    let found = image::unpacked(run, &read, false)?;
    Ok(!Tones::new(run, read.value(), &found, true)?.keys.is_empty())
}

/// Whether `image`, drawn in `run`, is drawn in a space of one component grey already: `CalGray`
/// or `ICCBased` of a profile used, else of a grey `Alternate` (8.6.5.2, 8.6.5.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for its colour space that cannot be
/// read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn already(run: &mut Run<'_, '_>, image: &Object) -> Result<bool, PdfError> {
    let job = run.job;
    let (found, name) = family(run, image)?;
    Ok(match name.as_deref() {
        Some(b"CalGray") => true,
        Some(b"ICCBased") => {
            let space = colour::resolve(job, &mut run.caches.spaces, &run.scope, &found)?;
            let given = data::items(found.value()).and_then(|items| items.get(1));
            let stream = data::resolve(job, given.unwrap_or(&Object::Null))?;
            space.components() == 1
                && (run.caches.spaces.profiled(job, &stream, 1)? || {
                    let alternate = data::space(job, data::stored(stream.value(), b"Alternate"))?;
                    let first = data::items(alternate.value()).and_then(<[Object]>::first);
                    let base = data::resolve(job, first.unwrap_or_else(|| alternate.value()))?;
                    matches!(
                        data::name(base.value()),
                        None | Some(b"DeviceGray" | b"CalGray")
                    )
                })
        }
        Some(_) | None => false,
    })
}

/// Appends the inline image entry `key` of `value` to `text`, its key abbreviated (8.9.7).
fn appended(text: &mut String, key: &[u8], value: &Object) {
    let short: &[u8] = match key {
        b"BitsPerComponent" => b"BPC",
        b"ColorSpace" => b"CS",
        b"Decode" => b"D",
        b"DecodeParms" => b"DP",
        b"Filter" => b"F",
        b"Height" => b"H",
        b"ImageMask" => b"IM",
        b"Interpolate" => b"I",
        b"Length" => b"L",
        b"Width" => b"W",
        _ => key,
    };
    text.push(' ');
    Object::Name(short.to_vec()).syntax(text);
    text.push(' ');
    value.syntax(text);
}

/// The image `entries` and `data` of `run`, drawn with `resources` and `intent`, grey.
///
/// Resized `to` where given, coded as JPEG at `quality` where asked or where it was one, the
/// opacity of JPX data a soft mask; of a soft mask, its matte in the space of `parent`, its image,
/// whose samples turn grey, the resources and intent that draw it, where known; none for one grey
/// already, a mask, or one that cannot be read; of one that stays in `DeviceGray`, its entries in
/// the `DefaultGray` that stands for it there, which grey resources no longer hold (8.6.5.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
pub(super) fn change<'run>(
    run: &Rewrite<'run>,
    asked: (&Arc<Overlay>, Option<u8>, Option<[u32; 2]>),
    (resources, intent, entries): (&Resources, Intent, &Dictionary),
    data: &Data,
    parent: Option<(&Object, &Resources, Intent)>,
) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
    let made = converted(run, asked, (resources, intent, entries), data, parent)?;
    if made.is_some() || parent.is_some() || matches!(*resources.object, Object::Null) {
        return Ok(made);
    }
    let image = Object::Stream(entries.clone(), Box::new(data.clone()));
    let given = (run.objects, asked.0, run.progress);
    let found = drawn(given, (resources, intent), |inside| {
        let (_, name) = family(inside, &image)?;
        standing(inside.job, resources, entries, name.as_deref())
    });
    Ok(readable(found)?
        .flatten()
        .map(|stood| (stood, Body::Kept(data.clone()))))
}

/// Whether `bytes`, after `last`, the bytes before them, hold white space or `>`, `E`, `I` and a
/// byte that ends a word.
///
/// There a reader that scans an inline image's data for `EI` ends it; `last` now the last of them
/// (8.9.7).
fn closing(last: &mut [u8; 3], bytes: &[u8]) -> bool {
    let mut found = false;
    for &byte in bytes {
        let [before, first, second] = *last;
        found |= scanned_end(before, &[first, second, byte]);
        *last = [first, second, byte];
    }
    found
}

/// Codes the rows of `image`, drawn in `run`, as `coding` and `shape` ask, to `out`.
///
/// # Errors
///
/// What `out` fails with, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn coded(
    run: &mut Run<'_, '_>,
    image: &Resolved,
    (coding, shape): (Coding, Shape),
    out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
) -> Result<(), PdfError> {
    let mut found = image::unpacked(run, image, false)?;
    // The renderer draws data at its own size (7.4.9, 8.9.5).
    let size = shape.to.unwrap_or([found.columns, found.height]);
    let made = (coding, 1, shape.depth.unwrap_or(8));
    let mut code = coder(run.job.objects, made, size, out)?;
    let _cut: Option<u64> = sized(run, (image, &mut found), shape, &mut |row| code.row(row))?;
    code.finish()
}

/// Whether the image `entries` and `data` of `run` and `overlay`, drawn with `resources` and
/// `intent`, stays as it is in colour and is painted.
///
/// That colour is one a default space other than `DefaultGray` may stand for; painted: neither a
/// stencil mask nor in `DeviceGray`, its samples read, in a space that marks (8.6.5.6, 8.6.6.4,
/// 8.9.5, 8.9.6.2).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
pub(super) fn colourful(
    run: &Rewrite<'_>,
    overlay: &Arc<Overlay>,
    drawing: (&Resources, Intent, &Dictionary),
    data: &Data,
) -> Result<bool, PdfError> {
    let image = Object::Stream(drawing.2.clone(), Box::new(data.clone()));
    let read = |key: &[u8]| readable(run.overlay.entry(run.objects, &image, key));
    let stencil = matches!(read(b"ImageMask")?, Some(Object::Boolean(true)));
    let gray =
        matches!(read(b"ColorSpace")?, Some(Object::Name(ref name)) if name == b"DeviceGray");
    if stencil || gray || turns(run, overlay, drawing, data)? {
        return Ok(false);
    }
    let given = (run.objects, overlay, run.progress);
    let found = drawn(given, (drawing.0, drawing.1), |inside| {
        let made = data::made(inside.job, image.clone(), None)?;
        let unpacked = image::unpacked(inside, &made, false)?;
        Ok(painted(inside, made.value(), &unpacked)?.marks())
    });
    Ok(readable(found)? == Some(true))
}

/// [`change`], but none for an image that stays in colour, nor for one grey, itself or through its
/// `DefaultGray`, that turning grey makes larger (8.6.5.2, 8.6.5.5, 8.6.5.6).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn converted<'run>(
    run: &Rewrite<'run>,
    asked: (&Arc<Overlay>, Option<u8>, Option<[u32; 2]>),
    drawing: (&Resources, Intent, &Dictionary),
    data: &Data,
    parent: Option<(&Object, &Resources, Intent)>,
) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
    let Some((made, body)) = turned(run, asked, drawing, data, parent)? else {
        return Ok(None);
    };
    let stored = readable(stream::length(run.objects, data.clone()))?;
    let length = if let Body::Made(found, _) = body {
        Some(found)
    } else {
        stored
    };
    if parent.is_none()
        && let (Some(written), Some(own)) = (length, stored)
        && cost(&made, written) > cost(drawing.2, own)
    {
        let image = Object::Stream(drawing.2.clone(), Box::new(data.clone()));
        let given = (run.objects, asked.0, run.progress);
        let read = drawn(given, (drawing.0, drawing.1), |inside| {
            if already(inside, &image)? {
                return Ok(Some(drawing.2.clone()));
            }
            let (_, name) = family(inside, &image)?;
            let Some(stood) = standing(inside.job, drawing.0, drawing.2, name.as_deref())? else {
                return Ok(None);
            };
            let grey = already(
                inside,
                &Object::Stream(stood.clone(), Box::new(data.clone())),
            )?;
            Ok(grey.then_some(stood))
        });
        let kept = readable(read)?.flatten();
        if kept.is_some_and(|entries| cost(&made, written) > cost(&entries, own)) {
            return Ok(None);
        }
    }
    Ok(Some((made, body)))
}

/// About the bytes a stream of `entries` and `length` bytes of data takes written.
fn cost(entries: &Dictionary, length: u64) -> u64 {
    let mut text = String::new();
    Object::Dictionary(entries.clone()).syntax(&mut text);
    taken(length, size(text.len()))
}

/// What each component's samples of `image`, unpacked as `found`, map to: `usual` for JPX data,
/// whose own decoding stands, else its `Decode` (7.4.9, 8.9.5.2).
///
/// # Errors
///
/// As [`image::decode_pairs`], for data not JPX:
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for its `Decode` that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn decoding(
    job: &Job<'_>,
    image: &Object,
    found: &Unpacked<'_>,
    usual: Vec<[Fixed; 2]>,
) -> Result<Vec<[Fixed; 2]>, PdfError> {
    if found.jpx {
        Ok(usual)
    } else {
        image::decode_pairs(job, image, usual)
    }
}

/// Of the image whose entries `read` gives, references resolved: whether it is a stencil mask,
/// its `Mask`, whether its samples are of 8 bits, and its columns and rows.
///
/// A side is 0 where it cannot be read, which the renderer draws only JPEG and JPX data of, at its
/// own size (7.3.10, 7.4.9, 8.9.5, 8.9.6).
///
/// # Errors
///
/// What `read` fails with.
fn described(
    read: &dyn Fn(&[u8]) -> Result<Object, PdfError>,
) -> Result<(bool, Object, bool, [u64; 2]), PdfError> {
    let stencil = matches!(read(b"ImageMask")?, Object::Boolean(true));
    let mask = read(b"Mask")?;
    let eight = matches!(read(b"BitsPerComponent")?, Object::Integer(8));
    let side = |key: &[u8]| -> Result<u64, PdfError> {
        Ok(image::floored(&read(key)?).map_or(0, u64::from))
    };
    Ok((stencil, mask, eight, [side(b"Width")?, side(b"Height")?]))
}

/// The columns and rows of the data of `image` of `objects` and `overlay`, drawn with `resources`
/// and `intent`; none where it cannot be read (7.4.9, 8.9.5). `progress` may cancel.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn dimensions(
    given: (Objects<'_>, &Arc<Overlay>, Option<&dyn Progress>),
    drawing: (&Resources, Intent),
    image: &Object,
) -> Result<Option<[u32; 2]>, PdfError> {
    let found = drawn(given, drawing, |run| {
        let made = data::made(run.job, image.clone(), None)?;
        let unpacked = image::unpacked(run, &made, false)?;
        Ok([unpacked.columns, unpacked.height])
    });
    readable(found)
}

/// What `task` gives, run on content drawn with `resources` and `intent` in a job of `objects`
/// and `overlay` that paints nothing. `progress` may cancel.
///
/// # Errors
///
/// What `task` fails with, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for resources that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn drawn<T, F>(
    (objects, overlay, progress): (Objects<'_>, &Arc<Overlay>, Option<&dyn Progress>),
    (resources, intent): (&Resources, Intent),
    task: F,
) -> Result<T, PdfError>
where
    F: FnOnce(&mut Run<'_, '_>) -> Result<T, PdfError>,
{
    resources.within((objects, overlay, progress), |job| {
        resources.run(job, |run| {
            run.state.intent = intent;
            task(run)
        })
    })
}

/// The columns and rows of the data of `image` of `objects` and `overlay`, drawn with `resources`
/// and `intent`, and the pixels it holds where it ends before its last.
///
/// None where it cannot be read (7.4.9, 8.9.5). `progress` may cancel.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn extent(
    (objects, overlay, progress): (Objects<'_>, &Arc<Overlay>, Option<&dyn Progress>),
    (resources, intent): (&Resources, Intent),
    image: &Object,
) -> Result<Option<Extent>, PdfError> {
    let found = drawn((objects, overlay, progress), (resources, intent), |run| {
        let made = data::made(run.job, image.clone(), None)?;
        layout(run, &made)
    });
    readable(found)
}

/// The bytes the colour space and `Mask` of an image grey whose colour key stays as `key` take
/// written (8.9.6.4).
fn extra(key: Key) -> u64 {
    keying(key).map_or(0, |(space, held)| {
        let mut text = String::new();
        space.syntax(&mut text);
        held.syntax(&mut text);
        size(text.len())
    })
}

/// The colour space `image`, drawn in `run`, is drawn in and the name of its family.
///
/// The one it names where that has its data's colours, else for JPX data none, its own standing,
/// else the device space of as many; none for one not named (7.4.9, 8.9.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn family(run: &mut Run<'_, '_>, image: &Object) -> Result<(Resolved, Option<Vec<u8>>), PdfError> {
    let job = run.job;
    let found = data::entry(job, image, b"ColorSpace")?;
    let parts = data::items(found.value()).map_or_else(
        || found.value().clone(),
        |items| items.first().cloned().unwrap_or(Object::Null),
    );
    let first = data::resolve(job, &parts)?;
    let name = data::name(first.value()).map(<[u8]>::to_vec);
    let made = data::made(job, image.clone(), None)?;
    let Some(unpacked) = readable(image::unpacked(run, &made, false))? else {
        return Ok((found, name));
    };
    let colours = unpacked
        .components
        .saturating_sub(usize::from(unpacked.alpha.is_some()));
    let given = if matches!(*found.value(), Object::Null) {
        None
    } else {
        let read = colour::resolve(job, &mut run.caches.spaces, &run.scope, &found);
        let Some(space) = readable(read)? else {
            return Ok((found, name));
        };
        Some(space)
    };
    if image::fitted(given.as_ref(), colours).is_some() {
        return Ok((found, name));
    }
    if unpacked.jpx {
        return Ok((data::resolved(job, Object::Null)?, None));
    }
    let Some(device) = device_name(colours) else {
        return Ok((found, name));
    };
    let space = data::resolved(job, Object::Name(device.to_vec()))?;
    Ok((space, Some(device.to_vec())))
}

/// A grey that no pixel of `image`, drawn in `run`, its data holds and its colour key leaves
/// takes.
///
/// Where `shown`, that of the first pixel the key masks where free, which readers that ignore the
/// key show, else the least; none where each is taken (8.9.5, 8.9.6.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn free(run: &mut Run<'_, '_>, image: &Resolved, shown: bool) -> Result<Option<u8>, PdfError> {
    let job = run.job;
    let mut found = image::unpacked(run, image, false)?;
    let mut tones = Tones::new(run, image.value(), &found, true)?;
    let width = usize::try_from(found.columns).map_err(|_error| job.limit())?;
    let (mut taken, mut values, mut raw) = ([false; 256], [Fixed::default(); VALUES], Vec::new());
    let mut first = None;
    for index in 0..found.height {
        let present = found.rows.row(job, index, &mut raw)?;
        let held = usize::try_from(present).unwrap_or(usize::MAX).min(width);
        for column in 0..held {
            let (tone, masked) = tones.pixel(job, (&raw, column, None), &mut values)?;
            if masked {
                first = first.or(Some(tone));
                continue;
            }
            if let Some(slot) = taken.get_mut(usize::from(tone)) {
                *slot = true;
            }
        }
        // Past its data it holds no pixel (8.9.5).
        if present < found.columns {
            break;
        }
    }
    let unused = |tone: &u8| taken.get(usize::from(*tone)) == Some(&false);
    let least = || u8::try_from(taken.iter().position(|used| !used)?).ok();
    Ok(first.filter(|tone| shown && unused(tone)).or_else(least))
}

/// The entries of an inline image of `columns` and `rows`, of `space` and `bits`, then `ID`.
///
/// Masked by the colour key `mask` where given, interpolated where `smooth`, its data coded as
/// `coding`, then as hexadecimal digits where `hex`, in `length` bytes (7.4.2, 8.9.6.4, 8.9.7).
fn head(
    (columns, rows): (u32, u32),
    (space, bits, mask): (&Object, u8, Option<&Object>),
    smooth: bool,
    (coding, hex, length): (Coding, bool, u64),
) -> Vec<u8> {
    let mut text = format!("BI /W {columns} /H {rows}");
    appended(&mut text, b"ColorSpace", &short(space.clone()));
    appended(
        &mut text,
        b"BitsPerComponent",
        &Object::Integer(i64::from(bits)),
    );
    if let Some(found) = mask {
        appended(&mut text, b"Mask", found);
    }
    if smooth {
        text.push_str(" /I true");
    }
    // Abbreviated (8.9.7).
    let filter: Option<&[u8]> = match coding {
        Coding::Flate | Coding::Sub | Coding::Up => Some(b"Fl"),
        Coding::Jpeg(_) => Some(b"DCT"),
        Coding::Lzw => Some(b"LZW"),
        Coding::Plain => hex.then_some(b"AHx".as_slice()),
    };
    if let Some(name) = filter {
        appended(&mut text, b"Filter", &Object::Name(name.to_vec()));
        if let Some(given) = coding.parameters(u64::from(columns), (1, bits)) {
            appended(&mut text, b"DecodeParms", &given);
        }
        text.push_str(" /L ");
        text.push_str(&length.to_string());
    }
    text.push_str(" ID ");
    text.into_bytes()
}

/// The inline image after `BI` in `operations` grey, as content.
///
/// As an image `XObject` would be, deflated where `deflates` and as JPEG at `quality` where asked
/// or where it was one, as is shortest of plain as hexadecimal digits, which hold no `I`, and the
/// codings a reader that scans for `EI` reads whole, but plain where its data is cut; of an
/// `Indexed` one, the name of its space where the resources turn their named spaces grey with
/// `named`, its rendering intent; none for one grey already, a mask or one that cannot be read
/// (7.4.2, 8.6.5.6, 8.9.7).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
pub(super) fn inline(
    run: &mut Run<'_, '_>,
    operations: &mut Operations<'_>,
    (deflates, quality, named): (bool, Option<u8>, Option<Intent>),
) -> Result<Option<Inline>, PdfError> {
    let (dictionary, stored, own) = inline::taken(run, operations)?;
    let job = run.job;
    let Some(entries) = data::pairs(&dictionary).cloned() else {
        return Ok(None);
    };
    let given = |key: &[u8]| data::stored(&dictionary, key);
    if matches!(given(b"ImageMask"), Object::Boolean(true)) {
        return Ok(None);
    }
    let held = stored;
    let listed: Dictionary = entries
        .iter()
        .filter(|pair| pair.0 != b"Length")
        .cloned()
        .collect();
    let image = Object::Stream(listed.clone(), Box::new(Data::Bytes(Arc::clone(&held))));
    // Its colour key stays as an image `XObject`'s does (8.9.6.4).
    let keyed =
        data::items(given(b"Mask")).is_some() && readable(accepted(run, &image))? == Some(true);
    let source = (&held, &image);
    let (stepped, values) = match step(run, &image, (false, keyed), (None, None))? {
        Step::Keep | Step::Matte(_) => return Ok(None),
        Step::Table(found) => return renamed(run, (named, own), entries, (found, source)),
        // Its samples of 8 bits may take fewer bytes (8.9.5.2).
        Step::Values(found) => (None, Some(restated(entries, (&found, true), source))),
        Step::Combined(space, depth) => (Some((space, depth)), None),
        Step::Samples => (None, None),
    };
    let read = data::made(job, image.clone(), None)?;
    let Some(([wide, high], ended)) = laid(run, &read, values.as_ref(), deflates)? else {
        return Ok(values);
    };
    let combined = stepped.filter(|_found| ended.is_none());
    let depth = combined.as_ref().map(|pair| pair.1);
    let bits = depth.unwrap_or(8);
    let space = combined.map_or_else(|| Object::Name(b"DeviceGray".to_vec()), |pair| pair.0);
    let filters = stream::filters(job.objects, &job.overlay, &listed)?;
    let eight = matches!(given(b"BitsPerComponent"), Object::Integer(8));
    // Its data is cut where the source's is, its end known: the renderer draws both alike (8.9.5).
    let cut = ended.is_some();
    let key = if keyed {
        readable(free(run, &read, true))?
            .flatten()
            .map_or(Key::Indexed, Key::Grey)
    } else {
        Key::None
    };
    let (colours, mask) = keying(key).map_or((space, None), |(found, value)| (found, Some(value)));
    let asked = (quality, eight, keyed || cut || depth.is_some());
    let read_data = (&Data::Bytes(Arc::clone(&held)), filters.as_slice());
    let sized = [u64::from(wide), u64::from(high)];
    let level = wanted((job.objects, &job.overlay), read_data, asked, sized)?;
    let smooth = matches!(given(b"Interpolate"), Object::Boolean(true));
    let whole =
        ended.unwrap_or_else(|| plain(u64::from(wide), bits).saturating_mul(u64::from(high)));
    let shape = Shape {
        depth,
        key,
        to: None,
    };
    let headed = |coding, hex, length| {
        let drawn = (&colours, bits, mask.as_ref());
        head((wide, high), drawn, smooth, (coding, hex, length))
    };
    // The head, less the digits `cheapest` adds: those of `/L`, which plain data has not.
    let codings: Vec<(Coding, u64)> = Coding::lossless(deflates, u64::from(wide))
        .iter()
        .copied()
        .filter(|coding| !cut || !(*coding == Coding::Plain || coding.predicts()))
        .chain(level.map(Coding::Jpeg))
        .map(|coding| {
            let length = if coding == Coding::Plain { whole } else { 0 };
            let text = size(headed(coding, false, 0).len());
            (coding, text.saturating_sub(digits(length)))
        })
        .collect();
    // Hexadecimal digits hold no `I`, and `>` ends them (7.4.2).
    let spelled = whole.saturating_mul(2).saturating_add(1);
    let hexed = size(headed(Coding::Plain, true, spelled).len()).saturating_add(spelled);
    let chosen = cheapest(&codings, hexed, &mut |coding| {
        let (mut count, mut last, mut closed) = (0_u64, *b"ID ", false);
        coded(run, &read, (coding, shape), &mut |bytes| {
            count = count.saturating_add(size(bytes.len()));
            closed |= closing(&mut last, bytes);
            Ok(())
        })?;
        // Data a reader would end early is never chosen (8.9.7).
        let early = closed || closing(&mut last, b"\n");
        Ok(Some(if early { u64::MAX } else { count }))
    })?;
    let (coding, hex, length) = chosen
        .map_or((Coding::Plain, true, spelled), |(coding, length)| {
            (coding, false, length)
        });
    let made = Inline {
        data: held,
        head: headed(coding, hex, length),
        hex,
        image,
        shape: Some((coding, shape)),
    };
    Ok(Some(shorter(values, made, length)))
}

/// The rendering intent `image` is drawn with in `run`: its own, else the state's (8.6.5.8).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn intent(run: &Run<'_, '_>, image: &Object) -> Result<Intent, PdfError> {
    let own = data::entry(run.job, image, b"Intent")?;
    Ok(image::intended(own.value(), run.state.intent))
}

/// The sample a pixel of grey `tone` takes, its colour key masking it where `masked`, as `key`
/// keeps that: for index 0, the 254 others for the greys (8.9.6.4).
fn keyed(key: Key, tone: u8, masked: bool) -> u8 {
    match key {
        Key::Grey(found) if masked => found,
        Key::Indexed if masked => 0,
        Key::Indexed => {
            let scaled = u32::from(tone).saturating_mul(254).saturating_add(127);
            u8::try_from(scaled.checked_div(255).unwrap_or(0).saturating_add(1)).unwrap_or(u8::MAX)
        }
        Key::Grey(_) | Key::None => tone,
    }
}

/// The colour space and `Mask` of an image grey whose colour key stays as `key`: a grey, or
/// index 0 of an `Indexed` space of 255 greys after it; none for none (8.6.6.3, 8.9.6.4).
fn keying(key: Key) -> Option<(Object, Object)> {
    let gray = Object::Name(b"DeviceGray".to_vec());
    let (space, masked) = match key {
        Key::Grey(found) => (gray, found),
        Key::Indexed => {
            let mut table = vec![0_u8];
            for index in 0_u32..255 {
                let scaled = index.saturating_mul(255).saturating_add(127);
                table.push(u8::try_from(scaled.checked_div(254).unwrap_or(0)).unwrap_or(u8::MAX));
            }
            let listed = vec![
                Object::Name(b"Indexed".to_vec()),
                gray,
                Object::Integer(255),
                Object::String(table),
            ];
            (Object::Array(listed), 0)
        }
        Key::None => return None,
    };
    let value = Object::Integer(i64::from(masked));
    Some((space, Object::Array(vec![value.clone(), value])))
}

/// [`layout`] of the inline image `image` drawn in `run`; none where it cannot be read or where
/// `alone`, its data staying, takes no more bytes than its samples of 8 bits can, deflated where
/// `deflates` (8.9.5.2).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn laid(
    run: &mut Run<'_, '_>,
    image: &Resolved,
    alone: Option<&Inline>,
    deflates: bool,
) -> Result<Option<Extent>, PdfError> {
    let found = readable(layout(run, image))?;
    Ok(found.filter(|&pair| alone.is_none_or(|kept| kept.kept() > least(pair, deflates))))
}

/// The columns and rows of the data of `image`, drawn in `run`, and the pixels it holds where it
/// ends before its last, past which the renderer paints nothing (7.4.9, 8.9.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn layout(run: &mut Run<'_, '_>, image: &Resolved) -> Result<Extent, PdfError> {
    let job = run.job;
    let mut found = image::unpacked(run, image, false)?;
    let size = [found.columns, found.height];
    let mut raw = Vec::new();
    for index in 0..found.height {
        let present = found.rows.row(job, index, &mut raw)?;
        if present < found.columns {
            let before = u64::from(index).saturating_mul(u64::from(found.columns));
            return Ok((size, Some(before.saturating_add(u64::from(present)))));
        }
    }
    Ok((size, None))
}

/// The fewest bytes the samples of 8 bits of an image of `sides`, cut after `held` pixels where
/// given, take coded losslessly, deflated where `deflates`, else with LZW, as [`fewest`] says.
fn least(([wide, high], held): Extent, deflates: bool) -> u64 {
    let coding = if deflates { Coding::Flate } else { Coding::Lzw };
    fewest(
        held.unwrap_or_else(|| plain(u64::from(wide), 8).saturating_mul(u64::from(high))),
        coding,
    )
}

/// Whether the data of `image` of `objects` and `overlay`, drawn with `resources` and `intent`,
/// is of `sides`, its dictionary's (7.4.9, 8.9.5). `progress` may cancel.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn matching(
    given: (Objects<'_>, &Arc<Overlay>, Option<&dyn Progress>),
    drawing: (&Resources, Intent),
    image: &Object,
    sides: [u64; 2],
) -> Result<bool, PdfError> {
    let found = extent(given, drawing, image)?;
    Ok(found.is_some_and(|pair| pair.0.map(u64::from) == sides))
}

/// What turning the soft mask `mask`, drawn with the resources of `scope` and `intent`, grey
/// changes.
///
/// Its `Matte` grey, in the space of `parent`, its image, whose samples turn grey, the resources
/// and intent that draw it, as the renderer reads its samples, or gone where the renderer ignores
/// it there; the image not known, in the device space of as many components, of more than one
/// (11.6.5.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn matted(
    job: &Job<'_>,
    (spaces, scope, intent): (&mut Spaces, &Scope, Intent),
    mask: &Object,
    parent: Option<(&Object, &Resources, Intent)>,
) -> Result<Step, PdfError> {
    let read = readable(function::numbers(job, mask, b"Matte"))?;
    let Some(values) = read.filter(|found| !found.is_empty()) else {
        return Ok(Step::Keep);
    };
    let Some((image, drawn, given)) = parent else {
        let found = readable(colour::device(job, spaces, scope, values.len()))?;
        let Some(space) = found.filter(|_space| values.len() > 1) else {
            return Ok(Step::Keep);
        };
        return Ok(toned(job, (&space, intent), &values)?
            .map_or(Step::Keep, |made| Step::Matte(Some(made))));
    };
    let found = drawn.run(job, |run| {
        let made = data::made(run.job, image.clone(), None)?;
        let unpacked = image::unpacked(run, &made, false)?;
        // Of the sizes of their data, as the renderer reads them.
        let veil = data::made(run.job, mask.clone(), None)?;
        let under = image::unpacked(run, &veil, true)?;
        let beside = [under.columns, under.height] == [unpacked.columns, unpacked.height];
        Ok((painted(run, made.value(), &unpacked)?, beside))
    });
    let Some((space, beside)) = readable(found)? else {
        return Ok(Step::Keep);
    };
    if !image::matte_used(values.len(), space.components(), beside) {
        return Ok(Step::Matte(None));
    }
    let own = data::entry(job, image, b"Intent")?;
    let drawing = (&*space, image::intended(own.value(), given));
    Ok(toned(job, drawing, &values)?.map_or(Step::Keep, |made| Step::Matte(Some(made))))
}

/// The colour space `image`, drawn in `run`, its samples unpacked as `found`, is drawn in.
///
/// The one it names where that has its data's colours, else that of JPX data's profile, else the
/// device space of its colours (7.4.9, 8.9.5).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) for a colour space not of its data's
/// colours or of more than [`VALUES`], else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed)
/// or [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for a colour space that cannot be
/// read, [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn painted(
    run: &mut Run<'_, '_>,
    image: &Object,
    found: &Unpacked<'_>,
) -> Result<Rc<Space>, PdfError> {
    let job = run.job;
    let colours = found
        .components
        .saturating_sub(usize::from(found.alpha.is_some()));
    let family = data::entry(job, image, b"ColorSpace")?;
    let given = if matches!(*family.value(), Object::Null) {
        None
    } else {
        Some(colour::resolve(
            job,
            &mut run.caches.spaces,
            &run.scope,
            &family,
        )?)
    };
    let profiled = match found.profile.as_deref() {
        Some(bytes) => colour::profile(job, bytes, colours)?.map(|pair| pair.0),
        None => None,
    };
    let read = match (image::fitted(given.as_ref(), colours), profiled) {
        (Some(space), _) => Rc::clone(space),
        (None, Some(space)) => space,
        (None, None) => colour::device(job, &mut run.caches.spaces, &run.scope, colours)?,
    };
    let components = read.components();
    if components != colours || components > VALUES {
        return Err(job.objects.malformed());
    }
    Ok(read)
}

/// The bytes a row of `columns` samples of `bits` takes, padded (8.9.5.2).
fn plain(columns: u64, bits: u8) -> u64 {
    u32::try_from(columns)
        .ok()
        .and_then(|found| stride(found, 1, bits))
        .map_or(u64::MAX, size)
}

/// How the image `entries` and `data` of `run` and `overlay`, drawn with `resources` and
/// `intent`, turns grey, as [`change`] says.
///
/// Resized `toward` where given, a soft mask of `parent` where given; none for one that stays as
/// it is.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn planned(
    run: &Rewrite<'_>,
    (overlay, toward): (&Arc<Overlay>, Option<[u32; 2]>),
    (resources, intent, entries): (&Resources, Intent, &Dictionary),
    data: &Data,
    parent: Option<(&Object, &Resources, Intent)>,
) -> Result<Option<Plan>, PdfError> {
    let objects = run.objects;
    let image = Object::Stream(entries.clone(), Box::new(data.clone()));
    let read = |key: &[u8]| run.overlay.entry(objects, &image, key);
    let Some((stencil, masked, eight, sides)) = readable(described(&read))? else {
        return Ok(None);
    };
    let listed = matches!(masked, Object::Array(_));
    // External data is not this stream's to change (7.3.8.2).
    if stencil || external(objects, run.overlay, entries)? {
        return Ok(None);
    }
    let progress = run.progress;
    let Some(filters) = readable(stream::filters(objects, run.overlay, entries))? else {
        return Ok(None);
    };
    let last = filters.last().map(|filter| filter.0.as_slice());
    let jpx = last == Some(b"JPXDecode".as_slice());
    let (given, drawing) = ((objects, overlay, progress), (resources, intent));
    // A soft mask it can read, or opacity in JPX data, outranks its colour key (7.4.9, 8.9.5,
    // Table 87).
    let veiled = softened(given, drawing, &image)?;
    let channel = if jpx {
        let fits = toward.is_some() && matching(given, drawing, &image, sides)?;
        let to = toward.filter(|_found| fits);
        readable(soft((objects, progress), overlay, &image, to))?
    } else {
        Some(None)
    };
    let (decided, keyed) = drawn(given, drawing, |inside| {
        let bare = listed && !veiled && matches!(channel, Some(None));
        let keyed = bare && readable(accepted(inside, &image))? == Some(true);
        let decided = step(
            inside,
            &image,
            (jpx, keyed),
            (parent, Some(&resources.recalled)),
        )?;
        Ok((decided, keyed))
    })?;
    let alone = |made: Dictionary| Ok(Some(Plan::Entries(made)));
    let (combined, values) = match decided {
        Step::Keep => return Ok(None),
        Step::Matte(found) => return alone(replaced(entries, (b"Matte", found), false)),
        Step::Table(found) => {
            // Written once for those alike where referred to, else in the image's dictionary.
            let shared = entries
                .iter()
                .any(|pair| pair.0 == b"ColorSpace" && matches!(pair.1, Object::Reference(_)));
            let space = streamed(Some(found), lookups(run, !shared));
            return alone(replaced(entries, (b"ColorSpace", space), false));
        }
        // Its samples of 8 bits may take fewer bytes (8.9.5.2).
        Step::Values(found) => (
            None,
            Some(replaced(entries, (b"ColorSpace", Some(found)), true)),
        ),
        Step::Combined(space, depth) => (Some((space, depth)), None),
        Step::Samples => (None, None),
    };
    let Some(size) = dimensions(given, drawing, &image)? else {
        return Ok(values.map(Plan::Entries));
    };
    let Some(mask) = channel else {
        return Ok(values.map(Plan::Entries));
    };
    // Past its data the renderer paints nothing: cut there, under no mask but a colour key, it is
    // drawn alike (8.9.5).
    let reach = if veiled || mask.is_some() || !(listed || matches!(masked, Object::Null)) {
        Reach::Uncuttable
    } else {
        Reach::Cuttable
    };
    // Resized, its samples are averaged as greys of 8 bits, not indices, so that thin lines stay
    // (8.9.5).
    let resized = toward.is_some() && size.map(u64::from) == sides;
    let recoding = Recoding {
        combined: combined.filter(|_found| !resized),
        eight,
        filters,
        keyed,
        listed,
        mask,
        reach,
        sides,
        size,
    };
    Ok(Some(Plan::Samples(Box::new(recoding), values)))
}

/// The entries of the image `entries` and `data` of `run` and `overlay`, its samples coded again,
/// the length of its data, and what makes it.
///
/// Drawn with `resources` and `intent`, its samples are coded as `recoding` says, resized
/// `toward` where given, as JPEG at `quality` where asked or where it was one; none where that
/// cannot be measured, or where its data ends early and it stays. Its samples are read once, their
/// rows held deflated where they fit, to be coded again.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn recoded<'run>(
    run: &Rewrite<'run>,
    asked: (&Arc<Overlay>, Option<u8>, Option<[u32; 2]>),
    drawing: (&Resources, Intent, &Dictionary),
    data: &Data,
    recoding: Recoding,
) -> Result<Option<Recoded<'run>>, PdfError> {
    let (objects, progress) = (run.objects, run.progress);
    let (overlay, quality, toward) = asked;
    let (resources, intent, entries) = drawing;
    let image = Object::Stream(entries.clone(), Box::new(data.clone()));
    let given = (objects, overlay, progress);
    // Data drawn at its own size, not its dictionary's, keeps it (7.4.9, 8.9.5).
    let fits = recoding.size.map(u64::from) == recoding.sides;
    // Its data is cut where the source's is: the renderer draws both alike (8.9.5).
    let held = recoding.reach.held();
    let to = toward.filter(|_found| fits && held.is_none());
    let [wide, high] = to.unwrap_or(recoding.size);
    let resized = to.or_else(|| (!fits).then_some(recoding.size));
    let depth = recoding.combined.as_ref().map(|pair| pair.1);
    let bits = depth.unwrap_or(8);
    let cut = held.is_some();
    let exact = cut || recoding.keyed || depth.is_some();
    let sides = [wide, high].map(u64::from);
    let codings = tried(
        run,
        (data, &recoding.filters),
        ((quality, recoding.eight, exact), cut),
        sides,
    )?;
    let key = stays(given, (resources, intent), &image, recoding.keyed)?;
    let beside = |coding: Coding, way: Key| {
        coding
            .beside(u64::from(wide), (1, bits))
            .saturating_add(extra(way))
    };
    let listing = |way: Key| -> Vec<(Coding, u64)> {
        codings
            .iter()
            .map(|&coding| (coding, beside(coding, way)))
            .collect()
    };
    let picture = Picture {
        ended: Cell::new(None),
        image,
        intent,
        objects,
        overlay: Arc::clone(overlay),
        progress,
        resources: resources.clone(),
        shape: Shape { depth, key, to },
    };
    let mut made = Resampled::new(picture, (1, bits, held), [wide, high], (objects, progress));
    let outcome = made.shortest(&listing(key), u64::MAX);
    // Its data ends early: cut there, or it stays (8.9.5).
    if !recoding.reach.read()
        && let Some(pixels) = made.source.ended.get()
    {
        let Some(reach) = recoding.reach.ending(Some(pixels)) else {
            return Ok(None);
        };
        let again = Recoding {
            combined: None,
            reach,
            ..recoding
        };
        return recoded(run, asked, drawing, data, again);
    }
    let first = readable(outcome)?.flatten();
    let Some((chosen, coding, length, body)) = rekeyed(made, (key, first), &listing)? else {
        return Ok(None);
    };
    let shape = Shape {
        depth,
        key: chosen,
        to,
    };
    let space = recoding.combined.map(|pair| pair.0);
    let columns = (u64::from(wide), resized);
    let mut changed = written(entries, (coding, shape), (space, recoding.listed), columns);
    if let Some((opacity, levels)) = recoding.mask {
        let added = Object::Stream(opacity, Box::new(Data::Bytes(Arc::from(levels))));
        changed.push((b"SMask".to_vec(), added));
    }
    Ok(Some((changed, length, body)))
}

/// Of the rows `made` gives, `first` long coded as it chose where measured, and those rows with
/// the colour key `key` keeps as a grey instead index 0 of 255 greys, the shorter written.
///
/// Each of the codings `listing` gives beside the bytes it takes: how its key stays, its coding,
/// length and what makes it; none where neither is measured (8.9.6.4).
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn rekeyed<'run>(
    made: Resampled<'run, Picture<'run>>,
    (key, first): (Key, Option<u64>),
    listing: &dyn Fn(Key) -> Vec<(Coding, u64)>,
) -> Result<Option<Chosen<'run>>, PdfError> {
    let Key::Grey(free) = key else {
        return Ok(
            first.map(|length| -> Chosen<'run> { (key, made.coding, length, Box::new(made)) })
        );
    };
    let listed = listing(key);
    let beside = listed.iter().find(|pair| pair.0 == made.coding);
    let most = first.map_or(u64::MAX, |length| {
        taken(length, beside.map_or(0, |pair| pair.1))
    });
    let shape = (made.components, made.depth, made.cut);
    let (to, given) = (made.to, (made.objects, made.progress));
    let mut other = Resampled::new(Rekeyed { first: made, free }, shape, to, given);
    if let Some(length) = readable(other.shortest(&listing(Key::Indexed), most))?.flatten() {
        return Ok(Some((Key::Indexed, other.coding, length, Box::new(other))));
    }
    let back = other.source.first;
    Ok(first.map(|length| -> Chosen<'run> { (key, back.coding, length, Box::new(back)) }))
}

/// The inline image of `entries`, `data` and `image`, drawn in `run`, its data staying, in
/// `found`, its `Indexed` space grey.
///
/// Else by `own`, the name it gives that space, where the resources of `run` turn their named
/// spaces grey with `named`, its rendering intent, and it names no default space (8.6.5.6, 8.9.7).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an object that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn renamed(
    run: &Run<'_, '_>,
    (named, own): (Option<Intent>, Option<Vec<u8>>),
    entries: Dictionary,
    (found, (data, image)): (Object, (&Arc<[u8]>, &Object)),
) -> Result<Option<Inline>, PdfError> {
    let drawn = intent(run, image)?;
    let spelled = |name: &Vec<u8>| {
        matches!(
            name.as_slice(),
            b"DefaultCMYK" | b"DefaultGray" | b"DefaultRGB"
        )
    };
    let usable = named.is_some_and(|turned| rank(turned) == rank(drawn));
    let space = match own {
        Some(name) if usable && !spelled(&name) => Object::Name(name),
        Some(_) | None => found,
    };
    Ok(Some(restated(entries, (&space, false), (data, image))))
}

/// `entries` with `key` of `value`, none: without it, and without `Decode` where `decoded`, as a
/// space takes it in (8.9.5.2).
fn replaced(
    entries: &Dictionary,
    (key, value): (&[u8], Option<Object>),
    decoded: bool,
) -> Dictionary {
    let mut made: Dictionary = entries
        .iter()
        .filter(|pair| pair.0 != key && !(decoded && pair.0 == b"Decode"))
        .cloned()
        .collect();
    if let Some(found) = value {
        made.push((key.to_vec(), found));
    }
    made
}

/// The inline image of `entries`, `data` and `image`, its data staying, in `space`, without its
/// `Decode` where `decoded`, as the space takes it in (8.9.5.2, 8.9.7).
fn restated(
    entries: Dictionary,
    (space, decoded): (&Object, bool),
    (data, image): (&Arc<[u8]>, &Object),
) -> Inline {
    let mut text = String::from("BI");
    for (key, value) in entries {
        if decoded && key == b"Decode" {
            continue;
        }
        let given = if key == b"ColorSpace" {
            short(space.clone())
        } else {
            value
        };
        appended(&mut text, &key, &given);
    }
    text.push_str(" ID ");
    Inline {
        data: Arc::clone(data),
        head: text.into_bytes(),
        hex: false,
        image: image.clone(),
        shape: None,
    }
}

/// `value` with its names spelled as an inline image's `ColorSpace` abbreviates them (8.9.7).
fn short(value: Object) -> Object {
    let spell = |item: Object| match item {
        Object::Name(name) => Object::Name(match name.as_slice() {
            b"DeviceGray" => b"G".to_vec(),
            b"Indexed" => b"I".to_vec(),
            _ => name,
        }),
        other @ (Object::Array(_)
        | Object::Boolean(_)
        | Object::Dictionary(_)
        | Object::Integer(_)
        | Object::Null
        | Object::Real(_)
        | Object::Reference(_)
        | Object::Stream(..)
        | Object::String(_)) => other,
    };
    if let Object::Array(items) = value {
        Object::Array(items.into_iter().map(spell).collect())
    } else {
        spell(value)
    }
}

/// Of the inline image `made`, its data `length` bytes, and `alone`, where given, whose data
/// stays, the shorter (8.9.5.2).
fn shorter(alone: Option<Inline>, made: Inline, length: u64) -> Inline {
    match alone {
        Some(found) if found.kept() <= size(made.head.len()).saturating_add(length) => found,
        Some(_) | None => made,
    }
}

/// Gives each row of `image`, drawn in `run`, to `each` as `shape` asks.
///
/// Resized where asked, by the nearest sample where keyed or indices, else by the mean; and the
/// pixels its data holds where it ends before its last (8.9.5).
///
/// # Errors
///
/// What `each` fails with, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn sized(
    run: &mut Run<'_, '_>,
    (image, found): (&Resolved, &mut Unpacked<'_>),
    shape: Shape,
    each: &mut dyn FnMut(&[u16]) -> Result<(), PdfError>,
) -> Result<Option<u64>, PdfError> {
    let Some(to) = shape.to else {
        return values(run, (image, found), (shape, false), each);
    };
    let from = [found.columns, found.height];
    let nearest = shape.key != Key::None || shape.depth.is_some();
    // Greys are weighted by opacity (11.6.5.3).
    if found.opacity && found.alpha.is_some() && !nearest {
        let objects = run.job.objects;
        let mut shrink = Shrink::weighted(objects, 2, from, to)?;
        let mut greys = zeroed::<u16>(objects, usize::try_from(to[0]).unwrap_or(usize::MAX))?;
        return values(run, (image, found), (shape, true), &mut |row| {
            shrink.add(row, &mut |made: &[u16]| {
                for (slot, pair) in greys.iter_mut().zip(made.chunks(2)) {
                    *slot = pair.first().copied().unwrap_or(0);
                }
                each(&greys)
            })
        });
    }
    let mut shrink = Shrink::new(run.job.objects, (1, nearest), from, to)?;
    values(run, (image, found), (shape, false), &mut |row| {
        shrink.add(row, &mut *each)
    })
}

/// Whether `image` of `objects` and `overlay`, drawn with `resources` and `intent`, has a soft
/// mask the renderer reads (11.6.5.3). `progress` may cancel.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn softened(
    (objects, overlay, progress): (Objects<'_>, &Arc<Overlay>, Option<&dyn Progress>),
    (resources, intent): (&Resources, Intent),
    image: &Object,
) -> Result<bool, PdfError> {
    let found = drawn((objects, overlay, progress), (resources, intent), |run| {
        let mask = data::entry(run.job, image, b"SMask")?;
        if matches!(*mask.value(), Object::Null) {
            return Ok(false);
        }
        Ok(readable(image::unpacked(run, &mask, true).map(drop))?.is_some())
    });
    Ok(readable(found)? == Some(true))
}

/// The way the pixels of `image` of `objects` and `overlay`, drawn with `resources` and
/// `intent`, that its colour key masks first stay unpainted where `keyed`.
///
/// As a grey no other pixel takes, which is smaller, index 0 of an `Indexed` space tried after,
/// else as that index; else none (8.9.6.4). `progress` may cancel.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn stays(
    (objects, overlay, progress): (Objects<'_>, &Arc<Overlay>, Option<&dyn Progress>),
    (resources, intent): (&Resources, Intent),
    image: &Object,
    keyed: bool,
) -> Result<Key, PdfError> {
    if !keyed {
        return Ok(Key::None);
    }
    let found = drawn((objects, overlay, progress), (resources, intent), |run| {
        let made = data::made(run.job, image.clone(), None)?;
        free(run, &made, false)
    });
    Ok(readable(found)?.flatten().map_or(Key::Indexed, Key::Grey))
}

/// What turning `image`, drawn in `run`, grey changes, as its colour space says, JPX data when
/// `jpx`, a colour key masking it when `keyed`.
///
/// Of a soft mask of `parent`, its image, the resources and intent that draw it, where given, its
/// matte alone, as the renderer reads its samples whatever its space, the greys of spaces kept by
/// `recalled` where given (11.6.5.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn step(
    run: &mut Run<'_, '_>,
    image: &Object,
    (jpx, keyed): (bool, bool),
    (parent, recalled): (Option<(&Object, &Resources, Intent)>, Option<&Recalled>),
) -> Result<Step, PdfError> {
    let job = run.job;
    let intent = intent(run, image)?;
    let scope = Rc::clone(&run.scope);
    if parent.is_some() {
        return matted(job, (&mut run.caches.spaces, &scope, intent), image, parent);
    }
    let (found, name) = family(run, image)?;
    match name.as_deref() {
        // JPX data may give its own space (7.4.9).
        None if jpx && matches!(*found.value(), Object::Null) => Ok(Step::Samples),
        None => Ok(Step::Keep),
        // Unless a default space stands for it (8.6.5.6).
        Some(b"DeviceGray") if !defaulted(job, &scope, &GRAY)? => {
            matted(job, (&mut run.caches.spaces, &scope, intent), image, parent)
        }
        Some(b"Indexed") => {
            let drawn = (&mut run.caches.spaces, &Lazy::read(scope, recalled), intent);
            Ok(space(job, drawn, found.value())?.map_or(Step::Keep, Step::Table))
        }
        Some(_) => {
            // Of a space that marks nothing, the renderer paints nothing: it stays (8.6.6.4).
            let spaces = &mut run.caches.spaces;
            let read = readable(colour::resolve(job, spaces, &run.scope, &found))?;
            if read.is_some_and(|given| !given.marks()) {
                return Ok(Step::Keep);
            }
            Ok(readable(tabled(run, image, keyed))?
                .flatten()
                .unwrap_or(Step::Samples))
        }
    }
}

/// How `image`, drawn in `run`, turns grey where its samples are of 1, 2 or 4 bits and no matte
/// stands on them (11.6.5.3).
///
/// Of one component, its space to the `Indexed` one of the grey of each value, its samples
/// staying; of several of 1 or 2 bits, 8 at most a pixel, and unless `keyed` by a colour key, its
/// samples to the index of each pixel's combination of them in such a space, at the fewest bits
/// that hold it. Else none (8.6.6.3, 8.9.5.2, 8.9.6.4).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn tabled(run: &mut Run<'_, '_>, image: &Object, keyed: bool) -> Result<Option<Step>, PdfError> {
    let job = run.job;
    let given = data::entry(job, image, b"BitsPerComponent")?;
    if !matches!(*given.value(), Object::Integer(1 | 2 | 4)) {
        return Ok(None);
    }
    let mask = data::entry(job, image, b"SMask")?;
    if data::items(data::entry(job, mask.value(), b"Matte")?.value()).is_some() {
        return Ok(None);
    }
    let read = data::made(job, image.clone(), None)?;
    let found = image::unpacked(run, &read, false)?;
    let width = u32::try_from(found.components)
        .unwrap_or(u32::MAX)
        .saturating_mul(found.bits);
    let several = found.components > 1;
    if found.jpx || found.bits >= 8 || width > 8 || (several && (found.bits > 2 || keyed)) {
        return Ok(None);
    }
    let mut tones = Tones::new(run, read.value(), &found, false)?;
    let table = tones.table(job)?;
    let high = i64::try_from(table.len().saturating_sub(1)).unwrap_or(i64::MAX);
    let indexed = Object::Array(vec![
        Object::Name(b"Indexed".to_vec()),
        Object::Name(b"DeviceGray".to_vec()),
        Object::Integer(high),
        Object::String(table),
    ]);
    if !several {
        return Ok(Some(Step::Values(indexed)));
    }
    let depth = [2_u8, 4, 8]
        .into_iter()
        .find(|bits| u32::from(*bits) >= width)
        .unwrap_or(8);
    Ok(Some(Step::Combined(indexed, depth)))
}

/// The codings an image of `data` and `filters` of `run`, `sides` large, is tried in.
///
/// Lossless, with Flate from PDF 1.2, without a predictor where its rows are `cut`, and as JPEG
/// where [`wanted`] asks it as `asked` (7.4.4, 7.4.4.4).
///
/// # Errors
///
/// As [`jpeg_quality`], reading a JPEG's tables: [`ErrorCode::Io`](crate::ErrorCode::Io) if the
/// source cannot be read, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when
/// memory runs out.
fn tried(
    run: &Rewrite<'_>,
    (data, filters): (&Data, &[(Vec<u8>, Object)]),
    (asked, cut): ((Option<u8>, bool, bool), bool),
    sides: [u64; 2],
) -> Result<Vec<Coding>, PdfError> {
    let level = wanted((run.objects, run.overlay), (data, filters), asked, sides)?;
    let [columns, _] = sides;
    Ok(Coding::lossless(since(run.version, 2), columns)
        .iter()
        .copied()
        .filter(|coding| !cut || !coding.predicts())
        .chain(level.map(Coding::Jpeg))
        .collect())
}

/// [`change`], but none for an image that stays in colour, its samples coded again where that
/// is shorter.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn turned<'run>(
    run: &Rewrite<'run>,
    (overlay, quality, toward): (&Arc<Overlay>, Option<u8>, Option<[u32; 2]>),
    drawing: (&Resources, Intent, &Dictionary),
    data: &Data,
    parent: Option<(&Object, &Resources, Intent)>,
) -> Result<Option<(Dictionary, Body<'run>)>, PdfError> {
    let kept = |made: Dictionary| (made, Body::Kept(data.clone()));
    let (mut recoding, values) = match planned(run, (overlay, toward), drawing, data, parent)? {
        None => return Ok(None),
        Some(Plan::Entries(made)) => return Ok(Some(kept(made))),
        Some(Plan::Samples(recoding, values)) => (recoding, values),
    };
    let alone = match values {
        Some(made) => {
            let stored = readable(stream::length(run.objects, data.clone()))?;
            let taken = stored.map_or(u64::MAX, |found| cost(&made, found));
            // Its samples of 8 bits cannot take fewer bytes (8.9.5.2), unless its data ends early.
            let (sides, deflates) = (toward.unwrap_or(recoding.size), since(run.version, 2));
            if taken <= least((sides, None), deflates) {
                let image = Object::Stream(drawing.2.clone(), Box::new(data.clone()));
                let given = (run.objects, overlay, run.progress);
                let found = extent(given, (drawing.0, drawing.1), &image)?;
                let Some(reach) = found.and_then(|pair| recoding.reach.ending(pair.1)) else {
                    return Ok(Some(kept(made)));
                };
                if taken <= least((sides, reach.held()), deflates) {
                    return Ok(Some(kept(made)));
                }
                recoding.reach = reach;
            }
            Some((made, taken))
        }
        None => None,
    };
    let asked = (overlay, quality, toward);
    let Some((made, length, body)) = recoded(run, asked, drawing, data, *recoding)? else {
        return Ok(alone.map(|pair| kept(pair.0)));
    };
    // The shorter written (8.9.5.2).
    Ok(Some(match alone {
        Some((entries, taken)) if taken <= cost(&made, length) => kept(entries),
        Some(_) | None => (made, Body::Made(length, body)),
    }))
}

/// Whether the image `entries` and `data` of `run` and `overlay`, drawn with `resources` and
/// `intent`, turns grey as [`change`] says.
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn turns(
    run: &Rewrite<'_>,
    overlay: &Arc<Overlay>,
    drawing: (&Resources, Intent, &Dictionary),
    data: &Data,
) -> Result<bool, PdfError> {
    let (recoding, values) = match planned(run, (overlay, None), drawing, data, None)? {
        None => return Ok(false),
        Some(Plan::Entries(_)) => return Ok(true),
        Some(Plan::Samples(recoding, values)) => (recoding, values),
    };
    if values.is_some() {
        return Ok(true);
    }
    let image = Object::Stream(drawing.2.clone(), Box::new(data.clone()));
    let found = extent(
        (run.objects, overlay, run.progress),
        (drawing.0, drawing.1),
        &image,
    )?;
    Ok(found.is_some_and(|pair| recoding.reach.ending(pair.1).is_some()))
}

/// Gives each row of `image`, drawn in `run`, its samples unpacked as `found`, to `each`.
///
/// A grey a pixel, those its colour key masks masked where `shape` is keyed, or where it has a
/// depth the index of each pixel's combination of samples; cut where its data ends, which the
/// renderer draws alike, and then the pixels it holds (8.9.5, 8.9.6.4).
///
/// # Errors
///
/// What `each` fails with, else [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn values(
    run: &mut Run<'_, '_>,
    (image, found): (&Resolved, &mut Unpacked<'_>),
    (shape, weighted): (Shape, bool),
    each: &mut dyn FnMut(&[u16]) -> Result<(), PdfError>,
) -> Result<Option<u64>, PdfError> {
    let job = run.job;
    let mut tones = Tones::new(run, image.value(), found, shape.key != Key::None)?;
    let mut veil = veiled(run, image, found)?;
    // Of few bits a pixel, its grey is looked up from its combination of samples (8.6.6.3).
    let table = if shape.depth.is_none() && veil.is_none() && !weighted {
        tones.lookup(job)?
    } else {
        None
    };
    let width = usize::try_from(found.columns).map_err(|_error| job.limit())?;
    let mut greys = zeroed::<u8>(job.objects, width)?;
    let pixel = if weighted { 2 } else { 1 };
    let mut row = zeroed::<u16>(job.objects, width.saturating_mul(pixel))?;
    let mut raw = Vec::new();
    for index in 0..found.height {
        let present = found.rows.row(job, index, &mut raw)?;
        if let Some(under) = veil.as_mut() {
            under.read(job, index)?;
        }
        if shape.depth.is_some() {
            tones.indices(&raw, &mut row);
        } else if let Some(looked) = table.as_deref() {
            tones.indices(&raw, &mut row);
            for value in &mut row {
                let entry = looked.get(usize::from(*value)).copied();
                let (tone, masked) = entry.unwrap_or_default();
                *value = u16::from(keyed(shape.key, tone, masked));
            }
        } else {
            tones.row(job, (&raw, shape.key), veil.as_ref(), &mut greys)?;
            for (column, (values, tone)) in row.chunks_mut(pixel).zip(&greys).enumerate() {
                for (at, value) in values.iter_mut().enumerate() {
                    *value = if at == 0 {
                        u16::from(*tone)
                    } else {
                        tones.opacity(&raw, column)
                    };
                }
            }
        }
        if present < found.columns {
            let held = usize::try_from(present)
                .unwrap_or(usize::MAX)
                .saturating_mul(pixel);
            if let Some(part) = row.get(..held).filter(|part| !part.is_empty()) {
                each(part)?;
            }
            let before = u64::from(index).saturating_mul(u64::from(found.columns));
            return Ok(Some(before.saturating_add(u64::from(present))));
        }
        each(&row)?;
    }
    Ok(None)
}

/// The soft mask whose `Matte` the colours of `image`, drawn in `run`, its samples unpacked as
/// `found`, are premultiplied by, as the renderer reads it; none where none is undone
/// (11.6.5.3).
///
/// # Errors
///
/// [`ErrorCode::Malformed`](crate::ErrorCode::Malformed) or
/// [`ErrorCode::Unsupported`](crate::ErrorCode::Unsupported) for an image that cannot be read,
/// [`ErrorCode::LimitExceeded`](crate::ErrorCode::LimitExceeded) past a limit,
/// [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when memory runs out,
/// [`ErrorCode::Io`](crate::ErrorCode::Io) if the source cannot be read,
/// [`ErrorCode::Cancelled`](crate::ErrorCode::Cancelled) or
/// [`ErrorCode::StaleHandle`](crate::ErrorCode::StaleHandle) as [`Job::spend`].
fn veiled<'doc>(
    run: &mut Run<'_, 'doc>,
    image: &Resolved,
    found: &Unpacked<'_>,
) -> Result<Option<Veil<'doc>>, PdfError> {
    let job = run.job;
    let mask = data::entry(job, image.value(), b"SMask")?;
    if matches!(*mask.value(), Object::Null) {
        return Ok(None);
    }
    let matte = readable(function::numbers(job, mask.value(), b"Matte"))?.unwrap_or_default();
    if matte.is_empty() {
        return Ok(None);
    }
    let Some(samples) = readable(image::unpacked(run, &mask, true))? else {
        return Ok(None);
    };
    let space = painted(run, image.value(), found)?;
    let beside = [samples.columns, samples.height] == [found.columns, found.height];
    if !image::matte_used(matte.len(), space.components(), beside) {
        return Ok(None);
    }
    // The grey the matte is written as (11.6.5.3).
    let toned = toned(job, (&space, intent(run, image.value())?), &matte)?;
    let grey = toned
        .as_ref()
        .and_then(data::items)
        .and_then(|items| items.first())
        .and_then(Fixed::from_object)
        .map(Fixed::unit);
    let usual = vec![[Fixed::default(), Fixed::from_i64(1)]];
    let decode = decoding(job, mask.value(), &samples, usual)?;
    let width = usize::try_from(samples.columns).map_err(|_error| job.limit())?;
    Ok(Some(Veil {
        decode: decode.first().copied().unwrap_or_default(),
        grey,
        levels: zeroed(job.objects, width)?,
        matte,
        raw: Vec::new(),
        samples,
    }))
}

/// The quality an image of `data` and `filters` of `objects` and `overlay`, `sides` large, of 8
/// bits a sample where `eight`, is coded at as a JPEG grey.
///
/// As [`jpeg_quality`] gives it for `quality`; none for one that stays lossless, as where `exact`
/// (ITU-T T.81, B.2.2).
///
/// # Errors
///
/// As [`jpeg_quality`], reading a JPEG's tables: [`ErrorCode::Io`](crate::ErrorCode::Io) if the
/// source cannot be read, [`ErrorCode::BudgetExceeded`](crate::ErrorCode::BudgetExceeded) when
/// memory runs out.
fn wanted(
    given: (Objects<'_>, &Overlay),
    read: (&Data, &[(Vec<u8>, Object)]),
    (quality, eight, exact): (Option<u8>, bool, bool),
    sides: [u64; 2],
) -> Result<Option<u8>, PdfError> {
    if exact || sides.iter().any(|side| *side > u64::from(JPEG_SIDE)) {
        return Ok(None);
    }
    jpeg_quality(given, read, (quality, eight, true))
}

/// The entries of an image of `entries` whose samples are coded again as `coding` and `shape`
/// ask.
///
/// In rows of `columns`, of the columns and rows `resized` where given: grey, a colour key as it
/// keeps it, else none of the `Mask` array where `listed`, or in `space` where given, an `Indexed`
/// one of their combinations (8.9.5, 8.9.6.4, Table 87).
fn written(
    entries: &Dictionary,
    (coding, shape): (Coding, Shape),
    (space, listed): (Option<Object>, bool),
    (columns, resized): (u64, Option<[u32; 2]>),
) -> Dictionary {
    let (family, mask) = match keying(shape.key) {
        Some((found, mask)) => (found, Some(mask)),
        None => (
            space.unwrap_or_else(|| Object::Name(b"DeviceGray".to_vec())),
            None,
        ),
    };
    let bits = shape.depth.unwrap_or(8);
    let depth = Object::Integer(i64::from(bits));
    // Each in its place, those it lacks after.
    let mut made = Dictionary::new();
    for pair in entries {
        let value = match (pair.0.as_slice(), resized) {
            (b"BitsPerComponent", _) => depth.clone(),
            (b"ColorSpace", _) => family.clone(),
            (b"Height", Some([_, high])) => Object::Integer(i64::from(high)),
            (b"Width", Some([wide, _])) => Object::Integer(i64::from(wide)),
            // A stencil mask stays (8.9.6.3).
            (key, _) if REPLACED.contains(&key) && (key != b"Mask" || listed) => continue,
            (_, _) => pair.1.clone(),
        };
        made.push((pair.0.clone(), value));
    }
    let mut lacking = Vec::new();
    if let Some([wide, high]) = resized {
        lacking.extend([
            (b"Width".as_slice(), Object::Integer(i64::from(wide))),
            (b"Height", Object::Integer(i64::from(high))),
        ]);
    }
    lacking.extend([
        (b"ColorSpace".as_slice(), family),
        (b"BitsPerComponent", depth),
    ]);
    for (key, value) in lacking {
        if !made.iter().any(|pair| pair.0 == key) {
            made.push((key.to_vec(), value));
        }
    }
    if let Some(name) = coding.filter() {
        made.push((b"Filter".to_vec(), Object::Name(name.to_vec())));
    }
    if let Some(given) = coding.parameters(columns, (1, bits)) {
        made.push((b"DecodeParms".to_vec(), given));
    }
    if let Some(found) = mask {
        made.push((b"Mask".to_vec(), found));
    }
    made
}
