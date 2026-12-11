//! An image's samples read a row at a time, or as the renderer decodes JPX, CCITT or JBIG2 data,
//! resized by box filter or nearest sample, and coded again with Flate, as JPEG or plain; and the
//! quality a JPEG was coded at (ISO 32000-2:2020, 7.4.6, 7.4.7, 7.4.9, 8.9.5; RFC 1950; ITU-T
//! T.81).

use alloc::sync::Arc;
use core::cell::Cell;
use core::mem;

use crate::dct::{self, Decoder};
use crate::deflate::Deflate;
use crate::inflate::Inflate;
use crate::lzw::Encoder;
use crate::overlay::{Data, Dictionary, Object, Overlay};
use crate::predictor::MAX_COLUMNS;
use crate::progress::Progress;
use crate::pull::{Held, Pull};
use crate::render::allocate;
use crate::render::data::{self, Resolved};
use crate::render::image::{self, Unpacked};
use crate::render::interpret::Run;
use crate::render::job::Job;
use crate::render::optimize::gray::run_on;
use crate::render::optimize::kept;
use crate::render::optimize::walk::within;
use crate::render::output::{Baseline, Format as _, quality};
use crate::store::Objects;
use crate::stream::{as_stored, staged};
use crate::writer::{CHUNK, FLATE, Make, RATIO, digits, report, size};
use crate::{ErrorCode, PdfError};

/// The most pixels of a side of a JPEG (ITU-T T.81, B.2.2).
pub(crate) const JPEG_SIDE: u32 = 0xFFFF;

/// Samples read between progress reports.
const PACE: u64 = 0x10_0000;

/// The quality a JPEG or JPX image changed is coded at as JPEG where none is asked.
const QUALITY: u8 = 90;

/// The most bytes of data coded held so as not to code them again.
pub(crate) const SPOOL: usize = 0x10_0000;

/// An image's rows resized, deflated: their length, and they where held.
type Spool = (u64, Option<Vec<u8>>);

/// What a resized row is coded by.
pub(crate) trait Code {
    /// Ends the data.
    fn finish(&mut self) -> Result<(), PdfError>;

    /// Codes the next row of `values`, or the part of it its data holds.
    fn row(&mut self, values: &[u16]) -> Result<(), PdfError>;
}

/// What gives an image's rows resized, a value a sample, the same each time, the last in part
/// where its data ends.
pub(crate) trait Source {
    /// Whether it holds its rows already, not worth holding again.
    fn held(&self) -> bool;

    /// Gives `each` its rows.
    fn rows(&self, each: &mut dyn FnMut(&[u16]) -> Result<(), PdfError>) -> Result<(), PdfError>;
}

/// Rows coded as JPEG.
struct Coded<'out> {
    /// The encoder.
    jpeg: Baseline<'out>,
    /// A row's samples.
    samples: Vec<u8>,
}

/// How data changed is coded.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Coding {
    /// With Flate (RFC 1950).
    Flate,
    /// As a JPEG of this quality (ITU-T T.81).
    Jpeg(u8),
    /// With LZW, which PDF 1.0 has (7.4.4.2).
    Lzw,
    /// Not.
    Plain,
    /// With Flate, each byte first less the one a pixel before (7.4.4.4; RFC 2083, 6.3).
    Sub,
    /// With Flate, each row first less the row above (7.4.4.4; RFC 2083, 6.3).
    Up,
}

/// Rows packed and coded losslessly.
struct Lossless<'out> {
    /// Bits a sample.
    bits: u8,
    /// The coder.
    packed: Packed<'out>,
    /// A row packed.
    row: Vec<u8>,
}

/// Data coded losslessly as a [`Coding`] asks, given on in pieces.
pub(crate) struct Packed<'out> {
    /// For [`Coding::Up`], the row before.
    above: Vec<u8>,
    /// How it is coded.
    coding: Coding,
    /// The Flate coder, where it codes.
    deflate: Option<Deflate>,
    /// Bytes coded and not yet given on.
    held: Vec<u8>,
    /// For a predictor, a row as it codes it.
    line: Vec<u8>,
    /// The LZW coder, where it codes.
    lzw: Option<Encoder>,
    /// Where to.
    out: &'out mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    /// The bytes a pixel takes, at least 1.
    pixel: usize,
}

/// An image's rows from `S`, coded again, the same bytes each time.
pub(crate) struct Resampled<'run, S> {
    /// How it is coded.
    pub coding: Coding,
    /// Samples a pixel.
    pub components: u8,
    /// The bytes its rows take plain where its data ends before its last.
    pub cut: Option<u64>,
    /// Bits a sample.
    pub depth: u8,
    /// The source's objects.
    pub objects: Objects<'run>,
    /// Told of progress, and may cancel.
    pub progress: Option<&'run dyn Progress>,
    /// What gives its rows.
    pub source: S,
    /// Its rows, deflated, where held.
    pub spool: Option<Vec<u8>>,
    /// Its columns and rows.
    pub to: [u32; 2],
}

/// Where a source's rows come from.
enum Rows<'data> {
    /// A JPEG decoded.
    Decoded(Box<Decoder<'data>>),
    /// The data, its filters undone.
    Plain(Box<dyn Pull + 'data>),
}

/// An image's samples as its data holds them, or as the renderer decodes JPX, CCITT or JBIG2
/// data whole, resized.
pub(crate) struct Sampled<'run> {
    /// Bits a sample read.
    pub bits: u8,
    /// Samples a pixel.
    pub components: u8,
    /// The data as stored.
    pub data: Data,
    /// Bits a sample written.
    pub depth: u8,
    /// The filters undone and their parameters.
    pub filters: Vec<(Vec<u8>, Object)>,
    /// Its columns and rows.
    pub from: [u32; 2],
    /// Resized by the nearest sample rather than the mean, keeping the values there are.
    pub nearest: bool,
    /// The source's objects.
    pub objects: Objects<'run>,
    /// The changes.
    pub overlay: Arc<Overlay>,
    /// Told of progress, and may cancel.
    pub progress: Option<&'run dyn Progress>,
    /// The columns and rows it becomes.
    pub to: [u32; 2],
    /// Its data as the renderer decodes it whole, where it is JPX, CCITT or JBIG2 data.
    pub whole: Option<Whole<'run>>,
}

/// A row at a time, the rows of a resized image (8.9.5).
pub(crate) struct Shrink {
    /// The current source row's sums across each output sample, weighted.
    across: Vec<u64>,
    /// Samples a pixel.
    channels: usize,
    /// For the nearest sample: each output column's source column.
    columns: Vec<u32>,
    /// The source's columns and rows.
    from: [u32; 2],
    /// Output rows given.
    made: u32,
    /// Resized by the nearest sample.
    nearest: bool,
    /// The last sample of each pixel is its opacity, which weights the others (11.6.5.3).
    opacity: bool,
    /// The output row.
    out: Vec<u16>,
    /// Source rows taken.
    taken: u32,
    /// The output's columns and rows.
    to: [u32; 2],
    /// The output row's sums, weighted.
    weighed: Vec<u128>,
}

/// An image whose data the renderer decodes whole: JPX, CCITT or JBIG2 (7.4.6, 7.4.7, 7.4.9).
pub(crate) struct Whole<'run> {
    /// The channel of its samples that is no colour, left out (7.4.9).
    pub alpha: Option<usize>,
    /// The image.
    pub image: Object,
    /// That channel is opacity (7.4.9).
    pub opacity: bool,
    /// The changes.
    pub overlay: Arc<Overlay>,
    /// Its colours are premultiplied by that channel, which is opacity (11.6.5.3).
    pub premultiplied: bool,
    /// Told of progress, and may cancel.
    pub progress: Option<&'run dyn Progress>,
}

impl Code for Coded<'_> {
    fn finish(&mut self) -> Result<(), PdfError> {
        self.jpeg.finish()
    }

    fn row(&mut self, values: &[u16]) -> Result<(), PdfError> {
        for (sample, value) in self.samples.iter_mut().zip(values) {
            *sample = u8::try_from(*value).unwrap_or(u8::MAX);
        }
        self.jpeg.row(&mut self.samples)
    }
}

impl Code for Lossless<'_> {
    fn finish(&mut self) -> Result<(), PdfError> {
        self.packed.finish()
    }

    fn row(&mut self, values: &[u16]) -> Result<(), PdfError> {
        let bits = usize::from(self.bits);
        let length = values.len().saturating_mul(bits).saturating_add(7) >> 3_u32;
        let row = self.row.get_mut(..length).unwrap_or_default();
        pack(values, self.bits, row);
        self.packed.row(row)
    }
}

impl Coding {
    /// The most bytes its `Filter` and `DecodeParms` take written, of rows of `columns` pixels
    /// of `colours` samples of `bits`.
    pub(crate) fn beside(self, columns: u64, (colours, bits): (u8, u8)) -> u64 {
        // `/Filter /` and the name.
        let named = self
            .filter()
            .map_or(0, |name| size(name.len()).saturating_add(9));
        let Some(parameters) = self.parameters(columns, (colours, bits)) else {
            return named;
        };
        // `/DecodeParms `, spaced wider than the writer spaces it.
        let mut text = String::new();
        parameters.syntax(&mut text);
        named.saturating_add(13).saturating_add(size(text.len()))
    }

    /// Its filter; none for plain data.
    pub(crate) const fn filter(self) -> Option<&'static [u8]> {
        match self {
            Self::Flate | Self::Sub | Self::Up => Some(b"FlateDecode"),
            Self::Jpeg(_) => Some(b"DCTDecode"),
            Self::Lzw => Some(b"LZWDecode"),
            Self::Plain => None,
        }
    }

    /// The ways to code data in rows of `columns` pixels losslessly: from PDF 1.2, when
    /// `deflates`, with Flate, with a predictor where the reader reads such rows (7.4.4).
    pub(crate) const fn lossless(deflates: bool, columns: u64) -> &'static [Self] {
        match (deflates, columns <= MAX_COLUMNS) {
            (true, true) => &[Self::Plain, Self::Flate, Self::Sub, Self::Up],
            (true, false) => &[Self::Plain, Self::Flate],
            (false, _) => &[Self::Plain, Self::Lzw],
        }
    }

    /// The `DecodeParms` of its data, of rows of `columns` pixels of `colours` samples of
    /// `bits`; none but for a predictor (7.4.4.4).
    pub(crate) fn parameters(self, columns: u64, (colours, bits): (u8, u8)) -> Option<Object> {
        let predictor = match self {
            Self::Sub => 11,
            Self::Up => 12,
            Self::Flate | Self::Jpeg(_) | Self::Lzw | Self::Plain => return None,
        };
        let mut entries = vec![(b"Predictor".to_vec(), Object::Integer(predictor))];
        if colours != 1 {
            entries.push((b"Colors".to_vec(), Object::Integer(i64::from(colours))));
        }
        if bits != 8 {
            entries.push((
                b"BitsPerComponent".to_vec(),
                Object::Integer(i64::from(bits)),
            ));
        }
        let wide = i64::try_from(columns).unwrap_or(i64::MAX);
        entries.push((b"Columns".to_vec(), Object::Integer(wide)));
        Some(Object::Dictionary(entries))
    }

    /// Whether it codes rows with a predictor, whole rows only (7.4.4.4).
    pub(crate) const fn predicts(self) -> bool {
        matches!(self, Self::Sub | Self::Up)
    }
}

impl<S> Make for Resampled<'_, S>
where
    S: Source,
{
    fn write(&self, out: &mut dyn FnMut(&[u8]) -> Result<(), PdfError>) -> Result<(), PdfError> {
        let spool = self.spool.as_deref();
        // Its rows deflated, held, are its data with Flate.
        if self.coding == Coding::Flate
            && let Some(held) = spool
        {
            for piece in held.chunks(CHUNK) {
                out(piece)?;
            }
            return Ok(());
        }
        let mut code = coder(self.objects, self.shape(self.coding), self.to, out)?;
        self.resized(spool, &mut |row| code.row(row))?;
        code.finish()
    }
}

impl<'out> Packed<'out> {
    /// [`Self::rows`], its Flate coder begun by `begun`.
    fn begin(
        (coding, pixel): (Coding, usize),
        begun: fn(&mut Vec<u8>) -> Deflate,
        out: &'out mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Self {
        let mut held = Vec::new();
        let flated = matches!(coding, Coding::Flate | Coding::Sub | Coding::Up);
        let deflate = flated.then(|| begun(&mut held));
        let lzw = (coding == Coding::Lzw).then(|| Encoder::new(&mut held));
        Self {
            above: Vec::new(),
            coding,
            deflate,
            held,
            line: Vec::new(),
            lzw,
            out,
            pixel: pixel.max(1),
        }
    }

    /// Ends the data.
    pub(crate) fn finish(&mut self) -> Result<(), PdfError> {
        if let Some(deflate) = self.deflate.as_mut() {
            deflate.finish(&mut self.held);
        } else if let Some(lzw) = self.lzw.as_mut() {
            lzw.finish(&mut self.held);
        } else {
            // Plain data holds nothing back.
        }
        if !self.held.is_empty() {
            (self.out)(&self.held)?;
            self.held.clear();
        }
        Ok(())
    }

    /// Data coded as `coding`, given to `out`, rows of pixels of a byte; plain for a JPEG.
    pub(crate) fn new(
        coding: Coding,
        out: &'out mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Self {
        Self::rows((coding, 1), out)
    }

    /// Codes the row `row`, for a predictor less what it predicts (RFC 2083, 6.3).
    pub(crate) fn row(&mut self, row: &[u8]) -> Result<(), PdfError> {
        if !self.coding.predicts() {
            return self.write(row);
        }
        let mut line = mem::take(&mut self.line);
        line.clear();
        if self.coding == Coding::Sub {
            // Filter type 1, Sub.
            line.push(1);
            line.extend(row.iter().enumerate().map(|(at, &byte)| {
                let before = at.checked_sub(self.pixel).and_then(|from| row.get(from));
                byte.wrapping_sub(before.copied().unwrap_or(0))
            }));
        } else {
            // Filter type 2, Up.
            line.push(2);
            line.extend(
                row.iter()
                    .enumerate()
                    .map(|(at, &byte)| byte.wrapping_sub(self.above.get(at).copied().unwrap_or(0))),
            );
            self.above.clear();
            self.above.extend_from_slice(row);
        }
        let done = self.write(&line);
        self.line = line;
        done
    }

    /// [`Self::new`], its rows of pixels of `pixel` bytes.
    pub(crate) fn rows(
        (coding, pixel): (Coding, usize),
        out: &'out mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Self {
        Self::begin((coding, pixel), Deflate::new, out)
    }

    /// [`Self::new`], deflating harder, within a budget.
    pub(crate) fn thorough(
        coding: Coding,
        out: &'out mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
    ) -> Self {
        Self::begin((coding, 1), Deflate::thorough, out)
    }

    /// Codes `bytes`.
    pub(crate) fn write(&mut self, bytes: &[u8]) -> Result<(), PdfError> {
        if let Some(deflate) = self.deflate.as_mut() {
            deflate.write(bytes, &mut self.held);
        } else if let Some(lzw) = self.lzw.as_mut() {
            lzw.write(bytes, &mut self.held);
        } else {
            return (self.out)(bytes);
        }
        if self.held.len() >= CHUNK {
            (self.out)(&self.held)?;
            self.held.clear();
        }
        Ok(())
    }
}

impl<'run, S> Resampled<'run, S>
where
    S: Source,
{
    /// The fewest bytes its data can take coded as `coding`: as [`fewest`]; as JPEG, 2 bits each
    /// 8 by 8 block of its first component, a DC difference and an end of block, each a code of a
    /// bit at least (ITU-T T.81, F.1.2).
    fn least(&self, coding: Coding) -> u64 {
        if let Coding::Jpeg(_) = coding {
            let [wide, high] = self.to.map(|side| u64::from(side).div_ceil(8));
            return wide.saturating_mul(high).checked_div(4).unwrap_or_default();
        }
        fewest(self.plain(), coding)
    }

    /// An error past a limit.
    fn limit(&self) -> PdfError {
        PdfError::new(ErrorCode::LimitExceeded, self.objects.operation())
    }

    /// The length of its data coded as `coding`, its rows read from `spool` as [`Self::resized`]
    /// does.
    fn measured(&self, spool: Option<&[u8]>, coding: Coding) -> Result<u64, PdfError> {
        let mut total = 0_u64;
        let mut count = |bytes: &[u8]| {
            total = total.saturating_add(size(bytes.len()));
            Ok(())
        };
        let mut code = coder(self.objects, self.shape(coding), self.to, &mut count)?;
        self.resized(spool, &mut |row| code.row(row))?;
        code.finish()?;
        drop(code);
        Ok(total)
    }

    /// Its rows from `source`, of `to` columns and rows, of `components` samples of `depth` bits a
    /// pixel, cut as [`Self::cut`] says, of `objects`, told of progress by `progress`: plain
    /// until [`Self::shortest`] chooses.
    pub(crate) const fn new(
        source: S,
        (components, depth, cut): (u8, u8, Option<u64>),
        to: [u32; 2],
        (objects, progress): (Objects<'run>, Option<&'run dyn Progress>),
    ) -> Self {
        Self {
            coding: Coding::Plain,
            components,
            cut,
            depth,
            objects,
            progress,
            source,
            spool: None,
            to,
        }
    }

    /// The bytes of its rows plain.
    fn plain(&self) -> u64 {
        let [wide, high] = self.to;
        self.cut.unwrap_or_else(|| {
            stride(wide, usize::from(self.components), self.depth).map_or(u64::MAX, |found| {
                size(found).saturating_mul(u64::from(high))
            })
        })
    }

    /// Gives `each` its rows: from `spool`, those rows deflated, where given, told progress every
    /// [`PACE`] samples; else from its source.
    fn resized(
        &self,
        spool: Option<&[u8]>,
        each: &mut dyn FnMut(&[u16]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        let Some(deflated) = spool else {
            return self.source.rows(each);
        };
        let channels = usize::from(self.components);
        let [wide, high] = self.to;
        let (Some(count), Some(packed)) =
            (samples(wide, channels), stride(wide, channels, self.depth))
        else {
            return Err(self.limit());
        };
        let mut values = zeroed::<u16>(self.objects, count)?;
        let mut bytes = zeroed::<u8>(self.objects, packed)?;
        let mut held = Rows::Plain(Box::new(Inflate::new(Held::new(deflated))));
        let (bits, mut read) = (u32::from(self.depth), 0_u64);
        for _ in 0..high {
            let filled = held.read(&mut bytes)?;
            if filled < packed {
                // Cut where its data ends, the last row in part (8.9.5).
                if self.cut.is_none() {
                    return Err(self.objects.malformed());
                }
                let given = filled
                    .saturating_mul(8)
                    .checked_div(usize::from(self.depth))
                    .unwrap_or_default()
                    .min(count);
                let (Some(part), Some(raw)) = (values.get_mut(..given), bytes.get(..filled)) else {
                    return Ok(());
                };
                unpack(raw, bits, (channels, None), part);
                return if part.is_empty() { Ok(()) } else { each(part) };
            }
            unpack(&bytes, bits, (channels, None), &mut values);
            each(&values)?;
            read = read.saturating_add(size(count));
            if read >= PACE {
                read = 0;
                report(self.progress, 0, 0)?;
            }
        }
        Ok(())
    }

    /// Its coding as `coding`: that, its samples a pixel and their bits.
    const fn shape(&self, coding: Coding) -> (Coding, u8, u8) {
        (coding, self.components, self.depth)
    }

    /// Codes it as the one of `codings`, each with the bytes beside its data it takes written,
    /// whose data takes fewest bytes written, fewer than `most`, and gives its data's length; none
    /// where none does. Its source is read once, its rows deflated and held where they fit, to be
    /// coded again; a coding whose least can take no fewer bytes than the fewest so far is not
    /// tried.
    pub(crate) fn shortest(
        &mut self,
        codings: &[(Coding, u64)],
        most: u64,
    ) -> Result<Option<u64>, PdfError> {
        let plain = self.plain();
        let mut best = codings
            .iter()
            .find(|pair| pair.0 == Coding::Plain)
            .map(|&(coding, beside)| (taken(plain, beside), coding, plain))
            .filter(|found| found.0 < most);
        let fewest = best.map_or(most, |found| found.0);
        let hopeful: Vec<(Coding, u64)> = codings
            .iter()
            .copied()
            .filter(|&(coding, beside)| {
                coding != Coding::Plain && taken(self.least(coding), beside) < fewest
            })
            .collect();
        if hopeful.is_empty() && best.is_none() {
            return Ok(None);
        }
        // Rows too long to hold are read once for every coding; others, held deflated, are read
        // again from that for each, so that one coder at a time is held beside the JPEG one.
        let together = self.plain() > size(SPOOL);
        let others: Vec<Coding> = hopeful
            .iter()
            .map(|pair| pair.0)
            .filter(|coding| {
                *coding != Coding::Flate && (together || matches!(*coding, Coding::Jpeg(_)))
            })
            .collect();
        let ((deflated, spool), coded) = self.spooled(&others)?;
        let mut lengths = others.iter().copied().zip(coded);
        for &(coding, beside) in &hopeful {
            let length = if coding == Coding::Flate {
                deflated
            } else if let Some((_, found)) = lengths.find(|pair| pair.0 == coding) {
                found
            } else {
                self.measured(spool.as_deref(), coding)?
            };
            let total = taken(length, beside);
            if total < best.map_or(most, |found| found.0) {
                best = Some((total, coding, length));
            }
        }
        let Some((_, coding, length)) = best else {
            return Ok(None);
        };
        self.coding = coding;
        self.spool = spool;
        Ok(Some(length))
    }

    /// Its rows read once from its source: deflated, their length, and they where they fit
    /// [`SPOOL`], the decoded limit and the room the job reading them leaves, unless its source
    /// holds them; and their length coded as each of `others`.
    fn spooled(&self, others: &[Coding]) -> Result<(Spool, Vec<u64>), PdfError> {
        let objects = self.objects;
        let room = usize::try_from(objects.decoded_limit()).unwrap_or(usize::MAX);
        let (mut deflated, mut held, mut kept) = (0_u64, Vec::new(), !self.source.held());
        let mut spool = |bytes: &[u8]| {
            deflated = deflated.saturating_add(size(bytes.len()));
            let length = held.len().saturating_add(bytes.len());
            if kept && length <= SPOOL.min(room) && objects.fits_room(size(length)).is_ok() {
                held.extend_from_slice(bytes);
            } else {
                kept = false;
                held = Vec::new();
            }
            Ok(())
        };
        let totals: Vec<Cell<u64>> = others.iter().map(|_coding| Cell::new(0)).collect();
        let mut counts: Vec<_> = totals
            .iter()
            .map(|total| {
                move |bytes: &[u8]| {
                    total.set(total.get().saturating_add(size(bytes.len())));
                    Ok(())
                }
            })
            .collect();
        let mut flate = coder(self.objects, self.shape(Coding::Flate), self.to, &mut spool)?;
        let mut codes = Vec::new();
        for (count, &coding) in counts.iter_mut().zip(others) {
            codes.push(coder(self.objects, self.shape(coding), self.to, count)?);
        }
        self.source.rows(&mut |row| {
            flate.row(row)?;
            codes.iter_mut().try_for_each(|code| code.row(row))
        })?;
        flate.finish()?;
        for code in &mut codes {
            code.finish()?;
        }
        drop((flate, codes));
        let lengths = totals.iter().map(Cell::get).collect();
        Ok(((deflated, kept.then_some(held)), lengths))
    }
}

impl Rows<'_> {
    /// Fills `row` from the next row, giving the bytes it fills: fewer where the data ends first.
    fn read(&mut self, row: &mut [u8]) -> Result<usize, PdfError> {
        match *self {
            Self::Decoded(ref mut decoder) => Ok(if decoder.row(row, true)? {
                row.len()
            } else {
                0
            }),
            Self::Plain(ref mut data) => {
                let mut filled = 0_usize;
                while let Some(rest) = row.get_mut(filled..).filter(|rest| !rest.is_empty()) {
                    match data.pull(rest)? {
                        0 => break,
                        count => filled = filled.saturating_add(count),
                    }
                }
                Ok(filled)
            }
        }
    }
}

impl Sampled<'_> {
    /// An error past a limit.
    fn limit(&self) -> PdfError {
        PdfError::new(ErrorCode::LimitExceeded, self.objects.operation())
    }

    /// Its rows, read in `objects`: its data with its filters undone, a JPEG decoded.
    fn opened<'data>(&'data self, objects: Objects<'data>) -> Result<Rows<'data>, PdfError> {
        let mut filters = self.filters.clone();
        let jpeg = filters
            .last()
            .is_some_and(|filter| filter.0 == b"DCTDecode")
            .then(|| filters.pop())
            .flatten();
        let open = || -> Result<Box<dyn Pull + '_>, PdfError> {
            let stored = as_stored(objects, &self.data)?;
            Ok(staged(objects, &self.overlay, stored, filters.clone())?.0)
        };
        let Some((_, parameters)) = jpeg else {
            return Ok(Rows::Plain(open()?));
        };
        let transform = if let Object::Integer(value) =
            self.overlay
                .entry(objects, &parameters, b"ColorTransform")?
        {
            Some(value != 0)
        } else {
            None
        };
        let most = objects.decoded_limit();
        let fits = |bytes: u64| {
            if bytes > most {
                Err(self.limit())
            } else {
                Ok(())
            }
        };
        let bounds = dct::Bounds {
            capped: ErrorCode::LimitExceeded,
            fits: &fits,
            limit: most,
            stages: 0,
        };
        let decoder = Decoder::new(&open, transform, &bounds, objects.operation())?;
        let frame = decoder.frame();
        // Its frame is of 8 bits, the only precision the decoder takes (ITU-T T.81, B.2.2).
        if [frame.width, frame.height] != self.from
            || frame.components != self.components
            || self.bits != 8
        {
            return Err(objects.malformed());
        }
        Ok(Rows::Decoded(Box::new(decoder)))
    }

    /// Gives `each` its rows resized, each row read into the buffer given to `read`, in room of
    /// `objects`; told progress every [`PACE`] samples read.
    fn resampled(
        &self,
        job: &Job<'_>,
        read: &mut dyn FnMut(&mut Vec<u8>) -> Result<(), PdfError>,
        each: &mut dyn FnMut(&[u16]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        let objects = job.objects;
        let mut read_count = 0_u64;
        let mut told = |count: usize| {
            read_count = read_count.saturating_add(size(count));
            if read_count < PACE {
                return Ok(());
            }
            read_count = 0;
            report(self.progress, 0, 0)
        };
        let channels = usize::from(self.components);
        let [width, height] = self.from;
        let given = samples(width, channels).ok_or_else(|| self.limit())?;
        let mut values = zeroed::<u16>(objects, given)?;
        let skipped = self.whole.as_ref().and_then(|whole| whole.alpha);
        // Resized, colours are weighted by opacity (11.6.5.3).
        let averaged = !self.nearest && self.to != self.from;
        let weighted = self
            .whole
            .as_ref()
            .filter(|whole| whole.opacity && averaged)
            .and(skipped);
        self.room(job, given, (skipped.is_some(), weighted.is_some()))?;
        let mut shrink = if self.to == self.from {
            None
        } else if weighted.is_some() {
            let more = channels.saturating_add(1);
            Some(Shrink::weighted(objects, more, self.from, self.to)?)
        } else {
            Some(Shrink::new(
                objects,
                (channels, self.nearest),
                self.from,
                self.to,
            )?)
        };
        let (mut opaque, mut colours) = if weighted.is_some() {
            let more = samples(width, channels.saturating_add(1)).ok_or_else(|| self.limit())?;
            let wide = samples(self.to[0], channels).ok_or_else(|| self.limit())?;
            (zeroed::<u16>(objects, more)?, zeroed::<u16>(objects, wide)?)
        } else {
            (Vec::new(), Vec::new())
        };
        let bits = u32::from(self.bits);
        let most = |depth: u8| {
            1_u16
                .checked_shl(u32::from(depth))
                .map_or(u16::MAX, |top| top.saturating_sub(1))
        };
        let scale = most(self.depth).checked_div(most(self.bits)).unwrap_or(1);
        let matted = self
            .whole
            .as_ref()
            .filter(|whole| whole.premultiplied)
            .and(skipped);
        let mut taken = |row: &[u8]| -> Result<(), PdfError> {
            unpack(row, bits, (channels, skipped), &mut values);
            if let Some(alpha) = matted {
                unmatted(row, bits, (channels, alpha), &mut values);
            }
            if scale > 1 {
                for value in &mut values {
                    *value = value.saturating_mul(scale);
                }
            }
            match (shrink.as_mut(), weighted) {
                (Some(resizing), Some(alpha)) => {
                    let count = channels.saturating_add(1);
                    let pixels = opaque.chunks_mut(count).zip(values.chunks(channels.max(1)));
                    for (column, (pixel, colour)) in pixels.enumerate() {
                        let at = column.saturating_mul(count).saturating_add(alpha);
                        for (slot, value) in pixel.iter_mut().zip(colour) {
                            *slot = *value;
                        }
                        if let Some(last) = pixel.last_mut() {
                            *last = level(sample(row, at, bits), bits);
                        }
                    }
                    resizing.add(&opaque, &mut |made: &[u16]| {
                        let outs = colours.chunks_mut(channels.max(1)).zip(made.chunks(count));
                        for (pixel, weighed) in outs {
                            for (slot, value) in pixel.iter_mut().zip(weighed) {
                                *slot = *value;
                            }
                        }
                        each(&colours)
                    })?;
                }
                (Some(resizing), None) => resizing.add(&values, &mut *each)?,
                (None, _) => each(&values)?,
            }
            told(given)
        };
        let mut raw = Vec::new();
        for _ in 0..height {
            read(&mut raw)?;
            taken(&raw)?;
        }
        Ok(())
    }

    /// Fails unless its buffers fit together in `job`: a row read, its `given` values, those
    /// weighted by opacity where `weighted`, and what resizes them, `alpha` beside its colours.
    fn room(
        &self,
        job: &Job<'_>,
        given: usize,
        (alpha, weighted): (bool, bool),
    ) -> Result<(), PdfError> {
        let channels = usize::from(self.components);
        let pixel = channels.saturating_add(usize::from(alpha));
        let read = stride(self.from[0], pixel, self.bits).map_or(u64::MAX, size);
        let weighing = if weighted {
            let wide = u64::from(self.from[0]).saturating_mul(size(pixel));
            let made = u64::from(self.to[0]).saturating_mul(size(channels));
            wide.saturating_add(made).saturating_mul(2)
        } else {
            0
        };
        let resizing = if self.to == self.from {
            0
        } else {
            Shrink::held(pixel, self.to[0], self.nearest)
        };
        job.fits(
            size(given)
                .saturating_mul(2)
                .saturating_add(read)
                .saturating_add(weighing)
                .saturating_add(resizing),
        )
    }
}

impl Shrink {
    /// Takes the next source row's `values`, giving each output row it completes to `code`.
    pub(crate) fn add(
        &mut self,
        values: &[u16],
        code: &mut dyn FnMut(&[u16]) -> Result<(), PdfError>,
    ) -> Result<(), PdfError> {
        let row = self.taken;
        self.taken = self.taken.saturating_add(1);
        let [width, height] = self.from.map(u128::from);
        let [wide, high] = self.to.map(u128::from);
        if self.nearest {
            while self.made < self.to[1] && centre(self.made, self.from[1], self.to[1]) == row {
                for (place, &column) in self.out.chunks_mut(self.channels).zip(&self.columns) {
                    let at = usize::try_from(column)
                        .unwrap_or(usize::MAX)
                        .saturating_mul(self.channels);
                    let source = values.get(at..).unwrap_or_default();
                    for (slot, value) in place.iter_mut().zip(source) {
                        *slot = *value;
                    }
                }
                code(&self.out)?;
                self.made = self.made.saturating_add(1);
            }
            return Ok(());
        }
        // Source pixel x spans x to x + 1 times the output's columns; output column i, i to i + 1
        // times the source's: each source pixel meets at most two.
        self.across.fill(0);
        let (mut column, mut edge) = (0_usize, width);
        for (index, pixel) in (0_u128..).zip(values.chunks(self.channels)) {
            let start = index.saturating_mul(wide);
            let end = start.saturating_add(wide);
            let first = end.min(edge).saturating_sub(start);
            spread(
                &mut self.across,
                (column, self.channels, self.opacity),
                pixel,
                first,
            );
            if end >= edge {
                let second = end.saturating_sub(edge);
                column = column.saturating_add(1);
                edge = edge.saturating_add(width);
                if second > 0 {
                    let at = (column, self.channels, self.opacity);
                    spread(&mut self.across, at, pixel, second);
                }
            }
        }
        let top = u128::from(row).saturating_mul(high);
        let bottom = top.saturating_add(high);
        let below = u128::from(self.made)
            .saturating_add(1)
            .saturating_mul(height);
        self.weigh(bottom.min(below).saturating_sub(top));
        if bottom >= below {
            let whole = width.saturating_mul(height);
            let mean = |sum: u128, total: u128| {
                let found = sum
                    .saturating_add(total >> 1_u32)
                    .checked_div(total)
                    .unwrap_or_default();
                u16::try_from(found).unwrap_or(u16::MAX)
            };
            let channels = self.channels.max(1);
            for (pixel, sums) in self
                .out
                .chunks_mut(channels)
                .zip(self.weighed.chunks_mut(channels))
            {
                // Colours weighted by opacity, over the sum of it (11.6.5.3).
                let weight = self.opacity.then(|| sums.last().copied().unwrap_or(0));
                for (at, (slot, sum)) in pixel.iter_mut().zip(sums.iter_mut()).enumerate() {
                    *slot = match weight {
                        Some(total) if at.saturating_add(1) < channels => mean(*sum, total),
                        Some(_) | None => mean(*sum, whole),
                    };
                    *sum = 0;
                }
            }
            code(&self.out)?;
            self.made = self.made.saturating_add(1);
            self.weigh(bottom.saturating_sub(below));
        }
        Ok(())
    }

    /// The bytes one resizing rows to `columns` of `channels` samples holds: its sums and output
    /// an output sample, and a source column an output column for the nearest sample.
    fn held(channels: usize, columns: u32, nearest: bool) -> u64 {
        let each = size_of::<u64>()
            .saturating_add(size_of::<u16>())
            .saturating_add(size_of::<u128>());
        let samples = u64::from(columns).saturating_mul(size(channels));
        let picked = if nearest { u64::from(columns) } else { 0 };
        samples
            .saturating_mul(size(each))
            .saturating_add(picked.saturating_mul(size(size_of::<u32>())))
    }

    /// Resizes rows of `channels` samples a pixel from `from` columns and rows to `to`, by the
    /// nearest sample when `nearest`, within the decoded limit of `objects`.
    pub(crate) fn new(
        objects: Objects<'_>,
        (channels, nearest): (usize, bool),
        from: [u32; 2],
        to: [u32; 2],
    ) -> Result<Self, PdfError> {
        let limit = || PdfError::new(ErrorCode::LimitExceeded, objects.operation());
        let resized = usize::try_from(to[0])
            .ok()
            .and_then(|wide| wide.checked_mul(channels))
            .ok_or_else(limit)?;
        let mut shrink = Self {
            across: zeroed(objects, resized)?,
            channels,
            columns: Vec::new(),
            from,
            made: 0,
            nearest,
            opacity: false,
            out: zeroed(objects, resized)?,
            taken: 0,
            to,
            weighed: zeroed(objects, resized)?,
        };
        if nearest {
            shrink.columns = zeroed(objects, usize::try_from(to[0]).map_err(|_error| limit())?)?;
            for (index, column) in (0_u32..).zip(shrink.columns.iter_mut()) {
                *column = centre(index, from[0], to[0]);
            }
        }
        Ok(shrink)
    }

    /// Adds the current source row's sums, `weight` times.
    fn weigh(&mut self, weight: u128) {
        if weight == 0 {
            return;
        }
        for (sum, part) in self.weighed.iter_mut().zip(&self.across) {
            *sum = sum.saturating_add(u128::from(*part).saturating_mul(weight));
        }
    }

    /// [`Self::new`] by the mean, of rows of `channels` samples a pixel, the last its opacity,
    /// which weights the others.
    pub(crate) fn weighted(
        objects: Objects<'_>,
        channels: usize,
        from: [u32; 2],
        to: [u32; 2],
    ) -> Result<Self, PdfError> {
        let mut shrink = Self::new(objects, (channels, false), from, to)?;
        shrink.opacity = true;
        Ok(shrink)
    }
}

impl<S> Source for Resampled<'_, S>
where
    S: Source,
{
    fn held(&self) -> bool {
        self.spool.is_some()
    }

    fn rows(&self, each: &mut dyn FnMut(&[u16]) -> Result<(), PdfError>) -> Result<(), PdfError> {
        self.resized(self.spool.as_deref(), each)
    }
}

impl Source for Sampled<'_> {
    fn held(&self) -> bool {
        false
    }

    /// Read in a job, which charges each row's bytes.
    fn rows(&self, each: &mut dyn FnMut(&[u16]) -> Result<(), PdfError>) -> Result<(), PdfError> {
        if let Some(whole) = self.whole.as_ref() {
            return whole.read(self.objects, |job, mut found| {
                if [found.columns, found.height] != self.from {
                    return Err(job.objects.malformed());
                }
                let mut index = 0_u32;
                let mut read = |raw: &mut Vec<u8>| {
                    let _present: u32 = found.rows.row(job, index, raw)?;
                    index = index.saturating_add(1);
                    Ok(())
                };
                self.resampled(job, &mut read, each)
            });
        }
        within(self.objects, &self.overlay, self.progress, |job| {
            let objects = job.objects;
            let wide = stride(self.from[0], usize::from(self.components), self.bits);
            let length = wide.ok_or_else(|| self.limit())?;
            let mut source = self.opened(objects)?;
            let mut read = |raw: &mut Vec<u8>| {
                if raw.len() != length {
                    *raw = zeroed::<u8>(objects, length)?;
                }
                job.spend(size(length))?;
                if source.read(raw)? < length {
                    return Err(objects.malformed());
                }
                Ok(())
            };
            self.resampled(job, &mut read, each)
        })
    }
}

impl Whole<'_> {
    /// Runs `work` on the image's samples as its decoder gives them, in a job of `objects`.
    pub(crate) fn read<T, F>(&self, objects: Objects<'_>, work: F) -> Result<T, PdfError>
    where
        F: FnOnce(&Job<'_>, Unpacked<'_>) -> Result<T, PdfError>,
    {
        within(objects, &self.overlay, self.progress, |job| {
            run_on(job, &Object::Null, |run| {
                let image = data::made(job, self.image.clone(), None)?;
                let found = image::unpacked(run, &image, false)?;
                work(job, found)
            })
        })
    }
}

/// The source index whose span holds the centre of index `index` of `to` over `from`.
fn centre(index: u32, from: u32, to: u32) -> u32 {
    let twice = u64::from(index)
        .saturating_mul(2)
        .saturating_add(1)
        .saturating_mul(u64::from(from));
    let found = twice
        .checked_div(u64::from(to).saturating_mul(2))
        .unwrap_or_default();
    u32::try_from(found).unwrap_or(u32::MAX)
}

/// Of `codings`, each with the bytes beside its data it takes written, the one whose data,
/// `measured` long, takes fewest written, fewer than `most`; and its data's length. None where
/// none takes fewer, or one cannot be measured.
pub(crate) fn cheapest(
    codings: &[(Coding, u64)],
    most: u64,
    measured: &mut dyn FnMut(Coding) -> Result<Option<u64>, PdfError>,
) -> Result<Option<(Coding, u64)>, PdfError> {
    let mut best: Option<(u64, Coding, u64)> = None;
    for &(coding, beside) in codings {
        let Some(length) = measured(coding)? else {
            return Ok(None);
        };
        let written = taken(length, beside);
        if written < best.map_or(most, |found| found.0) {
            best = Some((written, coding, length));
        }
    }
    Ok(best.map(|found| (found.1, found.2)))
}

/// What codes rows of `to` columns and rows, of pixels of `components` samples of `depth` bits,
/// as `coding`, to `out`, within the decoded limit of `objects`.
pub(crate) fn coder<'out>(
    objects: Objects<'_>,
    (coding, components, depth): (Coding, u8, u8),
    [wide, high]: [u32; 2],
    out: &'out mut dyn FnMut(&[u8]) -> Result<(), PdfError>,
) -> Result<Box<dyn Code + 'out>, PdfError> {
    let channels = usize::from(components);
    let (Some(resized), Some(packed), Some(pixel)) = (
        samples(wide, channels),
        stride(wide, channels, depth),
        stride(1, channels, depth),
    ) else {
        return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
    };
    Ok(if let Coding::Jpeg(level) = coding {
        Box::new(Coded {
            jpeg: Baseline::new(
                Box::new(move |bytes: &[u8]| out(bytes)),
                (wide, high),
                channels,
                (level, None),
            )?,
            samples: zeroed(objects, resized)?,
        })
    } else {
        Box::new(Lossless {
            bits: depth,
            packed: Packed::rows((coding, pixel), out),
            row: zeroed(objects, packed)?,
        })
    })
}

/// `bytes` deflated, where that is smaller written (7.4.4).
pub(super) fn deflated(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut packed = Vec::new();
    let mut deflate = Deflate::new(&mut packed);
    deflate.write(bytes, &mut packed);
    deflate.finish(&mut packed);
    smaller(size(bytes.len()), size(packed.len())).then_some(packed)
}

/// The quality of the JPEG `data` of `objects` and `overlay`, `filters` its own last, that the
/// quantisation its frame gives its first component is nearest; none where that is not given
/// before its first scan (ITU-T T.81, B.1.1.4, B.2.2, B.2.4.1).
fn estimated(
    objects: Objects<'_>,
    overlay: &Overlay,
    data: &Data,
    filters: &[(Vec<u8>, Object)],
) -> Result<Option<u8>, PdfError> {
    let before = filters.split_last().map_or(&[][..], |pair| pair.1).to_vec();
    let mut pulled = staged(objects, overlay, as_stored(objects, data)?, before)?.0;
    let (mut buffer, mut at, mut held) = (vec![0; CHUNK], 0_usize, 0_usize);
    let mut byte = || -> Result<Option<u8>, PdfError> {
        if at == held {
            (at, held) = (0, pulled.pull(&mut buffer)?);
        }
        let found = buffer.get(at).copied().filter(|_byte| at < held);
        at = at.saturating_add(1);
        Ok(found)
    };
    let (mut tables, mut first) = ([None; 4], None);
    let mut marker = 0_u8;
    loop {
        // Fill bytes before a marker (B.1.1.2).
        let Some(next) = byte()? else {
            return Ok(None);
        };
        if marker != 0xFF || next == 0xFF {
            marker = next;
            continue;
        }
        marker = 0;
        match next {
            0x00 | 0x01 | 0xD0..=0xD8 => continue,
            0xD9 | 0xDA => break,
            _ => {}
        }
        let (Some(high), Some(low)) = (byte()?, byte()?) else {
            return Ok(None);
        };
        let mut left = ((usize::from(high) << 8_u32) | usize::from(low)).saturating_sub(2);
        match next {
            0xDB => {
                while left > 0 {
                    let Some(kind) = byte()? else {
                        return Ok(None);
                    };
                    let wide = kind >> 4_u32 == 1;
                    let mut steps = [0_u16; 64];
                    for slot in &mut steps {
                        let lead = u16::from(byte()?.unwrap_or(0));
                        *slot = if wide {
                            (lead << 8_u32) | u16::from(byte()?.unwrap_or(0))
                        } else {
                            lead
                        };
                    }
                    if let Some(table) = tables.get_mut(usize::from(kind & 0x0F)) {
                        *table = Some(steps);
                    }
                    left = left.saturating_sub(if wide { 129 } else { 65 });
                }
            }
            // A frame's precision, lines, columns and components, then its first's identifier,
            // sampling and table (B.2.2).
            0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF if left >= 9 => {
                for _ in 0_u8..8 {
                    if byte()?.is_none() {
                        return Ok(None);
                    }
                }
                first = byte()?;
                left = left.saturating_sub(9);
            }
            _ => {}
        }
        for _ in 0..left {
            if byte()?.is_none() {
                return Ok(None);
            }
        }
    }
    let table = first.and_then(|index| tables.get(usize::from(index)).copied().flatten());
    Ok(table.as_ref().map(quality))
}

/// The quality an image of `data` and `filters` of `objects` and `overlay` is coded at as JPEG:
/// `quality`, for data not JPEG or JPX only where its samples are of 8 bits, as `eight` says;
/// else for JPEG or JPX data where `lossy`, [`QUALITY`]; of a JPEG at most its own; none where it
/// stays lossless (ITU-T T.81, B.2.4.1).
pub(super) fn jpeg_quality(
    (objects, overlay): (Objects<'_>, &Overlay),
    (data, filters): (&Data, &[(Vec<u8>, Object)]),
    (quality, eight, lossy): (Option<u8>, bool, bool),
) -> Result<Option<u8>, PdfError> {
    let last = filters.last().map(|filter| filter.0.as_slice());
    let jpeg = last == Some(b"DCTDecode".as_slice());
    let coded = jpeg || last == Some(b"JPXDecode".as_slice());
    let asked = quality.filter(|_level| eight || coded);
    let Some(level) = asked.or_else(|| (lossy && coded).then_some(QUALITY)) else {
        return Ok(None);
    };
    if !jpeg {
        return Ok(Some(level));
    }
    // A JPEG is coded again at no more than its own quality.
    let own = kept(estimated(objects, overlay, data, filters))?.flatten();
    Ok(Some(own.map_or(level, |found| found.min(level))))
}

/// Packs `values` of `bits` into `row`, highest bit first, the last byte padded (8.9.5.2).
pub(super) fn pack(values: &[u16], bits: u8, row: &mut [u8]) {
    match bits {
        8 => {
            for (byte, value) in row.iter_mut().zip(values) {
                *byte = u8::try_from(*value).unwrap_or(u8::MAX);
            }
        }
        16 => {
            for (pair, value) in row.chunks_mut(2).zip(values) {
                for (byte, shift) in pair.iter_mut().zip([8_u32, 0]) {
                    *byte = u8::try_from(value.wrapping_shr(shift) & 0xFF).unwrap_or_default();
                }
            }
        }
        _ => {
            let width = u32::from(bits);
            let (mut held, mut count, mut at) = (0_u32, 0_u32, 0_usize);
            for value in values {
                held = held.wrapping_shl(width) | u32::from(*value);
                count = count.saturating_add(width);
                if count >= 8 {
                    count = count.saturating_sub(8);
                    if let Some(byte) = row.get_mut(at) {
                        *byte = u8::try_from(held.wrapping_shr(count) & 0xFF).unwrap_or_default();
                    }
                    at = at.saturating_add(1);
                }
            }
            if count > 0
                && let Some(byte) = row.get_mut(at)
            {
                *byte = u8::try_from(held.wrapping_shl(8_u32.saturating_sub(count)) & 0xFF)
                    .unwrap_or_default();
            }
        }
    }
}

/// Sample `index` of `bits` of the row `raw`, highest bit first (8.9.5.2).
pub(super) fn sample(raw: &[u8], index: usize, bits: u32) -> u32 {
    let byte = |at: usize| u32::from(raw.get(at).copied().unwrap_or(0));
    match bits {
        8 => byte(index),
        16 => {
            let at = index.saturating_mul(2);
            byte(at).wrapping_shl(8) | byte(at.saturating_add(1))
        }
        _ => {
            let width = usize::try_from(bits).unwrap_or(1);
            let bit = index.saturating_mul(width);
            let shift = 8_usize.saturating_sub(width).saturating_sub(bit & 7);
            let mask = 1_u32.wrapping_shl(bits).saturating_sub(1);
            byte(bit.wrapping_shr(3)).wrapping_shr(u32::try_from(shift).unwrap_or(0)) & mask
        }
    }
}

/// The fewest bytes data `plain` long takes coded losslessly as `coding`: deflated, 1 in 1,032,
/// 258 bytes taking two bits at least (RFC 1951, 3.2.5); with LZW, 1 in 4,096, each code of 9
/// bits at least standing for fewer than 4,096 bytes (7.4.4.2); as JPEG, none.
pub(super) fn fewest(plain: u64, coding: Coding) -> u64 {
    match coding {
        Coding::Flate | Coding::Sub | Coding::Up => plain.checked_div(RATIO).unwrap_or_default(),
        Coding::Lzw => plain.checked_div(4096).unwrap_or_default(),
        Coding::Jpeg(_) => 0,
        Coding::Plain => plain,
    }
}

/// The samples of a row of `columns` pixels of `channels`.
fn samples(columns: u32, channels: usize) -> Option<usize> {
    usize::try_from(columns).ok()?.checked_mul(channels)
}

/// Whether data of `plain` bytes deflated to `deflated` is smaller written, its `Filter` and
/// `Length` counted (7.3.8.2, 7.4.4).
pub(super) fn smaller(plain: u64, deflated: u64) -> bool {
    deflated
        .saturating_add(FLATE)
        .saturating_add(digits(deflated))
        < plain.saturating_add(digits(plain))
}

/// The bytes data `length` long takes written, its `Length` counted, `beside` those of its other
/// entries.
pub(super) fn taken(length: u64, beside: u64) -> u64 {
    length.saturating_add(digits(length)).saturating_add(beside)
}

/// Adds `weight` times `pixel` to output column `column` of `channels` samples in `sums`, its
/// colours times its last sample, its opacity, where `opacity`.
fn spread(
    sums: &mut [u64],
    (column, channels, opacity): (usize, usize, bool),
    pixel: &[u16],
    weight: u128,
) {
    let at = column.saturating_mul(channels);
    let times = u64::try_from(weight).unwrap_or(u64::MAX);
    let last = pixel.len().saturating_sub(1);
    let alpha = u64::from(pixel.last().copied().unwrap_or(0));
    let slots = sums.get_mut(at..).unwrap_or_default().iter_mut();
    for (index, (sum, value)) in slots.zip(pixel).enumerate() {
        let mut part = u64::from(*value).saturating_mul(times);
        if opacity && index < last {
            part = part.saturating_mul(alpha);
        }
        *sum = sum.saturating_add(part);
    }
}

/// The level of `value` of `bits` among 255, rounded.
pub(super) fn level(value: u32, bits: u32) -> u16 {
    let most = u64::from(1_u32.checked_shl(bits).unwrap_or(0).saturating_sub(1));
    let scaled = u64::from(value)
        .saturating_mul(255)
        .saturating_add(most >> 1_u32)
        .checked_div(most)
        .unwrap_or(0);
    u16::try_from(scaled).unwrap_or(u16::MAX)
}

/// The bytes of a row of `columns` pixels of `channels` samples of `bits`, padded (8.9.5.2).
pub(super) fn stride(columns: u32, channels: usize, bits: u8) -> Option<usize> {
    usize::try_from(columns)
        .ok()?
        .checked_mul(channels)?
        .checked_mul(usize::from(bits))?
        .checked_add(7)
        .map(|total| total >> 3_u32)
}

/// `count` zeros, within the decoded limit and the room of `objects`.
pub(super) fn zeroed<T>(objects: Objects<'_>, count: usize) -> Result<Vec<T>, PdfError>
where
    T: Copy + Default,
{
    let bytes = count.saturating_mul(size_of::<T>());
    let length = u64::try_from(bytes).unwrap_or(u64::MAX);
    if length > objects.decoded_limit() {
        return Err(PdfError::new(ErrorCode::LimitExceeded, objects.operation()));
    }
    objects.fits_room(length)?;
    let mut made = Vec::new();
    allocate::refill(&mut made, (count, T::default()), objects.operation())?;
    Ok(made)
}

/// The soft mask the opacity channel of the JPX data `image` of `objects` and `overlay` is,
/// resized `to` where given, as an image's entries and samples; none where it has none (7.4.9,
/// 11.6.5.2). `progress` may cancel.
pub(super) fn soft(
    (objects, progress): (Objects<'_>, Option<&dyn Progress>),
    overlay: &Arc<Overlay>,
    image: &Object,
    to: Option<[u32; 2]>,
) -> Result<Option<(Dictionary, Vec<u8>)>, PdfError> {
    within(objects, overlay, progress, |job| {
        run_on(job, &Object::Null, |run| {
            let read = data::made(job, image.clone(), None)?;
            opacity(run, &read, to)
        })
    })
}

/// The soft mask the opacity channel of the JPX data of `image` is, resized `to` where given, as
/// an image's entries and samples; none where it has none (7.4.9, 11.6.5.2).
fn opacity(
    run: &mut Run<'_, '_>,
    image: &Resolved,
    to: Option<[u32; 2]>,
) -> Result<Option<(Dictionary, Vec<u8>)>, PdfError> {
    let mut found = image::unpacked(run, image, false)?;
    opaque(run.job, &mut found, to)
}

/// [`opacity`] of JPX data unpacked as `found` in `job`.
pub(super) fn opaque(
    job: &Job<'_>,
    found: &mut Unpacked<'_>,
    to: Option<[u32; 2]>,
) -> Result<Option<(Dictionary, Vec<u8>)>, PdfError> {
    let Some(alpha) = found.alpha.filter(|_channel| found.opacity) else {
        return Ok(None);
    };
    let from = [found.columns, found.height];
    let [wide, high] = to.unwrap_or(from);
    let size = u64::from(wide).saturating_mul(u64::from(high));
    job.fits(size)?;
    let mut mask = Vec::new();
    let cells = usize::try_from(size).map_err(|_error| job.limit())?;
    allocate::reserve(&mut mask, cells, job.objects.operation())?;
    let mut shrink = match to {
        Some(sized) => Some(Shrink::new(job.objects, (1, false), from, sized)?),
        None => None,
    };
    let count = found.components;
    let (mut raw, mut values) = (Vec::new(), Vec::new());
    for index in 0..found.height {
        let _present: u32 = found.rows.row(job, index, &mut raw)?;
        values.clear();
        for column in 0..usize::try_from(found.columns).map_err(|_error| job.limit())? {
            let at = column.saturating_mul(count).saturating_add(alpha);
            values.push(level(sample(&raw, at, found.bits), found.bits));
        }
        let mut taken = |made: &[u16]| {
            mask.extend(
                made.iter()
                    .map(|&level| u8::try_from(level).unwrap_or(u8::MAX)),
            );
            Ok(())
        };
        match shrink.as_mut() {
            Some(resizing) => resizing.add(&values, &mut taken)?,
            None => taken(&values)?,
        }
    }
    let entries = vec![
        (b"Type".to_vec(), Object::Name(b"XObject".to_vec())),
        (b"Subtype".to_vec(), Object::Name(b"Image".to_vec())),
        (b"Width".to_vec(), Object::Integer(i64::from(wide))),
        (b"Height".to_vec(), Object::Integer(i64::from(high))),
        (b"ColorSpace".to_vec(), Object::Name(b"DeviceGray".to_vec())),
        (b"BitsPerComponent".to_vec(), Object::Integer(8)),
    ];
    Ok(Some((entries, mask)))
}

/// Divides `values`, `colours` a pixel, by the opacity in channel `alpha` after them of `row`
/// of `bits`, undoing a matte of each colour's lowest (11.6.5.3).
fn unmatted(row: &[u8], bits: u32, (colours, alpha): (usize, usize), values: &mut [u16]) {
    let most = 1_u32.checked_shl(bits).unwrap_or(0).saturating_sub(1);
    let count = colours.saturating_add(1);
    for (column, pixel) in values.chunks_mut(colours.max(1)).enumerate() {
        let opacity = sample(
            row,
            column.saturating_mul(count).saturating_add(alpha),
            bits,
        );
        for value in pixel {
            let scaled = u32::from(*value)
                .saturating_mul(most)
                .saturating_add(opacity >> 1_u32)
                .checked_div(opacity)
                .unwrap_or(0);
            *value = u16::try_from(scaled.min(most)).unwrap_or(u16::MAX);
        }
    }
}

/// Unpacks into `values` the samples of `row` of `bits`, `colours` a pixel and the channel
/// `skipped` after them left out (8.9.5.2).
fn unpack(row: &[u8], bits: u32, (colours, skipped): (usize, Option<usize>), values: &mut [u16]) {
    for (index, value) in values.iter_mut().enumerate() {
        let at = skipped.map_or(index, |alpha| {
            let column = index.checked_div(colours).unwrap_or_default();
            let component = index.checked_rem(colours).unwrap_or_default();
            column
                .saturating_mul(colours.saturating_add(1))
                .saturating_add(component)
                .saturating_add(usize::from(component >= alpha))
        });
        *value = u16::try_from(sample(row, at, bits)).unwrap_or(u16::MAX);
    }
}
