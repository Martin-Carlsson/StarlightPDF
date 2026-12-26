//! Replaces text on every page and saves by rewrite and incrementally. The input's first line is options, a space and
//! the query; options are letters, `c` case-sensitive, `w` whole words, `r` a regular expression, `s` a progress
//! callback that cancels at its second call, `f` the fallback font `SLFox-Regular`, added, then Helvetica, then `=` and
//! a comma list of pages if any. The second line is the replacement, `\n` breaking a line. The rest is the whole file if
//! it starts `%PDF-`, opened with the empty password or `user`, else the content of two pages, a form feed starting
//! their next stream.
//!
//! The matches must be the search's hits, or fewer where one runs over lines. A failed replacement, or one without a
//! match, must change nothing; after another, each save must read strictly unless the unedited file's does not.

#![no_main]

extern crate alloc;

mod edited;
mod file;
mod opened;
mod policy;

use core::sync::atomic::{AtomicBool, Ordering};

use edited::{NAME, add, line, pages, read_saved, save, state};
use opened::opened;
use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, SaveMode};
use starlightpdf::edit::ReplaceTextOptions;
use starlightpdf::extract::SearchOptions;
use starlightpdf::progress::Progress;

/// The pages made, and those read of a save.
const PAGES: u32 = 2;

/// A progress callback that cancels at its second call.
#[derive(Default)]
struct Second(AtomicBool);

impl Progress for Second {
    fn update(&self, _done: u64, _total: u64) -> bool {
        !self.0.swap(true, Ordering::Relaxed)
    }
}

/// How many hits `options` find in `document`.
///
/// # Errors
///
/// The code of the first call that fails.
fn hits(document: &Document, options: &ReplaceTextOptions) -> Result<u64, ErrorCode> {
    let mut asked = SearchOptions::default();
    asked.case_sensitive = options.case_sensitive;
    asked.pages.clone_from(&options.pages);
    asked.query.clone_from(&options.query);
    asked.regex = options.regex;
    asked.whole_words = options.whole_words;
    let found = document.search(&asked).map_err(|error| error.code())?;
    let mut count = 0_u64;
    while found.next().map_err(|error| error.code())?.is_some() {
        count = count.saturating_add(1);
    }
    Ok(count)
}

/// The letters of `header`, options then a space and the query, and the options, `replacement` among them.
fn options<'line>(header: &'line str, replacement: &str) -> (&'line str, ReplaceTextOptions) {
    let (flags, query) = header.split_once(' ').unwrap_or((header, ""));
    let (letters, listed) = flags
        .split_once('=')
        .map_or((flags, None), |(letters, pages)| (letters, Some(pages)));
    let mut options = ReplaceTextOptions::default();
    options.case_sensitive = letters.contains('c');
    options.pages = listed.map(|list| {
        list.split(',')
            .filter_map(|index| index.parse().ok())
            .collect()
    });
    options.query = String::from(query);
    options.regex = letters.contains('r');
    options.replacement = replacement.replace("\\n", "\n");
    options.whole_words = letters.contains('w');
    if letters.contains('f') {
        options.fallback = vec![String::from(NAME), String::from("Helvetica")];
    }
    (letters, options)
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let (header, rest) = line(data);
    let (replacement, content) = line(rest);
    let (letters, options) = options(&header, &replacement);
    let built = if content.starts_with(b"%PDF-") {
        content.to_vec()
    } else {
        pages(content, PAGES)
    };
    let Some((document, password)) = opened(&built, false) else {
        return;
    };
    if letters.contains('f') && add(&document).is_err() {
        return;
    }
    // A save may find damage, which the next then leaves out.
    drop(save(&document, SaveMode::Rewrite));
    let before = state(&document);
    let found = hits(&document, &options);
    let second = Second::default();
    let told: &dyn Progress = &second;
    let progress = letters.contains('s').then_some(told);
    let outcome = document
        .replace_text(progress, &options)
        .map_err(|error| error.code());
    if found == Err(ErrorCode::InvalidArgument) {
        assert!(
            outcome == Err(ErrorCode::InvalidArgument),
            "the search refuses its arguments, the replacement gives {outcome:?}"
        );
    }
    if let Err(code) = found
        && code != ErrorCode::BudgetExceeded
    {
        assert!(
            outcome.is_err(),
            "{outcome:?}, though the search fails {code:?}"
        );
    }
    if let (Ok(expected), Ok(count)) = (found, outcome) {
        assert!(
            count <= expected && (count == 0) == (expected == 0),
            "{count} matches of {expected} hits"
        );
    }
    if !matches!(outcome, Ok(1..)) {
        assert!(
            state(&document) == before,
            "{outcome:?}, but the document changed"
        );
        return;
    }
    read_saved(&built, &document, password, PAGES);
});
