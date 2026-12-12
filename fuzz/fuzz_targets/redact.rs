//! Marks the middle of the first page for redaction, applies the marks and saves the document. Input starting
//! `%PDF-` is the whole file; any other is page content after a token drawn inside the mark, which must then be
//! gone from the saved file (ISO 32000-2:2020, 12.5.6.23). A file of one length in five is also opened strictly.

#![no_main]

extern crate alloc;

mod file;
#[path = "../../core/tests/conformance/inflate.rs"]
mod inflate;

use alloc::sync::Arc;

use file::{file, stream};
use inflate::inflate;
use starlightpdf::PdfError;
use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind};
use starlightpdf::document::{Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::edit::ApplyRedactionsOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::page::BoundaryOptions;
use starlightpdf::security::Cipher;

/// What content mode draws, only under the mark.
const TOKEN: &[u8] = b"SECRET";

/// Most bytes one scan inflates in all, failed inflates included; past it, a stream stops after a symbol or stored block.
const INFLATED: usize = 1_usize << 22_u32;

/// Opens `bytes`, strictly if `strict`.
fn open(bytes: Vec<u8>, strict: bool) -> Result<Document, PdfError> {
    let mut options = OpenOptions::default();
    options.strict = strict;
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(bytes);
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(1_u64 << 20_u32);
    limits.object_limit = Some(1_u64 << 16_u32);
    Document::open(
        &Source::from_bytes(&source)?,
        Some(&ResourcePolicy::new(&limits)?),
        &options,
    )
}

/// `file` opened, and for one length in five also opened strictly, redacted and saved; the files saved.
fn redacted(file: &[u8]) -> Vec<Vec<u8>> {
    let modes = if file.len().is_multiple_of(5) { 2 } else { 1 };
    [false, true]
        .into_iter()
        .take(modes)
        .filter_map(|strict| {
            open(file.to_vec(), strict)
                .and_then(|document| redact(&document))
                .ok()
        })
        .collect()
}

/// Marks the middle half of the first page, applies every mark and saves decrypted to memory.
fn redact(document: &Document) -> Result<Vec<u8>, PdfError> {
    let page = document.page(&PageOptions::default())?;
    let shown = page.boundary(&BoundaryOptions::default())?;
    let mut mark = AddAnnotationOptions::default();
    mark.kind = AnnotationKind::Redact;
    mark.x = shown.width.mul_add(0.25_f64, 0.0_f64);
    mark.y = shown.height.mul_add(0.25_f64, 0.0_f64);
    mark.width = shown.width.mul_add(0.5_f64, 0.0_f64);
    mark.height = shown.height.mul_add(0.5_f64, 0.0_f64);
    drop(page.add_annotation(None, &mark)?);
    document.apply_redactions(None, &ApplyRedactionsOptions::default())?;
    let mut options = SaveOptions::default();
    options.break_signatures = true;
    options.cipher = Some(Cipher::Unencrypted);
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(document.save(&sink, None, &options)?);
    sink.take_bytes()
}

/// A one-page file whose content draws `TOKEN` in an embedded Type 3 font inside the mark, then `content`.
fn page(content: &[u8]) -> Vec<u8> {
    file(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /F 5 0 R >> >> \
          /Contents 4 0 R >>"
            .to_vec(),
        stream(
            "",
            &[
                b"q BT /F 5 Tf 35 45 Td (".as_slice(),
                TOKEN,
                b") Tj ET Q\n",
                content,
            ]
            .concat(),
        ),
        b"<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] \
          /FirstChar 65 /LastChar 90 /Widths [1000 1000 1000 1000 1000 1000 1000 1000 1000 1000 1000 1000 1000 \
          1000 1000 1000 1000 1000 1000 1000 1000 1000 1000 1000 1000 1000] /Encoding << /Differences [65 /g /g /g \
          /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g] >> /CharProcs << /g 6 0 R >> \
          /Resources << >> >>"
            .to_vec(),
        stream("", b"1000 0 0 0 1000 1000 d1 100 100 800 800 re f"),
    ])
}

/// The literal (escapes resolved) and hex strings in `bytes` (ISO 32000-2:2020, 7.3.4).
fn strings(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    let mut rest = bytes;
    while let Some((&first, tail)) = rest.split_first() {
        rest = match first {
            b'(' => literal(tail, &mut found),
            b'<' if tail.first() == Some(&b'<') => tail.get(1..).unwrap_or_default(),
            b'<' => hex(tail, &mut found),
            _ => tail,
        };
    }
    found
}

/// Pushes the literal string whose `(` precedes `rest` to `found` and returns what follows it.
fn literal<'data>(mut rest: &'data [u8], found: &mut Vec<Vec<u8>>) -> &'data [u8] {
    let mut string = Vec::new();
    let mut depth = 0_usize;
    while let Some((&byte, tail)) = rest.split_first() {
        rest = tail;
        match byte {
            b')' if depth == 0 => break,
            b'\\' => rest = escaped(rest, &mut string),
            b'(' => depth = depth.saturating_add(1),
            b')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if byte != b'\\' {
            string.push(byte);
        }
    }
    found.push(string);
    rest
}

/// Pushes the hex string whose `<` precedes `rest` to `found` and returns what follows it.
fn hex<'data>(mut rest: &'data [u8], found: &mut Vec<Vec<u8>>) -> &'data [u8] {
    let mut digits = Vec::new();
    while let Some((&byte, tail)) = rest.split_first() {
        match char::from(byte).to_digit(16) {
            Some(digit) => digits.push(u8::try_from(digit).unwrap_or_default()),
            None if byte.is_ascii_whitespace() => {}
            None => break,
        }
        rest = tail;
    }
    found.push(
        digits
            .chunks(2)
            .map(|pair| {
                pair.first().copied().unwrap_or_default().wrapping_shl(4)
                    | pair.get(1).copied().unwrap_or_default()
            })
            .collect(),
    );
    rest
}

/// Pushes to `string` what the escape at the start of `rest` stands for and returns what follows it.
fn escaped<'data>(rest: &'data [u8], string: &mut Vec<u8>) -> &'data [u8] {
    let Some((&byte, after)) = rest.split_first() else {
        return rest;
    };
    let octal = rest
        .iter()
        .take(3)
        .take_while(|digit| matches!(digit, b'0'..=b'7'))
        .count();
    if octal > 0 {
        let (digits, tail) = rest.split_at(octal);
        string.push(
            digits
                .iter()
                .fold(0_u8, |sum, &digit| sum.wrapping_shl(3) | (digit & 7)),
        );
        return tail;
    }
    match byte {
        b'n' => string.push(b'\n'),
        b'r' => string.push(b'\r'),
        b't' => string.push(b'\t'),
        b'b' => string.push(8),
        b'f' => string.push(12),
        b'\r' => return after.strip_prefix(b"\n").unwrap_or(after),
        b'\n' => {}
        other => string.push(other),
    }
    after
}

/// Where `needle` first occurs in `bytes` at or after `from`.
fn find(bytes: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    bytes
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|at| at.saturating_add(from))
}

/// Whether `syntax` or a string in it holds `TOKEN`.
fn shows(syntax: &[u8]) -> bool {
    find(syntax, TOKEN, 0).is_some()
        || strings(syntax)
            .iter()
            .any(|string| find(string, TOKEN, 0).is_some())
}

/// Whether `bytes` hold `TOKEN` raw, in a stream that inflates, in a string in such a stream or in a string outside
/// stream data (ISO 32000-2:2020, 7.3.4, 7.3.8).
fn holds(bytes: &[u8]) -> bool {
    if find(bytes, TOKEN, 0).is_some() {
        return true;
    }
    let mut outside = Vec::new();
    let mut budget = INFLATED;
    let (mut kept, mut from) = (0_usize, 0_usize);
    while let Some(at) = find(bytes, b"stream", from) {
        from = at.saturating_add(6);
        if !bytes
            .get(..at)
            .unwrap_or_default()
            .trim_ascii_end()
            .ends_with(b">>")
        {
            continue;
        }
        let start = match bytes.get(from..from.saturating_add(2)) {
            Some(b"\r\n") => from.saturating_add(2),
            Some(&[b'\n', ..]) => from.saturating_add(1),
            Some(_) | None => continue,
        };
        let Some(end) = find(bytes, b"endstream", start) else {
            break;
        };
        from = end.saturating_add(9);
        outside.extend_from_slice(bytes.get(kept..start).unwrap_or_default());
        kept = end;
        // What follows the zlib stream, such as an end of line, is not read.
        if let Ok((data, _after)) = inflate(bytes.get(start..end).unwrap_or_default(), &mut budget)
            && shows(&data)
        {
            return true;
        }
    }
    outside.extend_from_slice(bytes.get(kept..).unwrap_or_default());
    shows(&outside)
}

/// The value of the hex digit `byte`.
fn nibble(byte: u8) -> Option<u8> {
    u8::try_from(char::from(byte).to_digit(16)?).ok()
}

/// `bytes` with each `#` and two hex digits, a name's escape, as the byte they stand for (ISO 32000-2:2020, 7.3.5).
fn unescaped(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some((&byte, tail)) = rest.split_first() {
        let pair = if byte == b'#' {
            tail.first_chunk::<2>()
        } else {
            None
        };
        let code = pair
            .and_then(|&[first, second]| Some(nibble(first)?.wrapping_shl(4) | nibble(second)?));
        out.push(code.unwrap_or(byte));
        rest = if code.is_some() {
            tail.get(2..).unwrap_or_default()
        } else {
            tail
        };
    }
    out
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    if data.starts_with(b"%PDF-") {
        drop(redacted(data));
        return;
    }
    // Redaction re-encodes an inline image the mark meets in part, whose kept samples may then decode to the token.
    if holds(data) || find(&unescaped(data), TOKEN, 0).is_some() || find(data, b"BI", 0).is_some() {
        return;
    }
    for saved in redacted(&page(data)) {
        assert!(
            !holds(&saved),
            "text drawn only under a redaction mark is in the saved file"
        );
    }
});
