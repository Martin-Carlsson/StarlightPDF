//! Opens arbitrary bytes, saves the document as it is and with the options its first bytes pick,
//! reopening and saving what that wrote, then splits it into a part per page and saves the first
//! parts the same way. Those bytes may also pick doing so again after edits, and opening strictly.
//! Last it inserts the document into itself and saves it so.

#![no_main]

extern crate alloc;

mod policy;

use alloc::sync::Arc;

use starlightpdf::PdfError;
use starlightpdf::annotations::DeleteAnnotationOptions;
use starlightpdf::arrange::{InsertBlankPageOptions, InsertPagesOptions, SplitBy, SplitOptions};
use starlightpdf::document::{Document, OpenOptions, Optimization, PageOptions, SaveOptions};
use starlightpdf::drawing::DrawImageOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::ResourcePolicy;
use starlightpdf::metadata::SetInfoDictionaryOptions;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::ColorSpace;
use starlightpdf::security::Cipher;

/// An image drawn on an opened page.
const IMAGE: &[u8] = include_bytes!("../../tests/corpus/render/image-grey-alpha.png");

/// The optimizations, each with the bit of the first byte picking it.
const OPTIMIZATIONS: [(u8, Optimization); 4] = [
    (1, Optimization::CompressStreams),
    (2, Optimization::Deduplicate),
    (4, Optimization::ObjectStreams),
    (8, Optimization::SubsetFonts),
];

/// The most parts split from a document that are saved: each more saves a page as the first did.
const PARTS: usize = 2;

/// What `picked`, the bytes before the input's first `%`, choose.
///
/// The first's bits each optimization, from 16 grey, from 32 a strict open too and from 64 edits
/// too; the second the JPEG quality, the third the resolution, each none at 0; where not given,
/// every save option on, at 1, and neither strict nor edits. Returns the save options, whether to
/// open strictly and whether to edit.
fn chosen(picked: &[u8]) -> (SaveOptions, bool, bool) {
    let byte = |at: usize| picked.get(at).copied();
    let flags = byte(0).unwrap_or(u8::MAX);
    let also = |bit: u8| byte(0).is_some_and(|given| given & bit != 0);
    let mut options = SaveOptions::default();
    options.optimizations = OPTIMIZATIONS
        .iter()
        .filter(|pair| flags & pair.0 != 0)
        .map(|pair| pair.1)
        .collect();
    if flags & 16 != 0 {
        options.color_space = Some(ColorSpace::Gray);
    }
    options.image_quality = match byte(1) {
        None => Some(1),
        Some(0) => None,
        Some(level) => level.checked_rem(100).map(|rest| rest.saturating_add(1)),
    };
    options.image_resolution = match byte(2) {
        None => Some(1),
        Some(0) => None,
        Some(pixels) => Some(u32::from(pixels)),
    };
    (options, also(32), also(64))
}

/// Inserts a blank first page, draws `IMAGE` on the page after it, deletes that page's first
/// annotation and sets the title and modification date, each step past one that fails.
fn edit(document: &Document) {
    let mut blank = InsertBlankPageOptions::default();
    blank.index = Some(0);
    drop(document.insert_blank_page(&blank));
    let mut second = PageOptions::default();
    second.index = 1;
    if let Ok(page) = document.page(&second) {
        let mut image = BytesSourceOptions::default();
        image.bytes = Arc::new(IMAGE.to_vec());
        drop(
            Source::from_bytes(&image)
                .and_then(|made| page.draw_image(&made, None, None, &DrawImageOptions::default())),
        );
        if let Ok(annotations) = page.annotations()
            && let Ok(Some(annotation)) = annotations.next()
        {
            drop(annotation.delete(&DeleteAnnotationOptions::default()));
        }
    }
    let mut info = SetInfoDictionaryOptions::default();
    info.title = Some(String::from("Edited"));
    info.modified = Some(String::from("2026-01-02T03:04:05Z"));
    drop(document.set_info_dictionary(&info));
    drop(document.info_dictionary());
}

/// Inserts every page of `document` after its own, allowing loss, and saves it as [`saves`] does.
fn joined(document: &Document, options: &SaveOptions) {
    let mut insert = InsertPagesOptions::default();
    insert.allow_loss = true;
    if document.insert_pages(document, &insert).is_ok() {
        saves(document, options, false);
    }
}

/// The document in `bytes`, its decoded data and objects limited, opened strictly if `strict`.
///
/// # Errors
///
/// [`ErrorCode::InvalidHeader`](starlightpdf::ErrorCode::InvalidHeader), [`ErrorCode::InvalidPassword`](starlightpdf::ErrorCode::InvalidPassword), [`ErrorCode::Io`](starlightpdf::ErrorCode::Io), [`ErrorCode::LimitExceeded`](starlightpdf::ErrorCode::LimitExceeded), [`ErrorCode::Malformed`](starlightpdf::ErrorCode::Malformed), [`ErrorCode::NotSeekable`](starlightpdf::ErrorCode::NotSeekable), [`ErrorCode::Unsupported`](starlightpdf::ErrorCode::Unsupported).
fn open(bytes: Vec<u8>, strict: bool) -> Result<Document, PdfError> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(bytes);
    let mut limits = policy::limits();
    limits.object_limit = Some(1 << 16_u32);
    let mut options = OpenOptions::default();
    options.strict = strict;
    Document::open(
        &Source::from_bytes(&source)?,
        Some(&ResourcePolicy::new(&limits)?),
        &options,
    )
}

/// Saves `document`, then the first [`PARTS`] parts split from it a page apiece, reopening strictly
/// if `strict`.
fn run(document: &Document, options: &SaveOptions, strict: bool) {
    saves(document, options, strict);
    let mut split = SplitOptions::default();
    split.by = SplitBy::Pages;
    split.count = 1;
    split.allow_loss = true;
    if let Ok(parts) = document.split(&split) {
        for _ in 0..PARTS {
            let Ok(Some(part)) = parts.next() else {
                break;
            };
            saves(&part, options, strict);
        }
    }
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let start = data
        .iter()
        .position(|byte| *byte == b'%')
        .unwrap_or(data.len());
    let (picked, file) = data.split_at_checked(start).unwrap_or((&[], data));
    let (options, strict, edits) = chosen(picked);
    if let Ok(document) = open(file.to_vec(), false) {
        run(&document, &options, false);
        if edits {
            edit(&document);
            run(&document, &options, false);
        }
        joined(&document, &options);
    }
    if strict && let Ok(document) = open(file.to_vec(), true) {
        run(&document, &options, true);
    }
});

/// Saves `document` decrypted to a sink in memory with `options`; the bytes written.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`](starlightpdf::ErrorCode::BudgetExceeded), [`ErrorCode::CapabilityMissing`](starlightpdf::ErrorCode::CapabilityMissing), [`ErrorCode::DocumentClosed`](starlightpdf::ErrorCode::DocumentClosed), [`ErrorCode::IncrementalRefused`](starlightpdf::ErrorCode::IncrementalRefused), [`ErrorCode::InvalidArgument`](starlightpdf::ErrorCode::InvalidArgument), [`ErrorCode::Io`](starlightpdf::ErrorCode::Io), [`ErrorCode::LimitExceeded`](starlightpdf::ErrorCode::LimitExceeded), [`ErrorCode::LossRefused`](starlightpdf::ErrorCode::LossRefused), [`ErrorCode::Malformed`](starlightpdf::ErrorCode::Malformed), [`ErrorCode::NotImplemented`](starlightpdf::ErrorCode::NotImplemented), [`ErrorCode::NotSeekable`](starlightpdf::ErrorCode::NotSeekable), [`ErrorCode::StaleHandle`](starlightpdf::ErrorCode::StaleHandle).
fn save(document: &Document, options: &SaveOptions) -> Result<Vec<u8>, PdfError> {
    let mut given = options.clone();
    given.break_signatures = true;
    given.cipher = Some(Cipher::Unencrypted);
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(document.save(&sink, None, &given)?);
    sink.take_bytes()
}

/// Saves `document` as it is and with `options`, then reopens, strictly if `strict`, and saves
/// what that wrote.
fn saves(document: &Document, options: &SaveOptions, strict: bool) {
    let plain = SaveOptions::default();
    drop(save(document, &plain));
    drop(
        save(document, options)
            .and_then(|bytes| open(bytes, strict))
            .and_then(|saved| save(&saved, &plain)),
    );
}
