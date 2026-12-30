//! Damaged files other readers open: a late header, a lost trailer (ISO 32000-2:2020, 7.5.2,
//! 7.5.5).

extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use core::error::Error;
use core::ops::RangeInclusive;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::io::ErrorKind;
use std::{fs, io};

use starlightpdf::arrange::{SplitBy, SplitOptions};
use starlightpdf::document::{Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::input::{BytesSourceOptions, ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::objects::{ObjectOptions, StreamDataOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;
use starlightpdf::{ErrorCode, PdfError};

/// The modulus of Adler-32 (RFC 1950, 8.2).
const ADLER: u32 = 0xFFF1;

/// The issue's bound: a header starting this many bytes in or later is not searched for.
const BOUND: usize = 1024 * 1024;

/// The issue's 2 KiB memory budget.
const BUDGET: u64 = 2048;

/// The generator's catalog of `cut-before-xref.pdf`, `cut-in-xref.pdf` and `lost-xref-stream.pdf`.
const CATALOG: u32 = 4;

/// The decoded limit `streams` opens under.
const DECODED: usize = 1000;

/// Where a header starts 10 bytes before a 64 KiB read ends.
const EDGE: usize = 0x1_0000 - 10;

/// Bytes of the string that a source fails to read during a rebuild: 4 MiB.
const FILLER: usize = 0x40_0000;

/// Where the last header within the bound starts.
const INSIDE: usize = BOUND - 1;

/// Bytes before the header of `late-header.pdf`.
const LEAD: usize = 4000;

/// Page tree nodes in the object stream of the damaged-stream test.
const NODES: u32 = 100;

/// The decoded limit that refuses a rebuild: 64 KiB.
const REFUSED: u64 = 0x1_0000;

/// Each repaired file.
const REPAIRED: [&str; 5] = [
    "late-header.pdf",
    "cut-before-xref.pdf",
    "cut-in-xref.pdf",
    "lost-xref-stream.pdf",
    "two-catalogs.pdf",
];

/// Most bytes a read after a refused rebuild may serve: 64 KiB.
const REREAD: u64 = 0x1_0000;

/// The string objects of a file whose rebuild is refused.
const STRINGS: RangeInclusive<u32> = 100..=2099;

/// Unended object stream dictionaries in the smaller file of each linear-read test.
const UNENDED: usize = 5_000;

/// A file's bytes, summing the bytes served.
struct Counting {
    /// The file.
    bytes: Vec<u8>,
    /// Bytes served.
    served: AtomicU64,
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

/// A [`Counting`] that fails a read covering offset `at` with `TimedOut` while `armed`.
struct Failing {
    /// Fails reads at `at`.
    armed: AtomicBool,
    /// Where a read fails.
    at: u64,
    /// The file.
    file: Counting,
}

impl ReadAt for Failing {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let end = offset.saturating_add(u64::try_from(buffer.len()).map_err(io::Error::other)?);
        if self.armed.load(Ordering::Relaxed) && (offset..end).contains(&self.at) {
            return Err(ErrorKind::TimedOut.into());
        }
        self.file.read_at(offset, buffer)
    }

    fn size(&self) -> io::Result<u64> {
        self.file.size()
    }
}

/// A read's result and the bytes it served.
type Read = (Result<String, ErrorCode>, u64);

/// A warning's clause, object number and offset.
type Warning = (String, Option<u32>, Option<u64>);

/// A file whose catalog is in an object stream and whose cross-reference stream and `startxref`
/// are lost reads, renders and warns that it took catalog 4 (ISO 32000-2:2020, 7.5.5, 7.5.7).
///
/// # Panics
///
/// If a call fails or the pages or warnings differ.
#[test]
fn a_catalog_in_an_object_stream_is_found_without_the_xref_stream() {
    let found = read_and_render("lost-xref-stream.pdf", 1).map_err(|error| error.to_string());
    assert_eq!(found, Ok(()), "lost-xref-stream.pdf");
}

/// Updates whose damaged trailer holds `Prev` only after the damage save: the saved file opens
/// strict without warnings, of every page, 2 where the update adds one (ISO 32000-2:2020, 7.5.5,
/// 7.5.6).
///
/// # Panics
///
/// If a call fails, a page count differs or the saved file warns.
#[test]
fn a_damaged_trailer_hiding_prev_saves() {
    saves("trailer-damaged-prev-after.pdf", 1);
    saves("trailer-damaged-prev-after-page.pdf", 2);
}

/// A file cut 30 bytes into its third page has the two before it and saves: the saved file opens
/// strict without warnings, of 2 pages (ISO 32000-2:2020, 7.5.5, 7.7.3.2).
///
/// So does one whose root has more kids than objects are left.
///
/// # Panics
///
/// If a call fails, a page count differs or the saved file warns.
#[test]
fn a_file_cut_within_a_page_saves() {
    saves("cut-in-page.pdf", 2);
    saves("cut-in-page-ten-kids.pdf", 2);
}

/// A header followed by 1,100 spaces reads the same starting early in a read as near its end
/// (ISO 32000-2:2020, 7.5.2).
///
/// # Panics
///
/// If the outcomes differ.
#[test]
fn a_header_reads_the_same_wherever_a_read_ends() {
    let codes = [2000, EDGE].map(|lead| {
        open(late(lead, 1100), false)
            .err()
            .map(|error| error.code())
    });
    assert_eq!(codes[0], codes[1], "early, then near the edge");
}

/// Stream data ends at the first `endstream` for a `Length` that gives none (ISO 32000-2:2020,
/// 7.3.8.2, 7.3.10).
///
/// A `Length` of another generation, of a damaged object or followed by damage: object 8 before
/// that `endstream` is null, object 9 after it read.
///
/// # Panics
///
/// If an object differs.
#[test]
fn a_length_that_gives_no_endstream_ends_the_data_at_the_first() {
    let data = ")\n8 0 obj\n(hidden)\nendobj\nendstream\n9 0 obj\n(inner)\nendobj\n";
    let right = data.len().to_string();
    for (length, six) in [("6 1 R", right.as_str()), ("6 0 R", ")"), ("0", "0")] {
        let bytes = outer(&format!(
            "5 0 obj\n<< /Length {length} >>\nstream\n{data}\nendstream\nendobj\n6 0 obj\n{six}\nendobj\n"
        ));
        let found = [8, 9].map(|number| read(bytes.clone(), number));
        assert_eq!(
            found,
            [Ok(String::from("null")), Ok(String::from("(inner)"))],
            "{length}"
        );
    }
}

/// A rebuild after open reads unended object stream dictionaries in linear time (ISO 32000-2:2020,
/// 7.5.4, 7.5.7).
///
/// Reading object 4, whose table entry is wrong, rebuilds the table: of `2n` such dictionaries it
/// reads at most 2.5 times the bytes it reads of `n`.
///
/// # Panics
///
/// If the bytes read grow faster.
#[test]
fn a_rebuild_after_open_reads_unended_object_stream_dictionaries_linearly() {
    let [small, large] = [UNENDED, UNENDED.saturating_mul(2)].map(|count| {
        let mut out = b"%PDF-1.7\n".to_vec();
        let bodies = [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>",
            "(real)",
        ];
        let mut offsets = Vec::new();
        for (number, body) in (1_u32..).zip(bodies) {
            offsets.push(out.len());
            out.extend(format!("{number} 0 obj\n{body}\nendobj\n").bytes());
        }
        out.extend(unended(5, count));
        let start = out.len();
        out.extend_from_slice(b"xref\n0 5\n0000000000 65535 f \n");
        // Object 4's entry gives object 3's offset.
        let wrong = offsets.get(2).copied().unwrap_or_default();
        for offset in offsets.iter().take(3).chain([&wrong]) {
            out.extend(format!("{offset:010} 00000 n \n").bytes());
        }
        out.extend(
            format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").bytes(),
        );
        served(out, |document| {
            let mut options = ObjectOptions::default();
            options.id.number = 4;
            drop(document.object(&options));
        })
    });
    assert!(
        large.saturating_mul(2) <= small.saturating_mul(5),
        "{small} bytes, then {large}"
    );
}

/// A walk of the embedded files that failed fails again after a rebuild that keeps the table's
/// name tree (ISO 32000-2:2020, 7.5.4, 7.6.6, 7.9.6, 7.11.4).
///
/// The table's name tree is six nodes deep, past a depth limit of 4, so reading untyped stream 6
/// fails `LimitExceeded`; reading object 7, whose table entry is wrong, rebuilds the table, which
/// keeps that root, not the later one, a leaf: reading stream 6 again fails `LimitExceeded`.
///
/// # Panics
///
/// If a call differs.
#[test]
fn a_rebuild_keeps_a_name_tree_past_the_depth_limit() {
    /// The first read's failure, object 7, the second read.
    type Found = (Option<ErrorCode>, Vec<u8>, Result<Vec<u8>, ErrorCode>);
    let read = || -> Result<Found, Box<dyn Error>> {
        let mut limits = ResourcePolicyOptions::default();
        limits.depth_limit = Some(4);
        let mut source = BytesSourceOptions::default();
        source.bytes = Arc::new(fs::read(format!(
            "{}/../tests/corpus/encryption/r4-aes-128-eff-rebuilt-tree.pdf",
            env!("CARGO_MANIFEST_DIR")
        ))?);
        let mut options = OpenOptions::default();
        options.password = String::from("user");
        let document = Document::open(
            &Source::from_bytes(&source)?,
            Some(&ResourcePolicy::new(&limits)?),
            &options,
        )?;
        let data = || -> Result<Vec<u8>, PdfError> {
            let sink = Sink::in_memory(&MemorySinkOptions::default())?;
            let mut stream = StreamDataOptions::default();
            stream.id.number = 6;
            stream.decode = true;
            document.stream_data(&sink, &stream)?;
            sink.take_bytes()
        };
        let failed = data().err().map(|error| error.code());
        let mut seven = ObjectOptions::default();
        seven.id.number = 7;
        let object = document.object(&seven)?.into_bytes();
        Ok((failed, object, data().map_err(|error| error.code())))
    };
    assert_eq!(
        read().map_err(|error| error.to_string()),
        Ok((
            Some(ErrorCode::LimitExceeded),
            b"(Seven)".to_vec(),
            Err(ErrorCode::LimitExceeded)
        ))
    );
}

/// A rebuild after open keeps the embedded files the table names (ISO 32000-2:2020, 7.5.4, 7.6.3,
/// 7.6.6, 7.11.4).
///
/// `EFF` decrypts untyped stream 6, which the table's file specification 5 names, to `Attached
/// file`; reading object 8, whose table entry is wrong, rebuilds the table, which keeps that file
/// specification, not the later one naming untyped stream 7: `EFF` still decrypts stream 6, and
/// stream 7, of no embedded file, is not `EFF`'s `Later file`: `StmF`, AESV2, takes it, and its 10
/// bytes hold no 16-byte initialization vector.
///
/// # Panics
///
/// If a call fails or a read differs.
#[test]
fn a_rebuild_keeps_the_embedded_files_the_table_names() {
    /// Stream 6, object 8, stream 6 again, and whether stream 7 reads as `Later file`.
    type Found = (Vec<u8>, Vec<u8>, Vec<u8>, bool);
    let read = || -> Result<Found, Box<dyn Error>> {
        let mut source = BytesSourceOptions::default();
        source.bytes = Arc::new(fs::read(format!(
            "{}/../tests/corpus/encryption/r4-aes-128-eff-rebuilt.pdf",
            env!("CARGO_MANIFEST_DIR")
        ))?);
        let mut options = OpenOptions::default();
        options.password = String::from("user");
        let document = Document::open(&Source::from_bytes(&source)?, None, &options)?;
        let data = |number| -> Result<Vec<u8>, PdfError> {
            let sink = Sink::in_memory(&MemorySinkOptions::default())?;
            let mut stream = StreamDataOptions::default();
            stream.id.number = number;
            stream.decode = true;
            document.stream_data(&sink, &stream)?;
            sink.take_bytes()
        };
        let mut eight = ObjectOptions::default();
        eight.id.number = 8;
        let before = data(6)?;
        let object = document.object(&eight)?.into_bytes();
        let after = data(6)?;
        let later = data(7).is_ok_and(|bytes| bytes == b"Later file");
        Ok((before, object, after, later))
    };
    assert_eq!(
        read().map_err(|error| error.to_string()),
        Ok((
            b"Attached file".to_vec(),
            b"(Eight)".to_vec(),
            b"Attached file".to_vec(),
            false
        ))
    );
}

/// A rebuild refused past the decoded limit is not done again (ISO 32000-2:2020, 7.5.4, 7.5.7).
///
/// Object 4's entry gives object 1's offset; object stream 5 decodes to 256 KiB, past a decoded
/// limit of 64 KiB. Each of three reads of object 4 fails `LimitExceeded`; the second and third
/// serve at most 64 KiB each.
///
/// # Panics
///
/// If a read differs or serves more.
#[test]
fn a_rebuild_past_the_decoded_limit_is_not_done_again() {
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(REFUSED);
    let found = reads(
        refusing(STRINGS.end().saturating_add(1)),
        &limits,
        &[4, 4, 4],
    );
    assert!(refused_again(found.as_deref()), "{found:?}");
}

/// A rebuild refused past the object limit is not done again (ISO 32000-2:2020, 7.5.4).
///
/// The table lists objects 0 to 5 and opens under an object limit of 1,000; the rebuild finds the
/// 2,000 string objects past it. Each of three reads of object 4 fails `LimitExceeded`; the second
/// and third serve at most 64 KiB each.
///
/// # Panics
///
/// If a read differs or serves more.
#[test]
fn a_rebuild_past_the_object_limit_is_not_done_again() {
    let mut limits = ResourcePolicyOptions::default();
    limits.object_limit = Some(1000);
    let found = reads(refusing(6), &limits, &[4, 4, 4]);
    assert!(refused_again(found.as_deref()), "{found:?}");
}

/// A rebuild that failed `Io` is done again once the source reads (ISO 32000-2:2020, 7.5.4).
///
/// Object 4's entry gives object 1's offset; the source fails reads inside object 3 during the
/// first read of object 4, which fails `Io`, then reads, and object 4 reads `(four)`.
///
/// # Panics
///
/// If a read differs.
#[test]
fn a_rebuild_that_failed_io_is_done_again() {
    let filler = format!("({})", "x".repeat(FILLER)).into_bytes();
    let bytes = misplaced(
        &[
            (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
            (2, b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec()),
            (3, filler),
            (4, b"(four)".to_vec()),
        ],
        5,
    );
    let length = u64::try_from(bytes.len()).unwrap_or_default();
    let failing = Arc::new(Failing {
        armed: AtomicBool::new(false),
        at: length.saturating_sub(length.checked_div(4).unwrap_or_default()),
        file: Counting {
            bytes,
            served: AtomicU64::new(0),
        },
    });
    let read_at: Arc<dyn ReadAt> = Arc::<Failing>::clone(&failing);
    let found = through(&read_at, &ResourcePolicyOptions::default())
        .map(|document| {
            let mut options = ObjectOptions::default();
            options.id.number = 4;
            failing.armed.store(true, Ordering::Relaxed);
            let first = document.object(&options).map_err(|error| error.code());
            failing.armed.store(false, Ordering::Relaxed);
            [
                first,
                document.object(&options).map_err(|error| error.code()),
            ]
        })
        .map_err(|error| error.code());
    assert_eq!(
        found,
        Ok([Err(ErrorCode::Io), Ok(String::from("(four)"))]),
        "failing, then reading"
    );
}

/// A table wrong about both pages, rebuilt while they are counted, gives each count and the saved
/// file the 2 pages `Kids` names (ISO 32000-2:2020, 7.5.4, 7.7.3.2).
///
/// # Panics
///
/// If a call fails, a page count differs or the saved file warns.
#[test]
fn a_rebuild_while_counting_keeps_the_count() {
    let name = "rebuild-during-count-mutated.pdf";
    let counts = corpus(name)
        .and_then(|bytes| {
            let document = open(bytes, false)?;
            Ok([document.page_count()?, document.page_count()?])
        })
        .map_err(|error| error.to_string());
    assert_eq!(counts, Ok([2; 2]), "{name}");
    saves(name, 2);
}

/// An object whose table entry is right reads after a refused rebuild (ISO 32000-2:2020, 7.5.4).
///
/// Object 4's entry is wrong and its rebuild fails past the decoded limit; string object 100 then
/// reads.
///
/// # Panics
///
/// If a read differs.
#[test]
fn a_right_table_entry_reads_after_a_refused_rebuild() {
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = Some(REFUSED);
    let found = reads(
        refusing(STRINGS.end().saturating_add(1)),
        &limits,
        &[4, 100],
    )
    .map(|reads| reads.into_iter().map(|(read, _)| read).collect::<Vec<_>>());
    assert_eq!(
        found,
        Ok(vec![
            Err(ErrorCode::LimitExceeded),
            Ok(String::from("(string 100)"))
        ]),
        "object 4, then 100"
    );
}

/// A stream in stream data whose `Length` ends at a later stream's `endstream` hides nothing past
/// the data: object 4 between them is read (ISO 32000-2:2020, 7.3.8.1, 7.5.4).
///
/// # Panics
///
/// If object 4 differs.
#[test]
fn a_stream_in_stream_data_hides_nothing_past_that_data() {
    let after = "\nendstream\nendobj\n4 0 obj\n(real)\nendobj\n7 0 obj\n<< /Length 1 >>\nstream\nx";
    let inner = format!(
        "11 0 obj\n<< /Length {} >>\nstream\ny",
        after.len().saturating_add(1)
    );
    let bytes = outer(&format!(
        "5 0 obj\n<< /Length {} >>\nstream\n{inner}{after}\nendstream\nendobj\n",
        inner.len()
    ));
    assert_eq!(read(bytes, 4), Ok(String::from("(real)")));
}

/// A rebuild under each memory budget from 1 byte to 2 KiB fails `BudgetExceeded` or takes
/// cross-reference stream 9 as the trailer, not the catalog found by scanning (ISO 32000-2:2020,
/// 7.5.5, 7.5.8).
///
/// # Panics
///
/// If the file cannot be read or a budget gives another outcome.
#[test]
fn a_trailer_past_the_budget_fails_the_open_or_is_taken() {
    let wrong = corpus("trailer-over-budget.pdf").map(|bytes| {
        (1..=BUDGET)
            .map(|budget| (budget, taken(bytes.clone(), budget)))
            .find(|outcome| {
                !matches!(
                    &outcome.1,
                    Err(ErrorCode::BudgetExceeded) | Ok((false, Err(ErrorCode::BudgetExceeded)))
                ) && !matches!(&outcome.1, Ok((false, Ok(title))) if title == "New")
            })
    });
    assert_eq!(wrong.map_err(|error| error.to_string()), Ok(None));
}

/// A rebuild under a 2 KiB memory budget fails `BudgetExceeded` on a trailer whose direct `Root`
/// it cannot hold, rather than take the older trailer (ISO 32000-2:2020, 7.5.5).
///
/// # Panics
///
/// If the file cannot be read or the code differs.
#[test]
fn a_trailer_root_past_the_budget_fails_the_open() {
    let code = corpus("trailer-root-over-budget.pdf")
        .map(|bytes| budgeted(bytes, BUDGET).err().as_ref().map(PdfError::code));
    assert_eq!(
        code.map_err(|error| error.to_string()),
        Ok(Some(ErrorCode::BudgetExceeded))
    );
}

/// A rebuild under the default policy takes cross-reference stream 9 as the trailer: its `Info`
/// gives the title `New` (ISO 32000-2:2020, 7.5.8, 14.3.3).
///
/// # Panics
///
/// If a call fails or the title differs.
#[test]
fn a_trailer_within_the_budget_gives_its_info() {
    let title = corpus("trailer-over-budget.pdf").and_then(|bytes| {
        let info = open(bytes, false)?.info_dictionary()?;
        Ok(info.title)
    });
    assert_eq!(
        title.map_err(|error| error.to_string()),
        Ok(String::from("New"))
    );
}

/// Without a trailer, an encryption dictionary stops the catalog search before any object stream
/// is decoded: two streams over the decoded limit in all open (ISO 32000-2:2020, 7.6.1).
///
/// # Panics
///
/// If the open fails.
#[test]
fn an_encrypted_file_without_a_trailer_decodes_no_object_stream() {
    let code = streams(2, true).err().as_ref().map(PdfError::code);
    assert_eq!(code, None);
}

/// Counting the pages of an object stream damaged right after its members reads at most twice the
/// bytes of the same stream undamaged (ISO 32000-2:2020, 7.5.7, 7.7.3.2; RFC 1951, 3.2.3).
///
/// A file of no `xref`: objects 3 on, a chain of [`NODES`] page tree nodes, are in an object
/// stream whose stored block ends either the data or, not last, before a reserved block.
///
/// # Panics
///
/// If the damaged stream reads more.
#[test]
fn an_object_stream_damaged_after_its_members_reads_as_an_undamaged_one() {
    let (mut pairs, mut members) = (Vec::new(), Vec::new());
    for number in 3..NODES.saturating_add(3) {
        pairs.extend(format!("{number} {} ", members.len()).bytes());
        members.extend(
            format!(
                "<< /Type /Pages /Parent {} 0 R /Kids [{} 0 R] /Count 1 >>\n",
                number.saturating_sub(1),
                number.saturating_add(1)
            )
            .bytes(),
        );
    }
    let whole = stored(&[pairs.as_slice(), &members].concat());
    let mut reserved = whole
        .get(..whole.len().saturating_sub(4))
        .unwrap_or_default()
        .to_vec();
    // The block's header loses BFINAL; the Adler-32 gives way to a reserved block, BFINAL set.
    if let Some(last) = reserved.get_mut(2) {
        *last = 0;
    }
    reserved.push(7);
    let [undamaged, damaged] = [whole, reserved].map(|data| {
        let page = NODES.saturating_add(3);
        let mut out = format!(
            "%PDF-1.7\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n\
             2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n\
             {page} 0 obj\n<< /Type /Page /Parent {} 0 R /MediaBox [0 0 612 792] >>\nendobj\n\
             {} 0 obj\n<< /Type /ObjStm /N {NODES} /First {} /Filter /FlateDecode /Length {} >>\n\
             stream\n",
            page.saturating_sub(1),
            page.saturating_add(1),
            pairs.len(),
            data.len()
        )
        .into_bytes();
        out.extend_from_slice(&data);
        out.extend_from_slice(b"\nendstream\nendobj\ntrailer\n<< /Root 1 0 R >>\n");
        served(out, |document| drop(document.page_count()))
    });
    assert!(
        damaged <= undamaged.saturating_mul(2),
        "{undamaged} bytes, then {damaged}"
    );
}

/// A rebuild under a memory budget below an object stream's 4,096-byte string fails the open
/// `BudgetExceeded` rather than leave out its members (ISO 32000-2:2020, 7.5.4, 7.5.7).
///
/// # Panics
///
/// If the file cannot be read or the code differs.
#[test]
fn an_object_stream_past_the_budget_fails_the_open() {
    let code = corpus("object-stream-over-budget.pdf")
        .map(|bytes| budgeted(bytes, BUDGET).err().as_ref().map(PdfError::code));
    assert_eq!(
        code.map_err(|error| error.to_string()),
        Ok(Some(ErrorCode::BudgetExceeded))
    );
}

/// A rebuild under the default policy gives that object stream's members: page 4 and `(five)`
/// (ISO 32000-2:2020, 7.5.4, 7.5.7).
///
/// # Panics
///
/// If a call fails or an object or the page count differs.
#[test]
fn an_object_stream_within_the_budget_gives_its_members() {
    let found = corpus("object-stream-over-budget.pdf").and_then(|bytes| {
        let document = open(bytes, false)?;
        Ok((members(&document), document.page_count()?))
    });
    assert!(
        matches!(
            &found,
            Ok(([Ok(four), Ok(five)], 1)) if four.starts_with("<< /Type /Page ") && five == "(five)"
        ),
        "{:?}",
        found.map_err(|error| error.to_string())
    );
}

/// An object stream whose data is no Flate data is left out, under a 2 KiB memory budget and the
/// default policy: objects 4 and 5 are null (ISO 32000-2:2020, 7.4.4, 7.5.7).
///
/// # Panics
///
/// If the file cannot be read, an open fails or an object differs.
#[test]
fn an_undecodable_object_stream_is_left_out_under_a_budget() {
    let found = corpus("object-stream-not-flate.pdf").map(|bytes| {
        [budgeted(bytes.clone(), BUDGET), open(bytes, false)].map(|opened| {
            opened
                .map(|document| members(&document))
                .map_err(|error| error.code())
        })
    });
    let null = Ok([Ok(String::from("null")), Ok(String::from("null"))]);
    assert_eq!(
        found.map_err(|error| error.to_string()),
        Ok([null.clone(), null]),
        "2 KiB, then the default policy"
    );
}

/// An object that cannot be parsed is saved as null (ISO 32000-2:2020, 7.3.10).
///
/// Page 3's `X`, object 5, no dictionary, is so saved without `allow_loss` by a save and by each
/// split part's, each warning that it cites 7.3.10 for object 5; the saved file opens strict without
/// warnings, of its 1 page, whose `X` is null (7.3.7).
///
/// # Errors
///
/// If a call fails, no part is made, a warning is missing or a saved file differs.
#[test]
fn an_unparsable_object_is_saved_as_null() -> Result<(), Box<dyn Error>> {
    let document = open(corpus("object-unparsable.pdf")?, false)?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(document.save(&sink, None, &SaveOptions::default())?);
    nulled(&document, &document, sink.take_bytes()?)?;
    let source = open(corpus("object-unparsable.pdf")?, false)?;
    let mut options = SplitOptions::default();
    options.by = SplitBy::Pages;
    options.count = 1;
    let parts = source.split(&options)?;
    let mut made = 0_u32;
    while let Some(part) = parts.next()? {
        let written = Sink::in_memory(&MemorySinkOptions::default())?;
        drop(part.save(&written, None, &SaveOptions::default())?);
        nulled(&source, &part, written.take_bytes()?)?;
        made = made.saturating_add(1);
    }
    if made == 1 {
        Ok(())
    } else {
        Err(format!("{made} parts").into())
    }
}

/// Opens `bytes` leniently under a memory budget of `budget` bytes.
///
/// # Errors
///
/// If the open fails.
fn budgeted(bytes: Vec<u8>, budget: u64) -> Result<Document, PdfError> {
    let mut limits = ResourcePolicyOptions::default();
    limits.memory_budget = Some(budget);
    limited(bytes, &limits)
}

/// The bytes of `name` under `tests/corpus/repair`.
///
/// # Errors
///
/// If the file cannot be read.
fn corpus(name: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    Ok(fs::read(format!(
        "{}/../tests/corpus/repair/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))?)
}

/// A content stream the end of the file cuts, raw or under `FlateDecode`, saves: the saved file
/// opens strict without warnings, of 1 page (ISO 32000-2:2020, 7.3.8.2).
///
/// # Panics
///
/// If a call fails, a page count differs or the saved file warns.
#[test]
fn cut_streams_save() {
    for name in ["stream-cut.pdf", "stream-cut-flate.pdf"] {
        saves(name, 1);
    }
}

/// A file cut before its `xref` keyword and one cut inside its cross-reference table read, render
/// and warn that they took catalog 4 (ISO 32000-2:2020, 7.5.5).
///
/// # Panics
///
/// If a call fails or the pages or warnings differ.
#[test]
fn files_cut_before_or_inside_the_xref_table_read_and_render() {
    for name in ["cut-before-xref.pdf", "cut-in-xref.pdf"] {
        let found = read_and_render(name, 2).map_err(|error| error.to_string());
        assert_eq!(found, Ok(()), "{name}");
    }
}

/// A header starting within the first 1,048,576 bytes opens with a warning at its offset; one
/// starting at byte 1,048,576 fails `InvalidHeader`, strict or not (ISO 32000-2:2020, 7.5.2).
///
/// # Panics
///
/// If the pages, warnings or codes differ.
#[test]
fn header_within_a_mebibyte_opens_and_a_later_one_fails() {
    let found = opened(INSIDE).map_err(|error| error.to_string());
    let warning = (
        String::from("ISO 32000-2:2020, 7.5.2"),
        None,
        u64::try_from(INSIDE).ok(),
    );
    assert!(
        matches!(&found, Ok((1, warnings)) if warnings.contains(&warning)),
        "within: {found:?}"
    );
    let beyond = [false, true].map(|strict| {
        open(late(BOUND, 0), strict)
            .err()
            .as_ref()
            .map(PdfError::code)
    });
    assert_eq!(
        beyond,
        [Some(ErrorCode::InvalidHeader); 2],
        "beyond, lenient then strict"
    );
}

/// A file of one page after `lead` bytes of `x` and a header followed by `blanks` spaces, its
/// offsets counted from the first byte (ISO 32000-2:2020, 7.5.4).
fn late(lead: usize, blanks: usize) -> Vec<u8> {
    let mut out = vec![b'x'; lead];
    out.extend_from_slice(b"%PDF-1.7");
    out.resize(out.len().saturating_add(blanks), b' ');
    out.push(b'\n');
    let bodies = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>",
    ];
    let mut offsets = Vec::new();
    for (number, body) in (1_u32..).zip(bodies) {
        offsets.push(out.len());
        out.extend(format!("{number} 0 obj\n{body}\nendobj\n").bytes());
    }
    let start = out.len();
    out.extend_from_slice(b"xref\n0 4\n0000000000 65535 f \n");
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    out.extend(format!("trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").bytes());
    out
}

/// Opens `bytes` leniently under `limits`.
///
/// # Errors
///
/// If the open fails.
fn limited(bytes: Vec<u8>, limits: &ResourcePolicyOptions) -> Result<Document, PdfError> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(bytes);
    Document::open(
        &Source::from_bytes(&source)?,
        Some(&ResourcePolicy::new(limits)?),
        &OpenOptions::default(),
    )
}

/// Objects 4 and 5 of `document`.
fn members(document: &Document) -> [Result<String, ErrorCode>; 2] {
    [4, 5].map(|number| {
        let mut options = ObjectOptions::default();
        options.id.number = number;
        document.object(&options).map_err(|error| error.code())
    })
}

/// `%PDF-1.7`, then `objects` and a cross-reference table of `size` entries, each at its object's
/// offset or free, but object 4 at object 1's (ISO 32000-2:2020, 7.5.4).
fn misplaced(objects: &[(u32, Vec<u8>)], size: u32) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = BTreeMap::new();
    for &(number, ref body) in objects {
        let _replaced = offsets.insert(number, out.len());
        out.extend(format!("{number} 0 obj\n").bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let start = out.len();
    out.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").bytes());
    for number in 1..size {
        let at = offsets.get(&if number == 4 { 1 } else { number });
        out.extend(
            at.map_or_else(
                || String::from("0000000000 00000 f \n"),
                |offset| format!("{offset:010} 00000 n \n"),
            )
            .bytes(),
        );
    }
    out.extend(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").bytes(),
    );
    out
}

/// Checks the save of `saved`, `source` or a part of it, to `bytes`.
///
/// `source` or `saved` warns citing ISO 32000-2:2020, 7.3.10 for object 5, and `bytes` opens strict
/// without warnings, of 1 page whose `X` is null: absent, null or a reference to null (7.3.7,
/// 7.3.10).
///
/// # Errors
///
/// If a call fails, the warning is missing, or the saved file warns or differs.
fn nulled(source: &Document, saved: &Document, bytes: Vec<u8>) -> Result<(), Box<dyn Error>> {
    let mut found = warnings(source)?;
    found.extend(warnings(saved)?);
    if !found
        .iter()
        .any(|&(ref clause, number, _)| clause == "ISO 32000-2:2020, 7.3.10" && number == Some(5))
    {
        return Err(format!("warnings {found:?}").into());
    }
    let reopened = open(bytes, true)?;
    let count = reopened.page_count()?;
    let mut options = ObjectOptions::default();
    options.id = reopened.page(&PageOptions::default())?.id()?;
    let page = reopened.object(&options)?;
    let mut tokens = page
        .split_whitespace()
        .skip_while(|&token| token != "/X")
        .skip(1);
    let null = match (tokens.next(), tokens.next(), tokens.next()) {
        (None | Some("null"), _, _) => true,
        (Some(number), Some(generation), Some("R")) => {
            options.id.number = number.parse()?;
            options.id.generation = generation.parse()?;
            reopened.object(&options)? == "null"
        }
        _ => false,
    };
    let left = warnings(&reopened)?;
    if (count, null, left.is_empty()) == (1, true, true) {
        Ok(())
    } else {
        Err(format!("{count} pages, page {page}, warnings {left:?}").into())
    }
}

/// Objects in stream data that crosses a 64 KiB read are not read, one before the read's end nor
/// one after: object 4 is the file's own (ISO 32000-2:2020, 7.3.8.1, 7.5.4).
///
/// # Panics
///
/// If object 4 differs.
#[test]
fn objects_in_stream_data_past_a_read_are_not_read() {
    let embedded = "4 0 obj\n(embedded)\nendobj\n";
    let data = format!("{embedded}{}{embedded}", " ".repeat(EDGE));
    let bytes = outer(&format!(
        "4 0 obj\n(real)\nendobj\n5 0 obj\n<< /Length {} >>\nstream\n{data}\nendstream\nendobj\n",
        data.len()
    ));
    assert_eq!(read(bytes, 4), Ok(String::from("(real)")));
}

/// Opens `bytes`, strict or not.
///
/// # Errors
///
/// If the open fails.
fn open(bytes: Vec<u8>, strict: bool) -> Result<Document, PdfError> {
    let mut source = BytesSourceOptions::default();
    source.bytes = Arc::new(bytes);
    let mut options = OpenOptions::default();
    options.strict = strict;
    Document::open(&Source::from_bytes(&source)?, None, &options)
}

/// Opening `late(lead)` leniently: its page count and warnings.
///
/// # Errors
///
/// The error of the first call that fails.
fn opened(lead: usize) -> Result<(u32, Vec<Warning>), Box<dyn Error>> {
    let document = open(late(lead, 0), false)?;
    let count = document.page_count()?;
    Ok((count, warnings(&document)?))
}

/// A file of no `xref`: catalog 1, page tree 2 and page 3, then `rest` and a trailer of `Root` 1.
fn outer(rest: &str) -> Vec<u8> {
    let tree = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>",
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    for (number, body) in (1_u32..).zip(tree) {
        out.extend(format!("{number} 0 obj\n{body}\nendobj\n").bytes());
    }
    out.extend(format!("{rest}trailer\n<< /Root 1 0 R >>\n").bytes());
    out
}

/// Object `number` of `bytes` opened leniently.
///
/// # Errors
///
/// If the open or read fails.
fn read(bytes: Vec<u8>, number: u32) -> Result<String, ErrorCode> {
    let mut options = ObjectOptions::default();
    options.id.number = number;
    open(bytes, false)
        .and_then(|document| document.object(&options))
        .map_err(|error| error.code())
}

/// Checks that `name`, opened leniently, has `pages` pages, each found and rendered (failing
/// `CapabilityMissing` without rendering built in), and a warning citing ISO 32000-2:2020, 7.5.5
/// for catalog 4.
///
/// # Errors
///
/// The error of the first call that fails, a count other than `pages`, a page rendered otherwise or
/// no such warning.
fn read_and_render(name: &str, pages: u32) -> Result<(), Box<dyn Error>> {
    let document = open(corpus(name)?, false)?;
    let count = document.page_count()?;
    if count != pages {
        return Err(format!("{count} pages").into());
    }
    let expected = if cfg!(feature = "rendering") {
        Ok(())
    } else {
        Err(ErrorCode::CapabilityMissing)
    };
    for index in 0..pages {
        let mut options = PageOptions::default();
        options.index = index;
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        let rendered = document
            .page(&options)?
            .render(&sink, None, &RenderOptions::default())
            .map_err(|error| error.code());
        if rendered != expected {
            return Err(format!("page {index}: {rendered:?}").into());
        }
    }
    let found = warnings(&document)?;
    if found.iter().any(|&(ref clause, number, _)| {
        clause == "ISO 32000-2:2020, 7.5.5" && number == Some(CATALOG)
    }) {
        Ok(())
    } else {
        Err(format!("warnings {found:?}").into())
    }
}

/// Each read of objects `numbers` in turn of `bytes`, opened leniently under `limits` through a
/// counting source: its result and the bytes it served.
///
/// # Errors
///
/// If the open fails.
fn reads(
    bytes: Vec<u8>,
    limits: &ResourcePolicyOptions,
    numbers: &[u32],
) -> Result<Vec<Read>, ErrorCode> {
    let counting = Arc::new(Counting {
        bytes,
        served: AtomicU64::new(0),
    });
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(&counting);
    let document = through(&read_at, limits).map_err(|error| error.code())?;
    Ok(numbers
        .iter()
        .map(|&number| {
            let _before = counting.served.swap(0, Ordering::Relaxed);
            let mut options = ObjectOptions::default();
            options.id.number = number;
            let read = document.object(&options).map_err(|error| error.code());
            (read, counting.served.load(Ordering::Relaxed))
        })
        .collect())
}

/// Whether all reads failed `LimitExceeded`, the later ones serving at most [`REREAD`] bytes.
fn refused_again(reads: Result<&[Read], &ErrorCode>) -> bool {
    reads.is_ok_and(|all| {
        all.iter()
            .all(|read| read.0 == Err(ErrorCode::LimitExceeded))
            && all.iter().skip(1).all(|read| read.1 <= REREAD)
    })
}

/// The issue's file behind a table of `size` entries (ISO 32000-2:2020, 7.5.4, 7.5.7).
///
/// Catalog 1, an empty page tree 2, `(four)` as object 4 at object 1's offset, object stream 5
/// decoding to 256 KiB of spaces and string objects [`STRINGS`].
fn refusing(size: u32) -> Vec<u8> {
    let data = stored(&vec![b' '; 0x4_0000]);
    let head = format!(
        "<< /Type /ObjStm /N 1 /First 0 /Filter /FlateDecode /Length {} >>\nstream\n",
        data.len()
    );
    let mut objects = vec![
        (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2, b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec()),
        (4, b"(four)".to_vec()),
        (5, [head.as_bytes(), &data, b"\nendstream"].concat()),
    ];
    objects.extend(STRINGS.map(|number| (number, format!("(string {number})").into_bytes())));
    misplaced(&objects, size)
}

/// Each repaired file, opened leniently, saved and reopened strict, keeps its pages and has no
/// warnings (ISO 32000-2:2020, 7.5).
///
/// # Panics
///
/// If a call fails, a page count differs or the saved file warns.
#[test]
fn repaired_files_saved_open_strict_without_warnings() {
    for name in REPAIRED {
        let found = resaved(name).map_err(|error| error.to_string());
        assert!(
            matches!(&found, Ok((before, after, warnings)) if before == after && warnings.is_empty()),
            "{name}: {found:?}"
        );
    }
}

/// `name` opened leniently, then saved and reopened strict: the page count of each, and the
/// warnings of the second.
///
/// # Errors
///
/// The error of the first call that fails.
fn resaved(name: &str) -> Result<(u32, u32, Vec<Warning>), Box<dyn Error>> {
    let document = open(corpus(name)?, false)?;
    let before = document.page_count()?;
    let sink = Sink::in_memory(&MemorySinkOptions::default())?;
    drop(document.save(&sink, None, &SaveOptions::default())?);
    let saved = open(sink.take_bytes()?, true)?;
    let after = saved.page_count()?;
    Ok((before, after, warnings(&saved)?))
}

/// Checks that `name`, opened leniently, has `pages` pages, and saved, opens strict without
/// warnings, of as many.
///
/// # Panics
///
/// If a call fails, a page count differs or the saved file warns.
fn saves(name: &str, pages: u32) {
    let found = resaved(name).map_err(|error| error.to_string());
    assert_eq!(found, Ok((pages, pages, Vec::new())), "{name}");
}

/// The bytes read of `bytes` opened leniently under the default policy, then given to `then` if
/// the open succeeds.
fn served(bytes: Vec<u8>, then: impl FnOnce(&Document)) -> u64 {
    let counting = Arc::new(Counting {
        bytes,
        served: AtomicU64::new(0),
    });
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(&counting);
    if let Ok(document) = Source::from_read_at(&read_at, &ReadAtSourceOptions::default())
        .and_then(|source| Document::open(&source, None, &OpenOptions::default()))
    {
        then(&document);
    }
    counting.served.load(Ordering::Relaxed)
}

/// Files whose page tree root's second kid is missing, free or no dictionary save: the saved file
/// opens strict without warnings, of the 2 pages left (ISO 32000-2:2020, 7.7.3.2).
///
/// # Panics
///
/// If a call fails, a page count differs or the saved file warns.
#[test]
fn skipped_kids_save() {
    for name in ["kid-absent.pdf", "kid-free.pdf", "kid-unparsable.pdf"] {
        saves(name, 2);
    }
}

/// A zlib stream of `data`, not empty, in stored blocks (RFC 1950, 2.2 and 8.2; RFC 1951,
/// 3.2.4).
fn stored(data: &[u8]) -> Vec<u8> {
    let pair = |value: u16| {
        [value.checked_rem(256), value.checked_div(256)].map(|byte| {
            byte.and_then(|part| u8::try_from(part).ok())
                .unwrap_or_default()
        })
    };
    let mut out = vec![0x78, 0x01];
    let mut blocks = data.chunks(usize::from(u16::MAX)).peekable();
    while let Some(block) = blocks.next() {
        out.push(u8::from(blocks.peek().is_none()));
        let length = u16::try_from(block.len()).unwrap_or_default();
        out.extend(pair(length));
        out.extend(pair(!length));
        out.extend_from_slice(block);
    }
    let sums = data.iter().fold((1_u32, 0_u32), |(low, high), &byte| {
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
    for sum in [sums.1, sums.0] {
        out.extend(pair(u16::try_from(sum).unwrap_or_default()).iter().rev());
    }
    out
}

/// A file of no trailer, an encryption dictionary if `encrypted`, and `count` object streams, each
/// of one dictionary over half of [`DECODED`] bytes, opened leniently under that decoded limit.
///
/// # Errors
///
/// If the open fails.
fn streams(count: u32, encrypted: bool) -> Result<Document, PdfError> {
    let mut out = b"%PDF-1.7\n".to_vec();
    for number in 1..=count {
        let pairs = format!("{number} 0 ");
        let data = format!("{pairs}<<{}>>", " ".repeat(DECODED >> 1_u32));
        let stream = number.saturating_add(count);
        let keys = format!(
            "/Type /ObjStm /N 1 /First {} /Length {}",
            pairs.len(),
            data.len()
        );
        out.extend(
            format!("{stream} 0 obj\n<< {keys} >>\nstream\n{data}\nendstream\nendobj\n").bytes(),
        );
    }
    if encrypted {
        out.extend_from_slice(b"99 0 obj\n<< /Filter /Standard /U <00> >>\nendobj\n");
    }
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = u64::try_from(DECODED).ok();
    limited(out, &limits)
}

/// Opening a file of no `xref` reads streams sharing one indirect `Length` in linear time
/// (ISO 32000-2:2020, 7.3.8.2, 7.5.4).
///
/// Each is object 5; their `Length` names a string 10 bytes per stream long: of `2n` streams it reads at most 2.5
/// times the bytes it reads of `n`.
///
/// # Panics
///
/// If the bytes read grow faster.
#[test]
fn streams_sharing_an_indirect_length_are_read_linearly() {
    let [small, large] = [UNENDED, UNENDED.saturating_mul(2)].map(|count| {
        let streams = "5 0 obj\n<< /Length 4 0 R >>\nstream\nx\nendstream\nendobj\n".repeat(count);
        let length = "x".repeat(count.saturating_mul(10));
        served(
            outer(&format!("{streams}4 0 obj\n({length})\nendobj\n")),
            |_| (),
        )
    });
    assert!(
        large.saturating_mul(2) <= small.saturating_mul(5),
        "{small} bytes, then {large}"
    );
}

/// Strict opening fails `Malformed` for bytes before the header, 4,000 of them or nearly
/// 1,048,576 (ISO 32000-2:2020, 7.5.2).
///
/// # Panics
///
/// If a code differs.
#[test]
fn strict_refuses_bytes_before_the_header() {
    let codes =
        [LEAD, INSIDE].map(|lead| open(late(lead, 0), true).err().as_ref().map(PdfError::code));
    assert_eq!(
        codes,
        [Some(ErrorCode::Malformed); 2],
        "4,000, then nearly 1 MiB"
    );
}

/// `bytes` opened leniently under a memory budget of `budget` bytes: whether it warns that it found
/// catalog 1 by scanning (ISO 32000-2:2020, 7.5.5), and the title of its `Info` or the code that
/// read failed.
///
/// # Errors
///
/// The code of the open or warnings, if either fails.
fn taken(bytes: Vec<u8>, budget: u64) -> Result<(bool, Result<String, ErrorCode>), ErrorCode> {
    let document = budgeted(bytes, budget).map_err(|error| error.code())?;
    let scanned = warnings(&document)
        .map_err(|error| error.code())?
        .iter()
        .any(|&(ref clause, number, _)| clause == "ISO 32000-2:2020, 7.5.5" && number == Some(1));
    let title = document.info_dictionary().map(|info| info.title);
    Ok((scanned, title.map_err(|error| error.code())))
}

/// Without a trailer, a byte both the member and the catalog search decode counts once
/// (ISO 32000-2:2020, 7.5.7).
///
/// An object stream of 600 spaces before its pairs opens under a decoded limit of 1,000.
///
/// # Panics
///
/// If the open fails.
#[test]
fn the_catalog_search_counts_once_what_the_member_search_decoded() {
    let pairs = format!("{}1 0 ", " ".repeat(600));
    let data = format!("{pairs}<< >>");
    let keys = format!(
        "/Type /ObjStm /N 1 /First {} /Length {}",
        pairs.len(),
        data.len()
    );
    let out = format!("%PDF-1.7\n2 0 obj\n<< {keys} >>\nstream\n{data}\nendstream\nendobj\n");
    let mut limits = ResourcePolicyOptions::default();
    limits.decoded_limit = u64::try_from(DECODED).ok();
    let code = limited(out.into_bytes(), &limits)
        .err()
        .as_ref()
        .map(PdfError::code);
    assert_eq!(code, None);
}

/// Without a trailer, the catalog search decodes object streams up to the decoded limit in all:
/// one stream of over half of it opens, two fail `LimitExceeded` (ISO 32000-2:2020, 7.5.7).
///
/// # Panics
///
/// If a code differs.
#[test]
fn the_catalog_search_decodes_at_most_the_decoded_limit_in_all() {
    let codes = [1, 2].map(|count| streams(count, false).err().as_ref().map(PdfError::code));
    assert_eq!(
        codes,
        [None, Some(ErrorCode::LimitExceeded)],
        "one stream, then two"
    );
}

/// Without a trailer, an object nested past the depth limit fails the open `LimitExceeded`.
///
/// # Panics
///
/// If the code differs.
#[test]
fn the_catalog_search_passes_on_a_limit_exceeded() {
    let mut out = b"%PDF-1.7\n1 0 obj\n<< /A ".to_vec();
    out.extend([b'['; 8]);
    out.extend([b']'; 8]);
    out.extend_from_slice(b" >>\nendobj\n");
    let mut limits = ResourcePolicyOptions::default();
    limits.depth_limit = Some(4);
    let code = limited(out, &limits).err().as_ref().map(PdfError::code);
    assert_eq!(code, Some(ErrorCode::LimitExceeded));
}

/// Without a trailer, the catalog search skips a damaged object, a damaged member before the
/// catalog in its object stream and an object stream a later member replaces (ISO 32000-2:2020,
/// 7.5.7).
///
/// # Panics
///
/// If the page count differs.
#[test]
fn the_catalog_search_skips_damaged_data() {
    let mut out = b"%PDF-1.7\n".to_vec();
    let objects = [
        "1 0 obj\n<< /Type /Pages /Kids [2 0 R] /Count 1 >>\nendobj\n",
        "2 0 obj\n<< /Type /Page /Parent 1 0 R /MediaBox [0 0 612 792] >>\nendobj\n",
        "3 0 obj\n<< /A ) >>\nendobj\n",
    ];
    out.extend(objects.concat().bytes());
    for (stream, count, data) in [
        (7_u32, 1_u32, "8 0 << >>"),
        (
            4,
            3,
            "5 0 7 11 6 17 << /B ) >> << >> << /Type /Catalog /Pages 1 0 R >>",
        ),
    ] {
        let first = data.find('<').unwrap_or_default();
        let keys = format!(
            "/Type /ObjStm /N {count} /First {first} /Length {}",
            data.len()
        );
        out.extend(
            format!("{stream} 0 obj\n<< {keys} >>\nstream\n{data}\nendstream\nendobj\n").bytes(),
        );
    }
    let pages = open(out, false).and_then(|document| document.page_count());
    assert_eq!(pages.map_err(|error| error.code()), Ok(1));
}

/// Opens `read_at` leniently under `limits`.
///
/// # Errors
///
/// If the open fails.
fn through(
    read_at: &Arc<dyn ReadAt>,
    limits: &ResourcePolicyOptions,
) -> Result<Document, PdfError> {
    Document::open(
        &Source::from_read_at(read_at, &ReadAtSourceOptions::default())?,
        Some(&ResourcePolicy::new(limits)?),
        &OpenOptions::default(),
    )
}

/// `count` objects from `first` on, each an object stream dictionary whose string never ends
/// (ISO 32000-2:2020, 7.3.4.2, 7.5.7).
fn unended(first: usize, count: usize) -> Vec<u8> {
    (first..first.saturating_add(count))
        .flat_map(|number| format!("{number} 0 obj\n<< /Type /ObjStm /A (\n").into_bytes())
        .collect()
}

/// Opening a file of no `xref` reads unended object stream dictionaries in linear time
/// (ISO 32000-2:2020, 7.5.4, 7.5.7).
///
/// Of `2n` such dictionaries it reads at most 2.5 times the bytes it reads of `n`.
///
/// # Panics
///
/// If the bytes read grow faster.
#[test]
fn unended_object_stream_dictionaries_are_read_linearly() {
    let [small, large] = [UNENDED, UNENDED.saturating_mul(2)].map(|count| {
        let mut out = b"%PDF-1.7\n".to_vec();
        out.extend(unended(1, count));
        served(out, |_| ())
    });
    assert!(
        large.saturating_mul(2) <= small.saturating_mul(5),
        "{small} bytes, then {large}"
    );
}

/// Each warning `document` recorded: its clause, object number and offset.
///
/// # Errors
///
/// The error of the first call that fails.
fn warnings(document: &Document) -> Result<Vec<Warning>, PdfError> {
    let warnings = document.warnings()?;
    let mut found = Vec::new();
    while let Some(deviation) = warnings.next()? {
        found.push((deviation.clause, deviation.object_number, deviation.offset));
    }
    Ok(found)
}
