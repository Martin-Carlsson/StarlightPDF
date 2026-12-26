//! Edits the text in a box of the first page and saves by rewrite and incrementally. The input's first line is the
//! box's x, y, width and height, then any of `font=`, `font_size=`, `color=` and `fallback=`, a comma list, separated
//! by spaces; its second `=` and the text, `\n` breaking a line, else the text is unset. The rest is the whole file if
//! it starts `%PDF-`, opened with the empty password or `user`, else the content of a page, a form feed starting its
//! next stream. The document has the font `SLFox-Regular` added where an option names it. A failed edit must change
//! nothing; after another, each save must read strictly unless the unedited file's does not.

#![no_main]

extern crate alloc;

mod file;
mod opened;
mod policy;

use alloc::sync::Arc;

use file::{file, stream};
use opened::{open, opened};
use starlightpdf::document::{Document, PageOptions, SaveMode, SaveOptions};
use starlightpdf::drawing::EditTextOptions;
use starlightpdf::extract::{BlockUnit, BlocksOptions};
use starlightpdf::fonts::AddFontOptions;
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;
use starlightpdf::security::Cipher;
use starlightpdf::{ErrorCode, PdfError};

/// The font added, also the Type 0 font's program.
const FONT: &[u8] = include_bytes!("../../tests/corpus/edit/fox.ttf");

/// The characters of glyphs 1 on of [`FONT`].
const GLYPHS: &str = "ij frcesbhknopquxTwm";

/// The ways the document is saved.
const MODES: [SaveMode; 2] = [SaveMode::Rewrite, SaveMode::Incremental];

/// The PostScript name of [`FONT`].
const NAME: &str = "SLFox-Regular";

/// Adds [`FONT`] to `document`.
///
/// # Errors
///
/// As [`Source::from_bytes`] and [`Document::add_font`].
fn add(document: &Document) -> Result<(), PdfError> {
    let mut bytes = BytesSourceOptions::default();
    bytes.bytes = Arc::new(FONT.to_vec());
    drop(document.add_font(&Source::from_bytes(&bytes)?, &AddFontOptions::default())?);
    Ok(())
}

/// `data` up to its first line feed, as text, and what follows it.
fn line(data: &[u8]) -> (String, &[u8]) {
    let mut parts = data.splitn(2, |&byte| byte == b'\n');
    let first = String::from_utf8_lossy(parts.next().unwrap_or_default()).into_owned();
    (first, parts.next().unwrap_or_default())
}

/// The options of `header`, the box then the others, and of the line `text`.
fn options(header: &str, text: &str) -> EditTextOptions {
    let mut options = EditTextOptions::default();
    let mut words = header.split(' ');
    for side in [
        &mut options.x,
        &mut options.y,
        &mut options.width,
        &mut options.height,
    ] {
        *side = words
            .next()
            .and_then(|word| word.parse().ok())
            .unwrap_or_default();
    }
    for (key, value) in words.filter_map(|word| word.split_once('=')) {
        match key {
            "color" => options.color = Some(String::from(value)),
            "fallback" => options.fallback = value.split(',').map(String::from).collect(),
            "font" => options.font = Some(String::from(value)),
            "font_size" => options.font_size = value.parse().ok(),
            _ => {}
        }
    }
    options.text = text.strip_prefix('=').map(|line| line.replace("\\n", "\n"));
    options
}

/// A file of one page, 200 by 200, of `content`, a stream between form feeds.
///
/// Its fonts are `F`, Helvetica; `G`, Type 0, each two-byte code a glyph of [`FONT`]; and `H`, Type 3, of A to C. Its
/// form `X` shows two lines from its origin; `L` is a layer.
fn page(content: &[u8]) -> Vec<u8> {
    let codes = GLYPHS
        .chars()
        .zip(1_u32..)
        .map(|(character, glyph)| format!("<{glyph:04X}> <{:04X}>", u32::from(character)))
        .collect::<Vec<_>>()
        .join("\n");
    let to_unicode = format!(
        "begincmap 1 begincodespacerange <0000> <FFFF> endcodespacerange\n{} beginbfchar\n{codes}\nendbfchar endcmap",
        GLYPHS.len()
    );
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [11 0 R] /D << >> >> >>".to_vec(),
        b"<< /Type /Pages /Kids [12 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec(),
        b"<< /Type /Font /Subtype /Type0 /BaseFont /ABCDEF+SLFox-Regular /Encoding /Identity-H \
          /DescendantFonts [5 0 R] /ToUnicode 8 0 R >>"
            .to_vec(),
        b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /ABCDEF+SLFox-Regular /CIDToGIDMap /Identity /CIDSystemInfo \
          << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor 6 0 R /DW 500 \
          /W [1 [200 200 300 300 300 400 400 400] 18 [600 700 800]] >>"
            .to_vec(),
        b"<< /Type /FontDescriptor /FontName /ABCDEF+SLFox-Regular /Flags 4 /FontBBox [0 0 700 700] /ItalicAngle 0 \
          /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 /FontFile2 7 0 R >>"
            .to_vec(),
        stream(&format!("/Length1 {}", FONT.len()), FONT),
        stream("", to_unicode.as_bytes()),
        b"<< /Type /Font /Subtype /Type3 /FontBBox [0 0 1000 1000] /FontMatrix [0.001 0 0 0.001 0 0] /FirstChar 65 \
          /LastChar 67 /Widths [1000 500 1000] /Encoding << /Differences [65 /A /B /C] >> /CharProcs << /A 10 0 R \
          /B 10 0 R /C 10 0 R >> /Resources << >> >>"
            .to_vec(),
        stream("", b"1000 0 0 0 1000 1000 d1 100 100 800 800 re f"),
        b"<< /Type /OCG /Name (Layer) >>".to_vec(),
    ];
    let form = 13_usize;
    let streams: Vec<Vec<u8>> = content
        .splitn(4, |&byte| byte == b'\x0c')
        .map(|part| stream("", part))
        .collect();
    let contents = (form.saturating_add(1)..)
        .take(streams.len())
        .map(|number| format!("{number} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    objects.push(
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << /Font << /F 3 0 R /G 4 0 R /H 9 0 R \
             >> /XObject << /X {form} 0 R >> /Properties << /L 11 0 R >> >> /Contents [{contents}] >>"
        )
        .into_bytes(),
    );
    objects.push(stream(
        "/Type /XObject /Subtype /Form /BBox [0 -20 100 20] /Resources << /Font << /F 3 0 R >> >>",
        b"BT /F 10 Tf 12 TL (The quick) Tj T* (brown fox) Tj ET",
    ));
    objects.extend(streams);
    file(&objects)
}

/// Reads the first page's paragraphs of the file `bytes`, opened strictly with `password`, and renders it.
///
/// # Errors
///
/// As [`open`], [`Document::page`] and [`Page::blocks`](starlightpdf::page::Page::blocks).
fn read(bytes: Vec<u8>, password: &str) -> Result<(), PdfError> {
    let document = open(bytes, true, password)?;
    let page = document.page(&PageOptions::default())?;
    let mut options = BlocksOptions::default();
    options.unit = BlockUnit::Paragraph;
    let blocks = page.blocks(&options)?;
    while blocks.next()?.is_some() {}
    let mut rendering = RenderOptions::default();
    rendering.fit = Some(32);
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(page.render(&sink, None, &rendering));
    Ok(())
}

/// `document` saved to memory by `mode`, a rewrite decrypted.
///
/// # Errors
///
/// As [`Document::save`].
fn save(document: &Document, mode: SaveMode) -> Result<Vec<u8>, PdfError> {
    let mut options = SaveOptions::default();
    options.break_signatures = true;
    options.cipher = (mode == SaveMode::Rewrite).then_some(Cipher::Unencrypted);
    options.mode = mode;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(document.save(&sink, None, &options)?);
    sink.take_bytes()
}

/// Whether `document` has changes, and its saves; no incremental one of an encrypted source, whose changes AES
/// encrypts differently each time.
fn state(document: &Document) -> (Option<bool>, Vec<Option<Vec<u8>>>) {
    let plain = document
        .encryption()
        .is_ok_and(|found| found.cipher == Cipher::Unencrypted);
    let saves = MODES
        .into_iter()
        .filter(|&mode| plain || mode == SaveMode::Rewrite)
        .map(|mode| save(document, mode).ok())
        .collect();
    (document.has_changes().ok(), saves)
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let (header, rest) = line(data);
    let (text, content) = line(rest);
    let options = options(&header, &text);
    let built = if content.starts_with(b"%PDF-") {
        content.to_vec()
    } else {
        page(content)
    };
    let Some((document, password)) = opened(&built, false) else {
        return;
    };
    let mut named = options.font.iter().chain(&options.fallback);
    if named.any(|name| name == NAME) && add(&document).is_err() {
        return;
    }
    let Ok(page) = document.page(&PageOptions::default()) else {
        return;
    };
    // A save may find damage, which the next then leaves out.
    drop(save(&document, SaveMode::Rewrite));
    let before = state(&document);
    if let Err(error) = page.edit_text(&options) {
        assert!(
            state(&document) == before,
            "a failed edit changed the document: {error}"
        );
        return;
    }
    for mode in MODES {
        let own = if mode == SaveMode::Rewrite {
            ""
        } else {
            password
        };
        let Ok(bytes) = save(&document, mode) else {
            continue;
        };
        if let Err(error) = read(bytes, own)
            && error.code() == ErrorCode::Malformed
        {
            let unedited = opened(&built, false).is_some_and(|(source, _)| {
                save(&source, mode).is_ok_and(|kept| read(kept, own).is_ok())
            });
            assert!(
                !unedited,
                "a file saved after an edit is malformed by {mode:?}: {error}"
            );
        }
    }
});
