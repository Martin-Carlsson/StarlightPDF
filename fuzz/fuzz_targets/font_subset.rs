//! Saves a page showing text in arbitrary bytes as TrueType and CFF programs with their glyphs
//! subset, then renders the saved file; one length in five does so again, opening strictly.

#![no_main]

extern crate alloc;

mod policy;

use alloc::sync::Arc;

use starlightpdf::PdfError;
use starlightpdf::document::{Document, OpenOptions, Optimization, PageOptions, SaveOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::ResourcePolicy;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;

/// The objects from 1, two programs of `data` at 7 and 10.
fn objects(data: &[u8]) -> Vec<Vec<u8>> {
    let descriptor = |file: &str| {
        format!(
            "<< /Type /FontDescriptor /FontName /SLTest /Flags 32 /FontBBox [0 0 1000 1000] /ItalicAngle 0 \
             /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80 {file} >>"
        )
        .into_bytes()
    };
    vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /T 5 0 R /F 8 0 R /C 11 0 R >> >> \
          /Contents 4 0 R >>"
            .to_vec(),
        stream(
            "",
            b"BT /T 20 Tf 5 60 Td (AB C\\001) Tj /F 20 Tf 0 -20 Td (AC) Tj /C 20 Tf 0 -20 Td <00000002000A> Tj ET",
        ),
        b"<< /Type /Font /Subtype /TrueType /BaseFont /SLTest /FirstChar 65 /LastChar 67 /Widths [500 500 500] \
          /Encoding /WinAnsiEncoding /FontDescriptor 6 0 R >>"
            .to_vec(),
        descriptor("/FontFile2 7 0 R"),
        stream("", data),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /SLTest /FirstChar 65 /LastChar 67 /Widths [500 500 500] \
          /FontDescriptor 9 0 R >>"
            .to_vec(),
        descriptor("/FontFile3 10 0 R"),
        stream("/Subtype /Type1C", data),
        b"<< /Type /Font /Subtype /Type0 /BaseFont /SLTest /Encoding /Identity-H /DescendantFonts [12 0 R] >>".to_vec(),
        b"<< /Type /Font /Subtype /CIDFontType0 /BaseFont /SLTest /FontDescriptor 9 0 R \
          /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> >>"
            .to_vec(),
    ]
}

/// The document in `bytes`, its decoded data limited, opened strictly if `strict`.
///
/// # Errors
///
/// [`ErrorCode::InvalidHeader`](starlightpdf::ErrorCode::InvalidHeader), [`ErrorCode::InvalidPassword`](starlightpdf::ErrorCode::InvalidPassword), [`ErrorCode::Io`](starlightpdf::ErrorCode::Io), [`ErrorCode::LimitExceeded`](starlightpdf::ErrorCode::LimitExceeded), [`ErrorCode::Malformed`](starlightpdf::ErrorCode::Malformed), [`ErrorCode::NotSeekable`](starlightpdf::ErrorCode::NotSeekable), [`ErrorCode::Unsupported`](starlightpdf::ErrorCode::Unsupported).
fn open(bytes: Vec<u8>, strict: bool) -> Result<Document, PdfError> {
    let mut options = OpenOptions::default();
    options.strict = strict;
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(bytes);
    let limits = policy::limits();
    Document::open(
        &Source::from_bytes(&source)?,
        Some(&ResourcePolicy::new(&limits)?),
        &options,
    )
}

/// Saves the file of `data`'s programs with `SubsetFonts`, then renders the saved one, opening each strictly if
/// `strict`.
///
/// # Errors
///
/// [`ErrorCode::BudgetExceeded`](starlightpdf::ErrorCode::BudgetExceeded), [`ErrorCode::CapabilityMissing`](starlightpdf::ErrorCode::CapabilityMissing), [`ErrorCode::DocumentClosed`](starlightpdf::ErrorCode::DocumentClosed), [`ErrorCode::IncrementalRefused`](starlightpdf::ErrorCode::IncrementalRefused), [`ErrorCode::InvalidArgument`](starlightpdf::ErrorCode::InvalidArgument), [`ErrorCode::InvalidHeader`](starlightpdf::ErrorCode::InvalidHeader), [`ErrorCode::InvalidPassword`](starlightpdf::ErrorCode::InvalidPassword), [`ErrorCode::Io`](starlightpdf::ErrorCode::Io), [`ErrorCode::LimitExceeded`](starlightpdf::ErrorCode::LimitExceeded), [`ErrorCode::LossRefused`](starlightpdf::ErrorCode::LossRefused), [`ErrorCode::Malformed`](starlightpdf::ErrorCode::Malformed), [`ErrorCode::NotImplemented`](starlightpdf::ErrorCode::NotImplemented), [`ErrorCode::NotSeekable`](starlightpdf::ErrorCode::NotSeekable), [`ErrorCode::SignaturesWouldBreak`](starlightpdf::ErrorCode::SignaturesWouldBreak), [`ErrorCode::StaleHandle`](starlightpdf::ErrorCode::StaleHandle), [`ErrorCode::Unsupported`](starlightpdf::ErrorCode::Unsupported).
fn saved(data: &[u8], strict: bool) -> Result<(), PdfError> {
    let all = objects(data);
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut table = b"0000000000 65535 f \n".to_vec();
    for (object, number) in all.iter().zip(1_u32..) {
        table.extend_from_slice(format!("{:010} 00000 n \n", file.len()).as_bytes());
        file.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        file.extend_from_slice(object);
        file.extend_from_slice(b"\nendobj\n");
    }
    let size = all.len().saturating_add(1);
    let start = file.len();
    file.extend_from_slice(format!("xref\n0 {size}\n").as_bytes());
    file.extend(table);
    file.extend_from_slice(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").as_bytes(),
    );
    let mut options = SaveOptions::default();
    options.optimizations = vec![Optimization::SubsetFonts];
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(open(file, strict)?.save(&sink, None, &options)?);
    let mut rendering = RenderOptions::default();
    rendering.fit = Some(32);
    open(sink.take_bytes()?, strict)?
        .page(&PageOptions::default())?
        .render(
            &Sink::in_memory(&MemorySinkOptions::default())?,
            None,
            &rendering,
        )
        .map(drop)
}

/// A stream object of `data` with `entries` beside its Length.
fn stream(entries: &str, data: &[u8]) -> Vec<u8> {
    [
        format!("<< {entries} /Length {} >>\nstream\n", data.len()).as_bytes(),
        data,
        b"\nendstream",
    ]
    .concat()
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    drop(saved(data, false));
    if data.len().is_multiple_of(5) {
        drop(saved(data, true));
    }
});
