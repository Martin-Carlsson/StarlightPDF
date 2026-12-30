//! Times reading the text of 200 pages.

use benchmark::{Made, open, time};
use starlightpdf::document::PageOptions;
use starlightpdf::extract::TextOptions;

/// Runs the case.
///
/// # Errors
///
/// If it fails.
fn main() -> Made<()> {
    let document = open()?;
    let mut options = PageOptions::default();
    let mut pages = Vec::new();
    for index in 0..200 {
        options.index = index;
        pages.push(document.page(&options)?);
    }
    time(|| {
        for page in &pages {
            let spans = page.text(&TextOptions::default())?;
            while let Some(span) = spans.next()? {
                drop(span);
            }
        }
        Ok(())
    })
}
