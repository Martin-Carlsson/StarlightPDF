# Signatures

List a document's signatures, read who signed and why, verify them, and sign.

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

## Usage

### Sign

`Document.prepare_signature` saves to a file with room for a signature. You sign `PendingSignature.to_sign` with the signer's key, on a smart card, an HSM, a remote service or with your own library, and `PendingSignature.finalize` writes your signature in. Here OpenSSL signs with a key file.

```rust no_run
use std::fs;
use std::process::Command;

use starlightpdf::document::{Document, OpenOptions};
use starlightpdf::input::{FileSourceOptions, Source};
use starlightpdf::output::{FileSinkOptions, Sink};
use starlightpdf::signatures::{FinalizeSignatureOptions, PrepareSignatureOptions};

let mut input = FileSourceOptions::default();
input.file = "input.pdf".into();
let document = Document::open(&Source::from_file(&input)?, None, &OpenOptions::default())?;
let mut output = FileSinkOptions::default();
output.file = "signed.pdf".into();
let mut options = PrepareSignatureOptions::default();
options.certificates = fs::read("chain.der")?;
options.reason = "Approved".into();
let pending = document.prepare_signature(&Sink::from_file(&output)?, None, &options)?;

fs::write("to-sign.der", pending.to_sign()?)?;
let mut signed = FinalizeSignatureOptions::default();
signed.signature = Command::new("openssl")
    .args(["dgst", "-sha256", "-sign", "key.pem", "to-sign.der"])
    .output()?
    .stdout;
pending.finalize(&signed)?;
```
```python no_run
import subprocess
from pathlib import Path

from starlightpdf import Document, Sink, Source

with Document.open(Source.from_file("input.pdf")) as document:
    pending = document.prepare_signature(
        Sink.from_file("signed.pdf"),
        certificates=Path("chain.der").read_bytes(),
        reason="Approved",
    )
signed = subprocess.run(
    ["openssl", "dgst", "-sha256", "-sign", "key.pem"],
    input=pending.to_sign(),
    capture_output=True,
    check=True,
)
pending.finalize(signature=signed.stdout)
```

Sign with the signer certificate's key and `digest`: RSA with PKCS #1 v1.5 padding, or ECDSA on P-256 or P-384 as a DER `Ecdsa-Sig-Value`. A prepared file that is never finalized opens, with a signature that is not intact. JavaScript has no file sink, so `prepareSignature` fails `NotSeekable`.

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

### `Document.prepare_signature`

Saves incrementally to a file with room for a signature, for you to sign.

```rust
// starlightpdf::document
pub fn prepare_signature(&self, sink: &Sink, progress: Option<&dyn Progress>, options: &PrepareSignatureOptions) -> Result<PendingSignature, PdfError>

// starlightpdf::signatures
pub struct PrepareSignatureOptions {
    pub certificates: Vec<u8>,
    pub contact: String,
    pub digest: Digest,
    pub field: String,
    pub kind: SignatureKind,
    pub location: String,
    pub reason: String,
}
```
```ts
prepareSignature(sink: Sink, progress?: Progress | null, options?: PrepareSignatureOptions): Promise<PendingSignature>

interface PrepareSignatureOptions {
  readonly certificates?: Uint8Array;
  readonly contact?: string;
  readonly digest?: Digest;
  readonly field?: string;
  readonly kind?: SignatureKind;
  readonly location?: string;
  readonly reason?: string;
}
```
```python
def prepare_signature(
    self,
    sink: Sink,
    progress: Callable[[int, int], bool] | None = None,
    *,
    certificates: bytes = b"",
    contact: str = "",
    digest: Digest = "Sha256",
    field: str = "",
    kind: SignatureKind = "Approval",
    location: str = "",
    reason: str = "",
) -> PendingSignature: ...
```

In Python, `Digest` and `SignatureKind` are string `Literal` types, not importable names.

| Option         | Type                                                   | Default    | Description                                                                          |
| -------------- | ------------------------------------------------------ | ---------- | ------------------------------------------------------------------------------------ |
| `progress`     | callback or none                                       | none       | Called with work done and total; anything but true cancels.                          |
| `certificates` | bytes                                                  | empty      | The signer's certificate chain, signer first.                                        |
| `digest`       | [`Digest`](/docs/reference/types#digest)               | `Sha256`   | The digest algorithm.                                                                |
| `field`        | string                                                 | empty      | The fully qualified name of an unsigned signature field; empty: a new invisible one. |
| `kind`         | [`SignatureKind`](/docs/reference/types#signaturekind) | `Approval` | A certification writes a `DocMDP` (ISO 32000-2:2020, 12.8.2.2).                      |
| `reason`       | string                                                 | empty      | Why it was signed.                                                                   |
| `location`     | string                                                 | empty      | Where it was signed.                                                                 |
| `contact`      | string                                                 | empty      | The signer's contact information.                                                    |

Writes the document's changes and a signature dictionary of `SubFilter` `ETSI.CAdES.detached` whose `ByteRange` leaves out only `Contents`, with room for `certificates` and 16384 bytes for the signature and timestamp (ISO 32000-2:2020, 12.8.1). Returns a `PendingSignature`. A failure leaves the file as it was. Fails with:

| Code                 | When                                                                                                                                                  |
| -------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------- |
| `NotSeekable`        | The sink is no file, before any option is checked; always in JavaScript.                                                                              |
| `NotImplemented`     | `kind` is `DocumentTimestamp`.                                                                                                                        |
| `InvalidArgument`    | `digest` is `Sha1`, `certificates` is empty or not DER certificates, `field` is no unsigned signature field, or a certification of a signed document. |
| `Unsupported`        | The signer's key is not RSA or ECDSA on P-256 or P-384.                                                                                               |
| `IncrementalRefused` | An incremental [save](/docs/features/save) would be refused.                                                                                          |
| `CapabilityMissing`  | A build without [signing](/docs/installation#rendering).                                                                                              |

Otherwise it fails as `Document.save` does.

### `PendingSignature.to_sign`

The bytes to sign: the DER signed attributes, content type, message digest and signing certificate (RFC 5652, 5.4; RFC 5035, 3).

```rust
pub fn to_sign(&self) -> Result<Vec<u8>, PdfError>
```
```ts
toSign(): Promise<Uint8Array>
```
```python
def to_sign(self) -> bytes: ...
```

### `PendingSignature.finalize`

Writes into `Contents` a CMS `SignedData` of the certificates, `signature` and `timestamp` (RFC 5652, 5; RFC 3161, Appendix A).

```rust
// starlightpdf::signatures
pub fn finalize(&self, options: &FinalizeSignatureOptions) -> Result<(), PdfError>

pub struct FinalizeSignatureOptions {
    pub private_key: Vec<u8>,
    pub signature: Vec<u8>,
    pub timestamp: Vec<u8>,
}
```
```ts
finalize(options: FinalizeSignatureOptions): Promise<void>

interface FinalizeSignatureOptions {
  readonly privateKey?: Uint8Array;
  readonly signature?: Uint8Array;
  readonly timestamp?: Uint8Array;
}
```
```python
def finalize(
    self,
    *,
    private_key: bytes = b"",
    signature: bytes = b"",
    timestamp: bytes = b"",
) -> None: ...
```

| Option        | Type  | Default | Description                                             |
| ------------- | ----- | ------- | ------------------------------------------------------- |
| `signature`   | bytes | empty   | Your signature over `to_sign`.                          |
| `timestamp`   | bytes | empty   | An RFC 3161 token over the signature, stored unchecked. |
| `private_key` | bytes | empty   | The signer's key, PKCS #8. Not implemented.             |

Fails `InvalidArgument` when called again, with neither `signature` nor `private_key`, when the signature and timestamp exceed the room, or when the file is no longer the prepared one; `NotImplemented` for `private_key` without `signature`; `CapabilityMissing` in a build without signing. A failure leaves the file as it was.

## Limits

- Revocation is not checked: `crls` and `ocsp` are ignored. Timestamps are not read (`timestamp_time` is empty), and name constraints and certificate policies are not enforced.
- Signatures are invisible. Signing with `private_key`, document timestamps and long-term validation data fail `NotImplemented`: see [Not yet implemented](/docs/reference/unimplemented#security-and-signatures).
