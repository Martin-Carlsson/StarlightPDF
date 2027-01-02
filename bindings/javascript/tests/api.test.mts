// The API Python has, as promises, and its errors.
import { deepEqual, equal, ok } from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { truthful } from "./browser.mjs";
import { browse, corpus, installed, NESTED, ROOT, scenario } from "./harness.mts";

test("every operation Python has returns a promise", async () => {
  const { api, pkg } = await installed();
  const made = api.Source.fromBytes(await corpus(NESTED));
  ok(made instanceof Promise, "Source.fromBytes");
  const source = await made;
  ok(source instanceof api.Source);
  const opening = api.Document.open(source);
  ok(opening instanceof Promise, "Document.open");
  const document = await opening;
  ok(document instanceof api.Document);
  const counting = document.pageCount();
  ok(counting instanceof Promise, "pageCount");
  await counting;
  const header = api.headerVersion(await corpus("tests/corpus/header/version-1.7.pdf"));
  ok(header instanceof Promise, "headerVersion");
  deepEqual(await header, [1, 7]);
  const framing = api.imageFrames(source);
  ok(framing instanceof Promise, "imageFrames");
  // `source` is no image.
  const refused: unknown = await framing.then(
    () => undefined,
    (reason: unknown) => reason,
  );
  ok(refused instanceof api.PdfError, String(refused));
  equal(refused.operation, "imageFrames");
  const version = api.libraryVersion();
  ok(version instanceof Promise, "libraryVersion");
  const manifest: { readonly version?: string } = JSON.parse(await readFile(join(pkg, "package.json"), "utf8"));
  const cargo = await readFile(join(ROOT, "Cargo.toml"), "utf8");
  const workspace = cargo.split(/^\[/mu).find((section) => section.startsWith("workspace.package]"));
  const crate = /^version = "([^"]+)"/mu.exec(workspace ?? "")?.[1];
  deepEqual([await version, manifest.version], [crate, crate]);
});

test("failures reject with PdfError carrying the same details as in Python", async () => {
  const package_ = await installed();
  const { api } = package_;
  const source = await api.Source.fromBytes(await corpus("tests/corpus/header/not-pdf.pdf"));
  const error: unknown = await api.Document.open(source).then(
    () => undefined,
    (reason: unknown) => reason,
  );
  ok(error instanceof api.PdfError, String(error));
  ok(error instanceof Error);
  deepEqual([error.code, error.number], ["InvalidHeader", 8]);
  ok(error.message.length > 0);
  deepEqual([error.offset, error.objectNumber, error.ioCause], [null, null, null]);
  equal(error.operation, "Document.open");
  equal(String(error), `Document.open: ${error.message}`);
  // The operation in JavaScript's casing.
  const malformed = await api.Document.open(
    await api.Source.fromBytes(await corpus("tests/corpus/pages/kids-cycle.pdf")),
  );
  const counting: unknown = await malformed.pageCount().then(
    () => undefined,
    (reason: unknown) => reason,
  );
  ok(counting instanceof api.PdfError, String(counting));
  deepEqual([counting.code, counting.operation], ["Malformed", "Document.pageCount"]);
  // Python's missing file: on a page's main thread, a Blob whose file is removed.
  const missing = await browse(package_, scenario("missing"));
  deepEqual(missing.result, { code: "Io", ioCause: "NotFound" });
});

test("a callback on a page's main thread without cross-origin isolation fails Unsupported", async () => {
  // ErrorCode::Unsupported is 18 (core/src/lib.rs, fixed forever).
  deepEqual((await browse(await installed(), scenario("unisolated"), false)).result, [
    false,
    ["Unsupported", 18, "Sink.fromAppend"],
    ["Unsupported", 18, "Document.save"],
  ]);
});

test("once the page's worker fails to load, every call rejects", async () => {
  deepEqual((await browse(await installed(), scenario("broken"))).result, ["Io", "Io"]);
});

test("an integer the core's type cannot hold fails InvalidArgument naming the operation; a non-integer TypeError", async () => {
  const { api } = await installed();
  const document = await api.Document.open(await api.Source.fromBytes(await corpus(NESTED)));
  const page = await document.page({ index: 0 });
  const sink = await api.Sink.inMemory();
  /** The rejection's code and operation, or its class. */
  const fate = async (call: Promise<unknown>): Promise<unknown> =>
    call.then(
      () => "resolved",
      (reason: unknown) => (reason instanceof api.PdfError ? [reason.code, reason.operation] : reason?.constructor),
    );
  const outside = [
    [await fate(api.ResourcePolicy.create({ decodedLimit: -1 })), "ResourcePolicy.create"],
    [await fate(api.ResourcePolicy.create({ objectLimit: 2 ** 64 })), "ResourcePolicy.create"],
    [await fate(api.ResourcePolicy.create({ depthLimit: 2 ** 32 })), "ResourcePolicy.create"],
    [await fate(document.object({ id: { generation: 65_536, number: 1 } })), "Document.object"],
    [await fate(document.object({ id: { generation: 0, number: -1 } })), "Document.object"],
    [await fate(document.page({ index: -1 })), "Document.page"],
    [await fate(document.page({ index: 2 ** 32 })), "Document.page"],
    [await fate(document.streamData(sink, { id: { generation: 0, number: 2 ** 32 } })), "Document.streamData"],
    [await fate(page.render(sink, null, { quality: 256 })), "Page.render"],
    [await fate(document.save(sink, null, { version: [1, 256] })), "Document.save"],
  ];
  deepEqual(
    outside.map(([got]) => got),
    outside.map(([, operation]) => ["InvalidArgument", operation]),
  );
  deepEqual(
    [await fate(document.page({ index: 0.5 })), await fate(page.render(sink, null, { quality: Number.NaN }))],
    [TypeError, TypeError],
  );
});

test("a failing ResourcePolicy.create names ResourcePolicy.create", async () => {
  const { api } = await installed();
  const error: unknown = await api.ResourcePolicy.create({ decodedLimit: 0 }).then(
    () => undefined,
    (reason: unknown) => reason,
  );
  ok(error instanceof api.PdfError, String(error));
  equal(error.operation, "ResourcePolicy.create");
});

test("a cacheLimit of 0 fails InvalidArgument", async () => {
  const { api } = await installed();
  ok((await api.ResourcePolicy.create({ cacheLimit: 1 })) instanceof api.ResourcePolicy);
  const error: unknown = await api.ResourcePolicy.create({ cacheLimit: 0 }).then(
    () => undefined,
    (reason: unknown) => reason,
  );
  ok(error instanceof api.PdfError, String(error));
  equal(error.code, "InvalidArgument");
});

test("await using closes a document: later calls on it, its pages and its cursors fail DocumentClosed", async () => {
  const { api } = await installed();
  const [closed, page] = await (async () => {
    await using document = await api.Document.open(await api.Source.fromBytes(await corpus(NESTED)));
    return [document, await document.page({ index: 0 })] as const;
  })();
  /** The rejection's code. */
  const code = async (call: Promise<unknown>): Promise<unknown> =>
    call.then(
      () => "resolved",
      (reason: unknown) => (reason instanceof api.PdfError ? reason.code : String(reason)),
    );
  const listed = async (): Promise<number> => {
    let count = 0;
    for await (const _ of closed.warnings()) {
      count += 1;
    }
    return count;
  };
  // A cursor never iterated leaves no unhandled rejection.
  closed.warnings();
  deepEqual(
    [await code(closed.pageCount()), await code(page.rotation()), await code(listed()), await code(closed.close())],
    ["DocumentClosed", "DocumentClosed", "DocumentClosed", "resolved"],
  );
});

test("a cursor's iterable lists everything on each iteration, again and two at once", async () => {
  const { api } = await installed();
  const open = async (path: string) => api.Document.open(await api.Source.fromBytes(await corpus(path)));
  /** Each item's value from two iterations in turn, then from two stepped alternately. */
  const runs = async <T,>(items: AsyncIterable<T>, value: (item: T) => Promise<unknown>): Promise<unknown[][]> => {
    const got: unknown[][] = [];
    for (let run = 0; run < 2; run += 1) {
      const values: unknown[] = [];
      for await (const item of items) {
        values.push(await value(item));
      }
      got.push(values);
    }
    const [first, second] = [items[Symbol.asyncIterator](), items[Symbol.asyncIterator]()];
    const [a, b]: [unknown[], unknown[]] = [[], []];
    for (;;) {
      const [x, y] = [await first.next(), await second.next()];
      if (x.done === true || y.done === true) {
        deepEqual([x.done, y.done], [true, true]);
        break;
      }
      a.push(await value(x.value));
      b.push(await value(y.value));
    }
    return [...got, a, b];
  };
  const split = await open("tests/corpus/split/pages.pdf");
  // ISO 32000-2:2020, 7.7.3: five pages in parts of two.
  deepEqual(
    await runs(split.split({ by: "Pages", count: 2 }), async (part) => part.pageCount()),
    Array(4).fill([2, 2, 1]),
  );
  const page = await (await open("tests/corpus/redact/annotations-direct.pdf")).page({ index: 0 });
  deepEqual(
    await runs(page.annotations(), async (annotation) => (await annotation.info()).kind),
    Array(4).fill(["Note", "Note", "Note"]),
  );
  // TIFF 6.0, 2: a frame a directory.
  const frames = await api.imageFrames(await api.Source.fromBytes(await corpus("tests/corpus/images/frames.tif")));
  equal(frames.count, 3);
  deepEqual(
    await runs(frames, async (frame) => Promise.resolve([frame.width, frame.height])),
    Array(4).fill([
      [3, 2],
      [8, 4],
      [2, 3],
    ]),
  );
  // 7.5.2: bytes before the header.
  const warned = await runs((await open("tests/corpus/repair/leading-bytes.pdf")).warnings(), async (deviation) =>
    Promise.resolve(deviation.clause),
  );
  ok(warned[0]?.includes("ISO 32000-2:2020, 7.5.2"));
  deepEqual(warned, Array(4).fill(warned[0]));
});

test("Source.fromBlob in Node.js, which cannot read a Blob synchronously, fails Unsupported", async () => {
  const { api } = await installed();
  const error: unknown = await api.Source.fromBlob(new Blob([(await corpus(NESTED)).slice()])).then(
    () => undefined,
    (reason: unknown) => reason,
  );
  ok(error instanceof api.PdfError, String(error));
  deepEqual([error.code, error.operation], ["Unsupported", "Source.fromBlob"]);
});

test("a progress callback that answers anything but true cancels, in Node, a worker and on a page's main thread", async () => {
  const package_ = await installed();
  const node = await truthful(package_.api, corpus);
  const page = (await browse(package_, scenario("truthy"))).result;
  const worker = (await browse(package_, scenario("worker", ["truthy"]))).result;
  const cancelled = ["Cancelled", "Cancelled"];
  deepEqual([node, page, worker], [cancelled, cancelled, cancelled]);
});

test("a layer to hide fails NotImplemented, as none can be made yet", async () => {
  const { api } = await installed();
  const document = await api.Document.open(
    await api.Source.fromBytes(await corpus("tests/corpus/render/output-blank.pdf")),
  );
  const page = await document.page({ index: 0 });
  // Typed as the declarations allow, so that a non-empty array reaches the binding.
  const hiddenLayers = [{}] as unknown as readonly never[];
  const error: unknown = await page.render(await api.Sink.inMemory(), null, { hiddenLayers }).then(
    () => undefined,
    (reason: unknown) => reason,
  );
  ok(error instanceof api.PdfError, String(error));
  equal(error.code, "NotImplemented");
});

test("a Blob smaller than the binding's read window is read from JavaScript once", async () => {
  // 13,199 bytes, under the 16 KiB window of src/lib.rs, often read up to its end.
  const path = "tests/corpus/optimize/subset-progress.pdf";
  equal((await browse(await installed(), scenario("worker", ["slices", path]))).result, 1);
});
