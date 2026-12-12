//! Work of finding a progressive JPEG's scans.

use core::error::Error;

use starlightpdf_memory::{pdf, render_work};

/// Bytes after each scan's own.
const FILL: usize = 0x4000;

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
    pdf::file("1.7", " \n", &objects)
}

/// Each scan's reader starts where its data does without reading the data before it, so the work grows with the
/// bytes, not with the bytes times the scans.
///
/// At most 8 units a byte filled, 3 measured, where reading up to each scan anew took 80.
///
/// # Errors
///
/// If a render fails or the work passes 8 units a byte filled.
#[test]
fn render_of_many_scans_reads_their_data_once() -> Result<(), Box<dyn Error>> {
    let filled = render_work(pdf(&scans(FILL)))?;
    let plain = render_work(pdf(&scans(0)))?;
    let bytes = u64::try_from(FILL.saturating_mul(64))?;
    let added = filled.saturating_sub(plain);
    if added > bytes.saturating_mul(8) {
        return Err(format!("{added} units for {bytes} bytes filled").into());
    }
    Ok(())
}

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
