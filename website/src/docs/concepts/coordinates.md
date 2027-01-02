# Coordinates and units

Positions and sizes are points on the page as displayed, origin top-left, y down. Page boundaries are the exception: they stay in PDF's default user space, y up.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::extract::{BlockUnit, BlocksOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::page::{Boundary, BoundaryOptions};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let page = document.page(&PageOptions::default())?;

let mut media = BoundaryOptions::default();
media.kind = Boundary::Media;
let rect = page.boundary(&media)?; // default user space, y up
writeln!(
    io::stdout(),
    "media: {} {} {} {}",
    rect.x,
    rect.y,
    rect.width,
    rect.height
)?;

let mut characters = BlocksOptions::default();
characters.unit = BlockUnit::Character;
if let Some(block) = page.blocks(&characters)?.next()? {
    // displayed page, origin top-left, y down
    writeln!(
        io::stdout(),
        "{}: {} {} {} {}",
        block.text,
        block.x,
        block.y,
        block.width,
        block.height
    )?;
}
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

const bytes = await readFile("input.pdf");
await using document = await Document.open(await Source.fromBytes(bytes));
const page = await document.page({ index: 0 });

const rect = await page.boundary({ kind: "Media" }); // default user space, y up
console.log(`media: ${rect.x} ${rect.y} ${rect.width} ${rect.height}`);

for await (const block of page.blocks({ unit: "Character" })) {
  // displayed page, origin top-left, y down
  console.log(`${block.text}: ${block.x} ${block.y} ${block.width} ${block.height}`);
  break;
}
```
```python
import sys

from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as document:
    page = document.page(index=0)

    rect = page.boundary(kind="Media")  # default user space, y up
    sys.stdout.write(f"media: {rect.x} {rect.y} {rect.width} {rect.height}\n")

    for block in page.blocks(unit="Character"):
        # displayed page, origin top-left, y down
        sys.stdout.write(
            f"{block.text}: {block.x} {block.y} {block.width} {block.height}\n"
        )
        break
```

For a US Letter page with an "A" one inch from the left, this prints `media: 0 0 612 792`, then the A at about x 72, y 62.4, 7.2 wide and 12 high.

## Units

A point is 1/72 inch. Displayed sizes are points: annotation and image places, drawn shapes and text, blank page sizes and text blocks. A page's `UserUnit` is applied to them, so a displayed point is a point whatever the page's unit. Boundaries are not: they are in default user space units, 1/72 inch times `UserUnit`. Render resolution is in pixels per inch.

## The displayed page

PDF's own origin is bottom-left, but only for an unrotated page whose box starts at 0, 0. The document layer uses the page as a viewer shows it instead: after `Rotate` and the crop box, origin at the top-left corner, x to the right, y down. That matches rendered images and reading order.

These use displayed coordinates:

- `x`, `y`, `width`, `height` and `quads` of [`Page.add_annotation`](/docs/features/annotations) and [`AnnotationInfo`](/docs/reference/types#annotationinfo).
- [`Block`](/docs/reference/types#block) from [`Page.blocks`](/docs/features/text).
- [`TextSpan`](/docs/reference/types#textspan) from [`Page.text`](/docs/features/text).
- `x`, `y`, `width`, `height` of [`Page.draw_image`](/docs/features/images).
- The path data and lengths of [`Page.draw_path`](/docs/features/drawing).
- `x`, `y`, `width` and the sizes of [`Page.draw_text`](/docs/features/drawing).
- `x`, `y`, `width`, `height` and `font_size` of [`Page.edit_text`](/docs/features/text).
- `margin`, `width`, `height` and `font_size` of [`Document.stamp`](/docs/features/drawing).
- [`Size`](/docs/reference/types#size) from [`Page.size`](/docs/features/pages).
- The pixels of [`Page.render`](/docs/features/render).

A displayed coordinate holds only for the rotation and crop box it was read under. Rotate the page 90 degrees and the "A" above reads at x 717.6, y 72; its boundary does not change.

[`Page.user_space_matrix`](/docs/features/pages) maps displayed coordinates to default user space.

## Boundaries

[`Page.boundary`](/docs/features/pages) returns a [`Rect`](/docs/reference/types#rect) in default user space (ISO 32000-2:2020, 14.11.2): `x` and `y` are the bottom-left corner, y up. [`Page.set_boundary`](/docs/features/pages) takes the same. The boundaries define the displayed page, so they stay in the space that defines them. `MediaBox` and `CropBox` are inherited; the crop box defaults to the media box and the others to the crop box; each is normalized and clipped to the media box. A page without a media box is US Letter, 612 by 792.

## Object layer

The [object layer](/docs/features/objects) shows raw PDF syntax, so its numbers are in raw user space (ISO 32000-2:2020, 8.3.2.3), as the file stores them.
