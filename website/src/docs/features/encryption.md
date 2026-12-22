# Encryption

Open password-protected PDFs, see how they are protected, and save them decrypted.

```rust
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};

let mut file = FileSourceOptions::default();
file.file = "encrypted.pdf".into();
let mut options = OpenOptions::default();
options.password = "user".into();
let document = Document::open(&Source::from_file(&file)?, None, &options)?;

let encryption = document.encryption()?;
println!("{} denies {:?}", encryption.cipher.name(), encryption.restrictions);
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

const source = await Source.fromBytes(await readFile("encrypted.pdf"));
await using document = await Document.open(source, null, { password: "user" });

const encryption = await document.encryption();
console.log(`${encryption.cipher} denies ${encryption.restrictions.join(", ")}`);
```
```python
from starlightpdf import Document, Source

with Document.open(Source.from_file("encrypted.pdf"), password="user") as document:
    encryption = document.encryption
    print(f"{encryption.cipher} denies {', '.join(encryption.restrictions)}")
```

The standard security handler is supported, with RC4 (40 to 128 bits), AES-128 and AES-256.

## Usage

### Open with a password

Pass the user or the owner password as `password`. A file whose user password is empty opens without one. A wrong or missing password fails `InvalidPassword`.

### Check whether a file is encrypted

`cipher` is `Unencrypted` for a plain file.

```rust
use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::security::Cipher;

let mut file = FileSourceOptions::default();
file.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
println!("encrypted: {}", document.encryption()?.cipher != Cipher::Unencrypted);
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
console.log(`encrypted: ${(await document.encryption()).cipher !== "Unencrypted"}`);
```
```python
from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as document:
    print(f"encrypted: {document.encryption.cipher != 'Unencrypted'}")
```

### Remove encryption

Save with `cipher` set to `Unencrypted`. The result opens without a password.

```rust
use starlightpdf::document::{Document, OpenOptions, SaveOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{FileSinkOptions, Sink};
use starlightpdf::security::Cipher;

let mut file = FileSourceOptions::default();
file.file = "encrypted.pdf".into();
let mut open = OpenOptions::default();
open.password = "user".into();
let document = Document::open(&Source::from_file(&file)?, None, &open)?;

let mut output = FileSinkOptions::default();
output.file = "output.pdf".into();
let mut options = SaveOptions::default();
options.cipher = Some(Cipher::Unencrypted);
document.save(&Sink::from_file(&output)?, None, &options)?;
```
```ts
import { readFile, writeFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

const source = await Source.fromBytes(await readFile("encrypted.pdf"));
await using document = await Document.open(source, null, { password: "user" });

const sink = await Sink.inMemory();
await document.save(sink, null, { cipher: "Unencrypted" });
await writeFile("output.pdf", await sink.takeBytes());
```
```python
from starlightpdf import Document, Sink, Source

with Document.open(Source.from_file("encrypted.pdf"), password="user") as document:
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

Opening options are on [Open](/docs/features/open); the `cipher` save option on [Save](/docs/features/save).

## Limits

- Encrypting is not implemented: a save `cipher` other than `Unencrypted`, `owner_password`, `user_password`, `recipients` and `restrictions` fail `NotImplemented`. You cannot add or change passwords.
- Certificate-encrypted files cannot be opened: they fail `Unsupported`.
- Removing hidden data (`sanitize`) is not implemented.
