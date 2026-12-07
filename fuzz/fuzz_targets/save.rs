//! Opens arbitrary bytes, saves the document as it is and with the options its first bytes pick,
//! reopening and saving what that wrote, then splits it into a part per page and saves each part
//! the same way.

#![no_main]

extern crate alloc;

use alloc::sync::Arc;

use starlightpdf::PdfError;
use starlightpdf::arrange::{SplitBy, SplitOptions};
use starlightpdf::document::{Document, OpenOptions, Optimization, SaveOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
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

/// The options `picked`, the bytes before the input's first `%`, choose: the first's bits each
/// optimization and, from 16, grey; the second the JPEG quality, the third the resolution, each
/// none at 0; every option on, at 1, where not given.
fn chosen(picked: &[u8]) -> SaveOptions {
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
    options
}

/// The document in `bytes`, its decoded data and objects limited.
fn open(bytes: Vec<u8>) -> Result<Document, PdfError> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(bytes);
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(1 << 20_u32);
    limits.object_limit = Some(1 << 16_u32);
    Document::open(
        &Source::from_bytes(&source)?,
        Some(&ResourcePolicy::new(&limits)?),
        &OpenOptions::default(),
    )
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

/// Saves `document` as it is and with `options`, then reopens and saves what that wrote.
fn saves(document: &Document, options: &SaveOptions) {
    let plain = SaveOptions::default();
    drop(save(document, &plain));
    drop(
        save(document, options)
            .and_then(open)
            .and_then(|saved| save(&saved, &plain)),
    );
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let start = data
        .iter()
        .position(|byte| *byte == b'%')
        .unwrap_or(data.len());
    let (picked, file) = data.split_at_checked(start).unwrap_or((&[], data));
    let options = chosen(picked);
    let Ok(document) = open(file.to_vec()) else {
        return;
    };
    saves(&document, &options);
    let mut split = SplitOptions::default();
    split.by = SplitBy::Pages;
    split.count = 1;
    split.allow_loss = true;
    if let Ok(parts) = document.split(&split) {
        while let Ok(Some(part)) = parts.next() {
            saves(&part, &options);
        }
    }
});
