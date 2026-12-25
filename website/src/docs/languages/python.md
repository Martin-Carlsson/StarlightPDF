# Python

What is specific to the Python package `starlightpdf`.

```python
import sys

from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as document:
    sys.stdout.write(f"pages: {document.page_count}\n")
```

CPython 3.11 or newer; one `abi3` wheel serves every version. Rendering is always built in. Install it from source: see [Installation](/docs/installation#python).

## Properties and methods

A plain read of what the document holds is a property. Everything that takes options, writes or changes something is a method.

```python
import sys

from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as document:
    pages = document.page_count  # a property: a plain read
    page = document.page(index=0)  # a method: options are keyword-only
    width = page.boundary(kind="Media").width
    sys.stdout.write(f"{pages} pages, {page.rotation} degrees, {width} wide\n")
```

| Object       | Properties                                                                                                                                |
| ------------ | ----------------------------------------------------------------------------------------------------------------------------------------- |
| `Document`   | `page_count`, `version`, `has_changes`, `encryption`, `info_dictionary`, `catalog`, `bookmarks`, `fields`, `warnings`, `dropped_warnings` |
| `Page`       | `id`, `rotation`, `annotations`                                                                                                           |
| `Bookmark`   | `children`, `info`                                                                                                                        |
| `Annotation` | `info`                                                                                                                                    |
| `Field`      | `info`                                                                                                                                    |

Records such as `Rect`, `InfoDictionary` and `SaveReport` expose their fields as read-only properties and compare by value.

## Keyword-only options

Options are keyword-only arguments with the documented defaults. Positional are the inputs: sources, sinks, progress callbacks, a bookmark's parent, an `ObjectId`, the document `insert_pages` takes from, the `image` and `mask` of `draw_image`, the `image` of `stamp`, the `layer` of `draw_image`, `draw_path` and `draw_text`, and the `data` of `add_annotation`.

| Call             | Spelling                                                           |
| ---------------- | ------------------------------------------------------------------ |
| `Document.page`  | `document.page(index=0)`                                           |
| `Page.rotate_by` | `page.rotate_by(degrees=90)`                                       |
| `Document.save`  | `document.save(sink, progress, optimizations=["CompressStreams"])` |

Enums are strings, such as `"Redact"`. A version is a tuple `(major, minor)`.

## Closing

`with` closes the document when the block ends, also on an exception. Closing never writes. Later calls on the document and its pages raise `PdfError` with code `DocumentClosed`; closing twice does nothing. See [Documents](/docs/concepts/documents).

## Cursors

A list such as `document.bookmarks` is an iterator. It passes once; read the property again to start over.

```python
import sys

from starlightpdf import Document, Source

with Document.open(Source.from_file("input.pdf")) as document:
    for bookmark in document.bookmarks:
        sys.stdout.write(f"{bookmark.info.title}\n")
```

`document.pages` iterates the pages as a list would: each step reads the next page, so a page inserted ahead is
reached.

## Threads

Every call that reads, changes or writes a document releases the GIL while the core works, so threads run in parallel. Handles are thread-safe: share a document between threads.

```python
import sys
from concurrent.futures import ThreadPoolExecutor
from functools import partial

from starlightpdf import Document, Sink, Source


def render(document: Document, index: int) -> int:
    """Render a page; return the PNG's size."""
    sink = Sink.in_memory()
    document.page(index=index).render(sink, resolution=36)
    return len(sink.take_bytes())


with (
    Document.open(Source.from_file("input.pdf")) as document,
    ThreadPoolExecutor() as pool,
):
    sizes = list(pool.map(partial(render, document), range(document.page_count)))
sys.stdout.write(f"{sizes}\n")
```

A document allows many readers or one writer at a time. A callback must not change the document its operation works on. See [Documents](/docs/concepts/documents).

## Files and callbacks

`Source.from_file` and `Sink.from_file` take a `str` or path-like. `Source.from_reader` takes a binary file object that can `read`, `seek` and say it is `seekable`. `Sink.from_append` takes any callable that accepts `bytes`.

```python
import io
import sys
from pathlib import Path

from starlightpdf import Document, Sink, Source

reader = io.BytesIO(Path("input.pdf").read_bytes())

chunks: list[bytes] = []
with Document.open(Source.from_reader(reader)) as document:
    document.save(Sink.from_append(chunks.append), lambda _done, _total: True)
sys.stdout.write(f"{sum(map(len, chunks))}\n")
```

A progress callback returns `True` to go on; anything else cancels with `Cancelled`. What a progress or append callback raises, the call re-raises unchanged. What a reader raises during an operation fails it with `PdfError` code `Io`, the exception as its `__cause__`; a `BaseException` such as `KeyboardInterrupt` passes through. See [Sources](/docs/features/sources), [Sinks](/docs/features/sinks) and [Progress and cancellation](/docs/concepts/long-operations).

## Typing

The package ships `py.typed` and a stub, `__init__.pyi`. Enum arguments are `Literal` types, so a type checker catches a misspelt name. It passes mypy in strict mode.

## Exceptions

| Mistake                                                                     | Raises                             |
| --------------------------------------------------------------------------- | ---------------------------------- |
| A value of the wrong type, an unknown keyword, an option passed by position | `TypeError`                        |
| An unknown enum name, such as `kind="Paper"`                                | `ValueError`                       |
| An integer out of range, such as `index=-1`                                 | `PdfError`, code `InvalidArgument` |
| Anything the library refuses                                                | `PdfError`                         |

```python
import sys

from starlightpdf import PdfError, Source

try:
    Source.from_file("missing.pdf")
except PdfError as error:
    cause = error.io_cause
    if error.code != "Io" or not isinstance(cause, FileNotFoundError):
        raise
    sys.stdout.write(f"{error.code} {type(cause).__name__}\n")  # Io FileNotFoundError
else:
    msg = "missing.pdf found"
    raise RuntimeError(msg)
```

`PdfError` subclasses `Exception` and has `code`, `number`, `message`, `operation`, `offset`, `object_number` and `io_cause`, `None` when unknown. `io_cause` is an `OSError` such as `FileNotFoundError`. `str(error)` is `operation: message`, with the Python name, such as `Document.page`. See [Errors and warnings](/docs/concepts/errors).

## Limits

- The binding has the working subset of the API only. See [Not yet implemented](/docs/reference/unimplemented) for options it accepts that still fail `NotImplemented`.
