# Error codes

Every `PdfError` carries one of these codes. Numbers are fixed forever and never reused; 0 is never an error.

```rust
use std::io::{self, Write as _};

use starlightpdf::ErrorCode;
use starlightpdf::document::{CreateOptions, Document, PageOptions};

let document = Document::create(None, &CreateOptions::default())?;
match document.page(&PageOptions::default()) {
    Err(error) if error.code() == ErrorCode::InvalidArgument => {
        let code = error.code();
        writeln!(io::stdout(), "{} {}", code.name(), code.number())?; // InvalidArgument 7
    }
    Err(error) => return Err(error.into()),
    Ok(_) => return Err("page did not fail".into()),
}
```
```ts
import { Document, PdfError } from "starlightpdf";

await using document = await Document.create();
try {
  await document.page({ index: 0 });
  throw new Error("page did not fail");
} catch (error) {
  if (!(error instanceof PdfError) || error.code !== "InvalidArgument") throw error;
  console.log(error.code, error.number); // InvalidArgument 7
}
```
```python
import sys

from starlightpdf import Document, PdfError

with Document.create() as document:
    try:
        document.page(index=0)
    except PdfError as error:
        if error.code != "InvalidArgument":
            raise
        sys.stdout.write(f"{error.code} {error.number}\n")  # InvalidArgument 7
    else:
        msg = "page did not fail"
        raise RuntimeError(msg)
```

Later versions may add codes. Rust's `ErrorCode` is `#[non_exhaustive]`, and in JavaScript and Python `code` can be a name not listed here; handle unknown codes. See [Errors and warnings](/docs/concepts/errors) for `PdfError` itself.

## Codes

| Code                   | Number | Meaning                                                                             | Typical cause                                                                                                                                                                                                                                                                                                                                                                       |
| ---------------------- | ------ | ----------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `BudgetExceeded`       | 1      | Work held in memory outgrew the resource policy's memory budget.                    | A large merge or save under a small `memory_budget`. See [Resource limits](/docs/concepts/resource-limits).                                                                                                                                                                                                                                                                         |
| `Busy`                 | 2      | The document, sink or source is in use by a conflicting call.                       | Two operations writing to one sink at once; a source's read that reads the same source again.                                                                                                                                                                                                                                                                                       |
| `Cancelled`            | 3      | A progress callback cancelled the operation.                                        | The callback returned something other than true. See [Progress and cancellation](/docs/concepts/long-operations).                                                                                                                                                                                                                                                                   |
| `CapabilityMissing`    | 4      | The operation needs a part this build leaves out.                                   | Rendering, text blocks and spans, adding fonts, drawing, editing or stamping text, redaction, or a save with `color_space`, `image_quality`, `image_resolution` or `SubsetFonts`, in a build without rendering: Rust without the `rendering` feature, JavaScript's `starlightpdf/without-rendering`. Conversion, also in a build without it: Rust without the `conversion` feature. |
| `DocumentClosed`       | 5      | The document was closed.                                                            | Any call on a document, or a page, annotation, bookmark or cursor of it, after `close`.                                                                                                                                                                                                                                                                                             |
| `IncrementalRefused`   | 6      | An incremental save is impossible; the message says why.                            | An incremental save after `apply_redactions`, of a document made by `create`, or with `optimizations`; see [Save](/docs/features/save).                                                                                                                                                                                                                                             |
| `InvalidArgument`      | 7      | An argument or option is out of range or malformed.                                 | A page index past the last; `rotate_by` not a multiple of 90; an `edit_text` box that holds no character; a limit of 0; a save of a document with no pages; `take_bytes` on a sink that is not in memory.                                                                                                                                                                           |
| `InvalidHeader`        | 8      | The bytes do not begin with a valid PDF header.                                     | Opening a file that is not a PDF.                                                                                                                                                                                                                                                                                                                                                   |
| `InvalidPassword`      | 9      | The document is encrypted and the password is missing or wrong.                     | Opening an encrypted file without its user or owner password.                                                                                                                                                                                                                                                                                                                       |
| `Io`                   | 10     | Reading the source or writing the sink failed.                                      | A missing file; a full disk; an append callback that failed. `io_cause` holds the cause. In JavaScript, also the WebAssembly or worker failing to load.                                                                                                                                                                                                                             |
| `LimitExceeded`        | 11     | Input exceeded a resource policy limit or a work limit.                             | A stream decoding past `decoded_limit`, nesting past `depth_limit`, more objects than `object_limit`, a render past its work limit, a JPEG side past 65,535 pixels.                                                                                                                                                                                                                 |
| `LossRefused`          | 12     | The operation would drop content it cannot keep, and its options do not allow loss. | `insert_pages` or `split` of pages with bookmarks, form fields or links to pages left behind, without `allow_loss`.                                                                                                                                                                                                                                                                 |
| `Malformed`            | 13     | The input breaks its format's specification.                                        | Damage the library cannot work around; any deviation when opened with `strict`.                                                                                                                                                                                                                                                                                                     |
| `NotImplemented`       | 14     | The operation is declared but not implemented yet.                                  | See [Not yet implemented](/docs/reference/unimplemented).                                                                                                                                                                                                                                                                                                                           |
| `NotSeekable`          | 15     | The source lacks random access, and temporary storage is off.                       | A forward-only Rust source; a Python reader that cannot seek.                                                                                                                                                                                                                                                                                                                       |
| `SignaturesWouldBreak` | 16     | The save would invalidate signatures, and its options do not allow that.            | Rewriting a signed document without `break_signatures`.                                                                                                                                                                                                                                                                                                                             |
| `StaleHandle`          | 17     | The handle's object was deleted.                                                    | An annotation used after `delete`; a part of `split`, its pages or the split's cursor used after the split document changed.                                                                                                                                                                                                                                                        |
| `Unsupported`          | 18     | The file uses a feature the library cannot handle.                                  | An unknown stream filter or security handler; an image codec not read. In JavaScript, `Source.fromBlob` in Node, or a callback on a page's main thread without cross-origin isolation.                                                                                                                                                                                              |
