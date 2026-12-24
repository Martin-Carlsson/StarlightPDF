//! A page's blocks in a unit that groups characters are charged beyond its characters: each such unit fails where
//! `Character` just fits the work limit or the memory budget.

use std::path::PathBuf;

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::extract::{BlockUnit, BlocksOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::{ErrorCode, PdfError};

/// A 200 by 200 page of 64 lines of 64 A, 1 wide and 2 high, 3 apart.
const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../corpus/blocks/many.pdf");

/// The units that group characters.
const GROUPED: [BlockUnit; 4] = [
    BlockUnit::Column,
    BlockUnit::Line,
    BlockUnit::Paragraph,
    BlockUnit::Word,
];

/// A budget [`FILE`]'s characters fit: 64 MiB.
const ROOMY: u64 = 1 << 26;

/// What grouping holds is charged beside the characters: under the least memory budget `Character` fits, every
/// grouping unit fails `BudgetExceeded`.
///
/// # Panics
///
/// If `Character` does not fit [`ROOMY`], or a grouping unit does not fail `BudgetExceeded`.
#[test]
fn grouping_is_charged_memory() {
    let within = |budget: u64| {
        let mut limits = ResourcePolicyOptions::default();
        limits.memory_budget = Some(budget);
        limits
    };
    assert_eq!(listed(&within(ROOMY), BlockUnit::Character).err(), None);
    // `low` fails, `high` fits.
    let (mut low, mut high) = (0, ROOMY);
    while high.abs_diff(low) > 1 {
        let middle = low.midpoint(high);
        if listed(&within(middle), BlockUnit::Character).is_ok() {
            high = middle;
        } else {
            low = middle;
        }
    }
    for unit in GROUPED {
        assert_eq!(
            listed(&within(high), unit).err(),
            Some(ErrorCode::BudgetExceeded),
            "{} at {high} bytes",
            unit.name()
        );
    }
}

/// Grouping, ordering and joining text are charged work beside the characters': under a work limit of exactly what
/// `Character` takes, every grouping unit fails `LimitExceeded`.
///
/// # Panics
///
/// If `Character` fails, or a grouping unit does not fail `LimitExceeded`.
#[test]
fn grouping_is_charged_work() {
    let unlimited = ResourcePolicyOptions::default();
    // Once before, so that what a first call alone does is not measured.
    assert_eq!(listed(&unlimited, BlockUnit::Character).err(), None);
    let measured = listed(&unlimited, BlockUnit::Character);
    assert!(measured.is_ok(), "{measured:?}");
    let mut limits = ResourcePolicyOptions::default();
    limits.work_limit = measured.ok();
    assert_eq!(listed(&limits, BlockUnit::Character).err(), None);
    for unit in GROUPED {
        assert_eq!(
            listed(&limits, unit).err(),
            Some(ErrorCode::LimitExceeded),
            "{}",
            unit.name()
        );
    }
}

/// The work of listing every block of [`FILE`]'s page in `unit`, opened under `limits` with a policy of its own.
///
/// # Errors
///
/// The code of the first call that fails.
fn listed(limits: &ResourcePolicyOptions, unit: BlockUnit) -> Result<u64, ErrorCode> {
    let run = || -> Result<u64, PdfError> {
        let mut source = FileSourceOptions::default();
        source.file = PathBuf::from(FILE);
        let document = Document::open(
            &Source::from_file(&source)?,
            Some(&ResourcePolicy::new(limits)?),
            &OpenOptions::default(),
        )?;
        let page = document.page(&PageOptions::default())?;
        let mut options = BlocksOptions::default();
        options.unit = unit;
        let start = starlightpdf::work_spent();
        let found = page.blocks(&options)?;
        while found.next()?.is_some() {}
        Ok(starlightpdf::work_spent().saturating_sub(start))
    };
    run().map_err(|error| error.code())
}
