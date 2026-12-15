//! Work of reading many members of one object stream that decodes past the decoded limit.

use std::path::PathBuf;

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::objects::ObjectOptions;
use starlightpdf::{ErrorCode, PdfError};
use starlightpdf_memory::allocated;

/// A decoded limit the object stream passes: objects 6 to 2000 end before it.
const DECODED: u64 = 1 << 18;

/// 5,000 annotations, objects 6 to 5005, in one object stream that decodes to 558,416 bytes: object
/// `n` at 57,816 + 100 `n`, each under 100 bytes (ISO 32000-2:2020, 7.5.7).
const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../corpus/render/render-annotations-one-stream.pdf"
);

/// The last object read: those to it end 4 KiB and more before [`DECODED`].
const LAST: u32 = 2000;

/// Listing the annotations and reading each until one past the decoded limit fails takes work in
/// proportion to the object stream, not to it times the annotations.
///
/// At most 32 units a byte of [`DECODED`]; measured 4,196,101 units, where decoding it again for
/// each took 1,846,605,263.
///
/// # Panics
///
/// If too few annotations read, the first past the limit does not fail `LimitExceeded` or the work passes the bound.
#[test]
fn annotations_of_a_long_object_stream_decode_it_about_once() {
    let read = || -> Result<(u32, Option<ErrorCode>), PdfError> {
        let annotations = open()?.page(&PageOptions::default())?.annotations()?;
        let mut count = 0_u32;
        loop {
            match annotations
                .next()
                .and_then(|found| found.map(|annotation| annotation.info()).transpose())
            {
                Ok(Some(_)) => count = count.saturating_add(1),
                Ok(None) => return Ok((count, None)),
                Err(error) => return Ok((count, Some(error.code()))),
            }
        }
    };
    let start = starlightpdf::work_spent();
    let found = read().map_err(|error| error.code());
    let work = starlightpdf::work_spent().saturating_sub(start);
    let (count, code) = found.unwrap_or_default();
    assert!(count > LAST - 6, "{found:?}");
    assert_eq!(
        code,
        Some(ErrorCode::LimitExceeded),
        "the first past the limit"
    );
    assert!(work <= DECODED * 32, "{work} units");
}

/// Reading objects 6 to [`LAST`] one by one decodes the object stream about once, not once per
/// object.
///
/// At most 8 MiB allocated in all; measured 2,560,956, where decoding it again for each allocated
/// 81,882,903.
///
/// # Panics
///
/// If opening or a read fails, an object lacks `/Square` or the bytes pass 8 MiB.
#[test]
fn objects_of_a_long_object_stream_decode_it_about_once() {
    let opened = open();
    assert!(opened.is_ok(), "open");
    let Ok(document) = opened else {
        return;
    };
    let (read, bytes) = allocated(|| -> Result<(), PdfError> {
        for number in 6..=LAST {
            let mut options = ObjectOptions::default();
            options.id.number = number;
            assert!(document.object(&options)?.contains("/Square"), "{number}");
        }
        Ok(())
    });
    assert_eq!(read.map_err(|error| error.code()), Ok(()), "read");
    assert!(bytes <= 8_usize << 20_u32, "{bytes} bytes");
}

/// The file opened under [`DECODED`].
///
/// # Errors
///
/// [`ErrorCode::InvalidHeader`], [`ErrorCode::InvalidPassword`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::Malformed`], [`ErrorCode::NotSeekable`], [`ErrorCode::Unsupported`].
fn open() -> Result<Document, PdfError> {
    let mut options = ResourcePolicyOptions::default();
    options.decoded_limit = Some(DECODED);
    let mut source = FileSourceOptions::default();
    source.file = PathBuf::from(FILE);
    Document::open(
        &Source::from_file(&source)?,
        Some(&ResourcePolicy::new(&options)?),
        &OpenOptions::default(),
    )
}
