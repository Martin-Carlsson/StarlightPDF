//! What the save targets share: the options an input's first bytes pick, the edits and the saves.

use alloc::sync::Arc;

use starlightpdf::annotations::DeleteAnnotationOptions;
use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{Document, Optimization, PageOptions, SaveOptions};
use starlightpdf::drawing::DrawImageOptions;
use starlightpdf::forms::{DeleteFieldOptions, SetValueOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::metadata::SetInfoDictionaryOptions;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::ColorSpace;
use starlightpdf::security::{Cipher, Permission};
use starlightpdf::{ErrorCode, PdfError};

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

/// The owner password of a protected save.
const OWNER: &str = "new owner";

/// The restrictions, each with the bit of the tenth byte picking it.
const RESTRICTIONS: [(u8, Permission); 7] = [
    (1, Permission::Annotate),
    (2, Permission::Assemble),
    (4, Permission::Copy),
    (8, Permission::Edit),
    (16, Permission::FillForms),
    (32, Permission::Print),
    (64, Permission::PrintHighQuality),
];

/// The user password of a protected save.
const USER: &str = "new user";

/// What `picked`, the bytes before the input's first `%`, choose.
///
/// The first's bits each optimization, from 16 grey, from 32 a strict open too and from 64 edits
/// too; the second the JPEG quality, the third the resolution, each none at 0; where not given,
/// every save option on, at 1, and neither strict nor edits. The first's 128 protects as
/// [`protect`] says from the ninth and tenth, `save-joined` taking those between. Returns the save
/// options, whether to open strictly and whether to edit.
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
    if also(128) {
        protect(
            &mut options,
            byte(8).unwrap_or(u8::MAX),
            byte(9).unwrap_or(u8::MAX),
        );
    }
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

/// Whether `error` is a limit, which an encrypted file may pass where the same file unencrypted
/// does not: it has an object more, and its later version may add object streams.
const fn limited(error: &PdfError) -> bool {
    matches!(
        error.code(),
        ErrorCode::BudgetExceeded | ErrorCode::LimitExceeded
    )
}

/// Has `options` encrypt with new passwords: `how`'s lowest two bits pick RC4, AES-128 or else
/// AES-256, 4 the owner password, 8 the user password, which is also set where 4 is not; `denied`
/// picks [`RESTRICTIONS`].
fn protect(options: &mut SaveOptions, how: u8, denied: u8) {
    options.cipher = Some(match how & 3 {
        0 => Cipher::Rc4,
        1 => Cipher::Aes128,
        _ => Cipher::Aes256,
    });
    let owned = how & 4 != 0;
    if owned {
        options.owner_password = String::from(OWNER);
    }
    if how & 8 != 0 || !owned {
        options.user_password = String::from(USER);
    }
    options.restrictions = RESTRICTIONS
        .iter()
        .filter(|pair| denied & pair.0 != 0)
        .map(|pair| pair.1)
        .collect();
}

/// Saves `document` with `options`, which encrypt, and opens that, strictly if `strict`, with each
/// password; `saves` tells whether the same save unencrypted succeeds, `opens` whether what that
/// wrote opens.
///
/// # Panics
///
/// When it fails but for a limit where that save does not; when what it wrote opens with a wrong
/// password, or not with a right one but for a limit where that save's does; or when it reports
/// another cipher or lacks a restriction (ISO 32000-2:2020, 7.6.4).
fn protected(
    document: &Document,
    options: &SaveOptions,
    strict: bool,
    (saves, opens): (bool, bool),
) {
    let bytes = match written(document, options) {
        Ok(bytes) => bytes,
        Err(error) => {
            assert!(
                !saves || limited(&error),
                "a save fails only when it encrypts: {error}"
            );
            return;
        }
    };
    for password in ["", USER, OWNER] {
        // A user password alone is the owner's too; an owner password alone leaves the user's empty.
        let user = password == options.user_password;
        let right = user || (!password.is_empty() && password == options.owner_password);
        match open(bytes.clone(), strict, password) {
            Ok(reread) => {
                assert!(right, "an encrypted save opens with a wrong password");
                assert!(
                    reread.encryption().is_ok_and(|found| {
                        Some(found.cipher) == options.cipher
                            && options
                                .restrictions
                                .iter()
                                .all(|denied| found.restrictions.contains(denied))
                    }),
                    "an encrypted save reports another cipher or lacks a restriction"
                );
                if user {
                    drop(save(&reread, &SaveOptions::default()));
                }
            }
            Err(error) => assert!(
                !opens || limited(&error) || (!right && error.code() == ErrorCode::InvalidPassword),
                "an encrypted save does not open as its passwords tell: {error}"
            ),
        }
    }
}

/// Saves `document` decrypted to a sink in memory with `options`, less any protection; the bytes
/// written.
///
/// # Errors
///
/// As [`written`].
fn save(document: &Document, options: &SaveOptions) -> Result<Vec<u8>, PdfError> {
    let mut given = options.clone();
    given.cipher = Some(Cipher::Unencrypted);
    given.owner_password.clear();
    given.restrictions.clear();
    given.user_password.clear();
    written(document, &given)
}

/// Saves `document` as it is and with `options`, then reopens, strictly if `strict`, and saves
/// what that wrote; where `options` encrypt, also as [`protected`] does.
pub(crate) fn saves(document: &Document, options: &SaveOptions, strict: bool) {
    let plain = SaveOptions::default();
    drop(save(document, &plain));
    let bytes = save(document, options);
    let saves = bytes.is_ok();
    let reopened = bytes.and_then(|found| open(found, strict, ""));
    if options.cipher.is_some() {
        protected(document, options, strict, (saves, reopened.is_ok()));
    }
    drop(reopened.and_then(|saved| save(&saved, &plain)));
}

/// `data` split at its first `%`: the bytes before, which pick as [`chosen`] says, and the file.
pub(crate) fn split(data: &[u8]) -> (&[u8], &[u8]) {
    let start = data
        .iter()
        .position(|byte| *byte == b'%')
        .unwrap_or(data.len());
    data.split_at_checked(start).unwrap_or((&[], data))
}

/// Saves `document` to a sink in memory with `options`, breaking signatures; the bytes written.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`], [`ErrorCode::CapabilityMissing`], [`ErrorCode::DocumentClosed`], [`ErrorCode::IncrementalRefused`], [`ErrorCode::InvalidArgument`], [`ErrorCode::Io`], [`ErrorCode::LimitExceeded`], [`ErrorCode::LossRefused`], [`ErrorCode::Malformed`], [`ErrorCode::NotImplemented`], [`ErrorCode::NotSeekable`], [`ErrorCode::StaleHandle`].
fn written(document: &Document, options: &SaveOptions) -> Result<Vec<u8>, PdfError> {
    let mut given = options.clone();
    given.break_signatures = true;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(document.save(&sink, None, &given)?);
    sink.take_bytes()
}
