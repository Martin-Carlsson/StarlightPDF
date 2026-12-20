//! Marks the middle of pages for redaction, applies the marks and saves the document; the save must reopen with as
//! many pages. Input starting `%PDF-` is the whole file, opened with the empty password or `user`; an encrypted one
//! saved keeping its encryption must then show no more of `TOKEN` than saved decrypted. Any other input is page
//! content after `TOKEN` drawn inside the mark, which must then be gone from the saved file (ISO 32000-2:2020,
//! 12.5.6.23); its length picks the mark by `Rect` or `QuadPoints`, a second page of `KEPT` not asked for, or a
//! cancel, which must change nothing. A file of one length in five is also opened strictly.

#![no_main]

extern crate alloc;

mod file;
#[path = "../../core/tests/conformance/inflate.rs"]
mod inflate;
mod opened;
mod policy;
#[path = "../../core/tests/support/syntax.rs"]
mod syntax;

use file::{file, stream};
use inflate::inflate;
use opened::open;
use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind};
use starlightpdf::document::{Document, PageOptions, SaveOptions};
use starlightpdf::edit::ApplyRedactionsOptions;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::page::BoundaryOptions;
use starlightpdf::progress::Progress;
use starlightpdf::security::Cipher;
use starlightpdf::{ErrorCode, PdfError};

/// Most bytes one scan inflates in all, failed inflates included; past it, a stream stops after a symbol or stored block.
const INFLATED: usize = 1_usize << 22_u32;

/// What content mode draws under the mark of a page not asked for.
const KEPT: &[u8] = b"PUBLIC";

/// What content mode draws, only under the mark.
const TOKEN: &[u8] = b"SECRET";

/// Cancels once this many pages are done.
struct Cancel(u64);

impl Progress for Cancel {
    fn update(&self, done: u64, total: u64) -> bool {
        let _: u64 = total;
        done < self.0
    }
}

/// Marks every page of `document`, the built file, applies the marks and saves; `None` when an operation fails.
///
/// Marks by `QuadPoints` for `variant` 1, applies only to page `asked` for 2, and for 3 first tries a cancel before
/// any page is done, or after one if `asked` is 0.
///
/// # Panics
///
/// If the saved file holds `TOKEN`, lacks `KEPT` for `variant` 2 or does not reopen as [`reopened`] asks, or if a
/// cancel changed the document.
fn checked(document: &Document, variant: usize, asked: u32) -> Option<()> {
    let count = document.page_count().ok()?;
    for index in 0..count {
        mark(document, index, variant == 1).ok()?;
    }
    let mut options = ApplyRedactionsOptions::default();
    if variant == 2 {
        options.pages = Some(vec![asked]);
    }
    if variant == 3 {
        let before = save(document, Some(Cipher::Unencrypted)).ok()?;
        let error = document
            .apply_redactions(Some(&Cancel(u64::from(asked == 0))), &options)
            .err()?;
        if error.code() == ErrorCode::Cancelled {
            assert!(
                save(document, Some(Cipher::Unencrypted)).ok()? == before,
                "a cancelled redaction changed the document"
            );
        }
    }
    document.apply_redactions(None, &options).ok()?;
    let saved = save(document, Some(Cipher::Unencrypted)).ok()?;
    assert!(
        !holds(&saved, TOKEN),
        "text drawn only under a redaction mark is in the saved file"
    );
    assert!(
        variant != 2 || holds(&saved, KEPT),
        "a page not asked for was redacted"
    );
    drop(reopened(saved, "", count, false));
    Some(())
}

/// Where `needle` first occurs in `bytes` at or after `from`.
fn find(bytes: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    bytes
        .get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|at| at.saturating_add(from))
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

/// Whether `bytes` hold `token` raw, in a stream that inflates, in a string in such a stream or in a string outside
/// stream data (ISO 32000-2:2020, 7.3.4, 7.3.8).
fn holds(bytes: &[u8], token: &[u8]) -> bool {
    if find(bytes, token, 0).is_some() {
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
            && shows(&data, token)
        {
            return true;
        }
    }
    outside.extend_from_slice(bytes.get(kept..).unwrap_or_default());
    shows(&outside, token)
}

/// Marks the middle half of page `index` of `document` for redaction, by `QuadPoints` if `quads`.
///
/// # Errors
///
/// As [`Document::page`] and [`Page::add_annotation`](starlightpdf::page::Page::add_annotation).
fn mark(document: &Document, index: u32, quads: bool) -> Result<(), PdfError> {
    let mut at = PageOptions::default();
    at.index = index;
    let page = document.page(&at)?;
    let shown = page.boundary(&BoundaryOptions::default())?;
    let mut mark = AddAnnotationOptions::default();
    mark.kind = AnnotationKind::Redact;
    let (left, right) = (
        shown.width.mul_add(0.25_f64, 0.0_f64),
        shown.width.mul_add(0.75_f64, 0.0_f64),
    );
    let (low, high) = (
        shown.height.mul_add(0.25_f64, 0.0_f64),
        shown.height.mul_add(0.75_f64, 0.0_f64),
    );
    if quads {
        mark.quads = vec![left, high, right, high, left, low, right, low];
    } else {
        mark.x = left;
        mark.y = low;
        mark.width = shown.width.mul_add(0.5_f64, 0.0_f64);
        mark.height = shown.height.mul_add(0.5_f64, 0.0_f64);
    }
    drop(page.add_annotation(None, &mark)?);
    Ok(())
}

/// The value of the hex digit `byte`.
fn nibble(byte: u8) -> Option<u8> {
    u8::try_from(char::from(byte).to_digit(16)?).ok()
}

/// `file` opened, and for one length in five also opened strictly, each with the password that opens it.
fn opened(file: &[u8]) -> Vec<(Document, &'static str)> {
    let modes = if file.len().is_multiple_of(5) { 2 } else { 1 };
    [false, true]
        .into_iter()
        .take(modes)
        .filter_map(|strict| opened::opened(file, strict))
        .collect()
}

/// A file of one page per item of `contents`, each its content, with an embedded Type 3 font `F` of A to Z.
fn pages(contents: &[Vec<u8>]) -> Vec<u8> {
    let kids = (5_usize..)
        .step_by(2)
        .take(contents.len())
        .map(|number| format!("{number} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", contents.len()).into_bytes(),
        b"<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] \
          /FirstChar 65 /LastChar 90 /Widths [1000 1000 1000 1000 1000 1000 1000 1000 1000 1000 1000 1000 1000 \
          1000 1000 1000 1000 1000 1000 1000 1000 1000 1000 1000 1000 1000] /Encoding << /Differences [65 /g /g /g \
          /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g /g] >> /CharProcs << /g 4 0 R >> \
          /Resources << >> >>"
            .to_vec(),
        stream("", b"1000 0 0 0 1000 1000 d1 100 100 800 800 re f"),
    ];
    for (content, number) in contents.iter().zip((6_usize..).step_by(2)) {
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /F 3 0 R >> >> \
                 /Contents {number} 0 R >>"
            )
            .into_bytes(),
        );
        objects.push(stream("", content));
    }
    file(&objects)
}

/// `saved`, opened with `password`; `None` if it fails, past a limit of the policy unless `lenient`.
///
/// # Panics
///
/// If it does not have `count` pages, or fails otherwise unless `lenient`.
fn reopened(saved: Vec<u8>, password: &str, count: u32, lenient: bool) -> Option<Document> {
    match open(saved, false, password).and_then(|document| Ok((document.page_count()?, document))) {
        Ok((found, document)) => {
            assert!(
                found == count,
                "a file saved after redacting reopens with {found} pages, not {count}"
            );
            Some(document)
        }
        Err(error) => {
            assert!(
                lenient
                    || matches!(
                        error.code(),
                        ErrorCode::BudgetExceeded | ErrorCode::LimitExceeded
                    ),
                "a file saved after redacting does not reopen: {error}"
            );
            None
        }
    }
}

/// `document` saved to memory with `cipher`, `None` keeping its encryption.
///
/// # Errors
///
/// As [`Document::save`].
fn save(document: &Document, cipher: Option<Cipher>) -> Result<Vec<u8>, PdfError> {
    let mut options = SaveOptions::default();
    options.break_signatures = true;
    options.cipher = cipher;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(document.save(&sink, None, &options)?);
    sink.take_bytes()
}

/// Whether `syntax` or a string in it holds `token`.
fn shows(syntax: &[u8], token: &[u8]) -> bool {
    find(syntax, token, 0).is_some()
        || strings(syntax)
            .iter()
            .any(|string| find(string, token, 0).is_some())
}

/// The literal (escapes resolved) and hex strings in `bytes` (ISO 32000-2:2020, 7.3.4).
fn strings(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    let mut rest = bytes;
    while let Some((&first, tail)) = rest.split_first() {
        rest = match first {
            b'(' => {
                let (string, after) = syntax::literal(tail);
                found.push(string);
                after
            }
            b'<' if tail.first() == Some(&b'<') => tail.get(1..).unwrap_or_default(),
            b'<' => hex(tail, &mut found),
            _ => tail,
        };
    }
    found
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

/// Redacts the middle half of the first page of `document`, opened with `password`, and saves it decrypted.
///
/// If `document` is encrypted and that save lacks `TOKEN`, also saves keeping its encryption and decrypts that save.
/// `None` when an operation fails.
///
/// # Panics
///
/// If a save reopens with another page count, or the decrypted one holds `TOKEN` and the other does not.
fn whole(document: &Document, password: &str) -> Option<()> {
    let count = document.page_count().ok()?;
    mark(document, 0, false).ok()?;
    document
        .apply_redactions(None, &ApplyRedactionsOptions::default())
        .ok()?;
    let saved = save(document, Some(Cipher::Unencrypted)).ok()?;
    let compared =
        document.encryption().ok()?.cipher != Cipher::Unencrypted && !holds(&saved, TOKEN);
    // A catalog numbered 0 saves as `/Root null`.
    drop(reopened(saved, "", count, true));
    if compared {
        let kept = reopened(save(document, None).ok()?, password, count, true)?;
        assert!(
            !holds(&save(&kept, Some(Cipher::Unencrypted)).ok()?, TOKEN),
            "a save keeping the encryption holds text a decrypted save removed"
        );
    }
    Some(())
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    if data.starts_with(b"%PDF-") {
        for (document, password) in opened(data) {
            let _: Option<()> = whole(&document, password);
        }
        return;
    }
    // Redaction re-encodes an inline image the mark meets in part, whose kept samples may then decode to the token.
    if holds(data, TOKEN)
        || find(&unescaped(data), TOKEN, 0).is_some()
        || find(data, b"BI", 0).is_some()
    {
        return;
    }
    let variant = data.len() & 3;
    let asked = u32::from(data.len() & 4 != 0);
    let drawn =
        |token: &[u8]| [b"q BT /F 5 Tf 35 45 Td (".as_slice(), token, b") Tj ET Q\n"].concat();
    let secret = [drawn(TOKEN), data.to_vec()].concat();
    let contents = match (variant, asked) {
        (2, 0) => vec![secret, drawn(KEPT)],
        (2, _) => vec![drawn(KEPT), secret],
        _ => vec![secret],
    };
    for (document, _) in opened(&pages(&contents)) {
        let _: Option<()> = checked(&document, variant, asked);
    }
});
