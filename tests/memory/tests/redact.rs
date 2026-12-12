//! Work of redacting an image under many marks.

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;

use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind};
use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::edit::ApplyRedactionsOptions;
use starlightpdf::input::{BytesSourceOptions, Source};

/// Samples along each side of the image.
const SIDE: u32 = 100;

/// Marks of the many.
const MARKS: u32 = 64;

/// A file of one 400 by 400 page showing a grey image of [`SIDE`] by [`SIDE`] samples turned by 3-4-5, so that the
/// box in samples of a level mark holds most samples the mark misses (ISO 32000-2:2020, 7.5, 8.9.4, 8.9.5).
fn pdf() -> Vec<u8> {
    let content = "q 120 160 -160 120 200 0 cm /I Do Q";
    let samples = vec![0_u8; usize::try_from(SIDE.saturating_mul(SIDE)).unwrap_or_default()];
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 400] /Resources << /XObject << /I 5 0 R >> >> \
          /Contents 4 0 R >>"
            .to_vec(),
        format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).into_bytes(),
        [
            format!(
                "<< /Type /XObject /Subtype /Image /Width {SIDE} /Height {SIDE} /ColorSpace /DeviceGray \
                 /BitsPerComponent 8 /Length {} >>\nstream\n",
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
    file.extend_from_slice(b"xref\n0 6\n");
    file.extend(table);
    file.extend_from_slice(
        format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").as_bytes(),
    );
    file
}

/// The work units applying `marks` level marks, each 1 high and across the page, 4 apart, charges.
fn work(marks: u32) -> Result<u64, Box<dyn Error>> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(pdf());
    let document = Document::open(
        &Source::from_bytes(&options)?,
        None,
        &OpenOptions::default(),
    )?;
    let page = document.page(&PageOptions::default())?;
    for mark in 0..marks {
        let mut adding = AddAnnotationOptions::default();
        adding.kind = AnnotationKind::Redact;
        [adding.x, adding.y, adding.width, adding.height] = [
            0.0_f64,
            f64::from(mark.saturating_mul(4).saturating_add(100)),
            400.0_f64,
            1.0_f64,
        ];
        drop(page.add_annotation(None, &adding)?);
    }
    let start = starlightpdf::work_spent();
    document.apply_redactions(None, &ApplyRedactionsOptions::default())?;
    Ok(starlightpdf::work_spent().saturating_sub(start))
}

/// Each test of a sample against a mark's area is charged, so the work grows with the samples times the marks whose
/// box holds them: [`MARKS`] marks take at least one unit per sample and mark more than one does, 14,976,847 measured,
/// where charging only each sample took 119,983.
#[test]
fn redaction_charges_each_test_of_a_sample_against_a_mark() -> Result<(), Box<dyn Error>> {
    let many = work(MARKS)?;
    let one = work(1)?;
    let added = many.saturating_sub(one);
    let least = u64::from(
        SIDE.saturating_mul(SIDE)
            .saturating_mul(MARKS.saturating_sub(1)),
    );
    if added < least {
        return Err(format!("{added} units more for {MARKS} marks, under {least}").into());
    }
    Ok(())
}
