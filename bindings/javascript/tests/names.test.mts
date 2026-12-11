// Enum values by name.
import { deepEqual, ok } from "node:assert/strict";
import { join } from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";
import { corpus, installed } from "./harness.mts";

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
    await kind(page.render(await api.Sink.inMemory(), null, { format: "Gif" })),
    await kind(document.save(await api.Sink.inMemory(), null, { mode: "rewrite" })),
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
