# Library information

Read the library's version, which capabilities this build has, and a file's PDF version without opening it.

```rust
use std::io::{self, Write as _};

use starlightpdf::{Capability, capabilities, header_version, library_version};

writeln!(io::stdout(), "{}", library_version())?;
let rendering = capabilities().contains(&Capability::Rendering);
writeln!(io::stdout(), "{rendering}")?;
let version = header_version(b"%PDF-1.7\n")?;
writeln!(io::stdout(), "{}.{}", version.major, version.minor)?;
```
```ts
import { capabilities, headerVersion, libraryVersion } from "starlightpdf";

console.log(await libraryVersion());
console.log((await capabilities()).includes("Rendering"));
const [major, minor] = await headerVersion(new TextEncoder().encode("%PDF-1.7\n"));
console.log(`${major}.${minor}`);
```
```python
import sys

from starlightpdf import capabilities, header_version, library_version

sys.stdout.write(f"{library_version()}\n")
sys.stdout.write(f"{'Rendering' in capabilities()}\n")
major, minor = header_version(b"%PDF-1.7\n")
sys.stdout.write(f"{major}.{minor}\n")
```

## Usage

### Check for rendering

Rendering, and conversion, which needs it, are capabilities a build can leave out: the Rust crate without its `rendering` or `conversion` feature, or the npm entry point `starlightpdf/without-rendering`, which has neither. Check before you render; a call that needs it fails `CapabilityMissing`. See [Installation](/docs/installation#rendering).

```ts alone
import { capabilities } from "starlightpdf/without-rendering";

console.log(await capabilities()); // []
```

### Sniff a file

`header_version` reads only the header, so you can check a file before opening it. It does not validate the rest of the file. The version a document declares can differ: see `Document.version` in [Documents](/docs/concepts/documents).

## API reference

### `library_version`

The library's version. Every language reports the same number.

```rust
// starlightpdf
pub const fn library_version() -> &'static str
```
```ts
function libraryVersion(): Promise<string>;
```
```python
def library_version() -> str: ...
```

Never fails.

### `capabilities`

The capabilities this build includes. Today the list holds `Conversion`, `Rendering` and `Signing`, any of them or none; `Conversion` comes only with `Rendering`.

```rust
// starlightpdf
pub fn capabilities() -> Vec<Capability>
```
```ts
function capabilities(): Promise<Capability[]>;
```
```python
def capabilities() -> list[Capability]: ...
```

Never fails.

### `header_version`

The version in the header of `bytes` (ISO 32000-2:2020, 7.5.2). Only the first 9 bytes are read.

```rust
// starlightpdf
pub fn header_version(bytes: &[u8]) -> Result<Version, PdfError>
```
```ts
function headerVersion(bytes: Uint8Array): Promise<[number, number]>;
```
```python
def header_version(data: bytes) -> tuple[int, int]: ...
```

Returns a `Version`. Fails with `InvalidHeader` unless `bytes` begins `%PDF-1.n` or `%PDF-2.n`, n a digit, then CR or LF; bytes before `%PDF` fail too.

### `Capability`

A part of the library a build can leave out.

| Variant      | Meaning                           | Status                            |
| ------------ | --------------------------------- | --------------------------------- |
| `Conversion` | Conversion in and out             | Reported with conversion built in |
| `Ocr`        | Text recognition                  | Never reported yet                |
| `Printing`   | Sending to a printer              | Never reported yet                |
| `Rendering`  | Rasterizing and vector export     | Reported with rendering built in  |
| `Signing`    | Creating and verifying signatures | Reported with signing built in    |

Rust: `starlightpdf::Capability`, with `name()` and `FromStr`. JavaScript and Python: the variant's name as a string.

### `Version`

A PDF version.

| Field   | Type | Description   |
| ------- | ---- | ------------- |
| `major` | `u8` | Major version |
| `minor` | `u8` | Minor version |

Rust: `starlightpdf::Version { major, minor }`. JavaScript: `[major, minor]`. Python: `(major, minor)`.

## Limits

- `capabilities` reports only `Conversion`, `Rendering` and `Signing`; the other capabilities do not exist in any build yet. `Signing` covers verifying, and signing with a signature the caller makes.
