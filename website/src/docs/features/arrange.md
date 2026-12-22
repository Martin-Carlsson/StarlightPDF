# Combine and split

Merge documents, copy, reorder or duplicate pages, and split a document into parts.

```rust
use starlightpdf::arrange::InsertPagesOptions;
use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{FileSinkOptions, Sink};

let mut file = FileSourceOptions::default();
file.file = "a.pdf".into();
let a = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
file.file = "b.pdf".into();
let b = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

a.insert_pages(&b, &InsertPagesOptions::default())?;

let mut merged = FileSinkOptions::default();
merged.file = "merged.pdf".into();
a.save(&Sink::from_file(&merged)?, None, &SaveOptions::default())?;
println!("{} pages", a.page_count()?);
```
```ts
import { readFile, writeFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using a = await Document.open(await Source.fromBytes(await readFile("a.pdf")));
await using b = await Document.open(await Source.fromBytes(await readFile("b.pdf")));

await a.insertPages(b);

const sink = await Sink.inMemory();
await a.save(sink);
await writeFile("merged.pdf", await sink.takeBytes());
console.log(`${await a.pageCount()} pages`);
```
```python
from starlightpdf import Document, Sink, Source

a = Document.open(Source.from_file("a.pdf"))
b = Document.open(Source.from_file("b.pdf"))

a.insert_pages(b)

a.save(Sink.from_file("merged.pdf"))
print(f"{a.page_count} pages")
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
extract.insert_pages(&b, &range)?;
println!("{} pages", extract.page_count()?); // 3
```
```ts
await using extract = await Document.create();
await extract.insertPages(b, { pages: [1, 2, 3] });
console.log(`${await extract.pageCount()} pages`); // 3
```
```python
extract = Document.create()
extract.insert_pages(b, pages=[1, 2, 3])
print(f"{extract.page_count} pages")  # 3
```

### Reorder pages

```rust
use starlightpdf::document::CreateOptions;

let backwards = Document::create(None, &CreateOptions::default())?;
let mut order = InsertPagesOptions::default();
order.pages = Some(vec![4, 3, 2, 1, 0]);
backwards.insert_pages(&b, &order)?;
```
```ts
await using backwards = await Document.create();
await backwards.insertPages(b, { pages: [4, 3, 2, 1, 0] });
```
```python
backwards = Document.create()
backwards.insert_pages(b, pages=[4, 3, 2, 1, 0])
```

### Duplicate a page

A document can insert its own pages. A page listed twice is copied twice. It keeps its encryption, bookmarks,
attachments, scripts and actions, and the copies use its layers, so these need no `allow_loss`. The rest still needs
it: form fields, even when the copied pages have none, structure, threads, any other catalog entry, and links to
pages not copied.

```rust
let mut copy = InsertPagesOptions::default();
copy.pages = Some(vec![0]);
copy.index = Some(1);
a.insert_pages(&a, &copy)?;
println!("{} pages", a.page_count()?); // 9
```
```ts
await a.insertPages(a, { pages: [0], index: 1 });
console.log(`${await a.pageCount()} pages`); // 9
```
```python
a.insert_pages(a, pages=[0], index=1)
print(f"{a.page_count} pages")  # 9
```

### Split every N pages

The last part holds the rest.

```rust
use starlightpdf::arrange::SplitOptions;

let mut every = SplitOptions::default();
every.count = 2;
let parts = b.split(&every)?;
let mut number = 0;
while let Some(part) = parts.next()? {
    number += 1;
    let mut out = FileSinkOptions::default();
    out.file = format!("part-{number}.pdf").into();
    part.save(&Sink::from_file(&out)?, None, &SaveOptions::default())?;
    println!("part {number}: {} pages", part.page_count()?);
}
```
```ts
let number = 0;
for await (const part of b.split({ count: 2 })) {
  number += 1;
  const out = await Sink.inMemory();
  await part.save(out);
  await writeFile(`part-${number}.pdf`, await out.takeBytes());
  console.log(`part ${number}: ${await part.pageCount()} pages`);
}
```
```python
for number, part in enumerate(b.split(count=2), start=1):
    part.save(Sink.from_file(f"part-{number}.pdf"))
    print(f"part {number}: {part.page_count} pages")
```

### Split at given pages

Each index in `starts` begins a part. Pages before the first start are in no part.

```rust
use starlightpdf::arrange::{SplitBy, SplitOptions};

let mut at = SplitOptions::default();
at.by = SplitBy::Ranges;
at.starts = vec![0, 3];
let parts = b.split(&at)?;
while let Some(part) = parts.next()? {
    println!("{} pages", part.page_count()?); // 3, then 2
}
```
```ts
for await (const part of b.split({ by: "Ranges", starts: [0, 3] })) {
  console.log(`${await part.pageCount()} pages`); // 3, then 2
}
```
```python
for part in b.split(by="Ranges", starts=[0, 3]):
    print(f"{part.page_count} pages")  # 3, then 2
```

### Accept losses

Content the target cannot keep, such as bookmarks or form fields, fails `LossRefused`. Set `allow_loss` to leave it
out instead.

```rust
file.file = "bookmarked.pdf".into();
let bookmarked = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let mut lossy = InsertPagesOptions::default();
lossy.allow_loss = true;
a.insert_pages(&bookmarked, &lossy)?;
```
```ts
await using bookmarked = await Document.open(await Source.fromBytes(await readFile("bookmarked.pdf")));
await a.insertPages(bookmarked, { allowLoss: true });
```
```python
bookmarked = Document.open(Source.from_file("bookmarked.pdf"))
a.insert_pages(bookmarked, allow_loss=True)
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
them. The source is read as it is now: changing or closing it later changes nothing here.

Fails with `InvalidArgument` for a page or `index` past the last. Fails with `LossRefused`, unless `allow_loss`, for
an encrypted source, for what the source holds outside its pages (bookmarks, form fields, a structure tree,
attachments, scripts and the like), and for a link, `IRT` or `Popup` to a page or annotation not inserted. When the
source is this document, its encryption, bookmarks, actions, open action, attachments and scripts do not fail, as it
keeps them; the rest does, form fields even when the pages inserted hold none, and so does such a link. The copies
use the document's layers, so they show and hide as the originals. A failure changes nothing.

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
use, plus the document's info dictionary, output intents and layers. Links between its pages lead to them. A part
is never encrypted and is unsaved until you save it.

Fails with `InvalidArgument` for a `count` of 0 under `Pages`, or `starts` empty, not ascending or past the last page
under `Ranges`. Fails with `LossRefused`, unless `allow_loss`, for encryption, form fields, bookmarks, a structure
tree, attachments, scripts, threads and other document-level content, and for a link or `GoTo` action to a page in
another part. With `allow_loss` these are left out; such a link keeps its appearance.

### `Documents`

The [cursor](/docs/concepts/api-model) of parts `split` returns. JavaScript has no `Documents` class: `split` returns
an `AsyncIterable<Document>`.

```rust
pub fn next(&self) -> Result<Option<Document>, PdfError>
```
```python
class Documents:
    def __iter__(self) -> Self: ...
    def __next__(self) -> Document: ...
```

Each part is made when you ask for the next one. After the split document's next edit, the cursor and every part
fail with `StaleHandle`. In JavaScript, each `for await` over the same result starts the split again.

## Limits

- Splitting `by` `Bookmarks` or `Size` fails `NotImplemented`. Rust's `level` and `max_bytes` options serve only
  those.
- Pages cannot be deleted or moved in place. Copy the ones you want into a new document, as above.
- `Document.impose` and `Document.insert_toc` exist in Rust only and fail `NotImplemented`. See
  [Not yet implemented](/docs/reference/unimplemented).
