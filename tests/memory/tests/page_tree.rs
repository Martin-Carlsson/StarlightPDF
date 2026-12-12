//! Page lookups in hostile page trees read about one walk of the tree (ISO 32000-2:2020, 7.7.3.2).

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;
use core::fmt::Write as _;
use core::ops::Range;
use core::sync::atomic::{AtomicU64, Ordering};
use std::io;

use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{ReadAt, ReadAtSourceOptions, Source};

/// Kids of the root whose `Count` is too large.
const LARGE: usize = 2_000;

/// Kids of the root whose `Count` is negative, each over [`SHARED`].
const NEGATIVE: usize = 200;

/// Pages of the node every negative kid holds.
const SHARED: usize = 2_000;

/// Times what counting the pages reads that a lookup may read.
const WALKS: u64 = 3;

/// A lookup's error code, if any, whether its reads were bounded, the bytes it and a count read.
type Found = (Option<ErrorCode>, bool, [u64; 2]);

/// A file that counts the bytes read of it.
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
        let none = || io::Error::other("a range");
        buffer
            .get_mut(..count)
            .ok_or_else(none)?
            .copy_from_slice(rest.get(..count).ok_or_else(none)?);
        let _previous = self.read.fetch_add(
            u64::try_from(count).map_err(io::Error::other)?,
            Ordering::Relaxed,
        );
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.bytes.len()).map_err(io::Error::other)
    }
}

/// A file of objects 1 on, each a body, the catalog first (ISO 32000-2:2020, 7.5).
fn file(bodies: &[String]) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (number, body) in (1_usize..).zip(bodies) {
        offsets.push(out.len());
        out.extend_from_slice(format!("{number} 0 obj\n{body}\nendobj\n").as_bytes());
    }
    let start = out.len();
    let size = bodies.len().saturating_add(1);
    let mut table = format!("xref\n0 {size}\n0000000000 65535 f \n");
    for offset in offsets {
        writeln!(table, "{offset:010} 00000 n ")?;
    }
    writeln!(
        table,
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF"
    )?;
    out.extend_from_slice(table.as_bytes());
    Ok(out)
}

/// References to objects `numbers`.
fn references(numbers: Range<usize>) -> Result<String, Box<dyn Error>> {
    let mut list = String::new();
    for number in numbers {
        write!(list, "{number} 0 R ")?;
    }
    Ok(list)
}

/// The bytes of `counting` that `read` reads, the document opened first.
fn reads<F>(counting: &Arc<Counting>, read: F) -> Result<(Option<ErrorCode>, u64), Box<dyn Error>>
where
    F: FnOnce(&Document) -> Option<ErrorCode>,
{
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(counting);
    let document = Document::open(
        &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
        None,
        &OpenOptions::default(),
    )?;
    let before = counting.read.load(Ordering::Relaxed);
    let code = read(&document);
    Ok((
        code,
        counting.read.load(Ordering::Relaxed).saturating_sub(before),
    ))
}

/// Looks up the page at `index` of `bytes`: the error code, if any, and whether it read at most
/// [`WALKS`] times what counting the pages reads, then those bytes.
fn lookup(bytes: Vec<u8>, index: u32) -> Result<Found, Box<dyn Error>> {
    let counting = Arc::new(Counting {
        bytes,
        read: AtomicU64::new(0),
    });
    let (_, walk) = reads(&counting, |document| {
        document.page_count().err().map(|error| error.code())
    })?;
    let mut options = PageOptions::default();
    options.index = index;
    let (code, read) = reads(&counting, |document| {
        document.page(&options).err().map(|error| error.code())
    })?;
    Ok((code, read <= walk.saturating_mul(WALKS), [read, walk]))
}

/// The last page under a root whose every kid is a node of one page with a `Count` of a million:
/// a lookup reads about one walk, not one per kid.
#[test]
fn counts_too_large_cost_one_walk() -> Result<(), Box<dyn Error>> {
    let mut bodies = vec![
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {LARGE} >>",
            references(3..LARGE.saturating_add(3))?
        ),
    ];
    for node in 3..LARGE.saturating_add(3) {
        bodies.push(format!(
            "<< /Type /Pages /Parent 2 0 R /Kids [{} 0 R] /Count 1000000 >>",
            node.saturating_add(LARGE)
        ));
    }
    for node in 3..LARGE.saturating_add(3) {
        bodies.push(format!("<< /Type /Page /Parent {node} 0 R >>"));
    }
    let found = lookup(file(&bodies)?, u32::try_from(LARGE.saturating_sub(1))?)?;
    if (found.0, found.1) == (None, true) {
        Ok(())
    } else {
        Err(format!("error, bounded reads, bytes read and a count's {found:?}").into())
    }
}

/// A page past kids of negative `Count` that each hold one node of many pages: more kids reached
/// than the file has objects is malformed, as enumerating them is, read in about one walk.
#[test]
fn shared_negative_counts_cost_one_walk() -> Result<(), Box<dyn Error>> {
    let shared = NEGATIVE.saturating_add(3);
    let mut bodies = vec![
        String::from("<< /Type /Catalog /Pages 2 0 R >>"),
        format!(
            "<< /Type /Pages /Kids [{}] /Count -1 >>",
            references(3..shared)?
        ),
    ];
    for _ in 0..NEGATIVE {
        bodies.push(format!(
            "<< /Type /Pages /Parent 2 0 R /Kids [{shared} 0 R] /Count -1 >>"
        ));
    }
    let first = shared.saturating_add(1);
    let pages = references(first..first.saturating_add(SHARED))?;
    bodies.push(format!(
        "<< /Type /Pages /Kids [{pages}] /Count {SHARED} >>"
    ));
    for _ in 0..SHARED {
        bodies.push(format!("<< /Type /Page /Parent {shared} 0 R >>"));
    }
    let index = NEGATIVE.saturating_sub(1).saturating_mul(SHARED);
    let found = lookup(file(&bodies)?, u32::try_from(index)?)?;
    if (found.0, found.1) == (Some(ErrorCode::Malformed), true) {
        Ok(())
    } else {
        Err(format!("error, bounded reads, bytes read and a count's {found:?}").into())
    }
}
