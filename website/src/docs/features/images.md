# Images

Draw a JPEG or PNG image on a page.

```rust
use starlightpdf::document::{Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::drawing::DrawImageOptions;
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{FileSinkOptions, Sink};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let page = document.page(&PageOptions::default())?;

let mut photo = FileSourceOptions::default();
photo.file = "photo.jpg".into();
let mut place = DrawImageOptions::default();
place.x = 72.0_f64;
place.y = 72.0_f64;
place.width = Some(200.0_f64);
page.draw_image(&Source::from_file(&photo)?, None, None, &place)?;

let mut out = FileSinkOptions::default();
out.file = "output.pdf".into();
drop(document.save(&Sink::from_file(&out)?, None, &SaveOptions::default())?);
```
```ts
import { readFile, writeFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
const page = await document.page({ index: 0 });

const photo = await Source.fromBytes(await readFile("photo.jpg"));
await page.drawImage(photo, null, null, { x: 72, y: 72, width: 200 });

const out = await Sink.inMemory();
await document.save(out);
await writeFile("output.pdf", await out.takeBytes());
```
```python
from starlightpdf import Document, Sink, Source

document = Document.open(Source.from_file("input.pdf"))
page = document.page(index=0)

page.draw_image(Source.from_file("photo.jpg"), x=72, y=72, width=200)

document.save(Sink.from_file("output.pdf"))
```

The image's top-left corner goes at `x`, `y`, in points from the top-left of the page as displayed; see
[Coordinates and units](/docs/concepts/coordinates). Give `width`, `height`, both or neither: one alone keeps the
image's ratio, neither draws one point per pixel (72 DPI). The image is drawn over the page's content.

> The image is read from its source again when you save. Keep the source unchanged until then.

## Usage

Each example below continues the first one on this page; save afterwards.

### Draw into a box

Both sides given: the image is stretched to fill them.

```rust
let mut logo = FileSourceOptions::default();
logo.file = "logo.png".into();
let mut banner = DrawImageOptions::default();
banner.x = 400.0_f64;
banner.y = 20.0_f64;
banner.width = Some(140.0_f64);
banner.height = Some(40.0_f64);
page.draw_image(&Source::from_file(&logo)?, None, None, &banner)?;
```
```ts
const logo = await Source.fromBytes(await readFile("logo.png"));
await page.drawImage(logo, null, null, { x: 400, y: 20, width: 140, height: 40 });
```
```python
page.draw_image(Source.from_file("logo.png"), x=400, y=20, width=140, height=40)
```

### Draw at the image's own size

```rust
let mut corner = DrawImageOptions::default();
corner.x = 300.0_f64;
corner.y = 300.0_f64;
page.draw_image(&Source::from_file(&photo)?, None, None, &corner)?;
```
```ts
await page.drawImage(photo, null, null, { x: 300, y: 300 });
```
```python
page.draw_image(Source.from_file("photo.jpg"), x=300, y=300)
```

## API reference

### `Page.draw_image`

Draws an image file on the page.

```rust
pub fn draw_image(
    &self,
    image: &Source,
    mask: Option<&Source>,
    layer: Option<&Layer>,
    options: &DrawImageOptions,
) -> Result<(), PdfError>
```
```ts
drawImage(image: Source, mask?: Source | null, _layer?: null, options?: DrawImageOptions): Promise<void>
```
```python
def draw_image(
    self,
    image: Source,
    mask: Source | None = None,
    layer: None = None,
    *,
    x: float = 0.0,
    y: float = 0.0,
    width: float | None = None,
    height: float | None = None,
    ignore_orientation: bool = False,
    format: ImageFormat | None = None,
    frame: int = 0,
    opacity: float | None = None,
) -> None
```

| Option               | Type                                               | Default                    | Description                                               |
| -------------------- | -------------------------------------------------- | -------------------------- | --------------------------------------------------------- |
| `image`              | [source](/docs/features/sources)                   | required                   | A JPEG or PNG file.                                       |
| `mask`               | source                                             | none                       | Must be none.                                             |
| `layer`              | layer                                              | none                       | Must be none.                                             |
| `x`                  | number                                             | 0                          | Left edge.                                                |
| `y`                  | number                                             | 0                          | Top edge.                                                 |
| `width`              | number                                             | from `height`, else 72 DPI | Points; greater than 0.                                   |
| `height`             | number                                             | from `width`, else 72 DPI  | Points; greater than 0.                                   |
| `ignore_orientation` | boolean                                            | `false`                    | Draw the pixels as stored, ignoring the Exif orientation. |
| `format`             | [`ImageFormat`](/docs/reference/types#imageformat) | detected                   | `Jpeg` or `Png`.                                          |
| `frame`              | integer                                            | 0                          | Must be 0.                                                |
| `opacity`            | number                                             | 1                          | Must be unset.                                            |

The image keeps its ICC profile, and a PNG's alpha channel becomes a soft mask.

Fails with:

- `InvalidArgument` for a size that is not positive and finite, an `x` or `y` that is not finite or out of range,
  or a `frame` other than 0.
- `NotImplemented` for a `mask`, a `layer` or an `opacity`.
- `Unsupported` for a format other than JPEG and PNG, or a feature of the file it does not read.
- `Malformed` for a damaged image file, or one that is not the `format` given.
- `NotSeekable` for a forward-only source.

## Limits

- Only JPEG and PNG are read. `ImageFormat` names 37 formats; the others fail `Unsupported`.
- `mask`, `layer` and `opacity` fail `NotImplemented`; `frame` must be 0.
- `Page.draw_text`, `Page.draw_path`, `Page.draw_barcode`, `Page.draw_chart`, `Page.images` and
  `Document.add_font` exist in Rust only and fail `NotImplemented`. See
  [Not yet implemented](/docs/reference/unimplemented).
