//! Conversion through the public API, where the conformance suite cannot reach.

#[cfg(feature = "conversion")]
extern crate alloc;

#[cfg(feature = "conversion")]
use alloc::sync::Arc;
#[cfg(feature = "conversion")]
use core::error::Error;
#[cfg(feature = "conversion")]
use core::mem;
#[cfg(feature = "conversion")]
use std::fs;
#[cfg(feature = "conversion")]
use std::io;
#[cfg(feature = "conversion")]
use std::sync::{Mutex, Once, PoisonError};

#[cfg(feature = "conversion")]
use starlightpdf::arrange::InsertBlankPageOptions;
#[cfg(feature = "conversion")]
use starlightpdf::document::{Document, OpenOptions, PageOptions};
#[cfg(feature = "conversion")]
use starlightpdf::extract::{BlockUnit, BlocksOptions, ConvertToOptions, OutputFormat};
#[cfg(feature = "conversion")]
use starlightpdf::input::{BytesSourceOptions, Source};
#[cfg(feature = "conversion")]
use starlightpdf::output::{Append, AppendSinkOptions, MemorySinkOptions, Sink};
#[cfg(feature = "conversion")]
use starlightpdf::progress::Progress;
use starlightpdf::{Capability, capabilities};
#[cfg(feature = "conversion")]
use starlightpdf::{ErrorCode, PdfError};

/// A sink that, on its first write, inserts a page at the start of its document.
#[cfg(feature = "conversion")]
struct Editor {
    /// The document edited.
    document: Document,
    /// Set once the page is inserted.
    edited: Once,
}

#[cfg(feature = "conversion")]
impl Append for Editor {
    fn append(&self, _bytes: &[u8]) -> io::Result<()> {
        let mut result = Ok(());
        self.edited.call_once(|| {
            let mut options = InsertBlankPageOptions::default();
            options.index = Some(0);
            result = self.document.insert_blank_page(&options).map(drop);
        });
        result.map_err(io::Error::other)
    }
}

/// What reached the sink or the progress callback, in order.
#[cfg(feature = "conversion")]
#[derive(Debug)]
enum Event {
    /// Bytes appended.
    Bytes(Vec<u8>),
    /// A progress call's done.
    Done(u64),
}

/// A sink and progress callback logging to one list.
#[cfg(feature = "conversion")]
#[derive(Default)]
struct Log(Mutex<Vec<Event>>);

#[cfg(feature = "conversion")]
impl Log {
    /// Adds `event`.
    fn push(&self, event: Event) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
    }
}

#[cfg(feature = "conversion")]
impl Append for Log {
    fn append(&self, bytes: &[u8]) -> io::Result<()> {
        self.push(Event::Bytes(bytes.to_vec()));
        Ok(())
    }
}

#[cfg(feature = "conversion")]
impl Progress for Log {
    fn update(&self, done: u64, _total: u64) -> bool {
        self.push(Event::Done(done));
        true
    }
}

/// An edit made while `convert_to` writes fails it `StaleHandle`, here one made as the HTML head is
/// written (handles ADR).
///
/// # Errors
///
/// If a call fails otherwise or the conversion does not fail `StaleHandle`.
#[cfg(feature = "conversion")]
#[test]
fn an_edit_during_conversion_fails_stale_handle() -> Result<(), Box<dyn Error>> {
    let document = corpus("convert/pages.pdf")?;
    let append: Arc<dyn Append> = Arc::new(Editor {
        document: document.clone(),
        edited: Once::new(),
    });
    let sink = Sink::from_append(&append, &AppendSinkOptions::default())?;
    let mut options = ConvertToOptions::default();
    options.format = OutputFormat::Html;
    let converted = document.convert_to(&sink, None, &options);
    if converted.as_ref().err().map(PdfError::code) != Some(ErrorCode::StaleHandle) {
        return Err(format!("converted: {converted:?}").into());
    }
    Ok(())
}

/// `capabilities` lists `Conversion` exactly where it is built in
/// (.architecture-decisions/packaging-capabilities-and-versions.md).
///
/// # Panics
///
/// If the listing of `Conversion` differs from the build.
#[test]
fn capabilities_list_conversion() {
    assert_eq!(
        capabilities().contains(&Capability::Conversion),
        cfg!(feature = "conversion"),
        "capabilities"
    );
}

/// Markdown of mark-free files is, in order, each page's paragraphs as `blocks` gives them.
///
/// A heading of level n is n `#` and a space (`CommonMark` 0.31.2, 4.2); blocks are one empty line
/// apart (4.9).
///
/// # Errors
///
/// If a call fails or the Markdown differs.
#[cfg(feature = "conversion")]
#[test]
fn convert_writes_the_paragraphs_blocks_gives() -> Result<(), Box<dyn Error>> {
    for relative in ["convert/pages.pdf", "blocks/headings.pdf"] {
        let document = corpus(relative)?;
        let mut unit = BlocksOptions::default();
        unit.unit = BlockUnit::Paragraph;
        let mut lines = Vec::new();
        for index in 0..document.page_count()? {
            let mut at = PageOptions::default();
            at.index = index;
            let blocks = document.page(&at)?.blocks(&unit)?;
            while let Some(block) = blocks.next()? {
                let marks = "#".repeat(usize::from(block.heading));
                lines.push(if marks.is_empty() {
                    block.text
                } else {
                    format!("{marks} {}", block.text)
                });
            }
        }
        let expected = if lines.is_empty() {
            String::new()
        } else {
            format!("{}\n", lines.join("\n\n"))
        };
        let sink = Sink::in_memory(&MemorySinkOptions::default())?;
        let mut options = ConvertToOptions::default();
        options.format = OutputFormat::Markdown;
        document.convert_to(&sink, None, &options)?;
        if String::from_utf8(sink.take_bytes()?)? != expected {
            return Err(format!(
                "{relative}: Markdown is not the paragraphs, expected {expected:?}"
            )
            .into());
        }
    }
    Ok(())
}

/// The corpus file `relative`, opened.
///
/// # Errors
///
/// When the file cannot be read or opened.
#[cfg(feature = "conversion")]
fn corpus(relative: &str) -> Result<Document, Box<dyn Error>> {
    let mut options = BytesSourceOptions::default();
    options.bytes = Arc::new(fs::read(format!(
        "{}/../tests/corpus/{relative}",
        env!("CARGO_MANIFEST_DIR")
    ))?);
    let source = Source::from_bytes(&options)?;
    Ok(Document::open(&source, None, &OpenOptions::default())?)
}

/// The whole of page 1's text reaches the sink before the progress call telling page 2 done, the
/// call whose done is 2.
///
/// # Errors
///
/// If a call fails, no call tells page 2 done, or page 1's text is not all written before it.
#[cfg(feature = "conversion")]
#[test]
fn page_one_reaches_the_sink_before_progress_is_told_page_two() -> Result<(), Box<dyn Error>> {
    let log = Arc::new(Log::default());
    let append: Arc<dyn Append> = Arc::<Log>::clone(&log);
    let sink = Sink::from_append(&append, &AppendSinkOptions::default())?;
    let progress: &dyn Progress = &*log;
    let mut options = ConvertToOptions::default();
    options.format = OutputFormat::Text;
    corpus("convert/pages.pdf")?.convert_to(&sink, Some(progress), &options)?;
    drop(sink);
    let events = mem::take(&mut *log.0.lock().unwrap_or_else(PoisonError::into_inner));
    let told = events
        .iter()
        .position(|event| matches!(*event, Event::Done(2)))
        .ok_or("no progress call tells page 2 done")?;
    let mut before = Vec::new();
    for event in events.get(..told).unwrap_or_default() {
        if let Event::Bytes(ref bytes) = *event {
            before.extend_from_slice(bytes);
        }
    }
    if !before.starts_with(b"Head\n\nFirst line\nsecond one\n\nLast words\n") {
        return Err(format!("written before page 2 is told: {before:?}").into());
    }
    Ok(())
}
