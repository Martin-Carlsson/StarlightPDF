# Render

Rasterize a page to a PNG or JPEG image.

```rust
use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{FileSinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let page = document.page(&PageOptions::default())?;

let mut png = FileSinkOptions::default();
png.file = "page.png".into();
let mut options = RenderOptions::default();
options.resolution = Some(144);
page.render(&Sink::from_file(&png)?, None, &options)?;
```
```ts
import { readFile, writeFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
const page = await document.page({ index: 0 });

const png = await Sink.inMemory();
await page.render(png, null, { resolution: 144 });
await writeFile("page.png", await png.takeBytes());
```
```python
from starlightpdf import Document, Sink, Source

document = Document.open(Source.from_file("input.pdf"))
page = document.page(index=0)

page.render(Sink.from_file("page.png"), resolution=144)
```

The image shows the page as displayed, after its rotation and crop box, with its annotations and form fields, on
opaque white. A text field, dropdown or list without an appearance stream shows its value, or is left out with a
warning if it is a password or cannot be drawn.

Rendering needs the rendering [capability](/docs/features/library): the Rust feature `rendering` (on by default), the
`starlightpdf` npm entry point, and every Python wheel. Without it, `render` fails with `CapabilityMissing`.

## Usage

Each example below continues the first one on this page.

### Render a thumbnail in memory

`fit` sets the longer side in pixels.

```rust
use std::io::{self, Write as _};

use starlightpdf::output::MemorySinkOptions;

let thumbnail = Sink::in_memory(&MemorySinkOptions::default())?;
let mut small = RenderOptions::default();
small.fit = Some(256);
page.render(&thumbnail, None, &small)?;
let bytes = thumbnail.take_bytes()?;
writeln!(io::stdout(), "{} bytes", bytes.len())?;
```
```ts
const thumbnail = await Sink.inMemory();
await page.render(thumbnail, null, { fit: 256 });
const bytes = await thumbnail.takeBytes();
console.log(`${bytes.length} bytes`);
```
```python
import sys

thumbnail = Sink.in_memory()
page.render(thumbnail, fit=256)
data = thumbnail.take_bytes()
sys.stdout.write(f"{len(data)} bytes\n")
```

### Render a grayscale JPEG

```rust
use starlightpdf::images::RasterFormat;
use starlightpdf::rendering::ColorSpace;

let mut jpg = FileSinkOptions::default();
jpg.file = "page.jpg".into();
let mut gray = RenderOptions::default();
gray.format = RasterFormat::Jpeg;
gray.quality = Some(90);
gray.color_space = ColorSpace::Gray;
page.render(&Sink::from_file(&jpg)?, None, &gray)?;
```
```ts
const jpg = await Sink.inMemory();
await page.render(jpg, null, { format: "Jpeg", quality: 90, colorSpace: "Gray" });
await writeFile("page.jpg", await jpg.takeBytes());
```
```python
page.render(Sink.from_file("page.jpg"), format="Jpeg", quality=90, color_space="Gray")
```

### Render for print

`Print` shows annotations and optional content as they print.

```rust
use starlightpdf::rendering::RenderUsage;

let mut printed = RenderOptions::default();
printed.usage = RenderUsage::Print;
printed.resolution = Some(300);
page.render(&Sink::from_file(&png)?, None, &printed)?;
```
```ts
const printed = await Sink.inMemory();
await page.render(printed, null, { usage: "Print", resolution: 300 });
await writeFile("page.png", await printed.takeBytes());
```
```python
page.render(Sink.from_file("page.png"), usage="Print", resolution=300)
```

### Report progress

`progress` counts the image's rows. Return `false` to cancel: `render` then fails with `Cancelled`. See
[Progress and cancellation](/docs/concepts/long-operations).

```rust
use std::io::{self, Write as _};

use starlightpdf::progress::Progress;

struct Report;

impl Progress for Report {
    fn update(&self, done: u64, total: u64) -> bool {
        drop(writeln!(io::stdout(), "{done} of {total} rows"));
        true // false cancels
    }
}

page.render(&Sink::from_file(&png)?, Some(&Report), &options)?;
```
```ts
const report = (done: number, total: number) => {
  console.log(`${done} of ${total} rows`);
  return true; // false cancels
};
await page.render(png, report, { resolution: 144 });
```
```python
import sys


def report(done: int, total: int) -> bool:
    """Print the progress."""
    sys.stdout.write(f"{done} of {total} rows\n")
    return True  # False cancels


page.render(Sink.from_file("page.png"), report, resolution=144)
```

## API reference

### `Page.render`

Writes the page as an image to a [sink](/docs/features/sinks).

```rust
pub fn render(
    &self,
    sink: &Sink,
    progress: Option<&dyn Progress>,
    options: &RenderOptions,
) -> Result<(), PdfError>
```
```ts
render(sink: Sink, progress?: Progress | null, options?: RenderOptions): Promise<void>
```
```python
def render(
    self,
    sink: Sink,
    progress: Callable[[int, int], bool] | None = None,
    *,
    color_space: ColorSpace = "Rgb",
    fit: int | None = None,
    format: RasterFormat = "Png",
    hidden_layers: list[Never] | tuple[()] = (),
    quality: int | None = None,
    resolution: int | None = None,
    usage: RenderUsage = "Display",
) -> None
```

| Option          | Type                                                 | Default   | Description                                                                                  |
| --------------- | ---------------------------------------------------- | --------- | -------------------------------------------------------------------------------------------- |
| `format`        | [`RasterFormat`](/docs/reference/types#rasterformat) | `Png`     | `Png` or `Jpeg`.                                                                             |
| `resolution`    | integer                                              | 72        | Pixels per inch, 1 to 4800, within the work limit below.                                     |
| `fit`           | integer                                              | none      | The longer side in pixels, 1 to 65,536, within the work limit below. Overrides `resolution`. |
| `quality`       | integer                                              | 85        | JPEG quality, 1 to 100.                                                                      |
| `color_space`   | [`ColorSpace`](/docs/reference/types#colorspace)     | `Rgb`     | `Rgb` or `Gray`.                                                                             |
| `usage`         | [`RenderUsage`](/docs/reference/types#renderusage)   | `Display` | `Display` or `Print`.                                                                        |
| `hidden_layers` | layer list                                           | empty     | Must be empty: no layer can exist yet.                                                       |

Each side is rounded to whole pixels: at least 1, at most 65,536, or 65,535 for JPEG. A Letter page at the defaults
is 612 × 792 pixels.

The renderer computes in fixed-point integers only, so every platform and language gives the same pixels. Content
that is damaged, missing or past a limit is left out with a warning; under `strict`, it fails. Fonts that are not
embedded draw in bundled fallback fonts.

Each render has a [work limit](/docs/concepts/resource-limits). A page that asks for more pixels than it allows fails
at once with `LimitExceeded`: lower `resolution` or set `fit`. A Letter page fails so at 4800 DPI but renders at
1200 DPI.

Fails with:

- `InvalidArgument` for `resolution`, `fit` or `quality` out of range.
- `NotImplemented` for `Tiff`, `Heif`, `Cmyk` or any hidden layer.
- `CapabilityMissing` without the rendering capability.
- `LimitExceeded` past the work limit or the largest size.
- `Cancelled` when `progress` returns `false`.
- `Busy` while another operation writes to the sink.
- `Unsupported` for a Type 3 font's character code without a width in the `Widths` it has; under `strict`, also for an
  image in a coding it does not read, and for text whose glyph widths are unknown, in a composite font that is not
  embedded, of a glyph no bundled font holds, or in a predefined CMap other than Identity that you did not
  [supply](/docs/features/open).
  In JavaScript on a browser page's main thread, also for a `progress` callback without cross-origin isolation.

## Limits

- TIFF and HEIF output, CMYK and hidden layers fail `NotImplemented`.
- Colours blend in RGB, and DeviceCMYK converts by the formula of ISO 32000-2:2020, 10.4.2, without a colour
  profile. Colours can differ from colour-managed viewers.
- An image is left out with a warning if it, or its mask, is in a coding the library does not read: an unknown filter,
  arithmetic, lossless or 12-bit JPEG, or some JBIG2 and JPEG 2000 features.
- Glyphs no bundled font holds, such as Cyrillic in a font that is not embedded, are left out with a warning.
- A composite font that is not embedded draws only the characters its `ToUnicode` gives.
- Text in a Type 3 font without `Widths` or in a predefined CMap other than Identity that you did not
  [supply](/docs/features/open), and what follows it on the line, is left out with a warning.
- `Page.export_vector` (SVG, PostScript) and `Document.print` exist in Rust only and fail `NotImplemented`.
