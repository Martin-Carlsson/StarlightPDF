# Sources

A source is the input a document reads: bytes in memory, a file, or your own random-access reader.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut options = FileSourceOptions::default();
options.file = "input.pdf".into();
let source = Source::from_file(&options)?;
let document = Document::open(&source, None, &OpenOptions::default())?;
writeln!(io::stdout(), "{} pages", document.page_count()?)?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

const source = await Source.fromBytes(await readFile("input.pdf"));
await using document = await Document.open(source);
console.log(`${await document.pageCount()} pages`);
```
```python
import sys

from starlightpdf import Document, Source

source = Source.from_file("input.pdf")
with Document.open(source) as document:
    sys.stdout.write(f"{document.page_count} pages\n")
```

A source has two operations: its size, and "read these bytes at this offset". A document reads it lazily, a part at a time, for as long as the document is open.

## Usage

### From bytes

Bytes are shared, not copied. Keep them unchanged while the source or a document opened from it lives.

```rust
use std::fs;
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{BytesSourceOptions, Source};

let mut options = BytesSourceOptions::default();
options.bytes = fs::read("input.pdf")?.into();
let source = Source::from_bytes(&options)?;
let document = Document::open(&source, None, &OpenOptions::default())?;
writeln!(io::stdout(), "{} pages", document.page_count()?)?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

const bytes = await readFile("input.pdf");
await using document = await Document.open(await Source.fromBytes(bytes));
console.log(`${await document.pageCount()} pages`);
```
```python
import sys
from pathlib import Path

from starlightpdf import Document, Source

data = Path("input.pdf").read_bytes()
with Document.open(Source.from_bytes(data)) as document:
    sys.stdout.write(f"{document.page_count} pages\n")
```

On a page's main thread, JavaScript copies the bytes once to the package's worker.

### From a file

The file is opened when you make the source and read as needed. Keep it unchanged while a document uses it.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut options = FileSourceOptions::default();
options.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&options)?, None, &OpenOptions::default())?;
writeln!(io::stdout(), "{} pages", document.page_count()?)?;
```
```python
import sys

from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as document:
    sys.stdout.write(f"{document.page_count} pages\n")
```

JavaScript has no file source: read the file and use `Source.fromBytes`, or in a browser use `Source.fromBlob`.

### From your own reader

In Rust, implement `ReadAt` and wrap it with `Source::from_read_at`. In Python, pass a binary file object to `Source.from_reader`.

```rust
extern crate alloc;

use alloc::sync::Arc;
use std::fs;
use std::io::{self, Read as _, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{ReadAt, ReadAtSourceOptions, Source};

/// A PDF in memory.
struct Memory(Vec<u8>);

impl ReadAt for Memory {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize> {
        let start = usize::try_from(offset).map_err(io::Error::other)?;
        self.0.get(start..).unwrap_or_default().read(buffer)
    }

    fn size(&self) -> io::Result<u64> {
        u64::try_from(self.0.len()).map_err(io::Error::other)
    }
}

let reader: Arc<dyn ReadAt> = Arc::new(Memory(fs::read("input.pdf")?));
let source = Source::from_read_at(&reader, &ReadAtSourceOptions::default())?;
let document = Document::open(&source, None, &OpenOptions::default())?;
writeln!(io::stdout(), "{} pages", document.page_count()?)?;
```
```python
import sys
from pathlib import Path

from starlightpdf import Document, Source

with (
    Path("input.pdf").open("rb") as file,
    Document.open(Source.from_reader(file)) as document,
):
    sys.stdout.write(f"{document.page_count} pages\n")
```

`read_at` may be called from several threads at once. A Python file object is called one call at a time, through `seek` and `read`; the source keeps what it read in 16 KiB windows, up to 512 KiB.

### From a Blob

In a browser, `Source.fromBlob` reads a `File` or `Blob` a part at a time, never whole. In Node it fails `Unsupported`.

## API reference

### `Source.from_bytes`

A source over bytes in memory, shared.

```rust
// starlightpdf::input
pub fn from_bytes(options: &BytesSourceOptions) -> Result<Source, PdfError>

pub struct BytesSourceOptions {
    pub bytes: Arc<Vec<u8>>,
}
```
```ts
static fromBytes(bytes: Uint8Array): Promise<Source>
```
```python
@staticmethod
def from_bytes(bytes: bytes) -> Source: ...
```

| Option  | Type  | Default | Description                                       |
| ------- | ----- | ------- | ------------------------------------------------- |
| `bytes` | bytes | empty   | The PDF. Shared, not copied; must stay unchanged. |

Never fails.

### `Source.from_file`

A source over a file, opened now. Rust and Python only.

```rust
// starlightpdf::input
pub fn from_file(options: &FileSourceOptions) -> Result<Source, PdfError>

pub struct FileSourceOptions {
    pub file: PathBuf,
}
```
```python
@staticmethod
def from_file(file: str | os.PathLike[str]) -> Source: ...
```

| Option | Type | Default | Description       |
| ------ | ---- | ------- | ----------------- |
| `file` | path | empty   | The file to read. |

Fails with `Io` when the file cannot be opened; `PdfError.io_cause` says why.

### `Source.from_read_at`

A source over your own `ReadAt`. Rust only.

```rust
// starlightpdf::input
pub fn from_read_at(read_at: &Arc<dyn ReadAt>, options: &ReadAtSourceOptions) -> Result<Source, PdfError>

pub struct ReadAtSourceOptions {
    pub forward_only: bool,
}
```

| Option         | Type | Default | Description                                                                              |
| -------------- | ---- | ------- | ---------------------------------------------------------------------------------------- |
| `forward_only` | bool | `false` | The input reads only forward from offset 0, like a pipe. Opening it fails `NotSeekable`. |

Never fails.

### `ReadAt`

The trait a Rust source implements. It must be `Send + Sync`.

```rust
// starlightpdf::input
pub trait ReadAt: Send + Sync {
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<usize>;
    fn size(&self) -> io::Result<u64>;
}
```

`read_at` reads into `buffer` from `offset` and returns the count read, 0 at the end; a short read is fine. `size` gives the size in bytes. An error becomes `Io`, its kind `PdfError::io_cause`; `Interrupted` is retried.

### `Source.from_reader`

A source over a binary file object with `read`, `seek` and `seekable`. Python only.

```python
@staticmethod
def from_reader(reader: _Reader) -> Source: ...
```

Raises `TypeError` unless `read` gives `bytes` and `seek` an integer, `OverflowError` if that integer is negative or too large, and whatever `read`, `seek` or `seekable` raises. Keep the file open and unchanged while a document uses it. A reader that cannot seek makes `Document.open` fail `NotSeekable`.

### `Source.from_blob`

A source over a `Blob` or `File`, read a part at a time. JavaScript in a browser only.

```ts
static fromBlob(blob: Blob): Promise<Source>
```

Fails `Unsupported` outside a browser.

## Limits

- Forward-only input, such as a pipe, works only in Rust's `Document::add_font`: `Document.open` fails `NotSeekable`. Read it into bytes first.
- Rust's `Source::from_reader` (over `Read + Seek`) fails `NotImplemented`. Use `from_read_at`.
- A source read from inside its own `read_at` (a reader that calls back into a document on the same source) fails `Busy`.
