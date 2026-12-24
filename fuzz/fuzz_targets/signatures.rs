//! Lists a document's signatures, reads each and verifies it at a fixed time with no roots, then with some. Input
//! starting `%PDF` is the whole file, opened with the empty password or `user`, trusting next the certificates each
//! signature holds. Any other input is the `Contents` of the one signature of a built file, `adbe.pkcs7.detached`,
//! its `ByteRange` leaving out exactly that hex string (ISO 32000-2:2020, 12.8.1), trusting next the input as
//! certificates.

#![no_main]

extern crate alloc;

mod file;
mod opened;
mod policy;

use file::{file, stream};
use opened::{open, opened};
use starlightpdf::document::Document;
use starlightpdf::signatures::VerifyOptions;

/// The `ByteRange` written before its numbers are known, each as wide as any written over it.
const PLACEHOLDER: &[u8] = b"[0000000000 0000000000 0000000000 0000000000]";

/// The most signatures verified: fields sharing one signature dictionary each verify it again, so
/// many take longer than a fuzz input may.
const SIGNATURES: usize = 4;

/// The validation date: fixed, as an empty one reads the clock.
const TIME: &str = "2026-01-01T00:00:00Z";

/// Where `needle` first starts in `bytes`.
fn find(bytes: &[u8], needle: &[u8]) -> Option<usize> {
    bytes
        .windows(needle.len())
        .position(|window| window == needle)
}

/// A file with one signed signature field whose `Contents` are `data`, its `ByteRange` all of the file but that hex
/// string, `<` and `>` included.
fn signed(data: &[u8]) -> Vec<u8> {
    let hex: String = data
        .iter()
        .flat_map(|byte| [byte >> 4_u32, byte & 0xf])
        .filter_map(|nibble| char::from_digit(u32::from(nibble), 16))
        .collect();
    let mut built = file(&[
        b"<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [4 0 R] /SigFlags 3 >> >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Annots [4 0 R] >>".to_vec(),
        b"<< /FT /Sig /T (Signer) /V 5 0 R /Type /Annot /Subtype /Widget /Rect [0 0 0 0] /F 132 /P 3 0 R /AP << /N 6 0 R >> >>".to_vec(),
        [
            b"<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /adbe.pkcs7.detached /ByteRange ",
            PLACEHOLDER,
            b" /Contents <",
            hex.as_bytes(),
            b"> >>",
        ]
        .concat(),
        stream("/Type /XObject /Subtype /Form /BBox [0 0 0 0]", b""),
    ]);
    if let (Some(range), Some(contents)) = (find(&built, PLACEHOLDER), find(&built, b"/Contents <"))
    {
        let gap = contents.saturating_add(b"/Contents ".len());
        let after = gap.saturating_add(hex.len()).saturating_add(2);
        let rest = built.len().saturating_sub(after);
        let numbers = format!("[0000000000 {gap:010} {after:010} {rest:010}]");
        if let Some(slot) = built.get_mut(range..range.saturating_add(PLACEHOLDER.len())) {
            slot.copy_from_slice(numbers.as_bytes());
        }
    }
    built
}

/// Reads the first [`SIGNATURES`] signatures of `document` and verifies each with no roots, then with `roots`, or
/// without them the certificates it holds.
fn verify(document: &Document, roots: Option<&[u8]>) {
    let Ok(signatures) = document.signatures() else {
        return;
    };
    for _ in 0..SIGNATURES {
        let Ok(Some(signature)) = signatures.next() else {
            break;
        };
        let held = signature.info().map_or_default(|info| info.certificates);
        let mut options = VerifyOptions::default();
        options.time = String::from(TIME);
        drop(signature.verify(&options));
        options.roots = roots.unwrap_or(&held).to_vec();
        drop(signature.verify(&options));
    }
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let (opening, roots) = if data.starts_with(b"%PDF") {
        (
            opened(data, false).map(|(document, _password)| document),
            None,
        )
    } else {
        (open(signed(data), false, "").ok(), Some(data))
    };
    if let Some(document) = opening {
        verify(&document, roots);
    }
});
