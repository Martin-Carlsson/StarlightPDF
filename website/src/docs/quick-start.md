# Quick start

Open a PDF, count its pages, rotate the first page and save the result.

```rust
use core::error::Error;
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{FileSinkOptions, Sink};
use starlightpdf::page::RotateByOptions;

fn main() -> Result<(), Box<dyn Error>> {
    let mut input = FileSourceOptions::default();
    input.file = "input.pdf".into();
    let document = Document::open(&Source::from_file(&input)?, None, &OpenOptions::default())?;
    writeln!(io::stdout(), "pages: {}", document.page_count()?)?;

    let mut page = PageOptions::default();
    page.index = 0;
    let mut rotate = RotateByOptions::default();
    rotate.degrees = 90_i32;
    document.page(&page)?.rotate_by(&rotate)?;

    let mut output = FileSinkOptions::default();
    output.file = "output.pdf".into();
    let report = document.save(&Sink::from_file(&output)?, None, &SaveOptions::default())?;
    writeln!(io::stdout(), "saved: {} bytes", report.length)?;
    Ok(())
}
```
```ts
import { readFile, writeFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
console.log(`pages: ${await document.pageCount()}`);

const page = await document.page({ index: 0 });
await page.rotateBy({ degrees: 90 });

const sink = await Sink.inMemory();
const report = await document.save(sink);
await writeFile("output.pdf", await sink.takeBytes());
console.log(`saved: ${report.length} bytes`);
```
```python
import sys

from starlightpdf import Document, Sink, Source

with Document.open(Source.from_file("input.pdf")) as document:
    sys.stdout.write(f"pages: {document.page_count}\n")

    page = document.page(index=0)
    page.rotate_by(degrees=90)

    report = document.save(Sink.from_file("output.pdf"))
    sys.stdout.write(f"saved: {report.length} bytes\n")
```

Install the library first: see [Installation](/docs/installation).

## What happens

1. A source reads the input. Rust and Python read a file; JavaScript reads bytes you load. See [Sources](/docs/features/sources).
2. `Document.open` reads only what it needs. See [Open](/docs/features/open).
3. `Page.rotate_by` turns the page clockwise. The edit stays in memory; the input file is never changed. See [Pages](/docs/features/pages) and [Documents](/docs/concepts/documents).
4. `Document.save` writes the whole document to a sink and reports the bytes written. See [Save](/docs/features/save) and [Sinks](/docs/features/sinks).
5. Closing the document (end of `main`, `await using`, `with`) never writes.

Every call takes one set of options: a struct in Rust, an object in JavaScript, keyword arguments in Python. See [API model](/docs/concepts/api-model).

## When it fails

Every failure of the library is a `PdfError` with a stable `code`, such as `Io` when `Source.from_file` finds no file (Rust, Python) or `InvalidArgument` for a page index past the last. In JavaScript, Node's `readFile` throws its own error, and a value of the wrong type is a `TypeError` in both bindings. See [Errors and warnings](/docs/concepts/errors).

## Next

- [Render](/docs/features/render) a page to PNG or JPEG.
- [Combine and split](/docs/features/arrange) documents.
- [Redaction](/docs/features/redaction): remove content for good.
- Language notes: [Rust](/docs/languages/rust), [JavaScript](/docs/languages/javascript), [Python](/docs/languages/python).
