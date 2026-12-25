//! Adds input as a font to a new document, whole for one length in five, draws text in it and in it as a fallback, saves,
//! then opens the saved file strictly, whose text must not be malformed, and renders it.

#![no_main]

extern crate alloc;

mod policy;

use alloc::sync::Arc;

use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{CreateOptions, Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::drawing::{DrawTextOptions, TextDirection};
use starlightpdf::extract::BlocksOptions;
use starlightpdf::fonts::AddFontOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::ResourcePolicy;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::page::Page;
use starlightpdf::rendering::RenderOptions;
use starlightpdf::{ErrorCode, PdfError};

/// What is drawn, each apart as a font lacking one character fails its text: characters the seeds map, two of one glyph
/// and one above U+FFFF among them.
const TEXTS: [&str; 5] = [
    "AB A",
    "\u{b5}\u{3bc}",
    "\u{20000}",
    "\u{3b1}\u{416}\u{4e2d}",
    "\u{5d0}\u{e01}",
];

/// Draws each of [`TEXTS`] on `page` in the font `name`, else Helvetica, and the other way round.
fn draw(page: &Page, name: &str) {
    for text in TEXTS {
        for (font, fallback) in [(name, "Helvetica"), ("Helvetica", name)] {
            let mut options = DrawTextOptions::default();
            options.direction = TextDirection::LeftToRight;
            options.fallback = vec![String::from(fallback)];
            options.font = String::from(font);
            options.text = String::from(text);
            options.width = Some(30.0_f64);
            drop(page.draw_text(None, &options));
        }
    }
}

/// The saved bytes of a new document, `data` added as a font and drawn in; `None` when no font or past a limit.
fn drawn(data: &[u8], policy: &ResourcePolicy) -> Option<Vec<u8>> {
    let document = Document::create(Some(policy), &CreateOptions::default()).ok()?;
    let page = document
        .insert_blank_page(&InsertBlankPageOptions::default())
        .ok()?;
    let mut options = AddFontOptions::default();
    options.whole = data.len().is_multiple_of(5);
    let font = document
        .add_font(&source(data.to_vec()).ok()?, &options)
        .ok()?;
    draw(&page, &font.info().ok()?.base_font);
    let sink = Sink::in_memory(&MemorySinkOptions::default()).ok()?;
    drop(document.save(&sink, None, &SaveOptions::default()).ok()?);
    sink.take_bytes().ok()
}

/// The page's text and render of the file `bytes` opened strictly.
///
/// # Errors
///
/// [`ErrorCode::Malformed`] when the file or its text is malformed.
fn read(bytes: Vec<u8>, policy: &ResourcePolicy) -> Result<(), PdfError> {
    let mut options = OpenOptions::default();
    options.strict = true;
    let document = Document::open(&source(bytes)?, Some(policy), &options)?;
    let page = document.page(&PageOptions::default())?;
    let blocks = page.blocks(&BlocksOptions::default())?;
    while blocks.next()?.is_some() {}
    let mut rendering = RenderOptions::default();
    rendering.fit = Some(32);
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(page.render(&sink, None, &rendering));
    Ok(())
}

/// A source of `bytes`.
///
/// # Errors
///
/// As [`Source::from_bytes`].
fn source(bytes: Vec<u8>) -> Result<Source, PdfError> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(bytes);
    Source::from_bytes(&options)
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let Ok(policy) = ResourcePolicy::new(&policy::limits()) else {
        return;
    };
    if let Some(bytes) = drawn(data, &policy)
        && let Err(error) = read(bytes, &policy)
    {
        assert_ne!(error.code(), ErrorCode::Malformed, "{error}");
    }
});
