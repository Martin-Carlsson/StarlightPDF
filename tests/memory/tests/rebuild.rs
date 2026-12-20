//! Peak allocation of rebuilding the cross-reference table of a file full of `trailer` keywords,
//! `/ObjStm` names or objects, a rebuild cut short by a render's work limit or room, and a strict
//! render's work at a missing `endstream`.

extern crate alloc;

use alloc::sync::Arc;
use core::iter;
use std::io;

use starlightpdf::ErrorCode;
use starlightpdf::arrange::InsertPagesOptions;
use starlightpdf::document::{CreateOptions, Document, OpenOptions, PageOptions};
use starlightpdf::input::{BytesSourceOptions, ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::objects::ObjectOptions;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;
use starlightpdf_memory::pdf::{laid, stream};
use starlightpdf_memory::{Made, peak, policy, render_work, zlib};

/// Most bytes opening and counting the pages may hold allocated at once.
const BOUND: usize = 67_584;

/// The objects, before the repeated bytes.
const HEAD: &[u8] = b"%PDF-2.0\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>\nendobj\n";

/// The keyword, repeated.
const KEYWORD: &[u8] = b"trailer\n";

/// Most bytes opening under an object limit of 100, or failing past it, may hold allocated at once.
const LIMITED_BOUND: usize = 73_728;

/// An object, repeated.
const OBJECT: &[u8] = b"4 0 obj\nnull\nendobj\n";

/// An object stream's type name, repeated.
const OBJECT_STREAM: &[u8] = b"/ObjStm\n";

/// Objects after the page's, so that a rebuild takes more work than a render.
const PADDING: usize = 20_000;

/// Times the bytes are repeated.
const REPEATS: u64 = 1 << 20;

/// The trailer, after the repeated bytes; no `startxref`.
const TAIL: &[u8] = b"trailer\n<< /Size 4 /Root 1 0 R >>\n%%EOF\n";

/// [`HEAD`], `unit` [`REPEATS`] times, then [`TAIL`].
struct Repeated {
    /// The bytes repeated.
    unit: &'static [u8],
}

impl ReadAt for Repeated {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let size = self.size()?;
        let head = u64::try_from(HEAD.len()).map_err(io::Error::other)?;
        let width = u64::try_from(self.unit.len()).map_err(io::Error::other)?;
        let tail = head.saturating_add(REPEATS.saturating_mul(width));
        let mut at = offset;
        for slot in &mut *buffer {
            if at >= size {
                break;
            }
            let (bytes, within) = if at < head {
                (HEAD, at)
            } else if at < tail {
                (
                    self.unit,
                    at.saturating_sub(head).checked_rem(width).unwrap_or(0),
                )
            } else {
                (TAIL, at.saturating_sub(tail))
            };
            *slot = *usize::try_from(within)
                .ok()
                .and_then(|index| bytes.get(index))
                .ok_or_else(|| io::Error::other("offset"))?;
            at = at.saturating_add(1);
        }
        usize::try_from(at.saturating_sub(offset)).map_err(io::Error::other)
    }

    fn size(&self) -> io::Result<u64> {
        let fixed =
            u64::try_from(HEAD.len().saturating_add(TAIL.len())).map_err(io::Error::other)?;
        let width = u64::try_from(self.unit.len()).map_err(io::Error::other)?;
        Ok(fixed.saturating_add(REPEATS.saturating_mul(width)))
    }
}

/// A rebuild cut short by a render's room is done again by a later `object`
/// (ISO 32000-2:2020, 7.4.4.4, 7.5.4, 7.5.7).
///
/// Content stream 4's `Length` is object 5, whose table entry gives object 1's offset. Object
/// stream 6's data, one short row, has a PNG predictor of 32 colours of 16 bits by 65,536 columns:
/// rows of 4 MiB, more than a render under a decoded limit of 64 KiB may hold. Its render fails
/// `LimitExceeded`, then object 5 reads `12`.
///
/// # Panics
///
/// If a call fails or an outcome differs.
#[test]
fn a_rebuild_cut_short_by_a_render_s_room_is_done_again() {
    let content = "0 0 1 1 re f";
    let found = (|| -> Made<_> {
        let objects = [
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] /Contents 4 0 R >>".to_vec(),
            format!("<< /Length 5 0 R >>\nstream\n{content}\nendstream").into_bytes(),
            content.len().to_string().into_bytes(),
            stream(
                "/Type /ObjStm /N 1 /First 4 /Filter /FlateDecode /DecodeParms \
                 << /Predictor 10 /Colors 32 /BitsPerComponent 16 /Columns 65536 >>",
                &zlib(b"\x007 0 (seven)")?,
            ),
        ];
        let (mut file, offsets) = laid("2.0", " \n", &objects);
        let entry = |index: usize| {
            offsets
                .get(index)
                .map(|offset| format!("{offset:010} 00000 n \n"))
        };
        let (misplaced, catalog) = entry(4).zip(entry(0)).ok_or("offsets")?;
        let at = file
            .windows(misplaced.len())
            .position(|window| window == misplaced.as_bytes())
            .ok_or("entry")?;
        file.get_mut(at..at.saturating_add(misplaced.len()))
            .ok_or("entry")?
            .copy_from_slice(catalog.as_bytes());
        let mut source = BytesSourceOptions::default();
        source.bytes = Arc::new(file);
        let document = Document::open(
            &Source::from_bytes(&source)?,
            Some(&policy(0x1_0000)?),
            &OpenOptions::default(),
        )?;
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        let rendered = document
            .page(&PageOptions::default())?
            .render(&sink, None, &RenderOptions::default())
            .map_err(|error| error.code());
        let mut options = ObjectOptions::default();
        options.id.number = 5;
        Ok((
            rendered,
            document.object(&options).map_err(|error| error.code()),
        ))
    })()
    .map_err(|error| error.to_string());
    assert_eq!(
        found,
        Ok((Err(ErrorCode::LimitExceeded), Ok(String::from("12")))),
        "render, then object 5"
    );
}

/// A rebuild cut short by a render's work limit is done again by a later `object`
/// (ISO 32000-2:2020, 7.3.8.2, 7.5.4).
///
/// Content stream 4's `Length` is object 5, whose table entry gives object 1's offset. Under a
/// work limit of twice what rendering the file with a right entry takes, that file renders; this
/// one opens, its render fails `LimitExceeded`, then object 5 reads `12`.
///
/// # Panics
///
/// If a call fails or an outcome differs.
#[test]
fn a_rebuild_cut_short_by_a_work_limit_is_done_again() {
    let content = "0 0 1 1 re f";
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] /Contents 4 0 R >>".to_vec(),
        format!("<< /Length 5 0 R >>\nstream\n{content}\nendstream").into_bytes(),
        content.len().to_string().into_bytes(),
    ];
    objects.extend(iter::repeat_n(b"(padding)".to_vec(), PADDING));
    let (right, offsets) = laid("2.0", " \n", &objects);
    let entry = |index: usize| {
        offsets
            .get(index)
            .map(|offset| format!("{offset:010} 00000 n \n"))
    };
    let found = (|| -> Made<_> {
        let (five, one) = entry(4).zip(entry(0)).ok_or("offsets")?;
        let wrong = String::from_utf8(right.clone())?
            .replace(&five, &one)
            .into_bytes();
        let mut limits = ResourcePolicyOptions::default();
        limits.work_limit = Some(render_work(right.clone())?.saturating_mul(2));
        let policy = ResourcePolicy::new(&limits)?;
        let outcome = |bytes: Vec<u8>| -> Made<_> {
            let mut source = BytesSourceOptions::default();
            source.bytes = Arc::new(bytes);
            let document = Document::open(
                &Source::from_bytes(&source)?,
                Some(&policy),
                &OpenOptions::default(),
            )?;
            let sink = Sink::in_memory(&MemorySinkOptions::default())?;
            let rendered = document
                .page(&PageOptions::default())?
                .render(&sink, None, &RenderOptions::default())
                .map_err(|error| error.code());
            let mut options = ObjectOptions::default();
            options.id.number = 5;
            Ok((
                rendered,
                document.object(&options).map_err(|error| error.code()),
            ))
        };
        Ok([outcome(right)?, outcome(wrong)?])
    })()
    .map_err(|error| error.to_string());
    let twelve = Ok(String::from("12"));
    assert_eq!(
        found,
        Ok([
            (Ok(()), twelve.clone()),
            (Err(ErrorCode::LimitExceeded), twelve)
        ]),
        "right entry, then wrong"
    );
}

/// A rebuild cut short by the work limit of a render of a document its page was inserted into is
/// done again by a later `object` (ISO 32000-2:2020, 7.3.8.2, 7.5.4).
///
/// Content stream 4's `Length` is object 5, whose table entry gives object 1's offset. Its page is
/// inserted into a new document, under a work limit of twice what rendering it takes with a right
/// entry; that render fails `LimitExceeded`, then object 5 reads `12`.
///
/// # Panics
///
/// If a call fails or an outcome differs.
#[test]
fn a_rebuild_cut_short_by_an_inserting_document_s_work_limit_is_done_again() {
    let content = "0 0 1 1 re f";
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] /Contents 4 0 R >>".to_vec(),
        format!("<< /Length 5 0 R >>\nstream\n{content}\nendstream").into_bytes(),
        content.len().to_string().into_bytes(),
    ];
    objects.extend(iter::repeat_n(b"(padding)".to_vec(), PADDING));
    let (right, offsets) = laid("2.0", " \n", &objects);
    let entry = |index: usize| {
        offsets
            .get(index)
            .map(|offset| format!("{offset:010} 00000 n \n"))
    };
    // The render, object 5, then the work the render took.
    let outcome = |bytes: Vec<u8>, policy: Option<&ResourcePolicy>| -> Made<_> {
        let mut source = BytesSourceOptions::default();
        source.bytes = Arc::new(bytes);
        let inserted =
            Document::open(&Source::from_bytes(&source)?, None, &OpenOptions::default())?;
        let document = Document::create(policy, &CreateOptions::default())?;
        document.insert_pages(&inserted, &InsertPagesOptions::default())?;
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        let start = starlightpdf::work_spent();
        let rendered = document
            .page(&PageOptions::default())?
            .render(&sink, None, &RenderOptions::default())
            .map_err(|error| error.code());
        let work = starlightpdf::work_spent().saturating_sub(start);
        let mut options = ObjectOptions::default();
        options.id.number = 5;
        Ok((
            rendered,
            inserted.object(&options).map_err(|error| error.code()),
            work,
        ))
    };
    let found = (|| -> Made<_> {
        let (five, one) = entry(4).zip(entry(0)).ok_or("offsets")?;
        let wrong = String::from_utf8(right.clone())?
            .replace(&five, &one)
            .into_bytes();
        let mut limits = ResourcePolicyOptions::default();
        limits.work_limit = Some(outcome(right.clone(), None)?.2.saturating_mul(2));
        let policy = ResourcePolicy::new(&limits)?;
        Ok([
            outcome(right, Some(&policy))?,
            outcome(wrong, Some(&policy))?,
        ]
        .map(|(rendered, read, _)| (rendered, read)))
    })()
    .map_err(|error| error.to_string());
    let twelve = Ok(String::from("12"));
    assert_eq!(
        found,
        Ok([
            (Ok(()), twelve.clone()),
            (Err(ErrorCode::LimitExceeded), twelve)
        ]),
        "right entry, then wrong"
    );
}

/// A rebuild fails at the object limit, before holding the objects past it
/// (ISO 32000-2:2020, 7.5.4).
///
/// # Panics
///
/// If the policy fails, or unless the open fails `LimitExceeded` within [`LIMITED_BOUND`].
#[test]
fn objects_past_the_limit_are_bounded() {
    let mut file = HEAD.to_vec();
    for number in 4..REPEATS.saturating_add(4) {
        file.extend_from_slice(format!("{number} 0 obj\nnull\nendobj\n").as_bytes());
    }
    file.extend_from_slice(TAIL);
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(file);
    let mut options = ResourcePolicyOptions::default();
    options.object_limit = Some(100);
    let policy = ResourcePolicy::new(&options);
    assert!(policy.is_ok(), "policy");
    let (opened, bytes) = peak(|| {
        Source::from_bytes(&source)
            .and_then(|opened| {
                Document::open(&opened, policy.as_ref().ok(), &OpenOptions::default())
            })
            .map(drop)
            .map_err(|error| error.code())
    });
    assert_eq!(opened, Err(ErrorCode::LimitExceeded), "open");
    assert!((1..=LIMITED_BOUND).contains(&bytes), "peak {bytes} bytes");
}

/// A rebuild keeps one object stream candidate per object, however many `/ObjStm` names it holds
/// (ISO 32000-2:2020, 7.5.4 and 7.5.7).
///
/// # Panics
///
/// Unless the page count is 1 with a peak within [`BOUND`].
#[test]
fn objstm_names_are_bounded() {
    let read_at: Arc<dyn ReadAt> = Arc::new(Repeated {
        unit: OBJECT_STREAM,
    });
    let (count, bytes) = peak(|| {
        Source::from_read_at(&read_at, &ReadAtSourceOptions::default())
            .and_then(|opened| Document::open(&opened, None, &OpenOptions::default()))
            .and_then(|document| document.page_count())
            .map_err(|error| error.code())
    });
    assert_eq!(count, Ok(1), "page count");
    assert!((1..=BOUND).contains(&bytes), "peak {bytes} bytes");
}

/// A rebuild keeps the newest definition of an object defined more times than the object limit,
/// holding no more than one failing at it (ISO 32000-2:2020, 7.5.4 and 7.5.6).
///
/// # Panics
///
/// If the policy fails, or unless the page count is 1 with a peak within [`LIMITED_BOUND`].
#[test]
fn redefinitions_past_the_limit_are_bounded() {
    let read_at: Arc<dyn ReadAt> = Arc::new(Repeated { unit: OBJECT });
    let mut options = ResourcePolicyOptions::default();
    options.object_limit = Some(100);
    let policy = ResourcePolicy::new(&options);
    assert!(policy.is_ok(), "policy");
    let (count, bytes) = peak(|| {
        Source::from_read_at(&read_at, &ReadAtSourceOptions::default())
            .and_then(|source| {
                Document::open(&source, policy.as_ref().ok(), &OpenOptions::default())
            })
            .and_then(|document| document.page_count())
            .map_err(|error| error.code())
    });
    assert_eq!(count, Ok(1), "page count");
    assert!((1..=LIMITED_BOUND).contains(&bytes), "peak {bytes} bytes");
}

/// Strict reading fails a stream whose `Length` ends right before `endobj`, its `endstream`
/// missing, without searching on for one (ISO 32000-2:2020, 7.3.8.2).
///
/// Under a work limit of four times what rendering the file with `endstream` takes, that file
/// renders and this one's strict render fails `Malformed`, not `LimitExceeded`: the search through
/// the [`PADDING`] after it takes far more.
///
/// # Panics
///
/// If a call fails or an outcome differs.
#[test]
fn strict_fails_a_missing_endstream_without_searching() {
    let content = "0 0 1 1 re f";
    let laid_out = |end: &str| {
        let mut objects = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] /Contents 4 0 R >>".to_vec(),
            format!("<< /Length {} >>\nstream\n{content}{end}", content.len()).into_bytes(),
        ];
        objects.extend(iter::repeat_n(b"(padding)".to_vec(), PADDING));
        laid("2.0", " \n", &objects).0
    };
    let found = (|| -> Made<_> {
        let mut limits = ResourcePolicyOptions::default();
        limits.work_limit = Some(render_work(laid_out("\nendstream"))?.saturating_mul(4));
        let policy = ResourcePolicy::new(&limits)?;
        let mut strict = OpenOptions::default();
        strict.strict = true;
        let outcome = |end: &str| -> Made<_> {
            let mut source = BytesSourceOptions::default();
            source.bytes = Arc::new(laid_out(end));
            let document = Document::open(&Source::from_bytes(&source)?, Some(&policy), &strict)?;
            let sink = Sink::in_memory(&MemorySinkOptions::default())?;
            Ok(document
                .page(&PageOptions::default())?
                .render(&sink, None, &RenderOptions::default())
                .map_err(|error| error.code()))
        };
        Ok([outcome("\nendstream")?, outcome("")?])
    })()
    .map_err(|error| error.to_string());
    assert_eq!(
        found,
        Ok([Ok(()), Err(ErrorCode::Malformed)]),
        "with endstream, then without"
    );
}

/// A rebuild keeps few trailer candidates, however many `trailer` keywords the file holds
/// (ISO 32000-2:2020, 7.5.4 and 7.5.5).
///
/// # Panics
///
/// Unless the page count is 1 with a peak within [`BOUND`].
#[test]
fn trailer_keywords_are_bounded() {
    let read_at: Arc<dyn ReadAt> = Arc::new(Repeated { unit: KEYWORD });
    let (count, bytes) = peak(|| {
        Source::from_read_at(&read_at, &ReadAtSourceOptions::default())
            .and_then(|opened| Document::open(&opened, None, &OpenOptions::default()))
            .and_then(|document| document.page_count())
            .map_err(|error| error.code())
    });
    assert_eq!(count, Ok(1), "page count");
    assert!((1..=BOUND).contains(&bytes), "peak {bytes} bytes");
}
