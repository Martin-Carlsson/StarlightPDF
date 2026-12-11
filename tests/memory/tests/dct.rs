//! Work of finding a progressive JPEG's scans.

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;

/// Bytes after each scan's own.
const FILL: usize = 0x4000;

/// A progressive grey JPEG of one block in 64 scans, DC then each AC coefficient alone, every scan's one code
/// followed by `fill` bytes of 0 (ITU-T T.81, G.1.1).
fn scans(fill: usize) -> Vec<u8> {
    let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0];
    jpeg.extend_from_slice(&[1; 64]);
    jpeg.extend_from_slice(&[0xFF, 0xC2, 0, 11, 8, 0, 8, 0, 8, 1, 1, 0x11, 0]);
    jpeg.extend_from_slice(&[0xFF, 0xC4, 0, 38]);
    for class in [0x00, 0x10] {
        // One symbol, 0, of one bit: DC of size 0, or the end of the band.
        jpeg.extend_from_slice(&[class, 1]);
        jpeg.extend_from_slice(&[0; 16]);
    }
    for coefficient in 0..64_u8 {
        jpeg.extend_from_slice(&[0xFF, 0xDA, 0, 8, 1, 1, 0, coefficient, coefficient, 0]);
        jpeg.push(0x7F);
        jpeg.resize(jpeg.len().saturating_add(fill), 0);
    }
    jpeg.extend_from_slice(&[0xFF, 0xD9]);
    jpeg
}

/// A file of one page that the image `jpeg` fills (ISO 32000-2:2020, 7.5).
fn pdf(jpeg: &[u8]) -> Vec<u8> {
    let content = "8 0 0 8 0 0 cm /I Do";
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 8 8] /Resources << /XObject << /I 5 0 R >> >> \
          /Contents 4 0 R >>"
            .to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        [
            format!(
                "<< /Type /XObject /Subtype /Image /Width 8 /Height 8 /ColorSpace /DeviceGray /BitsPerComponent 8 \
                 /Filter /DCTDecode /Length {} >>\nstream\n",
                jpeg.len()
            )
            .as_bytes(),
            jpeg,
            b"\nendstream",
        ]
        .concat(),
    ];
    let mut file = b"%PDF-1.7\n".to_vec();
    let mut table = b"0000000000 65535 f \n".to_vec();
    for (object, number) in objects.iter().zip(1_u32..) {
        table.extend_from_slice(format!("{:010} 00000 n \n", file.len()).as_bytes());
        file.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        file.extend_from_slice(object);
        file.extend_from_slice(b"\nendobj\n");
    }
    let start = file.len();
    file.extend_from_slice(b"xref\n0 6\n");
    file.extend(table);
    file.extend_from_slice(
        format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").as_bytes(),
    );
    file
}

/// The work units rendering the page of `jpeg` charges.
fn work(jpeg: &[u8]) -> Result<u64, Box<dyn Error>> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(pdf(jpeg));
    let document = Document::open(
        &Source::from_bytes(&options)?,
        None,
        &OpenOptions::default(),
    )?;
    let page = document.page(&PageOptions::default())?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    let start = starlightpdf::work_spent();
    page.render(&sink, None, &RenderOptions::default())?;
    Ok(starlightpdf::work_spent().saturating_sub(start))
}

/// Each scan's reader starts where its data does without reading the data before it, so the work grows with the
/// bytes, not with the bytes times the scans: at most 8 units a byte filled, 3 measured, where reading up to each
/// scan anew took 80.
#[test]
fn render_of_many_scans_reads_their_data_once() -> Result<(), Box<dyn Error>> {
    let filled = work(&scans(FILL))?;
    let plain = work(&scans(0))?;
    let bytes = u64::try_from(FILL.saturating_mul(64))?;
    let added = filled.saturating_sub(plain);
    if added > bytes.saturating_mul(8) {
        return Err(format!("{added} units for {bytes} bytes filled").into());
    }
    Ok(())
}
