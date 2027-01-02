//! Resource policies: their options, the depth limit and the memory budget.

extern crate alloc;

#[path = "support/pdf.rs"]
pub mod pdf;

use alloc::sync::Arc;
use core::error::Error;
use std::fs;
use std::path::PathBuf;

use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{CreateOptions, Document, OpenOptions, SaveOptions};
use starlightpdf::drawing::DrawImageOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::{ErrorCode, PdfError};

/// Sets one option.
type Setter = fn(&mut ResourcePolicyOptions);

/// A cache limit of 0 is an invalid argument; one of 1 is accepted.
///
/// # Panics
///
/// If 0 is not refused with its code or 1 is refused.
#[test]
fn a_cache_limit_of_0_is_an_invalid_argument() {
    let made = [0, 1].map(|limit| {
        let mut options = ResourcePolicyOptions::default();
        options.cache_limit = Some(limit);
        ResourcePolicy::new(&options)
            .map(|_| ())
            .map_err(|error| error.code())
    });
    assert_eq!(
        made,
        [Err(ErrorCode::InvalidArgument), Ok(())],
        "cache_limit 0 and 1"
    );
}

/// A frame of several strips refused for the memory budget leaves the budget as it was: what drew
/// without it draws after it.
///
/// # Errors
///
/// If a file cannot be read, a policy is refused, a draw fails otherwise, the one after the refused
/// one fails or no budget refuses only the large frame.
#[test]
fn a_refused_draw_gives_its_memory_back() -> Result<(), Box<dyn Error>> {
    // Of 2 and of 8 strips.
    let [small, large] = [image("g4-strips.tif")?, image("g4-black.tif")?];
    let mut refused = 0_u32;
    for budget in (1..=256_u64).map(|part| part.saturating_mul(256)) {
        if drawn(budget, &[&small, &small])? != [Ok(()); 2] {
            continue;
        }
        if let [_, second @ Err(_), third] = *drawn(budget, &[&small, &large, &small])? {
            if (second, third) != (Err(ErrorCode::BudgetExceeded), Ok(())) {
                return Err(
                    format!("a budget of {budget} bytes: {second:?}, then {third:?}").into(),
                );
            }
            refused = refused.saturating_add(1);
        }
    }
    if refused == 0 {
        return Err("no budget refused the large frame alone".into());
    }
    Ok(())
}

/// The deepest depth limit saves its deepest object.
///
/// # Panics
///
/// If the save fails or writes 1,024 bytes or fewer.
#[test]
fn deepest_depth_limit_saves_its_deepest_object() {
    let saved = policy(Some(1024)).and_then(|deepest| {
        let document = Document::open(&nested(1024)?, Some(&deepest), &OpenOptions::default())?;
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        let _report = document.save(&sink, None, &SaveOptions::default())?;
        Ok(sink.take_bytes()?.len())
    });
    assert!(
        saved.is_ok_and(|bytes| bytes > 1024),
        "1,024 levels saved under limit 1,024"
    );
}

/// The default depth reads 256 levels and fails at 257.
///
/// # Panics
///
/// If a count or code differs.
#[test]
fn default_depth_reads_256_levels_and_fails_at_257() {
    let expected = [Ok(1), Err(ErrorCode::LimitExceeded)];
    assert_eq!(
        [page_count(256, None), page_count(257, None)],
        expected,
        "256 and 257 levels without a policy"
    );
    assert_eq!(
        policy(None)
            .map(|unset| [page_count(256, Some(&unset)), page_count(257, Some(&unset))])
            .map_err(|error| error.code()),
        Ok(expected),
        "256 and 257 levels with depth_limit unset"
    );
}

/// A depth limit of eight reads eight levels and fails at nine.
///
/// # Panics
///
/// If a count or code differs.
#[test]
fn depth_limit_eight_reads_eight_levels_and_fails_at_nine() {
    assert_eq!(
        policy(Some(8))
            .map(|eight| [page_count(8, Some(&eight)), page_count(9, Some(&eight))])
            .map_err(|error| error.code()),
        Ok([Ok(1), Err(ErrorCode::LimitExceeded)]),
        "8 and 9 levels"
    );
}

/// Documents follow their own policies.
///
/// # Panics
///
/// If a count or code differs.
#[test]
fn documents_follow_their_own_policies() {
    let counts = nested(12).and_then(|source| {
        let eight = policy(Some(8))?;
        let sixteen = policy(Some(16))?;
        let shallow = Document::open(&source, Some(&eight), &OpenOptions::default())?;
        let deep = Document::open(&source, Some(&sixteen), &OpenOptions::default())?;
        Ok([shallow.page_count(), deep.page_count()]
            .map(|count| count.map_err(|error| error.code())))
    });
    assert_eq!(
        counts.map_err(|error| error.code()),
        Ok([Err(ErrorCode::LimitExceeded), Ok(1)]),
        "12 levels under limits 8 and 16"
    );
}

/// Draws `images` in order on the page of a new document under a memory budget of `budget` bytes;
/// nothing where the page does not fit.
///
/// # Errors
///
/// If the policy is refused.
fn drawn(budget: u64, images: &[&Source]) -> Result<Vec<Result<(), ErrorCode>>, PdfError> {
    let mut options = ResourcePolicyOptions::default();
    options.memory_budget = Some(budget);
    let policy = ResourcePolicy::new(&options)?;
    let blank = InsertBlankPageOptions::default();
    let Ok(page) = Document::create(Some(&policy), &CreateOptions::default())
        .and_then(|document| document.insert_blank_page(&blank))
    else {
        return Ok(Vec::new());
    };
    Ok(images
        .iter()
        .map(|image| {
            page.draw_image(image, None, None, &DrawImageOptions::default())
                .map_err(|error| error.code())
        })
        .collect())
}

/// The image file `name` of the corpus.
///
/// # Errors
///
/// If it cannot be read.
fn image(name: &str) -> Result<Source, Box<dyn Error>> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(fs::read(format!(
        "{}/../tests/corpus/images/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))?);
    Ok(Source::from_bytes(&options)?)
}

/// A one-page PDF whose catalog holds a value inside `depth` arrays and dictionaries, the
/// catalog included, alternating (ISO 32000-2:2020, 7.3.6, 7.3.7).
///
/// # Errors
///
/// None.
fn nested(depth: usize) -> Result<Source, PdfError> {
    let mut value = String::from("0");
    let mut array = depth.is_multiple_of(2);
    for _ in 1..depth {
        value = if array {
            format!("[{value}]")
        } else {
            format!("<< /K {value} >>")
        };
        array = !array;
    }
    let objects = [
        format!("<< /Type /Catalog /Pages 2 0 R /Deep {value} >>"),
        String::from("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        String::from("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>"),
    ];
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(pdf::file("2.0", "\r\n", &objects));
    Source::from_bytes(&options)
}

/// `ResourcePolicy::new` accepts no options or only `depth_limit`.
///
/// # Panics
///
/// If a policy is refused.
#[test]
fn new_accepts_no_options_or_only_depth_limit() {
    for depth_limit in [None, Some(1), Some(8), Some(1024)] {
        assert_eq!(
            policy(depth_limit)
                .map(|_| ())
                .map_err(|error| error.code()),
            Ok(()),
            "depth_limit {depth_limit:?}"
        );
    }
}

/// `ResourcePolicy::new` rejects zero or too deep limits and unimplemented options.
///
/// # Panics
///
/// If an option is not refused with its code.
#[test]
fn new_rejects_zero_or_too_deep_limits_and_unimplemented_options() {
    let zeros: [(&str, Setter); 5] = [
        ("decoded_limit 0", |options| options.decoded_limit = Some(0)),
        ("depth_limit 0", |options| options.depth_limit = Some(0)),
        ("memory_budget 0", |options| options.memory_budget = Some(0)),
        ("depth_limit 1025", |options| {
            options.depth_limit = Some(1025);
        }),
        ("object_limit 0", |options| options.object_limit = Some(0)),
    ];
    for (name, set) in zeros {
        let mut options = ResourcePolicyOptions::default();
        set(&mut options);
        assert_eq!(
            ResourcePolicy::new(&options)
                .map(|_| ())
                .map_err(|error| error.code()),
            Err(ErrorCode::InvalidArgument),
            "{name}"
        );
    }
    let others: [(&str, Setter); 3] = [
        ("concurrency", |options| options.concurrency = Some(1)),
        ("temporary_directory", |options| {
            options.temporary_directory = Some(PathBuf::new());
        }),
        ("temporary_quota", |options| {
            options.temporary_quota = Some(1);
        }),
    ];
    for (name, set) in others {
        for depth_limit in [None, Some(8)] {
            let mut options = ResourcePolicyOptions::default();
            options.depth_limit = depth_limit;
            set(&mut options);
            assert_eq!(
                ResourcePolicy::new(&options)
                    .map(|_| ())
                    .map_err(|error| error.code()),
                Err(ErrorCode::NotImplemented),
                "{name} with depth_limit {depth_limit:?}"
            );
        }
    }
}

/// Opens a PDF nested `depth` levels with `policy` and counts its pages.
///
/// # Errors
///
/// The code of the first call that fails.
fn page_count(depth: usize, policy: Option<&ResourcePolicy>) -> Result<u32, ErrorCode> {
    nested(depth)
        .and_then(|source| Document::open(&source, policy, &OpenOptions::default()))
        .and_then(|document| document.page_count())
        .map_err(|error| error.code())
}

/// A policy setting `depth_limit` only.
///
/// # Errors
///
/// [`ErrorCode::InvalidArgument`] for a `depth_limit` of 0 or over 1,024.
fn policy(depth_limit: Option<u32>) -> Result<ResourcePolicy, PdfError> {
    let mut options = ResourcePolicyOptions::default();
    options.depth_limit = depth_limit;
    ResourcePolicy::new(&options)
}
