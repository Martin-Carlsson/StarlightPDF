//! Times looking up 4,000 pages in order.

use benchmark::{Made, open, time};
use starlightpdf::document::PageOptions;

/// Runs the case.
///
/// # Errors
///
/// If it fails.
fn main() -> Made<()> {
    let document = open()?;
    time(|| {
        let mut options = PageOptions::default();
        for index in 0..4000 {
            options.index = index;
            drop(document.page(&options)?);
        }
        Ok(())
    })
}
