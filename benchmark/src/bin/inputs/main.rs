//! Writes every case's input into the directory given, always the same bytes, with nothing of the library.

mod image;
mod random;
mod zlib;

use std::env;
use std::fs;
use std::path::PathBuf;

use benchmark::Made;
use starlightpdf as _;

use crate::random::Random;

/// The entries of a compressed stream.
const FLATE: &str = "/Filter /FlateDecode";

/// The operands of a random color.
fn color(random: &mut Random) -> String {
    let mut part = || random.below(10);
    format!("0.{} 0.{} 0.{}", part(), part(), part())
}

/// A PDF 1.7 file of `objects`, numbered from 1, the first the catalog (ISO 32000-2:2020, 7.5).
fn file(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut entries = Vec::new();
    for (number, object) in (1_usize..).zip(objects) {
        entries.push(format!("{:010} 00000 n \n", file.len()));
        file.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        file.extend_from_slice(object);
        file.extend_from_slice(b"\nendobj\n");
    }
    let (table, size) = (file.len(), objects.len().saturating_add(1));
    file.extend_from_slice(
        format!(
            "xref\n0 {size}\n0000000000 65535 f \n{}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n",
            entries.concat()
        )
        .as_bytes(),
    );
    file
}

/// 100 fills of the page.
fn fills() -> String {
    let mut random = Random::new();
    let fill = |_: u32| format!("{} rg 0 0 612 792 re f\n", color(&mut random));
    (0..100).map(fill).collect::<Vec<_>>().concat()
}

/// `count` groups of 9 operators, each a path not painted.
fn groups(count: u32) -> String {
    let mut random = Random::new();
    let mut content = String::new();
    for _ in 0..count {
        for (points, operator) in [
            (1_u32, "m\n"),
            (1, "l\n"),
            (3, "c\n"),
            (1, "l\n"),
            (2, "v\n"),
            (1, "l\n"),
            (2, "y\n"),
        ] {
            for _ in 0..points {
                for limit in [612, 792] {
                    content.push_str(&random.below(limit).to_string());
                    content.push(' ');
                }
            }
            content.push_str(operator);
        }
        content.push_str("h\nn\n");
    }
    content
}

/// `count` lines of 14 words of 2 to 8 letters.
fn lines(random: &mut Random, count: u32) -> String {
    let mut content = String::from("BT /R 10 Tf 12 TL 36 770 Td\n");
    for _ in 0..count {
        content.push('(');
        for place in 0_u32..14 {
            if place > 0 {
                content.push(' ');
            }
            for _ in 0..random.below(7).saturating_add(2) {
                content.extend(('a'..='z').nth(usize::try_from(random.below(26)).unwrap_or(0)));
            }
        }
        content.push_str(") Tj T*\n");
    }
    content.push_str("ET");
    content
}

/// Writes the files.
///
/// # Errors
///
/// Without an argument, or if a file cannot be written.
fn main() -> Made<()> {
    let directory = PathBuf::from(env::args_os().nth(1).ok_or("usage: inputs <directory>")?);
    fs::create_dir_all(&directory)?;
    let write = |case: &str, bytes: &[u8]| fs::write(directory.join(format!("{case}.pdf")), bytes);

    let mut random = Random::new();
    for (case, content) in [
        ("content", groups(50_000)),
        ("fills", fills()),
        ("shapes", shapes()),
        ("strokes", strokes()),
        ("text-render", lines(&mut random, 62)),
    ] {
        write(case, &written(&[stream("", content.as_bytes())]))?;
    }
    let mut pages = Vec::new();
    for _ in 0_u32..200 {
        pages.push(stream("", lines(&mut random, 40).as_bytes()));
    }
    write("text", &written(&pages))?;
    let packed = zlib::compress(groups(210_000).as_bytes()).ok_or("inflate")?;
    write("inflate", &written(&[stream(FLATE, &packed)]))?;
    write("pages", &tree())?;

    let rgb = image::rgb().ok_or("the image")?;
    let stored = pictured("", &rgb);
    write("save", &stored)?;
    write("image-stored", &stored)?;
    let flate = zlib::compress(&rgb).ok_or("image-flate")?;
    write("image-flate", &pictured(FLATE, &flate))?;
    let paeth = zlib::compress(&image::paeth(&rgb)).ok_or("image-paeth")?;
    let predicted = format!("{FLATE} /DecodeParms << /Predictor 15 /Colors 3 /Columns 2000 >>");
    write("image-paeth", &pictured(&predicted, &paeth))?;
    Ok(())
}

/// A file with a page of each of `contents`, all with `resource` as the `kind` named `R`.
fn paged(kind: &str, resource: &[u8], contents: &[Vec<u8>]) -> Vec<u8> {
    let pages = || (4_usize..).step_by(2).zip(contents);
    let kids: Vec<_> = pages()
        .map(|(number, _)| format!("{number} 0 R "))
        .collect();
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        format!(
            "<< /Type /Pages /Count {} /MediaBox [0 0 612 792] /Resources << /{kind} << /R 3 0 R >> >> /Kids [{}] >>",
            contents.len(),
            kids.concat()
        )
        .into_bytes(),
        resource.to_vec(),
    ];
    for (number, content) in pages() {
        let held = number.saturating_add(1);
        objects.push(format!("<< /Type /Page /Parent 2 0 R /Contents {held} 0 R >>").into_bytes());
        objects.push(content.clone());
    }
    file(&objects)
}

/// A file of one page covered by the image of `data`, with `entries` for its filter.
fn pictured(entries: &str, data: &[u8]) -> Vec<u8> {
    let image = format!(
        "/Type /XObject /Subtype /Image /Width 2000 /Height 2600 /ColorSpace /DeviceRGB /BitsPerComponent 8 {entries}"
    );
    let content = stream("", b"612 0 0 792 0 0 cm /R Do");
    paged("XObject", &stream(&image, data), &[content])
}

/// 5,000 filled ellipses of 40 x 30 points, in tenths of a point.
fn shapes() -> String {
    let mut random = Random::new();
    let mut parts = vec![String::from("0.1 0 0 0.1 0 0 cm\n")];
    for _ in 0_u32..5000 {
        let shade = color(&mut random);
        let (left, low) = (random.below(5720), random.below(7620));
        let at = |across: u32, up: u32| {
            format!(
                "{} {} ",
                left.saturating_add(across),
                low.saturating_add(up)
            )
        };
        parts.extend([
            shade,
            String::from(" rg "),
            at(400, 150),
            String::from("m\n"),
        ]);
        for (one, two, end) in [
            (at(400, 233), at(310, 300), at(200, 300)),
            (at(90, 300), at(0, 233), at(0, 150)),
            (at(0, 67), at(90, 0), at(200, 0)),
            (at(310, 0), at(400, 67), at(400, 150)),
        ] {
            parts.extend([one, two, end, String::from("c\n")]);
        }
        parts.push(String::from("f\n"));
    }
    parts.concat()
}

/// A stream object of `data` with `entries` beside its length.
fn stream(entries: &str, data: &[u8]) -> Vec<u8> {
    [
        format!("<< {entries} /Length {} >>\nstream\n", data.len()).as_bytes(),
        data,
        b"\nendstream",
    ]
    .concat()
}

/// 5,000 strokes, 0.5 points wide, of two lines each.
fn strokes() -> String {
    let mut random = Random::new();
    let mut parts = vec![String::from("0.5 w\n")];
    for _ in 0_u32..5000 {
        let shade = color(&mut random);
        let (left, low) = (random.below(512), random.below(692));
        let mut point = || {
            format!(
                "{} {}",
                left.saturating_add(random.below(100)),
                low.saturating_add(random.below(100))
            )
        };
        parts.push(format!(
            "{shade} RG {} m {} l {} l S\n",
            point(),
            point(),
            point()
        ));
    }
    parts.concat()
}

/// A file of 4,000 pages, 32 in each node below the root.
fn tree() -> Vec<u8> {
    let kids = |first: usize, step: usize, count: usize| {
        let each = (first..).step_by(step).take(count);
        each.map(|number| format!("{number} 0 R "))
            .collect::<Vec<_>>()
            .concat()
    };
    let mut objects = vec![
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        format!(
            "<< /Type /Pages /Count 4000 /MediaBox [0 0 612 792] /Kids [{}] >>",
            kids(3, 33, 125)
        ),
    ];
    for node in (3_usize..).step_by(33).take(125) {
        let pages = kids(node.saturating_add(1), 1, 32);
        objects.push(format!(
            "<< /Type /Pages /Parent 2 0 R /Count 32 /Kids [{pages}] >>"
        ));
        for _ in 0_u32..32 {
            objects.push(format!("<< /Type /Page /Parent {node} 0 R >>"));
        }
    }
    let bytes: Vec<_> = objects.into_iter().map(String::into_bytes).collect();
    file(&bytes)
}

/// A file with a page of each of `contents`, their font Helvetica.
fn written(contents: &[Vec<u8>]) -> Vec<u8> {
    let font = b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>";
    paged("Font", font, contents)
}
