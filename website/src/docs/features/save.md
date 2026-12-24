# Save

`Document.save` writes the document, with your changes, to a sink. Unless opened `strict`, an object that cannot be parsed is written as `null`, with a warning.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{FileSinkOptions, Sink};

let mut input = FileSourceOptions::default();
input.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&input)?, None, &OpenOptions::default())?;

let mut output = FileSinkOptions::default();
output.file = "output.pdf".into();
let report = document.save(&Sink::from_file(&output)?, None, &SaveOptions::default())?;
writeln!(io::stdout(), "saved {} bytes", report.length)?;
```
```ts
import { readFile, writeFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));

const sink = await Sink.inMemory();
const report = await document.save(sink);
await writeFile("output.pdf", await sink.takeBytes());
console.log(`saved ${report.length} bytes`);
```
```python
import sys

from starlightpdf import Document, Sink, Source

with Document.open(Source.from_file("input.pdf")) as document:
    report = document.save(Sink.from_file("output.pdf"))
    sys.stdout.write(f"saved {report.length} bytes\n")
```

By default a save is a full rewrite: it writes only the objects still reachable, renumbered, unchanged streams byte for byte; an incremental save appends the changes instead (see below). The document stays open and unchanged, so you can keep editing and save again. Saving to a file replaces it only on success; see [Sinks](/docs/features/sinks).

The same document saved with the same options and library version gives the same bytes on every platform, native or WebAssembly, unless the output is AES-encrypted.

## Usage

### Make the file smaller

`optimizations` apply whole-file work while writing.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, Optimization, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};

let mut input = FileSourceOptions::default();
input.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&input)?, None, &OpenOptions::default())?;

let mut options = SaveOptions::default();
options.optimizations = vec![
    Optimization::CompressStreams,
    Optimization::Deduplicate,
    Optimization::ObjectStreams,
    Optimization::SubsetFonts,
];
let sink = Sink::in_memory(&MemorySinkOptions::default())?;
let report = document.save(&sink, None, &options)?;
writeln!(io::stdout(), "saved {} bytes", report.length)?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));

const report = await document.save(await Sink.inMemory(), null, {
  optimizations: ["CompressStreams", "Deduplicate", "ObjectStreams", "SubsetFonts"],
});
console.log(`saved ${report.length} bytes`);
```
```python
import sys

from starlightpdf import Document, Sink, Source

with Document.open(Source.from_file("input.pdf")) as document:
    report = document.save(
        Sink.in_memory(),
        optimizations=[
            "CompressStreams",
            "Deduplicate",
            "ObjectStreams",
            "SubsetFonts",
        ],
    )
    sys.stdout.write(f"saved {report.length} bytes\n")
```

| Optimization      | Effect                                                                                                                                                                |
| ----------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `CompressStreams` | Compresses streams stored without a filter, or with only ASCII, LZW or run-length ones, with `FlateDecode` where smaller; metadata stays readable. PDF 1.2 and later. |
| `Deduplicate`     | Stores identical streams, fonts, font descriptors, encodings, graphics states, functions, shadings and colour spaces once.                                            |
| `ObjectStreams`   | Packs objects that are not streams into object streams behind a cross-reference stream, where smaller or when the output is encrypted. PDF 1.5 and later.             |
| `SubsetFonts`     | Empties the glyphs no content shows from embedded TrueType and CFF fonts. Form field fonts stay whole.                                                                |

### Shrink images

`image_quality` re-encodes 8-bit images as JPEG; `image_resolution` downsamples images drawn above that many pixels per inch. An image that would not shrink keeps its bytes.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};

let mut input = FileSourceOptions::default();
input.file = "photos.pdf".into();
let document = Document::open(&Source::from_file(&input)?, None, &OpenOptions::default())?;

let mut options = SaveOptions::default();
options.image_quality = Some(70);
options.image_resolution = Some(150);
let report = document.save(
    &Sink::in_memory(&MemorySinkOptions::default())?,
    None,
    &options,
)?;
writeln!(io::stdout(), "saved {} bytes", report.length)?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("photos.pdf")));

const report = await document.save(await Sink.inMemory(), null, { imageQuality: 70, imageResolution: 150 });
console.log(`saved ${report.length} bytes`);
```
```python
import sys

from starlightpdf import Document, Sink, Source

with Document.open(Source.from_file("photos.pdf")) as document:
    report = document.save(Sink.in_memory(), image_quality=70, image_resolution=150)
    sys.stdout.write(f"saved {report.length} bytes\n")
```

### Convert to grayscale

`color_space` set to `Gray` turns every colour the pages draw grey, and those of annotations, bookmarks and forms. Resources no page draws are written as they are.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::rendering::ColorSpace;

let mut input = FileSourceOptions::default();
input.file = "photos.pdf".into();
let document = Document::open(&Source::from_file(&input)?, None, &OpenOptions::default())?;

let mut options = SaveOptions::default();
options.color_space = Some(ColorSpace::Gray);
let report = document.save(
    &Sink::in_memory(&MemorySinkOptions::default())?,
    None,
    &options,
)?;
writeln!(io::stdout(), "saved {} bytes", report.length)?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("photos.pdf")));

const report = await document.save(await Sink.inMemory(), null, { colorSpace: "Gray" });
console.log(`saved ${report.length} bytes`);
```
```python
import sys

from starlightpdf import Document, Sink, Source

with Document.open(Source.from_file("photos.pdf")) as document:
    report = document.save(Sink.in_memory(), color_space="Gray")
    sys.stdout.write(f"saved {report.length} bytes\n")
```

### Change encryption

A save keeps the source's encryption, key and passwords. Set `cipher` to `Unencrypted` to write the file decrypted, or to another cipher, with a password, to protect it; see [Encryption](/docs/features/encryption).

### Report progress or cancel

Pass a progress callback. It gets the work done and the total (0 while unknown); returning anything but true (in Python `True`, so `None` cancels too) cancels the save, which then fails `Cancelled`. See [Progress and cancellation](/docs/concepts/long-operations).

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::progress::Progress;

struct Report;

impl Progress for Report {
    fn update(&self, done: u64, total: u64) -> bool {
        drop(writeln!(io::stdout(), "{done} of {total}"));
        true // false cancels
    }
}

let mut input = FileSourceOptions::default();
input.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&input)?, None, &OpenOptions::default())?;
drop(document.save(
    &Sink::in_memory(&MemorySinkOptions::default())?,
    Some(&Report),
    &SaveOptions::default(),
)?);
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));

await document.save(await Sink.inMemory(), (done, total) => {
  console.log(`${done} of ${total}`);
  return true;
});
```
```python alone
import sys

from starlightpdf import Document, Sink, Source


def report(done: int, total: int) -> bool:
    """Write the progress."""
    sys.stdout.write(f"{done} of {total}\n")
    return True


with Document.open(Source.from_file("input.pdf")) as document:
    document.save(Sink.in_memory(), report)
```

### Save incrementally

`mode` `Incremental` writes the source's bytes unchanged, then appends the changed and new objects (ISO 32000-2:2020, 7.5.6), so signatures stay valid and a small change to a large file saves quickly. An object the changed document no longer reaches is marked free, but its bytes stay in the file. An unchanged document saves as its source's bytes; an encrypted one stays encrypted with its key.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, PageOptions, SaveMode, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};
use starlightpdf::page::RotateByOptions;

let mut input = FileSourceOptions::default();
input.file = "signed.pdf".into();
let document = Document::open(&Source::from_file(&input)?, None, &OpenOptions::default())?;
let mut by = RotateByOptions::default();
by.degrees = 90_i32;
document.page(&PageOptions::default())?.rotate_by(&by)?;

let mut options = SaveOptions::default();
options.mode = SaveMode::Incremental;
let report = document.save(
    &Sink::in_memory(&MemorySinkOptions::default())?,
    None,
    &options,
)?;
writeln!(io::stdout(), "saved {} bytes", report.length)?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("signed.pdf")));
const page = await document.page({ index: 0 });
await page.rotateBy({ degrees: 90 });

const report = await document.save(await Sink.inMemory(), null, { mode: "Incremental" });
console.log(`saved ${report.length} bytes`);
```
```python
import sys

from starlightpdf import Document, Sink, Source

with Document.open(Source.from_file("signed.pdf")) as document:
    document.page(index=0).rotate_by(degrees=90)
    report = document.save(Sink.in_memory(), mode="Incremental")
    sys.stdout.write(f"saved {report.length} bytes\n")
```

It fails `IncrementalRefused`, writing nothing, where the source's bytes cannot be kept: after `apply_redactions`, for a document made by `create`, `split` or `impose`, for a source rebuilt, or with a trailer salvaged, from damage, and with an option that rewrites the source's objects (any but `mode`, `break_signatures` and `allow_loss`).

### Save a signed document

A rewrite invalidates digital signatures, so it fails `SignaturesWouldBreak` for a signed document; save incrementally to keep them. Set `break_signatures` to rewrite anyway; the report names the signature fields it broke.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{MemorySinkOptions, Sink};

let mut input = FileSourceOptions::default();
input.file = "signed.pdf".into();
let document = Document::open(&Source::from_file(&input)?, None, &OpenOptions::default())?;

let mut options = SaveOptions::default();
options.break_signatures = true;
let report = document.save(
    &Sink::in_memory(&MemorySinkOptions::default())?,
    None,
    &options,
)?;
let broken = report.broken_signatures.join(", ");
writeln!(io::stdout(), "broke {broken}")?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("signed.pdf")));

const report = await document.save(await Sink.inMemory(), null, { breakSignatures: true });
console.log(`broke ${report.brokenSignatures.join(", ")}`);
```
```python
import sys

from starlightpdf import Document, Sink, Source

with Document.open(Source.from_file("signed.pdf")) as document:
    report = document.save(Sink.in_memory(), break_signatures=True)
    sys.stdout.write(f"broke {', '.join(report.broken_signatures)}\n")
```

## API reference

### `Document.save`

Writes the document to `sink`.

```rust
// starlightpdf::document
pub fn save(&self, sink: &Sink, progress: Option<&dyn Progress>, options: &SaveOptions) -> Result<SaveReport, PdfError>

pub struct SaveOptions {
    pub allow_loss: bool,
    pub break_signatures: bool,
    pub cipher: Option<Cipher>,
    pub color_space: Option<ColorSpace>,
    pub image_quality: Option<u8>,
    pub image_resolution: Option<u32>,
    pub mode: SaveMode,
    pub optimizations: Vec<Optimization>,
    pub owner_password: String,
    pub recipients: Vec<u8>,
    pub restrictions: Vec<Permission>,
    pub standards: Vec<Standard>,
    pub user_password: String,
    pub version: Option<Version>,
}
```
```ts
save(sink: Sink, progress?: Progress | null, options?: SaveOptions): Promise<SaveReport>

interface SaveOptions {
  readonly allowLoss?: boolean;
  readonly breakSignatures?: boolean;
  readonly cipher?: Cipher;
  readonly colorSpace?: ColorSpace;
  readonly imageQuality?: number;
  readonly imageResolution?: number;
  readonly mode?: SaveMode;
  readonly optimizations?: readonly Optimization[];
  readonly ownerPassword?: string;
  readonly recipients?: Uint8Array;
  readonly restrictions?: readonly Permission[];
  readonly standards?: readonly Standard[];
  readonly userPassword?: string;
  readonly version?: readonly [number, number];
}
```
```python
def save(
    self,
    sink: Sink,
    progress: Callable[[int, int], bool] | None = None,
    *,
    allow_loss: bool = False,
    break_signatures: bool = False,
    cipher: Cipher | None = None,
    color_space: ColorSpace | None = None,
    image_quality: int | None = None,
    image_resolution: int | None = None,
    mode: SaveMode = "Rewrite",
    optimizations: list[Optimization] = [],
    owner_password: str = "",
    recipients: bytes = b"",
    restrictions: list[Permission] = [],
    standards: list[Standard] = [],
    user_password: str = "",
    version: tuple[int, int] | None = None,
) -> SaveReport: ...
```

In Python, `Cipher`, `ColorSpace`, `SaveMode`, `Optimization`, `Permission` and `Standard` are string `Literal` types, not importable names.

| Option             | Type                                                         | Default   | Description                                                                                    |
| ------------------ | ------------------------------------------------------------ | --------- | ---------------------------------------------------------------------------------------------- |
| `progress`         | callback or none                                             | none      | Called with work done and total; anything but true cancels.                                    |
| `mode`             | [`SaveMode`](/docs/reference/types#savemode)                 | `Rewrite` | How to write. `InPlace` is not implemented.                                                    |
| `optimizations`    | list of [`Optimization`](/docs/reference/types#optimization) | empty     | Whole-file work; see above. `Linearize` is not implemented.                                    |
| `color_space`      | [`ColorSpace`](/docs/reference/types#colorspace) or none     | none      | Convert the colours pages draw. Only `Gray` works.                                             |
| `image_quality`    | integer 1 to 100 or none                                     | none      | Re-encode 8-bit grey and colour images as JPEG at this quality.                                |
| `image_resolution` | integer from 1 or none                                       | none      | Downsample each image drawn above this many pixels per inch, its masks with it.                |
| `cipher`           | [`Cipher`](/docs/reference/types#cipher) or none             | none      | None keeps the source's encryption; `Unencrypted` removes it. Others encrypt, with a password. |
| `break_signatures` | bool                                                         | `false`   | Allow the save to invalidate signatures.                                                       |
| `owner_password`   | string                                                       | empty     | Opens the file without `restrictions`; empty: `user_password` does.                            |
| `user_password`    | string                                                       | empty     | Opens the file; empty: it opens without a password.                                            |
| `recipients`       | bytes                                                        | empty     | Certificates to encrypt for. Not implemented.                                                  |
| `restrictions`     | list of [`Permission`](/docs/reference/types#permission)     | empty     | What the user password denies.                                                                 |
| `standards`        | list of [`Standard`](/docs/reference/types#standard)         | empty     | Standards to conform to. Not implemented.                                                      |
| `version`          | [`Version`](/docs/reference/types#version) or none           | none      | The PDF version to write. Not implemented.                                                     |
| `allow_loss`       | bool                                                         | `false`   | Let `standards` or `version` drop what they forbid. Not implemented.                           |

Returns a [`SaveReport`](/docs/reference/types#savereport): `length`, the bytes written, and `broken_signatures`, the fully qualified names of the signature fields the save invalidated.

Fails with:

| Code                   | When                                                                                                                                                                       |
| ---------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `InvalidArgument`      | The document has no pages, `image_quality` is outside 1 to 100, `image_resolution` is 0, or the [protection](/docs/features/encryption#protect-with-passwords) is invalid. |
| `NotImplemented`       | An option or value marked not implemented above is set.                                                                                                                    |
| `IncrementalRefused`   | `mode` is `Incremental` and the source's bytes cannot be kept (see above), or `InPlace` after redactions.                                                                  |
| `SignaturesWouldBreak` | A rewrite of a signed document, with `break_signatures` false.                                                                                                             |
| `CapabilityMissing`    | `color_space`, `image_quality`, `image_resolution` or `SubsetFonts` in a build without rendering.                                                                          |
| `Cancelled`            | The progress callback returned false.                                                                                                                                      |
| `Busy`                 | The sink is in use by another operation.                                                                                                                                   |
| `Io`                   | The sink failed to write.                                                                                                                                                  |
| `DocumentClosed`       | The document was closed.                                                                                                                                                   |

Reading the source can also fail as [Open](/docs/features/open) lists, since a save reads every object it writes.

## Limits

- `InPlace` mode fails `NotImplemented`, or `IncrementalRefused` after redactions.
- An incremental save leaves what the changes removed in the source's bytes.
- No certificate encryption: `recipients` fails `NotImplemented`.
- No conversion to RGB or CMYK, no `Linearize`, no `standards` (PDF/A and others) and no `version` change.
- Grayscale conversion turns each colour grey before blending, where a grey render blends in colour, so separable blend modes other than Normal can differ.
- AES-encrypted output is not byte-for-byte reproducible (random initialization vectors, keys and salts); RC4 output is.
