# Open

`Document.open` reads a PDF from a source, tolerating damage unless you ask for strict reading.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let version = document.version()?;
let pages = document.page_count()?;
writeln!(
    io::stdout(),
    "PDF {}.{}, {pages} pages",
    version.major,
    version.minor
)?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
const [major, minor] = await document.version();
console.log(`PDF ${major}.${minor}, ${await document.pageCount()} pages`);
```
```python
import sys

from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as document:
    major, minor = document.version
    sys.stdout.write(f"PDF {major}.{minor}, {document.page_count} pages\n")
```

`open` reads the header and the cross-reference data; the rest is read when you need it, so a later call can still find damage. Close the document when done; see [Documents](/docs/concepts/documents).

## Usage

### Open an encrypted file

Pass the user or the owner password. Without one, a file whose user password is empty opens as is. The examples read it from the environment variable `PDF_PASSWORD`.

```rust
use std::env;
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "encrypted.pdf".into();
let mut options = OpenOptions::default();
options.password = env::var("PDF_PASSWORD")?;
let document = Document::open(&Source::from_file(&file)?, None, &options)?;
writeln!(io::stdout(), "{}", document.info_dictionary()?.title)?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

const password = process.env["PDF_PASSWORD"];
if (password === undefined) throw new Error("PDF_PASSWORD is not set");
const source = await Source.fromBytes(await readFile("encrypted.pdf"));
await using document = await Document.open(source, null, { password });
console.log((await document.infoDictionary()).title);
```
```python
import os
import sys

from starlightpdf import Document, Source

password = os.environ["PDF_PASSWORD"]
with Document.open(Source.from_file("encrypted.pdf"), password=password) as document:
    sys.stdout.write(f"{document.info_dictionary.title}\n")
```

A wrong password fails `InvalidPassword`. See [Encryption](/docs/features/encryption).

### Read strictly

By default a damaged file is repaired where possible and each repair is recorded as a warning. With `strict`, the first deviation fails `Malformed`.

```rust
use std::io::{self, Write as _};

use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "damaged.pdf".into();
let source = Source::from_file(&file)?;

let tolerant = Document::open(&source, None, &OpenOptions::default())?;
writeln!(io::stdout(), "{} pages", tolerant.page_count()?)?;

let mut options = OpenOptions::default();
options.strict = true;
match Document::open(&source, None, &options) {
    Err(error) if error.code() == ErrorCode::Malformed => {
        writeln!(io::stdout(), "{}", error.code().name())?;
    }
    Err(error) => return Err(error.into()),
    Ok(_) => return Err("strict open did not fail".into()),
}
```
```ts
import { readFile } from "node:fs/promises";
import { Document, PdfError, Source } from "starlightpdf";

const source = await Source.fromBytes(await readFile("damaged.pdf"));

await using tolerant = await Document.open(source);
console.log(`${await tolerant.pageCount()} pages`);

try {
  await Document.open(source, null, { strict: true });
  throw new Error("strict open did not fail");
} catch (error) {
  if (!(error instanceof PdfError) || error.code !== "Malformed") throw error;
  console.log(error.code);
}
```
```python
import sys

from starlightpdf import Document, PdfError, Source

source = Source.from_file("damaged.pdf")

with Document.open(source) as tolerant:
    sys.stdout.write(f"{tolerant.page_count} pages\n")

try:
    Document.open(source, strict=True)
except PdfError as error:
    if error.code != "Malformed":
        raise
    sys.stdout.write(f"{error.code}\n")
else:
    msg = "strict open did not fail"
    raise RuntimeError(msg)
```

See [Errors and warnings](/docs/concepts/errors) for reading the warnings.

### Limit resources

Pass a resource policy to bound what an untrusted file may cost. Documents opened with one policy share its memory budget.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};

let mut limits = ResourcePolicyOptions::default();
limits.memory_budget = Some(64 << 20_u32);
limits.warning_limit = Some(100);
let policy = ResourcePolicy::new(&limits)?;

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let source = Source::from_file(&file)?;
let document = Document::open(&source, Some(&policy), &OpenOptions::default())?;
writeln!(io::stdout(), "{} pages", document.page_count()?)?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, ResourcePolicy, Source } from "starlightpdf";

const policy = await ResourcePolicy.create({ memoryBudget: 64 << 20, warningLimit: 100 });
const source = await Source.fromBytes(await readFile("input.pdf"));
await using document = await Document.open(source, policy);
console.log(`${await document.pageCount()} pages`);
```
```python
import sys

from starlightpdf import Document, ResourcePolicy, Source

policy = ResourcePolicy(memory_budget=64 << 20, warning_limit=100)
with Document.open(Source.from_file("input.pdf"), policy) as document:
    sys.stdout.write(f"{document.page_count} pages\n")
```

Every limit is listed on [Resource limits](/docs/concepts/resource-limits).

### Supply CMaps

Identity-H and Identity-V are built in. Text in a font that names another predefined CMap, such as `90ms-RKSJ-H`, needs that CMap file, supplied by name. Without it, rendering and extraction leave out the text, and what follows it on the line, with a warning, or fail `Unsupported` under `strict`; redaction fails `Unsupported`.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, PageOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::RenderOptions;

let mut cmap = FileSourceOptions::default();
cmap.file = "cmaps/90ms-RKSJ-H".into();
let mut options = OpenOptions::default();
options.cmap_names = vec!["90ms-RKSJ-H".into()];
options.cmaps = vec![Source::from_file(&cmap)?];

let mut file = FileSourceOptions::default();
file.file = "japanese.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &options)?;
let sink = Sink::in_memory(&MemorySinkOptions::default())?;
let page = document.page(&PageOptions::default())?;
page.render(&sink, None, &RenderOptions::default())?;
writeln!(io::stdout(), "{} bytes of PNG", sink.take_bytes()?.len())?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

const cmap = await Source.fromBytes(await readFile("cmaps/90ms-RKSJ-H"));
const source = await Source.fromBytes(await readFile("japanese.pdf"));
await using document = await Document.open(source, null, { cmapNames: ["90ms-RKSJ-H"], cmaps: [cmap] });
const sink = await Sink.inMemory();
await (await document.page({ index: 0 })).render(sink);
console.log(`${(await sink.takeBytes()).length} bytes of PNG`);
```
```python
import sys

from starlightpdf import Document, Sink, Source

cmap = Source.from_file("cmaps/90ms-RKSJ-H")
source = Source.from_file("japanese.pdf")
with Document.open(source, cmap_names=["90ms-RKSJ-H"], cmaps=[cmap]) as document:
    sink = Sink.in_memory()
    document.page(index=0).render(sink)
    sys.stdout.write(f"{len(sink.take_bytes())} bytes of PNG\n")
```

### Handle a file that is not a PDF

Every failure is a `PdfError` with a code; see [Error codes](/docs/reference/error-codes).

```rust
use std::io::{self, Write as _};

use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "broken.pdf".into();
match Document::open(&Source::from_file(&file)?, None, &OpenOptions::default()) {
    Err(error) if error.code() == ErrorCode::InvalidHeader => {
        writeln!(io::stdout(), "not a PDF")?;
    }
    Err(error) => return Err(error.into()),
    Ok(_) => return Err("broken.pdf opened".into()),
}
```
```ts
import { readFile } from "node:fs/promises";
import { Document, PdfError, Source } from "starlightpdf";

try {
  await Document.open(await Source.fromBytes(await readFile("broken.pdf")));
  throw new Error("broken.pdf opened");
} catch (error) {
  if (!(error instanceof PdfError) || error.code !== "InvalidHeader") throw error;
  console.log("not a PDF");
}
```
```python
import sys

from starlightpdf import Document, PdfError, Source

try:
    Document.open(Source.from_file("broken.pdf"))
except PdfError as error:
    if error.code != "InvalidHeader":
        raise
    sys.stdout.write("not a PDF\n")
else:
    msg = "broken.pdf opened"
    raise RuntimeError(msg)
```

## API reference

### `Document.open`

Opens a source.

```rust
// starlightpdf::document
pub fn open(source: &Source, policy: Option<&ResourcePolicy>, options: &OpenOptions) -> Result<Document, PdfError>

pub struct OpenOptions {
    pub cmap_names: Vec<String>,
    pub cmaps: Vec<Source>,
    pub password: String,
    pub private_key: Vec<u8>,
    pub strict: bool,
}
```
```ts
static open(source: Source, policy?: ResourcePolicy | null, options?: OpenOptions): Promise<Document>

interface OpenOptions {
  readonly cmapNames?: readonly string[];
  readonly cmaps?: readonly Source[];
  readonly password?: string;
  readonly strict?: boolean;
}
```
```python
@staticmethod
def open(
    source: Source,
    policy: ResourcePolicy | None = None,
    *,
    strict: bool = False,
    password: str = "",
    cmap_names: list[str] = [],
    cmaps: list[Source] = [],
) -> Document: ...
```

| Option        | Type                     | Default          | Description                                                                      |
| ------------- | ------------------------ | ---------------- | -------------------------------------------------------------------------------- |
| `policy`      | `ResourcePolicy` or none | library defaults | Limits for this document; see [Resource limits](/docs/concepts/resource-limits). |
| `strict`      | bool                     | `false`          | Fail `Malformed` at the first deviation instead of repairing it with a warning.  |
| `password`    | string                   | empty            | The user or owner password.                                                      |
| `cmap_names`  | list of strings          | empty            | The name of each of `cmaps`, one each. A name given twice: the last wins.        |
| `cmaps`       | list of sources          | empty            | Predefined CMap files that text in the document needs.                           |
| `private_key` | bytes                    | empty            | Rust only. Not used yet.                                                         |

Returns the [document](/docs/concepts/documents). Fails with:

| Code                              | When                                                                               |
| --------------------------------- | ---------------------------------------------------------------------------------- |
| `InvalidHeader`                   | No `%PDF-x.y` header, or a version past 2.x.                                       |
| `InvalidPassword`                 | The file is encrypted and the password is neither the user nor the owner password. |
| `Malformed`                       | Damage that cannot be repaired, or any deviation under `strict`.                   |
| `Unsupported`                     | An unknown security handler, or certificate encryption.                            |
| `NotSeekable`                     | The source reads only forward.                                                     |
| `InvalidArgument`                 | `cmap_names` and `cmaps` differ in length.                                         |
| `Io`                              | The source failed to read.                                                         |
| `LimitExceeded`, `BudgetExceeded` | The file passes a limit of the resource policy.                                    |

## Limits

- Certificate-encrypted files cannot be opened yet: `private_key` is ignored and the open fails `Unsupported`.
- Forward-only sources fail `NotSeekable`; see [Sources](/docs/features/sources).
