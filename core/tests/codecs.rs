//! Image codecs through the public API, on images built here.
#![cfg(feature = "rendering")]

extern crate alloc;

#[path = "conformance/decode.rs"]
mod decode;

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

/// What a test returns.
type Outcome = Result<(), Box<dyn Error>>;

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

/// A one-component scan header of `band` and `approximation`, then its data (B.2.3).
fn scan(band: [u8; 2], approximation: u8, data: &[u8]) -> Vec<u8> {
    let [start, end] = band;
    let mut bytes = segment(0xDA, &[1, 1, 0, start, end, approximation]);
    bytes.extend(data);
    bytes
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

/// `jpeg` drawn over a page of its size, rendered to PNG at 72 dpi.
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

/// A one-page PDF of 100 x 100 points that the grey image of `width` x `height`, `filter` and `data`, fills.
fn filled_page(filter: &str, [width, height]: [u32; 2], data: &[u8]) -> Vec<u8> {
    let content = "100 0 0 100 0 0 cm /I Do";
    let image = format!(
        "<< /Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceGray /BitsPerComponent \
         8 /Filter /{filter} /Length {} >>\nstream\n",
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
    let mut file = b"%PDF-2.0\n".to_vec();
    let mut offsets = Vec::new();
    for (number, body) in (1_u8..).zip(&objects) {
        offsets.push(file.len());
        file.extend(format!("{number} 0 obj\n").bytes());
        file.extend(body);
        file.extend(b"\nendobj\n");
    }
    let xref = file.len();
    file.extend(b"xref\n0 6\n0000000000 65535 f \n");
    for offset in offsets {
        file.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    file.extend(format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").bytes());
    file
}

/// The first page of `file`, rendered to PNG at 72 dpi.
fn rendered_file(file: Vec<u8>) -> Result<Image, Box<dyn Error>> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(file);
    let document = Document::open(
        &Source::from_bytes(&options)?,
        None,
        &OpenOptions::default(),
    )?;
    let page = document.page(&PageOptions::default())?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    page.render(&sink, None, &RenderOptions::default())?;
    Ok(Image::read(&sink.take_bytes()?)?)
}

/// The grey level of each pixel of row `y` at the columns `x`.
fn levels(image: &Image, y: usize, x: impl IntoIterator<Item = usize>) -> Vec<Option<u8>> {
    x.into_iter()
        .map(|column| image.pixel(column, y)?.first().copied())
        .collect()
}

/// A progressive scan that fails at an MCU row takes the later refinements of its band with it from that row on,
/// as their bits follow its coefficients (ITU-T T.81, G.1.2.3): below the damage only DC is left, here 0, grey 128.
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

/// PLM only carries information that a decoder may ignore (ITU-T T.800, A.7.2): a codestream with two PLM segments in
/// its main header renders as it does without them, its quarters grey 28, 80, C8 and FF.
#[test]
fn jpx_packet_lengths_in_the_main_header_are_ignored() -> Outcome {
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
    let plain = tail.get(..end).ok_or("no codestream")?;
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
    let want = rendered_file(filled_page("JPXDecode", [32, 32], plain))?;
    let have = rendered_file(filled_page("JPXDecode", [32, 32], &lengths))?;
    let quarters = |image: &Image| {
        [(25, 25), (75, 25), (25, 75), (75, 75)].map(|(x, y)| levels(image, y, [x]))
    };
    let grey = [0x28, 0x80, 0xC8, 0xFF].map(|level| vec![Some(level)]);
    if quarters(&want) != grey || have.samples != want.samples {
        return Err(format!(
            "quarters {:?} with PLM, {:?} without",
            quarters(&have),
            quarters(&want)
        )
        .into());
    }
    Ok(())
}
