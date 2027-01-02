# Pages

Read a page's size and rotation, turn, crop and scale it, and add blank pages.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::page::BoundaryOptions;

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
writeln!(io::stdout(), "{} pages", document.page_count()?)?;

let mut options = PageOptions::default();
options.index = 0;
let page = document.page(&options)?;
let crop = page.boundary(&BoundaryOptions::default())?;
let size = format!("{} x {} pt", crop.width, crop.height);
let rotation = page.rotation()?;
writeln!(io::stdout(), "{size}, rotated {rotation} degrees")?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

const bytes = await readFile("input.pdf");
await using document = await Document.open(await Source.fromBytes(bytes));
console.log(`${await document.pageCount()} pages`);

const page = await document.page({ index: 0 });
const crop = await page.boundary();
console.log(`${crop.width} x ${crop.height} pt, rotated ${await page.rotation()} degrees`);
```
```python
import sys

from starlightpdf import Document, Source

document = Document.open(Source.from_file("input.pdf"))
sys.stdout.write(f"{document.page_count} pages\n")

page = document.page(index=0)
crop = page.boundary()
sys.stdout.write(f"{crop.width} x {crop.height} pt, rotated {page.rotation} degrees\n")
```

Pages count from 0. A `Page` is a [handle](/docs/concepts/documents): it follows its page when pages are inserted
before it, and fails `DocumentClosed` once its document is closed. Changes stay in the document until you
[save](/docs/features/save) it.

## Usage

Each example below continues the first one on this page, where `input.pdf` has three unrotated Letter pages.

### Visit every page

```rust
for index in 0..document.page_count()? {
    let mut each = PageOptions::default();
    each.index = index;
    let degrees = document.page(&each)?.rotation()?;
    writeln!(io::stdout(), "{index}: {degrees} degrees")?;
}
```
```ts
for (let index = 0; index < (await document.pageCount()); index++) {
  console.log(`${index}: ${await (await document.page({ index })).rotation()} degrees`);
}
```
```python
for index, page in enumerate(document.pages):
    sys.stdout.write(f"{index}: {page.rotation} degrees\n")
```

### Read a boundary

Boundaries are in default user space: points, origin bottom-left, y up. See
[Coordinates and units](/docs/concepts/coordinates).

```rust
use starlightpdf::page::{Boundary, Rect};

let mut media = BoundaryOptions::default();
media.kind = Boundary::Media;
let Rect {
    x,
    y,
    width,
    height,
    ..
} = page.boundary(&media)?;
writeln!(io::stdout(), "{x} {y} {width} {height}")?;
```
```ts
const rect = await page.boundary({ kind: "Media" });
console.log(rect.x, rect.y, rect.width, rect.height);
```
```python
rect = page.boundary(kind="Media")
sys.stdout.write(f"{rect.x} {rect.y} {rect.width} {rect.height}\n")
```

### Read the displayed size

`size` is in points, after the crop box, the rotation and `UserUnit`. Use it to size a
[render](/docs/features/render) before making it.

```rust
let displayed = page.size()?;
writeln!(io::stdout(), "{} x {}", displayed.width, displayed.height)?; // 612 x 792
```
```ts
const displayed = await page.size();
console.log(`${displayed.width} x ${displayed.height}`); // 612 x 792
```
```python
displayed = page.size
sys.stdout.write(f"{displayed.width} x {displayed.height}\n")  # 612.0 x 792.0
```

### Rotate

`rotate_by` turns clockwise from the current rotation; `set_rotation` sets it.

```rust
use starlightpdf::page::{RotateByOptions, SetRotationOptions};

let mut by = RotateByOptions::default();
by.degrees = -90_i32;
page.rotate_by(&by)?;
writeln!(io::stdout(), "{}", page.rotation()?)?; // 270

let mut to = SetRotationOptions::default();
to.degrees = 180;
page.set_rotation(&to)?;
writeln!(io::stdout(), "{}", page.rotation()?)?; // 180
```
```ts
await page.rotateBy({ degrees: -90 });
console.log(await page.rotation()); // 270

await page.setRotation({ degrees: 180 });
console.log(await page.rotation()); // 180
```
```python
page.rotate_by(degrees=-90)
sys.stdout.write(f"{page.rotation}\n")  # 270

page.set_rotation(degrees=180)
sys.stdout.write(f"{page.rotation}\n")  # 180
```

### Crop and scale

`set_boundary` sets a boundary in default user space; `scale_by` scales the page with its content.

```rust
use starlightpdf::page::{ScaleByOptions, SetBoundaryOptions};

let mut margins = SetBoundaryOptions::default();
margins.x = 36.0_f64;
margins.y = 36.0_f64;
margins.width = 540.0_f64;
margins.height = 720.0_f64;
page.set_boundary(&margins)?;

let mut half = ScaleByOptions::default();
half.scale = 0.5_f64;
page.scale_by(&half)?;
let cropped = page.boundary(&BoundaryOptions::default())?;
writeln!(io::stdout(), "{} x {}", cropped.width, cropped.height)?; // 270 x 360
```
```ts
await page.setBoundary({ x: 36, y: 36, width: 540, height: 720 });
await page.scaleBy({ scale: 0.5 });
const cropped = await page.boundary();
console.log(`${cropped.width} x ${cropped.height}`); // 270 x 360
```
```python
page.set_boundary(x=36, y=36, width=540, height=720)
page.scale_by(scale=0.5)
cropped = page.boundary()
sys.stdout.write(f"{cropped.width} x {cropped.height}\n")  # 270.0 x 360.0
```

### Map displayed points to user space

`user_space_matrix` maps a point on the displayed page, origin top-left, to default user space.

```rust
let matrix = page.user_space_matrix()?;
writeln!(io::stdout(), "{} {}", matrix.dx, matrix.dy)?; // 0 792, the top-left corner
```
```ts
const matrix = await page.userSpaceMatrix();
console.log(matrix.dx, matrix.dy); // 0 792, the top-left corner
```
```python
matrix = page.user_space_matrix
sys.stdout.write(f"{matrix.dx} {matrix.dy}\n")  # 0.0 792.0, the top-left corner
```

### Insert a blank page

```rust
use starlightpdf::arrange::InsertBlankPageOptions;

let mut letter = InsertBlankPageOptions::default();
letter.width = Some(612.0_f64);
letter.height = Some(792.0_f64);
letter.index = Some(0);
drop(document.insert_blank_page(&letter)?);
```
```ts
await document.insertBlankPage({ width: 612, height: 792, index: 0 });
```
```python
document.insert_blank_page(width=612, height=792, index=0)
```

### Read the page object

`Page.id` names the page's object for the [object layer](/docs/features/objects).

```rust
use starlightpdf::objects::ObjectOptions;

let mut object = ObjectOptions::default();
object.id = page.id()?;
writeln!(io::stdout(), "{}", document.object(&object)?)?;
```
```ts
console.log(await document.object({ id: await page.id() }));
```
```python
sys.stdout.write(f"{document.object(page.id)}\n")
```

## API reference

### `Document.page`

The page at `index`.

```rust
pub fn page(&self, options: &PageOptions) -> Result<Page, PdfError>
```
```ts
page(options: { readonly index: number }): Promise<Page>
```
```python
def page(self, *, index: int) -> Page
```

| Option  | Type    | Default  | Description            |
| ------- | ------- | -------- | ---------------------- |
| `index` | integer | required | Zero-based page index. |

Returns a `Page`. Fails with `InvalidArgument` for an index past the last page. In Python, `document.pages` iterates
the pages as a list would, reading the next page at each step.

### `Document.page_count`

The number of pages the page tree reaches, skipping a kid that is missing or unreadable. That, or a wrong `Count` in the
file, is a warning; under `strict`, an error.

```rust
pub fn page_count(&self) -> Result<u32, PdfError>
```
```ts
pageCount(): Promise<number>
```
```python
@property
def page_count(self) -> int
```

### `Page.id`

The page's object number and generation.

```rust
pub fn id(&self) -> Result<ObjectId, PdfError>
```
```ts
id(): Promise<ObjectId>
```
```python
@property
def id(self) -> ObjectId
```

Returns an [`ObjectId`](/docs/reference/types#objectid).

### `Page.boundary`

A page boundary in default user space (ISO 32000-2:2020, 14.11.2).

```rust
pub fn boundary(&self, options: &BoundaryOptions) -> Result<Rect, PdfError>
```
```ts
boundary(options?: { readonly kind?: Boundary }): Promise<Rect>
```
```python
def boundary(self, *, kind: Boundary = "Crop") -> Rect
```

| Option | Type                                         | Default | Description                                |
| ------ | -------------------------------------------- | ------- | ------------------------------------------ |
| `kind` | [`Boundary`](/docs/reference/types#boundary) | `Crop`  | `Art`, `Bleed`, `Crop`, `Media` or `Trim`. |

Returns a [`Rect`](/docs/reference/types#rect). `MediaBox` and `CropBox` are inherited from the page tree. The crop
box defaults to the media box, the other boxes to the crop box; each is normalized and clipped to the media box. A
page without a media box is US Letter (612 × 792), with a warning; under `strict`, an error.

### `Page.rotation`

The rotation in degrees clockwise: 0, 90, 180 or 270, inherited from the page tree.

```rust
pub fn rotation(&self) -> Result<u16, PdfError>
```
```ts
rotation(): Promise<number>
```
```python
@property
def rotation(self) -> int
```

A stored real multiple of 90 reads as that integer and any other value as 0, each with a warning; under `strict`,
an error.

### `Page.size`

The size as displayed, in points: the crop box clipped to the media box, turned by the rotation, times `UserUnit`
(ISO 32000-2:2020, 7.7.3.3, 14.11.2).

```rust
pub fn size(&self) -> Result<Size, PdfError>
```
```ts
size(): Promise<Size>
```
```python
@property
def size(self) -> Size
```

Returns a [`Size`](/docs/reference/types#size), 0 by 0 when the crop box is wholly outside the media box.
[`render`](/docs/features/render) at `resolution` gives `size` × `resolution` / 72 pixels a side, rounded to nearest,
halves up, and at least 1. A page without a media box is US Letter (612 × 792), a wrong `Rotate` reads as in `rotation`
and a `UserUnit` not above 0 counts as 1, each with a warning; under `strict`, an error. Fails with `LimitExceeded` for
a size out of range.

### `Page.rotate_by`

Turns the page clockwise by `degrees` from its current rotation.

```rust
pub fn rotate_by(&self, options: &RotateByOptions) -> Result<(), PdfError>
```
```ts
rotateBy(options: { readonly degrees: number }): Promise<void>
```
```python
def rotate_by(self, *, degrees: int) -> None
```

| Option    | Type    | Default  | Description                                         |
| --------- | ------- | -------- | --------------------------------------------------- |
| `degrees` | integer | required | A multiple of 90; negative turns counter-clockwise. |

Writes the page's own `Rotate`. Fails with `InvalidArgument` when `degrees` is not a multiple of 90.

### `Page.set_rotation`

Sets the rotation.

```rust
pub fn set_rotation(&self, options: &SetRotationOptions) -> Result<(), PdfError>
```
```ts
setRotation(options: { readonly degrees: number }): Promise<void>
```
```python
def set_rotation(self, *, degrees: int) -> None
```

| Option    | Type    | Default  | Description                   |
| --------- | ------- | -------- | ----------------------------- |
| `degrees` | integer | required | 0, 90, 180 or 270, clockwise. |

Fails with `InvalidArgument` for any other value.

### `Page.set_boundary`

Sets a page boundary in default user space (ISO 32000-2:2020, 14.11.2).

```rust
pub fn set_boundary(&self, options: &SetBoundaryOptions) -> Result<(), PdfError>
```
```ts
setBoundary(options: SetBoundaryOptions): Promise<void>
```
```python
def set_boundary(
    self,
    *,
    kind: Boundary = "Crop",
    x: float,
    y: float,
    width: float,
    height: float,
) -> None
```

| Option   | Type                                         | Default                | Description                                |
| -------- | -------------------------------------------- | ---------------------- | ------------------------------------------ |
| `kind`   | [`Boundary`](/docs/reference/types#boundary) | `Crop`                 | `Art`, `Bleed`, `Crop`, `Media` or `Trim`. |
| `x`      | number                                       | 0; in Python, required | Left edge.                                 |
| `y`      | number                                       | 0; in Python, required | Bottom edge.                               |
| `width`  | number                                       | required               | Above 0.                                   |
| `height` | number                                       | required               | Above 0.                                   |

Writes the page's own box, so pages sharing an inherited one keep it. A box other than `Media` is stored clipped to the
media box. Setting `Media` keeps the content's place in user space and the other boxes within it, removing one wholly
outside. Fails with `InvalidArgument` for a width or height not above 0, a number not finite, or a box other than
`Media` wholly outside the media box.

### `Page.scale_by`

Scales the page about the origin of default user space.

```rust
pub fn scale_by(&self, options: &ScaleByOptions) -> Result<(), PdfError>
```
```ts
scaleBy(options: { readonly scale: number }): Promise<void>
```
```python
def scale_by(self, *, scale: float) -> None
```

| Option  | Type   | Default  | Description      |
| ------- | ------ | -------- | ---------------- |
| `scale` | number | required | Factor, above 0. |

Scales every boundary, the content and the annotations; `Rotate` and `UserUnit` stay. Fails with `InvalidArgument` for
a scale not above 0 or not finite, or a result that cannot be written. A failure changes nothing.

### `Page.user_space_matrix`

Maps displayed coordinates, points from the displayed page's top-left, to default user space (ISO 32000-2:2020,
8.3.2.3).

```rust
pub fn user_space_matrix(&self) -> Result<Matrix, PdfError>
```
```ts
userSpaceMatrix(): Promise<Matrix>
```
```python
@property
def user_space_matrix(self) -> Matrix
```

Returns a [`Matrix`](/docs/reference/types#matrix) holding the rotation, crop box offset and `UserUnit`. A `Rotate` not
a multiple of 90 counts as 0 and a `UserUnit` not above 0 as 1.

### `Document.insert_blank_page`

Inserts an empty page.

```rust
pub fn insert_blank_page(&self, options: &InsertBlankPageOptions) -> Result<Page, PdfError>
```
```ts
insertBlankPage(options?: InsertBlankPageOptions): Promise<Page>
```
```python
def insert_blank_page(
    self,
    *,
    width: float | None = None,
    height: float | None = None,
    index: int | None = None,
) -> Page
```

| Option   | Type    | Default             | Description                              |
| -------- | ------- | ------------------- | ---------------------------------------- |
| `width`  | number  | 595.2756 (A4)       | Points.                                  |
| `height` | number  | 841.8898 (A4)       | Points.                                  |
| `index`  | integer | after the last page | The new page's index, 0 to `page_count`. |

Returns the new `Page`. Fails with `InvalidArgument` for a side that is not a positive finite number, or an index past
`page_count`.

## Limits

- Pages cannot be deleted or moved yet: `Page.delete`, `Page.index` and `Page.set_index` exist in Rust only and fail
  `NotImplemented`. So do `Page.label`, `Page.transition`, `Page.set_transition` and `Page.superimpose`. See
  [Not yet implemented](/docs/reference/unimplemented).
- A crop hides content without removing it.
- Bookmarks and links pointing into a scaled page keep their coordinates.
- To reorder or drop pages, copy the ones you want into a new document: see
  [Combine and split](/docs/features/arrange).
- No language has a sequence of pages yet; loop over the indexes, as above.
