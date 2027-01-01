# Combine and split

Merge documents, copy, reorder or duplicate pages, split a document into parts, and put several pages on each sheet.

```rust
use starlightpdf::arrange::InsertPagesOptions;
use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{FileSinkOptions, Sink};

let mut file = FileSourceOptions::default();
file.file = "a.pdf".into();
let first = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
file.file = "b.pdf".into();
let second = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

first.insert_pages(&second, &InsertPagesOptions::default())?;

let mut merged = FileSinkOptions::default();
merged.file = "merged.pdf".into();
drop(first.save(&Sink::from_file(&merged)?, None, &SaveOptions::default())?);
```
```ts
import { readFile, writeFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using first = await Document.open(await Source.fromBytes(await readFile("a.pdf")));
await using second = await Document.open(await Source.fromBytes(await readFile("b.pdf")));

await first.insertPages(second);

const sink = await Sink.inMemory();
await first.save(sink);
await writeFile("merged.pdf", await sink.takeBytes());
```
```python
from starlightpdf import Document, Sink, Source

first = Document.open(Source.from_file("a.pdf"))
second = Document.open(Source.from_file("b.pdf"))

first.insert_pages(second)

first.save(Sink.from_file("merged.pdf"))
```

## Usage

Each example below continues the first one on this page, where `a.pdf` has three pages and `b.pdf` five.

### Extract pages

Copy pages into a new document. `pages` lists source indexes in the order you want them.

```rust
use starlightpdf::document::CreateOptions;

let extract = Document::create(None, &CreateOptions::default())?;
let mut range = InsertPagesOptions::default();
range.pages = Some(vec![1, 2, 3]);
extract.insert_pages(&second, &range)?;
```
```ts
await using extract = await Document.create();
await extract.insertPages(second, { pages: [1, 2, 3] });
```
```python
extract = Document.create()
extract.insert_pages(second, pages=[1, 2, 3])
```

### Reorder pages

```rust
use starlightpdf::document::CreateOptions;

let backwards = Document::create(None, &CreateOptions::default())?;
let mut order = InsertPagesOptions::default();
order.pages = Some(vec![4, 3, 2, 1, 0]);
backwards.insert_pages(&second, &order)?;
```
```ts
await using backwards = await Document.create();
await backwards.insertPages(second, { pages: [4, 3, 2, 1, 0] });
```
```python
backwards = Document.create()
backwards.insert_pages(second, pages=[4, 3, 2, 1, 0])
```

### Duplicate a page

A document can insert its own pages. A page listed twice is copied twice. It keeps its encryption, bookmarks,
attachments, scripts and actions, and the copies use its layers, so these need no `allow_loss`. The rest still needs
it: an XFA form, signed fields on the copied pages, structure, threads, any other catalog entry, and links to pages
not copied.

```rust
let mut copy = InsertPagesOptions::default();
copy.pages = Some(vec![0]);
copy.index = Some(1);
first.insert_pages(&first, &copy)?;
```
```ts
await first.insertPages(first, { pages: [0], index: 1 });
```
```python
first.insert_pages(first, pages=[0], index=1)
```

### Split every N pages

The last part holds the rest.

```rust
use std::io::{self, Write as _};

use starlightpdf::arrange::SplitOptions;

let mut every = SplitOptions::default();
every.count = 2;
let parts = second.split(&every)?;
for number in 1_u32.. {
    let Some(part) = parts.next()? else { break };
    let mut out = FileSinkOptions::default();
    out.file = format!("part-{number}.pdf").into();
    drop(part.save(&Sink::from_file(&out)?, None, &SaveOptions::default())?);
    writeln!(io::stdout(), "part {number}: {} pages", part.page_count()?)?;
}
```
```ts
let number = 0;
for await (const part of second.split({ count: 2 })) {
  number += 1;
  const out = await Sink.inMemory();
  await part.save(out);
  await writeFile(`part-${number}.pdf`, await out.takeBytes());
  console.log(`part ${number}: ${await part.pageCount()} pages`);
}
```
```python
import sys

for number, part in enumerate(second.split(count=2), start=1):
    part.save(Sink.from_file(f"part-{number}.pdf"))
    sys.stdout.write(f"part {number}: {part.page_count} pages\n")
```

### Split at given pages

Each index in `starts` begins a part. Pages before the first start are in no part.

```rust
use std::io::{self, Write as _};

use starlightpdf::arrange::{SplitBy, SplitOptions};

let mut at = SplitOptions::default();
at.by = SplitBy::Ranges;
at.starts = vec![0, 3];
let parts = second.split(&at)?;
while let Some(part) = parts.next()? {
    writeln!(io::stdout(), "{} pages", part.page_count()?)?; // 3, then 2
}
```
```ts
for await (const part of second.split({ by: "Ranges", starts: [0, 3] })) {
  console.log(`${await part.pageCount()} pages`); // 3, then 2
}
```
```python
import sys

for part in second.split(by="Ranges", starts=[0, 3]):
    sys.stdout.write(f"{part.page_count} pages\n")  # 3, then 2
```

### Put several pages on each sheet

Two pages side by side on A4 landscape, unless you give `columns`, `rows`, a sheet size or a margin.

```rust
use std::io::{self, Write as _};

use starlightpdf::arrange::ImposeOptions;

let sheets = second.impose(None, &ImposeOptions::default())?;
writeln!(io::stdout(), "{} sheets", sheets.page_count()?)?; // 3
```
```ts
await using sheets = await second.impose();
console.log(`${await sheets.pageCount()} sheets`); // 3
```
```python
import sys

sheets = second.impose()
sys.stdout.write(f"{sheets.page_count} sheets\n")  # 3
```

### Accept losses

Content the target cannot keep, such as bookmarks, fails `LossRefused`. Set `allow_loss` to leave it out instead.

```rust
file.file = "bookmarked.pdf".into();
let bookmarked = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let mut lossy = InsertPagesOptions::default();
lossy.allow_loss = true;
first.insert_pages(&bookmarked, &lossy)?;
```
```ts
await using bookmarked = await Document.open(await Source.fromBytes(await readFile("bookmarked.pdf")));
await first.insertPages(bookmarked, { allowLoss: true });
```
```python
bookmarked = Document.open(Source.from_file("bookmarked.pdf"))
first.insert_pages(bookmarked, allow_loss=True)
```

## API reference

### `Document.insert_pages`

Inserts pages of `source`, which may be this document.

```rust
pub fn insert_pages(&self, from: &Document, options: &InsertPagesOptions) -> Result<(), PdfError>
```
```ts
insertPages(source: Document, options?: InsertPagesOptions): Promise<void>
```
```python
def insert_pages(
    self,
    source: Document,
    /,
    *,
    pages: list[int] | None = None,
    index: int | None = None,
    allow_loss: bool = False,
) -> None
```

| Option       | Type         | Default             | Description                                                                          |
| ------------ | ------------ | ------------------- | ------------------------------------------------------------------------------------ |
| `pages`      | integer list | all, in order       | Source page indexes in the order to insert, once per mention. Empty inserts nothing. |
| `index`      | integer      | after the last page | Where the pages go, 0 to `page_count`.                                               |
| `allow_loss` | boolean      | `false`             | Leave out what this document cannot keep instead of failing.                         |

Each page comes with its content, boxes, rotation and the resources it uses. Links between inserted pages lead to
them. Form fields on inserted pages come along; a top-level one whose name is taken here gains `+1`, or the next free
number. The source is read as it is now: changing or closing it later changes nothing here.

Fails with `InvalidArgument` for a page or `index` past the last. Fails with `LossRefused`, unless `allow_loss`, for
an encrypted source, for what the source holds outside its pages (bookmarks, an XFA form, a structure tree,
attachments, scripts and the like), for a signed field on an inserted page, for form fields where this document has an
XFA form, and for a link, `IRT` or `Popup` to a page or annotation not inserted. With `allow_loss` the other fields
still come along. When the source is this document, its encryption, bookmarks, actions, open action, attachments and
scripts do not fail, as it keeps them; the rest does, and so does such a link. The copies use the document's layers, so
they show and hide as the originals. A failure changes nothing.

### `Document.split`

Splits the pages into [parts](/docs/concepts/documents): new documents, made one at a time.

```rust
pub fn split(&self, options: &SplitOptions) -> Result<Documents, PdfError>
```
```ts
split(options: SplitOptions): AsyncIterable<Document>
```
```python
def split(
    self,
    *,
    by: SplitBy = "Pages",
    count: int = 0,
    starts: list[int] = [],
    allow_loss: bool = False,
) -> Documents
```

| Option       | Type                                       | Default | Description                                                                           |
| ------------ | ------------------------------------------ | ------- | ------------------------------------------------------------------------------------- |
| `by`         | [`SplitBy`](/docs/reference/types#splitby) | `Pages` | `Pages`: `count` pages per part. `Ranges`: a part from each of `starts`.              |
| `count`      | integer                                    | 0       | Pages per part, for `Pages`; at least 1.                                              |
| `starts`     | integer list                               | empty   | First page of each part, for `Ranges`: ascending, not empty, each below `page_count`. |
| `allow_loss` | boolean                                    | `false` | Leave out what a part cannot keep instead of failing.                                 |

A part holds only its pages, under a page tree of its own, with their inherited attributes and the resources they
use, the form fields on them, and the document's info dictionary, output intents and layers. Links between its pages
lead to them. A part is never encrypted and is unsaved until you save it.

Fails with `InvalidArgument` for a `count` of 0 under `Pages`, or `starts` empty, not ascending or past the last page
under `Ranges`. Fails with `LossRefused`, unless `allow_loss`, for encryption, an XFA form, bookmarks, a structure
tree, attachments, scripts, threads and other document-level content, for a signed field on a part's page, and for a
link or `GoTo` action to a page in another part. With `allow_loss` these are left out, other fields kept; such a link or
signed field keeps its appearance.

### `Documents`

The [cursor](/docs/concepts/api-model) of parts `split` returns. JavaScript has no `Documents` class: `split` returns
an `AsyncIterable<Document>`.

```rust
pub fn next(&self) -> Result<Option<Document>, PdfError>
```
```python
@final
class Documents:
    def __iter__(self) -> Self: ...
    def __next__(self) -> Document: ...
```

Each part is made when you ask for the next one. After the split document's next edit, the cursor and every part
fail with `StaleHandle`. In JavaScript, each `for await` over the same result starts the split again.

### `Document.impose`

Puts the pages on sheets, several to a sheet, in a new document.

```rust
pub fn impose(&self, progress: Option<&dyn Progress>, options: &ImposeOptions) -> Result<Document, PdfError>
```
```ts
impose(progress?: Progress | null, options?: ImposeOptions): Promise<Document>
```
```python
def impose(
    self,
    progress: Callable[[int, int], bool] | None = None,
    *,
    columns: int | None = None,
    rows: int | None = None,
    margin: float = 0.0,
    sheet_width: float | None = None,
    sheet_height: float | None = None,
    kind: Imposition = "NUp",
    allow_loss: bool = False,
) -> Document
```

| Option         | Type                                             | Default                | Description                                               |
| -------------- | ------------------------------------------------ | ---------------------- | --------------------------------------------------------- |
| `kind`         | [`Imposition`](/docs/reference/types#imposition) | `NUp`                  | How pages go onto sheets.                                 |
| `columns`      | integer                                          | 2                      | Cells across a sheet.                                     |
| `rows`         | integer                                          | 1                      | Cells down a sheet.                                       |
| `sheet_width`  | number                                           | 841.8898, A4 landscape | Points.                                                   |
| `sheet_height` | number                                           | 595.2756, A4 landscape | Points.                                                   |
| `margin`       | number                                           | 0                      | Points around the sheet and between cells.                |
| `allow_loss`   | boolean                                          | `false`                | Leave out what the sheets cannot keep instead of failing. |

Pages fill each sheet left to right, then top to bottom, in equal cells. Each shows as displayed, with its rotation
and user unit, cut to its crop box, scaled by one factor to fit its cell and centred there. Layers keep their default
visibility. `progress` is told each sheet done. The result reads this document as a part does: after this document's
next edit, it fails with `StaleHandle`.

Fails with `InvalidArgument` for 0 `columns` or `rows`, a number negative or not finite, or a sheet and margin that
leave a cell no room. Fails with `LossRefused`, unless `allow_loss`, for annotations, form fields and page actions,
and for what `split` refuses to lose. `Booklet`, `Poster` and `Tile` fail `NotImplemented`.

## Limits

- Splitting `by` `Bookmarks` or `Size` fails `NotImplemented`. Rust's `level` and `max_bytes` options serve only
  those.
- Pages cannot be deleted or moved in place. Copy the ones you want into a new document, as above.
- Imposing as a `Booklet`, `Poster` or `Tile` fails `NotImplemented`. `Document.insert_toc` exists in Rust only and
  fails `NotImplemented`. See [Not yet implemented](/docs/reference/unimplemented).
