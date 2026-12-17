//! Damaged files other readers open: a late header, a lost trailer (ISO 32000-2:2020, 7.5.2,
//! 7.5.5).

extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;
use core::sync::atomic::{AtomicU64, Ordering};
use std::{fs, io};

use starlightpdf::document::{Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::input::{BytesSourceOptions, ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::objects::ObjectOptions;
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;
use starlightpdf::{ErrorCode, PdfError};

/// The issue's bound: a header starting this many bytes in or later is not searched for.
const BOUND: usize = 1024 * 1024;

/// The generator's catalog of `cut-before-xref.pdf`, `cut-in-xref.pdf` and `lost-xref-stream.pdf`.
const CATALOG: u32 = 4;

/// The decoded limit `streams` opens under.
const DECODED: usize = 1000;

/// Where a header starts 10 bytes before a 64 KiB read ends.
const EDGE: usize = 0x1_0000 - 10;

/// Where the last header within the bound starts.
const INSIDE: usize = BOUND - 1;

/// Bytes before the header of `late-header.pdf`.
const LEAD: usize = 4000;

/// Each repaired file.
const REPAIRED: [&str; 5] = [
    "late-header.pdf",
    "cut-before-xref.pdf",
    "cut-in-xref.pdf",
    "lost-xref-stream.pdf",
    "two-catalogs.pdf",
];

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
