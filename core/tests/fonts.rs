//! Fonts added to a document.

use core::error::Error;
#[cfg(feature = "rendering")]
use std::fs;
use std::path::{Path, PathBuf};

use starlightpdf::ErrorCode;
use starlightpdf::arrange::InsertBlankPageOptions;
#[cfg(feature = "rendering")]
use starlightpdf::document::Optimization;
use starlightpdf::document::{CreateOptions, Document, SaveOptions};
use starlightpdf::drawing::DrawTextOptions;
use starlightpdf::fonts::AddFontOptions;
use starlightpdf::input::{FileSourceOptions, Source};
#[cfg(feature = "rendering")]
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};

/// The path of the corpus font `name`.
fn corpus(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/corpus/fonts")
        .join(name)
}

/// A new document saved: two pages drawn on in a TrueType font and one with CFF outlines, both subsets.
///
/// # Errors
///
/// The failure of the first call that fails.
fn drawn() -> Result<Vec<u8>, Box<dyn Error>> {
    let document = Document::create(None, &CreateOptions::default())?;
    for name in ["sans.ttf", "cff.otf"] {
        let mut file = FileSourceOptions::default();
        file.file = corpus(name);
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

/// A subset longer than its font, as that of cff-short.otf is, counts against the decoded-data limit too.
///
/// # Errors
///
/// If a call fails otherwise, or none does.
#[cfg(feature = "rendering")]
#[test]
fn longer_subset_counts_against_the_decoded_limit() -> Result<(), Box<dyn Error>> {
    let mut file = FileSourceOptions::default();
    file.file = corpus("cff-short.otf");
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(fs::metadata(&file.file)?.len());
    let policy = ResourcePolicy::new(&limits)?;
    let document = Document::create(Some(&policy), &CreateOptions::default())?;
    drop(document.add_font(&Source::from_file(&file)?, &AddFontOptions::default())?);
    let mut options = DrawTextOptions::default();
    options.font = String::from("SLShort-Regular");
    options.text = String::from("AB");
    let page = document.insert_blank_page(&InsertBlankPageOptions::default())?;
    match page.draw_text(None, &options) {
        Err(error) if error.code() == ErrorCode::LimitExceeded => Ok(()),
        other => Err(format!("not LimitExceeded: {other:?}").into()),
    }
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

/// `Optimization::SubsetFonts` keeps every glyph of a font added whole or whose `fsType` forbids a subset (OpenType
/// 1.9.1, OS/2, bit 8): the file holds the font as it was added.
///
/// # Errors
///
/// If a call fails or a glyph is lost.
#[cfg(feature = "rendering")]
#[test]
fn subsetting_keeps_a_whole_font() -> Result<(), Box<dyn Error>> {
    for (name, font, whole) in [
        ("cff.otf", "SLCff-Regular", true),
        ("embedding-whole.ttf", "SLWhole-Regular", false),
    ] {
        let document = Document::create(None, &CreateOptions::default())?;
        let mut file = FileSourceOptions::default();
        file.file = corpus(name);
        let mut adding = AddFontOptions::default();
        adding.whole = whole;
        drop(document.add_font(&Source::from_file(&file)?, &adding)?);
        let mut options = DrawTextOptions::default();
        options.font = String::from(font);
        options.text = String::from("A");
        document
            .insert_blank_page(&InsertBlankPageOptions::default())?
            .draw_text(None, &options)?;
        let mut save = SaveOptions::default();
        save.optimizations = vec![Optimization::SubsetFonts];
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        drop(document.save(&sink, None, &save)?);
        let added = fs::read(corpus(name))?;
        if !sink
            .take_bytes()?
            .windows(added.len())
            .any(|found| found == added)
        {
            return Err(format!("{name} is not whole").into());
        }
    }
    Ok(())
}
