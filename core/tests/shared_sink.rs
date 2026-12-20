//! Calls sharing one sink: a call on a sink in use fails `Busy` and writes nothing, and so does
//! taking its bytes. The first call is held in progress by its progress callback, or for
//! `stream_data`, which takes none, by a read of its source, while the second runs; complete output
//! is that of the call alone on a fresh sink.

extern crate alloc;

#[path = "support/pdf.rs"]
pub mod pdf;

use alloc::sync::{Arc, Weak};
use core::ops::Deref;
use core::panic::AssertUnwindSafe;
use std::fs;
use std::io::{self, ErrorKind};
use std::panic;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;

use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{CreateOptions, Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::input::{ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::objects::StreamDataOptions;
use starlightpdf::output::{FileSinkOptions, MemorySinkOptions, Sink};
use starlightpdf::progress::Progress;
use starlightpdf::rendering::RenderOptions;
use starlightpdf::{ErrorCode, PdfError};

/// Pages enough that a save writes bytes to its sink before its first report past 0.
const PAGES: u16 = 3000;

/// The length of the stream `stream_data` writes.
const STREAM_LENGTH: usize = 0x4_0000;

/// A call that writes to a sink.
#[derive(Clone, Copy)]
enum Call<'doc> {
    /// Renders the first page.
    Render(&'doc Document),
    /// Saves.
    Save(&'doc Document),
    /// Writes the stored data of object 4, read from a source that can hold it.
    StreamData(&'doc Document, &'doc Held),
}

/// Holds the call that reaches it until released.
struct Gate {
    /// The least progress at which the call is held.
    from: u64,
    /// Whether the call goes on once released; else it is cancelled.
    proceed: bool,
    /// Told once the call is held; dropped once the call ends.
    reached: Mutex<Option<Sender<()>>>,
    /// Ends, by a message or its sender dropped, the hold.
    release: Mutex<Receiver<()>>,
}

impl Gate {
    /// Tells that the call is held, then holds it until released, once; whether it goes on.
    fn pass(&self) -> bool {
        let reached = lock(&self.reached).take();
        if let Some(sender) = reached
            && sender.send(()).is_ok()
        {
            let _released = lock(&self.release).recv().is_ok();
        }
        self.proceed
    }
}

impl Progress for Gate {
    fn update(&self, done: u64, _total: u64) -> bool {
        done < self.from || self.pass()
    }
}

/// A file read from memory whose reads past `from` pass the gate set.
struct Held {
    /// The file.
    bytes: Vec<u8>,
    /// The offset past which a read passes the gate.
    from: usize,
    /// The gate, while a call is to be held.
    gate: Mutex<Option<Weak<Gate>>>,
}

impl ReadAt for Held {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let start = usize::try_from(offset).map_err(io::Error::other)?;
        let end = start.saturating_add(buffer.len()).min(self.bytes.len());
        if end > self.from {
            let gate = lock(&self.gate).take().and_then(|weak| weak.upgrade());
            if gate.is_some_and(|found| !found.pass()) {
                return Err(io::Error::from(ErrorKind::Interrupted));
            }
        }
        let read = self.bytes.get(start..end).unwrap_or_default();
        buffer
            .get_mut(..read.len())
            .ok_or_else(|| io::Error::from(ErrorKind::InvalidInput))?
            .copy_from_slice(read);
        Ok(read.len())
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.bytes.len()).map_err(io::Error::other)
    }
}

/// Panics at a call's first report past 0.
struct Panics;

impl Progress for Panics {
    fn update(&self, done: u64, _total: u64) -> bool {
        if done > 0 {
            panic::resume_unwind(Box::new(()));
        }
        true
    }
}

/// A directory removed when dropped.
struct Scratch(PathBuf);

impl Deref for Scratch {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _removed = fs::remove_dir_all(&self.0);
    }
}

/// Takes its sink's bytes at a call's first report past 0.
struct Taker {
    /// The sink.
    sink: Sink,
    /// What taking gave.
    taken: Mutex<Option<Result<Vec<u8>, PdfError>>>,
}

impl Progress for Taker {
    fn update(&self, done: u64, _total: u64) -> bool {
        let mut taken = lock(&self.taken);
        if done > 0 && taken.is_none() {
            *taken = Some(self.sink.take_bytes());
        }
        true
    }
}

/// A call on a file sink in use fails `Busy`, writes nothing and renames nothing: the target keeps
/// its earlier content while the first call runs and after it is cancelled.
///
/// # Errors
///
/// If a call ends otherwise or the target or its directory changes.
#[test]
fn a_busy_call_leaves_the_target_file_as_it_was() -> Result<(), String> {
    let (one, two) = (blank(1)?, blank(2)?);
    let dir = scratch("busy")?;
    let target = dir.join("out.pdf");
    let earlier = b"earlier content".to_vec();
    fs::write(&target, &earlier).map_err(|error| error.to_string())?;
    let sink = file_sink(&target)?;
    let (first, during) = overlap(Call::Save(&one), &sink, (false, 0), || {
        let second = outcome(run(Call::Save(&two), &sink, None));
        Ok((second, read(&target)?))
    })?;
    ensure(
        during.0 == ErrorCode::Busy.name(),
        &format!("second call: {}, not busy", during.0),
    )?;
    ensure(during.1 == earlier, "the target changed while busy")?;
    ensure(
        first == ErrorCode::Cancelled.name(),
        &format!("first call: {first}, not cancelled"),
    )?;
    ensure(read(&target)? == earlier, "the target changed")?;
    ensure(listing(&dir)? == ["out.pdf"], "files left")
}

/// A call held in progress on a sink makes a call on a clone of it fail `Busy`, for a file and a
/// memory sink.
///
/// # Errors
///
/// If the clone is not the same sink.
#[test]
fn a_clone_is_the_same_sink() -> Result<(), String> {
    let (one, two) = (blank(1)?, blank(2)?);
    let dir = scratch("clone")?;
    for sink in [file_sink(&dir.join("out.pdf"))?, memory()?] {
        let _ended = busy_during(Call::Save(&one), Call::Save(&two), &sink, &sink.clone())?;
    }
    Ok(())
}

/// The documents with `pages` blank pages.
///
/// # Errors
///
/// If a call fails.
fn blank(pages: u16) -> Result<Document, String> {
    let document =
        Document::create(None, &CreateOptions::default()).map_err(|error| failure(&error))?;
    for _ in 0..pages {
        drop(
            document
                .insert_blank_page(&InsertBlankPageOptions::default())
                .map_err(|error| failure(&error))?,
        );
    }
    Ok(document)
}

/// While `first` is held in progress on `sink`, `second` on `other` fails `Busy`; then `first` goes
/// on. Returns its outcome.
///
/// # Errors
///
/// If `second` does not fail `Busy`.
fn busy_during(
    first: Call<'_>,
    second: Call<'_>,
    sink: &Sink,
    other: &Sink,
) -> Result<&'static str, String> {
    let (ended, busy) = overlap(first, sink, (true, 0), || {
        Ok(outcome(run(second, other, None)))
    })?;
    ensure(
        busy == ErrorCode::Busy.name(),
        &format!("second call: {busy}, not busy"),
    )?;
    Ok(ended)
}

/// What `sink` holds: the file at `file`, else its bytes in memory.
///
/// # Errors
///
/// When the file cannot be read or the sink is not in memory.
fn bytes(sink: &Sink, file: Option<&Path>) -> Result<Vec<u8>, String> {
    file.map_or_else(|| sink.take_bytes().map_err(|error| failure(&error)), read)
}

/// After a call failed `Busy` and after one failed otherwise, the next call on that file sink
/// writes its complete output.
///
/// # Errors
///
/// If a call ends otherwise or the file is not the last call's complete output.
#[test]
fn calls_one_after_another_work_after_a_busy_or_failed_call() -> Result<(), String> {
    let (empty, one, two) = (blank(0)?, blank(1)?, blank(2)?);
    let dir = scratch("after")?;
    let target = dir.join("out.pdf");
    let sink = file_sink(&target)?;
    let _ended = busy_during(Call::Save(&one), Call::Save(&two), &sink, &sink)?;
    let after_busy = outcome(run(Call::Save(&two), &sink, None));
    ensure(after_busy == "ok", &format!("after busy: {after_busy}"))?;
    ensure(
        read(&target)? == expected(Call::Save(&two))?,
        "after busy: not complete",
    )?;
    let failed = outcome(run(Call::Save(&empty), &sink, None));
    ensure(
        failed == ErrorCode::InvalidArgument.name(),
        &format!("no pages: {failed}"),
    )?;
    let after_failed = outcome(run(Call::Save(&one), &sink, None));
    ensure(
        after_failed == "ok",
        &format!("after failed: {after_failed}"),
    )?;
    ensure(
        read(&target)? == expected(Call::Save(&one))?,
        "after failed: not complete",
    )
}

/// The data of the stream that `stream_data` writes.
fn data() -> Vec<u8> {
    b"0123456789"
        .iter()
        .copied()
        .cycle()
        .take(STREAM_LENGTH)
        .collect()
}

/// `Err(message)` unless `holds`.
///
/// # Errors
///
/// `message`, unless `holds`.
fn ensure(holds: bool, message: &str) -> Result<(), String> {
    if holds {
        Ok(())
    } else {
        Err(message.to_owned())
    }
}

/// What `call` writes alone to a fresh sink: the stream's data, known here, or the output of the
/// call alone.
///
/// # Errors
///
/// If a call fails.
fn expected(call: Call<'_>) -> Result<Vec<u8>, String> {
    if let Call::StreamData(..) = call {
        return Ok(data());
    }
    let sink = memory()?;
    run(call, &sink, None).map_err(|error| failure(&error))?;
    sink.take_bytes().map_err(|error| failure(&error))
}

/// An error's code and message.
fn failure(error: &PdfError) -> String {
    format!("{}: {error}", error.code().name())
}

/// A sink over the file `path`.
///
/// # Errors
///
/// When `path` is empty or cannot be resolved.
fn file_sink(path: &Path) -> Result<Sink, String> {
    let mut options = FileSinkOptions::default();
    options.file = path.to_path_buf();
    Sink::from_file(&options).map_err(|error| failure(&error))
}

/// While a `save` to a file sink is held in progress, a `save` of another document to it fails
/// `Busy`; the first succeeds and the file is its complete output.
///
/// # Errors
///
/// If a call ends otherwise or the file is not the first call's complete output.
#[test]
fn file_sink_in_use_fails_busy_and_keeps_the_complete_output() -> Result<(), String> {
    let (one, two) = (blank(1)?, blank(2)?);
    let dir = scratch("file")?;
    let target = dir.join("out.pdf");
    second_fails_busy(
        Call::Save(&one),
        Call::Save(&two),
        &file_sink(&target)?,
        Some(&target),
    )
}

/// The names of the entries of `dir`, sorted.
///
/// # Errors
///
/// When `dir` cannot be read.
fn listing(dir: &Path) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for found in fs::read_dir(dir).map_err(|error| error.to_string())? {
        let entry = found.map_err(|error| error.to_string())?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

/// `mutex` locked, even if poisoned.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A fresh memory sink.
///
/// # Errors
///
/// If making it fails.
fn memory() -> Result<Sink, String> {
    Sink::in_memory(&MemorySinkOptions::default()).map_err(|error| failure(&error))
}

/// While a `save` to a memory sink is held in progress, a `save` of another document to it fails
/// `Busy`; the first succeeds and the sink holds its complete output alone.
///
/// # Errors
///
/// If a call ends otherwise or the bytes are not the first call's complete output.
#[test]
fn memory_sink_in_use_fails_busy_and_holds_complete_outputs() -> Result<(), String> {
    let (one, two) = (blank(1)?, blank(2)?);
    let sink = memory()?;
    second_fails_busy(Call::Save(&one), Call::Save(&two), &sink, None)
}

/// `"ok"` or the name of `result`'s error code.
fn outcome(result: Result<(), PdfError>) -> &'static str {
    result.map_or_else(|error| error.code().name(), |()| "ok")
}

/// Runs `first` on `sink` in another thread, held at its first report from `from` while `during`
/// runs here; then lets it go on, or cancels it unless `proceed`.
///
/// Returns its outcome and `during`'s result.
///
/// # Errors
///
/// When `first` ends before it is held or panics, or `during` fails.
fn overlap<T, F>(
    first: Call<'_>,
    sink: &Sink,
    (proceed, from): (bool, u64),
    during: F,
) -> Result<(&'static str, T), String>
where
    F: FnOnce() -> Result<T, String>,
{
    let (reached, held) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let gate = Arc::new(Gate {
        from,
        proceed,
        reached: Mutex::new(Some(reached)),
        release: Mutex::new(released),
    });
    thread::scope(|scope| {
        // The gate, and with it `reached`, drops when the call ends, even by a panic.
        let running = scope.spawn(move || outcome(run(first, sink, Some(&gate))));
        let second = held
            .recv()
            .map_err(|_ended| String::from("the first call ended before it was held"))
            .and_then(|()| during());
        drop(release);
        let ended = running
            .join()
            .map_err(|_panic| String::from("the first call panicked"))?;
        Ok((ended, second?))
    })
}

/// A save of `document` to `sink` that panics past 0, its panic caught.
///
/// # Errors
///
/// If the save does not panic.
fn panicked_save(document: &Document, sink: &Sink) -> Result<(), String> {
    let ended = panic::catch_unwind(AssertUnwindSafe(|| {
        document.save(sink, Some(&Panics), &SaveOptions::default())
    }));
    ensure(ended.is_err(), "the save did not panic")
}

/// After a save to a file sink panics, its target keeps its earlier content and nothing is left
/// beside it.
///
/// # Errors
///
/// If the target changed or a file is left.
#[test]
fn panicked_save_leaves_no_file_beside_the_target() -> Result<(), String> {
    let document = blank(PAGES)?;
    let dir = scratch("panic")?;
    let target = dir.join("out.pdf");
    let earlier = b"earlier content".to_vec();
    fs::write(&target, &earlier).map_err(|error| error.to_string())?;
    panicked_save(&document, &file_sink(&target)?)?;
    let left = listing(&dir)?;
    ensure(left == ["out.pdf"], &format!("files left: {left:?}"))?;
    ensure(read(&target)? == earlier, "the target changed")
}

/// The bytes of the file at `path`.
///
/// # Errors
///
/// When the file cannot be read.
fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|error| format!("{}: {error}", path.display()))
}

/// Runs `call` on `sink`, held by `gate` if any.
///
/// # Errors
///
/// The call's error.
fn run(call: Call<'_>, sink: &Sink, gate: Option<&Arc<Gate>>) -> Result<(), PdfError> {
    let progress = gate.map(|found| -> &dyn Progress { &**found });
    match call {
        Call::Render(document) => document.page(&PageOptions::default())?.render(
            sink,
            progress,
            &RenderOptions::default(),
        ),
        Call::Save(document) => document
            .save(sink, progress, &SaveOptions::default())
            .map(drop),
        Call::StreamData(document, source) => {
            *lock(&source.gate) = gate.map(Arc::downgrade);
            let mut options = StreamDataOptions::default();
            options.id.number = 4;
            let written = document.stream_data(sink, &options);
            drop(lock(&source.gate).take());
            written
        }
    }
}

/// A save to a file sink after a save to it panicked writes what a save to a new sink writes.
///
/// # Errors
///
/// If the save fails or the file is anything else.
#[test]
fn save_after_a_panicked_save_writes_what_a_new_sink_gets() -> Result<(), String> {
    let document = blank(PAGES)?;
    let dir = scratch("after-panic")?;
    let target = dir.join("out.pdf");
    let sink = file_sink(&target)?;
    panicked_save(&document, &sink)?;
    let saved = outcome(run(Call::Save(&document), &sink, None));
    ensure(saved == "ok", &format!("save: {saved}"))?;
    let (got, complete) = (read(&target)?, expected(Call::Save(&document))?);
    ensure(
        got == complete,
        &format!(
            "{} bytes, not the {} a new sink gets",
            got.len(),
            complete.len()
        ),
    )
}

/// An empty directory for test `name`, unique to this process.
///
/// # Errors
///
/// When the directory cannot be emptied or made.
fn scratch(name: &str) -> Result<Scratch, String> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("shared-sink-{}-{name}", process::id()));
    match fs::remove_dir_all(&dir) {
        Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.to_string()),
        Ok(()) | Err(_) => {}
    }
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    Ok(Scratch(dir))
}

/// While `first` is held in progress on `sink`, `second` on it fails `Busy`; then `first` succeeds
/// and the sink, read from `file` if a file sink, holds `first`'s complete output.
///
/// # Errors
///
/// If a call ends otherwise or the sink holds anything else.
fn second_fails_busy(
    first: Call<'_>,
    second: Call<'_>,
    sink: &Sink,
    file: Option<&Path>,
) -> Result<(), String> {
    let complete = expected(first)?;
    let ended = busy_during(first, second, sink, sink)?;
    ensure(ended == "ok", &format!("first call: {ended}"))?;
    ensure(
        bytes(sink, file)? == complete,
        "the sink holds not the first call's complete output",
    )
}

/// `stream_data` and `render`, held in progress or called second, alone or with `save`: the
/// second call fails `Busy` and the sink holds the first's complete output.
///
/// # Errors
///
/// If a call ends otherwise or a sink holds anything else.
#[test]
fn stream_data_and_render_share_the_sink_with_save() -> Result<(), String> {
    let (one, two) = (blank(1)?, blank(2)?);
    let (source, other) = (streams()?, streams()?);
    let firsts = [
        ("render", Call::Render(&one)),
        ("save", Call::Save(&one)),
        ("stream_data", Call::StreamData(&source.0, &source.1)),
    ];
    let seconds = [
        ("render", Call::Render(&two)),
        ("save", Call::Save(&two)),
        ("stream_data", Call::StreamData(&other.0, &other.1)),
    ];
    for (held, first) in firsts {
        for (called, second) in seconds {
            let rendered = held == "render" || called == "render";
            if (held == "save" && called == "save") || (rendered && !cfg!(feature = "rendering")) {
                continue;
            }
            let sink = memory()?;
            second_fails_busy(first, second, &sink, None)
                .map_err(|error| format!("{called} during {held}: {error}"))?;
        }
    }
    Ok(())
}

/// A document opened from a [`Held`] source whose object 4 is a stream of [`data()`], and its
/// source, whose reads of the stream's last bytes pass its gate.
///
/// # Errors
///
/// If opening fails.
fn streams() -> Result<(Document, Arc<Held>), String> {
    let stream = pdf::stream("", &data());
    let objects: [&[u8]; 4] = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 10] >>",
        &stream,
    ];
    let (bytes, offsets) = pdf::laid("1.7", "\r\n", &objects);
    let from = offsets
        .get(3)
        .map(|start| start.saturating_add(STREAM_LENGTH))
        .ok_or("no offset")?;
    let held = Arc::new(Held {
        bytes,
        from,
        gate: Mutex::new(None),
    });
    let read_at: Arc<dyn ReadAt> = Arc::<Held>::clone(&held);
    let source = Source::from_read_at(&read_at, &ReadAtSourceOptions::default())
        .map_err(|error| failure(&error))?;
    let document =
        Document::open(&source, None, &OpenOptions::default()).map_err(|error| failure(&error))?;
    Ok((document, held))
}

/// Taking a memory sink's bytes during a save to it, from the save's progress callback or from
/// another thread, fails `Busy`; taken after, they are the save's complete output.
///
/// # Errors
///
/// If a take or the save ends otherwise or the bytes are anything else.
#[test]
fn take_bytes_during_a_save_fails_busy_and_keeps_the_bytes() -> Result<(), String> {
    let document = blank(PAGES)?;
    let complete = expected(Call::Save(&document))?;
    let taker = Taker {
        sink: memory()?,
        taken: Mutex::new(None),
    };
    let saved = outcome(
        document
            .save(&taker.sink, Some(&taker), &SaveOptions::default())
            .map(drop),
    );
    ensure(saved == "ok", &format!("save: {saved}"))?;
    let early = lock(&taker.taken).take().ok_or("no report past 0")?;
    ensure(
        outcome(early.map(drop)) == ErrorCode::Busy.name(),
        "from the callback: not busy",
    )?;
    ensure(
        bytes(&taker.sink, None)? == complete,
        "from the callback: not the complete output",
    )?;
    let sink = memory()?;
    let (ended, during) = overlap(Call::Save(&document), &sink, (true, 1), || {
        Ok(outcome(sink.take_bytes().map(drop)))
    })?;
    ensure(ended == "ok", &format!("save: {ended}"))?;
    ensure(
        during == ErrorCode::Busy.name(),
        &format!("from another thread: {during}, not busy"),
    )?;
    ensure(
        bytes(&sink, None)? == complete,
        "from another thread: not the complete output",
    )
}
