# Shapes and text

Draw lines, shapes and text, in the standard fonts or your own, on a page, or stamp text or an image on many.

```rust
use starlightpdf::document::{Document, OpenOptions, PageOptions, SaveOptions};
use starlightpdf::drawing::DrawPathOptions;
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{FileSinkOptions, Sink};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let page = document.page(&PageOptions::default())?;

let mut square = DrawPathOptions::default();
square.path = "M 72 72 H 172 V 172 H 72 Z".into();
square.fill = "#ffeeaa".into();
square.stroke = "#000".into();
square.stroke_width = Some(2.0_f64);
page.draw_path(None, &square)?;

let mut out = FileSinkOptions::default();
out.file = "output.pdf".into();
drop(document.save(&Sink::from_file(&out)?, None, &SaveOptions::default())?);
```
```ts
import { readFile, writeFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
const page = await document.page({ index: 0 });

await page.drawPath(null, { path: "M 72 72 H 172 V 172 H 72 Z", fill: "#ffeeaa", stroke: "#000", strokeWidth: 2 });

const out = await Sink.inMemory();
await document.save(out);
await writeFile("output.pdf", await out.takeBytes());
```
```python
from starlightpdf import Document, Sink, Source

document = Document.open(Source.from_file("input.pdf"))
page = document.page(index=0)

page.draw_path(
    path="M 72 72 H 172 V 172 H 72 Z", fill="#ffeeaa", stroke="#000", stroke_width=2
)

document.save(Sink.from_file("output.pdf"))
```

Coordinates and lengths are points from the top-left of the page as displayed, y down; see
[Coordinates and units](/docs/concepts/coordinates). Each drawing goes over the page's content. A failed call leaves the
page unchanged. To change text already on it, see [`Page.edit_text`](/docs/features/text#pageedit_text).

A color is `#rgb`, `#rrggbb` or `device-cmyk()` with four numbers from 0 to 1 or percentages, such as
`device-cmyk(0 1 1 0)`, which is written as DeviceCMYK.

## Usage

Each example below continues the first one on this page; save afterwards.

### Draw text

```rust
use starlightpdf::drawing::DrawTextOptions;

let mut caption = DrawTextOptions::default();
caption.text = "Figure 1: a square".into();
caption.x = 72.0_f64;
caption.y = 180.0_f64;
caption.font = "Times-Italic".into();
caption.font_size = Some(10.0_f64);
page.draw_text(None, &caption)?;
```
```ts
await page.drawText(null, { text: "Figure 1: a square", x: 72, y: 180, font: "Times-Italic", fontSize: 10 });
```
```python
page.draw_text(
    text="Figure 1: a square", x=72, y=180, font="Times-Italic", font_size=10
)
```

### Draw text in your own font

Add the font file, then name the font. Characters it lacks draw in a `fallback`.

```rust
use starlightpdf::drawing::DrawTextOptions;
use starlightpdf::fonts::AddFontOptions;

let mut letters = FileSourceOptions::default();
letters.file = "font.ttf".into();
let font = document.add_font(&Source::from_file(&letters)?, &AddFontOptions::default())?;

let mut chinese = DrawTextOptions::default();
chinese.text = "\u{4e2d} (Chinese)".into();
chinese.x = 72.0_f64;
chinese.y = 200.0_f64;
chinese.font = font.info()?.base_font;
chinese.fallback = vec!["Helvetica".into()];
page.draw_text(None, &chinese)?;
```
```ts
const font = await document.addFont(await Source.fromBytes(await readFile("font.ttf")));
const { baseFont } = await font.info();
await page.drawText(null, { text: "中 (Chinese)", x: 72, y: 200, font: baseFont, fallback: ["Helvetica"] });
```
```python
font = document.add_font(Source.from_file("font.ttf"))
page.draw_text(
    text="中 (Chinese)", x=72, y=200, font=font.info.base_font, fallback=["Helvetica"]
)
```

### Draw a dashed line

```rust
let mut line = DrawPathOptions::default();
line.path = "M 72 700 H 272".into();
line.stroke = "#000".into();
line.dash = vec![4.0_f64, 2.0_f64];
page.draw_path(None, &line)?;
```
```ts
await page.drawPath(null, { path: "M 72 700 H 272", stroke: "#000", dash: [4, 2] });
```
```python
page.draw_path(path="M 72 700 H 272", stroke="#000", dash=[4, 2])
```

### Stamp Bates numbers

```rust
use starlightpdf::edit::{Anchor, StampOptions};

let mut footer = StampOptions::default();
footer.text = "ABC {bates}".into();
footer.anchor = Anchor::Bottom;
footer.margin = 20.0_f64;
footer.bates_start = Some(1001);
document.stamp(None, None, &footer)?;
```
```ts
await document.stamp(null, null, { text: "ABC {bates}", anchor: "Bottom", margin: 20, batesStart: 1001 });
```
```python
document.stamp(text="ABC {bates}", anchor="Bottom", margin=20, bates_start=1001)
```

## API reference

### `Page.draw_path`

Draws lines, shapes and curves on the page: the fill, then the stroke over it.

```rust
pub fn draw_path(
    &self,
    layer: Option<&Layer>,
    options: &DrawPathOptions,
) -> Result<(), PdfError>
```
```ts
drawPath(_layer?: null, options?: DrawPathOptions): Promise<void>
```
```python
def draw_path(
    self,
    layer: None = None,
    *,
    path: str = "",
    fill: str = "",
    fill_rule: FillRule = "NonZero",
    stroke: str = "",
    stroke_width: float | None = None,
    dash: list[float] = [],
    clip: str = "",
    pattern: str = "",
    pattern_size: float | None = None,
    opacity: float | None = None,
    blend_mode: BlendMode = "Normal",
) -> None
```

| Option         | Type                                           | Default   | Description                                                                |
| -------------- | ---------------------------------------------- | --------- | -------------------------------------------------------------------------- |
| `layer`        | layer                                          | none      | Must be none.                                                              |
| `path`         | string                                         | required  | SVG path data: `M L H V C S Q T A Z`, absolute or relative (SVG 2, 9.3).   |
| `fill`         | string                                         | none      | Color of the inside. Give `fill`, `stroke` or both.                        |
| `fill_rule`    | [`FillRule`](/docs/reference/types#fillrule)   | `NonZero` | Which areas `fill` paints.                                                 |
| `stroke`       | string                                         | none      | Color of the outline.                                                      |
| `stroke_width` | number                                         | 1         | Points; 0 or more.                                                         |
| `dash`         | list of numbers                                | solid     | Lengths of dashes and gaps in turn, 0 or more, at most 64; all 0 is solid. |
| `clip`         | string                                         | none      | Path data; only what is inside it, by the nonzero rule, is drawn.          |
| `pattern`      | string                                         | none      | Must be empty.                                                             |
| `pattern_size` | number                                         | 10        | No effect without `pattern`.                                               |
| `opacity`      | number                                         | 1         | 0 to 1.                                                                    |
| `blend_mode`   | [`BlendMode`](/docs/reference/types#blendmode) | `Normal`  | How the drawing mixes with what is under it.                               |

Fails with:

- `InvalidArgument` for an empty `path`, path data that does not parse, neither `fill` nor `stroke`, a color in another
  form, or a number that is not finite, beyond ±1,000,000 or outside the range above.
- `NotImplemented` for a gradient, a `pattern` or a `layer`.
- `Malformed` for a damaged page, or one whose content ends inside a string, array, dictionary or inline image.

### `Page.draw_text`

Draws text on the page.

```rust
pub fn draw_text(
    &self,
    layer: Option<&Layer>,
    options: &DrawTextOptions,
) -> Result<(), PdfError>
```
```ts
drawText(_layer?: null, options?: DrawTextOptions): Promise<void>
```
```python
def draw_text(
    self,
    layer: None = None,
    *,
    text: str = "",
    x: float = 0.0,
    y: float = 0.0,
    width: float | None = None,
    font: str = "",
    fallback: list[str] = [],
    font_size: float | None = None,
    line_height: float | None = None,
    align: Align = "Start",
    direction: TextDirection = "Auto",
    color: str = "",
    opacity: float | None = None,
) -> None
```

| Option        | Type                                                   | Default           | Description                                                                                             |
| ------------- | ------------------------------------------------------ | ----------------- | ------------------------------------------------------------------------------------------------------- |
| `layer`       | layer                                                  | none              | Must be none.                                                                                           |
| `text`        | string                                                 | empty             | Characters `font` or a `fallback` has, and line feeds.                                                  |
| `x`           | number                                                 | 0                 | Left edge.                                                                                              |
| `y`           | number                                                 | 0                 | Top of the first line; the baseline is lower by the ascent of `font`, 0.945 × `font_size` in Helvetica. |
| `width`       | number                                                 | no wrapping       | Wrap within this many points; 0 or more.                                                                |
| `font`        | string                                                 | `Helvetica`       | An added or standard [font](#fonts).                                                                    |
| `fallback`    | list of strings                                        | empty             | [Fonts](#fonts) tried in order for each character `font` lacks.                                         |
| `font_size`   | number                                                 | 12                | Points; 0 or more.                                                                                      |
| `line_height` | number                                                 | 1.2 × `font_size` | Points from one line to the next; 0 or more.                                                            |
| `align`       | [`Align`](/docs/reference/types#align)                 | `Start`           | Where lines go in `width`.                                                                              |
| `direction`   | [`TextDirection`](/docs/reference/types#textdirection) | `Auto`            | Direction of each paragraph, the text between line feeds; not `Vertical`.                               |
| `color`       | string                                                 | black             | Color of the text.                                                                                      |
| `opacity`     | number                                                 | 1                 | 0 to 1.                                                                                                 |

A line breaks at each line feed and, with `width`, at the last space that fits, which is dropped. A word wider than
`width` stays whole on its own line.

`Center` and `End` place each line in `width`, or in the widest line without it; a line wider than `width` starts at
`x`. `Justify` widens the spaces of each wrapped line to fill `width`, but not of a paragraph's last line; without
`width` it is `Start`.

Each line is ordered by [UAX #9](https://www.unicode.org/reports/tr9/). `Auto` takes a paragraph's direction from its
first strong character; `LeftToRight` and `RightToLeft` set only that: `abc` runs left to right under either. A
right-to-left paragraph is aligned in mirror image: `Start` is the right edge, `End` the left, and a line wider than
`width` extends past the left. Where text runs right to left, a bracket shows its mirror image and reads back as typed.

Fails with:

- `InvalidArgument` for a color in another form, a number that is not finite, beyond ±1,000,000 or outside the range
  above, or a line that would start beyond ±1,000,000.
- `NotImplemented` for a font neither added nor standard, a gradient, `direction` `Vertical`, a right-to-left
  character of a script other than Hebrew and Arabic, such as Thaana, or a `layer`.
- `Unsupported` for a character none of the fonts has, such as a tab or a mirrored bracket in a standard font, or of a
  script that needs [its own shaping engine](#limits).
- `CapabilityMissing` without the [rendering capability](/docs/installation#rendering).
- `Malformed` for a damaged glyph or page, or one whose content ends inside a string, array, dictionary or inline image.

### `Document.stamp`

Stamps text or an image on pages, such as a watermark, footer or page number, marked as an artifact (ISO 32000-2:2020,
14.8.2.2).

```rust
pub fn stamp(
    &self,
    image: Option<&Source>,
    progress: Option<&dyn Progress>,
    options: &StampOptions,
) -> Result<(), PdfError>
```
```ts
stamp(image?: Source | null, progress?: Progress | null, options?: StampOptions): Promise<void>
```
```python
def stamp(
    self,
    image: Source | None = None,
    progress: Callable[[int, int], bool] | None = None,
    *,
    text: str = "",
    pages: list[int] | None = None,
    anchor: Anchor = "Center",
    margin: float = 0.0,
    degrees: float = 0.0,
    under: bool = False,
    opacity: float | None = None,
    font: str = "",
    font_size: float | None = None,
    color: str = "",
    bates_start: int | None = None,
    width: float | None = None,
    height: float | None = None,
) -> None
```

| Option        | Type                                     | Default                    | Description                                                   |
| ------------- | ---------------------------------------- | -------------------------- | ------------------------------------------------------------- |
| `image`       | [source](/docs/features/sources)         | none                       | A JPEG or PNG file. Give `text` or `image`, not both.         |
| `text`        | string                                   | none                       | As in `draw_text`, with the placeholders below.               |
| `pages`       | integer list                             | all                        | Page indexes, stamped once per mention. Empty stamps nothing. |
| `anchor`      | [`Anchor`](/docs/reference/types#anchor) | `Center`                   | The edge, corner or centre of the page the stamp sits at.     |
| `margin`      | number                                   | 0                          | Points from the page edges `anchor` touches.                  |
| `degrees`     | number                                   | 0                          | Turns the stamp clockwise about its centre.                   |
| `under`       | boolean                                  | `false`                    | Put the stamp beneath the page's content.                     |
| `opacity`     | number                                   | 1                          | 0 to 1.                                                       |
| `font`        | string                                   | `Helvetica`                | A [standard font](#fonts).                                    |
| `font_size`   | number                                   | 12                         | Points; 0 or more.                                            |
| `color`       | string                                   | black                      | Color of the text.                                            |
| `bates_start` | integer                                  | 1                          | The first `{bates}`.                                          |
| `width`       | number                                   | from `height`, else 72 DPI | Points, of an image; greater than 0.                          |
| `height`      | number                                   | from `width`, else 72 DPI  | Points, of an image; greater than 0.                          |

In `text`, `{page}` becomes the page's number, from 1, `{pages}` the page count and `{bates}` a number that goes up by
one per page stamped. `progress` is told each page stamped. A failure or cancel leaves every page unchanged.

Fails with:

- `InvalidArgument` for both `text` and `image` or neither, a page past the last, or a `margin` or `degrees` that is not
  finite.
- `Cancelled` when `progress` cancels.
- `NotImplemented` for an added font or a right-to-left character.
- What `draw_text` fails with for text, and [`draw_image`](/docs/features/images) for an image.

### `Document.add_font`

Adds a font file to draw text in. The document changes once text is drawn in it, and holds the font once however many
pages do.

```rust
pub fn add_font(&self, source: &Source, options: &AddFontOptions) -> Result<Font, PdfError>
```
```ts
addFont(source: Source, options?: { readonly whole?: boolean }): Promise<Font>
```
```python
def add_font(self, source: Source, *, whole: bool = False) -> Font
```

| Option   | Type                             | Default  | Description                                                                                                                |
| -------- | -------------------------------- | -------- | -------------------------------------------------------------------------------------------------------------------------- |
| `source` | [source](/docs/features/sources) | required | A TrueType or OpenType file with `glyf` or `CFF` outlines, read whole at once. A variable font draws its default instance. |
| `whole`  | boolean                          | `false`  | Embed every glyph, not only those drawn, as of any font whose `fsType` forbids subsetting.                                 |

The document keeps the file in memory, counted against the [memory budget](/docs/concepts/resource-limits). The same
file added again is the same font, whole if either call asks.

Fails with:

- `InvalidArgument` for another font with the name of one added.
- `Malformed` for a file that is no font, or whose PostScript name or a table needed is missing or damaged.
- `Unsupported` for a font collection, WOFF, WOFF2, Type 1, a bare CFF file, `CFF2` or only bitmap glyphs, or a font
  whose `fsType` forbids embedding its outlines.
- `LimitExceeded` for a file past 256 MiB or `decoded_limit`, and `BudgetExceeded` past the memory budget.
- `CapabilityMissing` without the [rendering capability](/docs/installation#rendering).

### `Font.info`

The font's properties, as a [`FontInfo`](/docs/reference/types#fontinfo). Its `base_font` is the name to draw it by.

```rust
pub fn info(&self) -> Result<FontInfo, PdfError>
```
```ts
info(): Promise<FontInfo>
```
```python
@property
def info(self) -> FontInfo
```

### Fonts

Names are exact. An added font goes by its PostScript name, before a standard font of that name, and has the characters
its Unicode `cmap` maps. Its OpenType tables kern the text, form ligatures, which read back as their characters, and
place marks: the features `ccmp`, `locl`, `rlig`, `liga`, `clig`, `calt`, `kern`, `mark` and `mkmk` of the script's
default language system. In Arabic, `isol`, `init`, `medi`, `fina` and `curs` too, which join its letters.

A standard font has the characters of WinAnsiEncoding (ISO 32000-2:2020, Annex D). It is not embedded; the viewer
supplies it:

| Family    | Names                                                                       |
| --------- | --------------------------------------------------------------------------- |
| Courier   | `Courier`, `Courier-Bold`, `Courier-Oblique`, `Courier-BoldOblique`         |
| Helvetica | `Helvetica`, `Helvetica-Bold`, `Helvetica-Oblique`, `Helvetica-BoldOblique` |
| Times     | `Times-Roman`, `Times-Bold`, `Times-Italic`, `Times-BoldItalic`             |

## Limits

- Gradients, `pattern`, `layer`, other fonts, vertical text, right-to-left scripts other than Hebrew and Arabic, and
  stamps in an added font or with right-to-left characters fail `NotImplemented`.
- Text in a standard font is not shaped. You cannot choose features; device and variation adjustments are ignored, and
  a substitution that would not read back as the text in order is not made.
- Characters of scripts that need their own shaping engine, such as the Indic scripts, Khmer, Myanmar, Syriac and N'Ko,
  fail `Unsupported`.
- `Justify` does not stretch Arabic letters.
- A line whose direction is not [that of most of its letters](/docs/features/text) may read back in another order.
- `Page.draw_barcode` and `Page.draw_chart` exist in Rust only and fail `NotImplemented`. See
  [Not yet implemented](/docs/reference/unimplemented).
