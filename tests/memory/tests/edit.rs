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
use starlightpdf_memory::{Made, allocated, peak};

/// A decoded limit: 4 MiB.
const DECODED: u64 = 1 << 22;

/// The box of [`alternating`]'s characters that change: the first of every three.
const EVERY: [u32; 4] = [20, 0, 1, 1600];

/// The box of the text whose font has few `ToUnicode` ranges in [`two_fonts`]: `x, y, width, height`.
const FEW: [u32; 4] = [0, 170, 200, 30];

/// Bytes of the name of [`alternating`]'s color space, which each switch back to it writes again.
const LABEL: usize = 32_000;

/// Characters of a line of [`paragraph`].
const LINE: usize = 127;

/// Lines of [`paragraph`].
const LINES: usize = 128;

/// The box of the text whose font has [`RANGES`] `ToUnicode` ranges in [`two_fonts`].
const MANY: [u32; 4] = [0, 70, 200, 30];

/// Marked-content sequences or drawings on a page of [`marked`] or [`drawn`].
const MARKS: usize = 2000;

/// Bytes of an entry or items of an array that many changes reach.
const MUCH: usize = 200_000;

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

/// Switches between changed and kept characters in [`alternating`].
const SWITCHES: usize = 1500;

/// Drawings of a form in a pattern.
const TILED: usize = 100;

/// How an edit ended.
struct Edited {
    /// The code it failed with.
    failed: Option<ErrorCode>,
    /// The most bytes it held.
    held: usize,
    /// The work units it charged.
    work: u64,
}

/// A page showing [`SWITCHES`] times three characters by `operators`, the first in [`EVERY`] and the others off it, in
/// a color space whose name takes [`LABEL`] bytes.
///
/// So with the first in a new color, the operators become that name [`SWITCHES`] times (ISO 32000-2:2020, 8.6.8, 9.4.4).
fn alternating(operators: usize) -> Vec<u8> {
    let label = "C".repeat(LABEL);
    let shown = "acb".repeat(SWITCHES.div_euclid(operators));
    let written = format!("T* ({shown})Tj ").repeat(operators);
    let content = format!("/{label} cs 0 0 0 sc BT /G 1 Tf 20 700 Td {written}ET");
    let resources = format!("/ColorSpace << /{label} /DeviceRGB >>");
    page(&content, &resources, "", "", &[])
}

/// What an edit reads of annotations it reads once, though [`MARKS`] entries of `Annots` lead to it.
///
/// Each of [`MUCH`] numbers, a unit at least: a highlight listed again and again, the last of its `QuadPoints` no
/// number; a square; `QuadPoints` that highlights share, damaged, then on text that moves; and an object that is no
/// number, but an element of each one's `Rect`, `QuadPoints` or `C` (ISO 32000-2:2020, 7.3.10, 12.5.2, 12.5.6.10).
///
/// # Errors
///
/// If an edit charges more or fails.
#[test]
fn annotations_are_read_once() -> Made<()> {
    let zeros = "0 ".repeat(MUCH);
    let damaged = format!("[{zeros}/X]");
    let covering = format!("[0 1600 800 1600 0 0 800 0 {zeros}]");
    let highlight = "<< /Type /Annot /Subtype /Highlight /Rect [0 0 800 1600] /QuadPoints 7 0 R >>";
    let square =
        format!("<< /Type /Annot /Subtype /Square /Rect [0 0 800 1600] /Note {damaged} >>");
    let element = |entries: &str| format!("<< /Type /Annot /Subtype /Highlight {entries} >>");
    let rect = element("/Rect [7 0 R 0 800 1600]");
    let quads = element("/Rect [0 0 800 1600] /QuadPoints [7 0 R 1600 800 1600 0 0 800 0]");
    let color = element("/Rect [0 0 800 1600] /AP << >> /C [7 0 R 1 1]");
    let again = "8 0 R ".repeat(MARKS);
    let each = references(8, MARKS);
    let bound = u64::try_from(MARKS.saturating_mul(MUCH))?;
    for (what, listed, array, annotations) in [
        ("a highlight", &again, &damaged, vec![highlight]),
        ("a square", &again, &damaged, vec![square.as_str()]),
        ("a damaged array", &each, &damaged, vec![highlight; MARKS]),
        ("an array", &each, &covering, vec![highlight; MARKS]),
        ("a Rect's element", &each, &damaged, vec![&rect; MARKS]),
        (
            "a QuadPoints' element",
            &each,
            &damaged,
            vec![&quads; MARKS],
        ),
        ("a C's element", &each, &damaged, vec![&color; MARKS]),
    ] {
        let mut objects = vec![
            format!("[{listed}]").into_bytes(),
            array.clone().into_bytes(),
        ];
        objects.extend(annotations.iter().map(|text| text.as_bytes().to_vec()));
        let shown = "BT /G 10 Tf 20 700 Td (aaa) Tj ET";
        let bytes = page(shown, "", "/Annots 6 0 R", "", &objects);
        let work = charged(&bytes, PAGE, "caaa").map_err(|error| format!("{what}: {error}"))?;
        if work > bound {
            return Err(format!("{work} units for {what}, over {bound}").into());
        }
    }
    Ok(())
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

/// A page of [`MARKS`] drawings of a form, each in a gray of its own, which its text that stays must keep, so that each
/// has a copy of its own; its resources hold a string of [`MUCH`] bytes.
fn drawn() -> Vec<u8> {
    let content: Vec<_> = (0..MARKS).map(|index| format!("{index} g /X Do")).collect();
    let form = stream(
        &format!(
            "/Type /XObject /Subtype /Form /BBox [0 0 800 1600] /Resources << /Font << /G 5 0 R >> \
             /Properties << /P << /Note ({}) >> >> >>",
            "N".repeat(MUCH)
        ),
        b"BT /G 1 Tf 20 700 Td (acb) Tj ET",
    );
    page(
        &content.join(" "),
        "/XObject << /X 6 0 R >>",
        "",
        "",
        &[form],
    )
}

/// Sets the text of `area`, `x, y, width, height`, of the page of the file `bytes`, opened under `limits`, to `text`.
///
/// # Errors
///
/// As [`edited`].
fn edit(bytes: &[u8], limits: &ResourcePolicyOptions, area: [u32; 4], text: &str) -> Made<Edited> {
    let mut options = EditTextOptions::default();
    options.text = Some(text.into());
    edited(bytes, limits, area, options)
}

/// Edits `area`, `x, y, width, height`, of the page of the file `bytes`, opened under `limits`, as `options` say.
///
/// # Errors
///
/// If the file does not open, or the document has changes after a failure or none after a success.
fn edited(
    bytes: &[u8],
    limits: &ResourcePolicyOptions,
    area: [u32; 4],
    mut options: EditTextOptions,
) -> Made<Edited> {
    let document = opened(bytes, limits)?;
    let page = document.page(&PageOptions::default())?;
    [options.x, options.y, options.width, options.height] = area.map(f64::from);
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

/// Annotations that follow the text take the work reading a page may, no less and no more.
///
/// Under a decoded limit of [`DECODED`] that is 2^24 units and 16 a byte, not the 2 a byte beside them that changed
/// content may take.
///
/// Each of 20 highlights has [`MARKS`] quadrilaterals on all of 1,000 characters, whose reading takes less than a unit a
/// byte of that limit (ISO 32000-2:2020, 12.5.6.10).
///
/// # Errors
///
/// If they take less or more, or the edit ends otherwise.
#[test]
fn following_ends_in_time() -> Made<()> {
    let text = "a".repeat(1000);
    let quads = "0 1600 800 1600 0 0 800 0 ".repeat(MARKS);
    let highlight = format!(
        "<< /Type /Annot /Subtype /Highlight /Rect [0 0 800 1600] /QuadPoints [{quads}] >>"
    );
    let listed = references(6, 20);
    let bytes = page(
        &format!("BT /G 1 Tf 20 700 Td ({text}) Tj ET"),
        "",
        &format!("/Annots [{listed}]"),
        "",
        &vec![highlight.into_bytes(); 20],
    );
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(DECODED);
    let edited = edit(&bytes, &limits, PAGE, &format!("c{text}"))?;
    let least = DECODED.saturating_mul(16).saturating_add(1 << 24_u32);
    let most = least.saturating_add(DECODED);
    if edited.failed != Some(ErrorCode::LimitExceeded) || !(least..=most).contains(&edited.work) {
        return Err(format!(
            "{:?} at {} units, not {least} to {most}",
            edited.failed, edited.work
        )
        .into());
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

/// An operator written anew is charged as it is made.
///
/// The text that sets its state back at each of [`SWITCHES`] counts against the work limit, a unit a byte, and the
/// memory budget, which the edit stays within but for [`SPARE`] and one more such text.
///
/// Without a limit it holds that text twice at most, in pieces and joined, and 4 KiB a character, by one operator or
/// many.
///
/// # Errors
///
/// If an edit holds more or ends otherwise.
#[test]
fn operators_are_charged() -> Made<()> {
    let written = u64::try_from(SWITCHES.saturating_mul(LABEL))?;
    let within = |operators: usize, limits: &ResourcePolicyOptions| -> Made<Edited> {
        edited(&alternating(operators), limits, EVERY, red())
    };
    let characters = u64::try_from(SWITCHES.saturating_mul(3))?;
    let twice = written
        .saturating_mul(2)
        .saturating_add(characters.saturating_mul(4096));
    for operators in [1, SWITCHES] {
        let done = within(operators, &ResourcePolicyOptions::default())?;
        if done.failed.is_some() || u64::try_from(done.held)? > twice {
            return Err(
                format!("{:?}, {} bytes held by {operators}", done.failed, done.held).into(),
            );
        }
    }
    let mut limits = ResourcePolicyOptions::default();
    let half = written.div_euclid(2);
    limits.work_limit = Some(half);
    let worked = within(1, &limits)?;
    if worked.failed != Some(ErrorCode::LimitExceeded) {
        return Err(format!("{:?} at {half} units", worked.failed).into());
    }
    // Charged once made, all of it would be held.
    if u64::try_from(worked.held)? > written {
        return Err(format!("{} bytes held at {half} units", worked.held).into());
    }
    let budget = written.div_euclid(3);
    limits = ResourcePolicyOptions::default();
    limits.memory_budget = Some(budget);
    let bound = budget
        .saturating_add(SPARE)
        .saturating_add(u64::try_from(LABEL)?);
    for operators in [1, SWITCHES] {
        let done = within(operators, &limits)?;
        let failed = done.failed == Some(ErrorCode::BudgetExceeded);
        if !failed || u64::try_from(done.held)? > bound {
            let (code, held) = (done.failed, done.held);
            return Err(format!("{code:?}, {held} bytes held by {operators} at {budget}").into());
        }
    }
    Ok(())
}

/// A file of a page of `content`, with `resources` and `entries` of its own and `catalog` those of the catalog, then
/// `others`, objects 6 on.
///
/// Its font G shows a 0.5, b -100.5 and c 100 sizes wide.
fn page(
    content: &str,
    resources: &str,
    entries: &str,
    catalog: &str,
    others: &[Vec<u8>],
) -> Vec<u8> {
    let first = [
        format!("<< /Type /Catalog /Pages 2 0 R {catalog} >>").into_bytes(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 800 1600] /Contents 4 0 R {entries} \
             /Resources << /Font << /G 5 0 R >> {resources} >> >>"
        )
        .into_bytes(),
        stream("", content.as_bytes()),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding /FirstChar 97 \
          /LastChar 99 /Widths [500 -100500 100000] >>"
            .to_vec(),
    ];
    file("1.7", " \n", &[&first, others].concat())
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

/// Options that set the text in red.
fn red() -> EditTextOptions {
    let mut options = EditTextOptions::default();
    options.color = Some("#f00".into());
    options
}

/// References to `count` objects from `first` on.
fn references(first: usize, count: usize) -> String {
    let each: Vec<_> = (first..)
        .take(count)
        .map(|number| format!("{number} 0 R"))
        .collect();
    each.join(" ")
}

/// The resources a copy adds to are copied once.
///
/// Of [`MARKS`] property lists that lose their `ActualText`, not all are copied again for each; and for each form
/// copied their bytes are charged as work and held of the memory budget (ISO 32000-2:2020, 7.8.3, 8.10, 14.9.4).
///
/// A name and its list take 32 bytes at least.
///
/// # Errors
///
/// If an edit allocates more or ends otherwise.
#[test]
fn resources_are_copied_once() -> Made<()> {
    let lists: Vec<_> = (0..MARKS)
        .map(|index| format!("/P{index} << /ActualText (a) >>"))
        .collect();
    let content: Vec<_> = (0..MARKS)
        .map(|index| format!("/Span /P{index} BDC BT /G 10 Tf 20 700 Td (a) Tj ET EMC"))
        .collect();
    let resources = format!("/Properties << {} >>", lists.join(" "));
    let bytes = page(&content.join(" "), &resources, "", "", &[]);
    let total = whole(&bytes)?;
    let bound = MARKS.saturating_mul(MARKS).saturating_mul(32);
    if total > bound {
        return Err(format!("{total} bytes allocated for {MARKS} lists, over {bound}").into());
    }
    let mut limits = ResourcePolicyOptions::default();
    // Read, then copied.
    let copied = u64::try_from(MARKS.saturating_mul(MUCH).saturating_mul(2))?;
    limits.work_limit = Some(copied);
    let forms = drawn();
    let worked = edited(&forms, &limits, EVERY, red())?.failed;
    if worked != Some(ErrorCode::LimitExceeded) {
        return Err(format!("{worked:?} at {copied} units").into());
    }
    limits = ResourcePolicyOptions::default();
    limits.memory_budget = Some(ROOMY);
    let done = edited(&forms, &limits, EVERY, red())?;
    let (failed, held) = (done.failed, done.held);
    // What is made before it is charged: a copy or two.
    let most = ROOMY.saturating_add(SPARE.saturating_mul(4));
    if failed != Some(ErrorCode::BudgetExceeded) || u64::try_from(held)? > most {
        return Err(format!("{failed:?}, {held} bytes held at {ROOMY}").into());
    }
    Ok(())
}

/// What sets a state back is held of the memory budget while kept.
///
/// At each of [`MARKS`] `q`, a parameter `gs` sets; at each of [`SWITCHES`], a color space's name of [`LABEL`] bytes
/// (ISO 32000-2:2020, 8.4.2, 8.4.5, 8.6.8).
///
/// # Errors
///
/// If an edit holds more or ends otherwise.
#[test]
fn saved_states_are_charged() -> Made<()> {
    let label = "C".repeat(LABEL);
    let mut limits = ResourcePolicyOptions::default();
    let budget = u64::try_from(LABEL.saturating_mul(100))?;
    limits.memory_budget = Some(budget);
    let bound = budget.saturating_add(SPARE);
    for (state, resources) in [
        (
            "/S gs q ".repeat(MARKS),
            format!("/ExtGState << /S << /HT ({}) >> >>", "N".repeat(4000)),
        ),
        (
            format!("/{label} cs q ").repeat(SWITCHES),
            format!("/ColorSpace << /{label} /DeviceRGB >>"),
        ),
    ] {
        let content = format!("{state}BT /G 1 Tf 20 700 Td (acb) Tj ET");
        let bytes = page(&content, &resources, "", "", &[]);
        let done = edited(&bytes, &limits, EVERY, red())?;
        let (failed, held) = (done.failed, done.held);
        if failed != Some(ErrorCode::BudgetExceeded) || u64::try_from(held)? > bound {
            return Err(format!("{failed:?}, {held} bytes held at {budget}").into());
        }
    }
    Ok(())
}

/// Structure is read once an edit, not again for each change.
///
/// Neither the parent of [`MARKS`] elements that lose their `ActualText`, nor the parent tree's array that [`MARKS`]
/// copies of a form lead to, each of [`MUCH`] items (ISO 32000-2:2020, 14.7.2, 14.7.5.4).
///
/// An item takes a byte at least.
///
/// # Errors
///
/// If an edit allocates more or fails.
#[test]
fn structure_is_read_once() -> Made<()> {
    let nulls = " null".repeat(MUCH);
    let catalog = "/MarkInfo << /Marked true >> /StructTreeRoot 6 0 R";
    let content: Vec<_> = (0..MARKS)
        .map(|index| format!("/P << /MCID {index} >> BDC BT /G 10 Tf 20 700 Td (a) Tj ET EMC"))
        .collect();
    let elements: Vec<_> = (0..MARKS)
        .map(|index| format!("{} 0 R", index.saturating_add(9)))
        .collect();
    let mut objects = vec![
        b"<< /Type /StructTreeRoot /ParentTree << /Nums [0 7 0 R] >> /K 8 0 R >>".to_vec(),
        format!("[{}]", elements.join(" ")).into_bytes(),
        format!(
            "<< /Type /StructElem /S /Document /P 6 0 R /ActualText (a) /K [{}{nulls}] >>",
            elements.join(" ")
        )
        .into_bytes(),
    ];
    objects.extend((0..MARKS).map(|index| {
        format!("<< /Type /StructElem /S /Span /P 8 0 R /Pg 3 0 R /K {index} >>").into_bytes()
    }));
    let one_parent = page(
        &content.join(" "),
        "",
        "/StructParents 0",
        catalog,
        &objects,
    );
    let form = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 800 1600] /StructParents 0 /Resources << /Font << /G 5 0 R >> >>",
        b"/P << /MCID 0 >> BDC BT /G 10 Tf 20 700 Td (a) Tj ET EMC",
    );
    let one_array = page(
        &"q /X Do Q ".repeat(MARKS),
        "/XObject << /X 9 0 R >>",
        "",
        catalog,
        &[
            b"<< /Type /StructTreeRoot /ParentTree << /Nums [0 7 0 R] >> /K 8 0 R >>".to_vec(),
            format!("[8 0 R{nulls}]").into_bytes(),
            b"<< /Type /StructElem /S /P /P 6 0 R /K << /Type /MCR /Stm 9 0 R /Pg 3 0 R /MCID 0 >> >>".to_vec(),
            form,
        ],
    );
    let bound = MARKS.saturating_mul(MUCH);
    for (what, bytes) in [("parent", one_parent), ("array", one_array)] {
        let total = whole(&bytes)?;
        if total > bound {
            return Err(format!("{total} bytes allocated for one {what}, over {bound}").into());
        }
    }
    Ok(())
}

/// A tiling pattern's data is charged as work for each copy, compressing it too: 4 units a byte at least.
///
/// Each of [`TILED`] drawings of a form, in a line width of its own, needs a copy of the pattern its text that stays is
/// painted with, whose data takes [`MUCH`] bytes (ISO 32000-2:2020, 8.7.3.1).
///
/// # Errors
///
/// If an edit charges less or ends otherwise.
#[test]
fn tiles_are_charged() -> Made<()> {
    let drawings: Vec<_> = (1..=TILED)
        .map(|width| format!("{width} w /X Do"))
        .collect();
    let form = stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 800 1600] /Resources << /Font << /G 5 0 R >> >>",
        b"BT /G 1 Tf 20 700 Td (acb) Tj ET",
    );
    let tile = stream(
        "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 1 1] /XStep 1 /YStep 1 /Resources << >>",
        "0 g ".repeat(MUCH.div_euclid(4)).as_bytes(),
    );
    let bytes = page(
        &format!("/Pattern cs /P scn {}", drawings.join(" ")),
        "/XObject << /X 6 0 R >> /Pattern << /P 7 0 R >>",
        "",
        "",
        &[form, tile],
    );
    let limit = u64::try_from(TILED.saturating_mul(MUCH).saturating_mul(4))?;
    let mut limits = ResourcePolicyOptions::default();
    limits.work_limit = Some(limit);
    let failed = edited(&bytes, &limits, EVERY, red())?.failed;
    if failed != Some(ErrorCode::LimitExceeded) {
        return Err(format!("{failed:?} at {limit} units").into());
    }
    Ok(())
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

/// The bytes that removing all text of the page of the file `bytes` allocates in all.
///
/// # Errors
///
/// If it fails.
fn whole(bytes: &[u8]) -> Made<usize> {
    let document = opened(bytes, &ResourcePolicyOptions::default())?;
    let page = document.page(&PageOptions::default())?;
    let mut options = EditTextOptions::default();
    [options.x, options.y, options.width, options.height] = PAGE.map(f64::from);
    options.text = Some(String::new());
    let (result, total) = allocated(|| page.edit_text(&options));
    result?;
    Ok(total)
}
