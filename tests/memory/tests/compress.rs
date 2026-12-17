//! Steps and bytes of compressing a page's PNG.

extern crate alloc;

use alloc::sync::Arc;
use core::fmt::Write as _;

use starlightpdf::document::{Document, OpenOptions, Optimization, PageOptions, SaveOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;
use starlightpdf_memory::Made;
use starlightpdf_memory::pdf::{self, stream};

/// Counted at 248442d: the compressor steps and PNG bytes of [`text_page`], then of [`scan_page`].
const BASE: [(u64, usize); 2] = [(33_987_080, 982_636), (263_180_631, 3_608_566)];

/// The image's height: 792 pt at 200 dpi.
const HEIGHT: usize = 2200;

/// IHDR's width and height of 1700 x 2200, highest byte first (PNG, 11.2.2).
const SIZE: [u8; 8] = [0, 0, 0x06, 0xA4, 0, 0, 0x08, 0x98];

/// The image's width: 612 pt at 200 dpi.
const WIDTH: usize = 1700;

/// Words of [`text_page`].
const WORDS: &str = "the page of a document renders to pixels and each row is compressed before it is written \
                     with matches found earlier in its window Helvetica";

/// Xorshift (G. Marsaglia, 2003) from `seed`.
fn noise(seed: u32) -> impl FnMut() -> u32 {
    let mut state = seed;
    move || {
        state ^= state.wrapping_shl(13);
        state ^= state.wrapping_shr(17);
        state ^= state.wrapping_shl(5);
        state
    }
}

/// A file of one 612 x 792 pt page of `resources` and `content`, then `objects` from object 5.
fn page_file(resources: &str, content: &str, objects: Vec<Vec<u8>>) -> Vec<u8> {
    let mut all = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources {resources} /Contents 4 0 R >>"
        )
        .into_bytes(),
        stream("", content.as_bytes()),
    ];
    all.extend(objects);
    pdf::file("1.7", " \n", &all)
}

/// [`text_page`] and [`scan_page`].
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn pages() -> Made<[Vec<u8>; 2]> {
    Ok([text_page()?, scan_page()?])
}

/// Compressing each page's PNG takes at most two fifths of the compressor steps it took at 248442d (#221).
///
/// # Panics
///
/// If a page fails to render or passes the bound.
#[test]
fn png_compression_takes_two_fifths_of_the_steps() {
    let found = pages()
        .and_then(|files| {
            files
                .map(render)
                .into_iter()
                .map(|made| Ok(made?.1))
                .collect::<Made<Vec<_>>>()
        })
        .map_err(|error| error.to_string());
    assert!(
        found.as_ref().is_ok_and(|all| all
            .iter()
            .zip(BASE)
            .all(|(&steps, (base, _))| steps > 0
                && steps.saturating_mul(5) <= base.saturating_mul(2))),
        "{found:?} steps of {BASE:?}"
    );
}

/// PNG rows that join to the same bytes give the same IDAT data, whatever their width (#221).
///
/// # Panics
///
/// If a render fails, or the two IDAT data differ.
#[test]
fn png_data_does_not_depend_on_row_width() {
    let found = rows_png(333).and_then(|one| Ok(one == rows_png(233)?));
    assert_eq!(found.map_err(|error| error.to_string()), Ok(true));
}

/// Each page's PNG is at most a twentieth larger than at 248442d (#221).
///
/// # Panics
///
/// If a page fails to render or passes the bound.
#[test]
fn png_is_at_most_a_twentieth_larger() {
    let found = pages()
        .and_then(|files| {
            files
                .map(render)
                .into_iter()
                .map(|made| Ok(made?.0.len()))
                .collect::<Made<Vec<_>>>()
        })
        .map_err(|error| error.to_string());
    assert!(
        found.as_ref().is_ok_and(|all| all
            .iter()
            .zip(BASE)
            .all(|(&length, (_, base))| length.saturating_mul(20) <= base.saturating_mul(21))),
        "{found:?} bytes of {BASE:?}"
    );
}

/// The PNG of `file`'s page at 200 dpi and the compressor steps it took.
///
/// # Errors
///
/// Where opening or rendering fails, or the PNG is not 1700 x 2200.
fn render(file: Vec<u8>) -> Made<(Vec<u8>, u64)> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    let document = Document::open(&Source::from_bytes(&source)?, None, &OpenOptions::default())?;
    let page = document.page(&PageOptions::default())?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let mut options = RenderOptions::default();
    options.resolution = Some(200);
    let start = starlightpdf::compress_steps();
    page.render(&sink, None, &options)?;
    let steps = starlightpdf::compress_steps().saturating_sub(start);
    let png = sink.take_bytes()?;
    // After the signature, IHDR's length and type (PNG, 5.2, 11.2.2).
    if png.get(16..24) != Some(SIZE.as_slice()) {
        return Err("not 1700 x 2200".into());
    }
    Ok((png, steps))
}

/// The IDAT data of a page `width` px wide of one `DeviceRGB` image filling it at 72 dpi.
///
/// The rows, Up-filtered, each after its filter byte 2, join to 210,000 bytes: 2 at each multiple of 1,000 or 700,
/// else [`WORDS`] (PNG, 9.2, 11.2.4; ISO 32000-2:2020, 8.9.5).
///
/// # Errors
///
/// Where opening or rendering fails, or the PNG's chunks are malformed.
fn rows_png(width: usize) -> Made<Vec<u8>> {
    let words = WORDS.split_whitespace().collect::<Vec<_>>();
    let mut next = noise(0x6A09_E667);
    let mut joined = Vec::with_capacity(210_000);
    while joined.len() < 210_000 {
        let index = usize::try_from(next().wrapping_shr(16))?
            .checked_rem(words.len())
            .ok_or("words")?;
        for &byte in words
            .get(index)
            .ok_or("a word")?
            .as_bytes()
            .iter()
            .chain(b" ")
        {
            let at = joined.len();
            let start = at.checked_rem(1000) == Some(0) || at.checked_rem(700) == Some(0);
            joined.push(if start { 2 } else { byte });
        }
    }
    joined.truncate(210_000);
    let row = width.saturating_mul(3);
    let mut image = Vec::with_capacity(joined.len());
    let mut above = vec![0_u8; row];
    for filtered in joined.chunks(row.saturating_add(1)) {
        for (sample, &difference) in above.iter_mut().zip(filtered.get(1..).unwrap_or_default()) {
            *sample = sample.wrapping_add(difference);
        }
        image.extend_from_slice(&above);
    }
    let height = image.len().checked_div(row).ok_or("a row")?;
    let entries = format!(
        "/Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceRGB /BitsPerComponent 8"
    );
    let file = pdf::file(
        "1.7",
        " \n",
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Resources << /XObject << /Rows 5 0 R >> >> /Contents 4 0 R >>"
            )
            .into_bytes(),
            stream("", format!("q {width} 0 0 {height} 0 0 cm /Rows Do Q").as_bytes()),
            stream(&entries, &image),
        ],
    );
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    let document = Document::open(&Source::from_bytes(&source)?, None, &OpenOptions::default())?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    document
        .page(&PageOptions::default())?
        .render(&sink, None, &RenderOptions::default())?;
    let png = sink.take_bytes()?;
    // After the signature, chunks of a length, a type, data and a CRC (PNG, 5.3).
    let mut rest = png.get(8..).ok_or("a signature")?;
    let mut data = Vec::new();
    while let Some((head, after)) = rest.split_first_chunk::<8>() {
        let length = head.iter().take(4).fold(0_usize, |sum, &byte| {
            sum.wrapping_shl(8) | usize::from(byte)
        });
        if head.get(4..) == Some(b"IDAT".as_slice()) {
            data.extend_from_slice(after.get(..length).ok_or("IDAT data")?);
        }
        rest = after.get(length.saturating_add(4)..).ok_or("a chunk")?;
    }
    Ok(data)
}

/// Each page rendered twice, and a file of a stream the save compresses saved twice, gives the same bytes (#221).
///
/// # Panics
///
/// If a render or save fails, the save compresses nothing, or two outputs differ.
#[test]
fn same_input_gives_the_same_bytes() {
    let renders = pages()
        .and_then(|files| {
            files
                .into_iter()
                .map(|file| Ok(render(file.clone())?.0 == render(file)?.0))
                .collect::<Made<Vec<_>>>()
        })
        .map_err(|error| error.to_string());
    assert_eq!(renders, Ok(vec![true, true]), "renders the same");
    let start = starlightpdf::compress_steps();
    let saves = text_page()
        .and_then(|file| Ok(save(file.clone())? == save(file)?))
        .map_err(|error| error.to_string());
    let steps = starlightpdf::compress_steps().saturating_sub(start);
    assert_eq!(saves, Ok(true), "saves the same");
    assert!(steps > 0, "nothing compressed");
}

/// `file` saved with its streams compressed.
///
/// # Errors
///
/// Where opening or saving fails.
fn save(file: Vec<u8>) -> Made<Vec<u8>> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    let document = Document::open(&Source::from_bytes(&source)?, None, &OpenOptions::default())?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let mut options = SaveOptions::default();
    options.optimizations = vec![Optimization::CompressStreams];
    drop(document.save(&sink, None, &options)?);
    Ok(sink.take_bytes()?)
}

/// A page of one [`WIDTH`] x [`HEIGHT`] 8-bit `DeviceGray` image, as a scan: noisy paper, rows of ink strokes as words
/// and two rules (ISO 32000-2:2020, 8.9.5).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn scan_page() -> Made<Vec<u8>> {
    let mut next = noise(0x2545_F491);
    // Each row of words, 20 px high every 44 px: where each word starts and ends.
    let mut rows = Vec::new();
    for _ in (200..HEIGHT.saturating_sub(200)).step_by(44) {
        let mut words = Vec::new();
        let mut at = 160_usize;
        while at < WIDTH.saturating_sub(200) {
            let end =
                at.saturating_add(usize::try_from(next().wrapping_shr(26))?.saturating_add(12));
            words.push((at, end));
            at = end.saturating_add(14);
        }
        rows.push(words);
    }
    let mut image = Vec::with_capacity(WIDTH.saturating_mul(HEIGHT));
    for y in 0..HEIGHT {
        let row = y
            .checked_sub(200)
            .and_then(|from| from.checked_div(44).zip(from.checked_rem(44)))
            .filter(|&(_, line)| line < 20)
            .and_then(|(index, line)| Some((rows.get(index)?, line)));
        let rule = matches!(y, 150..=152 | 2050..=2052);
        for x in 0..WIDTH {
            // Stems every 7 px, and bars across each word's middle and foot.
            let ink = (rule && (160..1540).contains(&x))
                || row.is_some_and(|(words, line)| {
                    words.iter().any(|&(start, end)| {
                        (start..end).contains(&x)
                            && (x.checked_rem(7).is_some_and(|stem| stem < 2)
                                || matches!(line, 8 | 9 | 18 | 19))
                    })
                });
            let tone = if ink { 40_u8 } else { 228 };
            image.push(tone.saturating_add(u8::try_from(next().wrapping_shr(28))?));
        }
    }
    let image_entries = format!(
        "/Type /XObject /Subtype /Image /Width {WIDTH} /Height {HEIGHT} /ColorSpace /DeviceGray /BitsPerComponent 8"
    );
    Ok(page_file(
        "<< /XObject << /Scan 5 0 R >> >>",
        "q 612 0 0 792 0 0 cm /Scan Do Q",
        vec![stream(&image_entries, &image)],
    ))
}

/// A page of 50 lines of 11 pt Helvetica in 72 pt margins, each of varied [`WORDS`] (ISO 32000-2:2020, 9.6.2.2).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn text_page() -> Made<Vec<u8>> {
    let words = WORDS.split_whitespace().collect::<Vec<_>>();
    let mut next = noise(0x9E37_79B9);
    let mut content = String::from("BT /Body 11 Tf 13 TL 72 720 Td");
    for _ in 0_u8..50 {
        let mut line = String::new();
        while line.len() < 84 {
            let index = usize::try_from(next().wrapping_shr(16))?
                .checked_rem(words.len())
                .ok_or("words")?;
            line.push_str(words.get(index).ok_or("a word")?);
            line.push(' ');
        }
        write!(content, " ({}) Tj T*", line.trim_end())?;
    }
    content.push_str(" ET");
    Ok(page_file(
        "<< /Font << /Body 5 0 R >> >>",
        &content,
        vec![b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec()],
    ))
}
