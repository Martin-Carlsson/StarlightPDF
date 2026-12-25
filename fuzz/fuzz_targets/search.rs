//! Searches a document and reads every hit of every page. The input's first line is options, a space and the query;
//! options are letters, `c` case-sensitive, `w` whole words, `r` a regular expression, then `=` and a comma list of
//! pages if any. The rest is the whole file if it starts `%PDF-`, opened with the empty password or `user`, else the
//! content of two pages in Helvetica as `F`. Hits must come by page, on pages asked for, each with text.

#![no_main]

extern crate alloc;

mod file;
mod opened;
mod policy;

use file::{file, stream};
use opened::opened;
use starlightpdf::extract::SearchOptions;

/// The search options of `header`, options then a space and the query.
fn options(header: &str) -> SearchOptions {
    let (flags, query) = header.split_once(' ').unwrap_or((header, ""));
    let (letters, pages) = flags
        .split_once('=')
        .map_or((flags, None), |(letters, pages)| (letters, Some(pages)));
    let mut options = SearchOptions::default();
    options.case_sensitive = letters.contains('c');
    options.whole_words = letters.contains('w');
    options.regex = letters.contains('r');
    options.query = String::from(query);
    options.pages = pages.map(|list| {
        list.split(',')
            .filter_map(|index| index.parse().ok())
            .collect()
    });
    options
}

/// Two pages showing `content` with Helvetica as `F`.
fn pages(content: &[u8]) -> Vec<u8> {
    let page =
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /F << \
        /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> /Contents 4 0 R >>";
    file(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>".to_vec(),
        page.to_vec(),
        stream("", content),
        page.to_vec(),
    ])
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let (header, rest) =
        data.iter()
            .position(|&byte| byte == b'\n')
            .map_or((data, &[][..]), |end| {
                (
                    data.get(..end).unwrap_or_default(),
                    data.get(end.saturating_add(1)..).unwrap_or_default(),
                )
            });
    let options = options(&String::from_utf8_lossy(header));
    let built = if rest.starts_with(b"%PDF-") {
        rest.to_vec()
    } else {
        pages(rest)
    };
    let Some((document, _password)) = opened(&built, false) else {
        return;
    };
    let Ok(count) = document.page_count() else {
        return;
    };
    let Ok(hits) = document.search(&options) else {
        return;
    };
    // A failed page is passed over, so at most every page fails once.
    let mut failures = 0_u32;
    let mut last = 0;
    loop {
        match hits.next() {
            Ok(Some(hit)) => {
                assert!(
                    hit.page >= last && hit.page < count,
                    "hit on page {} after {last} of {count}",
                    hit.page
                );
                assert!(
                    options
                        .pages
                        .as_ref()
                        .is_none_or(|asked| asked.contains(&hit.page)),
                    "hit on page {} not asked for",
                    hit.page
                );
                assert!(!hit.text.is_empty(), "hit without text");
                last = hit.page;
            }
            Err(_) if failures < count => failures = failures.saturating_add(1),
            Ok(None) | Err(_) => break,
        }
    }
});
