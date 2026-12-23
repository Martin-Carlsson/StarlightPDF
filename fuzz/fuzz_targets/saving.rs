//! What the save targets share: the options an input's first bytes pick, the edits and the saves.

use alloc::sync::Arc;

use starlightpdf::PdfError;
use starlightpdf::annotations::DeleteAnnotationOptions;
use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{Document, Optimization, PageOptions, SaveOptions};
use starlightpdf::drawing::DrawImageOptions;
use starlightpdf::forms::{DeleteFieldOptions, SetValueOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::metadata::SetInfoDictionaryOptions;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::ColorSpace;
use starlightpdf::security::Cipher;

use crate::opened::open;

/// The most fields filled: each fill draws every widget of the field, so thousands take
/// longer than a fuzz input may.
const FIELDS: usize = 16;

/// Text filled in, of lines a carriage return and line feed, a carriage return and a line feed
/// end, and a character beyond ASCII.
const FILLED: &str = "Ab 1\r\ncd\re\u{e9}\nf";

/// An image drawn on an opened page.
const IMAGE: &[u8] = include_bytes!("../../tests/corpus/render/image-grey-alpha.png");

/// The optimizations, each with the bit of the first byte picking it.
const OPTIMIZATIONS: [(u8, Optimization); 4] = [
    (1, Optimization::CompressStreams),
    (2, Optimization::Deduplicate),
    (4, Optimization::ObjectStreams),
    (8, Optimization::SubsetFonts),
];

/// What `picked`, the bytes before the input's first `%`, choose.
///
/// The first's bits each optimization, from 16 grey, from 32 a strict open too and from 64 edits
/// too; the second the JPEG quality, the third the resolution, each none at 0; where not given,
/// every save option on, at 1, and neither strict nor edits. Returns the save options, whether to
/// open strictly and whether to edit.
pub(crate) fn chosen(picked: &[u8]) -> (SaveOptions, bool, bool) {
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

/// Edits `document`, each step past one that fails.
///
/// Inserts a blank first page, draws `IMAGE` on the page after it, deletes that page's first
/// annotation, fills and deletes fields as [`fill`] does and sets the title and modification date.
pub(crate) fn edit(document: &Document) {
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
    fill(document);
    let mut info = SetInfoDictionaryOptions::default();
    info.title = Some(String::from("Edited"));
    info.modified = Some(String::from("2026-01-02T03:04:05Z"));
    drop(document.set_info_dictionary(&info));
    drop(document.info_dictionary());
}

/// Reads the first [`FIELDS`] fields of `document`, sets each to its first choice, else `Yes`,
/// and to [`FILLED`], reading it again, and deletes the first.
fn fill(document: &Document) {
    let Ok(fields) = document.fields() else {
        return;
    };
    for at in 0..FIELDS {
        let Ok(Some(field)) = fields.next() else {
            break;
        };
        let first = field
            .info()
            .ok()
            .and_then(|info| info.choices.into_iter().next());
        for value in [
            first.unwrap_or_else(|| String::from("Yes")),
            String::from(FILLED),
        ] {
            let mut options = SetValueOptions::default();
            options.value = value;
            drop(field.set_value(&options));
        }
        drop(field.info());
        if at == 0 {
            drop(field.delete(&DeleteFieldOptions::default()));
        }
    }
}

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
pub(crate) fn saves(document: &Document, options: &SaveOptions, strict: bool) {
    let plain = SaveOptions::default();
    drop(save(document, &plain));
    drop(
        save(document, options)
            .and_then(|bytes| open(bytes, strict, ""))
            .and_then(|saved| save(&saved, &plain)),
    );
}

/// `data` split at its first `%`: the bytes before, which pick as [`chosen`] says, and the file.
pub(crate) fn split(data: &[u8]) -> (&[u8], &[u8]) {
    let start = data
        .iter()
        .position(|byte| *byte == b'%')
        .unwrap_or(data.len());
    data.split_at_checked(start).unwrap_or((&[], data))
}
