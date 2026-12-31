//! What a document keeps between calls, with and without a `cache_limit`.

extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use core::error::Error;
use core::fmt::Write as _;
use core::ops::Range;
use core::sync::atomic::{AtomicU64, Ordering};
use std::io;
use std::sync::OnceLock;

use starlightpdf::PdfError;
use starlightpdf::document::{Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::forms::FieldKind;
use starlightpdf::input::{BytesSourceOptions, ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};
use starlightpdf::progress::Progress;
use starlightpdf_memory::{Made, big_endian, dropped, pdf, retained};

/// Most bytes the document may hold under [`LIMIT`]: 1.5 MiB.
const BOUND: usize = 0x18_0000;

/// Choices of each dropdown.
const CHOICES: usize = 5_000;

/// The dropdowns.
const DROPDOWNS: usize = 20;

/// The first page of the last 60 of 103 object streams: 43 streams hold 8,600 objects, 422 before the pages and 8
/// arrays among them.
const KEPT_FROM: u32 = 8_170;

/// The cache limit: 1 MiB.
const LIMIT: u64 = 0x10_0000;

/// Objects of each object stream.
const MEMBERS: usize = 200;

/// Pages of each node.
const NODE: usize = 50;

/// The pages.
const PAGES: u32 = 20_000;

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

/// A progress whose first report opens documents, counts their pages and drops them.
struct Opening {
    /// How many.
    count: usize,
    /// The bytes they still hold.
    held: OnceLock<Result<usize, PdfError>>,
    /// Their resource policy.
    policy: ResourcePolicy,
    /// Their file.
    source: Source,
}

impl Progress for Opening {
    fn update(&self, _done: u64, _total: u64) -> bool {
        self.held
            .get_or_init(|| {
                let (opened, held) = retained(|| {
                    (0..self.count).try_for_each(|_| {
                        Document::open(&self.source, Some(&self.policy), &OpenOptions::default())?
                            .page_count()
                            .map(drop)
                    })
                });
                opened.map(|()| held)
            })
            .is_ok()
    }
}

/// Under a `cache_limit` of [`LIMIT`], [`file`]'s document, all its pages counted and looked up and all its fields
/// read, holds at most [`BOUND`], whether its dropdowns' choices differ or not.
///
/// # Errors
///
/// If a call fails, pages or choices are missing, or the document holds more.
#[test]
fn a_cache_limit_of_1_mib_holds_at_most_1_5_mib() -> Result<(), Box<dyn Error>> {
    for distinct in [true, false] {
        let mut bytes = BytesSourceOptions::default();
        bytes.bytes = Arc::new(file(distinct)?);
        let source = Source::from_bytes(&bytes)?;
        let mut limits = ResourcePolicyOptions::default();
        limits.cache_limit = Some(LIMIT);
        let policy = ResourcePolicy::new(&limits)?;
        let (made, held) = retained(|| -> Result<_, PdfError> {
            let document = Document::open(&source, Some(&policy), &OpenOptions::default())?;
            let found = (read_pages(&document)?, read_fields(&document)?);
            Ok((document, found))
        });
        let (_document, found) = made?;
        if found != (PAGES, DROPDOWNS) || held > BOUND {
            return Err(format!(
                "distinct choices {distinct}: pages and dropdowns {found:?}, {held} bytes held"
            )
            .into());
        }
    }
    Ok(())
}

/// Documents opened and dropped while a save runs hold nothing more the more there are.
///
/// # Errors
///
/// If a call fails, or 10 documents hold more than 2.
#[test]
fn documents_dropped_while_a_call_runs_keep_nothing() -> Result<(), Box<dyn Error>> {
    let mut bytes = BytesSourceOptions::default();
    bytes.bytes = Arc::new(file(false)?);
    let mut limits = ResourcePolicyOptions::default();
    limits.cache_limit = Some(LIMIT);
    let held = |count| -> Made<usize> {
        let opening = Opening {
            count,
            held: OnceLock::new(),
            policy: ResourcePolicy::new(&limits)?,
            source: Source::from_bytes(&bytes)?,
        };
        let outer = Document::open(&opening.source, None, &OpenOptions::default())?;
        let _report = outer.save(&dropped()?, Some(&opening), &SaveOptions::default())?;
        Ok(opening.held.into_inner().ok_or("no progress")??)
    };
    let (few, many) = (held(2)?, held(10)?);
    if many > few {
        return Err(format!("2 documents hold {few} bytes, 10 hold {many}").into());
    }
    Ok(())
}

/// A file of [`PAGES`] pages in nodes of [`NODE`], each with a content stream, and [`DROPDOWNS`] dropdowns of
/// [`CHOICES`] choices, each in an array of its own, no choice in two if `distinct` (ISO 32000-2:2020, 12.7.5.4).
///
/// All but the streams lie in object streams of [`MEMBERS`] objects, an array after each 1,000 pages, behind a
/// cross-reference stream (7.5.7, 7.5.8).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn file(distinct: bool) -> Made<Vec<u8>> {
    let pages = usize::try_from(PAGES)?;
    // The catalog is object 1, the root 2; then come the nodes, dropdowns, arrays, pages and content streams.
    let nodes = 3_usize;
    let dropdowns = pages.div_ceil(NODE).saturating_add(nodes);
    let arrays = dropdowns.saturating_add(DROPDOWNS);
    let leaves = arrays.saturating_add(DROPDOWNS);
    let contents = leaves.saturating_add(pages);
    let holders = contents.saturating_add(pages);
    let list = |from: usize, count: usize| -> String {
        (from..from.saturating_add(count))
            .map(|number| format!("{number} 0 R "))
            .collect::<Vec<_>>()
            .concat()
    };
    let fields = list(dropdowns, DROPDOWNS);
    let mut members = vec![
        (
            1,
            format!("<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [{fields}] >> >>"),
        ),
        (
            2,
            format!(
                "<< /Type /Pages /Kids [{}] /Count {PAGES} /MediaBox [0 0 100 100] /Resources << >> >>",
                list(nodes, dropdowns.saturating_sub(nodes))
            ),
        ),
    ];
    for (number, first) in (nodes..).zip((leaves..contents).step_by(NODE)) {
        let kids = list(first, NODE);
        members.push((
            number,
            format!("<< /Type /Pages /Parent 2 0 R /Kids [{kids}] /Count {NODE} >>"),
        ));
    }
    for (number, array) in (dropdowns..).zip(arrays..leaves) {
        members.push((
            number,
            format!(
                "<< /FT /Ch /Ff 131072 /T (d{number}) /Opt {array} 0 R /Type /Annot /Subtype /Widget \
                 /Rect [0 0 10 10] /P {leaves} 0 R >>"
            ),
        ));
    }
    let mut widgets = format!(" /Annots [{fields}]");
    let each = pages.div_ceil(DROPDOWNS);
    for (index, array) in (arrays..leaves).enumerate() {
        let before = index.saturating_mul(each);
        for page in before..before.saturating_add(each) {
            let node = nodes.saturating_add(page.checked_div(NODE).ok_or("a node")?);
            let content = contents.saturating_add(page);
            members.push((
                leaves.saturating_add(page),
                format!("<< /Type /Page /Parent {node} 0 R /Contents {content} 0 R{widgets} >>"),
            ));
            widgets.clear();
        }
        let first = if distinct {
            index.saturating_mul(CHOICES)
        } else {
            0
        };
        let choices: Vec<_> = (first..first.saturating_add(CHOICES))
            .map(|choice| format!("({choice:05})"))
            .collect();
        members.push((array, format!("[{}]", choices.concat())));
    }
    packed(&members, contents..holders)
}

/// Looks up the pages of `document` from `from` to before `to`.
///
/// # Errors
///
/// If one cannot be looked up.
fn look_up(document: &Document, from: u32, to: u32) -> Result<(), PdfError> {
    let mut options = PageOptions::default();
    for index in from..to {
        options.index = index;
        drop(document.page(&options)?);
    }
    Ok(())
}

/// A file of `members`, by number, catalog 1 first, in object streams of [`MEMBERS`], after content streams numbered
/// `streams`, behind a cross-reference stream (ISO 32000-2:2020, 7.5.7, 7.5.8).
///
/// # Errors
///
/// Never in practice: on a number out of range.
fn packed(members: &[(usize, String)], streams: Range<usize>) -> Made<Vec<u8>> {
    let mut bodies = Vec::new();
    for number in streams.clone() {
        bodies.push((number, pdf::stream("", b"0 0 10 10 re f")));
    }
    // Each entry: type, offset or object stream, generation or index (7.5.8.3).
    let mut rows = BTreeMap::from([(0, [0, 0, 0, 0, 0, 0xFF, 0xFF])]);
    let entry = |kind: u8, value: usize, last: u8| {
        let [one, two, three, four] = big_endian(value);
        [kind, one, two, three, four, 0, last]
    };
    for (holder, held) in (streams.end..).zip(members.chunks(MEMBERS)) {
        let mut index = String::new();
        let mut data = String::new();
        for (place, &(number, ref member)) in (0_u8..).zip(held) {
            write!(index, "{number} {} ", data.len())?;
            data.push_str(member);
            data.push(' ');
            let _none = rows.insert(number, entry(2, holder, place));
        }
        let entries = format!("/Type /ObjStm /N {} /First {}", held.len(), index.len());
        let stream = pdf::stream(&entries, [index, data].concat().as_bytes());
        bodies.push((holder, stream));
    }
    let mut bytes = b"%PDF-1.7\n".to_vec();
    for (number, body) in bodies {
        let _none = rows.insert(number, entry(1, bytes.len(), 0));
        bytes.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        bytes.extend(body);
        bytes.extend_from_slice(b"\nendobj\n");
    }
    let (table, start) = (rows.len(), bytes.len());
    let _none = rows.insert(table, entry(1, start, 0));
    let entries = format!("/Type /XRef /Size {} /W [1 4 2] /Root 1 0 R", rows.len());
    let data = rows.into_values().collect::<Vec<_>>().concat();
    bytes.extend_from_slice(format!("{table} 0 obj\n").as_bytes());
    bytes.extend(pdf::stream(&entries, &data));
    bytes.extend_from_slice(format!("\nendobj\nstartxref\n{start}\n%%EOF\n").as_bytes());
    Ok(bytes)
}

/// Reads every field of `document`; the dropdowns of [`CHOICES`] choices.
///
/// # Errors
///
/// If a field cannot be read.
fn read_fields(document: &Document) -> Result<usize, PdfError> {
    let fields = document.fields()?;
    let mut found = 0_usize;
    while let Some(field) = fields.next()? {
        let info = field.info()?;
        if info.kind == FieldKind::Dropdown && info.choices.len() == CHOICES {
            found = found.saturating_add(1);
        }
    }
    Ok(found)
}

/// Counts the pages of `document`, then looks each up; the count.
///
/// # Errors
///
/// If the pages cannot be counted or one looked up.
fn read_pages(document: &Document) -> Result<u32, PdfError> {
    let count = document.page_count()?;
    look_up(document, 0, count)?;
    Ok(count)
}

/// Without a `cache_limit`, [`file`]'s document keeps its object streams and choices.
///
/// Today it keeps 64 object streams of 4 MiB in all: once all pages are looked up, the first three, which hold all but
/// pages, and, one spare, the last 60, so looking up their pages reads nothing (ISO 32000-2:2020, 7.5.7). Reading the
/// fields adds at least each distinct choice's 5 bytes, pointer and length: more than its arrays in object streams.
///
/// # Errors
///
/// If a call fails, pages or choices are missing, or the document keeps less.
#[test]
fn without_a_cache_limit_a_document_keeps_its_object_streams() -> Result<(), Box<dyn Error>> {
    let counting = Arc::new(Counting {
        bytes: file(true)?,
        read: AtomicU64::new(0),
    });
    let read_at: Arc<dyn ReadAt> = Arc::<Counting>::clone(&counting);
    let document = Document::open(
        &Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?,
        Some(&ResourcePolicy::new(&ResourcePolicyOptions::default())?),
        &OpenOptions::default(),
    )?;
    let pages = read_pages(&document)?;
    let first = counting.read.swap(0, Ordering::Relaxed);
    look_up(&document, KEPT_FROM, PAGES)?;
    let again = counting.read.load(Ordering::Relaxed);
    let (dropdowns, held) = retained(|| read_fields(&document));
    let found = (pages, dropdowns?);
    let least = size_of::<&str>()
        .saturating_add(5)
        .saturating_mul(CHOICES)
        .saturating_mul(DROPDOWNS);
    if found == (PAGES, DROPDOWNS) && first > 0 && again == 0 && held >= least {
        Ok(())
    } else {
        Err(format!(
            "pages and dropdowns {found:?}, bytes read first {first}, then {again}, {held} of {least} bytes held by \
             the fields"
        )
        .into())
    }
}
