# API model

One API in Rust, JavaScript and Python: the same types, operations, options, defaults, units and error codes, spelled the way each language expects.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::page::{Boundary, BoundaryOptions};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

// A plain read: a method with no options.
writeln!(io::stdout(), "pages: {}", document.page_count()?)?;

// An operation: one option record; enums are variants.
let mut at = PageOptions::default();
at.index = 0;
let mut options = BoundaryOptions::default();
options.kind = Boundary::Media;
let width = document.page(&at)?.boundary(&options)?.width;
writeln!(io::stdout(), "width: {width}")?;

// A cursor: next() until None.
let bookmarks = document.bookmarks()?;
while let Some(bookmark) = bookmarks.next()? {
    writeln!(io::stdout(), "{}", bookmark.info()?.title)?;
}
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

const bytes = await readFile("input.pdf");
await using document = await Document.open(await Source.fromBytes(bytes));

// A plain read: an async method with no options.
console.log(`pages: ${await document.pageCount()}`);

// An operation: one options object, camelCase keys; enums are strings.
const page = await document.page({ index: 0 });
console.log(`width: ${(await page.boundary({ kind: "Media" })).width}`);

// A cursor: an async iterable.
for await (const bookmark of document.bookmarks()) {
  console.log((await bookmark.info()).title);
}
```
```python
import sys

from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as document:
    # A plain read: a property.
    sys.stdout.write(f"pages: {document.page_count}\n")

    # An operation: keyword-only arguments; enums are strings.
    page = document.page(index=0)
    sys.stdout.write(f"width: {page.boundary(kind='Media').width}\n")

    # A cursor: an iterator.
    for bookmark in document.bookmarks:
        sys.stdout.write(f"{bookmark.info.title}\n")
```

These docs name everything in snake_case with a dot, such as `Page.rotate_by` and `image_quality`. The code under each heading shows the exact spelling per language.

## Mapping

| Concept         | Rust                                        | JavaScript                                        | Python                              |
| --------------- | ------------------------------------------- | ------------------------------------------------- | ----------------------------------- |
| Names           | `rotate_by`, `image_quality`                | `rotateBy`, `imageQuality`                        | `rotate_by`, `image_quality`        |
| Calls           | synchronous                                 | `async`, returns a `Promise`                      | synchronous, releases the GIL       |
| Plain read      | `document.page_count()?`                    | `await document.pageCount()`                      | `document.page_count` (property)    |
| Options         | `&XOptions` struct                          | object literal, all keys optional unless required | keyword-only arguments              |
| Enum value      | `Boundary::Media`                           | `"Media"`                                         | `"Media"`                           |
| Cursor          | `cursor.next()?` returns `Option<T>`        | `for await (… of …)`                              | `for … in …`                        |
| Close           | `document.close(&CloseOptions::default())?` | `await document.close()` or `await using`         | `document.close()` or `with`        |
| PDF version     | `Version { major, minor }`                  | `[major, minor]`                                  | `(major, minor)`                    |
| Missing value   | `None`                                      | `null`                                            | `None`                              |
| Error           | `PdfError`, read with methods               | `PdfError` with properties                        | `PdfError` with attributes          |
| Error operation | `Document::page_count`                      | `Document.pageCount`                              | `Document.page_count`               |
| Resource policy | `ResourcePolicy::new(&options)?`            | `await ResourcePolicy.create(options)`            | `ResourcePolicy(warning_limit=100)` |
| Page index      | 0-based `u32`                               | 0-based number                                    | 0-based `int`                       |

## Operations and option records

Each operation takes one option record. Unset fields take the documented default; adding an option later breaks no caller.

- **Rust:** option structs are `#[non_exhaustive]`. Start from `Default::default()` and set fields; a struct literal does not compile.
- **JavaScript:** a plain object. Omitted keys take the default.
- **Python:** keyword-only arguments. What the operation works on, such as a sink, a progress callback or an object id, is positional: `document.save(sink, progress, image_quality=80)`.

A plain read of what the document holds takes no options: `page_count`, `version`, `has_changes`, `rotation`, `info_dictionary`. In Rust it is a method returning `Result`, in JavaScript an async method, in Python a property.

Rust modules group the types: `starlightpdf::document::Document`, `starlightpdf::input::Source`, `starlightpdf::output::Sink`, `starlightpdf::page::RotateByOptions`. At the crate root are only `PdfError`, `ErrorCode`, `Version`, `Capability` and the functions `library_version`, `capabilities` and `header_version`.

## Names

- A relative change ends in `_by` (`Page.rotate_by`); an absolute one starts with `set_` (`Page.set_rotation`).
- A `set_` record that holds several properties changes only those given. `Document.set_info_dictionary` with only `title` leaves the author alone.
- Edits return a light result, never a serialized document. Only `save` writes the document.

## Enums

An enum value is its variant name: `Boundary::Media` in Rust, the string `"Media"` in JavaScript and Python. Every Rust enum has `name()` and `FromStr`, which fails `InvalidArgument` for an unknown name. An unknown name is a `TypeError` in JavaScript and a `ValueError` in Python. See [Types](/docs/reference/types) for every enum and which values work today.

## Cursors

A large result comes one item at a time through a cursor: `Document.warnings`, `Document.bookmarks`, `Bookmark.children`, `Document.fields`, `Page.annotations`, `Page.blocks`, `Page.text`, `Document.split`, `image_frames`.

- **Rust:** `next()` returns `Result<Option<T>, PdfError>`; any item can fail.
- **JavaScript:** an `AsyncIterable`. The first `for await` lists what was there when the method was called; each later one starts over.
- **Python:** an iterator. A failing item raises `PdfError` from `next`.

## Selections

In an option record, unset is the neutral choice. A list of pages is unset for all pages and empty for none, so a computed empty list never runs an operation on everything. `Document.apply_redactions` with `pages` unset applies every page's marks; with `pages` empty it applies none.

## Pages and indexes

Pages are numbered from 0 in every language, like the language's own lists. Python rejects a negative index with `InvalidArgument`; it does not count from the end. Page numbers in a [target](/docs/features/bookmarks), such as `#page=3`, follow RFC 8118 and start at 1.

## Handles

`Document`, `Page`, `Annotation`, `Bookmark`, `Field`, `Source`, `Sink` and `ResourcePolicy` are handles: reference-counted, thread-safe references, in Rust too. See [Documents](/docs/concepts/documents).

## Language-specific

- Rust: [Rust](/docs/languages/rust)
- JavaScript: [JavaScript](/docs/languages/javascript)
- Python: [Python](/docs/languages/python)
