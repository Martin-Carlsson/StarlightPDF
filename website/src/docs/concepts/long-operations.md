# Progress and cancellation

Long operations take an optional progress callback that reports work done and can cancel.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::progress::Progress;

struct Report;

impl Progress for Report {
    fn update(&self, done: u64, total: u64) -> bool {
        drop(writeln!(io::stdout(), "{done} of {total}"));
        true // false cancels
    }
}

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let sink = Sink::in_memory(&MemorySinkOptions::default())?;
drop(document.save(&sink, Some(&Report), &SaveOptions::default())?);
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

const bytes = await readFile("input.pdf");
await using document = await Document.open(await Source.fromBytes(bytes));
await document.save(await Sink.inMemory(), (done, total) => {
  console.log(`${done} of ${total}`);
  return true; // anything else cancels
});
```
```python
import sys

from starlightpdf import Document, Sink, Source


def report(done: int, total: int) -> bool:
    """Write the progress."""
    sys.stdout.write(f"{done} of {total}\n")
    return True  # anything else cancels


with Document.open(Source.from_file("input.pdf")) as document:
    document.save(Sink.in_memory(), report)
```

## The callback

The callback gets `done` and `total` in units the operation chooses. A `total` of 0 means not yet known. It runs on the calling thread, synchronously, between steps of the work.

| Language   | Type                                                                        | Goes on when it returns |
| ---------- | --------------------------------------------------------------------------- | ----------------------- |
| Rust       | `trait Progress: Sync { fn update(&self, done: u64, total: u64) -> bool; }` | `true`                  |
| JavaScript | `type Progress = (done: number, total: number) => boolean`                  | exactly `true`          |
| Python     | `Callable[[int, int], bool]`                                                | exactly `True`          |

Any other return value cancels, so an `async` function cancels in JavaScript: it returns a `Promise`, not `true`. Pass it as the operation's argument right after the sink or image, or first when there is neither: `None` in Rust, `null` or nothing in JavaScript, `None` or nothing in Python.

The callback must not change the document the operation works on.

## Operations that report progress

| Operation                                               | What it counts                                 |
| ------------------------------------------------------- | ---------------------------------------------- |
| [`Document.save`](/docs/features/save)                  | Work of the save.                              |
| [`Page.render`](/docs/features/render)                  | Image rows; 0 of 0 while the page is prepared. |
| [`Document.apply_redactions`](/docs/features/redaction) | Work of the redaction.                         |
| [`Document.impose`](/docs/features/arrange)             | Sheets.                                        |
| [`Document.stamp`](/docs/features/drawing)              | Pages stamped.                                 |
| [`Document.convert_to`](/docs/features/text)            | Pages.                                         |
| [`Document.replace_text`](/docs/features/text)          | Pages.                                         |

## Cancelling

Return anything but true. The operation stops at its next check and fails `Cancelled`. A cancelled `apply_redactions`, `stamp` or `replace_text` leaves the document unchanged. A cancelled save to a file leaves the previous file intact; a memory or append sink may already hold part of the output, so discard it.

```rust
use std::io::{self, Write as _};

use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::progress::Progress;

struct Stop;

impl Progress for Stop {
    fn update(&self, _done: u64, _total: u64) -> bool {
        false
    }
}

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let sink = Sink::in_memory(&MemorySinkOptions::default())?;
match document.save(&sink, Some(&Stop), &SaveOptions::default()) {
    Err(error) if error.code() == ErrorCode::Cancelled => {
        writeln!(io::stdout(), "{}", error.code().name())?;
    }
    Err(error) => return Err(error.into()),
    Ok(_) => return Err("save did not fail".into()),
}
```
```ts
import { readFile } from "node:fs/promises";
import { Document, PdfError, Sink, Source } from "starlightpdf";

const bytes = await readFile("input.pdf");
await using document = await Document.open(await Source.fromBytes(bytes));
try {
  await document.save(await Sink.inMemory(), () => false);
  throw new Error("save did not fail");
} catch (error) {
  if (!(error instanceof PdfError) || error.code !== "Cancelled") throw error;
  console.log(error.code);
}
```
```python
import sys

from starlightpdf import Document, PdfError, Sink, Source

with Document.open(Source.from_file("input.pdf")) as document:
    try:
        document.save(Sink.in_memory(), lambda _done, _total: False)
    except PdfError as error:
        if error.code != "Cancelled":
            raise
        sys.stdout.write(f"{error.code}\n")
    else:
        msg = "save did not fail"
        raise RuntimeError(msg)
```

If the callback throws in JavaScript or raises in Python, the operation stops and rethrows that exception unchanged. See [Errors and warnings](/docs/concepts/errors#callback-exceptions).

## Rust

The core is synchronous. Run a long operation on a thread of your own to keep another free; handles are `Send` and `Sync`.

## Python

Every call releases the GIL while the core works, so other Python threads run meanwhile. The GIL is taken back only to call your callbacks and readers.

## JavaScript

Every call is async, but the work itself is not: where the core runs decides what it blocks.

- **Node, and a browser worker:** the core runs on the calling thread. A long call holds that thread until it finishes.
- **A page's main thread:** the package starts a worker of its own and runs the core there, so the page stays responsive.

On a page's main thread, a callback the core calls (a progress function or a `Sink.fromAppend` function) needs cross-origin isolation. The worker blocks with `Atomics.wait` on a `SharedArrayBuffer` while the main thread runs the callback. Serve the page with the headers `Cross-Origin-Opener-Policy: same-origin` and `Cross-Origin-Embedder-Policy: require-corp`.

Without it, `crossOriginIsolated` is false: `Sink.fromAppend`, and an operation given a progress function, fail `Unsupported` before any work. Calls without a callback, and `Sink.inMemory`, work either way.

## Limits

- Only `save`, `render`, `apply_redactions`, `impose`, `stamp`, `convert_to` and `replace_text` take a progress callback today. The other Rust operations that declare one fail `NotImplemented`; see [Not yet implemented](/docs/reference/unimplemented).
- There is no async core and no cancellation token: cancel from the callback.
