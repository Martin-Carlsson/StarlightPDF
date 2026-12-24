# Encryption

Open password-protected PDFs, see how they are protected, and save them protected or decrypted. The examples read the password from the environment variable `PDF_PASSWORD`.

```rust
use std::env;
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::security::Permission;

let mut file = FileSourceOptions::default();
file.file = "encrypted.pdf".into();
let mut options = OpenOptions::default();
options.password = env::var("PDF_PASSWORD")?;
let document = Document::open(&Source::from_file(&file)?, None, &options)?;

let encryption = document.encryption()?;
let restrictions = encryption.restrictions.iter();
let denied: Vec<_> = restrictions.copied().map(Permission::name).collect();
let cipher = encryption.cipher.name();
writeln!(io::stdout(), "{cipher} denies {}", denied.join(", "))?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

const password = process.env["PDF_PASSWORD"];
if (password === undefined) throw new Error("PDF_PASSWORD is not set");
const source = await Source.fromBytes(await readFile("encrypted.pdf"));
await using document = await Document.open(source, null, { password });

const encryption = await document.encryption();
console.log(`${encryption.cipher} denies ${encryption.restrictions.join(", ")}`);
```
```python
import os
import sys

from starlightpdf import Document, Source

password = os.environ["PDF_PASSWORD"]
with Document.open(Source.from_file("encrypted.pdf"), password=password) as document:
    encryption = document.encryption
    denied = ", ".join(encryption.restrictions)
    sys.stdout.write(f"{encryption.cipher} denies {denied}\n")
```

The standard security handler is supported, with RC4 (40 to 128 bits), AES-128 and AES-256.

## Usage

### Open with a password

Pass the user or the owner password as `password`. A file whose user password is empty opens without one. A wrong or missing password fails `InvalidPassword`.

### Check whether a file is encrypted

`cipher` is `Unencrypted` for a plain file.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::security::Cipher;

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let encrypted = document.encryption()?.cipher != Cipher::Unencrypted;
writeln!(io::stdout(), "encrypted: {encrypted}")?;
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
console.log(`encrypted: ${(await document.encryption()).cipher !== "Unencrypted"}`);
```
```python
import sys

from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as document:
    encrypted = document.encryption.cipher != "Unencrypted"
    sys.stdout.write(f"encrypted: {encrypted}\n")
```

### Protect with passwords

Save with `cipher` and `user_password`, `owner_password` or both.

```rust
use std::env;

use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{FileSinkOptions, Sink};
use starlightpdf::security::Cipher;

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;

let mut output = FileSinkOptions::default();
output.file = "output.pdf".into();
let mut options = SaveOptions::default();
options.cipher = Some(Cipher::Aes256);
options.user_password = env::var("PDF_PASSWORD")?;
drop(document.save(&Sink::from_file(&output)?, None, &options)?);
```
```ts
import { readFile, writeFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

const userPassword = process.env["PDF_PASSWORD"];
if (userPassword === undefined) throw new Error("PDF_PASSWORD is not set");
await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));

const sink = await Sink.inMemory();
await document.save(sink, null, { cipher: "Aes256", userPassword });
await writeFile("output.pdf", await sink.takeBytes());
```
```python
import os

from starlightpdf import Document, Sink, Source

password = os.environ["PDF_PASSWORD"]
with Document.open(Source.from_file("input.pdf")) as document:
    document.save(Sink.from_file("output.pdf"), cipher="Aes256", user_password=password)
```

`restrictions` deny permissions to whoever opens the file without the owner password. Denying `Print` also denies `PrintHighQuality`, and denying `FillForms` also denies `Annotate`.

- Only `user_password`: it is the owner password too.
- Only `owner_password`: the file opens without a password, restricted.

| `cipher` | Writes (ISO 32000-2:2020, 7.6) | PDF version, at least | Password characters             |
| -------- | ------------------------------ | --------------------- | ------------------------------- |
| `Aes256` | `V` 5, `R` 6                   | 2.0                   | What SASLprep (RFC 4013) allows |
| `Aes128` | `V` 4, `R` 4                   | 1.6                   | PDFDocEncoding                  |
| `Rc4`    | `V` 2, `R` 3, 128-bit          | 1.4                   | PDFDocEncoding                  |

Other password characters, a password or restriction without one of these ciphers, and one of them without a password fail `InvalidArgument`; nothing is written.

### Remove encryption

Save with `cipher` set to `Unencrypted`. The result opens without a password.

```rust
use std::env;

use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{FileSinkOptions, Sink};
use starlightpdf::security::Cipher;

let mut file = FileSourceOptions::default();
file.file = "encrypted.pdf".into();
let mut open = OpenOptions::default();
open.password = env::var("PDF_PASSWORD")?;
let document = Document::open(&Source::from_file(&file)?, None, &open)?;

let mut output = FileSinkOptions::default();
output.file = "output.pdf".into();
let mut options = SaveOptions::default();
options.cipher = Some(Cipher::Unencrypted);
drop(document.save(&Sink::from_file(&output)?, None, &options)?);
```
```ts
import { readFile, writeFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

const password = process.env["PDF_PASSWORD"];
if (password === undefined) throw new Error("PDF_PASSWORD is not set");
const source = await Source.fromBytes(await readFile("encrypted.pdf"));
await using document = await Document.open(source, null, { password });

const sink = await Sink.inMemory();
await document.save(sink, null, { cipher: "Unencrypted" });
await writeFile("output.pdf", await sink.takeBytes());
```
```python
import os

from starlightpdf import Document, Sink, Source

password = os.environ["PDF_PASSWORD"]
with Document.open(Source.from_file("encrypted.pdf"), password=password) as document:
    document.save(Sink.from_file("output.pdf"), cipher="Unencrypted")
```

### Keep encryption

A save without `cipher` keeps the source's encryption, key and passwords. AES-encrypted output is not byte-for-byte reproducible, since each save draws new initialization vectors; RC4 output is.

## API reference

### `Document.encryption`

How the document is protected.

```rust
pub fn encryption(&self) -> Result<Encryption, PdfError>
```
```ts
encryption(): Promise<Encryption>
```
```python
@property
def encryption(self) -> Encryption: ...
```

Returns an [`Encryption`](/docs/reference/types#encryption):

| Field          | Type                                                     | Description                                                                                                        |
| -------------- | -------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| `cipher`       | [`Cipher`](/docs/reference/types#cipher)                 | `Aes128`, `Aes256`, `Rc4` or `Unencrypted`.                                                                        |
| `restrictions` | list of [`Permission`](/docs/reference/types#permission) | What the file's permissions deny the user.                                                                         |
| `certificate`  | bool                                                     | Certificate-based rather than password-based. Always false today, as certificate-encrypted files cannot be opened. |

Fails `DocumentClosed` after close.

`restrictions` are reported, not enforced: StarlightPDF lets you do anything once the file is open. Respecting them is up to you.

Opening options are on [Open](/docs/features/open); saving options on [Save](/docs/features/save).

## Limits

- Certificate-encrypted files cannot be opened or written: opening fails `Unsupported`, saving with `recipients` `NotImplemented`.
- Removing hidden data (`sanitize`) is not implemented.
