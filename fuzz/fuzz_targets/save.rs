//! Opens arbitrary bytes, with the password `user` where the empty one fails, saves the document as
//! it is and with the options its first bytes pick, reopening and saving what that wrote, then
//! splits it into a part per page and saves the first parts the same way. Those bytes may also pick
//! doing so again after edits, and opening strictly. An encrypted document is also saved keeping
//! its encryption. Last it inserts pages those bytes pick, then the whole document, into itself and
//! saves it so.

#![no_main]

extern crate alloc;

mod opened;
mod policy;

use alloc::sync::Arc;

use opened::{open, opened};
use starlightpdf::annotations::DeleteAnnotationOptions;
use starlightpdf::arrange::{InsertBlankPageOptions, InsertPagesOptions, SplitBy, SplitOptions};
use starlightpdf::document::{Document, Optimization, PageOptions, SaveOptions};
use starlightpdf::drawing::DrawImageOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::metadata::SetInfoDictionaryOptions;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::ColorSpace;
use starlightpdf::security::Cipher;
use starlightpdf::{ErrorCode, PdfError};

/// An image drawn on an opened page.
const IMAGE: &[u8] = include_bytes!("../../tests/corpus/render/image-grey-alpha.png");

/// The most pages a listed insert copies.
const LISTED: usize = 4;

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

/// Inserts pages of `document` into itself, then every page after its own, allowing loss, and
/// saves it as [`saves`] does if either inserted.
///
/// The first pages go before the page `picked`'s fourth byte gives, else the first; its next
/// [`LISTED`] bytes give them, else the last page alone; each byte modulo the page count.
fn joined(document: &Document, options: &SaveOptions, picked: &[u8]) {
    let mut insert = InsertPagesOptions::default();
    insert.allow_loss = true;
    let listed = if let Ok(count) = document.page_count()
        && let Some(last) = count.checked_sub(1)
    {
        let page = |byte: &u8| u32::from(*byte).checked_rem(count).unwrap_or_default();
        let pages: Vec<u32> = picked.iter().skip(4).take(LISTED).map(page).collect();
        let mut some = InsertPagesOptions::default();
        some.allow_loss = true;
        some.index = Some(picked.get(3).map_or(0, page));
        some.pages = Some(if pages.is_empty() { vec![last] } else { pages });
        document.insert_pages(document, &some).is_ok()
    } else {
        false
    };
    if document.insert_pages(document, &insert).is_ok() || listed {
        saves(document, options, false);
    }
}

/// Saves `document`, if encrypted, keeping its encryption, and reopens that with `password`, which
/// opened it.
///
/// # Panics
///
/// When `password` does not open it (ISO 32000-2:2020, 7.6.4).
fn kept(document: &Document, password: &str) {
    let mut options = SaveOptions::default();
    options.break_signatures = true;
    if document
        .encryption()
        .is_ok_and(|found| found.cipher != Cipher::Unencrypted)
        && let Ok(sink) = Sink::in_memory(&MemorySinkOptions::default())
        && document.save(&sink, None, &options).is_ok()
        && let Ok(bytes) = sink.take_bytes()
        && let Err(error) = open(bytes, false, password)
    {
        assert!(
            error.code() != ErrorCode::InvalidPassword,
            "a save keeping the encryption does not open with the password that opened its source"
        );
    }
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
    if let Some((document, password)) = opened(file, false) {
        kept(&document, password);
        run(&document, &options, false);
        if edits {
            edit(&document);
            run(&document, &options, false);
        }
        joined(&document, &options, picked);
    }
    if strict && let Some((document, _)) = opened(file, true) {
        run(&document, &options, true);
    }
});

/// Saves `document` decrypted to a sink in memory with `options`; the bytes written.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`], [`ErrorCode::CapabilityMissing`], [`ErrorCode::DocumentClosed`], [`ErrorCode::IncrementalRefused`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::LossRefused`], [`ErrorCode::Malformed`], [`ErrorCode::NotImplemented`], [`ErrorCode::NotSeekable`], [`ErrorCode::StaleHandle`].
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
            .and_then(|bytes| open(bytes, strict, ""))
            .and_then(|saved| save(&saved, &plain)),
    );
}
