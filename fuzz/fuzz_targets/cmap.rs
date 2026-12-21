//! Shows text through arbitrary bytes as an embedded `CMap`, then as one supplied.

#![no_main]

extern crate alloc;

mod page;

use alloc::sync::Arc;

use starlightpdf::document::OpenOptions;
use starlightpdf::input::{BytesSourceOptions, Source};

use page::{render, rendered, stream};

/// Text of one- and two-byte codes.
const CONTENT: &[u8] = b"BT /F 20 Tf 5 30 Td <41424300018001FFFF0041> Tj ET";

/// An embedded TrueType program of one box.
const FONT: &[u8] = include_bytes!("../../tests/corpus/render/font-truetype.ttf");

/// The resources.
const RESOURCES: &str = "/Font << /F 5 0 R >>";

/// A Type 0 font of `encoding` and its objects, `data` the embedded `CMap`.
fn objects(encoding: &str, data: &[u8]) -> Vec<Vec<u8>> {
    vec![
        format!(
            "<< /Type /Font /Subtype /Type0 /BaseFont /SLTest /Encoding {encoding} /DescendantFonts [7 0 R] >>"
        )
        .into_bytes(),
        stream("/Type /CMap /CMapName /SL-H", data),
        b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /SLTest /FontDescriptor 8 0 R /CIDToGIDMap /Identity \
          /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> >>"
            .to_vec(),
        b"<< /Type /FontDescriptor /FontName /SLTest /Flags 4 /FontBBox [0 0 1000 1000] /ItalicAngle 0 \
          /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80 /FontFile2 9 0 R >>"
            .to_vec(),
        stream("", FONT),
    ]
}

libfuzzer_sys::fuzz_target!(|data: &[u8]| {
    drop(render(CONTENT, RESOURCES, objects("6 0 R", data)));
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(data.to_vec());
    if let Ok(supplied) = Source::from_bytes(&source) {
        let mut options = OpenOptions::default();
        options.cmap_names = vec![String::from("SL-H")];
        options.cmaps = vec![supplied];
        drop(rendered(
            CONTENT,
            RESOURCES,
            objects("/SL-H", data),
            &options,
        ));
    }
});
