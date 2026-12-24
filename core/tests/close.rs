//! Closing a document invalidates it and every handle depending on it.

use core::error::Error;
use std::path::PathBuf;

use starlightpdf::annotations::{
    AddAnnotationOptions, DeleteAnnotationOptions, SetAnnotationInfoOptions,
};
use starlightpdf::arrange::{InsertBlankPageOptions, InsertPagesOptions, SplitBy, SplitOptions};
use starlightpdf::document::{CloseOptions, Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::edit::ApplyRedactionsOptions;
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::metadata::SetInfoDictionaryOptions;
use starlightpdf::objects::{ObjectOptions, StreamDataOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::page::{BoundaryOptions, RotateByOptions, SetRotationOptions};
use starlightpdf::rendering::RenderOptions;
use starlightpdf::{ErrorCode, PdfError};

/// Two pages, the first with annotations.
const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../tests/corpus/redact/annotations.pdf"
);

/// After close, each implemented method of the document, its page, annotation and
/// iterators fails `DocumentClosed`, as does inserting its pages into another; a split part
/// closed leaves its source open.
///
/// # Errors
///
/// If a call before the close fails, or the page count or a code after it differs.
#[test]
fn closed_document_fails_every_call() -> Result<(), Box<dyn Error>> {
    let mut source = FileSourceOptions::default();
    source.file = PathBuf::from(FILE);
    let document = Document::open(&Source::from_file(&source)?, None, &OpenOptions::default())?;
    let other = Document::open(&Source::from_file(&source)?, None, &OpenOptions::default())?;
    let mut split = SplitOptions::default();
    split.allow_loss = true;
    split.by = SplitBy::Pages;
    split.count = 1;
    let parts = document.split(&split)?;
    let part = parts.next()?.ok_or("no part")?;
    part.close(&CloseOptions::default())?;
    let count = document.page_count()?;
    let page = document.page(&PageOptions::default())?;
    let annotations = page.annotations()?;
    let annotation = annotations.next()?.ok_or("no annotation")?;
    let warnings = document.warnings()?;
    let catalog = document.catalog()?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let mut object = ObjectOptions::default();
    object.id = catalog;
    let mut stream = StreamDataOptions::default();
    stream.id = catalog;
    document.close(&CloseOptions::default())?;
    let codes = [
        code(document.apply_redactions(None, &ApplyRedactionsOptions::default())),
        code(document.catalog()),
        code(document.dropped_warnings()),
        code(document.encryption()),
        code(document.has_changes()),
        code(document.info_dictionary()),
        code(document.insert_blank_page(&InsertBlankPageOptions::default())),
        code(document.insert_pages(&other, &InsertPagesOptions::default())),
        code(other.insert_pages(&document, &InsertPagesOptions::default())),
        code(document.object(&object)),
        code(document.page(&PageOptions::default())),
        code(document.page_count()),
        code(document.save(&sink, None, &SaveOptions::default())),
        code(document.set_info_dictionary(&SetInfoDictionaryOptions::default())),
        code(document.signatures()),
        code(document.split(&split)),
        code(document.stream_data(&sink, &stream)),
        code(document.version()),
        code(document.warnings()),
        code(page.add_annotation(None, &AddAnnotationOptions::default())),
        code(page.annotations()),
        code(page.boundary(&BoundaryOptions::default())),
        code(page.id()),
        code(page.render(&sink, None, &RenderOptions::default())),
        code(page.rotate_by(&RotateByOptions::default())),
        code(page.rotation()),
        code(page.set_rotation(&SetRotationOptions::default())),
        code(annotation.info()),
        code(annotation.delete(&DeleteAnnotationOptions::default())),
        code(annotation.set_info(&SetAnnotationInfoOptions::default())),
        code(annotations.next()),
        code(warnings.next()),
        code(parts.next()),
    ];
    if count == 2 && codes == [Some(ErrorCode::DocumentClosed); 33] {
        Ok(())
    } else {
        Err(format!("{count} pages, {codes:?}").into())
    }
}

/// The code `result` failed with.
fn code<T>(result: Result<T, PdfError>) -> Option<ErrorCode> {
    result.err().map(|error| error.code())
}
