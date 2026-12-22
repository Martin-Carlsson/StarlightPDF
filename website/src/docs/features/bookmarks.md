# Bookmarks

Read the bookmark tree (the outline) and add bookmarks that go to a page, a named destination or a web address.

```rust
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::navigation::Bookmarks;
use starlightpdf::PdfError;

fn print(bookmarks: &Bookmarks, depth: usize) -> Result<(), PdfError> {
    while let Some(bookmark) = bookmarks.next()? {
        let info = bookmark.info()?;
        println!("{}{} -> {}", "  ".repeat(depth), info.title, info.target);
        print(&bookmark.children()?, depth + 1)?;
    }
    Ok(())
}

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
print(&document.bookmarks()?, 0)?;
```
```ts
import { readFile } from "node:fs/promises";
import { type Bookmark, Document, Source } from "starlightpdf";

async function print(bookmarks: AsyncIterable<Bookmark>, depth: number): Promise<void> {
  for await (const bookmark of bookmarks) {
    const info = await bookmark.info();
    console.log(`${"  ".repeat(depth)}${info.title} -> ${info.target}`);
    await print(bookmark.children(), depth + 1);
  }
}

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
await print(document.bookmarks(), 0);
```
```python
from starlightpdf import Bookmarks, Document, Source


def show(bookmarks: Bookmarks, depth: int = 0) -> None:
    for bookmark in bookmarks:
        info = bookmark.info
        print(f"{'  ' * depth}{info.title} -> {info.target}")
        show(bookmark.children, depth + 1)


with Document.open(Source.from_file("input.pdf")) as document:
    show(document.bookmarks)
```

`bookmarks` lists the top level as it is now; `children` lists a bookmark's nested ones. Each is a [cursor](/docs/concepts/api-model).

## Usage

### Add a bookmark

Without a parent, the bookmark goes at the top level, last unless you give `index`. Save to keep it.

```rust
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::navigation::AddBookmarkOptions;

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

let mut options = AddBookmarkOptions::default();
options.title = "Summary".into();
options.target = "#page=3&view=Fit".into();
options.index = Some(0);
let bookmark = document.add_bookmark(None, &options)?;
println!("{}", bookmark.info()?.target);
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
const bookmark = await document.addBookmark(null, { title: "Summary", target: "#page=3&view=Fit", index: 0 });
console.log((await bookmark.info()).target);
```
```python
from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as document:
    bookmark = document.add_bookmark(title="Summary", target="#page=3&view=Fit", index=0)
    print(bookmark.info.target)
```

### Nest and style bookmarks

Pass a parent to nest. `open` shows a bookmark's children expanded; `bold`, `italic` and `color` style its title.

```rust
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::navigation::AddBookmarkOptions;

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

let mut chapter = AddBookmarkOptions::default();
chapter.title = "Chapter 1".into();
chapter.target = "#page=1".into();
chapter.open = true;
let parent = document.add_bookmark(None, &chapter)?;

let mut section = AddBookmarkOptions::default();
section.title = "Section 1.1".into();
section.target = "#page=2&zoom=150".into();
section.bold = true;
section.color = "#c00".into();
let child = document.add_bookmark(Some(&parent), &section)?;
let info = child.info()?;
println!("{} -> {}, {}", info.title, info.target, info.color);
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
const parent = await document.addBookmark(null, { title: "Chapter 1", target: "#page=1", open: true });
const child = await document.addBookmark(parent, {
  title: "Section 1.1",
  target: "#page=2&zoom=150",
  bold: true,
  color: "#c00",
});
const info = await child.info();
console.log(`${info.title} -> ${info.target}, ${info.color}`);
```
```python
from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as document:
    parent = document.add_bookmark(title="Chapter 1", target="#page=1", open=True)
    child = document.add_bookmark(
        parent, title="Section 1.1", target="#page=2&zoom=150", bold=True, color="#c00"
    )
    info = child.info
    print(f"{info.title} -> {info.target}, {info.color}")
```

### Targets

A target says where a bookmark goes. Page numbers in targets start at 1.

| Target                | Goes to                                                                                                                        |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------ |
| empty                 | Nowhere.                                                                                                                       |
| `#page=3`             | Page 3, keeping the current zoom.                                                                                              |
| `#page=3&view=Fit`    | Page 3, fitted. `view` also takes `FitB`, `FitH,top`, `FitV,left`, `FitBH,top`, `FitBV,left` and `FitR,left,bottom,right,top`. |
| `#page=3&zoom=150`    | Page 3 at 150 %; `zoom=150,left,top` also places it.                                                                           |
| `#nameddest=intro`    | The named destination `intro`.                                                                                                 |
| `https://example.com` | A URI. Any scheme but `javascript:`.                                                                                           |

The fragments follow RFC 8118. Reading gives targets in the same form.

### Colours

`color` takes `#rgb` or `#rrggbb`; empty means none. Reading gives `#rrggbb`, or empty.

## API reference

### `Document.bookmarks`

The top-level bookmarks, as listed now.

```rust
pub fn bookmarks(&self) -> Result<Bookmarks, PdfError>
```
```ts
bookmarks(): AsyncIterable<Bookmark>
```
```python
@property
def bookmarks(self) -> Bookmarks: ...
```

Fails `LimitExceeded` when the outline nests past the policy's depth limit. A bookmark reached twice, one without a title or a wrong count is a warning, or `Malformed` under `strict`.

### `Bookmark.children`

The bookmarks nested in this one.

```rust
pub fn children(&self) -> Result<Bookmarks, PdfError>
```
```ts
children(): AsyncIterable<Bookmark>
```
```python
@property
def children(self) -> Bookmarks: ...
```

Fails `StaleHandle` when the bookmark is no longer in the outline.

### `Bookmark.info`

The bookmark's properties.

```rust
pub fn info(&self) -> Result<BookmarkInfo, PdfError>
```
```ts
info(): Promise<BookmarkInfo>
```
```python
@property
def info(self) -> BookmarkInfo: ...
```

Returns a [`BookmarkInfo`](/docs/reference/types#bookmarkinfo): `title`, `target`, `open`, `bold`, `italic` and `color`. A target page outside the page tree reads as no target, with a warning.

### `Document.add_bookmark`

Adds a bookmark under `parent`, or at the top level.

```rust
// starlightpdf::document; AddBookmarkOptions in starlightpdf::navigation
pub fn add_bookmark(&self, parent: Option<&Bookmark>, options: &AddBookmarkOptions) -> Result<Bookmark, PdfError>

pub struct AddBookmarkOptions {
    pub bold: bool,
    pub color: String,
    pub index: Option<u32>,
    pub italic: bool,
    pub open: bool,
    pub target: String,
    pub title: String,
}
```
```ts
addBookmark(parent: Bookmark | null, options?: AddBookmarkOptions): Promise<Bookmark>

interface AddBookmarkOptions {
  readonly bold?: boolean;
  readonly color?: string;
  readonly index?: number;
  readonly italic?: boolean;
  readonly open?: boolean;
  readonly target?: string;
  readonly title?: string;
}
```
```python
def add_bookmark(
    self,
    parent: Bookmark | None = None,
    *,
    title: str = "",
    target: str = "",
    index: int | None = None,
    open: bool = False,
    bold: bool = False,
    italic: bool = False,
    color: str = "",
) -> Bookmark: ...
```

| Option   | Type               | Default | Description                                                     |
| -------- | ------------------ | ------- | --------------------------------------------------------------- |
| `parent` | `Bookmark` or none | none    | The bookmark to nest under; none for the top level.             |
| `title`  | string             | empty   | The title.                                                      |
| `target` | string             | empty   | Where it goes; see [Targets](/docs/features/bookmarks#targets). |
| `index`  | integer or none    | none    | Position among its siblings; none for last.                     |
| `open`   | bool               | `false` | Show its children expanded.                                     |
| `bold`   | bool               | `false` | Bold title.                                                     |
| `italic` | bool               | `false` | Italic title.                                                   |
| `color`  | string             | empty   | Title colour, `#rgb` or `#rrggbb`.                              |

Returns the new bookmark. Fails `InvalidArgument` for a target or colour not valid, a page past the last, an `index` past the number of siblings, or a parent from another document; `StaleHandle` for a parent no longer in the outline. A failure changes nothing.

## Limits

- Bookmarks cannot be changed or deleted yet: `Bookmark.set_info` and `Bookmark.delete` fail `NotImplemented`.
- Named destinations cannot be listed or set (`destinations`, `set_destination`), nor can viewer settings, page labels, document scripts, articles or layers.
