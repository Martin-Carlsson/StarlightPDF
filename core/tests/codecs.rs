//! Image codecs through the public API, on images built here.
#![cfg(feature = "rendering")]

extern crate alloc;

#[path = "conformance/decode.rs"]
mod decode;
#[path = "support/pdf.rs"]
pub mod pdf;

use alloc::sync::Arc;
use core::error::Error;
use std::fs;

use decode::Image;
use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{CreateOptions, Document, OpenOptions, PageOptions};
use starlightpdf::drawing::DrawImageOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;

/// The grey levels of the quarters of [`quarters_codestream`].
const QUARTERS: [u8; 4] = [0x28, 0x80, 0xC8, 0xFF];

/// What a test returns.
type Outcome = Result<(), Box<dyn Error>>;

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

/// A one-page PDF of 100 x 100 points that the JPX image of 32 x 32, `entries` and `data`, fills.
fn filled_page(entries: &str, data: &[u8]) -> Vec<u8> {
    let content = "100 0 0 100 0 0 cm /I Do";
    let image = format!(
        "<< /Type /XObject /Subtype /Image /Width 32 /Height 32 {entries} /Filter /JPXDecode /Length {} >>\nstream\n",
        data.len()
    );
    let objects: [Vec<u8>; 5] = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /XObject << /I 5 0 R >> >> \
          /Contents 4 0 R >>"
            .to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        [image.as_bytes(), data, b"\nendstream"].concat(),
    ];
    pdf::file("2.0", " \n", &objects)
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
    let image = rendered_with(filled_page(entries, &quarters_codestream()?), &options)?;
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
    rendered_with(file, &RenderOptions::default())
}

/// The first page of `file`, rendered to PNG with `render`.
///
/// # Errors
///
/// When opening, rendering or decoding `file` fails.
fn rendered_with(file: Vec<u8>, render: &RenderOptions) -> Result<Image, Box<dyn Error>> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(file);
    let document = Document::open(
        &Source::from_bytes(&options)?,
        None,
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
