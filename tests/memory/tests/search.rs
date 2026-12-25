//! Searching a page is charged by what the pattern can cost: a costly pattern fails `LimitExceeded` within the work an
//! ordinary search of the same page takes.

use std::path::PathBuf;

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::extract::SearchOptions;
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::{ErrorCode, PdfError};

/// Regular expressions costly to match, each with its `whole_words`.
///
/// The first compiles to about 830 KiB, under the 1 MiB limit, and never matches; the second is alive to the end of
/// the text from every word start, so that each restart at a word scans the rest.
const COSTLY: [(&str, bool); 2] = [(".{2000}Z", false), ("(?:A| )+Z|A", true)];

/// A 200 by 200 page of 64 lines of 64 A, each line a word.
const FILE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../corpus/blocks/many.pdf");

/// A costly search takes more work than an ordinary one.
///
/// Under a work limit of exactly what searching [`FILE`] for `B` takes, which succeeds under the default limits, each
/// of [`COSTLY`] fails `LimitExceeded` without spending past the limit.
///
/// # Panics
///
/// If the ordinary search fails, or a costly one does not fail `LimitExceeded` or spends past the limit.
#[test]
fn costly_patterns_fail_within_the_limit() {
    let unlimited = ResourcePolicyOptions::default();
    let mut ordinary = SearchOptions::default();
    ordinary.query = String::from("B");
    // Once before, so that what a first call alone does is not measured.
    assert_eq!(searched(&unlimited, &ordinary).1, Ok(()));
    let (spent, result) = searched(&unlimited, &ordinary);
    assert_eq!(result, Ok(()));
    let mut limits = ResourcePolicyOptions::default();
    limits.work_limit = Some(spent);
    assert_eq!(searched(&limits, &ordinary).1, Ok(()));
    for (query, whole_words) in COSTLY {
        let mut options = SearchOptions::default();
        options.query = String::from(query);
        options.regex = true;
        options.whole_words = whole_words;
        let (used, failed) = searched(&limits, &options);
        assert_eq!(failed, Err(ErrorCode::LimitExceeded), "{query}");
        assert!(used <= spent, "{query}: {used} of {spent} units");
    }
}

/// The work of reading every hit of `options` in [`FILE`], opened under `limits` with a policy of its own, and the code
/// of the first call that fails, if any.
fn searched(
    limits: &ResourcePolicyOptions,
    options: &SearchOptions,
) -> (u64, Result<(), ErrorCode>) {
    let document = || -> Result<Document, PdfError> {
        let mut source = FileSourceOptions::default();
        source.file = PathBuf::from(FILE);
        Document::open(
            &Source::from_file(&source)?,
            Some(&ResourcePolicy::new(limits)?),
            &OpenOptions::default(),
        )
    };
    let opened = match document() {
        Ok(opened) => opened,
        Err(error) => return (0, Err(error.code())),
    };
    let start = starlightpdf::work_spent();
    let run = || -> Result<(), PdfError> {
        let found = opened.search(options)?;
        while found.next()?.is_some() {}
        Ok(())
    };
    let result = run().map_err(|error| error.code());
    (starlightpdf::work_spent().saturating_sub(start), result)
}
