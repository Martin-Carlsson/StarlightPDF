//! Work and memory of editing text.

extern crate alloc;

use alloc::sync::Arc;

use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::drawing::EditTextOptions;
use starlightpdf::extract::BlocksOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf_memory::pdf::{file, stream};
use starlightpdf_memory::{Made, peak};

/// The box of the text whose font has few `ToUnicode` ranges in [`two_fonts`]: `x, y, width, height`.
const FEW: [u32; 4] = [0, 170, 200, 30];

/// Characters of a line of [`paragraph`].
const LINE: usize = 127;

/// Lines of [`paragraph`].
const LINES: usize = 128;

/// The box of the text whose font has [`RANGES`] `ToUnicode` ranges in [`two_fonts`].
const MANY: [u32; 4] = [0, 70, 200, 30];

/// The box of [`paragraph`]'s page.
const PAGE: [u32; 4] = [0, 0, 800, 1600];

/// `ToUnicode` ranges of a font, of a code each.
const RANGES: u16 = 0x4000;

/// A budget an edit of [`paragraph`] fits: 64 MiB, 4 KiB a character.
const ROOMY: u64 = 1 << 26;

/// A budget no edit of [`paragraph`] fits: 512 KiB, 32 bytes a character, what its box alone takes.
const SMALL: u64 = 1 << 19;

/// Bytes an edit of [`paragraph`] may hold past its budget, for its content and font, which the decoded limit bounds:
/// 512 KiB, 32 a character.
const SPARE: u64 = 1 << 19;

/// How close the least budget is found, in bytes: 64 KiB.
const STEP: u64 = 1 << 16;

/// How an edit ended.
struct Edited {
    /// The code it failed with.
    failed: Option<ErrorCode>,
    /// The most bytes it held.
    held: usize,
    /// The work units it charged.
    work: u64,
}

/// The work units an edit without limits of its own charges.
///
/// # Errors
///
/// If it fails.
fn charged(bytes: &[u8], area: [u32; 4], text: &str) -> Made<u64> {
    let edited = edit(bytes, &ResourcePolicyOptions::default(), area, text)?;
    edited.failed.map_or(Ok(edited.work), |code| {
        Err(format!("without a limit: {code:?}").into())
    })
}

/// Sets the text of `area`, `x, y, width, height`, of the page of the file `bytes`, opened under `limits`, to `text`.
///
/// # Errors
///
/// If the file does not open, or the document has changes after a failure or none after a success.
fn edit(bytes: &[u8], limits: &ResourcePolicyOptions, area: [u32; 4], text: &str) -> Made<Edited> {
    let document = opened(bytes, limits)?;
    let page = document.page(&PageOptions::default())?;
    let mut options = EditTextOptions::default();
    [options.x, options.y, options.width, options.height] = area.map(f64::from);
    options.text = Some(text.into());
    let start = starlightpdf::work_spent();
    let (result, held) = peak(|| page.edit_text(&options));
    let work = starlightpdf::work_spent().saturating_sub(start);
    let failed = result.err().map(|error| error.code());
    if document.has_changes()? == failed.is_some() {
        return Err(format!("{failed:?}, the document changed: {}", failed.is_some()).into());
    }
    Ok(Edited { failed, held, work })
}

/// An edit fails `BudgetExceeded` past the memory budget, the document unchanged, and holds no more than the least
/// budget it fits and [`SPARE`].
///
/// A word put before [`paragraph`] moves each of its characters, so what is held for each and not charged shows.
///
/// # Errors
///
/// If an edit holds more or ends otherwise.
#[test]
fn editing_is_charged_memory() -> Made<()> {
    let (bytes, text) = paragraph();
    let longer = format!("BBB {text}");
    let within = |budget: u64| -> Made<Edited> {
        let mut limits = ResourcePolicyOptions::default();
        limits.memory_budget = Some(budget);
        edit(&bytes, &limits, PAGE, &longer)
    };
    let mut fitting = within(ROOMY)?;
    if let Some(code) = fitting.failed {
        return Err(format!("{code:?} at {ROOMY} bytes").into());
    }
    let small = within(SMALL)?.failed;
    if small != Some(ErrorCode::BudgetExceeded) {
        return Err(format!("{small:?} at {SMALL} bytes").into());
    }
    // `low` fails, `high` fits.
    let (mut low, mut high) = (SMALL, ROOMY);
    while high.abs_diff(low) > STEP {
        let middle = low.midpoint(high);
        let edited = within(middle)?;
        match edited.failed {
            None => (high, fitting) = (middle, edited),
            Some(ErrorCode::BudgetExceeded) => low = middle,
            Some(code) => return Err(format!("{code:?} at {middle} bytes").into()),
        }
    }
    let bound = high.saturating_add(SPARE);
    if u64::try_from(fitting.held)? > bound {
        return Err(format!("{} bytes held at {high}", fitting.held).into());
    }
    Ok(())
}

/// An edit fails `LimitExceeded` past the work limit, the document unchanged: at what reading the paragraph takes and
/// at a unit less than the edit does.
///
/// Wrapping every line of [`paragraph`] again takes at least a unit a character more than its last line alone, and
/// finding a new character's code at least one for every two ranges of `ToUnicode` more in a font of [`RANGES`] than
/// in one of 2 on the same page (ISO 32000-2:2020, 9.10.3).
///
/// # Errors
///
/// If an edit charges less or ends otherwise.
#[test]
fn editing_is_charged_work() -> Made<()> {
    let (bytes, text) = paragraph();
    let longer = format!("BBB {text}");
    let last = format!("{}A", text.strip_suffix('B').ok_or("no last B")?);
    // Once before, so that what a first call alone does is not measured.
    let _first = charged(&bytes, PAGE, &longer)?;
    let every = charged(&bytes, PAGE, &longer)?;
    for limit in [read(&bytes)?, every.saturating_sub(1)] {
        let mut limits = ResourcePolicyOptions::default();
        limits.work_limit = Some(limit);
        let failed = edit(&bytes, &limits, PAGE, &longer)?.failed;
        if failed != Some(ErrorCode::LimitExceeded) {
            return Err(format!("{failed:?} at {limit} units of {every}").into());
        }
    }
    let one = charged(&bytes, PAGE, &last)?;
    let moved = u64::try_from(LINE.saturating_mul(LINES.saturating_sub(1)))?;
    if every < one.saturating_add(moved) {
        return Err(format!("{every} units for every line, {one} for the last").into());
    }
    let fonts = two_fonts();
    let (few, many) = (charged(&fonts, FEW, "C")?, charged(&fonts, MANY, "C")?);
    if many < few.saturating_add(u64::from(RANGES >> 1_u32)) {
        return Err(format!("{many} units for {RANGES} ranges, {few} for 2").into());
    }
    Ok(())
}

/// The document of the file `bytes`, opened under `limits` with a policy of its own.
///
/// # Errors
///
/// If it does not open.
fn opened(bytes: &[u8], limits: &ResourcePolicyOptions) -> Made<Document> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(bytes.to_vec());
    Ok(Document::open(
        &Source::from_bytes(&options)?,
        Some(&ResourcePolicy::new(limits)?),
        &OpenOptions::default(),
    )?)
}

/// A file of a page of one paragraph, and its text: [`LINES`] lines of [`LINE`] characters of Courier, words of 3 A
/// and 3 B by turns.
///
/// So a word put before it changes every line.
fn paragraph() -> (Vec<u8>, String) {
    let line = ["AAA BBB"; 16].join(" ");
    let lines = [line.as_str(); LINES];
    let shown = format!("({}) Tj", lines.join(") Tj T* ("));
    let content = format!("BT /F 10 Tf 12 TL 10 1580 Td {shown} ET");
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 800 1600] /Resources << /Font << /F 5 0 R >> >> \
          /Contents 4 0 R >>"
            .to_vec(),
        stream("", content.as_bytes()),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>".to_vec(),
    ];
    (file("1.7", " \n", &objects), lines.join(" "))
}

/// The work units reading the paragraphs of the page of the file `bytes` charges.
///
/// # Errors
///
/// If a call fails.
fn read(bytes: &[u8]) -> Made<u64> {
    let document = opened(bytes, &ResourcePolicyOptions::default())?;
    let page = document.page(&PageOptions::default())?;
    let start = starlightpdf::work_spent();
    drop(page.blocks(&BlocksOptions::default())?);
    Ok(starlightpdf::work_spent().saturating_sub(start))
}

/// A `ToUnicode` `CMap` of `codes`, each a range of its own, to UTF-16 units (ISO 32000-2:2020, 9.10.3).
fn to_unicode(codes: &[(u16, char)]) -> Vec<u8> {
    let sections: Vec<_> = codes
        .chunks(100)
        .map(|chunk| {
            let lines: Vec<_> = chunk
                .iter()
                .map(|&(code, text)| format!("<{code:04X}> <{:04X}>\n", u32::from(text)))
                .collect();
            format!("{} beginbfchar\n{}endbfchar\n", chunk.len(), lines.concat())
        })
        .collect();
    let program = format!(
        "/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /Text def /CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n{}endcmap end end",
        sections.concat()
    );
    stream("", program.as_bytes())
}

/// A file of a 200 by 200 page of two texts, an A each, in two fonts alike but for their `ToUnicode`.
///
/// The one at [`MANY`] has [`RANGES`] ranges, every one but A's and C's to X or Y, the one at [`FEW`] only A's and C's.
/// C has the highest code, so finding it passes every range (ISO 32000-2:2020, 9.7.4, 9.10.3).
fn two_fonts() -> Vec<u8> {
    let program: &[u8] = include_bytes!("../../corpus/fonts/sans.ttf");
    let ends = [(1, 'A'), (RANGES, 'C')];
    let codes: Vec<_> = (1..=RANGES)
        .zip(['X', 'Y'].into_iter().cycle())
        .map(|(code, filler)| match code {
            1 => (code, 'A'),
            RANGES => (code, 'C'),
            _ => (code, filler),
        })
        .collect();
    // Glyph 2 is A and glyph 4 C.
    let glyphs: Vec<_> = (0..=RANGES)
        .flat_map(|code| match code {
            1 => [0, 2],
            RANGES => [0, 4],
            _ => [0, 0],
        })
        .collect();
    let font = |text: u32| {
        format!(
            "<< /Type /Font /Subtype /Type0 /BaseFont /SLSans-Regular /Encoding /Identity-H \
             /DescendantFonts [7 0 R] /ToUnicode {text} 0 R >>"
        )
        .into_bytes()
    };
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] \
          /Resources << /Font << /F 5 0 R /G 6 0 R >> >> /Contents 4 0 R >>"
            .to_vec(),
        stream(
            "",
            b"BT /G 10 Tf 10 10 Td <0001> Tj ET BT /F 10 Tf 10 110 Td <0001> Tj ET",
        ),
        font(11),
        font(12),
        b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /SLSans-Regular /FontDescriptor 8 0 R \
          /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /DW 500 \
          /CIDToGIDMap 10 0 R >>"
            .to_vec(),
        b"<< /Type /FontDescriptor /FontName /SLSans-Regular /Flags 4 /FontBBox [0 0 900 800] /ItalicAngle 0 \
          /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 /FontFile2 9 0 R >>"
            .to_vec(),
        stream(&format!("/Length1 {}", program.len()), program),
        stream("", &glyphs),
        to_unicode(&codes),
        to_unicode(&ends),
    ];
    file("1.7", " \n", &objects)
}
