# Rust

What is specific to the Rust crate `starlightpdf`.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
writeln!(io::stdout(), "pages: {}", document.page_count()?)?;
```

Needs Rust 1.100.1 or newer; your crate may use any edition. The crate forbids `unsafe` code. Install it from git: see [Installation](/docs/installation#rust).

## Features

| Feature      | Default | What it adds                                                                                                                                                                                                                           |
| ------------ | ------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `rendering`  | Yes     | Rendering, text blocks and spans, adding fonts, drawing and editing text, applying redactions, image and colour work and font subsetting on save; the JPEG, CCITT, JBIG2 and JPEG 2000 decoders; font programs; bundled fallback fonts |
| `conversion` | Yes     | `Document::convert_to`; needs `rendering`                                                                                                                                                                                              |
| `work-count` | No      | `work_spent`, `compress_steps`, `ResourcePolicyOptions::work_limit`. Tests only, outside semver                                                                                                                                        |

```toml
[dependencies]
starlightpdf = { git = "https://github.com/Martin-Carlsson/StarlightPDF", default-features = false }
```

Without `rendering`, those calls fail `CapabilityMissing`. See [Installation](/docs/installation#rendering).

## Modules

Items live in modules named after their area: `document`, `page`, `input` (sources), `output` (sinks), `limits`, `progress`, `annotations`, `arrange`, `navigation`, `metadata`, `objects`, `rendering`, `security`, `compliance` and more. The crate root holds `PdfError`, `ErrorCode`, `Capability`, `Version`, `capabilities`, `header_version` and `library_version`.

## Option structs

Every operation with options takes them as one struct by reference; plain reads such as `page_count()` take none. Every options struct is `#[non_exhaustive]` and implements `Default`, so a struct literal does not compile outside the crate. Start from the default and set fields:

```rust
use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::page::RotateByOptions;

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

let mut page = PageOptions::default();
page.index = 0;
let mut rotate = RotateByOptions::default();
rotate.degrees = 90_i32;
document.page(&page)?.rotate_by(&rotate)?;
```

A field the library adds later then breaks no caller. `None` is the neutral choice: a list of pages that is `None` means all, an empty one none. See [API model](/docs/concepts/api-model).

## Handles

`Document`, `Page`, `Source`, `Sink`, `Annotation`, `Bookmark` and the other handles are reference-counted and `Clone`. A clone is the same object, not a copy. Handles are `Send` and `Sync`: share them across threads.

```rust
use std::io::{self, Write as _};
use std::thread;

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

let handle = document.clone();
let worker = thread::spawn(move || handle.page_count());
let here = document.page_count()?;
let there = worker.join().map_err(|_panic| "the thread panicked")??;
writeln!(io::stdout(), "pages: {here} here, {there} there")?;
```

Dropping a handle never writes. `Document.close` ends the document for every handle; memory is freed when the last handle drops. See [Documents](/docs/concepts/documents).

## Cursors

A list that can be long comes as a cursor, not an `Iterator`: `next(&self) -> Result<Option<T>, PdfError>`, since each item can fail.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

let bookmarks = document.bookmarks()?;
while let Some(bookmark) = bookmarks.next()? {
    writeln!(io::stdout(), "{}", bookmark.info()?.title)?;
}
```

## Enum names

Every enum without fields has `name()` and implements `FromStr`. The names are the variant names, the same strings JavaScript and Python use. An unknown name fails `InvalidArgument`. Enums are `#[non_exhaustive]`: add a wildcard arm when you match.

```rust
use std::io::{self, Write as _};

use starlightpdf::ErrorCode;
use starlightpdf::annotations::AnnotationKind;

let kind: AnnotationKind = "Redact".parse()?;
writeln!(io::stdout(), "{}", kind.name())?;

match "redact".parse::<AnnotationKind>() {
    Err(error) if error.code() == ErrorCode::InvalidArgument => {
        writeln!(io::stdout(), "{}", error.code().name())?;
    }
    Err(error) => return Err(error.into()),
    Ok(_) => return Err("redact parsed".into()),
}
```

## Traits

Implement these to bring your own input, output or progress.

| Trait                 | Module     | Method                                                                                                  | Used by                                                                               |
| --------------------- | ---------- | ------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------- |
| `ReadAt: Send + Sync` | `input`    | `read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize>`, `size(&self) -> io::Result<u64>` | `Source::from_read_at`                                                                |
| `Append: Send + Sync` | `output`   | `append(&self, bytes: &[u8]) -> io::Result<()>`                                                         | `Sink::from_append`                                                                   |
| `Progress: Sync`      | `progress` | `update(&self, done: u64, total: u64) -> bool`                                                          | `save`, `render`, `apply_redactions`, `impose`, `stamp`, `convert_to`, `replace_text` |

`read_at` returns the count read, 0 at the end. An `io::Error`'s kind becomes the `PdfError`'s `io_cause`. `update` returning `false` cancels; a `total` of 0 means not yet known.

```rust
extern crate alloc;

use alloc::sync::Arc;
use core::error::Error;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::sync::{Mutex, PoisonError};

use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{ReadAt, ReadAtSourceOptions, Source};
use starlightpdf::output::{Append, AppendSinkOptions, Sink};
use starlightpdf::progress::Progress;

/// Input: reads at any offset.
struct Bytes(Vec<u8>);

impl ReadAt for Bytes {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let start = usize::try_from(offset).map_err(io::Error::other)?;
        self.0.get(start..).unwrap_or_default().read(buffer)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.0.len()).map_err(io::Error::other)
    }
}

/// Output: only appends.
struct Collect(Mutex<Vec<u8>>);

impl Append for Collect {
    fn append(&self, bytes: &[u8]) -> io::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(())
    }
}

/// Progress: `false` cancels.
struct Print;

impl Progress for Print {
    fn update(&self, done: u64, total: u64) -> bool {
        drop(writeln!(io::stdout(), "{done} of {total}"));
        true
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let read_at: Arc<dyn ReadAt> = Arc::new(Bytes(fs::read("input.pdf")?));
    let source = Source::from_read_at(&read_at, &ReadAtSourceOptions::default())?;
    let document = Document::open(&source, None, &OpenOptions::default())?;

    let collect = Arc::new(Collect(Mutex::new(Vec::new())));
    let append: Arc<dyn Append> = Arc::<Collect>::clone(&collect);
    let sink = Sink::from_append(&append, &AppendSinkOptions::default())?;
    drop(document.save(&sink, Some(&Print), &SaveOptions::default())?);
    let collected = collect.0.lock().map_or(0, |held| held.len());
    writeln!(io::stdout(), "{collected} bytes")?;
    Ok(())
}
```

See [Sources](/docs/features/sources), [Sinks](/docs/features/sinks) and [Progress and cancellation](/docs/concepts/long-operations).

## Errors

Every fallible call returns `Result<T, PdfError>`. `PdfError` implements `std::error::Error` and `Display` as `operation: message`, so `?` works into `Box<dyn Error>`.

```rust
use std::io::{self, Write as _};

use starlightpdf::ErrorCode;
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "missing.pdf".into();
match Source::from_file(&file) {
    Err(error) if error.code() == ErrorCode::Io => {
        let cause = error.io_cause().ok_or("no io_cause")?;
        writeln!(io::stdout(), "{error} ({cause})")?;
    }
    Err(error) => return Err(error.into()),
    Ok(_) => return Err("missing.pdf found".into()),
}
```

| Method            | Returns                                     |
| ----------------- | ------------------------------------------- |
| `code()`          | `ErrorCode`                                 |
| `message()`       | `&str`                                      |
| `operation()`     | `&'static str`, such as `Source::from_file` |
| `offset()`        | `Option<u64>`, a byte offset in the source  |
| `object_number()` | `Option<u32>`                               |
| `io_cause()`      | `Option<io::ErrorKind>`                     |

See [Errors and warnings](/docs/concepts/errors) and [Error codes](/docs/reference/error-codes).

## Limits

- `Source::from_reader` is declared but fails `NotImplemented`; implement `ReadAt` instead.
- Many more declared methods fail `NotImplemented`: see [Not yet implemented](/docs/reference/unimplemented).
