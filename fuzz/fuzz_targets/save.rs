//! Opens arbitrary bytes, edits the document as its first bytes pick, saves it as it is and with the
//! options they pick, reopening and saving what that wrote, then splits it into a part per page and
//! saves each part the same way.

#![no_main]

extern crate alloc;

use alloc::sync::Arc;

use starlightpdf::PdfError;
use starlightpdf::annotations::DeleteAnnotationOptions;
use starlightpdf::arrange::{InsertBlankPageOptions, SplitBy, SplitOptions};
use starlightpdf::document::{Document, OpenOptions, Optimization, PageOptions, SaveOptions};
use starlightpdf::drawing::DrawImageOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::metadata::SetInfoDictionaryOptions;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::ColorSpace;
use starlightpdf::security::Cipher;

/// The optimizations, each with the bit of the first byte picking it.
const OPTIMIZATIONS: [(u8, Optimization); 4] = [
    (1, Optimization::CompressStreams),
    (2, Optimization::Deduplicate),
    (4, Optimization::ObjectStreams),
    (8, Optimization::SubsetFonts),
];

/// An image drawn on an opened page.
const IMAGE: &[u8] = include_bytes!("../../tests/corpus/render/image-grey-alpha.png");

/// What `picked`, the bytes before the input's first `%`, choose: the first's bits each
/// optimization, from 16 grey, from 32 a lenient open and from 64 edits; the second the JPEG
/// quality, the third the resolution, each none at 0; every option on, at 1, where not given.
/// Returns the save options, whether to open strictly and whether to edit.
fn chosen(picked: &[u8]) -> (SaveOptions, bool, bool) {
    let byte = |at: usize| picked.get(at).copied();
    let flags = byte(0).unwrap_or(u8::MAX);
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
    (options, flags & 32 == 0, flags & 64 != 0)
}

/// The document in `bytes`, its decoded data and objects limited, opened strictly if `strict`.
fn open(bytes: Vec<u8>, strict: bool) -> Result<Document, PdfError> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(bytes);
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(1 << 20_u32);
    limits.object_limit = Some(1 << 16_u32);
    let mut options = OpenOptions::default();
    options.strict = strict;
    Document::open(
        &Source::from_bytes(&source)?,
        Some(&ResourcePolicy::new(&limits)?),
        &options,
    )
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

/// Saves `document` decrypted to a sink in memory with `options`; the bytes written.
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

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let start = data
        .iter()
        .position(|byte| *byte == b'%')
        .unwrap_or(data.len());
    let (picked, file) = data.split_at_checked(start).unwrap_or((&[], data));
    let (options, strict, edits) = chosen(picked);
    let Ok(document) = open(file.to_vec(), strict) else {
        return;
    };
    if edits {
        edit(&document);
    }
    saves(&document, &options, strict);
    let mut split = SplitOptions::default();
    split.by = SplitBy::Pages;
    split.count = 1;
    split.allow_loss = true;
    if let Ok(parts) = document.split(&split) {
        while let Ok(Some(part)) = parts.next() {
            saves(&part, &options, strict);
        }
    }
});
