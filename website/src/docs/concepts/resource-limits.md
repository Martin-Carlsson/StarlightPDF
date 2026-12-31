# Resource limits

A resource policy caps the memory, decoded data, nesting depth, objects and warnings a document may use, so untrusted input cannot exhaust memory.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};

let mut limits = ResourcePolicyOptions::default();
limits.memory_budget = Some(256 << 20_u32);
limits.warning_limit = Some(100);
let policy = ResourcePolicy::new(&limits)?;

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let first = Document::open(
    &Source::from_file(&file)?,
    Some(&policy),
    &OpenOptions::default(),
)?;
let second = Document::open(
    &Source::from_file(&file)?,
    Some(&policy),
    &OpenOptions::default(),
)?;
let (one, two) = (first.page_count()?, second.page_count()?);
writeln!(io::stdout(), "pages: {one} {two}")?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, ResourcePolicy, Source } from "starlightpdf";

const policy = await ResourcePolicy.create({ memoryBudget: 256 * 2 ** 20, warningLimit: 100 });

const bytes = await readFile("input.pdf");
await using first = await Document.open(await Source.fromBytes(bytes), policy);
await using second = await Document.open(await Source.fromBytes(bytes), policy);
console.log(`pages: ${await first.pageCount()} ${await second.pageCount()}`);
```
```python
import sys

from starlightpdf import Document, ResourcePolicy, Source

policy = ResourcePolicy(memory_budget=256 << 20, warning_limit=100)

path = "input.pdf"
with (
    Document.open(Source.from_file(path), policy) as first,
    Document.open(Source.from_file(path), policy) as second,
):
    sys.stdout.write(f"pages: {first.page_count} {second.page_count}\n")
```

Pass the policy to [`Document.open`](/docs/features/open) or [`Document.create`](/docs/features/create). Without one, a document gets the defaults and a memory budget of its own.

## Sharing

Documents opened with the same policy share its memory budget: 256 MiB above caps both documents together. Give each document its own policy to cap each alone. The other limits apply per stream, per object or per document, whichever policy they come from.

Work is charged to the document that asked for it, also when it reads another document's data, as `Document.insert_pages` does.

## Memory

Library memory grows with what you touch and change, not with the file's size: the cache, the overlay of changes, an operation's buffers and a few bytes of bookkeeping per object. Rendering holds one band of rows at a time, never the whole page. The budget counts library allocations only: not your buffers, the language runtime or the OS cache.

When held work outgrows the memory budget, the operation fails `BudgetExceeded`. Exceeding any other limit fails `LimitExceeded`.

```rust
use std::io::{self, Write as _};

use starlightpdf::ErrorCode;
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::limits::{ResourcePolicy, ResourcePolicyOptions};

let mut limits = ResourcePolicyOptions::default();
limits.depth_limit = Some(7);
let policy = ResourcePolicy::new(&limits)?;

let mut file = FileSourceOptions::default();
file.file = "deep-bookmarks.pdf".into();
let document = Document::open(
    &Source::from_file(&file)?,
    Some(&policy),
    &OpenOptions::default(),
)?;
let walked = document.bookmarks().and_then(|bookmarks| {
    while let Some(bookmark) = bookmarks.next()? {
        drop(writeln!(io::stdout(), "{}", bookmark.info()?.title));
    }
    Ok(())
});
match walked {
    Err(error) if error.code() == ErrorCode::LimitExceeded => {
        writeln!(io::stdout(), "{}", error.code().name())?;
    }
    Err(error) => return Err(error.into()),
    Ok(()) => return Err("bookmarks did not fail".into()),
}
```
```ts
import { readFile } from "node:fs/promises";
import { Document, PdfError, ResourcePolicy, Source } from "starlightpdf";

const policy = await ResourcePolicy.create({ depthLimit: 7 });

const bytes = await readFile("deep-bookmarks.pdf");
await using document = await Document.open(await Source.fromBytes(bytes), policy);
try {
  for await (const bookmark of document.bookmarks()) {
    console.log((await bookmark.info()).title);
  }
  throw new Error("bookmarks did not fail");
} catch (error) {
  if (!(error instanceof PdfError) || error.code !== "LimitExceeded") throw error;
  console.log(error.code);
}
```
```python
import sys

from starlightpdf import Document, PdfError, ResourcePolicy, Source

policy = ResourcePolicy(depth_limit=7)

with Document.open(Source.from_file("deep-bookmarks.pdf"), policy) as document:
    try:
        for bookmark in document.bookmarks:
            sys.stdout.write(f"{bookmark.info.title}\n")
    except PdfError as error:
        if error.code != "LimitExceeded":
            raise
        sys.stdout.write(f"{error.code}\n")
    else:
        msg = "bookmarks did not fail"
        raise RuntimeError(msg)
```

## API reference

### `ResourcePolicy.new`

Makes a policy. Each option left unset takes its default.

```rust
// starlightpdf::limits
pub fn new(options: &ResourcePolicyOptions) -> Result<ResourcePolicy, PdfError>
```
```ts
static create(options: ResourcePolicyOptions): Promise<ResourcePolicy>
```
```python
def __new__(
    cls,
    *,
    cache_limit: int | None = None,
    decoded_limit: int | None = None,
    depth_limit: int | None = None,
    memory_budget: int | None = None,
    object_limit: int | None = None,
    warning_limit: int | None = None,
) -> Self
```

| Option          | Type                | Default    | Description                                                                                                             |
| --------------- | ------------------- | ---------- | ----------------------------------------------------------------------------------------------------------------------- |
| `cache_limit`   | integer, at least 1 | none       | Bytes each document may keep between calls to save rereading; see [Limits](#limits).                                    |
| `decoded_limit` | integer, at least 1 | 1 GiB      | Bytes one stream may decode to. Past it: `LimitExceeded`.                                                               |
| `depth_limit`   | integer, 1 to 1,024 | 256        | How deep arrays and dictionaries may nest. Past it: `LimitExceeded`.                                                    |
| `memory_budget` | integer, at least 1 | 1 GiB      | Bytes of held work (overlay, bookkeeping, buffers) the policy's documents may hold together. Past it: `BudgetExceeded`. |
| `object_limit`  | integer, at least 1 | 16,777,216 | Objects in use per document. Past it: `LimitExceeded`.                                                                  |
| `warning_limit` | integer, 0 or more  | 1,000      | [Warnings](/docs/concepts/errors) kept per document; the rest are only counted.                                         |

Rust takes each option as `Option<u64>` (`depth_limit` and `warning_limit` as `Option<u32>`); `None` is the default. JavaScript is `ResourcePolicy.create(options)`, async; Python is the `ResourcePolicy(...)` constructor.

Fails with `InvalidArgument` for a limit of 0 (but `warning_limit`) or a `depth_limit` over 1,024, and in Rust with `NotImplemented` for an option not implemented yet.

## Limits

- Temporary storage is not implemented. Work past the memory budget always fails `BudgetExceeded` rather than spilling to disk, and a forward-only source fails `NotSeekable`, except in Rust's `Document::add_font`.
- These Rust options fail `NotImplemented` when set: `concurrency`, `temporary_directory`, `temporary_quota`. The bindings do not offer them.
- So far `memory_budget` counts added fonts, per-object bookkeeping and object reads outside saves, renders, page lookups and form fields; other work is not yet charged.
- `cache_limit` covers decoded object streams and what form fields share, together. It lowers their fixed limits, 4 MiB and 32 MiB per document, and never raises them.
- Reading form fields keeps what they share, such as a list of choices, beside `memory_budget`: per document at most 32 MiB and a quarter of it. It is freed at the next read of choices after a change, or once the document and everything read from it are dropped; closing the document does not free it.
- Reading a form field or setting its value, if it succeeds, gives the same whatever was read before, unless an earlier read rebuilt a damaged cross-reference table. Near a limit, whether it succeeds may depend on earlier reads. A value that fails to be set changes nothing.
- A render also has a fixed [work limit](/docs/features/render); past it, it fails `LimitExceeded`.
