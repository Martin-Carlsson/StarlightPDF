# Create

`Document.create` makes a new, empty document that you fill with pages and save.

```rust
use starlightpdf::arrange::InsertBlankPageOptions;
use starlightpdf::document::{CreateOptions, Document, SaveOptions};
use starlightpdf::output::{FileSinkOptions, Sink};

let document = Document::create(None, &CreateOptions::default())?;
document.insert_blank_page(&InsertBlankPageOptions::default())?;

let mut file = FileSinkOptions::default();
file.file = "output.pdf".into();
document.save(&Sink::from_file(&file)?, None, &SaveOptions::default())?;
println!("{} page", document.page_count()?);
```
```ts
import { writeFile } from "node:fs/promises";
import { Document, Sink } from "starlightpdf";

await using document = await Document.create();
await document.insertBlankPage();

const sink = await Sink.inMemory();
await document.save(sink);
await writeFile("output.pdf", await sink.takeBytes());
console.log(`${await document.pageCount()} page`);
```
```python
from starlightpdf import Document, Sink

with Document.create() as document:
    document.insert_blank_page()
    document.save(Sink.from_file("output.pdf"))
    print(f"{document.page_count} page")
```

A new document has no pages, and a document without pages cannot be saved. Add pages with `insert_blank_page` ([Pages](/docs/features/pages)) or copy them from another document with `insert_pages` ([Combine and split](/docs/features/arrange)).

## Usage

### Choose the PDF version

The default is PDF 2.0. Any version from 1.0 to 1.7 is accepted too.

```rust
use starlightpdf::document::{CreateOptions, Document};
use starlightpdf::Version;

let mut version = Version::default();
version.major = 1;
version.minor = 7;
let mut options = CreateOptions::default();
options.version = Some(version);
let document = Document::create(None, &options)?;
let made = document.version()?;
println!("PDF {}.{}", made.major, made.minor);
```
```ts
import { Document } from "starlightpdf";

await using document = await Document.create(null, { version: [1, 7] });
const [major, minor] = await document.version();
console.log(`PDF ${major}.${minor}`);
```
```python
from starlightpdf import Document

with Document.create(version=(1, 7)) as document:
    major, minor = document.version
    print(f"PDF {major}.{minor}")
```

### Start from pages of another document

```rust
use starlightpdf::arrange::InsertPagesOptions;
use starlightpdf::document::{CreateOptions, Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let source = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

let document = Document::create(None, &CreateOptions::default())?;
let mut options = InsertPagesOptions::default();
options.pages = Some(vec![2, 0]);
document.insert_pages(&source, &options)?;
println!("{} pages", document.page_count()?);
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using source = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
await using document = await Document.create();
await document.insertPages(source, { pages: [2, 0] });
console.log(`${await document.pageCount()} pages`);
```
```python
from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as source, Document.create() as document:
    document.insert_pages(source, pages=[2, 0])
    print(f"{document.page_count} pages")
```

## API reference

### `Document.create`

A new document with no pages.

```rust
// starlightpdf::document
pub fn create(policy: Option<&ResourcePolicy>, options: &CreateOptions) -> Result<Document, PdfError>

pub struct CreateOptions {
    pub cmap_names: Vec<String>,
    pub cmaps: Vec<Source>,
    pub version: Option<Version>,
}
```
```ts
static create(policy?: ResourcePolicy | null, options?: CreateOptions): Promise<Document>

interface CreateOptions {
  readonly cmapNames?: readonly string[];
  readonly cmaps?: readonly Source[];
  readonly version?: readonly [number, number];
}
```
```python
@staticmethod
def create(
    policy: ResourcePolicy | None = None,
    *,
    version: tuple[int, int] | None = None,
    cmap_names: list[str] = [],
    cmaps: list[Source] = [],
) -> Document: ...
```

| Option       | Type                                               | Default          | Description                                                                      |
| ------------ | -------------------------------------------------- | ---------------- | -------------------------------------------------------------------------------- |
| `policy`     | `ResourcePolicy` or none                           | library defaults | Limits for this document; see [Resource limits](/docs/concepts/resource-limits). |
| `version`    | [`Version`](/docs/reference/types#version) or none | 2.0              | The PDF version: 1.0 to 1.7, or 2.0.                                             |
| `cmap_names` | list of strings                                    | empty            | As for [`Document.open`](/docs/features/open).                                   |
| `cmaps`      | list of sources                                    | empty            | Predefined CMap files that text from inserted pages needs.                       |

Returns the new document; `has_changes` is true from the start. Fails `InvalidArgument` for another version, or when `cmap_names` and `cmaps` differ in length; `BudgetExceeded` past the policy's memory budget.

## Limits

- Text, paths and other content cannot be drawn yet; a created document holds blank pages, inserted pages and [images](/docs/features/images).
