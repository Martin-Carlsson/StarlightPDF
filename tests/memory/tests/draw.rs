//! Work of drawing on a page.

extern crate alloc;

use alloc::sync::Arc;

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::drawing::DrawPathOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf_memory::Made;
use starlightpdf_memory::pdf::{file, stream};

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
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(file(
        "2.0",
        "\r\n",
        &[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [4 0 R] /Count 1 >>".to_vec(),
            stream("", &content),
            format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 9 9] /Contents [{listed}] >>")
                .into_bytes(),
        ],
    ));
    let source = Source::from_bytes(&options)?;
    let document = Document::open(&source, None, &OpenOptions::default())?;
    let page = document.page(&PageOptions::default())?;
    let mut drawn = DrawPathOptions::default();
    drawn.path = "M0 0H1V1".into();
    drawn.fill = "#000".into();
    let start = starlightpdf::work_spent();
    page.draw_path(None, &drawn)?;
    Ok(starlightpdf::work_spent().saturating_sub(start))
}
