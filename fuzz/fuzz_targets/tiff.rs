//! Draws arbitrary bytes as a TIFF on a new page and saves the document, and reads every frame of the bytes as an image
//! file.

#![no_main]

extern crate alloc;

mod policy;

use alloc::sync::Arc;

use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{CreateOptions, Document, SaveOptions};
use starlightpdf::drawing::DrawImageOptions;
use starlightpdf::images::{ImageFormat, image_frames};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::ResourcePolicy;
use starlightpdf::output::{MemorySinkOptions, Sink};

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let mut bytes = BytesSourceOptions::default();
    bytes.bytes = Arc::new(data.to_vec());
    let Ok(source) = Source::from_bytes(&bytes) else {
        return;
    };
    let limits = policy::limits();
    let mut draw = DrawImageOptions::default();
    draw.format = Some(ImageFormat::Tiff);
    drop(ResourcePolicy::new(&limits).and_then(|policy| {
        let document = Document::create(Some(&policy), &CreateOptions::default())?;
        document
            .insert_blank_page(&InsertBlankPageOptions::default())?
            .draw_image(&source, None, None, &draw)?;
        document.save(
            &Sink::in_memory(&MemorySinkOptions::default())?,
            None,
            &SaveOptions::default(),
        )
    }));
    let Ok(frames) = image_frames(&source) else {
        return;
    };
    let mut read = 0_u32;
    while let Ok(Some(_)) = frames.next() {
        read = read.saturating_add(1);
        assert!(read <= frames.count(), "more frames than counted");
    }
});
