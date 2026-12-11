//! Reading every member of an object stream reads the stream once, not once per member
//! (ISO 32000-2:2020, 7.5.7).

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;
use core::iter;
use core::sync::atomic::{AtomicU64, Ordering};
use std::io;

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::objects::ObjectOptions;

/// One-integer members of the object stream, objects 4 on.
const MEMBERS: u32 = 1_000;

/// A file's bytes, counting the bytes read.
struct Counting {
    /// The file.
    bytes: Vec<u8>,
    /// Bytes read.
    read: AtomicU64,
}

impl ReadAt for Counting {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let rest = usize::try_from(offset)
            .ok()
            .and_then(|start| self.bytes.get(start..))
            .unwrap_or_default();
        let count = rest.len().min(buffer.len());
        buffer
            .get_mut(..count)
            .unwrap_or_default()
            .copy_from_slice(rest.get(..count).unwrap_or_default());
        let _before = self
            .read
            .fetch_add(u64::try_from(count).unwrap_or(u64::MAX), Ordering::Relaxed);
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.bytes.len()).map_err(io::Error::other)
    }
}

/// A `/W [1 4 2]` row: `kind`, then `first` in 4 bytes and `second` in 2, highest first
/// (7.5.8.3).
fn row(kind: u8, first: usize, second: u32) -> Vec<u8> {
    let field = |value: usize, width: u32| {
        (0..width).rev().map(move |at| {
            u8::try_from(value.wrapping_shr(at.saturating_mul(8)) & 0xFF).unwrap_or_default()
        })
    };
    let low = usize::try_from(second).unwrap_or_default();
    iter::once(kind)
        .chain(field(first, 4))
        .chain(field(low, 2))
        .collect()
}

/// A one-page file whose objects 4 on, the integers 0 on, are [`MEMBERS`] members of object
/// stream [`MEMBERS`] + 4, unfiltered, found through a cross-reference stream.
fn file() -> Vec<u8> {
    let tree = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>",
    ];
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut rows = row(0, 0, 0xFFFF);
    for (number, object) in (1_u32..).zip(tree) {
        rows.extend(row(1, pdf.len(), 0));
        pdf.extend_from_slice(format!("{number} 0 obj\n{object}\nendobj\n").as_bytes());
    }
    let container = MEMBERS.saturating_add(4);
    let values: Vec<String> = (0..MEMBERS).map(|index| format!("{index} ")).collect();
    let mut offset = 0_usize;
    let pairs: String = values
        .iter()
        .zip(4_u32..)
        .map(|(value, number)| {
            let pair = format!("{number} {offset} ");
            offset = offset.saturating_add(value.len());
            pair
        })
        .collect();
    let joined = values.concat();
    for index in 0..MEMBERS {
        rows.extend(row(
            2,
            usize::try_from(container).unwrap_or(usize::MAX),
            index,
        ));
    }
    let data = format!("{pairs}{joined}");
    rows.extend(row(1, pdf.len(), 0));
    pdf.extend_from_slice(
        format!(
            "{container} 0 obj\n<< /Type /ObjStm /N {MEMBERS} /First {} /Length {} >>\nstream\n{data}\nendstream\nendobj\n",
            pairs.len(),
            data.len()
        )
        .as_bytes(),
    );
    let start = pdf.len();
    rows.extend(row(1, start, 0));
    let size = container.saturating_add(2);
    pdf.extend_from_slice(
        format!(
            "{} 0 obj\n<< /Type /XRef /Size {size} /W [1 4 2] /Root 1 0 R /Length {} >>\nstream\n",
            container.saturating_add(1),
            rows.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(&rows);
    pdf.extend_from_slice(format!("\nendstream\nendobj\nstartxref\n{start}\n%%EOF\n").as_bytes());
    pdf
}

/// Reading each member in turn reads about the object stream once.
#[test]
fn members_read_the_stream_once() -> Result<(), Box<dyn Error>> {
    let bytes = file();
    let size = u64::try_from(bytes.len())?;
    let counting = Arc::new(Counting {
        bytes,
        read: AtomicU64::new(0),
    });
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(&counting);
    let source = Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?;
    let document = Document::open(&source, None, &OpenOptions::default())?;
    let opened = counting.read.load(Ordering::Relaxed);
    for index in 0..MEMBERS {
        let mut options = ObjectOptions::default();
        options.id.number = index.saturating_add(4);
        let text = document.object(&options)?;
        if text != index.to_string() {
            return Err(format!("object {} is {text}", options.id.number).into());
        }
    }
    let read = counting.read.load(Ordering::Relaxed).saturating_sub(opened);
    if read > size.saturating_mul(4) {
        return Err(format!("{read} bytes read of a {size}-byte file").into());
    }
    Ok(())
}
