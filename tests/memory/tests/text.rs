//! A page's spans are charged to the memory budget: a page of a span per character fails where one of a span per line
//! of the same characters just fits.

use std::path::PathBuf;

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::extract::TextOptions;
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::{ErrorCode, PdfError};

/// A 200 by 200 page of 64 lines of 64 A, all black: 64 spans.
const ONE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../corpus/text/many-one-colour.pdf"
);

/// A budget [`ONE`]'s spans fit: 64 MiB.
const ROOMY: u64 = 1 << 26;

/// [`ONE`]'s characters, black and white by turns, in content as long: 4,096 spans.
const TWO: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../corpus/text/many-two-colours.pdf"
);

/// The number of spans of the page of the file at `path`, opened under `limits` with a policy of its own.
///
/// # Errors
///
/// The code of the first call that fails.
fn listed(path: &str, limits: &ResourcePolicyOptions) -> Result<u64, ErrorCode> {
    let run = || -> Result<u64, PdfError> {
        let mut source = FileSourceOptions::default();
        source.file = PathBuf::from(path);
        let document = Document::open(
            &Source::from_file(&source)?,
            Some(&ResourcePolicy::new(limits)?),
            &OpenOptions::default(),
        )?;
        let page = document.page(&PageOptions::default())?;
        let found = page.text(&TextOptions::default())?;
        let mut count = 0_u64;
        while found.next()?.is_some() {
            count = count.saturating_add(1);
        }
        Ok(count)
    };
    run().map_err(|error| error.code())
}

/// What the spans hold is charged: under the least memory budget [`ONE`]'s 64 spans fit, [`TWO`]'s 4,096 of the same
/// characters fail `BudgetExceeded`.
///
/// # Panics
///
/// If [`ONE`] does not fit [`ROOMY`], or [`TWO`] does not fail `BudgetExceeded`.
#[test]
fn spans_are_charged_memory() {
    let within = |budget: u64| {
        let mut limits = ResourcePolicyOptions::default();
        limits.memory_budget = Some(budget);
        limits
    };
    assert_eq!(listed(ONE, &within(ROOMY)), Ok(64));
    // `low` fails, `high` fits.
    let (mut low, mut high) = (0, ROOMY);
    while high.abs_diff(low) > 1 {
        let middle = low.midpoint(high);
        if listed(ONE, &within(middle)).is_ok() {
            high = middle;
        } else {
            low = middle;
        }
    }
    assert_eq!(
        listed(TWO, &within(high)),
        Err(ErrorCode::BudgetExceeded),
        "at {high} bytes"
    );
}
