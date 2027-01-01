# Text

Read a page's text as characters, words, lines, paragraphs or columns, with their positions, or as spans with their
font, size and color, edit a paragraph in place, find and replace text in a document, or convert a document's text to
plain text, Markdown or HTML.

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

### List fonts and colors

```rust
use starlightpdf::extract::TextOptions;

let spans = page.text(&TextOptions::default())?;
while let Some(span) = spans.next()? {
    let style = format!("{} {} {}", span.font, span.font_size, span.color);
    writeln!(io::stdout(), "{}: {style}", span.text)?;
}
```
```ts
for await (const span of page.text()) {
  console.log(`${span.text}: ${span.font} ${span.fontSize} ${span.color}`);
}
```
```python
for span in page.text():
    sys.stdout.write(f"{span.text}: {span.font} {span.font_size} {span.color}\n")
```

### Edit a paragraph

The new text takes the old one's font, size and color. Save afterwards.

```rust
use starlightpdf::drawing::EditTextOptions;

let first = page.blocks(&BlocksOptions::default())?.next()?;
let paragraph = first.ok_or("no text")?;
let mut edit = EditTextOptions::default();
edit.x = paragraph.x;
edit.y = paragraph.y;
edit.width = paragraph.width;
edit.height = paragraph.height;
edit.text = Some("ABBA".into());
page.edit_text(&edit)?;
```
```ts
for await (const { x, y, width, height } of page.blocks()) {
  await page.editText({ x, y, width, height, text: "ABBA" });
  break;
}
```
```python
paragraph = next(page.blocks())
page.edit_text(
    x=paragraph.x,
    y=paragraph.y,
    width=paragraph.width,
    height=paragraph.height,
    text="ABBA",
)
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

### Find text

```rust
use starlightpdf::extract::SearchOptions;

let mut options = SearchOptions::default();
options.query = "B".into();
let hits = document.search(&options)?;
while let Some(hit) = hits.next()? {
    let at = format!("{}, {}: {} x {}", hit.x, hit.y, hit.width, hit.height);
    writeln!(io::stdout(), "page {}: {} at {at}", hit.page, hit.text)?;
}
```
```ts
for await (const hit of document.search({ query: "B" })) {
  console.log(`page ${hit.page}: ${hit.text} at ${hit.x}, ${hit.y}: ${hit.width} x ${hit.height}`);
}
```
```python
for hit in document.search(query="B"):
    sys.stdout.write(
        f"page {hit.page}: {hit.text} at {hit.x}, {hit.y}: {hit.width} x {hit.height}\n"
    )
```

### Replace text

Each match is replaced in its own look; the call returns how many. Save afterwards.

```rust
use starlightpdf::edit::ReplaceTextOptions;

let mut change = ReplaceTextOptions::default();
change.query = "B".into();
change.replacement = "BA".into();
let count = document.replace_text(None, &change)?;
writeln!(io::stdout(), "{count}")?; // 1
```
```ts
const count = await document.replaceText(null, { query: "B", replacement: "BA" });
console.log(count); // 1
```
```python
count = document.replace_text(query="B", replacement="BA")
sys.stdout.write(f"{count}\n")  # 1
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
belongs to no block. A line with right-to-left characters, such as Hebrew or Arabic, gives its words and text as read
([UAX #9](https://www.unicode.org/reports/tr9/)), right to left if more than half of its letters are. Blocks come in
reading order, not the content's: a block above another it overlaps horizontally first; of two side by side, the left
one. A block's box is the smallest rectangle around its characters' boxes.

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
- `Unsupported` for a Type 3 font's character code without a width in the `Widths` it has; under `strict`, also for
  vertical writing and text that makes `Page.render` fail so.

### `Page.text`

The page's text as spans: pieces of a line in one font, size, color and opacity.

```rust
pub fn text(&self, options: &TextOptions) -> Result<TextSpans, PdfError>
```
```ts
text(options?: { readonly readingOrder?: boolean }): AsyncIterable<TextSpan>
```
```python
def text(self, *, reading_order: bool = False) -> TextSpans
```

| Option          | Type    | Default | Description                                                         |
| --------------- | ------- | ------- | ------------------------------------------------------------------- |
| `reading_order` | boolean | `false` | Line by line, in `Page.blocks` order, instead of the content order. |

Each line `Page.blocks` gives with unit `Line` is cut where font, size, color or opacity changes between neighbouring
characters; a U+0020 between two spans ends the earlier one, so a line's spans joined are its text. Without
`reading_order`, spans come in the order the content shows each span's first character. A span's box is the smallest
rectangle around its characters' boxes.

Returns a [cursor](/docs/concepts/api-model) of [`TextSpan`](/docs/reference/types#textspan) records:
`TextSpans::next` in Rust, an async iterable in JavaScript, an iterator in Python.

| Field             | Type   | Description                                                                                                                                                                                   |
| ----------------- | ------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `text`            | string | The span's text.                                                                                                                                                                              |
| `font`            | string | The font's `BaseFont` as stored, subset tag included (ISO 32000-2:2020, 9.9.2); empty for a Type 3 font.                                                                                      |
| `font_size`       | number | Size as displayed, in points: `/F1 10 Tf` under a text matrix that scales by 2 gives 20.                                                                                                      |
| `color`           | string | The fill color, or the stroke color of text only stroked, as [`draw_text`](/docs/features/drawing) takes it: `device-cmyk()` for DeviceCMYK, else `#rrggbb`; empty for a pattern or no color. |
| `opacity`         | number | 0 to 1: the alpha that color is painted with.                                                                                                                                                 |
| `layer`           | layer  | None: layers are not read yet.                                                                                                                                                                |
| `x`, `y`          | number | Top-left corner, in points.                                                                                                                                                                   |
| `width`, `height` | number | Size in points.                                                                                                                                                                               |

Fails with:

- What `Page.blocks` fails with.
- `BudgetExceeded` past the [memory budget](/docs/concepts/resource-limits).

### `Page.edit_text`

Replaces or restyles the text in a box, such as a paragraph from `Page.blocks`, where it stands.

```rust
pub fn edit_text(&self, options: &EditTextOptions) -> Result<(), PdfError>
```
```ts
editText(options?: EditTextOptions): Promise<void>
```
```python
def edit_text(
    self,
    *,
    x: float = 0.0,
    y: float = 0.0,
    width: float = 0.0,
    height: float = 0.0,
    text: str | None = None,
    font: str | None = None,
    fallback: list[str] = [],
    font_size: float | None = None,
    color: str | None = None,
) -> None
```

| Option                      | Type            | Default  | Description                                                                                                 |
| --------------------------- | --------------- | -------- | ----------------------------------------------------------------------------------------------------------- |
| `x`, `y`, `width`, `height` | number          | 0        | The box; 0 or more. Its text is the characters whose boxes' centers lie in it, paragraphs joined by U+000A. |
| `text`                      | string          | as it is | The new text, U+000A starting a line; empty removes the old.                                                |
| `font`                      | string          | as it is | An added or standard [font](/docs/features/drawing#fonts) for all of the box's text; empty is Helvetica.    |
| `fallback`                  | list of strings | empty    | Fonts tried in order for each new character its font lacks.                                                 |
| `font_size`                 | number          | as it is | Points, of all of the box's text; 0 or more. Baseline distances scale with it.                              |
| `color`                     | string          | as it is | Color of all of the box's text, as [`draw_text`](/docs/features/drawing) takes it; empty is black.          |

- **Look:** what the old and new text share at the start and at the end keeps its look. New characters take that of the
  first character they replace, else of the one before them, else after. An embedded subset font often has only the
  letters already used; name a `fallback` for others.
- **Arabic:** a word with a new letter, or one that now joins otherwise, stays in its font only where that has codes
  that read back as the presentation forms needed (U+FB50 to U+FDFF, U+FE70 to U+FEFF); else all of it goes to a
  `fallback`, and with none the call fails `Unsupported`.
- **Direction:** a paragraph with right-to-left characters is ordered as `draw_text` does under `Auto`, but stays at the
  edges it had. A new bracket mirrored there needs an added `fallback`.
- **Layout:** a paragraph of several lines wraps again between its edges, keeping its alignment, first-line indent and
  baseline distance; one of a single line grows or shrinks from its start, the right edge if it read right
  to left. Lines added go below the last; but for the annotations below, nothing else on the page moves. Each paragraph
  in the box is edited on its own.
- **Content:** the text keeps its place in the paint order, its clipping path, layer and marked content. Tagged content
  whose text changed loses its `ActualText` and `E` (ISO 32000-2:2020, 14.9.4, 14.9.5), which would give the old words.
- **Annotations:** links, highlights, underlines, squigglies, strikeouts and redaction marks stay on the characters they
  cover, with a quadrilateral per line, or several where others stand between them. One left with none of its
  characters stays where it is, as do other kinds.

A failed call leaves the page unchanged.

> An incremental save keeps the old words in the file's earlier bytes. To remove text for good, use
> [redaction](/docs/features/redaction).

Fails with:

- `InvalidArgument` for a box that holds no character, a control character other than U+000A in `text`, a color in
  another form, or a number negative, not finite or beyond 1,000,000.
- `NotImplemented` for vertical writing on the page, a font neither added nor standard, or a gradient.
- `Unsupported` for a new character that neither its font nor a `fallback` has or of a script that needs
  [its own shaping engine](/docs/features/drawing#limits), text it cannot place again, such as of size 0, a paragraph to
  wrap again two of whose lines share a baseline, text in a Type 3 font without `Widths` on the page, and what
  `Page.blocks` fails so for.
- `CapabilityMissing` without the [rendering capability](/docs/installation#rendering).
- `LimitExceeded` past the [work limit](/docs/concepts/resource-limits), `BudgetExceeded` past the memory budget.
- `Malformed` for a damaged page.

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

### `Document.search`

The hits of `query` in the pages' text.

```rust
pub fn search(&self, options: &SearchOptions) -> Result<Hits, PdfError>
```
```ts
search(options: {
  readonly caseSensitive?: boolean;
  readonly pages?: readonly number[];
  readonly query: string;
  readonly regex?: boolean;
  readonly wholeWords?: boolean;
}): AsyncIterable<Hit>
```
```python
def search(
    self,
    *,
    query: str,
    case_sensitive: bool = False,
    pages: list[int] | None = None,
    regex: bool = False,
    whole_words: bool = False,
) -> Hits
```

| Option           | Type         | Default   | Description                                                                             |
| ---------------- | ------------ | --------- | --------------------------------------------------------------------------------------- |
| `query`          | string       | required  | What to find.                                                                           |
| `case_sensitive` | boolean      | `false`   | Letters match only in the same case.                                                    |
| `pages`          | integer list | all pages | Indexes of the pages to search, in ascending order, each once; empty searches none.     |
| `regex`          | boolean      | `false`   | `query` is a regular expression ([syntax](https://docs.rs/regex/1.13.2/regex/#syntax)). |
| `whole_words`    | boolean      | `false`   | A match counts only from a word's start to a word's end.                                |

A page's text is its lines as `Page.blocks` gives them with unit `Line`, joined by one U+0020; words are cut as
`Word` blocks are. The text, and a `query` that is no regular expression, are compared in Unicode Normalization Form
KC: `fi` finds the ligature U+FB01.

Returns a [cursor](/docs/concepts/api-model) of [`Hit`](/docs/reference/types#hit) records, by page, then in reading
order: `Hits::next` in Rust, an async iterable in JavaScript, an iterator in Python. A match gives a hit per line it
runs over, and none if it holds no characters. A hit's text is the page's own characters, U+FB01 for `fi`; its box is
the smallest rectangle around them. The cursor reads no page after the one its hit is on; after a page fails, it goes
on with the next.

| Field             | Type    | Description                 |
| ----------------- | ------- | --------------------------- |
| `page`            | integer | The page index.             |
| `text`            | string  | The matched characters.     |
| `x`, `y`          | number  | Top-left corner, in points. |
| `width`, `height` | number  | Size in points.             |

Fails with:

- `InvalidArgument` for a `query` empty or past 1,024 bytes, a regular expression that does not parse, compiles past
  1 MiB or has more than 32 capture groups, and a page past the last.
- From the cursor, `LimitExceeded` past the page's [work limit](/docs/concepts/resource-limits) whatever the pattern,
  and what `Page.blocks` fails with for the page it reads.

### `Document.replace_text`

Replaces every match of `query` as `Page.edit_text` replaces text, and returns how many.

```rust
pub fn replace_text(
    &self,
    progress: Option<&dyn Progress>,
    options: &ReplaceTextOptions,
) -> Result<u64, PdfError>
```
```ts
replaceText(progress?: Progress | null, options?: ReplaceTextOptions): Promise<number>
```
```python
def replace_text(
    self,
    progress: Callable[[int, int], bool] | None = None,
    *,
    query: str,
    replacement: str = "",
    case_sensitive: bool = False,
    fallback: list[str] = [],
    pages: list[int] | None = None,
    regex: bool = False,
    whole_words: bool = False,
) -> int
```

| Option        | Type            | Default | Description                                                                                     |
| ------------- | --------------- | ------- | ----------------------------------------------------------------------------------------------- |
| `replacement` | string          | empty   | The new text, U+000A starting a line; empty removes each match.                                 |
| `fallback`    | list of strings | empty   | [Fonts](/docs/features/drawing#fonts) tried in order for each character the match's font lacks. |

`query`, `case_sensitive`, `pages`, `regex` and `whole_words` are as in `Document.search`.

- **Matches:** those of `Document.search`, but one over several lines is one match, its replacement standing where it
  starts. One of part of a character, such as `f` on the ligature U+FB01, replaces it whole. Replacements are not
  searched again.
- **Look:** a replacement takes the font, size and color of its match's first character; its paragraph wraps again as in
  `Page.edit_text`.
- **Groups:** with `regex`, `$1` and `${name}` in `replacement` stand for the match's groups and `$$` for `$`
  ([syntax](https://docs.rs/regex/1.13.2/regex/struct.Captures.html#method.expand)); without, they stand for themselves.

All or nothing: a failure, a cancel included, leaves every page unchanged. `progress` counts pages; see
[Progress and cancellation](/docs/concepts/long-operations).

> As with `Page.edit_text`, an incremental save keeps the old words in the file; [redaction](/docs/features/redaction)
> removes text for good.

Fails with:

- `InvalidArgument` for what `Document.search` refuses and, with a match, a control character other than U+000A in
  `replacement`.
- `NotImplemented`, with a match, for a right-to-left character in `replacement` or the match's paragraph, or a
  `fallback` neither added nor standard.
- `Unsupported` for what `Page.blocks` fails so for and, on a page with a match, for what `Page.edit_text` does,
  but not for text in a Type 3 font without `Widths`.
- `Cancelled` when `progress` returns `false`.
- `CapabilityMissing` without the [rendering capability](/docs/installation#rendering).
- `LimitExceeded` past a page's [work limit](/docs/concepts/resource-limits) whatever the pattern, `BudgetExceeded` past
  the memory budget.
- `Malformed` for a damaged page.

## Limits

- Order comes from layout alone, not the structure tree or `ActualText`; a bracket mirrored in right-to-left text reads
  as its font maps it, as typed or as shown; hyphenated words stay split.
- Vertical writing, text in a Type 3 font without `Widths` or in a predefined CMap other than Identity that you did not
  [supply](/docs/features/open), and what follows it on the line, is left out with a warning.
- `convert_to` writes paragraphs and headings only: no images, tables, lists, links, bold or italic. Heading levels
  are per page, as `Page.blocks` gives them. Word, Excel, JSON and XML fail `NotImplemented`.
- `edit_text` does not change the wrap width or alignment, wrap across paragraphs, columns or pages, or hyphenate; a
  line it lays out again loses its glyph-by-glyph spacing. It shapes only new characters in an
  [added font](/docs/features/drawing#fonts) that `font` or `fallback` names. The text of annotations and form fields and
  text that is an image or outlines are not edited. Two justified lines count as start-aligned.
- A search match stays within a page, and accents count.
- `replace_text` has the limits of `edit_text` and `search`, and leaves bookmarks as they are.
- A span's `layer` is always none; its `color` and `opacity` leave out soft masks and blend modes.
- `Page.tables` and `Document.recognize` (OCR) exist in Rust only and fail `NotImplemented`. See
  [Not yet implemented](/docs/reference/unimplemented).
