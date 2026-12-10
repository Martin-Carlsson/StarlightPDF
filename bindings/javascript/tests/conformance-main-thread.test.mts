// The conformance suite on a browser page's main thread.
import { deepEqual } from "node:assert/strict";
import { test } from "node:test";
import { names } from "./conformance.mts";
import { browse, installed, scenario } from "./harness.mts";

test("conformance passes on a browser main thread", async () => {
  const browsed = await browse(
    await installed(),
    scenario("conformance", [await names(), process.env["STARLIGHTPDF_CASE"] ?? null]),
  );
  // No instance on the main thread: the core runs in a worker the package starts.
  deepEqual(browsed.result, { failures: [], instances: 0 });
});
