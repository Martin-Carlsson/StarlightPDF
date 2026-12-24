# Text

Read a page's text as characters, words, lines, paragraphs or columns, with their positions, or convert a document's
text to plain text, Markdown or HTML.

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

Each example below continues the first one on this page, where `input.pdf` shows the text "AB".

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

### Convert to Markdown

```rust
use starlightpdf::extract::{ConvertToOptions, OutputFormat};
use starlightpdf::output::{MemorySinkOptions, Sink};

let markdown = Sink::in_memory(&MemorySinkOptions::default())?;
let mut options = ConvertToOptions::default();
options.format = OutputFormat::Markdown;
document.convert_to(&markdown, None, &options)?;
io::stdout().write_all(&markdown.take_bytes()?)?; // AB
```
```ts
import { Sink } from "starlightpdf";

const markdown = await Sink.inMemory();
await document.convertTo(markdown, null, { format: "Markdown" });
console.log(new TextDecoder().decode(await markdown.takeBytes())); // AB
```
```python
from starlightpdf import Sink

markdown = Sink.in_memory()
document.convert_to(markdown, format="Markdown")
sys.stdout.write(markdown.take_bytes().decode())  # AB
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

### `Document.convert_to`

Writes the text of the pages to a [sink](/docs/features/sinks), a page at a time: the paragraphs and headings
`Page.blocks` gives with unit `Paragraph`.

```rust
pub fn convert_to(
    &self,
    sink: &Sink,
    progress: Option<&dyn Progress>,
    options: &ConvertToOptions,
) -> Result<(), PdfError>
```
```ts
convertTo(sink: Sink, progress?: Progress | null, options?: ConvertToOptions): Promise<void>
```
```python
def convert_to(
    self,
    sink: Sink,
    progress: Callable[[int, int], bool] | None = None,
    *,
    format: OutputFormat = "Text",
    pages: list[int] | None = None,
) -> None
```

| Option   | Type                                                 | Default   | Description                                                                                            |
| -------- | ---------------------------------------------------- | --------- | ------------------------------------------------------------------------------------------------------ |
| `format` | [`OutputFormat`](/docs/reference/types#outputformat) | `Text`    | `Text`, `Markdown` or `Html`.                                                                          |
| `pages`  | integer list                                         | all pages | Indexes of the pages to write, in this order; a page listed twice is written twice, empty writes none. |

The output is UTF-8 without a byte order mark, each line ending in U+000A. Tab, LF, VT, FF and CR in a paragraph are
written as a space.

- `Text`: each line of a paragraph on its own line, an empty line between paragraphs, U+000C between pages. A heading
  is a paragraph.
- `Markdown` (CommonMark 0.31.2): each paragraph on one line, a heading of level n after n `#` and a space, an empty
  line between blocks, nothing between pages. A backslash escapes ``\ ` * _ [ ] < > & # ~``, and at a block's start
  `-`, `+`, or `.` or `)` after digits; leading and trailing spaces are dropped.
- `Html`: one document with `<meta charset="utf-8">` and the document's title, a `<section>` per page, in it an `<h1>`
  to `<h6>` per heading and a `<p>` per paragraph. `&`, `<` and `>` become `&amp;`, `&lt;` and `&gt;`.

A page without text writes nothing in `Text` and `Markdown`, an empty `<section>` in `Html`.

`progress` counts pages; each page's bytes reach the sink before it is counted. See
[Progress and cancellation](/docs/concepts/long-operations).

Converting needs the conversion capability: the Rust feature `conversion` (on by default; it needs `rendering`), the
`starlightpdf` npm entry point, and every Python wheel.

Fails with:

- `InvalidArgument` for a page past the last.
- `NotImplemented` for `Docx`, `Xlsx`, `Json` and `Xml`.
- `CapabilityMissing` without the conversion capability.
- `Cancelled` when `progress` returns `false`.
- `Busy` while another operation writes to the sink.
- `LimitExceeded` and `Unsupported` as `Page.blocks`.

## Limits

- Order comes from layout alone, not the structure tree or `ActualText`; right-to-left text stays in display order;
  hyphenated words stay split.
- Vertical writing fails `Unsupported`.
- Text in a predefined CMap other than Identity that you did not [supply](/docs/features/open), and what follows it on
  the line, is left out with a warning.
- `convert_to` writes paragraphs and headings only: no images, tables, lists, links, bold or italic. Heading levels
  are per page, as `Page.blocks` gives them. Word, Excel, JSON and XML fail `NotImplemented`.
- `Page.text`, `Page.tables`, `Document.search` and `Document.recognize` (OCR) exist in Rust only and fail
  `NotImplemented`. See [Not yet implemented](/docs/reference/unimplemented).
