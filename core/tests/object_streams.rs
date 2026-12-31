//! Walks over objects in object streams read from the source in proportion to the file's length
//! (ISO 32000-2:2020, 7.5.7).

extern crate alloc;

use alloc::sync::Arc;
use core::iter;
use core::sync::atomic::{AtomicU64, Ordering};
use std::collections::HashMap;
use std::io;

use starlightpdf::PdfError;
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::objects::ObjectOptions;

/// The modulus of Adler-32 (RFC 1950, 8.2).
const ADLER: u32 = 0xFFF1;

/// The decoded limit of the fuzz targets' resource policy: 256 KiB.
const DECODED: u64 = 0x4_0000;

/// Distance codes from 0: base distance and extra bits (RFC 1951, 3.2.5).
const DISTANCES: [(u32, u32); 30] = [
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 1),
    (7, 1),
    (9, 2),
    (13, 2),
    (17, 3),
    (25, 3),
    (33, 4),
    (49, 4),
    (65, 5),
    (97, 5),
    (129, 6),
    (193, 6),
    (257, 7),
    (385, 7),
    (513, 8),
    (769, 8),
    (1025, 9),
    (1537, 9),
    (2049, 10),
    (3073, 10),
    (4097, 11),
    (6145, 11),
    (8193, 12),
    (12289, 12),
    (0x4001, 13),
    (24577, 13),
];

/// Bytes of each outline item, padded with spaces.
const ITEM: usize = 110;

/// Outline items, all in one object stream.
const ITEMS: u32 = 12_000;

/// Outline items walked under [`DECODED`], all in one object stream.
const ITEMS_LIMITED: u32 = 1_500;

/// Length symbols from 257: base length and extra bits (RFC 1951, 3.2.5).
const LENGTHS: [(u32, u32); 29] = [
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 1),
    (13, 1),
    (15, 1),
    (17, 1),
    (19, 2),
    (23, 2),
    (27, 2),
    (31, 2),
    (35, 3),
    (43, 3),
    (51, 3),
    (59, 3),
    (67, 4),
    (83, 4),
    (99, 4),
    (115, 4),
    (131, 5),
    (163, 5),
    (195, 5),
    (227, 5),
    (258, 0),
];

/// Pages, in [`STREAMS`] object streams.
const PAGES: u32 = 40_000;

/// Most bytes read per byte of the file, besides [`SLACK`].
const PER_BYTE: u64 = 512;

/// Bytes read besides [`PER_BYTE`]: 1 MiB.
const SLACK: u64 = 0x10_0000;

/// Object streams holding the pages.
const STREAMS: u32 = 20;

/// The farthest back a reference reaches: 32 KiB (RFC 1951, 2).
const WINDOW: u32 = 0x8000;

/// Deflate output: bits from each byte's least significant (RFC 1951, 3.1.1).
struct Bits {
    /// Bits held, fewer than 8.
    count: u32,
    /// The bits held.
    held: u32,
    /// The bytes written.
    out: Vec<u8>,
}

impl Bits {
    /// Writes a Huffman code, its most significant bit first (RFC 1951, 3.1.1).
    fn code(&mut self, code: u32, count: u32) {
        for index in (0..count).rev() {
            self.put(code.checked_shr(index).unwrap_or_default(), 1);
        }
    }

    /// Writes `value`, past its entry in `table` of base and extra bits, as the code of that entry's
    /// place from `first`: 257 for a length's literal/length symbol, 0 for a 5-bit distance code
    /// (RFC 1951, 3.2.5 and 3.2.6).
    fn coded(&mut self, value: u32, table: &[(u32, u32)], first: u32) {
        let Some((place, &(base, extra))) = table
            .iter()
            .rposition(|&(base, _)| base <= value)
            .and_then(|place| Some((u32::try_from(place).ok()?, table.get(place)?)))
        else {
            return;
        };
        if first == 0 {
            self.code(place, 5);
        } else {
            self.symbol(first.saturating_add(place));
        }
        self.put(value.saturating_sub(base), extra);
    }

    /// Writes the low `count` bits of `value`, the least significant first.
    fn put(&mut self, value: u32, count: u32) {
        for index in 0..count {
            let bit = value.checked_shr(index).unwrap_or_default() & 1;
            self.held |= bit.checked_shl(self.count).unwrap_or_default();
            self.count = self.count.saturating_add(1);
            if self.count == 8 {
                self.out.push(u8::try_from(self.held).unwrap_or_default());
                self.held = 0;
                self.count = 0;
            }
        }
    }

    /// Writes literal/length `symbol` in the fixed code (RFC 1951, 3.2.6).
    fn symbol(&mut self, symbol: u32) {
        let (from, code, count) = match symbol {
            0..=143 => (0_u32, 0x30_u32, 8_u32),
            144..=255 => (144, 0x190, 9),
            256..=279 => (256, 0, 7),
            _ => (280, 0xC0, 8),
        };
        self.code(code.saturating_add(symbol.saturating_sub(from)), count);
    }
}

/// A file's bytes, summing the bytes served and failing reads once past [`Counting::bound`].
struct Counting {
    /// The file.
    bytes: Vec<u8>,
    /// Bytes served.
    served: AtomicU64,
}

impl Counting {
    /// The most bytes a walk may read: [`PER_BYTE`] per byte of the file and [`SLACK`].
    fn bound(&self) -> u64 {
        u64::try_from(self.bytes.len())
            .unwrap_or(u64::MAX)
            .saturating_mul(PER_BYTE)
            .saturating_add(SLACK)
    }
}

impl ReadAt for Counting {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        if self.served.load(Ordering::Relaxed) > self.bound() {
            return Err(io::Error::other("read past the bound"));
        }
        let rest = usize::try_from(offset)
            .ok()
            .and_then(|start| self.bytes.get(start..))
            .unwrap_or_default();
        let count = rest.len().min(buffer.len());
        buffer
            .get_mut(..count)
            .unwrap_or_default()
            .copy_from_slice(rest.get(..count).unwrap_or_default());
        let _before = self.served.fetch_add(
            u64::try_from(count).map_err(io::Error::other)?,
            Ordering::Relaxed,
        );
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.bytes.len()).map_err(io::Error::other)
    }
}

/// `value` as `width` big-endian bytes (ISO 32000-2:2020, 7.5.8.3).
fn be(value: u32, width: u32) -> impl Iterator<Item = u8> {
    (0..width).rev().map(move |index| {
        index
            .checked_mul(8)
            .and_then(|shift| value.checked_shr(shift))
            .and_then(|shifted| u8::try_from(shifted.checked_rem(256)?).ok())
            .unwrap_or_default()
    })
}

/// Under a decoded limit of [`DECODED`], walking the bookmarks of [`ITEMS_LIMITED`] items in one
/// object stream reads at most 512 bytes per byte of the file and 1 MiB (ISO 32000-2:2020, 7.5.7,
/// 12.3.3).
///
/// The walk runs back from member 2 to member 0, then on forward.
///
/// # Panics
///
/// If it reads more, or the walk fails or does not give [`ITEMS_LIMITED`] items.
#[test]
fn bookmarks_walked_back_then_forward_under_a_policy_read_linearly() {
    let order: Vec<u32> = [2, 1, 0].into_iter().chain(3..ITEMS_LIMITED).collect();
    let bytes = outline_walked(ITEMS_LIMITED, &order).unwrap_or_default();
    let mut options = ResourcePolicyOptions::default();
    options.decoded_limit = Some(DECODED);
    let policy = ResourcePolicy::new(&options);
    assert!(policy.is_ok(), "policy");
    let (read, bound, found) = served_under(bytes, policy.ok().as_ref(), walked);
    assert!(read <= bound, "read {read} bytes, past {bound}");
    assert_eq!(
        found.map_err(|error| error.code()),
        Ok(ITEMS_LIMITED),
        "items"
    );
}

/// Walking the bookmarks of [`ITEMS`] items in one object stream, each item's `Next` the member
/// before it, reads at most 512 bytes per byte of the file and 1 MiB (ISO 32000-2:2020, 7.5.7,
/// 12.3.3).
///
/// # Panics
///
/// If it reads more, or the walk fails or does not give [`ITEMS`] items.
#[test]
fn bookmarks_walked_backward_through_an_object_stream_read_linearly() {
    let bytes = outline(ITEMS).unwrap_or_default();
    let (read, bound, found) = served(bytes, walked);
    assert!(read <= bound, "read {read} bytes, past {bound}");
    assert_eq!(found.map_err(|error| error.code()), Ok(ITEMS), "items");
}

/// A zlib stream of `data` in one block of the fixed Huffman codes (RFC 1950, 2.2 and 8.2;
/// RFC 1951, 3.2.3 and 3.2.6).
///
/// Each run of 3 to 258 bytes seen within 32 KiB before is a back-reference to the last place its
/// first 3 bytes were seen (RFC 1951, 3.2.5).
fn deflated(data: &[u8]) -> Vec<u8> {
    let mut bits = Bits {
        count: 0,
        held: 0,
        out: vec![0x78, 0x01],
    };
    // BFINAL 1, BTYPE 01.
    bits.put(0b011, 3);
    let mut seen = HashMap::new();
    let mut at = 0;
    while let Some(rest) = data.get(at..).filter(|rest| !rest.is_empty()) {
        let found = rest
            .get(..3)
            .and_then(|key| seen.get(key))
            .and_then(|&from: &usize| {
                let distance = at.checked_sub(from)?;
                let length = data
                    .get(from..)?
                    .iter()
                    .zip(rest)
                    .take(258)
                    .take_while(|&(before, now)| before == now)
                    .count();
                Some((u32::try_from(length).ok()?, u32::try_from(distance).ok()?))
            })
            .filter(|&(length, distance)| length >= 3 && distance <= WINDOW);
        let step = found.map_or(1, |(length, _)| length);
        match found {
            Some((length, distance)) => {
                bits.coded(length, &LENGTHS, 257);
                bits.coded(distance, &DISTANCES, 0);
            }
            None => bits.symbol(rest.first().copied().map_or(0, u32::from)),
        }
        let end = at.saturating_add(usize::try_from(step).unwrap_or(usize::MAX));
        for (place, key) in (at..end).zip(rest.windows(3)) {
            let _before = seen.insert(key, place);
        }
        at = end;
    }
    bits.symbol(256);
    if bits.count > 0 {
        bits.out.push(u8::try_from(bits.held).unwrap_or_default());
    }
    let (low, high) = data.iter().fold((1_u32, 0_u32), |(low, high), &byte| {
        let next = low
            .saturating_add(u32::from(byte))
            .checked_rem(ADLER)
            .unwrap_or_default();
        let total = high
            .saturating_add(next)
            .checked_rem(ADLER)
            .unwrap_or_default();
        (next, total)
    });
    bits.out.extend(be(high, 2).chain(be(low, 2)));
    bits.out
}

/// A PDF 2.0 file of `direct` objects, then each object stream, numbered, of its members,
/// numbered, then a cross-reference stream of `/W [1 4 2]` (ISO 32000-2:2020, 7.5.7, 7.5.8).
fn file(direct: &[(u32, String)], streams: &[(u32, Vec<(u32, String)>)]) -> Option<Vec<u8>> {
    let numbers = direct
        .iter()
        .map(|&(number, _)| number)
        .chain(streams.iter().flat_map(|&(holder, ref members)| {
            members.iter().map(|&(number, _)| number).chain([holder])
        }));
    let xref = numbers.max()?.checked_add(1)?;
    let size = usize::try_from(xref.checked_add(1)?).ok()?;
    let mut rows = vec![[0_u8, 0, 0, 0, 0, 0xFF, 0xFF]; size];
    let mut out = b"%PDF-2.0\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut row = |number: u32, kind: u8, field: u32, index: u32| {
        let entry = rows.get_mut(usize::try_from(number).ok()?)?;
        for (to, byte) in entry
            .iter_mut()
            .zip(iter::once(kind).chain(be(field, 4)).chain(be(index, 2)))
        {
            *to = byte;
        }
        Some(())
    };
    for &(number, ref body) in direct {
        row(number, 1, u32::try_from(out.len()).ok()?, 0)?;
        out.extend(format!("{number} 0 obj\n{body}\nendobj\n").bytes());
    }
    for &(holder, ref members) in streams {
        let mut offsets = Vec::new();
        let mut bodies = String::new();
        for (index, &(number, ref body)) in (0_u32..).zip(members) {
            row(number, 2, holder, index)?;
            offsets.push(format!("{number} {} ", bodies.len()));
            bodies.push_str(body);
            bodies.push('\n');
        }
        let pairs = offsets.concat();
        let data = deflated(format!("{pairs}{bodies}").as_bytes());
        row(holder, 1, u32::try_from(out.len()).ok()?, 0)?;
        out.extend(
            format!(
                "{holder} 0 obj\n<< /Type /ObjStm /N {} /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
                members.len(),
                pairs.len(),
                data.len()
            )
            .bytes(),
        );
        out.extend(data);
        out.extend(b"\nendstream\nendobj\n");
    }
    let start = out.len();
    row(xref, 1, u32::try_from(start).ok()?, 0)?;
    let table = rows.concat();
    out.extend(
        format!(
            "{xref} 0 obj\n<< /Type /XRef /Size {size} /W [1 4 2] /Root 1 0 R /Length {} >>\nstream\n",
            table.len()
        )
        .bytes(),
    );
    out.extend(table);
    out.extend(format!("\nendstream\nendobj\nstartxref\n{start}\n%%EOF\n").bytes());
    Some(out)
}

/// Reading every object of [`ITEMS`] outline items in one object stream, in descending number
/// order, reads at most 512 bytes per byte of the file and 1 MiB (ISO 32000-2:2020, 7.5.7).
///
/// # Panics
///
/// If it reads more, or a read fails.
#[test]
fn objects_read_in_descending_order_read_linearly() {
    let bytes = outline(ITEMS).unwrap_or_default();
    // Objects 1 to 4, the items, their object stream, then the cross-reference stream.
    let last = ITEMS.saturating_add(6);
    let (read, bound, found) = served(bytes, |document| {
        for number in (1..=last).rev() {
            let mut options = ObjectOptions::default();
            options.id.number = number;
            drop(document.object(&options)?);
        }
        Ok(())
    });
    assert!(read <= bound, "read {read} bytes, past {bound}");
    assert_eq!(found.map_err(|error| error.code()), Ok(()), "objects");
}

/// Reading [`ITEMS`] outline items in one object stream, each after the next, reads at most 512
/// bytes per byte of the file and 1 MiB (ISO 32000-2:2020, 7.5.7).
///
/// Item `k + 1`, then item `k`, for `k` rising.
///
/// # Panics
///
/// If it reads more, or a read fails.
#[test]
fn objects_read_in_pairs_against_the_walk_read_linearly() {
    let bytes = outline(ITEMS).unwrap_or_default();
    // The items are objects 5 on.
    let last = ITEMS.saturating_add(4);
    let (read, bound, found) = served(bytes, |document| {
        for number in 5..last {
            for id in [number.saturating_add(1), number] {
                let mut options = ObjectOptions::default();
                options.id.number = id;
                drop(document.object(&options)?);
            }
        }
        Ok(())
    });
    assert!(read <= bound, "read {read} bytes, past {bound}");
    assert_eq!(found.map_err(|error| error.code()), Ok(()), "objects");
}

/// One page and `count` top-level outline items in one object stream (ISO 32000-2:2020, 7.5.7,
/// 12.3.3).
///
/// The items are objects 5 on, each padded to [`ITEM`] bytes, in object stream `5 + count`; each
/// item's `Next` is the member before it, so the walk runs toward the stream's start.
fn outline(count: u32) -> Option<Vec<u8>> {
    outline_walked(count, &(0..count).rev().collect::<Vec<_>>())
}

/// As [`outline`], the items' `Next` chain walking member indices in `order` (ISO 32000-2:2020,
/// 12.3.3).
fn outline_walked(count: u32, order: &[u32]) -> Option<Vec<u8>> {
    let holder = count.checked_add(5)?;
    let size = usize::try_from(count).ok()?;
    let (mut prev, mut next) = (vec![None; size], vec![None; size]);
    for pair in order.windows(2) {
        let (&from, &to) = (pair.first()?, pair.get(1)?);
        *next.get_mut(usize::try_from(from).ok()?)? = Some(to.checked_add(5)?);
        *prev.get_mut(usize::try_from(to).ok()?)? = Some(from.checked_add(5)?);
    }
    let link = |key: &str, to: Option<u32>| to.map(|number| format!(" /{key} {number} 0 R"));
    let items = (0..count)
        .zip(prev.into_iter().zip(next))
        .map(|(index, (before, after))| {
            let back = link("Prev", before).unwrap_or_default();
            let on = link("Next", after).unwrap_or_default();
            Some((
                index.checked_add(5)?,
                format!(
                    "{:<ITEM$}",
                    format!("<< /Title ({index}) /Parent 4 0 R{back}{on} >>")
                ),
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    let direct = [
        (
            1,
            "<< /Type /Catalog /Pages 2 0 R /Outlines 4 0 R >>".to_owned(),
        ),
        (
            2,
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>".to_owned(),
        ),
        (3, "<< /Type /Page /Parent 2 0 R >>".to_owned()),
        (
            4,
            format!(
                "<< /Type /Outlines /First {} 0 R /Last {} 0 R /Count {count} >>",
                order.first()?.checked_add(5)?,
                order.last()?.checked_add(5)?
            ),
        ),
    ];
    file(&direct, &[(holder, items)])
}

/// Counting [`PAGES`] pages in [`STREAMS`] object streams, consecutive `Kids` in different
/// streams, reads at most 512 bytes per byte of the file and 1 MiB (ISO 32000-2:2020, 7.5.7,
/// 7.7.3.2).
///
/// # Panics
///
/// If it reads more, or the count fails or is not [`PAGES`].
#[test]
fn page_count_over_alternating_object_streams_reads_linearly() {
    let bytes = pages(PAGES, STREAMS).unwrap_or_default();
    let (read, bound, found) = served(bytes, Document::page_count);
    assert!(read <= bound, "read {read} bytes, past {bound}");
    assert_eq!(found.map_err(|error| error.code()), Ok(PAGES), "pages");
}

/// Counting [`PAGES`] pages in [`STREAMS`] object streams, consecutive `Kids` in different streams, under a
/// `cache_limit` of 1 succeeds (ISO 32000-2:2020, 7.5.7, 7.7.3.2).
///
/// # Panics
///
/// If the count fails or is not [`PAGES`].
#[test]
fn page_count_over_alternating_object_streams_succeeds_under_a_cache_limit_of_1() {
    let mut options = ResourcePolicyOptions::default();
    options.cache_limit = Some(1);
    let count = ResourcePolicy::new(&options).and_then(|policy| {
        served_under(
            pages(PAGES, STREAMS).unwrap_or_default(),
            Some(&policy),
            Document::page_count,
        )
        .2
    });
    assert_eq!(count.map_err(|error| error.code()), Ok(PAGES), "pages");
}

/// `count` pages, objects 3 on, each named once in the root's `Kids`, page `n` in object stream
/// `n` modulo `streams`, so consecutive `Kids` are in different streams (ISO 32000-2:2020,
/// 7.5.7, 7.7.3.2).
fn pages(count: u32, streams: u32) -> Option<Vec<u8>> {
    let kids = (0..count)
        .map(|index| Some(format!("{} 0 R", index.checked_add(3)?)))
        .collect::<Option<Vec<_>>>()?
        .join(" ");
    let first_holder = count.checked_add(3)?;
    let holders = (0..streams)
        .map(|stream| {
            let members = (0..count)
                .filter(|index| index.checked_rem(streams) == Some(stream))
                .map(|index| {
                    Some((
                        index.checked_add(3)?,
                        "<< /Type /Page /Parent 2 0 R >>".to_owned(),
                    ))
                })
                .collect::<Option<Vec<_>>>()?;
            Some((first_holder.checked_add(stream)?, members))
        })
        .collect::<Option<Vec<_>>>()?;
    let direct = [
        (1, "<< /Type /Catalog /Pages 2 0 R >>".to_owned()),
        (
            2,
            format!("<< /Type /Pages /Kids [{kids}] /Count {count} /MediaBox [0 0 200 200] >>"),
        ),
    ];
    file(&direct, &holders)
}

/// The bytes read of `bytes` opened with no resource policy, the most allowed, and what `then`
/// gives of the document.
fn served<T, F>(bytes: Vec<u8>, then: F) -> (u64, u64, Result<T, PdfError>)
where
    F: FnOnce(&Document) -> Result<T, PdfError>,
{
    served_under(bytes, None, then)
}

/// [`served`], opened with `policy`.
fn served_under<T, F>(
    bytes: Vec<u8>,
    policy: Option<&ResourcePolicy>,
    then: F,
) -> (u64, u64, Result<T, PdfError>)
where
    F: FnOnce(&Document) -> Result<T, PdfError>,
{
    let counting = Arc::new(Counting {
        bytes,
        served: AtomicU64::new(0),
    });
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(&counting);
    let found = Source::from_read_at(&read_at, &ReadAtSourceOptions::default())
        .and_then(|source| Document::open(&source, policy, &OpenOptions::default()))
        .and_then(|document| then(&document));
    (
        counting.served.load(Ordering::Relaxed),
        counting.bound(),
        found,
    )
}

/// Every bookmark of `document`, depth-first, counted.
///
/// # Errors
///
/// If a read fails.
fn walked(document: &Document) -> Result<u32, PdfError> {
    let mut levels = vec![document.bookmarks()?];
    let mut count = 0_u32;
    while let Some(level) = levels.last() {
        let Some(bookmark) = level.next()? else {
            drop(levels.pop());
            continue;
        };
        drop(bookmark.info()?);
        count = count.saturating_add(1);
        levels.push(bookmark.children()?);
    }
    Ok(count)
}
