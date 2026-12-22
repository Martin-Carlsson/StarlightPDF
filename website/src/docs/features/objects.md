# Objects

The object layer reads a PDF's raw objects and streams, for what the document layer does not cover yet.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::objects::ObjectOptions;

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

let mut options = ObjectOptions::default();
options.id = document.catalog()?;
writeln!(io::stdout(), "{}", document.object(&options)?)?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
console.log(await document.object({ id: await document.catalog() }));
```
```python
import sys

from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as document:
    sys.stdout.write(f"{document.object(document.catalog)}\n")
```

Objects come as PDF syntax text, such as `<< /Type /Catalog /Pages 2 0 R >>`, with your changes applied. An object is named by an `ObjectId`: its number and generation.

## Usage

### Follow references

Read an object, find a reference such as `4 0 R` in its text, and read that object by its id. `Page.id` gives a page's object.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::objects::{ObjectId, ObjectOptions};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

let mut options = ObjectOptions::default();
options.id = document.page(&PageOptions::default())?.id()?;
writeln!(io::stdout(), "{}", document.object(&options)?)?;

let mut id = ObjectId::default();
id.number = 4;
options.id = id;
writeln!(io::stdout(), "{}", document.object(&options)?)?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
const page = await document.page({ index: 0 });
console.log(await document.object({ id: await page.id() }));
console.log(await document.object({ id: { number: 4, generation: 0 } }));
```
```python
import sys

from starlightpdf import Document, ObjectId, Source

with Document.open(Source.from_file("input.pdf")) as document:
    sys.stdout.write(f"{document.object(document.page(index=0).id)}\n")
    sys.stdout.write(f"{document.object(ObjectId(4, 0))}\n")
```

For a stream, `object` gives its dictionary, with the `Length` a save would write. A free or missing object reads as `null`.

### Read a stream's data

`stream_data` writes a stream's bytes to a sink: as stored, or with `decode` its filters undone.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::objects::{ObjectId, StreamDataOptions};
use starlightpdf::output::{MemorySinkOptions, Sink};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

let mut id = ObjectId::default();
id.number = 4;
let mut options = StreamDataOptions::default();
options.id = id;
options.decode = true;
let sink = Sink::in_memory(&MemorySinkOptions::default())?;
document.stream_data(&sink, &options)?;
io::stdout().write_all(&sink.take_bytes()?)?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
const sink = await Sink.inMemory();
await document.streamData(sink, { id: { number: 4, generation: 0 }, decode: true });
console.log(new TextDecoder().decode(await sink.takeBytes()));
```
```python
import sys

from starlightpdf import Document, ObjectId, Sink, Source

with Document.open(Source.from_file("input.pdf")) as document:
    sink = Sink.in_memory()
    document.stream_data(sink, ObjectId(4, 0), decode=True)
    sys.stdout.write(sink.take_bytes().decode())
```

## API reference

### `ObjectId`

An indirect object's number and generation. See [Types](/docs/reference/types#objectid).

```rust
// starlightpdf::objects
pub struct ObjectId {
    pub generation: u16,
    pub number: u32,
}
```
```ts
interface ObjectId {
  readonly generation: number;
  readonly number: number;
}
```
```python
@final
class ObjectId:
    def __new__(cls, number: int, generation: int) -> Self: ...
```

In Rust, start from `ObjectId::default()` and set the fields. Python's `ObjectId` compares and hashes by value.

### `Document.catalog`

The id of the document catalog, the root of the object graph.

```rust
pub fn catalog(&self) -> Result<ObjectId, PdfError>
```
```ts
catalog(): Promise<ObjectId>
```
```python
@property
def catalog(self) -> ObjectId: ...
```

Fails `Malformed` when the trailer's `Root` is not a catalog dictionary.

### `Document.object`

An object as PDF syntax.

```rust
// starlightpdf::document; ObjectOptions in starlightpdf::objects
pub fn object(&self, options: &ObjectOptions) -> Result<String, PdfError>

pub struct ObjectOptions {
    pub id: ObjectId,
}
```
```ts
object(options: { readonly id: ObjectId }): Promise<string>
```
```python
def object(self, object_id: ObjectId, /) -> str: ...
```

| Option | Type       | Default | Description |
| ------ | ---------- | ------- | ----------- |
| `id`   | `ObjectId` | 0 0     | The object. |

Returns the object's text. A stream gives its dictionary; a free or missing object, or one of another generation, gives `null`. A string with any byte outside printable ASCII (0x20 to 0x7E) is written as a hex string. Fails `Malformed` for a damaged object.

### `Document.stream_data`

Writes a stream's data to a sink.

```rust
// starlightpdf::document; StreamDataOptions in starlightpdf::objects
pub fn stream_data(&self, sink: &Sink, options: &StreamDataOptions) -> Result<(), PdfError>

pub struct StreamDataOptions {
    pub decode: bool,
    pub id: ObjectId,
}
```
```ts
streamData(sink: Sink, options: { readonly decode?: boolean; readonly id: ObjectId }): Promise<void>
```
```python
def stream_data(self, sink: Sink, object_id: ObjectId, /, *, decode: bool = False) -> None: ...
```

| Option   | Type       | Default | Description                                                                                 |
| -------- | ---------- | ------- | ------------------------------------------------------------------------------------------- |
| `id`     | `ObjectId` | 0 0     | The stream.                                                                                 |
| `decode` | bool       | `false` | Undo the stream's filters; otherwise write the bytes as stored, as a save would write them. |

Fails `InvalidArgument` when `id` is missing or not a stream, `Unsupported` when decoding an image filter (such as `DCTDecode`), `Busy` while the sink is in use.

## Limits

- The object layer is read-only for now: `add_object`, `set_object`, `set_stream_data` and `xref_entries` fail `NotImplemented`.
