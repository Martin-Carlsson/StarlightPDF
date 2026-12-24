//! Shows text in a composite and a simple font whose `ToUnicode` `CMap` is arbitrary bytes (ISO 32000-2:2020, 9.10.3).

#![no_main]

extern crate alloc;

mod page;

use page::{render, stream};

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    drop(render(
        b"BT /C 10 Tf 5 30 Td [<00410102> -500 <FFFF>] TJ /S 10 Tf (AB\\000\\377) Tj ET",
        "/Font << /C 5 0 R /S 6 0 R >>",
        vec![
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
        ],
    ));
});
