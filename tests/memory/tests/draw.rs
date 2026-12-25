//! Work and memory of drawing on pages.

extern crate alloc;

use alloc::sync::Arc;

use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::drawing::DrawPathOptions;
use starlightpdf::edit::StampOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf_memory::pdf::{file, stream};
use starlightpdf_memory::{Made, peak};

/// Most bytes stamping may hold: [`BUDGET`] and a quarter for the page it works on.
const BOUND: usize = 0x14_0000;

/// The memory budget of stamping, 1 MiB.
const BUDGET: u64 = 1 << 20;

/// Digits of a comment in the content.
const DIGITS: u32 = 0x4_0000;

/// Content copied for a `Q` without its `q` is charged for its compression, once however often it is listed
/// (ISO 32000-2:2020, 7.8.2, 8.4.2).
///
/// Random digits take more than 4 units a byte at 5 ns a unit, and reading them again less.
///
/// # Errors
///
/// If a draw fails or charges otherwise.
#[test]
fn copied_content_is_charged_once() -> Made<()> {
    let copying = |times| -> Made<u64> { Ok(work("Q", times)?.saturating_sub(work("n", times)?)) };
    let (once, thrice) = (copying(1)?, copying(3)?);
    let digits = u64::from(DIGITS);
    if once > digits.saturating_mul(4) && thrice < once.saturating_add(digits) {
        Ok(())
    } else {
        Err(format!("{once} units once, {thrice} thrice").into())
    }
}

/// The source of `bytes`.
///
/// # Errors
///
/// As [`Source::from_bytes`].
fn source(bytes: &[u8]) -> Made<Source> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(bytes.to_vec());
    Ok(Source::from_bytes(&options)?)
}

/// Stamping holds no more than the memory budget (ISO 32000-2:2020, 7.8.2, 7.8.3).
///
/// Each page gets a copy of the content streams or fonts all share, over 1 MiB in all; one page stamped 400 times
/// needs one copy of both, and 1.6 MB for a text of 4,096 characters.
///
/// # Errors
///
/// If a stamp holds more, or does not fail `BudgetExceeded`, the document unchanged, where it would.
#[test]
fn stamping_keeps_within_the_budget() -> Made<()> {
    let contents: &[u8] = include_bytes!("../../corpus/stamp/contents-shared.pdf");
    let fonts: &[u8] = include_bytes!("../../corpus/stamp/fonts-shared.pdf");
    let long = "A".repeat(4_096);
    let mut limits = ResourcePolicyOptions::default();
    limits.memory_budget = Some(BUDGET);
    let mut wrong = Vec::new();
    for (name, bytes, once, text, fits) in [
        ("contents", contents, false, "A", false),
        ("fonts", fonts, false, "A", false),
        ("one page", contents, true, "A", true),
        ("text", fonts, true, long.as_str(), false),
    ] {
        let policy = ResourcePolicy::new(&limits)?;
        let document = Document::open(&source(bytes)?, Some(&policy), &OpenOptions::default())?;
        let mut options = StampOptions::default();
        options.pages = once.then(|| vec![0; 400]);
        options.text = text.into();
        options.under = true;
        let (stamped, held) = peak(|| document.stamp(None, None, &options));
        let failed = stamped.err().map(|error| error.code());
        let expected = (!fits).then_some(ErrorCode::BudgetExceeded);
        if failed != expected || document.has_changes()? != fits || held > BOUND {
            wrong.push(format!("{name}: {failed:?} holding {held}"));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("; ").into())
    }
}

/// The work units a draw charges on a page of `times` times the content `operator` and a comment of [`DIGITS`].
///
/// # Errors
///
/// If the file cannot be made or opened or the draw fails.
fn work(operator: &str, times: usize) -> Made<u64> {
    let mut content = format!("{operator} %").into_bytes();
    let mut state = 0x2545_F491_u32;
    for _ in 0..DIGITS {
        // Xorshift.
        state ^= state.wrapping_shl(13);
        state ^= state.wrapping_shr(17);
        state ^= state.wrapping_shl(5);
        let digit = state.checked_rem(10).ok_or("a digit")?;
        content.push(b'0'.saturating_add(u8::try_from(digit)?));
    }
    let listed = "3 0 R ".repeat(times);
    let source = source(&file(
        "2.0",
        "\r\n",
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),
            stream("", &content),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents [{listed}] >>")
                .into_bytes(),
        ],
    ))?;
    let document = Document::open(&source, None, &OpenOptions::default())?;
    let page = document.page(&PageOptions::default())?;
    let mut drawn = DrawPathOptions::default();
    drawn.path = "M0 0H1V1".into();
    drawn.fill = "#000".into();
    let start = starlightpdf::work_spent();
    page.draw_path(None, &drawn)?;
    Ok(starlightpdf::work_spent().saturating_sub(start))
}
