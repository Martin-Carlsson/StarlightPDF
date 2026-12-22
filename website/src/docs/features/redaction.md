# Redaction

Remove content from pages for good: mark areas, then apply the marks.

```rust
use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind};
use starlightpdf::document::{Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::edit::ApplyRedactionsOptions;
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{FileSinkOptions, Sink};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let page = document.page(&PageOptions::default())?;

let mut mark = AddAnnotationOptions::default();
mark.kind = AnnotationKind::Redact;
mark.x = 70.0_f64;
mark.y = 60.0_f64;
mark.width = 8.0_f64;
mark.height = 16.0_f64;
mark.color = "#000".into();
drop(page.add_annotation(None, &mark)?);

document.apply_redactions(None, &ApplyRedactionsOptions::default())?;

let mut out = FileSinkOptions::default();
out.file = "redacted.pdf".into();
drop(document.save(&Sink::from_file(&out)?, None, &SaveOptions::default())?);
```
```ts
import { readFile, writeFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
const page = await document.page({ index: 0 });

await page.addAnnotation(null, { kind: "Redact", x: 70, y: 60, width: 8, height: 16, color: "#000" });

await document.applyRedactions();

const out = await Sink.inMemory();
await document.save(out);
await writeFile("redacted.pdf", await out.takeBytes());
```
```python
from starlightpdf import Document, Sink, Source

document = Document.open(Source.from_file("input.pdf"))
page = document.page(index=0)

page.add_annotation(None, kind="Redact", x=70, y=60, width=8, height=16, color="#000")

document.apply_redactions()

document.save(Sink.from_file("redacted.pdf"))
```

A redaction mark is a `Redact` annotation. Adding one removes nothing. `apply_redactions` removes what lies under
the marks, fills each mark's area with its colour, and deletes the marks. [Save](/docs/features/save) to keep the
result.

## Usage

Each example below continues the first one on this page, where `input.pdf` shows the text "AB" and the mark
covers the A.

### Check the result

The text under the mark is gone; the rest is still text.

```rust
use std::io::{self, Write as _};

use starlightpdf::extract::{BlockUnit, BlocksOptions};

let mut characters = BlocksOptions::default();
characters.unit = BlockUnit::Character;
let blocks = page.blocks(&characters)?;
while let Some(block) = blocks.next()? {
    writeln!(io::stdout(), "{}", block.text)?; // B
}
```
```ts
for await (const block of page.blocks({ unit: "Character" })) {
  console.log(block.text); // B
}
```
```python
import sys

for block in page.blocks(unit="Character"):
    sys.stdout.write(f"{block.text}\n")  # B
```

### Mark several areas

`quads` takes eight numbers per quadrilateral: four corners, each as x then y. It replaces the rectangle.

```rust
let first: [f64; 8] = [79.0, 60.0, 88.0, 60.0, 79.0, 76.0, 88.0, 76.0];
let second: [f64; 8] = [100.0, 60.0, 120.0, 60.0, 100.0, 76.0, 120.0, 76.0];
let mut over = AddAnnotationOptions::default();
over.kind = AnnotationKind::Redact;
over.quads = [first, second].concat();
drop(page.add_annotation(None, &over)?);
```
```ts
const first = [79, 60, 88, 60, 79, 76, 88, 76];
const second = [100, 60, 120, 60, 100, 76, 120, 76];
await page.addAnnotation(null, { kind: "Redact", quads: [...first, ...second] });
```
```python
first = [79, 60, 88, 60, 79, 76, 88, 76]
second = [100, 60, 120, 60, 100, 76, 120, 76]
page.add_annotation(None, kind="Redact", quads=[*first, *second])
```

### Apply on some pages

```rust
let mut first = ApplyRedactionsOptions::default();
first.pages = Some(vec![0]);
document.apply_redactions(None, &first)?;
```
```ts
await document.applyRedactions(null, { pages: [0] });
```
```python
document.apply_redactions(pages=[0])
```

## What is removed

- **Text:** every glyph whose box meets a mark. The rest stays text, in place.
- **Images:** an image wholly under a mark is removed. In one partly under, each sample a mark meets becomes
  transparent; the copy is stored losslessly.
- **Vector graphics:** paths are cut so no point inside a mark remains. Shadings and patterns are clipped; a mesh
  shading loses each element that meets a mark.
- **Annotations** whose rectangle meets a mark, with their popups, and form fields whose widget it meets.
- The page's thumbnail, and the metadata, private data and associated files of the page and of the forms and images
  a mark changes.
- Alternate and actual text that marked content or the structure tree gives for what is removed.
- Objects only the removed content used, unless another page draws them.

What stays: bookmarks, the document's info dictionary and metadata, embedded files, and everything other pages show.

## API reference

### `Page.add_annotation`

Adds an annotation. Only redaction marks are implemented.

```rust
pub fn add_annotation(
    &self,
    data: Option<&Source>,
    options: &AddAnnotationOptions,
) -> Result<Annotation, PdfError>
```
```ts
addAnnotation(data: Source | null, options: AddAnnotationOptions): Promise<Annotation>
```
```python
def add_annotation(
    self,
    data: Source | None,
    *,
    kind: AnnotationKind = "Note",
    x: float = 0.0,
    y: float = 0.0,
    width: float = 0.0,
    height: float = 0.0,
    quads: list[float] = [],
    color: str = "",
) -> Annotation
```

| Option   | Type                                                     | Default  | Description                                                                                             |
| -------- | -------------------------------------------------------- | -------- | ------------------------------------------------------------------------------------------------------- |
| `data`   | source                                                   | required | Must be none for `Redact`.                                                                              |
| `kind`   | [`AnnotationKind`](/docs/reference/types#annotationkind) | `Note`   | Must be `Redact`.                                                                                       |
| `x`      | number                                                   | 0        | Left edge.                                                                                              |
| `y`      | number                                                   | 0        | Top edge.                                                                                               |
| `width`  | number                                                   | 0        | Greater than 0 unless `quads` is given.                                                                 |
| `height` | number                                                   | 0        | Greater than 0 unless `quads` is given.                                                                 |
| `quads`  | number list                                              | empty    | Eight numbers per quadrilateral; each must enclose an area. Replaces the rectangle.                     |
| `color`  | string                                                   | empty    | The fill applying leaves: `#rgb`, `#rrggbb` or `device-cmyk(c m y k)`. Empty leaves the area unpainted. |

Positions are points from the top-left of the page as displayed; see [Coordinates and units](/docs/concepts/coordinates).
They hold for the page's current rotation and crop box. Rust's `AddAnnotationOptions` has more fields (`author`,
`contents`, `icon`, `line_ending`, `name`, `opacity`, `path`, `popup`, `target`) for other kinds; a mark ignores them.

Returns the new [`Annotation`](/docs/features/annotations). Fails with `NotImplemented` for a kind other than
`Redact`, and with `InvalidArgument` for a size that is not positive, quadrilaterals that are not eight numbers each
or enclose no area, an invalid colour, or `data` given.

### `Document.apply_redactions`

Applies the redaction marks.

```rust
pub fn apply_redactions(
    &self,
    progress: Option<&dyn Progress>,
    options: &ApplyRedactionsOptions,
) -> Result<(), PdfError>
```
```ts
applyRedactions(progress?: Progress | null, options?: { readonly pages?: readonly number[] }): Promise<void>
```
```python
def apply_redactions(
    self,
    progress: Callable[[int, int], bool] | None = None,
    *,
    pages: list[int] | None = None,
) -> None
```

| Option  | Type         | Default   | Description                                        |
| ------- | ------------ | --------- | -------------------------------------------------- |
| `pages` | integer list | all pages | Indexes of the pages to apply; empty applies none. |

All or nothing: a failure, a cancel included, leaves the document and its marks unchanged. `progress` works as in
[Progress and cancellation](/docs/concepts/long-operations).

Applying needs the rendering capability, as [`Page.render`](/docs/features/render) does: without it, a page with a
mark fails with `CapabilityMissing`.

> Save the result with a rewrite, the default. Any other save mode would keep the removed content in the file's old
> bytes, so it fails with `IncrementalRefused`.

Fails with:

- `InvalidArgument` for a page past the last.
- `Unsupported` for what cannot be removed for certain, leaving the document unchanged: text in a composite font
  the file does not embed, text whose glyph widths are unknown, an image in a filter it cannot read, text in a
  pattern cell, or a mesh shading drawn both under a mark and elsewhere.
- `Cancelled` when `progress` returns `false`.
- `CapabilityMissing` without the rendering capability.

## Limits

- A mark's outline colour (`C`) is not exposed; `color` is its interior colour (`IC`).
- Document-level data stays. Clear the info dictionary with
  [`Document.set_info_dictionary`](/docs/features/metadata); `Document.sanitize` exists in Rust only and fails
  `NotImplemented`, as does `Document.replace_text`.
