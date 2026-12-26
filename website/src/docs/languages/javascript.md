# JavaScript

What is specific to the npm package `starlightpdf`: WebAssembly, async, Node.js and browsers.

```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
console.log(`pages: ${await document.pageCount()}`);
```

The package is ESM only, with TypeScript types. It needs Node.js 24 or newer, or a browser. Deno and Bun are untested. Install it from source: see [Installation](/docs/installation#javascript).

## Two builds

| Import                           | Rendering | Use when                                                    |
| -------------------------------- | --------- | ----------------------------------------------------------- |
| `starlightpdf`                   | Yes       | You render, extract, draw or edit text, or apply redactions |
| `starlightpdf/without-rendering` | No        | You only read, edit and save; the download is smaller       |

Both have the same API. Without rendering, calls that need it reject with `CapabilityMissing`:

```ts alone
import { readFile } from "node:fs/promises";
import { Document, PdfError, Sink, Source, capabilities } from "starlightpdf/without-rendering";

console.log(await capabilities()); // []
await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
const page = await document.page({ index: 0 });
try {
  await page.render(await Sink.inMemory());
  throw new Error("render did not fail");
} catch (error) {
  if (!(error instanceof PdfError) || error.code !== "CapabilityMissing") throw error;
  console.log(error.code);
}
```

See [Installation](/docs/installation#rendering) for the list.

## Async

Every function and method returns a promise, even plain reads such as `pageCount()` and constructors such as `Source.fromBytes` and `Sink.inMemory`. Options are an object literal; leave out what you do not set. Names are camelCase: `Page.rotate_by` is `page.rotateBy({ degrees })`. Enums are strings.

## Where the core runs

| Where                | The core runs                  | Callbacks                   |
| -------------------- | ------------------------------ | --------------------------- |
| Node.js              | On the calling thread          | Work                        |
| A browser worker     | In that worker                 | Work                        |
| A page's main thread | In a worker the package starts | Need cross-origin isolation |

In Node.js and in a worker a call holds the thread until it is done, though it returns a promise. To keep a Node.js server responsive, run long work in a `worker_threads` worker.

On a page's main thread the page stays responsive: the package starts its own worker and sends each call there. It loads `worker.js` and the `.wasm` file relative to its own URL, so serve the package's files as they are; resolve `"starlightpdf"` with a bundler or an import map.

```ts no_run
import { Document, Sink, Source } from "starlightpdf";

const response = await fetch("input.pdf");
await using document = await Document.open(await Source.fromBytes(new Uint8Array(await response.arrayBuffer())));
const page = await document.page({ index: 0 });
const sink = await Sink.inMemory();
await page.render(sink);
console.log(`PNG: ${(await sink.takeBytes()).length} bytes`);
```

### Cross-origin isolation

A progress callback or `Sink.fromAppend` on a page's main thread is called synchronously from the worker, which needs `SharedArrayBuffer`. Serve the page with both headers:

| Header                         | Value          |
| ------------------------------ | -------------- |
| `Cross-Origin-Opener-Policy`   | `same-origin`  |
| `Cross-Origin-Embedder-Policy` | `require-corp` |

Without them `crossOriginIsolated` is `false` and such a call rejects with `Unsupported`. Calls without callbacks work either way.

```ts no_run
import { Document, Sink, Source } from "starlightpdf";

const response = await fetch("input.pdf");
await using document = await Document.open(await Source.fromBytes(new Uint8Array(await response.arrayBuffer())));
console.log(crossOriginIsolated);
await document.save(await Sink.inMemory(), (done, total) => {
  console.log(`${done} of ${total}`);
  return true;
});
```

### Files in a browser

`Source.fromBlob` reads a `Blob` or `File` a part at a time instead of loading it whole. It works in a browser: in a worker you start, and on a page's main thread through the package's worker. In Node.js it rejects with `Unsupported`; read the file and use `Source.fromBytes`.

A worker of your own that opens files the page posts to it. The page:

```ts no_run
const worker = new Worker(new URL("pdf-worker.js", import.meta.url), { type: "module" });
worker.addEventListener("message", (event) => {
  console.log(`pages: ${event.data}`);
});
worker.postMessage(await (await fetch("input.pdf")).blob());
```

The worker, `pdf-worker.js`:

```ts no_run
import { Document, Source } from "starlightpdf";

addEventListener("message", async (event) => {
  await using document = await Document.open(await Source.fromBlob(event.data));
  postMessage(await document.pageCount());
});
```

## Bytes

`Source.fromBytes` does not copy in Node.js or a worker: leave the `Uint8Array` unchanged while the source or a document opened from it lives. On a page's main thread it is copied once to the package's worker. `Sink.takeBytes` copies once out of WebAssembly memory.

## Closing and memory

`await using` closes a document when the block ends, as `close()` does. Closing never writes; later calls on the document and its pages reject with `DocumentClosed`; closing twice does nothing.

```ts
import { readFile } from "node:fs/promises";
import { Document, PdfError, Source } from "starlightpdf";

const document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
const page = await document.page({ index: 0 });
await document.close();
try {
  await page.rotation();
  throw new Error("rotation did not fail");
} catch (error) {
  if (!(error instanceof PdfError) || error.code !== "DocumentClosed") throw error;
  console.log(error.code);
}
```

Each object holds memory inside the WebAssembly module. It is freed when the garbage collector collects the object, not at `close()`. A cursor frees its own when its loop ends.

## Cursors

A list such as `document.bookmarks()` is an `AsyncIterable`. The first `for await` lists what was there when you called `bookmarks()`; each later one starts over.

```ts
import { readFile } from "node:fs/promises";
import { Document, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
for await (const bookmark of document.bookmarks()) {
  console.log((await bookmark.info()).title);
}
```

## Callbacks

A progress callback returns `true` to go on; anything else cancels with `Cancelled`. What a callback throws, the call rethrows unchanged.

```ts
import { readFile } from "node:fs/promises";
import { Document, Sink, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
const chunks: Uint8Array[] = [];
const sink = await Sink.fromAppend((chunk) => {
  chunks.push(chunk);
});
await document.save(sink, (done, total) => {
  console.log(`${done} of ${total}`);
  return true;
});
console.log(chunks.reduce((sum, chunk) => sum + chunk.length, 0));
```

See [Progress and cancellation](/docs/concepts/long-operations).

## Errors

| Mistake                                         | Rejects with                       |
| ----------------------------------------------- | ---------------------------------- |
| A value of the wrong type, such as `index: "0"` | `TypeError`                        |
| An unknown enum name, such as `kind: "Paper"`   | `TypeError`                        |
| An integer out of range, such as `index: -1`    | `PdfError`, code `InvalidArgument` |
| Anything the library refuses                    | `PdfError`                         |

`PdfError` is a subclass of `Error`, with `code`, `number`, `message`, `operation`, `offset`, `objectNumber` and `ioCause`; unknown ones are `null`. `operation` uses the JavaScript name, such as `Document.page`. A later version may add codes, so handle unknown ones.

```ts
import { readFile } from "node:fs/promises";
import { Document, PdfError, Source } from "starlightpdf";

await using document = await Document.open(await Source.fromBytes(await readFile("input.pdf")));
try {
  await document.page({ index: 99 });
  throw new Error("page did not fail");
} catch (error) {
  if (!(error instanceof PdfError) || error.code !== "InvalidArgument") throw error;
  console.log(error.code, error.number, error.operation); // InvalidArgument 7 Document.page
}
```

If the WebAssembly module or the package's worker fails to load, every call rejects with `Io` and `ioCause` `"Other"`. See [Errors and warnings](/docs/concepts/errors).

## Limits

- No file source or sink: read and write files yourself.
- The binding has the working subset of the API only. See [Not yet implemented](/docs/reference/unimplemented) for options it accepts that still fail `NotImplemented`.
