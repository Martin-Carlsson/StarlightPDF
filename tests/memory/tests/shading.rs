//! Work of painting one shading many times.

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{BytesSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;

/// The samples of the shading's function: one input, three outputs of 8 bits.
const SAMPLES: usize = 0x1_0000;

/// A file of one page of 8 x 8 points that `sh` paints `count` times with an axial shading whose function is sampled
/// (ISO 32000-2:2020, 7.5, 7.10.2, 8.7.4.5.3).
fn pdf(count: usize) -> Vec<u8> {
    let content = "/S sh\n".repeat(count);
    let samples = vec![0x80_u8; SAMPLES.saturating_mul(3)];
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 8 8] /Resources << /Shading << /S 5 0 R >> >> \
          /Contents 4 0 R >>"
            .to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        b"<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 8 0] /Function 6 0 R >>".to_vec(),
        [
            format!(
                "<< /FunctionType 0 /Domain [0 1] /Range [0 1 0 1 0 1] /Size [{SAMPLES}] /BitsPerSample 8 \
                 /Length {} >>\nstream\n",
                samples.len()
            )
            .as_bytes(),
            &samples,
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
    file.extend_from_slice(b"xref\n0 7\n");
    file.extend(table);
    file.extend_from_slice(
        format!("trailer\n<< /Size 7 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").as_bytes(),
    );
    file
}

/// The work units rendering the page of `count` paints charges.
fn work(count: usize) -> Result<u64, Box<dyn Error>> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(pdf(count));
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

/// A shading's function is read once, not at each paint: 64 more paints cost less than reading its samples once.
#[test]
fn shading_function_is_read_once() -> Result<(), Box<dyn Error>> {
    let once = work(1)?;
    let added = work(65)?.saturating_sub(once);
    let bytes = u64::try_from(SAMPLES.saturating_mul(3))?;
    if added > bytes {
        return Err(format!("{added} units for 64 paints of {bytes} bytes of samples").into());
    }
    Ok(())
}
