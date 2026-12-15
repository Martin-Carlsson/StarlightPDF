//! Peak allocation of reading an object as PDF syntax when it holds a huge token or container
//! past the memory budget.

extern crate alloc;

use alloc::sync::Arc;
use core::iter;
use std::io;

use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::objects::ObjectOptions;
use starlightpdf_memory::peak;

/// Most bytes a read past the budget may hold allocated at once: a token's buffer within it, and
/// the one it grows into.
const BOUND: usize = 0x30_0000;

/// The memory budget of the reads past it: 1 MiB.
const BUDGET: u64 = 0x10_0000;

/// Bytes of a huge token.
const HUGE: u64 = 100_000_000;

/// A key and its value; [`key`] numbers the zeros (ISO 32000-2:2020, 7.3.7).
const KEY: &[u8] = b"/K0000000()";

/// A letter, regular and a hexadecimal digit (ISO 32000-2:2020, 7.2.3 and 7.3.4.3).
const LETTER: Fill = |_| Some(b'a');

/// Elements or keys of a huge container.
const MANY: u64 = 10_000_000;

/// The page in canonical syntax (ISO 32000-2:2020, 7.3).
const PAGE: &str = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>";

/// The memory budget ordinary objects read under: less than a read takes at once where it can, so
/// a read that kept its charge would leave none.
const SMALL: u64 = 1_024;

/// The byte of a filler at an offset into it; `None` on overflow.
type Fill = fn(u64) -> Option<u8>;

/// A one-page PDF whose catalog, object 1, holds `head`'s end, `length` bytes of `fill` and the
/// start of `tail`.
struct Generated {
    /// The filler.
    fill: Fill,
    /// Bytes before the filler.
    head: Vec<u8>,
    /// Bytes of the filler.
    length: u64,
    /// Bytes in all.
    size: u64,
    /// Bytes after the filler.
    tail: Vec<u8>,
}

impl Generated {
    /// The byte at `offset`, `None` past the end.
    fn byte(&self, offset: u64) -> Option<u8> {
        let head = u64::try_from(self.head.len()).ok()?;
        let Some(in_fill) = offset.checked_sub(head) else {
            return self.head.get(usize::try_from(offset).ok()?).copied();
        };
        match in_fill.checked_sub(self.length) {
            Some(in_tail) => self.tail.get(usize::try_from(in_tail).ok()?).copied(),
            None => (self.fill)(in_fill),
        }
    }
}

impl ReadAt for Generated {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let mut count: usize = 0;
        for (to, at) in buffer.iter_mut().zip(offset..self.size) {
            *to = self.byte(at).ok_or_else(overflow)?;
            count = count.checked_add(1).ok_or_else(overflow)?;
        }
        Ok(count)
    }

    fn size(&self) -> io::Result<u64> {
        Ok(self.size)
    }
}

/// Asserts that the catalog of `generated` fails with `BudgetExceeded` within [`BOUND`].
///
/// # Panics
///
/// Unless the catalog fails with `BudgetExceeded` within [`BOUND`].
fn assert_past_budget(generated: Option<Generated>) {
    let measured = object(generated, BUDGET, 1);
    assert_eq!(
        measured.as_ref().map(|found| found.0.clone()),
        Some(Err(ErrorCode::BudgetExceeded)),
        "catalog"
    );
    let top = measured.map_or(0, |found| found.1);
    assert!((1..=BOUND).contains(&top), "peak {top} bytes");
}

/// Empty string elements, `()()()` (ISO 32000-2:2020, 7.3.6).
fn element(offset: u64) -> Option<u8> {
    b"()"
        .get(usize::try_from(offset.checked_rem(2)?).ok()?)
        .copied()
}

/// A one-page PDF whose catalog holds `open`, `length` bytes of `fill` and `close`
/// (ISO 32000-2:2020, 7.5).
fn generated(open: &str, fill: Fill, length: u64, close: &str) -> Option<Generated> {
    let head = format!("%PDF-2.0\n1 0 obj\n<< /Type /Catalog /Big {open}").into_bytes();
    let catalog_end = format!("{close} /Pages 2 0 R >>\nendobj\n");
    let pages = "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n";
    let leaf = "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>\nendobj\n";
    let pages_at = u64::try_from(head.len().checked_add(catalog_end.len())?)
        .ok()?
        .checked_add(length)?;
    let leaf_at = pages_at.checked_add(u64::try_from(pages.len()).ok()?)?;
    let xref_at = leaf_at.checked_add(u64::try_from(leaf.len()).ok()?)?;
    let tail = format!(
        "{catalog_end}{pages}{leaf}xref\n0 4\n0000000000 65535 f\r\n0000000009 00000 n\r\n\
         {pages_at:010} 00000 n\r\n{leaf_at:010} 00000 n\r\n\
         trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{xref_at}\n%%EOF\n"
    )
    .into_bytes();
    let size = u64::try_from(head.len().checked_add(tail.len())?)
        .ok()?
        .checked_add(length)?;
    Some(Generated {
        fill,
        head,
        length,
        size,
        tail,
    })
}

/// Its bytes are not text, so written as hexadecimal, twice as long (ISO 32000-2:2020, 7.3.4.3).
#[test]
fn hexadecimal_string_fails_with_budget_exceeded() {
    assert_past_budget(generated("<", LETTER, HUGE, ">"));
}

/// Copies of [`KEY`] numbered from zero.
fn key(offset: u64) -> Option<u8> {
    let width = u64::try_from(KEY.len()).ok()?;
    let at = usize::try_from(offset.checked_rem(width)?).ok()?;
    let byte = *KEY.get(at)?;
    if byte != b'0' {
        return Some(byte);
    }
    let lower = KEY
        .iter()
        .rposition(|&zero| zero == b'0')?
        .checked_sub(at)?;
    let digit = offset
        .checked_div(width)?
        .checked_div(10_u64.checked_pow(u32::try_from(lower).ok()?)?)?
        .checked_rem(10)?;
    byte.checked_add(u8::try_from(digit).ok()?)
}

/// ISO 32000-2:2020, 7.3.4.2.
#[test]
fn literal_string_fails_with_budget_exceeded() {
    assert_past_budget(generated("(", LETTER, HUGE, ")"));
}

/// Object `number` of `generated` as PDF syntax, opened with a memory budget of `budget`, and the
/// most bytes held allocated at once.
fn object(
    generated: Option<Generated>,
    budget: u64,
    number: u32,
) -> Option<(Result<String, ErrorCode>, usize)> {
    let read_at: Arc<dyn ReadAt> = Arc::new(generated?);
    let mut limits = ResourcePolicyOptions::default();
    limits.memory_budget = Some(budget);
    let mut options = ObjectOptions::default();
    options.id.number = number;
    Some(peak(|| {
        ResourcePolicy::new(&limits)
            .and_then(|policy| {
                let source = Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?;
                Document::open(&source, Some(&policy), &OpenOptions::default())
            })
            .and_then(|document| document.object(&options))
            .map_err(|error| error.code())
    }))
}

/// The page, in canonical syntax, beside a catalog past the budget (ISO 32000-2:2020, 7.3).
///
/// # Panics
///
/// Unless the page reads as [`PAGE`].
#[test]
fn ordinary_object_reads_under_a_small_budget() {
    let measured = object(generated("(", LETTER, HUGE, ")"), SMALL, 3);
    assert_eq!(measured.map(|found| found.0), Some(Ok(String::from(PAGE))));
}

/// The failure of an offset computation.
fn overflow() -> io::Error {
    io::Error::other("offset overflow")
}

/// Two documents sharing a budget read in turn, so each read gives its charge back.
///
/// # Panics
///
/// Unless all 200 reads give [`PAGE`].
#[test]
fn reads_give_their_charge_back() {
    let mut limits = ResourcePolicyOptions::default();
    limits.memory_budget = Some(SMALL);
    let mut options = ObjectOptions::default();
    options.id.number = 3;
    let documents: Option<Vec<Document>> = ResourcePolicy::new(&limits).ok().and_then(|policy| {
        iter::repeat_with(|| {
            let read_at: Arc<dyn ReadAt> = Arc::new(generated("(", LETTER, 1, ")")?);
            let source = Source::from_read_at(&read_at, &ReadAtSourceOptions::default());
            source
                .and_then(|found| Document::open(&found, Some(&policy), &OpenOptions::default()))
                .ok()
        })
        .take(2)
        .collect()
    });
    let read = documents.map(|opened| {
        opened
            .iter()
            .cycle()
            .take(200)
            .map(|document| document.object(&options).map_err(|error| error.code()))
            .filter(|text| text.as_deref() == Ok(PAGE))
            .count()
    });
    assert_eq!(read, Some(200));
}

/// ISO 32000-2:2020, 7.3.6.
#[test]
fn ten_million_array_elements_fail_with_budget_exceeded() {
    assert_past_budget(
        MANY.checked_mul(2)
            .and_then(|bytes| generated("[", element, bytes, "]")),
    );
}

/// ISO 32000-2:2020, 7.3.7.
#[test]
fn ten_million_keys_fail_with_budget_exceeded() {
    let length = u64::try_from(KEY.len())
        .ok()
        .and_then(|width| MANY.checked_mul(width));
    assert_past_budget(length.and_then(|bytes| generated("<<", key, bytes, ">>")));
}
