# Metadata

Read and change the document information dictionary: title, author, subject, keywords, creator, producer and dates.

```rust
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let info = document.info_dictionary()?;
println!("{} by {}, created {}", info.title, info.author, info.created);
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
const info = await document.infoDictionary();
console.log(`${info.title} by ${info.author}, created ${info.created}`);
```
```python
from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as document:
    info = document.info_dictionary
    print(f"{info.title} by {info.author}, created {info.created}")
```

Every entry is a string; an absent entry is empty. Text comes decoded, whatever encoding the file used.

## Usage

### Set entries

Only the entries you pass change. Save to keep the change.

```rust
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::metadata::SetInfoDictionaryOptions;

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

let mut options = SetInfoDictionaryOptions::default();
options.title = Some("Annual report".into());
options.modified = Some("2026-12-22T09:30:00+01:00".into());
document.set_info_dictionary(&options)?;
let info = document.info_dictionary()?;
println!("{}, modified {}", info.title, info.modified);
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
await document.setInfoDictionary({ title: "Annual report", modified: "2026-12-22T09:30:00+01:00" });
const info = await document.infoDictionary();
console.log(`${info.title}, modified ${info.modified}`);
```
```python
from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as document:
    document.set_info_dictionary(title="Annual report", modified="2026-12-22T09:30:00+01:00")
    info = document.info_dictionary
    print(f"{info.title}, modified {info.modified}")
```

### Remove an entry

Set it to the empty string.

```rust
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::metadata::SetInfoDictionaryOptions;

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

let mut options = SetInfoDictionaryOptions::default();
options.keywords = Some(String::new());
document.set_info_dictionary(&options)?;
println!("keywords: {:?}", document.info_dictionary()?.keywords);
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
await document.setInfoDictionary({ keywords: "" });
console.log(`keywords: ${JSON.stringify((await document.infoDictionary()).keywords)}`);
```
```python
from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as document:
    document.set_info_dictionary(keywords="")
    print(f"keywords: {document.info_dictionary.keywords!r}")
```

When the last entry goes, the dictionary goes too.

### Dates

`created` and `modified` are ISO 8601 text, such as `2026-12-22T09:30:00Z`.

- **Reading**, a PDF date becomes `YYYY-MM-DDTHH:MM:SS`, then `Z`, `±HH:MM` or nothing when the file gives no time zone. Fields the file leaves out take their defaults (January, the 1st, midnight). A value that is not a valid date reads as empty.
- **Writing**, give exactly `YYYY-MM-DDTHH:MM:SS`, optionally followed by `Z` or `±HH:MM`. Anything else fails `InvalidArgument`.

## API reference

### `Document.info_dictionary`

The document information dictionary.

```rust
pub fn info_dictionary(&self) -> Result<InfoDictionary, PdfError>
```
```ts
infoDictionary(): Promise<InfoDictionary>
```
```python
@property
def info_dictionary(self) -> InfoDictionary: ...
```

Returns an [`InfoDictionary`](/docs/reference/types#infodictionary) with the string fields `author`, `created`, `creator`, `keywords`, `modified`, `producer`, `subject` and `title`. Fails `DocumentClosed` after close, and as reading does (`Malformed`, `Io`, …).

### `Document.set_info_dictionary`

Sets the given entries.

```rust
// starlightpdf::document; SetInfoDictionaryOptions in starlightpdf::metadata
pub fn set_info_dictionary(&self, options: &SetInfoDictionaryOptions) -> Result<(), PdfError>

pub struct SetInfoDictionaryOptions {
    pub author: Option<String>,
    pub created: Option<String>,
    pub creator: Option<String>,
    pub keywords: Option<String>,
    pub modified: Option<String>,
    pub producer: Option<String>,
    pub subject: Option<String>,
    pub title: Option<String>,
}
```
```ts
setInfoDictionary(options: { readonly [K in keyof InfoDictionary]?: string }): Promise<void>
```
```python
def set_info_dictionary(
    self,
    *,
    author: str | None = None,
    created: str | None = None,
    creator: str | None = None,
    keywords: str | None = None,
    modified: str | None = None,
    producer: str | None = None,
    subject: str | None = None,
    title: str | None = None,
) -> None: ...
```

| Option     | Type           | Default | Description                                |
| ---------- | -------------- | ------- | ------------------------------------------ |
| `title`    | string or none | none    | The title.                                 |
| `author`   | string or none | none    | The author.                                |
| `subject`  | string or none | none    | The subject.                               |
| `keywords` | string or none | none    | Keywords.                                  |
| `creator`  | string or none | none    | The application that created the original. |
| `producer` | string or none | none    | The application that wrote the PDF.        |
| `created`  | date or none   | none    | The creation date, ISO 8601.               |
| `modified` | date or none   | none    | The last modification date, ISO 8601.      |

None leaves an entry unchanged; empty removes it. Fails `InvalidArgument` for a date not in the format above, and `DocumentClosed` after close.

## Limits

- XMP metadata cannot be read or written yet (`xmp`, `set_xmp` fail `NotImplemented`), and `set_info_dictionary` does not update it.
- The document language (`language`, `set_language`) is not implemented.
- `Producer` and `ModDate` are not updated on save; set them yourself.
