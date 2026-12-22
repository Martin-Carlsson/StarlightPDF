# Documents

A document is its source plus an overlay of your changes. Edits go to the overlay, `save` writes, `close` never does.

```rust
use std::io::{self, Write as _};

use starlightpdf::ErrorCode;
use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{CloseOptions, Document, OpenOptions, PageOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::page::RotateByOptions;

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
writeln!(io::stdout(), "changed: {}", document.has_changes()?)?; // false

let page = document.page(&PageOptions::default())?;
let mut blank = InsertBlankPageOptions::default();
blank.index = Some(0);
drop(document.insert_blank_page(&blank)?);
let mut rotate = RotateByOptions::default();
rotate.degrees = 90_i32;
page.rotate_by(&rotate)?; // still the first page of the file, now at index 1
writeln!(io::stdout(), "changed: {}", document.has_changes()?)?; // true

document.close(&CloseOptions::default())?;
match document.page_count() {
    Err(error) if error.code() == ErrorCode::DocumentClosed => {
        writeln!(io::stdout(), "{}", error.code().name())?;
    }
    Err(error) => return Err(error.into()),
    Ok(_) => return Err("page_count did not fail".into()),
}
```
```ts
import { readFile } from "node:fs/promises";
import { Document, PdfError, Source } from "starlightpdf";

const bytes = await readFile("input.pdf");
const document = await Document.open(await Source.fromBytes(bytes));
console.log(`changed: ${await document.hasChanges()}`); // false

const page = await document.page({ index: 0 });
await document.insertBlankPage({ index: 0 });
await page.rotateBy({ degrees: 90 }); // still the first page of the file, now at index 1
console.log(`changed: ${await document.hasChanges()}`); // true

await document.close();
try {
  await document.pageCount();
  throw new Error("pageCount did not fail");
} catch (error) {
  if (!(error instanceof PdfError) || error.code !== "DocumentClosed") throw error;
  console.log(error.code);
}
```
```python
import sys

from starlightpdf import Document, PdfError, Source

document = Document.open(Source.from_file("input.pdf"))
sys.stdout.write(f"changed: {document.has_changes}\n")  # False

page = document.page(index=0)
document.insert_blank_page(index=0)
page.rotate_by(degrees=90)  # still the first page of the file, now at index 1
sys.stdout.write(f"changed: {document.has_changes}\n")  # True

document.close()
try:
    sys.stdout.write(f"{document.page_count}\n")
except PdfError as error:
    if error.code != "DocumentClosed":
        raise
    sys.stdout.write(f"{error.code}\n")
else:
    msg = "page_count did not fail"
    raise RuntimeError(msg)
```

## Source and overlay

`Document.open` reads its [source](/docs/features/sources) lazily, a part at a time, for as long as the document is open. Every edit goes to the overlay: changed and new objects, kept apart from the source. Memory then grows with what you touch and change, not with the file's size.

- `save` writes the source and the overlay to a [sink](/docs/features/sinks). See [Save](/docs/features/save).
- `close` discards unsaved changes. It never writes, so it cannot overwrite the file you opened.
- An edit succeeds or leaves the document unchanged. There is no undo.
- `Document.insert_pages` reads the other document as it is at that moment. Changing or closing it later changes nothing in this one.

> Keep a source's bytes or file unchanged while a document reads it. Reading is lazy, so a change to them shows up as damage.

## Handles

`Document`, `Page`, `Annotation`, `Bookmark` and cursors are handles: reference-counted references to shared state, never copies of decoded data. Cloning a handle (Rust `Clone`, or another variable in JavaScript or Python) is cheap and refers to the same document.

- **Closed:** after `close`, every call on the document, its pages, annotations, bookmarks and cursors fails `DocumentClosed`. A call already running finishes or fails `DocumentClosed`. `close` frees nothing: the source and changes are freed when the last handle goes.
- **Page identity:** a `Page` follows its page, not its position. Insert pages before it and it still refers to the same page.
- **Stale:** a handle whose object is gone fails `StaleHandle`, such as an `Annotation` after `delete`. After the split document's next edit, a part from `Document.split`, its pages and the split's cursor fail `StaleHandle`; only values the part read before the edit, such as its page count, still answer.

## Threads

Handles are thread-safe, and different documents work in parallel. Many threads may read one document at once, but nothing locks a document: do not edit it while another thread reads or saves it. Documents opened with the same [resource policy](/docs/concepts/resource-limits) share its memory budget.

- **Rust:** handles are `Send` and `Sync`.
- **Python:** every call releases the GIL, so other threads run while it works.
- **JavaScript:** single-threaded. A handle belongs to the module instance that made it; it does not cross to another worker.

A [progress callback](/docs/concepts/long-operations) must not change the document its operation works on.

## API reference

### `Document.close`

Closes the document. Later calls on it and its dependent handles fail `DocumentClosed`; closing again does nothing. Never writes.

```rust
pub fn close(&self, options: &CloseOptions) -> Result<(), PdfError>
```
```ts
close(): Promise<void>
```
```python
def close(self) -> None
```

`CloseOptions` has no fields. Never fails. In JavaScript, `await using` closes at the end of the scope; in Python, `with`
closes at the end of the block.

In JavaScript, `close` does not free memory either: it is freed when the garbage collector collects the document and every page, annotation, bookmark and cursor of it.

### `Document.has_changes`

Whether the document differs from its source: after an edit, or for a document made by `Document.create` or `Document.split`.

```rust
pub fn has_changes(&self) -> Result<bool, PdfError>
```
```ts
hasChanges(): Promise<boolean>
```
```python
@property
def has_changes(self) -> bool
```

A save does not reset it; a document opened from the saved bytes has none. Fails with `DocumentClosed`.

### `Document.version`

The effective PDF version: the header's, or the catalog's `Version` entry when that is later (ISO 32000-2:2020, 7.5.2, 7.7.2).

```rust
pub fn version(&self) -> Result<Version, PdfError>
```
```ts
version(): Promise<[number, number]>
```
```python
@property
def version(self) -> tuple[int, int]
```

Returns a [`Version`](/docs/reference/types#version). To read only the header without opening, use [`header_version`](/docs/features/library). Fails with `DocumentClosed`, `Io`, `Malformed`, `LimitExceeded`, `BudgetExceeded`, `StaleHandle` or `Unsupported` when reading the catalog fails.

## Limits

- `revert`, which drops unsaved changes, is not implemented. Close and reopen instead.
