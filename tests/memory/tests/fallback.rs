//! Work of finding glyphs in the bundled faces for fonts not embedded.

use core::error::Error;
use core::fmt::{self, Write as _};

use starlightpdf_memory::pdf::{self, stream};
use starlightpdf_memory::render_work;

/// A font searches the bundled faces in turn for each glyph its stand-in face lacks, until it has found them all, and
/// pays for each face it searches, though that face was read for an earlier font.
///
/// A second font costs more where its stand-in, the sans serif face, lacks a name: least for `ring`, which that face
/// holds; more for `beta`, which only the Symbol face holds, after the sans serif, serif and fixed-pitch faces; most
/// for `a100`, which only the Dingbats face holds, after Symbol.
///
/// # Errors
///
/// If a render fails or the work does not grow with the faces searched.
#[test]
fn each_face_searched_costs_work() -> Result<(), Box<dyn Error>> {
    let added = |name| -> Result<u64, Box<dyn Error>> {
        Ok(render_work(fonts(name, 2)?)?.saturating_sub(render_work(fonts(name, 1)?)?))
    };
    let (held, symbol, dingbats) = (added("ring")?, added("beta")?, added("a100")?);
    if held >= symbol || symbol >= dingbats {
        return Err(format!("a second font: {held}, {symbol} and {dingbats} units").into());
    }
    Ok(())
}

/// A page of `count` fonts not embedded, sans serif by their `Flags`, each with `Widths` and its own object, whose
/// codes 65 and 66 are named `name` and `B`, each showing its `B` (ISO 32000-2:2020, 9.6.5, 9.8).
///
/// # Errors
///
/// Never in practice: writing to a `String`.
fn fonts(name: &str, count: usize) -> Result<Vec<u8>, fmt::Error> {
    let (mut content, mut resources) = (String::new(), String::new());
    let font = format!(
        "<< /Type /Font /Subtype /Type1 /BaseFont /SLSans /FirstChar 66 /LastChar 66 /Widths [600] \
         /Encoding << /Differences [65 /{name} /B] >> /FontDescriptor 5 0 R >>"
    );
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
    ];
    let mut fonts = Vec::new();
    for at in 0..count {
        writeln!(content, "BT /F{at} 10 Tf 10 10 Td (B) Tj ET")?;
        write!(resources, "/F{at} {} 0 R ", at.saturating_add(6))?;
        fonts.push(font.clone().into_bytes());
    }
    objects.extend([
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Resources << /Font << {resources}>> >> \
             /Contents 4 0 R >>"
        )
        .into_bytes(),
        stream("", content.as_bytes()),
        b"<< /Type /FontDescriptor /FontName /SLSans /Flags 32 /FontBBox [0 0 1000 1000] /ItalicAngle 0 \
          /Ascent 800 /Descent 0 /CapHeight 800 /StemV 80 >>"
            .to_vec(),
    ]);
    objects.extend(fonts);
    Ok(pdf::file("1.7", " \n", &objects))
}
