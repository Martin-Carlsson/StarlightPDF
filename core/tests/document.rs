//! Whether a document has changes, and a page's object.

use core::error::Error;
use std::path::PathBuf;

use starlightpdf::arrange::{SplitBy, SplitOptions};
use starlightpdf::document::{CreateOptions, Document, OpenOptions, PageOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::metadata::SetInfoDictionaryOptions;
use starlightpdf::objects::{ObjectId, ObjectOptions};

/// Two pages: objects 3 and 4, generation 0.
const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../tests/corpus/redact/annotations.pdf"
);

/// `FILE`, opened.
fn open() -> Result<Document, Box<dyn Error>> {
    let mut source = FileSourceOptions::default();
    source.file = PathBuf::from(FILE);
    Ok(Document::open(
        &Source::from_file(&source)?,
        None,
        &OpenOptions::default(),
    )?)
}

/// A document opened has no changes until edited; one created or split off has.
#[test]
fn has_changes_once_edited_created_or_split() -> Result<(), Box<dyn Error>> {
    let document = open()?;
    let before = document.has_changes()?;
    let mut split = SplitOptions::default();
    split.allow_loss = true;
    split.by = SplitBy::Pages;
    split.count = 1;
    let part = document.split(&split)?.next()?.ok_or("no part")?;
    let mut info = SetInfoDictionaryOptions::default();
    info.title = Some(String::from("T"));
    document.set_info_dictionary(&info)?;
    let created = Document::create(None, &CreateOptions::default())?;
    let found = [
        before,
        document.has_changes()?,
        part.has_changes()?,
        created.has_changes()?,
    ];
    if found == [false, true, true, true] {
        Ok(())
    } else {
        Err(format!("{found:?}").into())
    }
}

/// A page's id is its object, which the object layer reads (ISO 32000-2:2020, 7.7.3.3).
#[test]
fn page_id_is_its_object() -> Result<(), Box<dyn Error>> {
    let document = open()?;
    let mut page = PageOptions::default();
    page.index = 1;
    let id = document.page(&page)?.id()?;
    let mut expected = ObjectId::default();
    expected.number = 4;
    let mut object = ObjectOptions::default();
    object.id = id;
    let text = document.object(&object)?;
    if id == expected && text.starts_with("<< /Type /Page ") {
        Ok(())
    } else {
        Err(format!("{id:?}: {text}").into())
    }
}
