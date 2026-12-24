//! Shows text in arbitrary bytes as a TrueType program, of a nonsymbolic font and of a symbolic one without `Encoding`.

#![no_main]

extern crate alloc;

mod page;

use page::{render, stream};

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    drop(render(
        b"1 0 0 rg 0 0 1 RG BT /F 20 Tf 5 60 Td (AB C ab01\\001\\060\\341) Tj 5 Tr 0 -30 Td (A) Tj \
          0 Tr /G 20 Tf 0 -25 Td (AB\\341) Tj ET",
        "/Font << /F 5 0 R /G 8 0 R >>",
        vec![
            b"<< /Type /Font /Subtype /TrueType /BaseFont /SLTest /FirstChar 65 /LastChar 66 /Widths [500 500] /Encoding /WinAnsiEncoding \
              /FontDescriptor 6 0 R >>"
                .to_vec(),
            b"<< /Type /FontDescriptor /FontName /SLTest /Flags 32 /FontBBox [0 0 1000 1000] /ItalicAngle 0 \
              /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80 /FontFile2 7 0 R >>"
                .to_vec(),
            stream("", data),
            b"<< /Type /Font /Subtype /TrueType /BaseFont /SLTest /FirstChar 65 /LastChar 66 /Widths [500 500] \
              /FontDescriptor 9 0 R >>"
                .to_vec(),
            b"<< /Type /FontDescriptor /FontName /SLTest /Flags 4 /FontBBox [0 0 1000 1000] /ItalicAngle 0 \
              /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80 /FontFile2 7 0 R >>"
                .to_vec(),
        ],
    ));
});
