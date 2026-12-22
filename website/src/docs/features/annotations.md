# Annotations

List a page's annotations, read where they are, and delete them.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let page = document.page(&PageOptions::default())?;

let annotations = page.annotations()?;
while let Some(annotation) = annotations.next()? {
    let info = annotation.info()?;
    let size = format!("{} x {}", info.width, info.height);
    writeln!(
        io::stdout(),
        "{} at {}, {}: {size}",
        info.kind.name(),
        info.x,
        info.y
    )?;
}
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
const page = await document.page({ index: 0 });

for await (const annotation of page.annotations()) {
  const info = await annotation.info();
  console.log(`${info.kind} at ${info.x}, ${info.y}: ${info.width} x ${info.height}`);
}
```
```python
import sys

from starlightpdf import Document, Source

document = Document.open(Source.from_file("input.pdf"))
page = document.page(index=0)

for annotation in page.annotations:
    info = annotation.info
    sys.stdout.write(
        f"{info.kind} at {info.x}, {info.y}: {info.width} x {info.height}\n"
    )
```

## Usage

Each example below continues the first one on this page.

### Delete annotations

Collect them first: deleting an annotation also deletes its popup, and a handle to that popup then fails with
`StaleHandle`.

```rust
use starlightpdf::annotations::{AnnotationKind, DeleteAnnotationOptions};

let mut notes = Vec::new();
let all = page.annotations()?;
while let Some(annotation) = all.next()? {
    if annotation.info()?.kind == AnnotationKind::Note {
        notes.push(annotation);
    }
}
for note in notes {
    note.delete(&DeleteAnnotationOptions::default())?;
}
```
```ts
const notes = [];
for await (const annotation of page.annotations()) {
  if ((await annotation.info()).kind === "Note") notes.push(annotation);
}
for (const note of notes) await note.delete();
```
```python
notes = [a for a in page.annotations if a.info.kind == "Note"]
for note in notes:
    note.delete()
```

### Add a redaction mark

Only `Redact` can be added yet. See [Redaction](/docs/features/redaction).

```rust
use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind};

let mut mark = AddAnnotationOptions::default();
mark.kind = AnnotationKind::Redact;
mark.x = 10.0_f64;
mark.y = 10.0_f64;
mark.width = 100.0_f64;
mark.height = 20.0_f64;
drop(page.add_annotation(None, &mark)?);
```
```ts
await page.addAnnotation(null, { kind: "Redact", x: 10, y: 10, width: 100, height: 20 });
```
```python
page.add_annotation(None, kind="Redact", x=10, y=10, width=100, height=20)
```

## API reference

### `Page.annotations`

The page's annotations, popups, links and widgets included, as the page lists them now.

```rust
pub fn annotations(&self) -> Result<Annotations, PdfError>
```
```ts
annotations(): AsyncIterable<Annotation>
```
```python
@property
def annotations(self) -> Annotations
```

Returns a [cursor](/docs/concepts/api-model) of `Annotation` handles: `Annotations::next` in Rust, an async iterable
in JavaScript, an iterator in Python. An `Annotation` fails with `StaleHandle` once its page no longer lists it.

### `Annotation.info`

The annotation's kind, place, colour and quadrilaterals.

```rust
pub fn info(&self) -> Result<AnnotationInfo, PdfError>
```
```ts
info(): Promise<AnnotationInfo>
```
```python
@property
def info(self) -> AnnotationInfo
```

Returns an [`AnnotationInfo`](/docs/reference/types#annotationinfo):

| Field             | Type                                                     | Description                                                                        |
| ----------------- | -------------------------------------------------------- | ---------------------------------------------------------------------------------- |
| `kind`            | [`AnnotationKind`](/docs/reference/types#annotationkind) | `Other` for a subtype it does not know.                                            |
| `x`, `y`          | number                                                   | Top-left corner, in points from the top-left of the page as displayed.             |
| `width`, `height` | number                                                   | Size in points.                                                                    |
| `color`           | string                                                   | `#rrggbb` or `device-cmyk(…)`; a redaction mark's interior colour; empty for none. |
| `quads`           | number list                                              | Eight numbers per quadrilateral; empty for none.                                   |

Rust's `AnnotationInfo` also fills `opacity`; its other fields (`author`, `contents`, `icon`, `line_ending`,
`modified`, `name`, `path`, `popup`, `target`) are empty for now.

### `Annotation.delete`

Removes the annotation and its popup from the page.

```rust
pub fn delete(&self, options: &DeleteAnnotationOptions) -> Result<(), PdfError>
```
```ts
delete(): Promise<void>
```
```python
def delete(self) -> None
```

Fails with `InvalidArgument` for a popup (delete its parent instead) or a form field's widget, which cannot be
removed yet.

### `Page.add_annotation`

Adds an annotation. Only `Redact` is implemented; other kinds fail with `NotImplemented`. The signature and every
option are under [Redaction](/docs/features/redaction).

## Limits

- `Page.add_annotation` adds only `Redact`.
- `AnnotationInfo` holds kind, place, colour and quadrilaterals only (and `opacity` in Rust).
- `Annotation.set_info`, `Annotation.write_to`, `Document.generate_appearances` and `Document.flatten` exist in Rust
  only and fail `NotImplemented`. See [Not yet implemented](/docs/reference/unimplemented).
