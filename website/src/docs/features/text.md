# Text

Read a page's text as characters, words, lines, paragraphs or columns, with their positions.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::extract::{BlockUnit, BlocksOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let page = document.page(&PageOptions::default())?;

let mut characters = BlocksOptions::default();
characters.unit = BlockUnit::Character;
let blocks = page.blocks(&characters)?;
while let Some(block) = blocks.next()? {
    let size = format!("{} x {}", block.width, block.height);
    writeln!(
        io::stdout(),
        "{} at {}, {}: {size}",
        block.text,
        block.x,
        block.y
    )?;
}
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
const page = await document.page({ index: 0 });

for await (const block of page.blocks({ unit: "Character" })) {
  console.log(`${block.text} at ${block.x}, ${block.y}: ${block.width} x ${block.height}`);
}
```
```python
import sys

from starlightpdf import Document, Source

document = Document.open(Source.from_file("input.pdf"))
page = document.page(index=0)

for block in page.blocks(unit="Character"):
    sys.stdout.write(
        f"{block.text} at {block.x}, {block.y}: {block.width} x {block.height}\n"
    )
```

Each box is in points from the top-left of the page as displayed; see
[Coordinates and units](/docs/concepts/coordinates). Values come from fixed-point arithmetic, so round them for
display.

## Usage

The example below continues the first one on this page, where `input.pdf` shows the text "AB".

### Join the text

```rust
let letters = page.blocks(&characters)?;
let mut text = String::new();
while let Some(block) = letters.next()? {
    text.push_str(&block.text);
}
writeln!(io::stdout(), "{text}")?; // AB
```
```ts
let text = "";
for await (const block of page.blocks({ unit: "Character" })) text += block.text;
console.log(text); // AB
```
```python
text = "".join(block.text for block in page.blocks(unit="Character"))
sys.stdout.write(f"{text}\n")  # AB
```

## API reference

### `Page.blocks`

The page's text in blocks of `unit`, as the page shows it now.

```rust
pub fn blocks(&self, options: &BlocksOptions) -> Result<Blocks, PdfError>
```
```ts
blocks(options?: { readonly unit?: BlockUnit }): AsyncIterable<Block>
```
```python
def blocks(self, *, unit: BlockUnit = "Paragraph") -> Blocks
```

| Option | Type                                           | Default     | Description         |
| ------ | ---------------------------------------------- | ----------- | ------------------- |
| `unit` | [`BlockUnit`](/docs/reference/types#blockunit) | `Paragraph` | What a block holds. |

With `Character`, each block is one character code shown, in the order the content draws them, on every layer and
inside form XObjects. Its text is the code's Unicode text; its box spans the glyph's advance across and the font's
descent to ascent down.

The other units group characters, size meaning a character's font size as displayed:

- `Line`: characters that run in the same direction and overlap across it by more than half the smaller height,
  ordered along the baseline, while neighbours are at most 2 × size apart. Rotated text groups along its own baseline.
- `Word`: a line cut at each space character and each gap wider than 0.25 × size.
- `Paragraph`: lines one below another that overlap horizontally, have the same size and lie at most 1.5 × size apart,
  baseline to baseline.
- `Column`: paragraphs one below another whose horizontal extents overlap by more than half the wider.

A line's text is its words joined by one U+0020, a paragraph's its lines, a column's its paragraphs; a space character
belongs to no block. Blocks come in reading order, not the content's: a block above another it overlaps horizontally
first; of two side by side, the left one. A block's box is the smallest rectangle around its characters' boxes.

Returns a [cursor](/docs/concepts/api-model) of [`Block`](/docs/reference/types#block) records: `Blocks::next` in
Rust, an async iterable in JavaScript, an iterator in Python.

| Field             | Type    | Description                 |
| ----------------- | ------- | --------------------------- |
| `text`            | string  | The block's text.           |
| `x`, `y`          | number  | Top-left corner, in points. |
| `width`, `height` | number  | Size in points.             |
| `heading`         | integer | Heading level, 0 for none.  |

A line's or paragraph's `heading` is 1 to 6, ranking the sizes larger than the page's most common size, largest first;
the seventh size and smaller get 6. Other units, and other sizes, get 0.

Reading text uses the renderer's font handling, so it needs the rendering capability, as
[`Page.render`](/docs/features/render) does.

Fails with:

- `CapabilityMissing` without the rendering capability.
- `LimitExceeded` past the [work limit](/docs/concepts/resource-limits).
- `Unsupported` for a Type 3 font's character code without a width, and vertical writing; under `strict`, also for
  text that makes `Page.render` fail so.

## Limits

- Order comes from layout alone, not the structure tree or `ActualText`; right-to-left text stays in display order;
  hyphenated words stay split.
- Vertical writing fails `Unsupported`.
- Text in a predefined CMap other than Identity that you did not [supply](/docs/features/open), and what follows it on
  the line, is left out with a warning.
- `Page.text`, `Page.tables`, `Document.search`, `Document.convert_to` and `Document.recognize` (OCR) exist in Rust
  only and fail `NotImplemented`. See [Not yet implemented](/docs/reference/unimplemented).
