//! What the rendering cases share; not in the library, which every case needs built.

use benchmark::{Made, open, time};
use starlightpdf::document::PageOptions;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;

/// Times rendering the first page at `resolution` dpi.
///
/// # Errors
///
/// If the page does not render.
pub(crate) fn page(resolution: u32) -> Made<()> {
    let page = open()?.page(&PageOptions::default())?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let mut options = RenderOptions::default();
    options.resolution = Some(resolution);
    time(|| page.render(&sink, None, &options))
}
