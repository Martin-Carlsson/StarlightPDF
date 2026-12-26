// Enum values by name.
import { deepEqual, ok } from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";
import type { RasterFormat, SaveMode } from "./api.mts";
import { corpus, installed, ROOT } from "./harness.mts";

test("an unknown name throws TypeError", async () => {
  const { api } = await installed();
  const document = await api.Document.open(
    await api.Source.fromBytes(await corpus("tests/corpus/render/output-blank.pdf")),
  );
  const page = await document.page({ index: 0 });
  const kind = async (call: Promise<unknown>): Promise<string> =>
    call.then(
      () => "resolved",
      (reason: unknown) => (reason instanceof TypeError ? "TypeError" : String(reason)),
    );
  const kinds = [
    await kind(page.render(await api.Sink.inMemory(), null, { format: "Gif" as string as RasterFormat })),
    await kind(document.save(await api.Sink.inMemory(), null, { mode: "rewrite" as string as SaveMode })),
  ];
  deepEqual(kinds, ["TypeError", "TypeError"]);
});

test("an operation name the core only inherits throws TypeError", async () => {
  const { pkg } = await installed();
  const core: { perform(name: string, arg: unknown): unknown } = await import(pathToFileURL(join(pkg, "core.js")).href);
  let thrown: unknown;
  try {
    core.perform("constructor", null);
  } catch (error) {
    thrown = error;
  }
  ok(thrown instanceof TypeError, String(thrown));
});

test("each string-literal union the package declares lists its core kind's names! exactly", async () => {
  const core = join(ROOT, "core", "src");
  /** Each core kind's names, from `names!(Kind { A, B })` or `names! { Kind { A, B } ... }`. */
  const kinds = new Map<string, string[]>();
  for (const file of (await readdir(core, { recursive: true })).filter((name) => name.endsWith(".rs"))) {
    const text = await readFile(join(core, file), "utf8");
    for (const [, kind = "", body = ""] of text.matchAll(/names!\s*[({]\s*(\w+)\s*\{([^}]*)\}/gu)) {
      kinds.set(
        kind,
        body
          .split(",")
          .map((name) => name.trim())
          .filter((name) => name !== ""),
      );
    }
  }
  const declared = await readFile(join(ROOT, "bindings", "javascript", "lib", "index.ts"), "utf8");
  /** Each exported type alias that is only string literals, as declared. */
  const unions = new Map<string, string[]>();
  for (const [, name = "", body = ""] of declared.matchAll(/^export type (\w+) =([^;]+);/gmu)) {
    if (/^\s*(?:\|\s*)?"\w+"(?:\s*\|\s*"\w+")*\s*$/u.test(body)) {
      unions.set(
        name,
        [...body.matchAll(/"(\w+)"/gu)].map(([, literal = ""]) => literal),
      );
    }
  }
  const typed = [
    "Align",
    "Anchor",
    "AnnotationKind",
    "BlendMode",
    "BlockUnit",
    "Boundary",
    "Capability",
    "ChangeStatus",
    "Cipher",
    "ColorSpace",
    "Digest",
    "ErrorCode",
    "FieldKind",
    "FillRule",
    "FontKind",
    "ImageFormat",
    "Imposition",
    "LineEnding",
    "Optimization",
    "OutputFormat",
    "Permission",
    "RasterFormat",
    "RenderUsage",
    "Revocation",
    "SaveMode",
    "SignatureKind",
    "SplitBy",
    "Standard",
    "TextDirection",
  ];
  deepEqual([...unions.keys()].sort(), typed);
  deepEqual(
    typed.map((name) => [name, unions.get(name)]),
    typed.map((name) => [name, kinds.get(name)]),
  );
});
