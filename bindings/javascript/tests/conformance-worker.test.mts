// The conformance suite inside a browser worker.
import { deepEqual } from "node:assert/strict";
import { test } from "node:test";
import { names } from "./conformance.mts";
import { browse, installed, scenario } from "./harness.mts";

test("conformance passes inside a browser worker", async () => {
  const browsed = await browse(
    await installed(),
    scenario("worker", ["conformance", [await names(), process.env["STARLIGHTPDF_CASE"] ?? null]]),
  );
  deepEqual(browsed.result, { failures: [], instances: 1 });
});
