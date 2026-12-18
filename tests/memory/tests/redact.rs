//! Work and memory of redacting images.

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;

use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind};
use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::edit::ApplyRedactionsOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::objects::{ObjectId, ObjectOptions, StreamDataOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::{ErrorCode, PdfError};
use starlightpdf_memory::{Made, pdf, peak, policy, zlib_runs};

/// Black run codes of 0 to 16 (ITU-T T.4, Table 2/T.4).
const BLACK: [&str; 17] = [
    "0000110111",
    "010",
    "11",
    "10",
    "011",
    "0011",
    "0010",
    "00011",
    "000101",
    "000100",
    "0000100",
    "0000101",
    "0000111",
    "00000100",
    "00000111",
    "000011000",
    "0000010111",
];

/// Columns of [`PATTERN`].
const COLUMNS: u32 = 64;

/// The mark of the fax images, `x, y, width, height` in samples from the bottom left.
const FAX_MARK: [u32; 4] = [16, 256, 16, 512];

/// Marks of the many.
const MARKS: u32 = 64;

/// Rows of black, each bit a column from the highest, repeated down a fax image: runs of at most 16, coded in every
/// mode (ITU-T T.4, 4.2.1.3.2) in fewer bits than their samples.
const PATTERN: [u64; 8] = [
    0x03FF_003F_F003_FF00,
    0x01FF_00FF_F81F_FF00,
    0x3FC0_0FFC_3C00_FFF0,
    0x080F_FFC0_00FF_F000,
    0x0003_0003_0003_0000,
    0xFFF0_0FFF_00FF_F00F,
    0xE0FF_03FF_C00F_F000,
    0x0180_0180_0180_0180,
];

/// Rows of a fax image.
const ROWS: u32 = 1024;

/// Samples along each side of the image.
const SIDE: u32 = 100;

/// Rows of a fax image one column wide.
const TALL: u32 = 0x1_0000;

/// Vertical mode codes of `a1` from 3 left of `b1` to 3 right (ITU-T T.4, Table 4/T.4).
const VERTICAL: [&str; 7] = ["0000010", "000010", "010", "1", "011", "000011", "0000011"];

/// White run codes of 0 to 16 (ITU-T T.4, Table 2/T.4).
const WHITE: [&str; 17] = [
    "00110101", "000111", "0111", "1000", "1011", "1100", "1110", "1111", "10011", "10100",
    "00111", "01000", "001000", "000011", "110100", "110101", "101010",
];

/// The bytes of `code`, its `0`s and `1`s from the high bit on, the last byte padded with `0`s.
fn bytes(code: &str) -> Vec<u8> {
    let ones: Vec<bool> = code.chars().map(|bit| bit == '1').collect();
    ones.chunks(8)
        .map(|byte| {
            (0_u32..8).zip(byte).fold(0_u8, |found, (at, one)| {
                found | u8::from(*one).wrapping_shl(7_u32.saturating_sub(at))
            })
        })
        .collect()
}

/// The columns where a row of [`PATTERN`] changes colour, white before the first (ITU-T T.4, 4.2.1.3.1).
fn changes(row: u64) -> Vec<i64> {
    let (mut before, mut found) = (false, Vec::new());
    for column in 0..COLUMNS {
        let black = row.wrapping_shl(column) & 0x8000_0000_0000_0000 != 0;
        if black != before {
            found.push(i64::from(column));
            before = black;
        }
    }
    found
}

/// `rows` rows of [`PATTERN`] coded under `K` `parameter` (ISO 32000-2:2020, Table 11), each from a byte when
/// `aligned`.
///
/// 1-D (ITU-T T.4, 4.1) where `K` is 0, and every `K`th row from the first where above, after a tag bit 1 or 0 (T.4,
/// 4.2.1); else 2-D below the row before, the first below white (T.4, 4.2; T.6, 2.2).
///
/// # Errors
///
/// On a run past the tables.
fn coded(parameter: i32, aligned: bool, rows: u32) -> Made<String> {
    let every = u32::try_from(parameter).ok();
    let (mut code, mut above) = (String::new(), Vec::new());
    for row in 0..rows {
        let line = changes(pattern(row)?);
        while aligned && !code.len().is_multiple_of(8) {
            code.push('0');
        }
        let flat = every.is_some_and(|period| period == 0 || row.is_multiple_of(period));
        if every.is_some_and(|period| period > 0) {
            code.push(if flat { '1' } else { '0' });
        }
        if flat {
            runs(&mut code, &line)?;
        } else {
            two_d(&mut code, &above, &line)?;
        }
        above = line;
    }
    Ok(code)
}

/// A file of an image of [`COLUMNS`] by `rows` samples, coded `CCITTFaxDecode` under `parameters` as `data`, filling
/// its page of as many points (ISO 32000-2:2020, 7.4.6).
fn fax_file(parameters: &str, rows: u32, data: &[u8]) -> Vec<u8> {
    let entries = format!(
        "/Filter /CCITTFaxDecode /DecodeParms << {parameters} /Columns {COLUMNS} /Rows {rows} /EndOfBlock false >>"
    );
    image_file([COLUMNS, rows], [COLUMNS, rows], &entries, data)
}

/// Under a decoded limit of their samples, white Flate-coded and CCITT images of [`COLUMNS`] by [`ROWS`] redact and
/// one row more fails `LimitExceeded` (ISO 32000-2:2020, 7.4.4, 7.4.6).
///
/// # Errors
///
/// If a file cannot be made or a redaction does not end as expected.
#[test]
fn fax_image_past_the_decoded_limit_fails_as_flate_does() -> Made<()> {
    for rows in [ROWS, ROWS.saturating_add(1)] {
        let expected = if rows == ROWS {
            Ok(())
        } else {
            Err(ErrorCode::LimitExceeded)
        };
        let size = [COLUMNS, rows];
        let flate = image_file(
            size,
            size,
            "/Filter /FlateDecode",
            &zlib_runs(&[(0xFF, samples(rows))])?,
        );
        // Every row V0 below a white reference row (ITU-T T.6, 2.2).
        let fax = fax_file(
            "/K -1",
            rows,
            &vec![0xFF; usize::try_from(rows.div_ceil(8))?],
        );
        let limits = policy(samples(ROWS))?;
        for (name, file) in [("Flate", flate), ("CCITT", fax)] {
            let found = redacted(file, Some(&limits), false, FAX_MARK)
                .map(drop)
                .map_err(|error| error.code());
            if found != expected {
                return Err(format!("{name} image of {rows} rows: {found:?}").into());
            }
        }
    }
    Ok(())
}

/// A file of one page of `page` points that a grey image of `size` samples of 1 bit, of `entries` and `data`, fills
/// (ISO 32000-2:2020, 8.9.5).
fn image_file(
    [width, height]: [u32; 2],
    [across, up]: [u32; 2],
    entries: &str,
    data: &[u8],
) -> Vec<u8> {
    let content = format!("q {across} 0 0 {up} 0 0 cm /I Do Q");
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {across} {up}] /Resources << /XObject << /I 5 0 R >> >> \
             /Contents 4 0 R >>"
        )
        .into_bytes(),
        pdf::stream("", content.as_bytes()),
        pdf::stream(
            &format!(
                "/Type /XObject /Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceGray \
                 /BitsPerComponent 1 {entries}"
            ),
            data,
        ),
    ];
    pdf::file("1.7", " \n", &objects)
}

/// The samples of the first `XObject` of `document`'s first page's resources, its filters undone.
///
/// # Errors
///
/// If a call fails or the page names no `XObject`.
fn kept(document: &Document) -> Made<Vec<u8>> {
    let mut page = ObjectOptions::default();
    page.id = document.page(&PageOptions::default())?.id()?;
    let text = document.object(&page)?;
    let mut words = text
        .split_once("/XObject << ")
        .ok_or("no XObject")?
        .1
        .split_whitespace()
        .skip(1);
    let mut id = ObjectId::default();
    id.number = words.next().ok_or("no number")?.parse()?;
    id.generation = words.next().ok_or("no generation")?.parse()?;
    let mut options = StreamDataOptions::default();
    options.id = id;
    options.decode = true;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    document.stream_data(&sink, &options)?;
    Ok(sink.take_bytes()?)
}

/// Whether the sample at `column` of `row` of `data`, 1-bit samples [`COLUMNS`] a row, is 1.
fn one(data: &[u8], row: u32, column: u32) -> Option<bool> {
    let at = row
        .checked_mul(COLUMNS.div_ceil(8))?
        .checked_add(column.checked_div(8)?)?;
    Some(
        data.get(usize::try_from(at).ok()?)?
            .wrapping_shl(column & 7)
            & 0x80
            != 0,
    )
}

/// `rows` rows of [`PATTERN`] as a CCITT filter gives them, black 1 if `black_is_1`, else 0 (ISO 32000-2:2020,
/// Table 11).
///
/// # Errors
///
/// Never in practice.
fn packed(rows: u32, black_is_1: bool) -> Made<Vec<u8>> {
    let mut found = Vec::new();
    for row in 0..rows {
        let black = pattern(row)?;
        let bits = if black_is_1 { black } else { !black };
        for shift in (0..8_u32).rev() {
            found.push(u8::try_from(
                bits.wrapping_shr(shift.saturating_mul(8)) & 0xFF,
            )?);
        }
    }
    Ok(found)
}

/// Row `row` of [`PATTERN`].
///
/// # Errors
///
/// Never in practice.
fn pattern(row: u32) -> Made<u64> {
    let at = usize::try_from(row)?
        .checked_rem(PATTERN.len())
        .ok_or("no pattern")?;
    Ok(*PATTERN.get(at).ok_or("no row")?)
}

/// A file of one 400 by 400 page showing a grey image of [`SIDE`] by [`SIDE`] samples turned by 3-4-5
/// (ISO 32000-2:2020, 7.5, 8.9.4, 8.9.5).
///
/// So the box in samples of a level mark holds most samples the mark misses.
fn pdf() -> Vec<u8> {
    let content = "q 120 160 -160 120 200 0 cm /I Do Q";
    let samples = vec![0_u8; usize::try_from(SIDE.saturating_mul(SIDE)).unwrap_or_default()];
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 400] /Resources << /XObject << /I 5 0 R >> >> \
          /Contents 4 0 R >>"
            .to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        [
            format!(
                "<< /Type /XObject /Subtype /Image /Width {SIDE} /Height {SIDE} /ColorSpace /DeviceGray \
                 /BitsPerComponent 8 /Length {} >>\nstream\n",
                samples.len()
            )
            .as_bytes(),
            &samples,
            b"\nendstream",
        ]
        .concat(),
    ];
    pdf::file("1.7", " \n", &objects)
}

/// `file` opened under `limits`, if given, and `strict`, its first page's mark at `mark`, `x, y, width, height`,
/// applied (ISO 32000-2:2020, 12.5.6.23).
///
/// # Errors
///
/// If opening, marking or applying the mark fails.
fn redacted(
    file: Vec<u8>,
    limits: Option<&ResourcePolicy>,
    strict: bool,
    mark: [u32; 4],
) -> Result<Document, PdfError> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    let mut options = OpenOptions::default();
    options.strict = strict;
    let document = Document::open(&Source::from_bytes(&source)?, limits, &options)?;
    let mut adding = AddAnnotationOptions::default();
    adding.kind = AnnotationKind::Redact;
    [adding.x, adding.y, adding.width, adding.height] = mark.map(f64::from);
    drop(
        document
            .page(&PageOptions::default())?
            .add_annotation(None, &adding)?,
    );
    document.apply_redactions(None, &ApplyRedactionsOptions::default())?;
    Ok(document)
}

/// In the copy every sample no mark meets is the source's (ISO 32000-2:2020, 7.4.6, Table 11).
///
/// For `K` below, at and above 0, `BlackIs1` true and false and `EncodedByteAlign` true, under a decoded limit of the
/// samples.
///
/// # Errors
///
/// If a file cannot be made, the redaction fails or a sample differs.
#[test]
fn redacted_fax_image_keeps_samples_no_mark_meets() -> Made<()> {
    for (parameter, black_is_1, aligned) in [
        (-1_i32, false, false),
        (0_i32, true, true),
        (4_i32, false, false),
    ] {
        let parameters =
            format!("/K {parameter} /BlackIs1 {black_is_1} /EncodedByteAlign {aligned}");
        let file = fax_file(&parameters, ROWS, &bytes(&coded(parameter, aligned, ROWS)?));
        let copy = kept(&redacted(
            file,
            Some(&policy(samples(ROWS))?),
            false,
            FAX_MARK,
        )?)?;
        unmarked_same(&copy, &packed(ROWS, black_is_1)?)
            .map_err(|error| format!("K {parameter}: {error}"))?;
    }
    Ok(())
}

/// CCITT data short or damaged: outside strict the copy keeps the rows decoded, the rest white, and warns; under
/// strict it is malformed (ISO 32000-2:2020, 7.4.6).
///
/// Group 4 data of the first 512 of [`ROWS`] rows, then nothing, or a row whose last run passes [`COLUMNS`], which
/// strict refuses and a lenient decoder ends at the last column, and the rest below it; under a decoded limit of the
/// samples.
///
/// # Errors
///
/// If a file cannot be made or a redaction does not end as expected.
#[test]
fn redacted_fax_image_short_or_damaged_keeps_todays_result() -> Made<()> {
    let short = coded(-1, false, 512)?;
    let mut white = packed(512, false)?;
    white.resize(usize::try_from(samples(ROWS))?, 0xFF);
    // Horizontal modes of runs ending at 16, 32, 48, 58, 68 and 70 (ITU-T T.6, 2.2.3): ended at 64, row 512 is
    // white to 16, black to 32, white to 48, black to 58 and white.
    let mut damaged = short.clone();
    for (light, dark) in [(16, 16), (16, 10), (10, 2)] {
        damaged.push_str("001");
        run(&mut damaged, false, light)?;
        run(&mut damaged, true, dark)?;
    }
    let mut above = vec![16, 32, 48, 58];
    for row in 513..ROWS {
        let line = changes(pattern(row)?);
        two_d(&mut damaged, &above, &line)?;
        above = line;
    }
    let mut lenient = packed(ROWS, false)?;
    lenient
        .get_mut(4096..4104)
        .ok_or("no row 512")?
        .copy_from_slice(&[0xFF, 0xFF, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x3F]);
    let limits = policy(samples(ROWS))?;
    for (name, code, expected) in [("short", short, white), ("damaged", damaged, lenient)] {
        let file = fax_file("/K -1", ROWS, &bytes(&code));
        let document = redacted(file.clone(), Some(&limits), false, FAX_MARK)?;
        unmarked_same(&kept(&document)?, &expected).map_err(|error| format!("{name}: {error}"))?;
        let warnings = document.warnings()?;
        let mut warned = false;
        while let Some(deviation) = warnings.next()? {
            warned |= deviation.clause == "ISO 32000-2:2020, 7.4.6";
        }
        if !warned {
            return Err(format!("{name}: no 7.4.6 warning").into());
        }
        let strict = redacted(file, Some(&limits), true, FAX_MARK)
            .err()
            .map(|error| error.code());
        if strict != Some(ErrorCode::Malformed) {
            return Err(format!("{name} under strict: {strict:?}").into());
        }
    }
    Ok(())
}

/// Each row of a fax image is charged, white for data missing too.
///
/// Under a work limit of 8 units a row, a white image of 1 by [`TALL`] samples coded in no data fails `LimitExceeded`
/// and one an eighth as tall redacts.
///
/// # Errors
///
/// If a redaction does not end as expected.
#[test]
fn redacting_a_fax_image_charges_each_row() -> Made<()> {
    let mut options = ResourcePolicyOptions::default();
    options.work_limit = Some(u64::from(TALL).saturating_mul(8));
    let limits = ResourcePolicy::new(&options)?;
    for rows in [TALL >> 3_u32, TALL] {
        let file = image_file(
            [1, rows],
            [100, 100],
            &format!("/Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns 1 /Rows {rows} >>"),
            &[],
        );
        let found = redacted(file, Some(&limits), false, [10, 10, 1, 1])
            .map(drop)
            .map_err(|error| error.code());
        let expected = if rows == TALL {
            Err(ErrorCode::LimitExceeded)
        } else {
            Ok(())
        };
        if found != expected {
            return Err(format!("{rows} rows: {found:?}").into());
        }
    }
    Ok(())
}

/// Redacting a mark across part of a white Group 4 image of 65,536 by 40,000, 312.5 MiB of samples, peaks below
/// 4 MiB (ISO 32000-2:2020, 7.4.6, 12.5.6.23).
///
/// # Errors
///
/// If the redaction fails or peaks at 4 MiB or more.
#[test]
fn redacting_a_large_fax_image_is_bounded() -> Made<()> {
    // Every row V0 below a white reference row: white (ITU-T T.6, 2.2).
    let file = image_file(
        [0x0001_0000, 40_000],
        [1000, 1000],
        "/Filter /CCITTFaxDecode /DecodeParms << /K -1 /Columns 65536 /Rows 40000 >>",
        &vec![0xFF; 5_000],
    );
    let (result, top) = peak(|| redacted(file, None, false, [100, 100, 10, 10]).map(drop));
    result?;
    if top >= 0x40_0000 {
        return Err(format!("peak {top}").into());
    }
    Ok(())
}

/// Each test of a sample against a mark's area is charged, so the work grows with the samples times the marks whose
/// box holds them.
///
/// [`MARKS`] marks take at least one unit per sample and mark more than one does, 14,976,847 measured, where
/// charging only each sample took 119,983.
///
/// # Errors
///
/// If [`work`] fails or the marks add less than one unit per sample and mark more than one.
#[test]
fn redaction_charges_each_test_of_a_sample_against_a_mark() -> Result<(), Box<dyn Error>> {
    let many = work(MARKS)?;
    let one = work(1)?;
    let added = many.saturating_sub(one);
    let least = u64::from(
        SIDE.saturating_mul(SIDE)
            .saturating_mul(MARKS.saturating_sub(1)),
    );
    if added < least {
        return Err(format!("{added} units more for {MARKS} marks, under {least}").into());
    }
    Ok(())
}

/// Codes a run of `length` of black if `black`, else white (ITU-T T.4, 4.1.1).
///
/// # Errors
///
/// On a run past the tables.
fn run(code: &mut String, black: bool, length: i64) -> Made<()> {
    let table = if black { &BLACK } else { &WHITE };
    code.push_str(
        table
            .get(usize::try_from(length)?)
            .ok_or("a run past the tables")?,
    );
    Ok(())
}

/// Codes a row changing colour at `line` one-dimensionally: its runs, white first (ITU-T T.4, 4.1.1).
///
/// # Errors
///
/// On a run past the tables.
fn runs(code: &mut String, line: &[i64]) -> Made<()> {
    let (mut from, mut black) = (0, false);
    for &at in line.iter().chain([&i64::from(COLUMNS)]) {
        run(code, black, at.saturating_sub(from))?;
        (from, black) = (at, !black);
    }
    Ok(())
}

/// The bytes of `rows` rows of [`COLUMNS`] 1-bit samples.
fn samples(rows: u32) -> u64 {
    u64::from(rows).saturating_mul(u64::from(COLUMNS.div_ceil(8)))
}

/// Codes a row changing colour at `line` two-dimensionally below one changing at `above` (ITU-T T.4, 4.2.1.3).
///
/// # Errors
///
/// On a run past the tables.
fn two_d(code: &mut String, above: &[i64], line: &[i64]) -> Made<()> {
    let end = i64::from(COLUMNS);
    let next =
        |list: &[i64], after: i64| list.iter().copied().find(|&at| at > after).unwrap_or(end);
    let (mut a0, mut black) = (-1_i64, false);
    while a0 < end {
        let (a1, b1) = (
            next(line, a0),
            // The first change to the colour not `a0`'s: changes to black come first.
            above
                .iter()
                .zip([false, true].into_iter().cycle())
                .find(|&(&at, to_white)| at > a0 && to_white == black)
                .map_or(end, |(&at, _)| at),
        );
        let (a2, b2) = (next(line, a1), next(above, b1));
        let vertical = usize::try_from(a1.saturating_sub(b1).saturating_add(3))
            .ok()
            .and_then(|at| VERTICAL.get(at));
        if b2 < a1 {
            code.push_str("0001");
            a0 = b2;
        } else if let Some(mode) = vertical {
            code.push_str(mode);
            (a0, black) = (a1, !black);
        } else {
            code.push_str("001");
            run(code, black, a1.saturating_sub(a0.max(0)))?;
            run(code, !black, a2.saturating_sub(a1))?;
            a0 = a2;
        }
    }
    Ok(())
}

/// Fails unless each sample of `copy` that [`FAX_MARK`], widened by a sample, does not meet is that of `source`.
///
/// # Errors
///
/// At the first sample that differs.
fn unmarked_same(copy: &[u8], source: &[u8]) -> Made<()> {
    if copy.len() != source.len() {
        return Err(format!("{} bytes, not {}", copy.len(), source.len()).into());
    }
    let rows = u32::try_from(source.len())?
        .checked_div(COLUMNS.div_ceil(8))
        .ok_or("no rows")?;
    let [x, y, width, height] = FAX_MARK;
    // Whether the sample from `at` to `at + 1`, widened by 1, meets `from` to `from + length`.
    let near = |at: u32, from: u32, length: u32| {
        at.saturating_add(2) >= from && at <= from.saturating_add(length).saturating_add(1)
    };
    for row in 0..rows {
        // Row 0 is at the top (ISO 32000-2:2020, 8.9.5).
        let up = rows.saturating_sub(1).saturating_sub(row);
        for column in 0..COLUMNS {
            if !(near(column, x, width) && near(up, y, height))
                && one(copy, row, column) != one(source, row, column)
            {
                return Err(format!("sample {column} of row {row} differs").into());
            }
        }
    }
    Ok(())
}

/// The work units applying `marks` level marks, each 1 high and across the page, 4 apart, charges.
///
/// # Errors
///
/// If opening, marking or applying the marks fails.
fn work(marks: u32) -> Result<u64, Box<dyn Error>> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(pdf());
    let document = Document::open(
        &Source::from_bytes(&options)?,
        None,
        &OpenOptions::default(),
    )?;
    let page = document.page(&PageOptions::default())?;
    for mark in 0..marks {
        let mut adding = AddAnnotationOptions::default();
        adding.kind = AnnotationKind::Redact;
        [adding.x, adding.y, adding.width, adding.height] = [
            0.0_f64,
            f64::from(mark.saturating_mul(4).saturating_add(100)),
            400.0_f64,
            1.0_f64,
        ];
        drop(page.add_annotation(None, &adding)?);
    }
    let start = starlightpdf::work_spent();
    document.apply_redactions(None, &ApplyRedactionsOptions::default())?;
    Ok(starlightpdf::work_spent().saturating_sub(start))
}
