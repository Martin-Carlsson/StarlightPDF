# Sinks

A sink is the output an operation writes to: memory, a file, or your own callback.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

let sink = Sink::in_memory(&MemorySinkOptions::default())?;
drop(document.save(&sink, None, &SaveOptions::default())?);
let bytes = sink.take_bytes()?;
writeln!(io::stdout(), "{} bytes", bytes.len())?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));

const sink = await Sink.inMemory();
await document.save(sink);
const bytes = await sink.takeBytes();
console.log(`${bytes.length} bytes`);
```
```python
import sys

from starlightpdf import Document, Sink, Source

with Document.open(Source.from_file("input.pdf")) as document:
    sink = Sink.in_memory()
    document.save(sink)
    data = sink.take_bytes()
    sys.stdout.write(f"{len(data)} bytes\n")
```

A sink only appends. `Document.save`, `Page.render`, `Document.convert_to` and `Document.stream_data` write to one.

## Usage

### In memory

`take_bytes` takes what was written so far and leaves the sink empty, ready for the next operation.

### To a file

The operation writes a new file beside the target and, on success, renames it over the target, keeping the target's permissions. On failure the target is left as it was. A symbolic link is resolved when you make the sink.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{FileSinkOptions, Sink};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

let mut options = FileSinkOptions::default();
options.file = "output.pdf".into();
let report = document.save(&Sink::from_file(&options)?, None, &SaveOptions::default())?;
writeln!(io::stdout(), "{} bytes", report.length)?;
```
```python
import sys

from starlightpdf import Document, Sink, Source

with Document.open(Source.from_file("input.pdf")) as document:
    report = document.save(Sink.from_file("output.pdf"))
    sys.stdout.write(f"{report.length} bytes\n")
```

JavaScript has no file sink: take the bytes from a memory sink and write them yourself.

### To a callback

The sink calls you with each chunk as it is written. What your callback throws, the operation rethrows. A failed operation may leave partial output.

```rust
extern crate alloc;

use alloc::sync::Arc;
use std::io::{self, Write as _};
use std::sync::{Mutex, PoisonError};

use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{Append, AppendSinkOptions, Sink};

/// Keeps each chunk.
struct Chunks(Mutex<Vec<Vec<u8>>>);

impl Append for Chunks {
    fn append(&self, bytes: &[u8]) -> io::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(bytes.to_vec());
        Ok(())
    }
}

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

let chunks = Arc::new(Chunks(Mutex::new(Vec::new())));
let append: Arc<dyn Append> = Arc::<Chunks>::clone(&chunks);
let sink = Sink::from_append(&append, &AppendSinkOptions::default())?;
drop(document.save(&sink, None, &SaveOptions::default())?);
let count = chunks.0.lock().map_or(0, |held| held.len());
writeln!(io::stdout(), "{count} chunks")?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));

const chunks: Uint8Array[] = [];
await document.save(await Sink.fromAppend((chunk) => chunks.push(chunk)));
console.log(`${chunks.length} chunks`);
```
```python
import sys

from starlightpdf import Document, Sink, Source

with Document.open(Source.from_file("input.pdf")) as document:
    chunks: list[bytes] = []
    document.save(Sink.from_append(chunks.append))
    sys.stdout.write(f"{len(chunks)} chunks\n")
```

JavaScript calls the callback on the calling thread with a copy of each chunk. On a page's main thread it needs cross-origin isolation; see [Progress and cancellation](/docs/concepts/long-operations).

## API reference

### `Sink.in_memory`

A sink that holds its bytes in memory.

```rust
// starlightpdf::output
pub fn in_memory(options: &MemorySinkOptions) -> Result<Sink, PdfError>
```
```ts
static inMemory(): Promise<Sink>
```
```python
@staticmethod
def in_memory() -> Sink: ...
```

`MemorySinkOptions` has no fields. Never fails.

### `Sink.take_bytes`

Takes the bytes written so far, leaving the sink empty.

```rust
pub fn take_bytes(&self) -> Result<Vec<u8>, PdfError>
```
```ts
takeBytes(): Promise<Uint8Array>
```
```python
def take_bytes(self) -> bytes: ...
```

Fails `InvalidArgument` unless the sink is in memory, and `Busy` while an operation is writing to it.

### `Sink.from_file`

A sink over a file, replaced only when an operation succeeds. Rust and Python only.

```rust
// starlightpdf::output
pub fn from_file(options: &FileSinkOptions) -> Result<Sink, PdfError>

pub struct FileSinkOptions {
    pub file: PathBuf,
}
```
```python
@staticmethod
def from_file(file: str | os.PathLike[str]) -> Sink: ...
```

| Option | Type | Default | Description                        |
| ------ | ---- | ------- | ---------------------------------- |
| `file` | path | empty   | The file to write. Need not exist. |

Fails `InvalidArgument` for an empty path and `Io` when a symbolic link cannot be resolved. An operation fails `Io` when the file cannot be written or renamed.

### `Sink.from_append`

A sink over your callback.

```rust
// starlightpdf::output
pub fn from_append(append: &Arc<dyn Append>, options: &AppendSinkOptions) -> Result<Sink, PdfError>
```
```ts
static fromAppend(append: (chunk: Uint8Array) => void): Promise<Sink>
```
```python
@staticmethod
def from_append(append: Callable[[bytes], object]) -> Sink: ...
```

`AppendSinkOptions` has no fields. Never fails, except in JavaScript on a page's main thread without cross-origin isolation: `Unsupported`.

### `Append`

The trait a Rust callback sink implements. It must be `Send + Sync`.

```rust
// starlightpdf::output
pub trait Append: Send + Sync {
    fn append(&self, bytes: &[u8]) -> io::Result<()>;
}
```

An error ends the operation with `Io`; its kind becomes `PdfError::io_cause`.

### Busy sinks

A sink serves one operation at a time. Another operation on it, or `take_bytes`, fails `Busy` until the first ends. In JavaScript, each operation on an append sink gets a sink of its own, so it never fails `Busy`.

## Limits

- A failed operation on a memory or callback sink may leave partial output. Only a file sink is all or nothing.
