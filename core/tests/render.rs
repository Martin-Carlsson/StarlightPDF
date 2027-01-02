//! Rendering through the public API, where the conformance suite cannot reach.

extern crate alloc;

#[cfg(feature = "rendering")]
#[path = "conformance/decode.rs"]
mod decode;
#[cfg(feature = "rendering")]
#[path = "support/pdf.rs"]
pub mod pdf;

use alloc::sync::Arc;
use core::error::Error;
use std::fs;

#[cfg(feature = "rendering")]
use core::sync::atomic::{AtomicU64, Ordering};
use starlightpdf::ErrorCode;
#[cfg(feature = "rendering")]
use starlightpdf::PdfError;
#[cfg(feature = "rendering")]
use starlightpdf::arrange::{ImposeOptions, InsertBlankPageOptions, InsertPagesOptions};
#[cfg(feature = "rendering")]
use starlightpdf::document::CreateOptions;
use starlightpdf::document::{Document, OpenOptions, PageOptions};
#[cfg(feature = "rendering")]
use starlightpdf::drawing::{DrawImageOptions, EditTextOptions};
#[cfg(feature = "rendering")]
use starlightpdf::extract::{BlockUnit, BlocksOptions, TextOptions};
#[cfg(feature = "rendering")]
use starlightpdf::images::RasterFormat;
use starlightpdf::input::{BytesSourceOptions, Source};
#[cfg(feature = "rendering")]
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::page::Page;
#[cfg(feature = "rendering")]
use starlightpdf::page::{Boundary, ScaleByOptions, SetBoundaryOptions};
#[cfg(feature = "rendering")]
use starlightpdf::progress::Progress;
#[cfg(feature = "rendering")]
use starlightpdf::rendering::ColorSpace;
use starlightpdf::rendering::RenderOptions;
use starlightpdf::{Capability, capabilities};

#[cfg(feature = "rendering")]
use decode::Image;

/// A page of 100 x 100 points in quarters: red, green, blue and none.
const COLOURS: &str = "output-colours.pdf";

/// A progress callback that lets `allowed` calls through, then returns false; it counts every call.
#[cfg(feature = "rendering")]
struct After {
    /// The calls let through.
    allowed: u64,
    /// The calls made.
    calls: AtomicU64,
}

#[cfg(feature = "rendering")]
impl Progress for After {
    fn update(&self, done: u64, total: u64) -> bool {
        let _: (u64, u64) = (done, total);
        self.calls.fetch_add(1, Ordering::Relaxed) < self.allowed
    }
}

/// What a test returns.
type Outcome = Result<(), Box<dyn Error>>;

/// A JPEG's markers, each with its segment.
#[cfg(feature = "rendering")]
type Segments<'file> = Vec<(u8, &'file [u8])>;

/// A cell renders the pixels its page renders alone at the cell's scale (ISO 32000-2:2020, 8.10,
/// 11.4.7, 11.6.6).
///
/// A sheet of 100 by 50 points holds two cells of 50 square, where a page of 100 square scales by
/// 0.5, so at 144 dpi a cell is 100 pixels square and its page alone renders at 72. Of
/// impose/group.pdf, two transparency groups blending by Multiply and Difference, the second a
/// knockout group; of render/output-crop-rotate.pdf, a page cut to its crop box of 100 by 80 and
/// turned by 90, so 80 by 100 pixels, 10 from its cell's left, with nothing in the other cell.
/// Every pixel of a cell is its page's, the rest of the cell white; and, reasoned from the
/// content (11.3.5.2, 11.4.6): Multiply of 0.4 1 0.2 over 0.4 0.4 0.8 is 0.16 0.4 0.16, 296629;
/// red by Difference over nothing stays red; in the knockout group 0.4 1 0.2 by Multiply
/// composites with the group's empty backdrop, not the fill before it, so stays 66ff33; the crop
/// box's red corner shows at the top left of its page, 10 across, its green one at the bottom
/// right, and the blue square outside it nowhere.
///
/// # Errors
///
/// If a call fails, a pixel of a cell differs or a reasoned one is off by over 1.
#[cfg(feature = "rendering")]
#[test]
fn a_cell_renders_as_its_page_alone() -> Outcome {
    /// A pixel's column, row and colour.
    type Pixel = (usize, usize, [u8; 3]);
    const WHITE: [u8; 3] = [0xFF; 3];
    let mut options = ImposeOptions::default();
    options.sheet_width = Some(100.0_f64);
    options.sheet_height = Some(50.0_f64);
    let mut fine = RenderOptions::default();
    fine.resolution = Some(144);
    let mut coarse = RenderOptions::default();
    coarse.resolution = Some(72);
    let reasoned: [(&str, &[Pixel]); 2] = [
        (
            "impose/group.pdf",
            &[
                (5, 5, [0x66, 0x66, 0xCC]),
                (50, 25, [0x29, 0x66, 0x29]),
                (25, 80, [0xFF, 0, 0]),
                (75, 80, WHITE),
                (105, 5, [0x66, 0x66, 0xCC]),
                (150, 50, [0x66, 0xFF, 0x33]),
            ],
        ),
        (
            "render/output-crop-rotate.pdf",
            &[
                (5, 50, WHITE),
                (20, 10, [0xFF, 0, 0]),
                (80, 90, [0, 0xFF, 0]),
                (50, 50, WHITE),
                (30, 30, WHITE),
                (150, 50, WHITE),
            ],
        ),
    ];
    for (name, pixels) in reasoned {
        let document = corpus(name)?;
        let sheets = document.impose(None, &options)?;
        let sheet = Image::read(&rendered(&sheets.page(&PageOptions::default())?, &fine)?)?;
        if (sheet.width, sheet.height) != (200, 100) {
            return Err(format!("{name}: a sheet of {}x{}", sheet.width, sheet.height).into());
        }
        let count = document.page_count()?;
        for (cell, start) in [(0_u32, 0_usize), (1, 100)] {
            let mut at = PageOptions::default();
            at.index = cell;
            let alone = if cell < count {
                Some(Image::read(&rendered(&document.page(&at)?, &coarse)?)?)
            } else {
                None
            };
            let (width, height) = alone
                .as_ref()
                .map_or((0, 0), |image| (image.width, image.height));
            let centred = |side: usize| 100_usize.saturating_sub(side).checked_div(2).unwrap_or(0);
            let (left, top) = (centred(width), centred(height));
            for row in 0..100_usize {
                for column in 0..100_usize {
                    let own = column
                        .checked_sub(left)
                        .zip(row.checked_sub(top))
                        .filter(|&(across, down)| across < width && down < height);
                    let want = own.map_or(Some(WHITE.as_slice()), |(across, down)| {
                        let image = alone.as_ref()?;
                        image.pixel(across, down)
                    });
                    let place = start.saturating_add(column);
                    let have = sheet.pixel(place, row);
                    if have != want {
                        return Err(format!(
                            "{name}: pixel {place},{row} is {have:?}, alone {want:?}"
                        )
                        .into());
                    }
                }
            }
        }
        for &(column, row, colour) in pixels {
            let found = sheet.pixel(column, row);
            let near = found.is_some_and(|channels| {
                channels.len() == colour.len()
                    && channels
                        .iter()
                        .zip(colour)
                        .all(|(&have, want)| have.abs_diff(want) <= 1)
            });
            if !near {
                return Err(
                    format!("{name}: pixel {column},{row} is {found:?}, not {colour:?}").into(),
                );
            }
        }
    }
    Ok(())
}

/// A color operator with too few operands sets nothing, so an edit sets again the color before it: of AB in red, A
/// turned blue leaves B red (ISO 32000-2:2020, 7.8.2, 8.6.8).
///
/// Not a suite case, as a strict read of the edited page refuses that operator.
///
/// # Errors
///
/// If a call fails or a color differs.
#[cfg(feature = "rendering")]
#[test]
fn a_color_operator_short_of_operands_sets_nothing_after_an_edit() -> Outcome {
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 4 0 R /Resources << /Font << /F << /Type /Font \
          /Subtype /Type1 /BaseFont /Helvetica >> >> >> >>"
            .to_vec(),
        pdf::stream("", b"/DeviceRGB cs 1 0 0 sc 0 0 sc BT /F 10 Tf 10 50 Td (AB) Tj ET"),
    ];
    let mut bytes = BytesSourceOptions::default();
    bytes.bytes = Arc::new(pdf::file("2.0", "\r\n", &objects));
    let document = Document::open(&Source::from_bytes(&bytes)?, None, &OpenOptions::default())?;
    let shown = document.page(&PageOptions::default())?;
    let mut options = EditTextOptions::default();
    // A is 0.667 em wide.
    [options.x, options.y, options.width, options.height] = [10.0_f64, 35.0_f64, 6.0_f64, 25.0_f64];
    options.color = Some("#0000ff".to_owned());
    shown.edit_text(&options)?;
    let spans = shown.text(&TextOptions::default())?;
    let mut found = Vec::new();
    while let Some(span) = spans.next()? {
        found.push(format!("{} {}", span.text, span.color));
    }
    if found != ["A #0000ff", "B #ff0000"] {
        return Err(format!("{found:?}").into());
    }
    Ok(())
}

/// A page cropped to x 20, y 20, 100 x 50 renders as 100 x 50 points of that area, the square at user 20..70 both ways
/// filling its left half (ISO 32000-2:2020, 14.11.2).
///
/// # Errors
///
/// If a call fails or the render differs.
#[cfg(feature = "rendering")]
#[test]
fn a_cropped_page_renders_the_area_inside_its_crop_box() -> Outcome {
    let (_document, shown) = square()?;
    let mut crop = SetBoundaryOptions::default();
    crop.kind = Boundary::Crop;
    crop.x = 20.0_f64;
    crop.y = 20.0_f64;
    crop.width = 100.0_f64;
    crop.height = 50.0_f64;
    shown.set_boundary(&crop)?;
    let image = Image::read(&rendered(&shown, &RenderOptions::default())?)?;
    let (red, white): (&[u8], &[u8]) = (&[0xFF, 0, 0], &[0xFF, 0xFF, 0xFF]);
    let pixels = [
        (1, 1, red),
        (48, 48, red),
        (25, 25, red),
        (51, 1, white),
        (98, 48, white),
    ];
    if (image.width, image.height) != (100, 50)
        || pixels
            .iter()
            .any(|&(column, row, colour)| image.pixel(column, row) != Some(colour))
    {
        return Err("the render is not the crop box's area".into());
    }
    Ok(())
}

/// A JBIG2 scan under an explicit mask of its size renders under the default limits (ISO 32000-2:2020, 8.9.6.3).
///
/// Both of 5104 x 6600 pixels, 8.4 MB decoded together (ITU-T T.88, 6.2, 7.4.6, 7.4.8), at 84 pixels an inch.
///
/// # Errors
///
/// If a call fails.
#[cfg(feature = "rendering")]
#[test]
fn a_jbig2_scan_under_a_mask_of_its_size_renders() -> Outcome {
    let side: &[u8] = &[0, 0, 0x13, 0xF0, 0, 0, 0x19, 0xC8];
    // The page, then one generic region: arithmetic coding, template 0, its four AT pixels and two bytes of data.
    let data = [
        &[0, 0, 0, 0, 48, 0, 1, 0, 0, 0, 19][..],
        side,
        &[0; 11],
        &[0, 0, 0, 1, 38, 0, 1, 0, 0, 0, 28],
        side,
        &[0; 10],
        &[3, 0xFF, 0xFD, 0xFF, 2, 0xFE, 0xFE, 0xFE, 0xFF, 0xAC],
    ]
    .concat();
    let image = |entries: &str| {
        let shared = "/Type /XObject /Subtype /Image /Width 5104 /Height 6600 /BitsPerComponent 1 /Filter /JBIG2Decode";
        pdf::stream(&format!("{shared} {entries}"), &data)
    };
    renders(
        "/XObject << /I 5 0 R >>",
        "612 0 0 792 0 0 cm /I Do",
        vec![
            image("/ColorSpace /DeviceGray /Mask 6 0 R"),
            image("/ImageMask true"),
        ],
        84,
    )
}

/// A page of 8 fax images whose mask is a damaged object renders under the default limits (ISO 32000-2:2020, 7.4.6,
/// 8.9.6.3).
///
/// Of 8000 x 8000 pixels, more decoded than is kept, at 150 pixels an inch: smaller bands would decode them more often
/// than the work left allows.
///
/// # Errors
///
/// If a call fails.
#[cfg(feature = "rendering")]
#[test]
fn a_page_of_fax_images_with_a_damaged_mask_renders() -> Outcome {
    // Nothing but its end (ITU-T T.6, 2.4.1.1).
    let image = |_index: u8| {
        pdf::stream(
            "/Type /XObject /Subtype /Image /Width 8000 /Height 8000 /ColorSpace /DeviceGray /BitsPerComponent 1 \
             /Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns 8000 >> /Mask 5 0 R",
            &[0, 0x10, 0x01],
        )
    };
    let mut objects = vec![b"<< /A ] >>".to_vec()];
    objects.extend((0..8).map(image));
    renders_as(
        false,
        "/XObject << /A 6 0 R /B 7 0 R /C 8 0 R /D 9 0 R /E 10 0 R /F 11 0 R /G 12 0 R /H 13 0 R >>",
        "612 0 0 792 0 0 cm /A Do /B Do /C Do /D Do /E Do /F Do /G Do /H Do",
        objects,
        150,
    )
}

/// A page of text whose glyphs' outlines are read again in each band renders under the default limits (ISO 32000-2:2020,
/// 9.9).
///
/// At 200 pixels an inch, off the page: 61 empty glyphs of about 65,000 steps (Adobe TN 5177, 4), shown in 35 rounds
/// between larger ones, 30 of 1,056 curves and 2 of 10,230, so that a cache of outlines keeps them from round to round
/// while the page is first read but not after.
///
/// # Errors
///
/// If a call fails.
#[cfg(feature = "rendering")]
#[test]
fn a_page_of_glyphs_read_again_in_each_band_renders() -> Outcome {
    // From 0 0 rmoveto, hvcurveto of 48 zeros, 12 curves, then endchar.
    let curves = |dozens: usize| {
        let dozen = [&[139; 48][..], &[31]].concat();
        [&[139, 139, 21], dozen.repeat(dozens).as_slice(), &[14]].concat()
    };
    // Glyph 0, those that call subroutine 0, the larger ones.
    let mut glyphs = vec![vec![14]];
    glyphs.extend(vec![vec![32, 29, 14]; 61]);
    glyphs.extend(vec![curves(88); 30]);
    glyphs.extend(vec![curves(853); 2]);
    // 24 hints of 0 0 hstem, 1,330 times, then return.
    let steps = [[&[139; 48][..], &[1]].concat().repeat(1330), vec![11]].concat();
    // The header, the Name INDEX, the Top DICT's, the String INDEX, the subroutines and the charstrings, at the
    // offset the Top DICT gives (Adobe TN 5176, 2, 5 to 9 and 16).
    let (names, strings) = (index(&[b"A".to_vec()]), index(&[]));
    let subroutines = index(&[steps]);
    let top = |offset: usize| index(&[[&[29][..], &four(offset), &[17]].concat()]);
    let before = [&[1, 0, 4, 4][..], &names].concat();
    let after = [strings, subroutines].concat();
    let offset = [before.len(), top(0).len(), after.len()].iter().sum();
    let program = [before, top(offset), after, index(&glyphs)].concat();
    let codes = |numbers: &[u8]| {
        numbers
            .iter()
            .fold(String::new(), |all, glyph| format!("{all}{glyph:04x}"))
    };
    let empty = codes(&(1..=61).collect::<Vec<u8>>());
    let mut large = (62_u8..92).cycle();
    let mut next = |count: usize| codes(&large.by_ref().take(count).collect::<Vec<u8>>());
    let mut shown = next(10);
    let mut last = next(2);
    shown.push_str(&last);
    for _ in 0..34_u8 {
        shown.extend([empty.as_str(), &next(4), &last, &next(4)]);
        last = next(2);
        shown.push_str(&last);
    }
    shown.extend([empty.as_str(), "005c005d"]);
    renders(
        "/Font << /F 5 0 R >>",
        &format!("0 0 1 1 re W n BT /F 1 Tf 9000 9000 Td <{shown}> Tj ET"),
        vec![
            b"<< /Type /Font /Subtype /Type0 /BaseFont /A /Encoding /Identity-H /DescendantFonts [6 0 R] >>".to_vec(),
            b"<< /Type /Font /Subtype /CIDFontType0 /BaseFont /A /DW 0 /FontDescriptor 7 0 R \
              /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> >>"
                .to_vec(),
            b"<< /Type /FontDescriptor /FontName /A /Flags 4 /FontBBox [0 0 1 1] /ItalicAngle 0 /Ascent 1 /Descent 0 \
              /CapHeight 1 /StemV 1 /FontFile3 8 0 R >>"
                .to_vec(),
            pdf::stream("/Subtype /CIDFontType0C", &program),
        ],
        200,
    )
}

/// A page filled 80 times with a gradient whose colours each take 300 operators renders at 72 pixels an inch under the
/// default limits (ISO 32000-2:2020, 7.10.5, 8.7.4.5.3).
///
/// # Errors
///
/// If a call fails.
#[cfg(feature = "rendering")]
#[test]
fn a_page_of_many_heavy_gradients_renders() -> Outcome {
    let shading =
        "<< /ShadingType 2 /ColorSpace /DeviceGray /Coords [0 0 612 0] /Function 6 0 R >>";
    let function = pdf::stream(
        "/FunctionType 4 /Domain [0 1] /Range [0 1]",
        format!("{{ {}}}", "dup mul sqrt ".repeat(100)).as_bytes(),
    );
    renders(
        "/Shading << /S 5 0 R >>",
        &"/S sh\n".repeat(80),
        vec![shading.as_bytes().to_vec(), function],
        72,
    )
}

/// A page of 36 images that each band decodes again renders under the default limits (ISO 32000-2:2020, 8.9.5).
///
/// Of 1000 x 1000 pixels, at 300 pixels an inch: smaller bands would repeat more than the work left.
///
/// # Errors
///
/// If a call fails.
#[cfg(feature = "rendering")]
#[test]
fn a_page_of_many_images_decoded_in_each_band_renders() -> Outcome {
    let image = pdf::stream(
        "/Type /XObject /Subtype /Image /Width 1000 /Height 1000 /ColorSpace /DeviceRGB /BitsPerComponent 8",
        &[1, 2, 3].repeat(1_000_000),
    );
    renders(
        "/XObject << /I 5 0 R >>",
        &"q 20 0 0 700 0 0 cm /I Do Q 1 0 0 1 0 1 cm\n".repeat(36),
        vec![image],
        300,
    )
}

/// A page of three tiling patterns, each cell of 240 points painted 395 times, renders at 100 pixels an inch under the
/// default limits (ISO 32000-2:2020, 8.7.3).
///
/// # Errors
///
/// If a call fails.
#[cfg(feature = "rendering")]
#[test]
fn a_page_of_three_heavy_tiling_patterns_renders() -> Outcome {
    let pattern = pdf::stream(
        "/Type /Pattern /PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 240 240] /XStep 240 /YStep 240 \
         /Resources << >>",
        "0 0 240 240 re f\n".repeat(395).as_bytes(),
    );
    renders(
        "/Pattern << /A 5 0 R /B 6 0 R /C 7 0 R >>",
        "/Pattern cs /A scn 0 0 204 792 re f /B scn 204 0 204 792 re f /C scn 408 0 204 792 re f",
        vec![pattern; 3],
        100,
    )
}

/// A page scaled by 2 renders at 72 pixels an inch as the original at 144: 400 x 200 pixels, the square at 40..140
/// across and 60..160 down, drawn through the handle that scaled it.
///
/// # Errors
///
/// If a call fails or the renders differ.
#[cfg(feature = "rendering")]
#[test]
fn a_page_scaled_by_two_renders_at_72_as_the_original_at_144() -> Outcome {
    let (_original, unscaled) = square()?;
    let mut fine = RenderOptions::default();
    fine.resolution = Some(144);
    let want = Image::read(&rendered(&unscaled, &fine)?)?;
    let (_document, shown) = square()?;
    let mut scale = ScaleByOptions::default();
    scale.scale = 2.0_f64;
    shown.scale_by(&scale)?;
    let have = Image::read(&rendered(&shown, &RenderOptions::default())?)?;
    let red: &[u8] = &[0xFF, 0, 0];
    if (have.width, have.height) != (400, 200)
        || (want.width, want.height) != (400, 200)
        || have.samples != want.samples
        || have.pixel(90, 110) != Some(red)
    {
        return Err("the scaled page renders otherwise".into());
    }
    Ok(())
}

/// A page without resources draws nothing it names, also on a sheet whose resources name the
/// cells' pages (ISO 32000-2:2020, 7.8.3, 8.10.1).
///
/// Of two pages of 100 square, the first draws `/P2`, which it does not name, the second fills
/// red; on a sheet of 200 by 100 at 72 dpi, each a cell of 100 pixels square, the first cell is
/// all white and the second red.
///
/// # Errors
///
/// If a call fails or a pixel differs.
#[cfg(feature = "rendering")]
#[test]
fn a_page_without_resources_draws_no_other_cell() -> Outcome {
    const WHITE: [u8; 3] = [0xFF; 3];
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /MediaBox [0 0 100 100] /Count 2 /Kids [3 0 R 4 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>".to_vec(),
        pdf::stream("", b"/P2 Do"),
        pdf::stream("", b"1 0 0 rg 0 0 100 100 re f"),
    ];
    let mut bytes = BytesSourceOptions::default();
    bytes.bytes = Arc::new(pdf::file("2.0", "\r\n", &objects));
    let document = Document::open(&Source::from_bytes(&bytes)?, None, &OpenOptions::default())?;
    let mut options = ImposeOptions::default();
    options.sheet_width = Some(200.0_f64);
    options.sheet_height = Some(100.0_f64);
    let sheets = document.impose(None, &options)?;
    let mut coarse = RenderOptions::default();
    coarse.resolution = Some(72);
    let sheet = Image::read(&rendered(&sheets.page(&PageOptions::default())?, &coarse)?)?;
    for row in 0..100_usize {
        for column in 0..100_usize {
            if sheet.pixel(column, row) != Some(WHITE.as_slice()) {
                return Err(format!("pixel {column},{row} is not white").into());
            }
        }
    }
    if sheet.pixel(150, 50) != Some([0xFF, 0, 0].as_slice()) {
        return Err("pixel 150,50 is not red".into());
    }
    Ok(())
}

/// `capabilities` lists `Rendering` exactly where it is built in
/// (.architecture-decisions/packaging-capabilities-and-versions.md).
///
/// # Panics
///
/// If the listing of `Rendering` differs from the build.
#[test]
fn capabilities_list_rendering() {
    assert_eq!(
        capabilities().contains(&Capability::Rendering),
        cfg!(feature = "rendering"),
        "capabilities"
    );
}

/// The corpus file `relative`, opened.
///
/// # Errors
///
/// When the file cannot be read or opened.
fn corpus(relative: &str) -> Result<Document, Box<dyn Error>> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(fs::read(format!(
        "{}/../tests/corpus/{relative}",
        env!("CARGO_MANIFEST_DIR")
    ))?);
    let source = Source::from_bytes(&options)?;
    Ok(Document::open(&source, None, &OpenOptions::default())?)
}

/// The pixels per inch across and down a PNG's `pHYs` and a JPEG's JFIF segment give: per metre over 0.0254 m,
/// rounded, then dots per inch; none where they give none (W3C PNG, 11.3.5.3; ITU-T T.871, 10.1).
///
/// # Errors
///
/// When `file` is cut short, a JPEG lacks its JFIF segment or a PNG's `pHYs` is not in metres.
#[cfg(feature = "rendering")]
fn density(file: &[u8]) -> Result<Option<(u64, u64)>, Box<dyn Error>> {
    if file.starts_with(&[0xFF, 0xD8]) {
        let found = segments(file)?;
        let jfif = found
            .iter()
            .find(|segment| segment.0 == 0xE0)
            .ok_or("no JFIF segment")?
            .1;
        let dots = jfif.get(8..12).ok_or("a short JFIF segment")?;
        let (across, down) = dots.split_at(2);
        return Ok((jfif.get(7) == Some(&1)).then(|| (number(across), number(down))));
    }
    let mut rest = file.get(8..).ok_or("no PNG signature")?;
    while let Some((length, after)) = rest.split_first_chunk::<4>() {
        let size = usize::try_from(number(length))?;
        let (kind, tail) = after.split_first_chunk::<4>().ok_or("a short chunk")?;
        let data = tail.get(..size).ok_or("a short chunk")?;
        if kind == b"pHYs" {
            if data.get(8) != Some(&1) {
                return Err("pHYs not in metres".into());
            }
            // An inch is 0.0254 m.
            let inch = |metre: &[u8]| {
                number(metre)
                    .saturating_mul(254)
                    .saturating_add(5_000)
                    .checked_div(10_000)
            };
            let across = inch(data.get(..4).ok_or("a short pHYs")?);
            let down = inch(data.get(4..8).ok_or("a short pHYs")?);
            return Ok(across.zip(down));
        }
        rest = tail.get(size.saturating_add(4)..).ok_or("a short chunk")?;
    }
    Ok(None)
}

/// The low four bytes of `value`, the highest first.
#[cfg(feature = "rendering")]
fn four(value: usize) -> [u8; 4] {
    [24_u32, 16, 8, 0].map(|shift| u8::try_from((value >> shift) & 0xFF).unwrap_or_default())
}

/// The INDEX of `items`, its offsets of four bytes (Adobe TN 5176, 5).
#[cfg(feature = "rendering")]
fn index(items: &[Vec<u8>]) -> Vec<u8> {
    let [_, _, high, low] = four(items.len());
    let mut found = vec![high, low];
    if items.is_empty() {
        return found;
    }
    found.push(4);
    let mut offset = 1_usize;
    found.extend(four(offset));
    for item in items {
        offset = offset.saturating_add(item.len());
        found.extend(four(offset));
    }
    found.extend(items.concat());
    found
}

/// The number `bytes` give, most significant first.
#[cfg(feature = "rendering")]
fn number(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0_u64, |sum, &byte| sum.wrapping_shl(8) | u64::from(byte))
}

/// The first page of the corpus file `name` of `tests/corpus/render`.
///
/// # Errors
///
/// When the file cannot be read or opened or has no page.
fn page(name: &str) -> Result<(Document, Page), Box<dyn Error>> {
    let document = corpus(&format!("render/{name}"))?;
    let first = document.page(&PageOptions::default())?;
    Ok((document, first))
}

/// Under strict, a render of a valid file of many cross-reference stream updates that its callback stops at any call
/// fails `Cancelled`, never `Malformed` (ISO 32000-2:2020, 7.5.8).
///
/// # Errors
///
/// If a call fails or a stopped render does not fail `Cancelled`.
#[cfg(feature = "rendering")]
#[test]
fn render_cancelled_within_updates_is_cancelled() -> Outcome {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(updated_file());
    let mut open = OpenOptions::default();
    open.strict = true;
    let render = |allowed: u64| -> Result<u64, Box<dyn Error>> {
        let document = Document::open(&Source::from_bytes(&source)?, None, &open)?;
        let shown = document.page(&PageOptions::default())?;
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        let stop = After {
            allowed,
            calls: AtomicU64::new(0),
        };
        match shown.render(&sink, Some(&stop), &RenderOptions::default()) {
            Ok(()) => Ok(stop.calls.load(Ordering::Relaxed)),
            Err(error) if error.code() == ErrorCode::Cancelled => Ok(0),
            Err(error) => Err(format!("stopped after {allowed} calls: {:?}", error.code()).into()),
        }
    };
    let calls = render(u64::MAX)?;
    for allowed in 0..calls {
        if render(allowed)? != 0 {
            return Err(format!("not cancelled after {allowed} calls").into());
        }
    }
    Ok(())
}

/// An interlaced PNG drawn and not saved is held whole while it renders, and that counts.
///
/// 1,414 x 1,414 grey and alpha samples fail `LimitExceeded` under a decoded limit of 4 MiB, where the same image not
/// interlaced renders (W3C PNG, 8.2).
///
/// # Errors
///
/// If a call fails or the interlaced image does not alone fail `LimitExceeded`.
#[cfg(feature = "rendering")]
#[test]
fn render_counts_a_drawn_interlaced_png() -> Outcome {
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(0x40_0000);
    let policy = ResourcePolicy::new(&limits)?;
    let mut outcomes = Vec::new();
    for name in ["image-grey-alpha.png", "image-grey-alpha-interlaced.png"] {
        let document = Document::create(Some(&policy), &CreateOptions::default())?;
        let mut sheet = InsertBlankPageOptions::default();
        sheet.width = Some(100.0_f64);
        sheet.height = Some(100.0_f64);
        let blank = document.insert_blank_page(&sheet)?;
        let mut source = BytesSourceOptions::default();
        source.bytes = Arc::new(fs::read(format!(
            "{}/../tests/corpus/render/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))?);
        blank.draw_image(
            &Source::from_bytes(&source)?,
            None,
            None,
            &DrawImageOptions::default(),
        )?;
        outcomes.push(
            rendered(&blank, &RenderOptions::default())
                .map(|_bytes| ())
                .map_err(|error| error.code()),
        );
    }
    if outcomes != [Ok(()), Err(ErrorCode::LimitExceeded)] {
        return Err(format!("outcomes {outcomes:?}").into());
    }
    Ok(())
}

/// A page a document inserts into itself draws as before: its copy's layers are the document's,
/// the hidden one hidden (ISO 32000-2:2020, 8.11.4.2, 8.11.4.3).
///
/// # Errors
///
/// If a call fails or the copy draws otherwise.
#[cfg(feature = "rendering")]
#[test]
fn render_of_a_page_copied_into_its_document_keeps_its_layers() -> Outcome {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(fs::read(format!(
        "{}/../tests/corpus/split/info-intents-layers.pdf",
        env!("CARGO_MANIFEST_DIR")
    ))?);
    let document = Document::open(
        &Source::from_bytes(&options)?,
        None,
        &OpenOptions::default(),
    )?;
    document.insert_pages(&document, &InsertPagesOptions::default())?;
    let mut drawn = Vec::new();
    for index in [0, 2] {
        let mut at = PageOptions::default();
        at.index = index;
        drawn.push(rendered(&document.page(&at)?, &RenderOptions::default())?);
    }
    if drawn.first() != drawn.last() {
        return Err("the copy draws otherwise".into());
    }
    Ok(())
}

/// What render writes reads back.
///
/// A PNG drawn on a blank page renders, unsaved, to the same bytes; a JPEG at quality 100 to within 4 of every sample,
/// edges inside its blocks included (ITU-T T.81, A.3, F.1.1, F.2.1).
///
/// # Errors
///
/// If a call fails or a render read back differs: the PNG at all, the JPEG by over 4.
#[cfg(feature = "rendering")]
#[test]
fn render_output_reads_back() -> Outcome {
    let (_document, shown) = page("text-type1.pdf")?;
    let defaults = RenderOptions::default();
    let png = rendered(&shown, &defaults)?;
    let mut lossy = RenderOptions::default();
    lossy.format = RasterFormat::Jpeg;
    lossy.quality = Some(100);
    let mut again = Vec::new();
    for file in [png.clone(), rendered(&shown, &lossy)?] {
        let document = Document::create(None, &CreateOptions::default())?;
        let mut sheet = InsertBlankPageOptions::default();
        sheet.width = Some(100.0_f64);
        sheet.height = Some(100.0_f64);
        let blank = document.insert_blank_page(&sheet)?;
        let mut source = BytesSourceOptions::default();
        source.bytes = Arc::new(file);
        let mut draw = DrawImageOptions::default();
        draw.width = Some(100.0_f64);
        draw.height = Some(100.0_f64);
        blank.draw_image(&Source::from_bytes(&source)?, None, None, &draw)?;
        again.push(rendered(&blank, &defaults)?);
    }
    let (Some(from_png), Some(from_jpeg)) = (again.first(), again.get(1)) else {
        return Err("not two renders".into());
    };
    if *from_png != png {
        return Err("the PNG read back differs".into());
    }
    let (want, have) = (Image::read(&png)?, Image::read(from_jpeg)?);
    let shape = |image: &Image| (image.width, image.height, image.channels, image.jpeg);
    if shape(&want) != shape(&have) || want.pixel(50, 50) == want.pixel(5, 5) {
        return Err("the renders differ in shape, or the page is blank".into());
    }
    let far = want
        .samples
        .iter()
        .zip(&have.samples)
        .map(|(one, other)| one.abs_diff(*other))
        .max()
        .unwrap_or(u8::MAX);
    if far > 4 {
        return Err(format!("the JPEG read back differs by {far}").into());
    }
    Ok(())
}

/// Repair on demand pays for each candidate it examines.
///
/// A page whose resources' entry in the cross-reference table is wrong, found again by scanning 24 MB of `/` bytes,
/// fails `LimitExceeded` under a decoded limit of 100,000 (ISO 32000-2:2020, 7.5.4).
///
/// # Errors
///
/// If a call fails or the render does not fail `LimitExceeded`.
#[cfg(feature = "rendering")]
#[test]
fn render_pays_for_repair() -> Outcome {
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /XObject 5 0 R >> /Contents 4 0 R >>",
        "<< /Length 5 >>\nstream\n/A Do\nendstream",
        "<< /A 6 0 R >>",
    ];
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (number, object) in (1_usize..).zip(objects) {
        offsets.push(file.len());
        file.extend_from_slice(format!("{number} 0 obj\n{object}\nendobj\n").as_bytes());
    }
    file.push(b'%');
    file.resize(file.len().saturating_add(24_000_000), b'/');
    file.push(b'\n');
    let table = file.len();
    file.extend_from_slice(b"xref\n0 6\n0000000000 65535 f \n");
    for (index, offset) in offsets.iter().enumerate() {
        // Object 5's entry is 3 bytes past it.
        let given = if index == 4 {
            offset.saturating_add(3)
        } else {
            *offset
        };
        file.extend_from_slice(format!("{given:010} 00000 n \n").as_bytes());
    }
    file.extend_from_slice(
        format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n").as_bytes(),
    );
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(100_000);
    let document = Document::open(
        &Source::from_bytes(&source)?,
        Some(&ResourcePolicy::new(&limits)?),
        &OpenOptions::default(),
    )?;
    let shown = document.page(&PageOptions::default())?;
    match rendered(&shown, &RenderOptions::default()) {
        Err(error) if error.code() == ErrorCode::LimitExceeded => Ok(()),
        other => Err(format!(
            "render gave {:?}",
            other.map(|bytes| bytes.len()).map_err(|error| error.code())
        )
        .into()),
    }
}

/// `quality` sets the quantisation (ITU-T T.81, B.2.4.1): finer as it rises, 85 when unset.
///
/// # Errors
///
/// If a call fails, the quantisation is not finer as quality rises, or unset is not 85.
#[cfg(feature = "rendering")]
#[test]
fn render_quality_sets_jpeg_quality() -> Outcome {
    let (_document, shown) = page(COLOURS)?;
    let written = |quality| {
        let mut options = RenderOptions::default();
        options.format = RasterFormat::Jpeg;
        options.quality = quality;
        rendered(&shown, &options)
    };
    let mut coarser = u64::MAX;
    for quality in [1, 50, 85, 100] {
        let file = written(Some(quality))?;
        let total = segments(&file)?
            .iter()
            .filter(|segment| segment.0 == 0xDB)
            .flat_map(|segment| segment.1)
            .fold(0_u64, |sum, &step| sum.saturating_add(u64::from(step)));
        if total == 0 || total >= coarser {
            return Err(format!("quality {quality}: steps total {total}, before {coarser}").into());
        }
        coarser = total;
    }
    if written(None)? != written(Some(85))? {
        return Err("unset is not 85".into());
    }
    Ok(())
}

/// PNG and JPEG output carry the pixels per inch the render chose: `resolution`, else what `fit` makes of the page, a
/// 100-point side at 50 pixels being 36 (W3C PNG, 11.3.5.3; ITU-T T.871, 10.1).
///
/// # Errors
///
/// If a call fails or an output records another density.
#[cfg(feature = "rendering")]
#[test]
fn render_records_its_density() -> Outcome {
    let (_document, shown) = page(COLOURS)?;
    for format in [RasterFormat::Png, RasterFormat::Jpeg] {
        for (resolution, fit, inch) in [
            (None, None, 72),
            (Some(150), None, 150),
            (None, Some(50), 36),
        ] {
            let mut options = RenderOptions::default();
            options.format = format;
            options.resolution = resolution;
            options.fit = fit;
            let found = density(&rendered(&shown, &options)?)?;
            if found != Some((inch, inch)) {
                return Err(format!("{format:?} {resolution:?} {fit:?}: {found:?}").into());
            }
        }
    }
    Ok(())
}

/// Built without rendering, render fails with `CapabilityMissing`.
///
/// # Errors
///
/// If a call fails or render does not fail `CapabilityMissing`.
#[cfg(not(feature = "rendering"))]
#[test]
fn render_without_rendering_fails_capability_missing() -> Outcome {
    let (_document, shown) = page(COLOURS)?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let code = shown
        .render(&sink, None, &RenderOptions::default())
        .map_err(|error| error.code());
    if code == Err(ErrorCode::CapabilityMissing) {
        Ok(())
    } else {
        Err(format!("{code:?}").into())
    }
}

/// JPEG output is baseline: one SOF0 of 8-bit samples, one scan, Huffman coding (ITU-T T.81, B.2, F.1.1).
///
/// # Errors
///
/// If a call fails or a JPEG is not one 8-bit SOF0 frame with one scan.
#[cfg(feature = "rendering")]
#[test]
fn render_writes_baseline_jpeg() -> Outcome {
    let (_document, shown) = page(COLOURS)?;
    for (space, components) in [(ColorSpace::Rgb, 3), (ColorSpace::Gray, 1)] {
        let mut options = RenderOptions::default();
        options.format = RasterFormat::Jpeg;
        options.color_space = space;
        let file = rendered(&shown, &options)?;
        let found = segments(&file)?;
        let frames: Vec<(u8, Vec<u8>)> = found
            .iter()
            .filter(|segment| matches!(segment.0, 0xC0..=0xC3 | 0xC5..=0xCF))
            .map(|&(marker, body)| (marker, body.iter().copied().take(6).collect()))
            .collect();
        if frames != [(0xC0, vec![8, 0, 100, 0, 100, components])] {
            return Err(format!("frames {frames:?}").into());
        }
        if found.iter().filter(|segment| segment.0 == 0xDA).count() != 1 {
            return Err("more or fewer scans than one".into());
        }
    }
    Ok(())
}

/// What rendering `shown` with `options` writes.
///
/// # Errors
///
/// As [`Page::render`]: [`ErrorCode::BudgetExceeded`] out of memory, [`ErrorCode::DocumentClosed`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`] if the source fails, [`ErrorCode::LimitExceeded`] past a limit, [`ErrorCode::Malformed`] for a damaged page, [`ErrorCode::NotImplemented`] for CMYK, TIFF, HEIF and hidden layers, [`ErrorCode::StaleHandle`] once the document changed, [`ErrorCode::Unsupported`] for a font or image coding not read.
#[cfg(feature = "rendering")]
fn rendered(shown: &Page, options: &RenderOptions) -> Result<Vec<u8>, PdfError> {
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    shown.render(&sink, None, options)?;
    sink.take_bytes()
}

/// Renders strictly, under the default limits, a page of 612 x 792 points of `content` with `resources`, `objects`
/// numbered from 5 (ISO 32000-2:2020, 7.5).
///
/// # Errors
///
/// If opening or rendering fails.
#[cfg(feature = "rendering")]
fn renders(resources: &str, content: &str, objects: Vec<Vec<u8>>, resolution: u32) -> Outcome {
    renders_as(true, resources, content, objects, resolution)
}

/// As [`renders`], strictly where `strict`.
///
/// # Errors
///
/// If opening or rendering fails.
#[cfg(feature = "rendering")]
fn renders_as(
    strict: bool,
    resources: &str,
    content: &str,
    objects: Vec<Vec<u8>>,
    resolution: u32,
) -> Outcome {
    let mut all = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << {resources} >> /Contents 4 0 R >>"
        )
        .into_bytes(),
        pdf::stream("", content.as_bytes()),
    ];
    all.extend(objects);
    let mut bytes = BytesSourceOptions::default();
    bytes.bytes = Arc::new(pdf::file("1.7", " \n", &all));
    let mut open = OpenOptions::default();
    open.strict = strict;
    let document = Document::open(&Source::from_bytes(&bytes)?, None, &open)?;
    let mut options = RenderOptions::default();
    options.resolution = Some(resolution);
    let _png: Vec<u8> = rendered(&document.page(&PageOptions::default())?, &options)?;
    Ok(())
}

/// The marker segments of a JPEG, those after a scan included, up to a closing EOI (ITU-T T.81, B.1.1).
///
/// # Errors
///
/// When `file` lacks SOI or EOI or a segment is cut short.
#[cfg(feature = "rendering")]
fn segments(file: &[u8]) -> Result<Segments<'_>, Box<dyn Error>> {
    let body = file
        .strip_prefix(&[0xFF, 0xD8])
        .and_then(|rest| rest.strip_suffix(&[0xFF, 0xD9]))
        .ok_or("no SOI and EOI")?;
    let mut found = Vec::new();
    let mut rest = body;
    while let Some((&first, after)) = rest.split_first() {
        rest = after;
        if first != 0xFF {
            continue;
        }
        let (&marker, following) = after.split_first().ok_or("a lone FF")?;
        rest = following;
        // A stuffed byte and a restart marker have no length.
        if marker == 0 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        let (&[high, low], tail) = following.split_first_chunk().ok_or("a short segment")?;
        let length = usize::from(high)
            .saturating_mul(256)
            .saturating_add(usize::from(low));
        let (segment, next) = length
            .checked_sub(2)
            .and_then(|size| tail.split_at_checked(size))
            .ok_or("a short segment")?;
        found.push((marker, segment));
        rest = next;
    }
    Ok(found)
}

/// Page 0 of `tests/corpus/pages/square.pdf`: 200 x 100 points with a red square at 20 20 50 50.
///
/// # Errors
///
/// When the file cannot be read or opened.
#[cfg(feature = "rendering")]
fn square() -> Result<(Document, Page), Box<dyn Error>> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(fs::read(format!(
        "{}/../tests/corpus/pages/square.pdf",
        env!("CARGO_MANIFEST_DIR")
    ))?);
    let document = Document::open(
        &Source::from_bytes(&options)?,
        None,
        &OpenOptions::default(),
    )?;
    let first = document.page(&PageOptions::default())?;
    Ok((document, first))
}

/// Reading a page that leaves text out warns once in a call, in a document of its own: for vertical writing (ISO
/// 32000-2:2020, 9.7.4.3) and for a Type 3 font without Widths (9.6.4).
///
/// # Errors
///
/// If a call fails or leaves other warnings.
#[cfg(feature = "rendering")]
#[test]
fn text_left_out_warns_once() -> Outcome {
    let units = [
        BlockUnit::Character,
        BlockUnit::Column,
        BlockUnit::Line,
        BlockUnit::Paragraph,
        BlockUnit::Word,
    ];
    for (name, clause) in [
        ("blocks/vertical-lost.pdf", "ISO 32000-2:2020, 9.7.4.3"),
        ("blocks/type3-widths-lost.pdf", "ISO 32000-2:2020, 9.6.4"),
    ] {
        for unit in units.map(Some).into_iter().chain([None]) {
            let call = unit.map_or_else(|| "text".to_owned(), |by| format!("blocks by {by:?}"));
            let document = corpus(name)?;
            let shown = document.page(&PageOptions::default())?;
            let read = unit.map_or_else(
                || shown.text(&TextOptions::default()).map(drop),
                |by| {
                    let mut options = BlocksOptions::default();
                    options.unit = by;
                    shown.blocks(&options).map(drop)
                },
            );
            read.map_err(|error| format!("{name}, {call}: {error:?}"))?;
            let warnings = document.warnings()?;
            let mut clauses = Vec::new();
            while let Some(warning) = warnings.next()? {
                clauses.push(warning.clause);
            }
            if clauses != [clause] {
                return Err(format!("{name}, {call}: {clauses:?}").into());
            }
        }
    }
    Ok(())
}

/// A valid file of 200 cross-reference stream updates, each dictionary past 600 bytes, after a first revision whose 100
/// forms the page draws (ISO 32000-2:2020, 7.5.6, 7.5.8).
#[cfg(feature = "rendering")]
fn updated_file() -> Vec<u8> {
    let names = (0..100_usize)
        .map(|index| format!("/A{index} {} 0 R ", index.saturating_add(10)))
        .collect::<Vec<_>>()
        .concat();
    let content = (0..100_usize)
        .map(|index| format!("/A{index} Do "))
        .collect::<Vec<_>>()
        .concat();
    let mut objects = vec![
        (1, "<< /Type /Catalog /Pages 2 0 R >>".to_owned()),
        (2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned()),
        (3, "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /XObject 5 0 R >> /Contents 4 0 R >>".to_owned()),
        (4, format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len())),
        (5, format!("<< {names}>>")),
    ];
    objects.extend((10..110_usize).map(|number| {
        (
            number,
            "<< /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Length 0 >>\nstream\n\nendstream"
                .to_owned(),
        )
    }));
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for entry in &objects {
        let (number, object) = (entry.0, &entry.1);
        offsets.push(file.len());
        file.extend_from_slice(format!("{number} 0 obj\n{object}\nendobj\n").as_bytes());
    }
    let mut previous = file.len();
    file.extend_from_slice(b"xref\n0 6\n0000000000 65535 f \n");
    for offset in offsets.iter().take(5) {
        file.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    file.extend_from_slice(b"10 100\n");
    for offset in offsets.iter().skip(5) {
        file.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    file.extend_from_slice(b"trailer\n<< /Size 110 /Root 1 0 R >>\n");
    let pad = "x".repeat(600);
    for number in 110..310_usize {
        let at = file.len();
        // A type 1 entry: the update's own offset, in 4 bytes, then generation 0 in 2 (7.5.8.3).
        let entry = [24_u32, 16, 8, 0]
            .map(|shift| u8::try_from(at.wrapping_shr(shift) & 0xFF).unwrap_or_default());
        file.extend_from_slice(
            format!(
                "{number} 0 obj\n<< /Type /XRef /Size {} /Index [{number} 1] /W [1 4 2] /Root 1 0 R /Prev {previous} \
                 /Pad ({pad}) /Length 7 >>\nstream\n",
                number.saturating_add(1)
            )
            .as_bytes(),
        );
        file.push(1);
        file.extend_from_slice(&entry);
        file.extend_from_slice(&[0, 0]);
        file.extend_from_slice(b"\nendstream\nendobj\n");
        previous = at;
    }
    file.extend_from_slice(format!("startxref\n{previous}\n%%EOF\n").as_bytes());
    file
}
