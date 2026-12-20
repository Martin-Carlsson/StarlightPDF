//! Bytes allocated in all finding the embedded files where a page's annotations name one object
//! many times (ISO 32000-2:2020, 7.6.6, 7.11.4).

use std::fs;

use starlightpdf::PdfError;
use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::objects::StreamDataOptions;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf_memory::{allocated, dropped};

/// Most bytes reading the page's content or saving may allocate in all; measured 125,916 and
/// 348,527.
///
/// Reading the array again for each reference allocated 3,742,620 and 3,981,975.
const BOUND: usize = 1 << 20;

/// Its page's `Annots` names object 5, an array of 100 numbers, 300 times; `EFF` is not `StmF`
/// and its content, object 4, untyped, so reading the content or saving finds the embedded files.
const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../corpus/encryption/r4-aes-128-eff-annotations-repeated.pdf"
);

/// Finding the embedded files reads the array once, not once per reference.
///
/// # Panics
///
/// If opening, the read or the save fails, or either's bytes pass [`BOUND`].
#[test]
fn a_repeated_annotation_is_read_once() {
    let opened = open();
    assert!(opened.is_ok(), "open");
    let Ok(document) = opened else {
        return;
    };
    let (read, read_bytes) = allocated(|| -> Result<Vec<u8>, PdfError> {
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        let mut options = StreamDataOptions::default();
        options.id.number = 4;
        options.decode = true;
        document.stream_data(&sink, &options)?;
        sink.take_bytes()
    });
    assert_eq!(
        read.map_err(|error| error.code()),
        Ok(b"BT /F1 24 Tf 72 700 Td (Secret page) Tj ET".to_vec()),
        "content"
    );
    let (saved, saved_bytes) = allocated(|| {
        dropped()
            .and_then(|sink| document.save(&sink, None, &SaveOptions::default()))
            .map(drop)
    });
    assert_eq!(saved.map_err(|error| error.code()), Ok(()), "save");
    assert!(read_bytes <= BOUND, "{read_bytes} bytes read");
    assert!(saved_bytes <= BOUND, "{saved_bytes} bytes saved");
}

/// The file opened with the user password.
///
/// # Errors
///
/// [`starlightpdf::ErrorCode::InvalidHeader`], [`starlightpdf::ErrorCode::InvalidPassword`], [`starlightpdf::ErrorCode::Io`], [`starlightpdf::ErrorCode::LimitExceeded`], [`starlightpdf::ErrorCode::Malformed`], [`starlightpdf::ErrorCode::Unsupported`].
fn open() -> Result<Document, PdfError> {
    let mut source = BytesSourceOptions::default();
    source.bytes = fs::read(FILE).unwrap_or_default().into();
    let mut options = OpenOptions::default();
    options.password = String::from("user");
    Document::open(&Source::from_bytes(&source)?, None, &options)
}
