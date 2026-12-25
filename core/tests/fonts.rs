//! Fonts added to a document.

use core::error::Error;
use std::path::Path;

use starlightpdf::ErrorCode;
use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{CreateOptions, Document, SaveOptions};
use starlightpdf::drawing::DrawTextOptions;
use starlightpdf::fonts::AddFontOptions;
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};

/// A new document saved: two pages drawn on in a TrueType font and one with CFF outlines, both subsets.
///
/// # Errors
///
/// The failure of the first call that fails.
fn drawn() -> Result<Vec<u8>, Box<dyn Error>> {
    let document = Document::create(None, &CreateOptions::default())?;
    for name in ["sans.ttf", "cff.otf"] {
        let mut file = FileSourceOptions::default();
        file.file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../tests/corpus/fonts")
            .join(name);
        drop(document.add_font(&Source::from_file(&file)?, &AddFontOptions::default())?);
    }
    for text in ["AB", "A\u{20000}\u{b5}\u{3bc}"] {
        let page = document.insert_blank_page(&InsertBlankPageOptions::default())?;
        for font in ["SLSans-Regular", "SLCff-Regular"] {
            let mut options = DrawTextOptions::default();
            options.font = String::from(font);
            options.fallback = vec![String::from("SLSans-Regular")];
            options.text = String::from(text);
            page.draw_text(None, &options)?;
        }
    }
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(document.save(&sink, None, &SaveOptions::default())?);
    Ok(sink.take_bytes()?)
}

/// Documents built alike save to the same bytes, subset tags included.
///
/// Without rendering no font can be added.
///
/// # Errors
///
/// If a call fails, or none does without rendering, or the bytes differ.
#[test]
fn same_input_saves_the_same_bytes() -> Result<(), Box<dyn Error>> {
    let first = drawn();
    if !cfg!(feature = "rendering") {
        return match first {
            Err(error)
                if error.downcast_ref().map(starlightpdf::PdfError::code)
                    == Some(ErrorCode::CapabilityMissing) =>
            {
                Ok(())
            }
            other => Err(format!("not CapabilityMissing: {other:?}").into()),
        };
    }
    if first? == drawn()? {
        Ok(())
    } else {
        Err("the bytes differ".into())
    }
}
