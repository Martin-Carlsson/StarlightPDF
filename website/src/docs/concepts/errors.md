# Errors and warnings

Every failure is one `PdfError` with a stable code. Damage the library can work around is a warning instead.

```rust
use std::io::{self, Write as _};

use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{BytesSourceOptions, Source};

let mut bytes = BytesSourceOptions::default();
bytes.bytes = b"not a PDF".to_vec().into();
match Document::open(&Source::from_bytes(&bytes)?, None, &OpenOptions::default()) {
    Err(error) if error.code() == ErrorCode::InvalidHeader => {
        writeln!(
            io::stdout(),
            "{} {} {}",
            error.code().name(),
            error.code().number(),
            error.operation()
        )?;
    }
    Err(error) => return Err(error.into()),
    Ok(_) => return Err("open did not fail".into()),
}
```
```ts
import { Document, PdfError, Source } from "starlightpdf";

try {
  await Document.open(await Source.fromBytes(new TextEncoder().encode("not a PDF")));
  throw new Error("open did not fail");
} catch (error) {
  if (!(error instanceof PdfError) || error.code !== "InvalidHeader") throw error;
  console.log(error.code, error.number, error.operation);
}
```
```python
import sys

from starlightpdf import Document, PdfError, Source

try:
    Document.open(Source.from_bytes(b"not a PDF"))
except PdfError as error:
    if error.code != "InvalidHeader":
        raise
    sys.stdout.write(f"{error.code} {error.number} {error.operation}\n")
else:
    msg = "open did not fail"
    raise RuntimeError(msg)
```

This prints `InvalidHeader 8` and the operation: `Document::open` in Rust, `Document.open` in JavaScript and Python.

## PdfError

One error type in every language. Branch on `code`; the message is for people and may change.

| Field           | Rust                                  | JavaScript                     | Python                       | Description                                                               |
| --------------- | ------------------------------------- | ------------------------------ | ---------------------------- | ------------------------------------------------------------------------- |
| `code`          | `code() -> ErrorCode`                 | `code: string`                 | `code: str`                  | The [error code](/docs/reference/error-codes), such as `InvalidArgument`. |
| `number`        | `code().number() -> u16`              | `number: number`               | `number: int`                | The code's fixed number, never 0.                                         |
| `message`       | `message() -> &str`                   | `message: string`              | `message: str`               | What went wrong, for people.                                              |
| `operation`     | `operation() -> &str`                 | `operation: string`            | `operation: str`             | The failing operation, spelled as in the language.                        |
| `offset`        | `offset() -> Option<u64>`             | `offset: number \| null`       | `offset: int \| None`        | Byte offset in the source, when known.                                    |
| `object_number` | `object_number() -> Option<u32>`      | `objectNumber: number \| null` | `object_number: int \| None` | The object involved, when known.                                          |
| `io_cause`      | `io_cause() -> Option<io::ErrorKind>` | `ioCause: string \| null`      | `io_cause: OSError \| None`  | The I/O failure behind an `Io` error.                                     |

- **Rust:** `PdfError` implements `Display` (`operation: message`) and `std::error::Error`, so `?` carries it into `Box<dyn Error>`. `ErrorCode` is `#[non_exhaustive]`; match with a wildcard arm.
- **JavaScript:** `PdfError` extends `Error`. A later version may add codes, so `code` is typed as a string. If the WebAssembly module or the package's worker fails to load, every call rejects with `Io` and `ioCause` `"Other"`. `ioCause` is only ever `"NotFound"` or `"Other"`.
- **Python:** `PdfError` subclasses `Exception`. `io_cause` is an `OSError` subclass such as `FileNotFoundError`. A wrong argument type raises `TypeError` and an unknown enum name `ValueError`, before the core runs.

## Errors surface late

Reading is lazy, so `open` sees little of the file. Any later call can find damage: it then fails, such as `Malformed` from `Document.object` for a broken object, or adds a warning. Handle errors on every call, not only on `open`.

## Tolerant by default

Many real PDFs break the standard, and viewers open them anyway. So does StarlightPDF: `open` accepts what viewers accept and rebuilds a broken cross-reference table. Each deviation it tolerates is recorded as a warning: a [`Deviation`](/docs/reference/types#deviation) with the standard and clause it breaks.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "damaged.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let warnings = document.warnings()?;
while let Some(warning) = warnings.next()? {
    writeln!(io::stdout(), "{}: {}", warning.clause, warning.message)?;
}
writeln!(io::stdout(), "dropped: {}", document.dropped_warnings()?)?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

const bytes = await readFile("damaged.pdf");
await using document = await Document.open(await Source.fromBytes(bytes));
for await (const warning of document.warnings()) {
  console.log(`${warning.clause}: ${warning.message}`);
}
console.log(`dropped: ${await document.droppedWarnings()}`);
```
```python
import sys

from starlightpdf import Document, Source

with Document.open(Source.from_file("damaged.pdf")) as document:
    for warning in document.warnings:
        sys.stdout.write(f"{warning.clause}: {warning.message}\n")
    sys.stdout.write(f"dropped: {document.dropped_warnings}\n")
```

For a file with a damaged cross-reference table this prints `ISO 32000-2:2020, 7.5.4: cross-reference table damaged or missing` and `dropped: 0`.

Warnings accumulate as the document is read: damage found by a later call adds a warning then. A document keeps up to the resource policy's `warning_limit` warnings (1,000 by default) and only counts the rest in `dropped_warnings`. See [Resource limits](/docs/concepts/resource-limits).

A successful open is not a validation result. Warnings list only what reading met.

## Strict mode

Set `strict` to fail on the first deviation instead, with `Malformed`.

```rust
use std::io::{self, Write as _};

use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "damaged.pdf".into();
let mut options = OpenOptions::default();
options.strict = true;
match Document::open(&Source::from_file(&file)?, None, &options) {
    Err(error) if error.code() == ErrorCode::Malformed => {
        writeln!(io::stdout(), "{}", error.code().name())?;
    }
    Err(error) => return Err(error.into()),
    Ok(_) => return Err("strict open did not fail".into()),
}
```
```ts
import { readFile } from "node:fs/promises";
import { Document, PdfError, Source } from "starlightpdf";

const bytes = await readFile("damaged.pdf");
try {
  await Document.open(await Source.fromBytes(bytes), null, { strict: true });
  throw new Error("strict open did not fail");
} catch (error) {
  if (!(error instanceof PdfError) || error.code !== "Malformed") throw error;
  console.log(error.code);
}
```
```python alone
import sys

from starlightpdf import Document, PdfError, Source

try:
    Document.open(Source.from_file("damaged.pdf"), strict=True)
except PdfError as error:
    if error.code != "Malformed":
        raise
    sys.stdout.write(f"{error.code}\n")
else:
    msg = "strict open did not fail"
    raise RuntimeError(msg)
```

Strict applies to the whole life of the document: a later call that meets a deviation fails `Malformed` too.

## Nothing is dropped silently

An edit keeps unrelated content, forms, annotations and metadata. When an operation cannot keep something, it fails `LossRefused` unless you allow the loss. `Document.insert_pages` and `Document.split` take `allow_loss`.

```rust
use starlightpdf::ErrorCode;
use starlightpdf::arrange::InsertPagesOptions;
use starlightpdf::document::{CreateOptions, Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "with-bookmarks.pdf".into();
let from = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let document = Document::create(None, &CreateOptions::default())?;

let mut options = InsertPagesOptions::default();
match document.insert_pages(&from, &options) {
    Err(error) if error.code() == ErrorCode::LossRefused => {
        options.allow_loss = true;
        document.insert_pages(&from, &options)?;
    }
    Err(error) => return Err(error.into()),
    Ok(()) => return Err("insert_pages did not fail".into()),
}
```
```ts
import { readFile } from "node:fs/promises";
import { Document, PdfError, Source } from "starlightpdf";

const bytes = await readFile("with-bookmarks.pdf");
await using from = await Document.open(await Source.fromBytes(bytes));
await using document = await Document.create();
try {
  await document.insertPages(from);
  throw new Error("insertPages did not fail");
} catch (error) {
  if (!(error instanceof PdfError) || error.code !== "LossRefused") throw error;
  await document.insertPages(from, { allowLoss: true });
}
```
```python alone
from starlightpdf import Document, PdfError, Source

with (
    Document.open(Source.from_file("with-bookmarks.pdf")) as source,
    Document.create() as document,
):
    try:
        document.insert_pages(source)
    except PdfError as error:
        if error.code != "LossRefused":
            raise
        document.insert_pages(source, allow_loss=True)
    else:
        msg = "insert_pages did not fail"
        raise RuntimeError(msg)
```

Here the source's bookmarks cannot come along, so the first call fails and changes nothing; the second leaves them out.

## Callback exceptions

An exception thrown by your callback, a progress function or a `Sink.from_append` function, comes out of the operation unchanged, not wrapped in `PdfError`. Rust callbacks return values instead: a progress `false` cancels with `Cancelled`, an append's `io::Error` fails `Io`.

A Python `Source.from_reader` reader is different: what the reader raises becomes a `PdfError` with code `Io`, the original exception as its `__cause__`.

```ts
import { readFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

class StopError extends Error {}

const bytes = await readFile("input.pdf");
await using document = await Document.open(await Source.fromBytes(bytes));
try {
  await document.save(await Sink.inMemory(), () => {
    throw new StopError();
  });
  throw new Error("save did not fail");
} catch (error) {
  if (!(error instanceof StopError)) throw error;
  console.log("thrown as is");
}
```
```python
import sys

from starlightpdf import Document, Sink, Source


class StopError(Exception):
    """Stops the save."""


def stop(_done: int, _total: int) -> bool:
    """Stop at once."""
    raise StopError


with Document.open(Source.from_file("input.pdf")) as document:
    try:
        document.save(Sink.in_memory(), stop)
    except StopError:
        sys.stdout.write("raised as is\n")
    else:
        msg = "save did not fail"
        raise RuntimeError(msg)
```

Scripts and actions in a PDF are never run. They can be read, as data.

## API reference

### `Document.warnings`

The deviations tolerated so far, up to the resource policy's `warning_limit`, as a cursor of [`Deviation`](/docs/reference/types#deviation).

```rust
pub fn warnings(&self) -> Result<Deviations, PdfError>
```
```ts
warnings(): AsyncIterable<Deviation>
```
```python
@property
def warnings(self) -> Deviations
```

Lists the warnings found when it is called; later reads may add more. Fails with `DocumentClosed`.

### `Document.dropped_warnings`

How many deviations `warning_limit` kept out of `warnings`.

```rust
pub fn dropped_warnings(&self) -> Result<u64, PdfError>
```
```ts
droppedWarnings(): Promise<number>
```
```python
@property
def dropped_warnings(self) -> int
```

Fails with `DocumentClosed`.
