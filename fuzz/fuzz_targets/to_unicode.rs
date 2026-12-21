//! Lists the characters of text in a composite and a simple font whose `ToUnicode` `CMap` is arbitrary bytes
//! (ISO 32000-2:2020, 9.10.3). A file of one length in five is also opened strictly.

#![no_main]

extern crate alloc;

mod file;
mod policy;

use alloc::sync::Arc;

use file::{file, stream};
use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::extract::{BlockUnit, BlocksOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::limits::ResourcePolicy;

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    let file = file(&[
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << /C 5 0 R /S 6 0 R >> >> \
          /Contents 4 0 R >>"
            .to_vec(),
        stream(
            "",
            b"BT /C 10 Tf 5 30 Td [<00410102> -500 <FFFF>] TJ /S 10 Tf (AB\\000\\377) Tj ET",
        ),
        b"<< /Type /Font /Subtype /Type0 /BaseFont /SLTest /Encoding /Identity-H /DescendantFonts [8 0 R] \
          /ToUnicode 7 0 R >>"
            .to_vec(),
        format!(
            "<< /Type /Font /Subtype /Type1 /BaseFont /SLTest /FirstChar 0 /LastChar 255 /Widths [{}] \
             /FontDescriptor 9 0 R /ToUnicode 7 0 R >>",
            ["500"; 256].join(" ")
        )
        .into_bytes(),
        stream("", data),
        b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /SLTest /FontDescriptor 9 0 R \
          /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> >>"
            .to_vec(),
        b"<< /Type /FontDescriptor /FontName /SLTest /Flags 32 /FontBBox [0 -200 1000 800] /ItalicAngle 0 \
          /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 >>"
            .to_vec(),
    ]);
    let modes = if file.len().is_multiple_of(5) { 2 } else { 1 };
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    let limits = policy::limits();
    let mut options = BlocksOptions::default();
    options.unit = BlockUnit::Character;
    for strict in [false, true].into_iter().take(modes) {
        let mut opening = OpenOptions::default();
        opening.strict = strict;
        let Ok(document) = Source::from_bytes(&source)
            .and_then(|made| Document::open(&made, Some(&ResourcePolicy::new(&limits)?), &opening))
        else {
            continue;
        };
        if let Ok(blocks) = document
            .page(&PageOptions::default())
            .and_then(|page| page.blocks(&options))
        {
            while let Ok(Some(_block)) = blocks.next() {}
        }
    }
});
