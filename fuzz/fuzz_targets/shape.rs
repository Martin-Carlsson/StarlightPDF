//! Shapes text in an added font: draws it wrapped on a new page and edits a paragraph to it, then saves, opens the
//! saved file strictly, whose text must not be malformed, and renders it. The input's first line is the width lines
//! wrap in, a space and an `Align`; its second the text, `\n` breaking a line; the rest is the font.

#![no_main]

extern crate alloc;

mod policy;
mod reread;

use reread::{read, source};
use starlightpdf::ErrorCode;
use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{CreateOptions, Document, SaveOptions};
use starlightpdf::drawing::{DrawTextOptions, EditTextOptions};
use starlightpdf::fonts::AddFontOptions;
use starlightpdf::limits::ResourcePolicy;
use starlightpdf::output::{MemorySinkOptions, Sink};

/// The font of the paragraph edited, and of the characters the added one lacks.
const PLAIN: &str = "Helvetica";

/// The saved bytes of a new document with the text `data` tells drawn and edited in; `None` when no font or past a
/// limit.
fn drawn(data: &[u8], policy: &ResourcePolicy) -> Option<Vec<u8>> {
    let mut parts = data.splitn(3, |&byte| byte == b'\n');
    let header = String::from_utf8_lossy(parts.next()?);
    let (width, align) = header.split_once(' ')?;
    let text = String::from_utf8_lossy(parts.next()?).replace("\\n", "\n");
    let program = source(parts.next()?.to_vec()).ok()?;

    let document = Document::create(Some(policy), &CreateOptions::default()).ok()?;
    let page = document
        .insert_blank_page(&InsertBlankPageOptions::default())
        .ok()?;
    let font = document
        .add_font(&program, &AddFontOptions::default())
        .ok()?;
    let name = font.info().ok()?.base_font;

    let mut drawing = DrawTextOptions::default();
    drawing.align = align.parse().ok()?;
    drawing.font = String::from(PLAIN);
    drawing.font_size = Some(10.0_f64);
    drawing.text = String::from("A plain paragraph");
    drawing.width = Some(width.parse().ok()?);
    page.draw_text(None, &drawing).ok()?;

    let mut editing = EditTextOptions::default();
    editing.fallback = vec![String::from(PLAIN)];
    editing.font = Some(name.clone());
    editing.height = 90.0_f64;
    editing.text = Some(text.clone());
    editing.width = 600.0_f64;

    drawing.fallback = vec![String::from(PLAIN)];
    drawing.font = name;
    drawing.text = text;
    drawing.y = 100.0_f64;
    // An edit to text that takes a draw past the work limit would too, in as much time again.
    page.draw_text(None, &drawing).ok()?;
    drop(page.edit_text(&editing));

    let sink = Sink::in_memory(&MemorySinkOptions::default()).ok()?;
    drop(document.save(&sink, None, &SaveOptions::default()).ok()?);
    sink.take_bytes().ok()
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
