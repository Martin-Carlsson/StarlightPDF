//! Lookups in a cross-reference table read only the entry they need (ISO 32000-2:2020, 7.5.4).

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;
use core::sync::atomic::{AtomicU64, Ordering};
use std::io;

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::objects::ObjectOptions;

/// One-integer objects after the catalog, page tree and page, each its own subsection.
const OBJECTS: u32 = 2_000;

/// A file's bytes, counting reads.
struct Counting {
    /// The file.
    bytes: Vec<u8>,
    /// Reads made.
    reads: AtomicU64,
}

impl ReadAt for Counting {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let _before = self.reads.fetch_add(1, Ordering::Relaxed);
        let rest = usize::try_from(offset)
            .ok()
            .and_then(|start| self.bytes.get(start..))
            .unwrap_or_default();
        let count = rest.len().min(buffer.len());
        buffer
            .get_mut(..count)
            .unwrap_or_default()
            .copy_from_slice(rest.get(..count).unwrap_or_default());
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.bytes.len()).map_err(io::Error::other)
    }
}

/// A one-page file of [`OBJECTS`] integers whose table gives each object a subsection of its own.
fn file() -> Vec<u8> {
    let mut objects = vec![
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        String::from("<< /Type /Pages /Kids [3 0 R] /Count 1 >>"),
        String::from("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>"),
    ];
    objects.extend((0..OBJECTS).map(|value| value.to_string()));
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut table = b"xref\n0 1\n0000000000 65535 f\r\n".to_vec();
    for (number, object) in (1_usize..).zip(&objects) {
        table.extend_from_slice(format!("{number} 1\n{:010} 00000 n\r\n", pdf.len()).as_bytes());
        pdf.extend_from_slice(format!("{number} 0 obj\n{object}\nendobj\n").as_bytes());
    }
    let start = pdf.len();
    pdf.extend_from_slice(&table);
    let size = objects.len().saturating_add(1);
    pdf.extend_from_slice(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").as_bytes(),
    );
    pdf
}

/// Reading every object of a table of one subsection per object takes a few reads each, not
/// reads of every subsection before it.
///
/// # Errors
///
/// If a call fails, an object reads wrong or the reads reach 8 per object.
#[test]
fn table_lookups_read_little() -> Result<(), Box<dyn Error>> {
    let counting = Arc::new(Counting {
        bytes: file(),
        reads: AtomicU64::new(0),
    });
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(&counting);
    let source = Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?;
    let document = Document::open(&source, None, &OpenOptions::default())?;
    let opened = counting.reads.load(Ordering::Relaxed);
    for number in 4..OBJECTS.saturating_add(4) {
        let mut options = ObjectOptions::default();
        options.id.number = number;
        let text = document.object(&options)?;
        if text != number.saturating_sub(4).to_string() {
            return Err(format!("object {number} is {text}").into());
        }
    }
    let reads = counting
        .reads
        .load(Ordering::Relaxed)
        .saturating_sub(opened);
    if reads >= u64::from(OBJECTS).saturating_mul(8) {
        return Err(format!("{reads} reads for {OBJECTS} objects").into());
    }
    Ok(())
}
