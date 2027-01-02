# Images

Draw a JPEG, PNG or TIFF image on a page, and read the sizes of an image file's frames.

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

### Make a page of each frame

A TIFF file can hold several images, such as the pages of a fax: its frames. Read their sizes, then draw each at its
own size. Without a resolution, this draws one point per pixel.

```rust
use core::ops::{Div as _, Mul as _};

use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::images::image_frames;

let mut pages = FileSourceOptions::default();
pages.file = "scan.tif".into();
let scan = Source::from_file(&pages)?;
let points = |pixels: u32, resolution: Option<f64>| {
    f64::from(pixels)
        .mul(72.0_f64)
        .div(resolution.unwrap_or(72.0_f64))
};

let frames = image_frames(&scan)?;
for index in 0..frames.count() {
    let Some(frame) = frames.next()? else { break };
    let mut size = InsertBlankPageOptions::default();
    size.width = Some(points(frame.width, frame.horizontal_resolution));
    size.height = Some(points(frame.height, frame.vertical_resolution));
    let mut whole = DrawImageOptions::default();
    whole.frame = index;
    whole.width = size.width;
    whole.height = size.height;
    document
        .insert_blank_page(&size)?
        .draw_image(&scan, None, None, &whole)?;
}
```
```ts
import { imageFrames } from "starlightpdf";

const scan = await Source.fromBytes(await readFile("scan.tif"));

let index = 0;
for await (const frame of await imageFrames(scan)) {
  const width = (frame.width * 72) / (frame.horizontalResolution ?? 72);
  const height = (frame.height * 72) / (frame.verticalResolution ?? 72);
  const added = await document.insertBlankPage({ width, height });
  await added.drawImage(scan, null, null, { frame: index, width, height });
  index += 1;
}
```
```python
from starlightpdf import image_frames

scan = Source.from_file("scan.tif")

for index, frame in enumerate(image_frames(scan)):
    width = frame.width * 72 / (frame.horizontal_resolution or 72)
    height = frame.height * 72 / (frame.vertical_resolution or 72)
    added = document.insert_blank_page(width=width, height=height)
    added.draw_image(scan, frame=index, width=width, height=height)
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
| `image`              | [source](/docs/features/sources)                   | required                   | A JPEG, PNG or TIFF file.                                 |
| `mask`               | source                                             | none                       | Must be none.                                             |
| `layer`              | layer                                              | none                       | Must be none.                                             |
| `x`                  | number                                             | 0                          | Left edge.                                                |
| `y`                  | number                                             | 0                          | Top edge.                                                 |
| `width`              | number                                             | from `height`, else 72 DPI | Points; greater than 0.                                   |
| `height`             | number                                             | from `width`, else 72 DPI  | Points; greater than 0.                                   |
| `ignore_orientation` | boolean                                            | `false`                    | Draw the pixels as stored, ignoring any orientation.      |
| `format`             | [`ImageFormat`](/docs/reference/types#imageformat) | detected                   | `Jpeg`, `Png` or `Tiff`.                                  |
| `frame`              | integer                                            | 0                          | Which frame of a TIFF, from 0; 0 for another format.      |
| `opacity`            | number                                             | 1                          | 0 to 1.                                                   |

A JPEG or PNG keeps its ICC profile, a TIFF does not. A PNG's alpha channel becomes a soft mask.

Fails with:

- `InvalidArgument` for a size that is not positive and finite, an `x` or `y` that is not finite or out of range,
  an `opacity` outside 0 to 1, or a `frame` past the file's last.
- `NotImplemented` for a `mask` or a `layer`.
- `Unsupported` for a format other than JPEG, PNG and TIFF, a file that is not the `Tiff` given as `format`, or a
  feature of the file it does not read, such as those of a TIFF under [Limits](#limits).
- `Malformed` for a damaged image file, one that is not the `Jpeg` or `Png` given as `format`, a damaged page, or one
  whose content ends inside a string, array, dictionary or inline image.
- `LimitExceeded` for a PNG, a TIFF frame or an ICC profile that decodes past
  [`decoded_limit`](/docs/concepts/resource-limits).
- `NotSeekable` for a forward-only source.

### `image_frames`

Reads how many frames an image file holds and the size of each, without decoding samples.

```rust
// starlightpdf::images
pub fn image_frames(image: &Source) -> Result<ImageFrames, PdfError>
```
```ts
function imageFrames(image: Source): Promise<ImageFrames>;
```
```python
def image_frames(source: Source) -> ImageFrames: ...
```

Takes a JPEG, PNG or TIFF file and returns [`ImageFrames`](/docs/reference/types#imageframes), a
[cursor](/docs/concepts/api-model) of [`ImageFrame`](/docs/reference/types#imageframe) records in file order. A JPEG
or PNG has one frame.

Fails with:

- `Unsupported` for another format or BigTIFF and, from the cursor, for a frame in tiles, separate color planes,
  Modified Huffman, old-style JPEG, or YCbCr outside JPEG.
- `Malformed` for a TIFF whose list of frames loops or is cut short and, from the cursor, for a damaged frame.
- `NotSeekable` for a forward-only source.

A frame that reads may still fail to draw.

## Limits

- Only JPEG, PNG and TIFF are read. `ImageFormat` names 37 formats; the others fail `Unsupported`.
- A TIFF is drawn if it is bilevel, grey, palette, RGB or CMYK at 1, 2, 4, 8 or 16 bits, stored in strips,
  uncompressed or in PackBits, LZW, Deflate, CCITT Group 3 or 4, or JPEG. Anything else fails `Unsupported`, such as
  BigTIFF, tiles, separate color planes, alpha, Modified Huffman, old-style JPEG, and YCbCr outside JPEG.
- `mask` and `layer` fail `NotImplemented`.
- `Page.images` exists in Rust only and fails `NotImplemented`. See
  [Not yet implemented](/docs/reference/unimplemented).
