//! Data coded again lossless, with Flate, LZW or a PNG predictor, or as JPEG, the shortest chosen,
//! and the bytes it takes written (ISO 32000-2:2020, 7.4.4, 7.4.8; RFC 1950).

use core::mem;

use crate::deflate::Deflate;
use crate::lzw::Encoder;
use crate::overlay::Object;
use crate::predictor::MAX_COLUMNS;
use crate::render::allocate;
use crate::render::optimize::resample::{pack, samples, stride};
use crate::render::output::{Baseline, Format as _};
use crate::store::Objects;
use crate::writer::{CHUNK, FLATE, RATIO, digits, size};
use crate::{ErrorCode, PdfError};

/// The most bytes of data coded held so as not to code them again.
pub(crate) const SPOOL: usize = 0x10_0000;

/// What a resized row is coded by.
pub(crate) trait Code {
    /// Ends the data.
    ///
    /// # Errors
    ///
    /// What its output fails with.
    fn finish(&mut self) -> Result<(), PdfError>;

    /// Codes the next row of `values`, or the part of it its data holds.
    ///
    /// # Errors
    ///
    /// What its output fails with.
    fn row(&mut self, values: &[u16]) -> Result<(), PdfError>;
}

/// Rows coded as JPEG.
struct Coded<'out> {
    /// The encoder.
    jpeg: Baseline<'out>,
    /// A row's samples.
    samples: Vec<u8>,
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

/// Rows packed and coded losslessly.
struct Lossless<'out> {
    /// Bits a sample.
    bits: u8,
    /// The coder.
    packed: Packed<'out>,
    /// A row packed.
    row: Vec<u8>,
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
    ///
    /// # Errors
    ///
    /// What `out` fails with.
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
    ///
    /// # Errors
    ///
    /// What `out` fails with.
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
    ///
    /// # Errors
    ///
    /// What `out` fails with.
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

/// Of `codings`, each with the bytes beside its data it takes written, the one whose data,
/// `measured` long, takes fewest written, fewer than `most`; and its data's length.
///
/// None where none takes fewer, or one cannot be measured.
///
/// # Errors
///
/// What `measured` fails with.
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
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] for a row too long to count or past the decoded limit or the room
/// of `objects`, or a JPEG over 65,535 pixels wide or high, [`ErrorCode::BudgetExceeded`] when
/// memory runs out.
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

/// The fewest bytes data `plain` long takes coded losslessly as `coding`.
///
/// Deflated, 1 in 1,032, 258 bytes taking two bits at least (RFC 1951, 3.2.5); with LZW, 1 in
/// 4,096, each code of 9 bits at least standing for fewer than 4,096 bytes (7.4.4.2); as JPEG,
/// none.
pub(super) fn fewest(plain: u64, coding: Coding) -> u64 {
    match coding {
        Coding::Flate | Coding::Sub | Coding::Up => plain.checked_div(RATIO).unwrap_or_default(),
        Coding::Lzw => plain.checked_div(4096).unwrap_or_default(),
        Coding::Jpeg(_) => 0,
        Coding::Plain => plain,
    }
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

/// `count` zeros, within the decoded limit and the room of `objects`.
///
/// # Errors
///
/// [`ErrorCode::LimitExceeded`] past the decoded limit or the room of `objects`,
/// [`ErrorCode::BudgetExceeded`] when memory runs out.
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
