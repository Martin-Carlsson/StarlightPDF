//! A file around a target's data, rendered small and across three bands, its blocks and spans listed, converted.

#[path = "file.rs"]
mod file;
#[path = "policy.rs"]
mod policy;

use alloc::sync::Arc;

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::extract::{
    BlockUnit, BlocksOptions, ConvertToOptions, OutputFormat, TextOptions,
};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::ResourcePolicy;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;

use file::file;
pub(crate) use file::stream;

/// Converts `document` to each format the library writes.
fn convert(document: &Document) {
    for format in [
        OutputFormat::Text,
        OutputFormat::Markdown,
        OutputFormat::Html,
    ] {
        let mut options = ConvertToOptions::default();
        options.format = format;
        drop(
            Sink::in_memory(&MemorySinkOptions::default())
                .and_then(|sink| document.convert_to(&sink, None, &options)),
        );
    }
}

/// Lists the blocks of the first page of `document` in every unit, and its spans.
fn list(document: &Document) {
    let Ok(page) = document.page(&PageOptions::default()) else {
        return;
    };
    for unit in [
        BlockUnit::Character,
        BlockUnit::Word,
        BlockUnit::Line,
        BlockUnit::Paragraph,
        BlockUnit::Column,
    ] {
        let mut options = BlocksOptions::default();
        options.unit = unit;
        if let Ok(blocks) = page.blocks(&options) {
            while let Ok(Some(_block)) = blocks.next() {}
        }
    }
    if let Ok(spans) = page.text(&TextOptions::default()) {
        while let Ok(Some(_span)) = spans.next() {}
    }
}

/// Renders a page of `content` with `resources` at 32 pixels, and for one input in 16 also a strip of it a pixel
/// wide and 2100 tall, which takes three bands; `objects` are numbered from 5.
///
/// Lists the first page's blocks and spans and converts the document too. One input in five also opens strictly and does both again. Returns the
/// clauses each render warned of.
pub(crate) fn render(content: &[u8], resources: &str, objects: Vec<Vec<u8>>) -> Vec<Vec<String>> {
    rendered(content, resources, objects, &OpenOptions::default())
}

/// As [`render`], opened with `options`.
pub(crate) fn rendered(
    content: &[u8],
    resources: &str,
    objects: Vec<Vec<u8>>,
    options: &OpenOptions,
) -> Vec<Vec<String>> {
    let mut all = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        Vec::new(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << {resources} >> /Contents 4 0 R >>"
        )
        .into_bytes(),
        stream("", content),
    ];
    all.extend(objects);
    let strip = all.len().saturating_add(1);
    all.push(
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /CropBox [50 0 50.05 100] /Resources << {resources} >> /Contents 4 0 R >>"
        )
        .into_bytes(),
    );
    if let Some(pages) = all.get_mut(1) {
        *pages = format!("<< /Type /Pages /Kids [3 0 R {strip} 0 R] /Count 2 >>").into_bytes();
    }
    let file = file(&all);
    let pages = if file.len().is_multiple_of(16) { 2 } else { 1 };
    let modes = if file.len().is_multiple_of(5) { 2 } else { 1 };
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    let limits = policy::limits();
    let mut rendered = Vec::new();
    for strict in [false, true].into_iter().take(modes) {
        let mut opening = options.clone();
        opening.strict = strict;
        if let Ok(document) = Source::from_bytes(&source)
            .and_then(|made| Document::open(&made, Some(&ResourcePolicy::new(&limits)?), &opening))
        {
            rendered.extend(shown(&document, pages));
            list(&document);
            convert(&document);
        }
    }
    rendered
}

/// Renders the first `pages` pages of `document`; the clauses each render warned of.
fn shown(document: &Document, pages: usize) -> Vec<Vec<String>> {
    let mut rendered = Vec::new();
    let mut seen = 0;
    for (index, fit) in [(0, 32), (1, 2100)].into_iter().take(pages) {
        let mut chosen = PageOptions::default();
        chosen.index = index;
        let mut options = RenderOptions::default();
        options.fit = Some(fit);
        drop(document.page(&chosen).and_then(|page| {
            page.render(
                &Sink::in_memory(&MemorySinkOptions::default())?,
                None,
                &options,
            )
        }));
        // The document keeps every render's warnings.
        let mut clauses = Vec::new();
        if let Ok(warned) = document.warnings() {
            while let Ok(Some(found)) = warned.next() {
                clauses.push(found.clause);
            }
        }
        let fresh = clauses.split_off(seen.min(clauses.len()));
        seen = seen.saturating_add(fresh.len());
        rendered.push(fresh);
    }
    rendered
}
