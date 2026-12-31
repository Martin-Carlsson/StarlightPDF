//! Peak allocation and work of opening and rendering ordinary pages (#448).

extern crate alloc;

use alloc::sync::Arc;
use core::fmt::Write as _;

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::rendering::RenderOptions;
use starlightpdf_memory::pdf::{self, stream};
use starlightpdf_memory::{Made, dropped, peak, zlib_repeated};

/// The text, repeated from line to line.
const TEXT: &str = "The quick brown fox jumps over the lazy dog. ";

/// A baseline JPEG of 3000 x 3000 grey pixels, all 128: two zero bits a block (ITU-T T.81, B.2).
fn grey_jpeg() -> Vec<u8> {
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0];
    jpeg.extend_from_slice(&[1; 64]);
    jpeg.extend_from_slice(&[0xFF, 0xC0, 0, 11, 8, 0x0B, 0xB8, 0x0B, 0xB8, 1, 1, 0x11, 0]);
    jpeg.extend_from_slice(&[0xFF, 0xC4, 0, 38]);
    for class in [0x00, 0x10] {
        // One symbol, 0, of one bit.
        jpeg.extend_from_slice(&[class, 1]);
        jpeg.extend_from_slice(&[0; 16]);
    }
    jpeg.extend_from_slice(&[0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 63, 0]);
    // 140,625 blocks.
    jpeg.resize(jpeg.len().saturating_add(35_157), 0);
    jpeg.extend_from_slice(&[0xFF, 0xD9]);
    jpeg
}

/// The image page at 72 and at 150 pixels an inch peaks and works within the limits.
///
/// # Panics
///
/// If a render fails or passes a limit.
#[test]
fn image_page() {
    let upright = "600 0 0 600 0 0";
    within(
        [
            (picture(upright), 72, 75_000_000),
            (picture(upright), 150, 110_000_000),
        ],
        1_750_000,
    );
}

/// A file of one page of `media` points, its `kind` of resource `R` being `resource`, showing `content`.
fn page_file(media: &str, kind: &str, resource: Vec<u8>, content: &str) -> Vec<u8> {
    pdf::file(
        "1.7",
        " \n",
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {media}] /Resources << /{kind} << /R 5 0 R >> >> /Contents 4 0 R >>"
            )
            .into_bytes(),
            stream("", content.as_bytes()),
            resource,
        ],
    )
}

/// A 600 x 600 pt page of one 3000 x 3000 `DeviceRGB` image under `matrix` (ISO 32000-2:2020, 8.9.5).
///
/// # Errors
///
/// As [`zlib_repeated`].
fn picture(matrix: &str) -> Made<Vec<u8>> {
    // 6 + 7 x 3,857,142 bytes are 3000 x 3000 x 3.
    let data = zlib_repeated(
        &[1, 2, 3, 4, 5, 6],
        [10, 60, 200, 90, 250, 30, 140],
        3_857_142,
    )?;
    let entries = "/Type /XObject /Subtype /Image /Width 3000 /Height 3000 /ColorSpace /DeviceRGB \
                   /BitsPerComponent 8 /Filter /FlateDecode";
    Ok(page_file(
        "600 600",
        "XObject",
        stream(entries, &data),
        &format!("q {matrix} cm /R Do Q"),
    ))
}

/// The most bytes held while opening `file` and rendering its page at `resolution`, and the work of both.
///
/// # Errors
///
/// Where opening or rendering fails.
fn render(file: Vec<u8>, resolution: u32) -> Made<(usize, u64)> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    let start = starlightpdf::work_spent();
    let (result, top) = peak(|| -> Made<()> {
        let document =
            Document::open(&Source::from_bytes(&source)?, None, &OpenOptions::default())?;
        let mut options = RenderOptions::default();
        options.resolution = Some(resolution);
        document
            .page(&PageOptions::default())?
            .render(&dropped()?, None, &options)?;
        Ok(())
    });
    result?;
    Ok((top, starlightpdf::work_spent().saturating_sub(start)))
}

/// The page of one 3000 x 3000 image of `entries` and `data`, upright.
fn scan(entries: &str, data: &[u8]) -> Vec<u8> {
    let all = format!(
        "/Type /XObject /Subtype /Image /Width 3000 /Height 3000 /BitsPerComponent 8 {entries}"
    );
    page_file(
        "600 600",
        "XObject",
        stream(&all, data),
        "q 600 0 0 600 0 0 cm /R Do Q",
    )
}

/// The image page as scans are coded, in calibrated colour and as a grey JPEG, at 150 pixels an inch peaks and works
/// within the limits.
///
/// # Panics
///
/// If a render fails or passes a limit.
#[test]
fn scanned_image_pages() {
    let colour = zlib_repeated(&[1, 2, 3, 4, 5, 6], [10, 60, 200, 90, 250, 30, 140], 3_857_142)
        .map(|data| {
            let entries = "/ColorSpace [/CalRGB << /WhitePoint [0.9505 1 1.089] /Gamma [2.2 2.2 2.2] >>] \
                           /Filter /FlateDecode";
            scan(entries, &data)
        });
    let grey = "/ColorSpace /DeviceGray /Filter /DCTDecode";
    within(
        [
            (colour, 150, 180_000_000),
            (Ok(scan(grey, &grey_jpeg())), 150, 60_000_000),
        ],
        1_750_000,
    );
}

/// A 612 x 792 pt page of `lines` lines, `apart` points apart, of 68 characters of [`TEXT`] in 10 pt Helvetica, not
/// embedded (ISO 32000-2:2020, 9.6.2.2).
///
/// # Errors
///
/// Never in practice: if formatting fails.
fn text(lines: usize, apart: &str) -> Made<Vec<u8>> {
    let mut characters = TEXT.chars().cycle();
    let mut content = String::new();
    for _ in 0..lines {
        let line = characters.by_ref().take(68).collect::<String>();
        writeln!(
            content,
            "BT /R 10 Tf 72 750 Td ({line}) Tj ET 1 0 0 1 0 -{apart} cm"
        )?;
    }
    Ok(page_file(
        "612 792",
        "Font",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        &content,
    ))
}

/// The text page with 1,500 lines, 0.5 points apart, renders under the default limits within the work limit.
///
/// # Panics
///
/// If the render fails or passes the limit.
#[test]
fn text_page_of_1500_lines() {
    within([(text(1500, "0.5"), 300, 950_000_000)], usize::MAX);
}

/// The text page at 150 and at 300 pixels an inch peaks within the limit.
///
/// # Panics
///
/// If a render fails or passes the limit.
#[test]
fn text_page_peak() {
    within(
        [
            (text(60, "12"), 150, u64::MAX),
            (text(60, "12"), 300, u64::MAX),
        ],
        1_750_000,
    );
}

/// The text page at 150 and at 300 pixels an inch works within the limits.
///
/// # Panics
///
/// If a render fails or passes a limit.
#[test]
fn text_page_work() {
    within(
        [
            (text(60, "12"), 150, 36_000_000),
            (text(60, "12"), 300, 120_000_000),
        ],
        usize::MAX,
    );
}

/// The image page with its image turned a quarter, then upside down, peaks and works within the limits.
///
/// # Panics
///
/// If a render fails or passes a limit.
#[test]
fn turned_image_page() {
    within(
        [
            (picture("0 600 -600 0 600 0"), 150, 240_000_000),
            (picture("-600 0 0 -600 600 600"), 150, 170_000_000),
        ],
        5_800_000,
    );
}

/// Fails unless each page renders at its resolution, spending at most its work and holding at most `bytes`.
///
/// # Panics
///
/// If a page fails to render or passes a limit.
fn within<const N: usize>(pages: [(Made<Vec<u8>>, u32, u64); N], bytes: usize) {
    let limits = pages.each_ref().map(|&(_, _, units)| (bytes, units));
    let found = pages.map(|(file, resolution, _)| {
        file.and_then(|made| render(made, resolution))
            .map_err(|error| error.to_string())
    });
    assert!(
        found.iter().zip(limits).all(|(one, (most, units))| one
            .as_ref()
            .is_ok_and(|&(top, work)| (1..=most).contains(&top) && (1..=units).contains(&work))),
        "{found:?} (bytes, units) of {limits:?}"
    );
}
