//! Image codecs through the public API, on images built here.
#![cfg(feature = "rendering")]

extern crate alloc;

#[path = "conformance/decode.rs"]
mod decode;
#[path = "support/pdf.rs"]
pub mod pdf;

use alloc::sync::Arc;
use core::error::Error;
use core::iter;
use std::fs;

use decode::Image;
use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{CreateOptions, Document, OpenOptions, PageOptions};
use starlightpdf::drawing::DrawImageOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;
use starlightpdf::{ErrorCode, PdfError};

/// Table E.1 of ITU-T T.88: the state after an LPS.
const NLPS: [u8; 47] = [
    1, 6, 9, 12, 29, 33, 6, 14, 14, 14, 17, 18, 20, 21, 14, 14, 15, 16, 17, 18, 19, 19, 20, 21, 22,
    23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 46,
];

/// Table E.1 of ITU-T T.88: the state after an MPS.
const NMPS: [u8; 47] = [
    1, 2, 3, 4, 5, 38, 7, 8, 9, 10, 11, 12, 13, 29, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26,
    27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 45, 46,
];

/// Table E.1 of ITU-T T.88: Qe.
const QE: [u32; 47] = [
    0x5601, 0x3401, 0x1801, 0x0AC1, 0x0521, 0x0221, 0x5601, 0x5401, 0x4801, 0x3801, 0x3001, 0x2401,
    0x1C01, 0x1601, 0x5601, 0x5401, 0x5101, 0x4801, 0x3801, 0x3401, 0x3001, 0x2801, 0x2401, 0x2201,
    0x1C01, 0x1801, 0x1601, 0x1401, 0x1201, 0x1101, 0x0AC1, 0x09C1, 0x08A1, 0x0521, 0x0441, 0x02A1,
    0x0221, 0x0141, 0x0111, 0x0085, 0x0049, 0x0025, 0x0015, 0x0009, 0x0005, 0x0001, 0x5601,
];

/// The grey levels of the quarters of [`quarters_codestream`].
const QUARTERS: [u8; 4] = [0x28, 0x80, 0xC8, 0xFF];

/// A bitmap's rows, its black pixels true.
type Bitmap = Vec<Vec<bool>>;

/// The MQ encoder (ITU-T T.88, E.2); a context is its state and, in bit 7, its MPS.
struct Encoder {
    /// The A register.
    a_register: u32,
    /// The C register.
    c_register: u32,
    /// CT: the shifts before the next byte.
    count: u32,
    /// The bytes so far, after one before the start.
    out: Vec<u8>,
}

impl Encoder {
    /// `bitmap` as a generic region of template 0, its adaptive pixels at their nominal places (6.2.5.3, 6.2.5.7).
    fn bitmap(&mut self, contexts: &mut [u8], bitmap: &[Vec<bool>]) {
        let pixel = |row: &[bool], x: usize| usize::from(row.get(x).copied().unwrap_or_default());
        let [mut far, mut near] = [&[][..]; 2];
        for row in bitmap {
            // The pixels from x - 2 to x + 2 two rows up, x - 3 to x + 3 one row up and x - 4 to x - 1.
            let mut above = pixel(far, 0).wrapping_shl(1) | pixel(far, 1);
            let mut over = (0..3).fold(0, |found: usize, x| found.wrapping_shl(1) | pixel(near, x));
            let mut before = 0_usize;
            for (x, &black) in row.iter().enumerate() {
                above = (above.wrapping_shl(1) | pixel(far, x.wrapping_add(2))) & 0x1F;
                over = (over.wrapping_shl(1) | pixel(near, x.wrapping_add(3))) & 0x7F;
                let pixels = above.wrapping_shl(11) | over.wrapping_shl(4) | before;
                if let Some(context) = contexts.get_mut(pixels) {
                    self.encode(context, black);
                }
                before = (before.wrapping_shl(1) | usize::from(black)) & 0xF;
            }
            far = near;
            near = row;
        }
    }

    /// BYTEOUT (E.2.7).
    fn byte_out(&mut self) {
        let last = self.out.last().copied().unwrap_or_default();
        if last == 0xFF {
            self.emit(20);
        } else if self.c_register < 0x800_0000 {
            self.emit(19);
        } else {
            if let Some(carried) = self.out.last_mut() {
                *carried = last.wrapping_add(1);
            }
            if last == 0xFE {
                self.c_register &= 0x7FF_FFFF;
                self.emit(20);
            } else {
                self.emit(19);
            }
        }
    }

    /// Puts out the C register's bits from `shift` up as the next byte.
    fn emit(&mut self, shift: u32) {
        let byte = u8::try_from(self.c_register.wrapping_shr(shift) & 0xFF).unwrap_or_default();
        self.out.push(byte);
        self.c_register &= 1_u32.wrapping_shl(shift).wrapping_sub(1);
        self.count = 27_u32.wrapping_sub(shift);
    }

    /// ENCODE (E.2.2): `bit` in `context`.
    fn encode(&mut self, context: &mut u8, bit: bool) {
        let state = usize::from(*context & 0x7F);
        let most = *context >= 0x80;
        let estimate = QE.get(state).copied().unwrap_or(1);
        self.a_register = self.a_register.wrapping_sub(estimate);
        let next = if bit == most {
            if self.a_register & 0x8000 != 0 {
                self.c_register = self.c_register.wrapping_add(estimate);
                return;
            }
            if self.a_register < estimate {
                self.a_register = estimate;
            } else {
                self.c_register = self.c_register.wrapping_add(estimate);
            }
            NMPS.get(state).copied().unwrap_or_default() | u8::from(most).wrapping_shl(7)
        } else {
            if self.a_register < estimate {
                self.c_register = self.c_register.wrapping_add(estimate);
            } else {
                self.a_register = estimate;
            }
            let switched = most != [0, 6, 14].contains(&state);
            NLPS.get(state).copied().unwrap_or_default() | u8::from(switched).wrapping_shl(7)
        };
        *context = next;
        // RENORME (E.2.6).
        loop {
            self.a_register = self.a_register.wrapping_shl(1);
            self.c_register = self.c_register.wrapping_shl(1);
            self.count = self.count.wrapping_sub(1);
            if self.count == 0 {
                self.byte_out();
            }
            if self.a_register & 0x8000 != 0 {
                break;
            }
        }
    }

    /// FLUSH (E.2.9): the coded data and its end marker.
    fn finish(mut self) -> Vec<u8> {
        let sum = self.c_register.wrapping_add(self.a_register);
        self.c_register |= 0xFFFF;
        if self.c_register >= sum {
            self.c_register = self.c_register.wrapping_sub(0x8000);
        }
        for _ in 0_u8..2 {
            self.c_register = self.c_register.wrapping_shl(self.count);
            self.byte_out();
        }
        if self.out.last() != Some(&0xFF) {
            self.out.push(0xFF);
        }
        self.out.push(0xAC);
        self.out.split_off(1)
    }

    /// `value`, or OOB for none, with `contexts` (A.2).
    fn integer(&mut self, contexts: &mut [u8; 512], value: Option<i64>) {
        let size = value.unwrap_or_default().unsigned_abs();
        // Table A.1: the prefix and its length, the range's least value and the bits above it.
        let (prefix, length, least, width) = match size {
            0..4 => (0, 1, 0, 2),
            4..20 => (0b10, 2, 4, 4),
            20..84 => (0b110, 3, 20, 6),
            84..340 => (0b1110, 4, 84, 8),
            340..4436 => (0b1_1110, 5, 340, 12),
            _ => (0b1_1111, 5, 4436, 32),
        };
        // S; OOB is a negative 0.
        let sign = u64::from(value.is_none_or(i64::is_negative));
        let code =
            (sign.wrapping_shl(length) | prefix).wrapping_shl(width) | size.wrapping_sub(least);
        let mut previous = 1_usize;
        for shift in (0..=length.wrapping_add(width)).rev() {
            let bit = code.wrapping_shr(shift) & 1 != 0;
            if let Some(context) = contexts.get_mut(previous) {
                self.encode(context, bit);
            }
            let next = previous.wrapping_shl(1) | usize::from(bit);
            previous = if previous < 256 {
                next
            } else {
                next & 511 | 256
            };
        }
    }

    /// INITENC (E.2.8).
    fn new() -> Self {
        Self {
            a_register: 0x8000,
            c_register: 0,
            count: 12,
            out: vec![0],
        }
    }

    /// The symbol ID `id` of 8 bits, with `contexts` (A.3).
    fn symbol(&mut self, contexts: &mut [u8; 256], id: usize) {
        let mut previous = 1_usize;
        for shift in (0_u32..8).rev() {
            let bit = id.wrapping_shr(shift) & 1;
            if let Some(context) = contexts.get_mut(previous) {
                self.encode(context, bit != 0);
            }
            previous = previous.wrapping_shl(1) | bit;
        }
    }
}

/// A symbol a text region places.
struct Instance {
    /// Its number in the dictionary.
    symbol: usize,
    /// The column of its left edge.
    x: i64,
    /// The row of its top edge.
    y: i64,
}

/// What a test returns.
type Outcome = Result<(), Box<dyn Error>>;

/// The bytes of `code`, its `0`s and `1`s from the high bit on, the last byte padded with `0`s.
fn bits(code: &str) -> Vec<u8> {
    let ones: Vec<bool> = code.chars().map(|bit| bit == '1').collect();
    ones.chunks(8)
        .map(|byte| {
            (0_u32..8).zip(byte).fold(0_u8, |found, (at, one)| {
                found | u8::from(*one).wrapping_shl(7_u32.saturating_sub(at))
            })
        })
        .collect()
}

/// A progressive scan that fails at an MCU row takes the later refinements of its band with it from that row on.
///
/// Their bits follow its coefficients (ITU-T T.81, G.1.2.3): below the damage only DC is left, here 0, grey 128.
///
/// # Errors
///
/// If a call fails or the rows are not as the damage leaves them.
#[test]
fn dct_damaged_scan_drops_its_refinements() -> Outcome {
    let size = [16, 16];
    // DC: '0' is size 0. AC: '0' ends the band, '10' is one coefficient of size 1; '11' is no code.
    let codes = [
        table(0x00, &[1], &[0x00]),
        table(0x10, &[1, 1], &[0x00, 0x01]),
    ];
    let progressive = |first: &[u8]| {
        let mut rest = codes.to_vec();
        // DC of every block 0; coefficient 1 at Al = 1 ('101' per block); its next bit 1 ('0' then '1').
        rest.extend([
            scan([0, 0], 0x00, &[0x0F]),
            scan([1, 1], 0x01, first),
            scan([1, 1], 0x10, &[0x55]),
        ]);
        grey(0xC2, size, &[1, 100], &rest)
    };
    let whole = rendered(progressive(&[0xB6, 0xDF]), size)?;
    let detail = levels(&whole, 4, 0..16);
    if detail.iter().all(|level| *level == Some(0x80)) {
        return Err("the undamaged image has no detail".into());
    }
    // The second block row's first block holds '11'.
    let damaged = rendered(progressive(&[0xB7]), size)?;
    if levels(&damaged, 4, 0..16) != levels(&whole, 4, 0..16) {
        return Err("the rows above the damage differ".into());
    }
    for y in 8..16 {
        let row = levels(&damaged, y, 0..16);
        if row.iter().any(|level| *level != Some(0x80)) {
            return Err(format!("row {y} below the damage: {row:?}").into());
        }
    }
    Ok(())
}

/// A lost restart marker leaves its interval grey and the next where it belongs: restart markers count modulo 8
/// (ITU-T T.81, B.2.1, E.1.4), so RST2 where RST1 is due marks the interval between them lost.
///
/// # Errors
///
/// If a call fails or an interval's level is not where it belongs.
#[test]
fn dct_lost_restart_keeps_later_intervals_in_place() -> Outcome {
    let size = [32, 8];
    // DC: '0' is size 6, '10' size 7; AC: '0' ends the block. One block per interval, DC -64, -32, 32 and 64,
    // at a step of 8 levels 64, 96, 160 and 192.
    let baseline = |second: u8| {
        let rest = [
            table(0x00, &[1, 1], &[6, 7]),
            table(0x10, &[1], &[0x00]),
            segment(0xDD, &[0, 1]),
            scan(
                [0, 63],
                0x00,
                &[
                    0x9F, 0xBF, 0xFF, 0xD0, 0x3E, 0xFF, second, 0x40, 0xFF, 0xD2, 0xA0, 0x3F,
                ],
            ),
        ];
        grey(0xC0, size, &[8], &rest)
    };
    let centres = |image: &Image| levels(image, 4, [4, 12, 20, 28]);
    let whole = centres(&rendered(baseline(0xD1), size)?);
    if whole != [Some(0x40), Some(0x60), Some(0xA0), Some(0xC0)] {
        return Err(format!("undamaged {whole:?}").into());
    }
    // RST1 turned into a stuffed FF.
    let lost = centres(&rendered(baseline(0x00), size)?);
    if lost != [Some(0x40), Some(0x60), Some(0x80), Some(0xC0)] {
        return Err(format!("with RST1 lost {lost:?}").into());
    }
    Ok(())
}

/// The length of `items`.
fn extent<T>(items: &[T]) -> i64 {
    i64::try_from(items.len()).unwrap_or_default()
}

/// A 16 x 2 CCITT image of `code` under `parameters`, opened under `strict`.
///
/// # Errors
///
/// If the document cannot be opened.
fn fax(parameters: &str, code: &str, strict: bool) -> Result<Document, Box<dyn Error>> {
    let dictionary = format!(
        "/Width 16 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /CCITTFaxDecode \
         /DecodeParms << {parameters} /Columns 16 /Rows 2 >>"
    );
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(image_page(&dictionary, &bits(code)));
    let mut options = OpenOptions::default();
    options.strict = strict;
    Ok(Document::open(
        &Source::from_bytes(&source)?,
        None,
        &options,
    )?)
}

/// Group 4 data of 16 x 2 cut short in its last row (ITU-T T.6, 2.2.3), opened under `strict`.
///
/// Each row is 4 black then white (H, white run 0, black run 4, then V0), the second cut after its 4 black.
///
/// # Errors
///
/// If the document cannot be opened.
fn fax_cut(strict: bool) -> Result<Document, Box<dyn Error>> {
    fax("/K -1", "001001101010111001001101010110", strict)
}

/// Under strict, cut CCITT data is malformed (ISO 32000-2:2020, 7.4.6).
///
/// # Errors
///
/// If opening fails or rendering does not fail as malformed.
#[test]
fn fax_cut_is_malformed_under_strict() -> Outcome {
    let found = fax_rendered(&fax_cut(true)?)
        .err()
        .map(|error| error.code());
    if found != Some(ErrorCode::Malformed) {
        return Err(format!("code {found:?}").into());
    }
    Ok(())
}

/// Group 3 data may start with an EOL and leave out the rest when `EndOfLine` is false (ISO 32000-2:2020, Table 11).
///
/// One-dimensional (ITU-T T.4, 4.1.1): EOL, white 16, then white 2, black 4, white 10.
///
/// # Errors
///
/// If a call fails, a pixel is not as coded or a warning is recorded.
#[test]
fn fax_group_3_with_a_leading_eol_decodes() -> Outcome {
    let code = "000000000001101010011101100111";
    let _strict: Vec<u8> = fax_rendered(&fax("/K 0", code, true)?)?;
    let document = fax("/K 0", code, false)?;
    let image = Image::read(&fax_rendered(&document)?)?;
    // Columns 0, 4 and 9 of the second row.
    let found = levels(&image, 75, [3, 28, 59]);
    if found != [Some(0xFF), Some(0), Some(0xFF)] {
        return Err(format!("row {found:?}").into());
    }
    if document.warnings()?.next()?.is_some() {
        return Err("a warning".into());
    }
    Ok(())
}

/// The first page of `document` rendered to PNG at 72 dpi.
///
/// # Errors
///
/// When rendering fails.
fn fax_rendered(document: &Document) -> Result<Vec<u8>, PdfError> {
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    document
        .page(&PageOptions::default())?
        .render(&sink, None, &RenderOptions::default())?;
    sink.take_bytes()
}

/// Group 4 data cut short in its last row keeps that row's pixels decoded, then white, and warns (ITU-T T.6, 2.2.3;
/// ISO 32000-2:2020, 7.4.6).
///
/// # Errors
///
/// If a call fails, a pixel is not as decoded or the warning is missing.
#[test]
fn fax_short_last_row_keeps_its_decoded_pixels() -> Outcome {
    let document = fax_cut(false)?;
    let image = Image::read(&fax_rendered(&document)?)?;
    let found = [levels(&image, 25, [12, 60]), levels(&image, 75, [12, 60])];
    if found != [[Some(0), Some(0xFF)], [Some(0), Some(0xFF)]].map(Vec::from) {
        return Err(format!("rows {found:?}").into());
    }
    let warnings = document.warnings()?;
    let mut clauses = Vec::new();
    while let Some(deviation) = warnings.next()? {
        clauses.push(deviation.clause);
    }
    if !clauses
        .iter()
        .any(|clause| clause == "ISO 32000-2:2020, 7.4.6")
    {
        return Err(format!("warnings {clauses:?}").into());
    }
    Ok(())
}

/// A one-page PDF of 100 x 100 points that the JPX image of 32 x 32, `entries` and `data`, fills.
fn filled_page(entries: &str, data: &[u8]) -> Vec<u8> {
    image_page(
        &format!("/Width 32 /Height 32 {entries} /Filter /JPXDecode"),
        data,
    )
}

/// A grey JPEG of `width` x `height` from its frame marker, its first quantisers in zig-zag order (the rest 1) and
/// the segments after the frame.
fn grey(frame: u8, [width, height]: [u8; 2], quant: &[u8], rest: &[Vec<u8>]) -> Vec<u8> {
    let mut steps = vec![0];
    steps.extend(quant);
    steps.resize(65, 1);
    let mut bytes = vec![0xFF, 0xD8];
    bytes.extend(segment(0xDB, &steps));
    bytes.extend(segment(frame, &[8, 0, height, 0, width, 1, 1, 0x11, 0]));
    for part in rest {
        bytes.extend(part);
    }
    bytes.extend([0xFF, 0xD9]);
    bytes
}

/// A one-page PDF of 100 x 100 points that the image of `dictionary`'s entries and `data` fills.
fn image_page(dictionary: &str, data: &[u8]) -> Vec<u8> {
    image_page_of(["100", "100"], dictionary, data)
}

/// A one-page PDF of `width` x `height` points that the image of `dictionary`'s entries and `data` fills.
fn image_page_of([width, height]: [&str; 2], dictionary: &str, data: &[u8]) -> Vec<u8> {
    let content = format!("{width} 0 0 {height} 0 0 cm /I Do");
    let image = format!(
        "<< /Type /XObject /Subtype /Image {dictionary} /Length {} >>\nstream\n",
        data.len()
    );
    let objects: [Vec<u8>; 5] = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] \
             /Resources << /XObject << /I 5 0 R >> >> /Contents 4 0 R >>"
        )
        .into_bytes(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        )
        .into_bytes(),
        [image.as_bytes(), data, b"\nendstream"].concat(),
    ];
    pdf::file("2.0", " \n", &objects)
}

/// [`jbig2_of`] an 8 x 8 page.
fn jbig2(default: u8, segments: &[(u8, &[u8], Vec<u8>)]) -> Vec<u8> {
    jbig2_of([8, 8], default, segments)
}

/// A text region may place far more instances than bytes (ITU-T T.88, 6.4.5, 7.4.3): arithmetic coded, repeats take
/// far less than a bit.
///
/// 4000 instances of one black symbol of 1 x 1, all at (3, 3), in under 125 bytes leave that pixel of the white 8 x 8
/// page black and the rest white.
///
/// # Errors
///
/// If a call fails, the region is not that dense or a pixel is not as placed.
#[test]
fn jbig2_dense_text_regions_decode() -> Outcome {
    // Height 1 ('0'), width 1 ('10'), OOB ('111111'), a stored bitmap ('00000'), then run 0 and 1 exported.
    let mut dictionary = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 1];
    dictionary.extend(bits("01011111100000"));
    dictionary.push(0x80);
    dictionary.extend(bits("0000000001"));
    // Strip T 0 then 3 (6.4.6), first S 3, then S steps of 0 and OOB; one symbol's ID takes no bits.
    let count = 4000_u32;
    let mut coder = Encoder::new();
    let [mut strips, mut firsts, mut steps] = [[0_u8; 512]; 3];
    coder.integer(&mut strips, Some(0));
    coder.integer(&mut strips, Some(3));
    coder.integer(&mut firsts, Some(3));
    for _ in 1..count {
        coder.integer(&mut steps, Some(0));
    }
    coder.integer(&mut steps, None);
    // 8 x 8 at 0, 0, OR; arithmetic, top left reference corner; the count.
    let mut region = [[0, 0, 0, 8, 0, 0, 0, 8], [0; 8]].concat();
    region.extend([0, 0, 0x10]);
    for shift in [24_u32, 16, 8, 0] {
        region.push(u8::try_from(count.wrapping_shr(shift) & 0xFF).unwrap_or_default());
    }
    region.extend(coder.finish());
    if region.len() >= 125 {
        return Err(format!("region of {} bytes", region.len()).into());
    }
    let file = image_page(
        "/Width 8 /Height 8 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /JBIG2Decode",
        &jbig2(0, &[(0, &[], dictionary), (6, &[1], region)]),
    );
    let image = rendered_file(file)?;
    let found = [levels(&image, 43, [12, 43, 60]), levels(&image, 12, [43])];
    if found != [vec![Some(0xFF), Some(0), Some(0xFF)], vec![Some(0xFF)]] {
        return Err(format!("pixels {found:?}").into());
    }
    Ok(())
}

/// Symbol dictionaries the decoder refuses are malformed, whatever the limits (ITU-T T.88, 6.5).
///
/// Huffman coded with tables B.4, B.2 and B.1: more empty height classes than new symbols (6.5.5), more export runs
/// than twice the symbols and two (6.5.10) and a height class over 2^22 pixels wide (6.5.9).
///
/// # Errors
///
/// If one renders or fails otherwise.
#[test]
fn jbig2_dictionaries_the_decoder_refuses_are_malformed() -> Outcome {
    let cases = [
        // 65 classes of height 1 more ('0'), no widths (OOB '111111') and a stored bitmap ('00000') for 1 symbol.
        (1_u8, bits("011111100000").repeat(65)),
        // A symbol of 1 x 1, its bitmap padded and stored, then 65 runs of 0 ('00000').
        (
            1,
            bits(&format!("01011111100000{}", "0".repeat(10 + 5 * 65))),
        ),
        // 200 symbols of 65535 x 1: width 75 more ('111110') then 0 more ('0').
        (
            200,
            bits(&format!(
                "0111110{:032b}{}11111100000",
                65_460_u32,
                "0".repeat(199)
            )),
        ),
    ];
    for (fresh, code) in cases {
        let mut dictionary = vec![0, 1, 0, 0, 0, 0, 0, 0, 0, fresh];
        dictionary.extend(code);
        let file = image_page(
            "/Width 8 /Height 8 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /JBIG2Decode",
            &jbig2(1, &[(0, &[], dictionary)]),
        );
        let found = refused(file)?;
        if found != Some(ErrorCode::Malformed) {
            return Err(format!("{fresh} symbols: {found:?}").into());
        }
    }
    Ok(())
}

/// A symbol dictionary may have as many empty height classes as new symbols (ITU-T T.88, 6.5.5, 7.4.2).
///
/// Its export runs may be 0 up to twice the symbols and two of them (6.5.10): 66 symbols of 1 x 66 coded with tables
/// B.4, B.2 and B.1 after 65 empty classes, then 66 runs of 0 and one of 66, none exported, leave the 8 x 8 page
/// black, its pixels' default.
///
/// # Errors
///
/// If a call fails or the page is not black.
#[test]
fn jbig2_empty_height_classes_and_runs_decode() -> Outcome {
    // A class: its height 1 more ('0'), its widths ending OOB ('111111'), a stored bitmap ('00000').
    let mut dictionary = vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 66];
    dictionary.extend(bits("011111100000").repeat(65));
    dictionary.extend(bits(&format!("010{}11111100000", "0".repeat(65))));
    dictionary.extend([0; 9 * 66]);
    dictionary.extend(bits(&format!("{}1000110010", "00000".repeat(66))));
    let file = image_page(
        "/Width 8 /Height 8 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /JBIG2Decode",
        &jbig2(1, &[(0, &[], dictionary)]),
    );
    let found = levels(&rendered_file(file)?, 50, [50]);
    if found != [Some(0)] {
        return Err(format!("page {found:?}").into());
    }
    Ok(())
}

/// Symbols a dictionary exports hold only what they take (ITU-T T.88, 6.5.10, 7.4.2).
///
/// 8 of 2048 x 1024 to 1080, a height class each coded with tables B.4, B.2 and B.1 and MMR, all exported, fit a
/// decoded limit of 4.5 MB, and the 8 x 8 page stays black, its pixels' default.
///
/// # Errors
///
/// If a call fails or the page is not black.
#[test]
fn jbig2_exported_symbols_fit_a_tight_limit() -> Outcome {
    let mut dictionary = vec![0, 1, 0, 0, 0, 8, 0, 0, 0, 8];
    for class in 0..8_u8 {
        // Height 1024 ('11111', 76 + 948) or 8 more ('1110', 4 + 4); width 2048 ('111110', 75 + 1973) and OOB
        // ('111111'); MMR of `size` bytes ('10', 16 + its rest).
        let height = if class == 0 {
            format!("11111{:032b}", 948_u32)
        } else {
            "1110100".to_owned()
        };
        let size = 128_u8.saturating_add(class);
        let rest = size.saturating_sub(16);
        dictionary.extend(bits(&format!(
            "{height}111110{:032b}11111110{rest:08b}",
            1973_u32
        )));
        // Each 1 is V0, a white row (ITU-T T.6, 2.2.4).
        dictionary.extend(vec![0xFF; usize::from(size)]);
    }
    // Run 0, then 8 exported.
    dictionary.extend(bits("0000001000"));
    let file = image_page(
        "/Width 8 /Height 8 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /JBIG2Decode",
        &jbig2(1, &[(0, &[], dictionary)]),
    );
    let image = rendered_with(file, &RenderOptions::default(), Some(4_500_000))?;
    let found = levels(&image, 50, [50]);
    if found != [Some(0)] {
        return Err(format!("page {found:?}").into());
    }
    Ok(())
}

/// The JBIG2 data of a page of `size`, its pixels by default `default`, and `segments` (ITU-T T.88, 7.2, 7.4.8).
///
/// Each segment is a type, the numbers of those it refers to, at most 7, and data, of page 1; the page information is
/// number 0.
fn jbig2_of(size: [u32; 2], default: u8, segments: &[(u8, &[u8], Vec<u8>)]) -> Vec<u8> {
    // Width, height, two resolutions, flags (bit 2 the default) and striping.
    let information = [
        size.map(word).as_flattened(),
        &[0; 8],
        &[default.wrapping_shl(2), 0, 0],
    ]
    .concat();
    let page: (u8, &[u8], Vec<u8>) = (48, &[], information);
    let mut bytes = Vec::new();
    for (number, &(kind, referred, ref data)) in (0_u8..).zip(iter::once(&page).chain(segments)) {
        let length = u32::try_from(data.len()).unwrap_or(u32::MAX);
        let count = u8::try_from(referred.len())
            .unwrap_or_default()
            .wrapping_shl(5);
        bytes.extend([0, 0, 0, number, kind, count]);
        bytes.extend(referred);
        bytes.push(1);
        bytes.extend(word(length));
        bytes.extend(data);
    }
    bytes
}

/// Each symbol of a text region costs its own size, not the dictionary's largest: a scan renders with every symbol
/// where its text region places it (ITU-T T.88, 6.4.5), at 72 and 300 dpi.
///
/// 2,700 instances of 200 small symbols; the dictionary's one of 1700 x 1100 is not placed. Black pixels are the mask's
/// 0 samples, which it paints (ISO 32000-2:2020, 7.4.7, 8.9.6.2).
///
/// # Errors
///
/// If a call fails or a pixel is not as placed.
#[test]
fn jbig2_scan_with_one_large_symbol_renders() -> Outcome {
    let symbols = scan_symbols();
    let mut instances = Vec::new();
    for (number, symbol) in (0_i64..2700).zip((0..200).cycle().step_by(7)) {
        let [row, column] = [number.div_euclid(45), number.rem_euclid(45)];
        instances.push(Instance {
            symbol,
            x: column
                .wrapping_mul(54)
                .wrapping_add(row.wrapping_mul(7).wrapping_add(column).rem_euclid(10))
                .wrapping_add(25),
            y: row.wrapping_mul(56).wrapping_add(80),
        });
    }
    let file = scan_page(&symbols, &instances);
    let mut options = RenderOptions::default();
    options.resolution = Some(72);
    let screen = rendered_with(file.clone(), &options, None)?;
    options.resolution = Some(300);
    let print = rendered_with(file, &options, None)?;

    let mut page = scan_rules();
    for instance in &instances {
        let [left, top] = [usize::try_from(instance.x)?, usize::try_from(instance.y)?];
        let symbol = symbols.get(instance.symbol).ok_or("no such symbol")?;
        for (row, line) in page.iter_mut().skip(top).zip(symbol) {
            for (pixel, black) in row.iter_mut().skip(left).zip(line) {
                *pixel |= black;
            }
        }
        // The first pixels at 72 dpi, 25 / 6 wide, over a pixel within the symbol's solid top and right of it.
        let right = left.saturating_add(symbol.first().map_or(0, Vec::len));
        let [inside, outside, y] =
            [left, right, top].map(|edge| edge.saturating_add(1).saturating_mul(6).div_ceil(25));
        let found = levels(&screen, y, [inside, outside]);
        if found != [Some(0), Some(0xFF)] {
            return Err(format!("72 dpi, symbol at {left}, {top}: {found:?}").into());
        }
    }
    if [print.width, print.height] != [2480, 3508] {
        return Err(format!("300 dpi: {} x {}", print.width, print.height).into());
    }
    for (y, row) in page.iter().enumerate() {
        let found = levels(&print, y, 0..2480);
        let wanted = row.iter().map(|black| Some(if *black { 0 } else { 0xFF }));
        if let Some(x) = found
            .into_iter()
            .zip(wanted)
            .position(|(have, want)| have != want)
        {
            return Err(format!("300 dpi: pixel {x}, {y}").into());
        }
    }
    Ok(())
}

/// Patterns of a pattern dictionary hold only what they take (ITU-T T.88, 6.7.5, 7.4.4).
///
/// 2047 of 32 x 32, MMR coded, fit a decoded limit of 4 MB, and the 8 x 8 page stays black, its pixels' default.
///
/// # Errors
///
/// If a call fails or the page is not black.
#[test]
fn jbig2_small_patterns_fit_a_tight_limit() -> Outcome {
    let file = image_page(
        "/Width 8 /Height 8 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /JBIG2Decode",
        &jbig2(1, &[(16, &[], vec![1, 32, 32, 0, 0, 7, 0xFE])]),
    );
    let image = rendered_with(file, &RenderOptions::default(), Some(4_000_000))?;
    let found = levels(&image, 50, [50]);
    if found != [Some(0)] {
        return Err(format!("page {found:?}").into());
    }
    Ok(())
}

/// A text region of more symbol pixels than an image may cost is refused (ITU-T T.88, 6.4.5): 20,000 instances, each
/// of 1700 x 1100.
///
/// # Errors
///
/// If opening fails or rendering does not fail `LimitExceeded`.
#[test]
fn jbig2_text_region_of_large_symbols_is_refused() -> Outcome {
    let mut instances = Vec::new();
    for number in 0_i64..20_000 {
        instances.push(Instance {
            symbol: 200,
            x: number.rem_euclid(100).wrapping_mul(7),
            y: number.div_euclid(100).wrapping_mul(12),
        });
    }
    let found = refused(scan_page(&scan_symbols(), &instances))?;
    if found != Some(ErrorCode::LimitExceeded) {
        return Err(format!("code {found:?}").into());
    }
    Ok(())
}

/// Arithmetic coded patterns may be 128 pixels wide, their first adaptive pixel 128 to the left (ITU-T T.88, 6.7.5).
///
/// A pattern dictionary of one such pattern (7.4.4.1.4) leaves an 8 x 8 page whose pixels are by default black.
///
/// # Errors
///
/// If a call fails or the page is not black.
#[test]
fn jbig2_wide_arithmetic_patterns_decode() -> Outcome {
    let file = image_page(
        "/Width 8 /Height 8 /ColorSpace /DeviceGray /BitsPerComponent 1 /Filter /JBIG2Decode",
        &jbig2(1, &[(16, &[], vec![0, 128, 1, 0, 0, 0, 0])]),
    );
    let found = levels(&rendered_file(file)?, 50, [50]);
    if found != [Some(0)] {
        return Err(format!("page {found:?}").into());
    }
    Ok(())
}

/// A JP2 box of `kind` around `body` (ITU-T T.800, I.4).
fn jp2_box(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(body.len().saturating_add(8)).unwrap_or(u32::MAX);
    let mut bytes = Vec::new();
    for shift in [24_u32, 16, 8, 0] {
        bytes.push(u8::try_from(length.wrapping_shr(shift) & 0xFF).unwrap_or_default());
    }
    bytes.extend(kind);
    bytes.extend(body);
    bytes
}

/// A colour key masks the samples themselves (ISO 32000-2:2020, 8.9.6.4), not the means of a lower resolution.
///
/// Drawn at 16 x 16, keying the grey 28 hides that whole quarter, and the others keep their grey.
///
/// # Errors
///
/// If a call fails or a row differs from the keyed quarters.
#[test]
fn jpx_colour_key_masks_whole_resolution_samples() -> Outcome {
    let entries = "/ColorSpace /DeviceGray /BitsPerComponent 8 /Mask [40 40]";
    let mut options = RenderOptions::default();
    options.fit = Some(16);
    let image = rendered_with(
        filled_page(entries, &quarters_codestream()?),
        &options,
        None,
    )?;
    let [_, right, lower_left, lower_right] = QUARTERS;
    for y in 0..16 {
        let row = levels(&image, y, 0..16);
        let [keyed, other] = if y < 8 {
            [0xFF, right]
        } else {
            [lower_left, lower_right]
        };
        let mut wanted = vec![Some(keyed); 8];
        wanted.extend([Some(other); 8]);
        if row != wanted {
            return Err(format!("row {y}: {row:?}").into());
        }
    }
    Ok(())
}

/// PLM only carries information that a decoder may ignore (ITU-T T.800, A.7.2): a codestream with two PLM segments in
/// its main header renders as it does without them, its quarters grey 28, 80, C8 and FF.
///
/// # Errors
///
/// If a call fails, the main header is not found, or the renders with and without PLM differ or lack the quarters.
#[test]
fn jpx_packet_lengths_in_the_main_header_are_ignored() -> Outcome {
    let codestream = quarters_codestream()?;
    let plain = codestream.as_slice();
    // The ends of the main header's segments after SOC, up to SOT (A.4).
    let mut ends = Vec::new();
    let mut at = 2_usize;
    while let Some(&[0xFF, code, high, low]) = plain.get(at..).and_then(<[u8]>::first_chunk) {
        if code == 0x90 {
            break;
        }
        at = at
            .saturating_add(2)
            .saturating_add(usize::from(high).saturating_mul(256))
            .saturating_add(usize::from(low));
        ends.push(at);
    }
    let (Some(&siz), Some(&header)) = (ends.first(), ends.last()) else {
        return Err("no main header".into());
    };
    // Zplm 0 and 1, each one tile-part whose one packet is 5 bytes long (A.7.2).
    let lengths = [
        plain.get(..siz),
        Some(&[0xFF, 0x57, 0, 5, 0, 1, 5][..]),
        plain.get(siz..header),
        Some(&[0xFF, 0x57, 0, 5, 1, 1, 5][..]),
        plain.get(header..),
    ]
    .into_iter()
    .collect::<Option<Vec<_>>>()
    .ok_or("short codestream")?
    .concat();
    let grey = "/ColorSpace /DeviceGray /BitsPerComponent 8";
    let want = rendered_file(filled_page(grey, plain))?;
    let have = rendered_file(filled_page(grey, &lengths))?;
    if quarters(&want) != QUARTERS.map(|level| [level; 3]) || have.samples != want.samples {
        return Err(format!(
            "quarters {:?} with PLM, {:?} without",
            quarters(&have),
            quarters(&want)
        )
        .into());
    }
    Ok(())
}

/// A palette without a component mapping makes each of its columns a channel indexed by component 0 (ITU-T T.800,
/// I.5.3.4, I.5.3.5): index v of an sRGB image (I.5.3.3) is the colour v, 255 - v, v >> 1.
///
/// # Errors
///
/// If a call fails or a quarter is not its palette colour.
#[test]
fn jpx_palette_columns_are_channels() -> Outcome {
    let mut palette = vec![1, 0, 3, 7, 7, 7];
    for index in 0..=255_u8 {
        palette.extend([index, 255 - index, index >> 1_u32]);
    }
    let header = [
        jp2_box(*b"colr", &[1, 0, 0, 0, 0, 0, 16]),
        jp2_box(*b"pclr", &palette),
    ]
    .concat();
    let file = [
        jp2_box(*b"jp2h", &header),
        jp2_box(*b"jp2c", &quarters_codestream()?),
    ]
    .concat();
    let found = quarters(&rendered_file(filled_page("", &file))?);
    if found != QUARTERS.map(|index| [index, 255 - index, index >> 1_u32]) {
        return Err(format!("quarters {found:?}").into());
    }
    Ok(())
}

/// The grey level of each pixel of row `y` at the columns `x`.
fn levels(image: &Image, y: usize, x: impl IntoIterator<Item = usize>) -> Vec<Option<u8>> {
    x.into_iter()
        .map(|column| image.pixel(column, y)?.first().copied())
        .collect()
}

/// The colour of each quarter of a render of 100 x 100 pixels.
fn quarters(image: &Image) -> [[u8; 3]; 4] {
    [(25, 25), (75, 25), (25, 75), (75, 75)].map(|(x, y)| {
        let pixel = image.pixel(x, y).unwrap_or_default();
        [0, 1, 2].map(|channel| pixel.get(channel).copied().unwrap_or_default())
    })
}

/// The codestream of a 32 x 32 grey image in quarters of [`QUARTERS`], from the corpus.
///
/// # Errors
///
/// When the corpus file cannot be read or holds no codestream.
fn quarters_codestream() -> Result<Vec<u8>, Box<dyn Error>> {
    let corpus = fs::read(format!(
        "{}/../tests/corpus/render/image-filter-jpx.pdf",
        env!("CARGO_MANIFEST_DIR")
    ))?;
    let start = corpus
        .windows(4)
        .position(|window| window == [0xFF, 0x4F, 0xFF, 0x51])
        .ok_or("no codestream")?;
    let tail = corpus.get(start..).ok_or("no codestream")?;
    let end = tail
        .windows(10)
        .position(|window| window == b"\nendstream")
        .ok_or("no end")?;
    Ok(tail.get(..end).ok_or("no codestream")?.to_vec())
}

/// The code of the error that rendering the first page of `file` under strict fails with, if it does.
///
/// # Errors
///
/// When opening `file` fails.
fn refused(file: Vec<u8>) -> Result<Option<ErrorCode>, Box<dyn Error>> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    let mut options = OpenOptions::default();
    options.strict = true;
    let document = Document::open(&Source::from_bytes(&source)?, None, &options)?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let rendered = document
        .page(&PageOptions::default())
        .and_then(|page| page.render(&sink, None, &RenderOptions::default()));
    Ok(rendered.err().map(|error| error.code()))
}

/// `jpeg` drawn over a page of its size, rendered to PNG at 72 dpi.
///
/// # Errors
///
/// When a call fails or the render is JPEG, not PNG.
fn rendered(jpeg: Vec<u8>, [width, height]: [u8; 2]) -> Result<Image, Box<dyn Error>> {
    let document = Document::create(None, &CreateOptions::default())?;
    let mut sheet = InsertBlankPageOptions::default();
    sheet.width = Some(f64::from(width));
    sheet.height = Some(f64::from(height));
    let blank = document.insert_blank_page(&sheet)?;
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(jpeg);
    let mut draw = DrawImageOptions::default();
    draw.width = sheet.width;
    draw.height = sheet.height;
    blank.draw_image(&Source::from_bytes(&source)?, None, None, &draw)?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    blank.render(&sink, None, &RenderOptions::default())?;
    let image = Image::read(&sink.take_bytes()?)?;
    if image.jpeg {
        return Err("rendered as JPEG, not PNG".into());
    }
    Ok(image)
}

/// The first page of `file`, rendered to PNG at 72 dpi.
///
/// # Errors
///
/// When opening, rendering or decoding `file` fails.
fn rendered_file(file: Vec<u8>) -> Result<Image, Box<dyn Error>> {
    rendered_with(file, &RenderOptions::default(), None)
}

/// The first page of `file`, opened under a decoded limit of `decoded` bytes, if given, rendered to PNG with `render`.
///
/// # Errors
///
/// When opening, rendering or decoding `file` fails.
fn rendered_with(
    file: Vec<u8>,
    render: &RenderOptions,
    decoded: Option<u64>,
) -> Result<Image, Box<dyn Error>> {
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = decoded;
    let policy = ResourcePolicy::new(&limits)?;
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(file);
    let document = Document::open(
        &Source::from_bytes(&options)?,
        Some(&policy),
        &OpenOptions::default(),
    )?;
    let page = document.page(&PageOptions::default())?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    page.render(&sink, None, render)?;
    Ok(Image::read(&sink.take_bytes()?)?)
}

/// A one-component scan header of `band` and `approximation`, then its data (B.2.3).
fn scan(band: [u8; 2], approximation: u8, data: &[u8]) -> Vec<u8> {
    let [start, end] = band;
    let mut bytes = segment(0xDA, &[1, 1, 0, start, end, approximation]);
    bytes.extend(data);
    bytes
}

/// An A4 page that a scan fills: a 2480 x 3508 JBIG2 mask of [`scan_rules`] in a generic region, a dictionary of
/// `symbols` and a text region of `instances`, those of a row together, left to right or not.
///
/// Arithmetic coded, template 0.
fn scan_page(symbols: &[Bitmap], instances: &[Instance]) -> Vec<u8> {
    // The adaptive pixels' nominal places (ITU-T T.88, 6.2.5.3).
    let adaptive = [3, 0xFF, 0xFD, 0xFF, 2, 0xFE, 0xFE, 0xFE];
    // The whole page, OR (7.4.1).
    let whole = [[2480, 3508].map(word).as_flattened(), &[0; 9]].concat();

    // 7.4.6.
    let mut coder = Encoder::new();
    coder.bitmap(&mut vec![0; 0x1_0000], &scan_rules());
    let generic = [&*whole, &[0], &adaptive, &coder.finish()].concat();

    // 7.4.2: no flags, the symbols exported and the new ones; then 6.5.5, a class for each height.
    let count = word(u32::try_from(symbols.len()).unwrap_or_default());
    coder = Encoder::new();
    let mut pixels = vec![0; 0x1_0000];
    let [mut heights, mut widths, mut exports] = [[0; 512]; 3];
    let mut height = 0;
    for class in symbols.chunk_by(|one, next| one.len() == next.len()) {
        let tall = class.first().map_or(0, |symbol| extent(symbol));
        coder.integer(&mut heights, Some(tall.wrapping_sub(height)));
        height = tall;
        let mut width = 0;
        for symbol in class {
            let wide = symbol.first().map_or(0, |row| extent(row));
            coder.integer(&mut widths, Some(wide.wrapping_sub(width)));
            width = wide;
            coder.bitmap(&mut pixels, symbol);
        }
        coder.integer(&mut widths, None);
    }
    // None not exported, then all exported (6.5.10).
    coder.integer(&mut exports, Some(0));
    coder.integer(&mut exports, Some(extent(symbols)));
    let dictionary = [&[0, 0][..], &adaptive, &count, &count, &coder.finish()].concat();

    // 7.4.3: top left reference corner, OR, strips of 1; then 6.4.5, its first strip's T from 0.
    coder = Encoder::new();
    let [mut strips, mut firsts, mut steps] = [[0; 512]; 3];
    let mut ids = [0; 256];
    coder.integer(&mut strips, Some(0));
    let [mut strip, mut first] = [0; 2];
    for row in instances.chunk_by(|one, next| one.y == next.y) {
        let mut last = None;
        for instance in row {
            if let Some(edge) = last {
                coder.integer(&mut steps, Some(instance.x.wrapping_sub(edge)));
            } else {
                coder.integer(&mut strips, Some(instance.y.wrapping_sub(strip)));
                coder.integer(&mut firsts, Some(instance.x.wrapping_sub(first)));
                strip = instance.y;
                first = instance.x;
            }
            coder.symbol(&mut ids, instance.symbol);
            let line = symbols
                .get(instance.symbol)
                .and_then(|symbol| symbol.first());
            let wide = line.map_or(0, |top| extent(top));
            last = Some(instance.x.wrapping_add(wide).wrapping_sub(1));
        }
        coder.integer(&mut steps, None);
    }
    let placed = word(u32::try_from(instances.len()).unwrap_or_default());
    let text = [&*whole, &[0, 0x10], &placed, &coder.finish()].concat();

    image_page_of(
        ["595.2", "841.92"],
        "/Width 2480 /Height 3508 /ImageMask true /BitsPerComponent 1 /Filter /JBIG2Decode",
        &jbig2_of(
            [2480, 3508],
            0,
            &[(38, &[], generic), (0, &[], dictionary), (6, &[2], text)],
        ),
    )
}

/// A 2480 x 3508 page of a rule above its text and one below.
fn scan_rules() -> Bitmap {
    (0_u32..3508)
        .map(|y| {
            let ruled = matches!(y, 20..32 | 3440..3452);
            (0_u32..2480)
                .map(|x| ruled && (100..2380).contains(&x))
                .collect()
        })
        .collect()
}

/// 200 symbols of 20 to 26 x 24, no two alike, and a black one of 1700 x 1100.
///
/// The top half of a small one is solid; below, its number in binary is two rows of four cells of 5 x 6.
fn scan_symbols() -> Vec<Bitmap> {
    let mut symbols = Vec::new();
    for number in 0_usize..200 {
        let width = number.rem_euclid(7).saturating_add(20);
        let mut symbol = vec![vec![true; width]; 12];
        for half in [number.wrapping_shr(4), number] {
            let cells = [8, 4, 2, 1].map(|bit| [half & bit != 0; 5]);
            let mut row = cells.as_flattened().to_vec();
            row.resize(width, false);
            symbol.extend(vec![row; 6]);
        }
        symbols.push(symbol);
    }
    symbols.push(vec![vec![true; 1700]; 1100]);
    symbols
}

/// A marker segment of under 254 bytes: `FF`, the marker, the length and the body (ITU-T T.81, B.1.1.4).
fn segment(marker: u8, body: &[u8]) -> Vec<u8> {
    let length = u8::try_from(body.len().saturating_add(2)).unwrap_or(u8::MAX);
    let mut bytes = vec![0xFF, marker, 0, length];
    bytes.extend(body);
    bytes
}

/// A Huffman table segment of class and number `kind`, with `counts` codes per length (B.2.4.2).
fn table(kind: u8, counts: &[u8], symbols: &[u8]) -> Vec<u8> {
    let mut body = vec![kind];
    body.extend(counts);
    body.resize(17, 0);
    body.extend(symbols);
    segment(0xC4, &body)
}

/// `value` in 4 bytes, the high one first.
fn word(value: u32) -> [u8; 4] {
    [24, 16, 8, 0].map(|shift| u8::try_from(value.wrapping_shr(shift) & 0xFF).unwrap_or_default())
}
