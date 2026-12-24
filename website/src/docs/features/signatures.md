# Signatures

List a document's signatures, read who signed and why, and verify them.

```rust
use std::io::{self, Write as _};

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::signatures::VerifyOptions;

let mut file = FileSourceOptions::default();
file.file = "signed.pdf".into();
let document = Document::open(&Source::from_file(&file)?, None, &OpenOptions::default())?;
let signatures = document.signatures()?;
while let Some(signature) = signatures.next()? {
    let field = signature.info()?.field;
    let check = signature.verify(&VerifyOptions::default())?;
    let (intact, changes) = (check.intact, check.changes.name());
    writeln!(io::stdout(), "{field}: intact {intact}, {changes}")?;
}
```
```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("signed.pdf")));
for await (const signature of document.signatures()) {
  const { field } = await signature.info();
  const { intact, changes } = await signature.verify();
  console.log(`${field}: intact ${intact}, ${changes}`);
}
```
```python
import sys

from starlightpdf import Document, Source

with Document.open(Source.from_file("signed.pdf")) as document:
    for signature in document.signatures:
        field, check = signature.info.field, signature.verify()
        sys.stdout.write(f"{field}: intact {check.intact}, {check.changes}\n")
```

Without `roots`, `trusted` is false. Certificates, revocation lists and OCSP responses are DER encodings, concatenated.

## API reference

### `Document.signatures`

The signed signature fields, in field tree order, as listed now (ISO 32000-2:2020, 12.7.5.5).

```rust
pub fn signatures(&self) -> Result<Signatures, PdfError>
```
```ts
signatures(): AsyncIterable<Signature>
```
```python
@property
def signatures(self) -> Signatures: ...
```

Returns a [cursor](/docs/concepts/api-model) of `Signature` handles. A `Signature` fails `StaleHandle` once its field is no longer signed.

### `Signature.info`

The signature's field, signer and properties.

```rust
pub fn info(&self) -> Result<SignatureInfo, PdfError>
```
```ts
info(): Promise<SignatureInfo>
```
```python
@property
def info(self) -> SignatureInfo: ...
```

Returns a [`SignatureInfo`](/docs/reference/types#signatureinfo). Fails `Unsupported` for a digest algorithm `Digest` does not name.

### `Signature.verify`

Checks the signed bytes, the certificate chain and what changed after signing.

```rust
// starlightpdf::signatures
pub fn verify(&self, options: &VerifyOptions) -> Result<Verification, PdfError>

pub struct VerifyOptions {
    pub crls: Vec<u8>,
    pub ocsp: Vec<u8>,
    pub roots: Vec<u8>,
    pub time: String,
}
```
```ts
verify(options?: VerifyOptions): Promise<Verification>

interface VerifyOptions {
  readonly crls?: Uint8Array;
  readonly ocsp?: Uint8Array;
  readonly roots?: Uint8Array;
  readonly time?: string;
}
```
```python
def verify(
    self,
    *,
    crls: bytes = b"",
    ocsp: bytes = b"",
    roots: bytes = b"",
    time: str = "",
) -> Verification: ...
```

| Option  | Type   | Default | Description                                   |
| ------- | ------ | ------- | --------------------------------------------- |
| `crls`  | bytes  | empty   | Revocation lists beyond the file's; ignored.  |
| `ocsp`  | bytes  | empty   | OCSP responses beyond the file's; ignored.    |
| `roots` | bytes  | empty   | Trusted root certificates.                    |
| `time`  | string | empty   | The validation date, ISO 8601; empty for now. |

Returns a [`Verification`](/docs/reference/types#verification):

- `intact`: `ByteRange` starts at 0 and leaves out exactly `Contents`, the digest of those bytes matches the signed one, and the signature verifies under the signer's key (ISO 32000-2:2020, 12.8.1; RFC 5652, 5.4 and 5.6).
- `trusted`: a path from the signer through the file's certificates to one of `roots` validates at `time` (RFC 5280, 6.1).
- `changes`: `Unchanged` when the signed bytes run to the end of the file; else `Disallowed` when the `DocMDP` permissions forbid a change made, `Allowed` otherwise (ISO 32000-2:2020, 12.8.2.2).
- `revocation`: always `Unknown`.

`Contents` that holds no CMS gives `intact` and `trusted` false. Verifies RSA (PKCS #1 v1.5 and PSS) and ECDSA on P-256 and P-384, each with SHA-1, SHA-256, SHA-384 or SHA-512. Fails `Unsupported` for another algorithm, key or curve, or a `SubFilter` other than `adbe.pkcs7.detached` and `ETSI.CAdES.detached`; `InvalidArgument` for a `time` not ISO 8601; `CapabilityMissing` in a build without [signing](/docs/installation#rendering).

## Limits

- Revocation is not checked: `crls` and `ocsp` are ignored. Timestamps are not read (`timestamp_time` is empty), and name constraints and certificate policies are not enforced.
- Signing and long-term validation data fail `NotImplemented`: see [Not yet implemented](/docs/reference/unimplemented#security-and-signatures).
