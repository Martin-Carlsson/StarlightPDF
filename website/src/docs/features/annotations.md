# Annotations

List a page's annotations and read what they say; add highlights, notes, shapes, lines, ink and links; change and
delete them.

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

Each example below continues the first one on this page. Positions are points from the top-left of the page as
displayed; see [Coordinates and units](/docs/concepts/coordinates).

### Read what they say

```rust
let listed = page.annotations()?;
while let Some(annotation) = listed.next()? {
    let about = annotation.info()?;
    let text = format!("{}{}", about.contents, about.target);
    writeln!(io::stdout(), "{}: {text}", about.author)?;
}
```
```ts
for await (const annotation of page.annotations()) {
  const about = await annotation.info();
  console.log(`${about.author}: ${about.contents}${about.target}`);
}
```
```python
for annotation in page.annotations:
    about = annotation.info
    sys.stdout.write(f"{about.author}: {about.contents}{about.target}\n")
```

### Highlight text

`quads` takes eight numbers per quadrilateral, one per line of text: top left, top right, bottom left, bottom right,
each x then y. A rectangle instead is one quadrilateral. `Underline`, `Strikeout` and `Squiggly` work the same.

```rust
use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind};

let first: [f64; 8] = [10.0, 20.0, 90.0, 20.0, 10.0, 32.0, 90.0, 32.0];
let second: [f64; 8] = [10.0, 34.0, 50.0, 34.0, 10.0, 46.0, 50.0, 46.0];
let mut marker = AddAnnotationOptions::default();
marker.kind = AnnotationKind::Highlight;
marker.quads = [first, second].concat();
marker.author = "Ada".into();
marker.contents = "Check these figures.".into();
drop(page.add_annotation(None, &marker)?);
```
```ts
const first = [10, 20, 90, 20, 10, 32, 90, 32];
const second = [10, 34, 50, 34, 10, 46, 50, 46];
const quads = [...first, ...second];
await page.addAnnotation(null, { kind: "Highlight", quads, author: "Ada", contents: "Check these figures." });
```
```python
first = [10, 20, 90, 20, 10, 32, 90, 32]
second = [10, 34, 50, 34, 10, 46, 50, 46]
page.add_annotation(
    None,
    kind="Highlight",
    quads=[*first, *second],
    author="Ada",
    contents="Check these figures.",
)
```

### Add a note

A note is a 20 by 20 icon at `x`, `y`. `popup` adds the popup a viewer opens to show `contents`.

```rust
use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind};

let mut note = AddAnnotationOptions::default();
note.kind = AnnotationKind::Note;
note.x = 150.0_f64;
note.y = 20.0_f64;
note.icon = "Comment".into();
note.popup = true;
note.contents = "Is this figure current?".into();
drop(page.add_annotation(None, &note)?);
```
```ts
await page.addAnnotation(null, {
  kind: "Note",
  x: 150,
  y: 20,
  icon: "Comment",
  popup: true,
  contents: "Is this figure current?",
});
```
```python
page.add_annotation(
    None,
    kind="Note",
    x=150,
    y=20,
    icon="Comment",
    popup=True,
    contents="Is this figure current?",
)
```

### Draw shapes, lines and ink

`path` is SVG path data of straight segments. In ink, each `M` starts a stroke.

```rust
use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind, LineEnding};

let mut frame = AddAnnotationOptions::default();
frame.kind = AnnotationKind::Rectangle;
frame.x = 20.0_f64;
frame.y = 30.0_f64;
frame.width = 60.0_f64;
frame.height = 40.0_f64;
frame.color = "#00f".into();
drop(page.add_annotation(None, &frame)?);

let mut arrow = AddAnnotationOptions::default();
arrow.kind = AnnotationKind::Line;
arrow.path = "M 20 100 L 120 150".into();
arrow.line_ending = LineEnding::OpenArrow;
drop(page.add_annotation(None, &arrow)?);

let mut ink = AddAnnotationOptions::default();
ink.kind = AnnotationKind::Ink;
ink.path = "M 130 30 L 150 50 L 170 30 M 130 60 L 170 60".into();
drop(page.add_annotation(None, &ink)?);
```
```ts
await page.addAnnotation(null, { kind: "Rectangle", x: 20, y: 30, width: 60, height: 40, color: "#00f" });
await page.addAnnotation(null, { kind: "Line", path: "M 20 100 L 120 150", lineEnding: "OpenArrow" });
await page.addAnnotation(null, { kind: "Ink", path: "M 130 30 L 150 50 L 170 30 M 130 60 L 170 60" });
```
```python
page.add_annotation(
    None, kind="Rectangle", x=20, y=30, width=60, height=40, color="#00f"
)
page.add_annotation(
    None, kind="Line", path="M 20 100 L 120 150", line_ending="OpenArrow"
)
page.add_annotation(
    None, kind="Ink", path="M 130 30 L 150 50 L 170 30 M 130 60 L 170 60"
)
```

### Add a link

`target` is a URI or a page of the document, as [bookmark targets](/docs/features/bookmarks#targets) are.

```rust
use starlightpdf::annotations::{AddAnnotationOptions, AnnotationKind};

let mut web = AddAnnotationOptions::default();
web.kind = AnnotationKind::Link;
web.x = 20.0_f64;
web.y = 160.0_f64;
web.width = 80.0_f64;
web.height = 12.0_f64;
web.target = "https://example.com".into();
drop(page.add_annotation(None, &web)?);

web.x = 110.0_f64;
web.target = "#page=2".into();
drop(page.add_annotation(None, &web)?);
```
```ts
await page.addAnnotation(null, { kind: "Link", x: 20, y: 160, width: 80, height: 12, target: "https://example.com" });
await page.addAnnotation(null, { kind: "Link", x: 110, y: 160, width: 80, height: 12, target: "#page=2" });
```
```python
page.add_annotation(
    None, kind="Link", x=20, y=160, width=80, height=12, target="https://example.com"
)
page.add_annotation(
    None, kind="Link", x=110, y=160, width=80, height=12, target="#page=2"
)
```

### Change an annotation

Only the properties given change.

```rust
use starlightpdf::annotations::{AnnotationKind, SetAnnotationInfoOptions};

let mut done = SetAnnotationInfoOptions::default();
done.contents = Some("Done.".into());
done.color = Some("#0c0".into());
let all = page.annotations()?;
while let Some(annotation) = all.next()? {
    if annotation.info()?.kind == AnnotationKind::Note {
        annotation.set_info(&done)?;
    }
}
```
```ts
for await (const annotation of page.annotations()) {
  if ((await annotation.info()).kind === "Note") await annotation.setInfo({ contents: "Done.", color: "#0c0" });
}
```
```python
for annotation in page.annotations:
    if annotation.info.kind == "Note":
        annotation.set_info(contents="Done.", color="#0c0")
```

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

See [Redaction](/docs/features/redaction).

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

### Kinds

Every kind below takes `author`, `contents`, `color` and `opacity`; any other option given fails `InvalidArgument`.

| Kind                                              | Takes                                                                     |
| ------------------------------------------------- | ------------------------------------------------------------------------- |
| `Highlight`, `Underline`, `Strikeout`, `Squiggly` | `quads`, or `x`, `y`, `width`, `height` as one quadrilateral.             |
| `Note`                                            | `x`, `y`, `icon`, `popup`. Its size is 20 by 20.                          |
| `Rectangle`, `Ellipse`                            | `x`, `y`, `width`, `height`. An ellipse fills the rectangle.              |
| `Line`                                            | `path` of one segment, `line_ending`.                                     |
| `Polyline`                                        | `path` of one run of 2 or more points, `line_ending`.                     |
| `Polygon`                                         | `path` of one run of 3 or more points; it is closed, with or without `Z`. |
| `Ink`                                             | `path` of 1 or more runs, each of 2 or more points.                       |
| `Link`                                            | `x`, `y`, `width`, `height`, `target` (required).                         |
| `Redact`                                          | `quads`, or the rectangle. See [Redaction](/docs/features/redaction).     |

Each kind but `Link` and `Redact` gets an appearance (ISO 32000-2:2020, 12.5.5), so every viewer shows it alike: a
highlight multiplies its colour over the page; shapes, lines and ink are stroked 1 point wide. A path's `x`, `y`,
`width` and `height` are its points' bounds widened by 0.5, half the stroke, or by 5 with an arrowhead.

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

The annotation's properties.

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

| Field             | Type                                                     | Description                                                                                                        |
| ----------------- | -------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| `kind`            | [`AnnotationKind`](/docs/reference/types#annotationkind) | `Other` for a subtype it does not know.                                                                            |
| `x`, `y`          | number                                                   | Top-left corner.                                                                                                   |
| `width`, `height` | number                                                   | Size in points.                                                                                                    |
| `quads`           | number list                                              | Eight numbers per quadrilateral; empty for none.                                                                   |
| `path`            | string                                                   | A line's, polyline's, polygon's or ink's points: `M x y L x y …`, a polygon ending `Z`, each ink run starting `M`. |
| `line_ending`     | [`LineEnding`](/docs/reference/types#lineending)         | At a line's or polyline's last point.                                                                              |
| `icon`            | string                                                   | A note's icon, `Note` when the file names none; empty for other kinds.                                             |
| `popup`           | bool                                                     | Has a popup.                                                                                                       |
| `target`          | string                                                   | Where a link goes, as [bookmark targets](/docs/features/bookmarks#targets) are; empty for none.                    |
| `name`            | string                                                   | Empty.                                                                                                             |
| `color`           | string                                                   | `#rrggbb` or `device-cmyk(…)`; a redaction mark's interior colour; empty for none.                                 |
| `opacity`         | number                                                   | 0 to 1.                                                                                                            |
| `author`          | string                                                   | The author; empty for a widget, whose `T` names its field.                                                         |
| `contents`        | string                                                   | The text.                                                                                                          |
| `modified`        | string                                                   | When it last changed, ISO 8601; empty when absent or unreadable.                                                   |

An entry the file gets wrong reads as empty.

### `Annotation.set_info`

Changes the annotation's properties.

```rust
pub fn set_info(&self, options: &SetAnnotationInfoOptions) -> Result<(), PdfError>
```
```ts
setInfo(options: SetAnnotationInfoOptions): Promise<void>
```
```python
def set_info(
    self,
    *,
    x: float | None = None,
    y: float | None = None,
    width: float | None = None,
    height: float | None = None,
    target: str | None = None,
    color: str | None = None,
    opacity: float | None = None,
    author: str | None = None,
    contents: str | None = None,
) -> None
```

| Option               | Type   | Description                                             |
| -------------------- | ------ | ------------------------------------------------------- |
| `x`, `y`             | number | Top-left corner.                                        |
| `width`, `height`    | number | Size, keeping the top-left corner; not for a note.      |
| `target`             | string | A link's target.                                        |
| `color`              | string | As in `add_annotation`; empty gives the kind's default. |
| `opacity`            | number | 0 to 1.                                                 |
| `author`, `contents` | string | Empty removes it. Not `author` for a widget or media.   |

Every option defaults to unset, which changes nothing. Quadrilaterals and paths move and scale with the rectangle; a
popup stays. Highlights, notes, shapes, lines and ink get a new appearance when `color`, `opacity`, `x`, `y`, `width` or
`height` is given.

Fails with:

- `InvalidArgument` for an option the kind does not take, a colour or target not valid, or a size that is not positive.
- `NotImplemented` for a `javascript:` target.
- `Unsupported` for `color`, `opacity`, `width` or `height` of another kind, such as free text or a redaction mark, that
  has an appearance, which the library cannot draw anew. `x` and `y` move it.

A failure changes nothing.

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

Adds an annotation of a kind under [Kinds](#kinds).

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
    path: str = "",
    line_ending: LineEnding = "Plain",
    icon: str = "",
    popup: bool = False,
    target: str = "",
    name: str = "",
    color: str = "",
    opacity: float | None = None,
    author: str = "",
    contents: str = "",
) -> Annotation
```

| Option            | Type                                                     | Default  | Description                                                                                                                      |
| ----------------- | -------------------------------------------------------- | -------- | -------------------------------------------------------------------------------------------------------------------------------- |
| `data`            | source                                                   | required | Must be none.                                                                                                                    |
| `kind`            | [`AnnotationKind`](/docs/reference/types#annotationkind) | `Note`   | The kind.                                                                                                                        |
| `x`, `y`          | number                                                   | 0        | Top-left corner.                                                                                                                 |
| `width`, `height` | number                                                   | 0        | Size; greater than 0 unless `quads` is given.                                                                                    |
| `quads`           | number list                                              | empty    | Eight numbers per quadrilateral; each must enclose an area. Replaces the rectangle.                                              |
| `path`            | string                                                   | empty    | SVG path data: `M L H V Z`, absolute or relative (SVG 2, 9.3).                                                                   |
| `line_ending`     | [`LineEnding`](/docs/reference/types#lineending)         | `Plain`  | At the path's last point.                                                                                                        |
| `icon`            | string                                                   | empty    | `Comment`, `Help`, `Insert`, `Key`, `NewParagraph`, `Note` or `Paragraph` (ISO 32000-2:2020, 12.5.6.4); empty is `Note`.         |
| `popup`           | bool                                                     | `false`  | Add a popup.                                                                                                                     |
| `target`          | string                                                   | empty    | Where a link goes; see [Targets](/docs/features/bookmarks#targets).                                                              |
| `name`            | string                                                   | empty    | Must be empty.                                                                                                                   |
| `color`           | string                                                   | empty    | `#rgb`, `#rrggbb` or `device-cmyk(c m y k)`. Empty: yellow for a highlight or note, none for a link or redaction mark, else red. |
| `opacity`         | number                                                   | 1        | 0 to 1.                                                                                                                          |
| `author`          | string                                                   | empty    | The author.                                                                                                                      |
| `contents`        | string                                                   | empty    | The text.                                                                                                                        |

Returns the new `Annotation`. Fails with:

- `InvalidArgument` for an option the kind does not take; a size that is not positive; quadrilaterals that are not
  eight numbers each or enclose no area; a path that is empty, has a curve or has too few points; a link without a
  target; an icon, colour or target not valid; or `data` given.
- `NotImplemented` for `FreeText`, `RubberStamp`, `FileAttachment`, `Media`, `Model3d`, `Popup`, `Widget` or `Other`,
  and for a `javascript:` target.

A failure changes nothing.

## Limits

- Free text, stamps, file attachments, media and 3D models cannot be added; `name` is never read.
- Shapes have no fill colour, and outlines are always 1 point wide and solid.
- `modified` is read, never written.
- `LineEnding` has three of the standard's ten endings, and only at a path's end.
- `Annotation.write_to`, `Document.generate_appearances` and `Document.flatten` exist in Rust only and fail
  `NotImplemented`. See [Not yet implemented](/docs/reference/unimplemented).
