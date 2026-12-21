//! Opens arbitrary bytes, with the password `user` where the empty one fails, saves the document as
//! it is and with the options its first bytes pick, reopening and saving what that wrote. Those
//! bytes may also pick doing so again after edits, and opening strictly. An encrypted document is
//! also saved keeping its encryption. The `save-part` and `save-joined` targets save its parts and
//! the document inserted into itself.

#![no_main]

extern crate alloc;

mod opened;
mod policy;
mod saving;

use opened::{open, opened};
use saving::{chosen, edit, saves, split};
use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, SaveOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::security::Cipher;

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

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let (picked, file) = split(data);
    let (options, strict, edits) = chosen(picked);
    if let Some((document, password)) = opened(file, false) {
        kept(&document, password);
        saves(&document, &options, false);
        if edits {
            edit(&document);
            saves(&document, &options, false);
        }
    }
    if strict && let Some((document, _)) = opened(file, true) {
        saves(&document, &options, true);
    }
});
