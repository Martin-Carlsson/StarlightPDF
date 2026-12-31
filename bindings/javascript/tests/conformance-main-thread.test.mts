// The conformance suite on a browser page's main thread.
import { deepEqual } from "node:assert/strict";
import { test } from "node:test";
import { FAILING, FAILURES, type Parted, suites } from "./conformance.mts";
import { browse, installed, scenario } from "./harness.mts";

test("conformance passes on a browser main thread", async () => {
  const browsed = await browse(
    await installed(),
    scenario("frames", [await suites(), process.env["STARLIGHTPDF_CASE"] ?? null]),
  );
  // No instance on the main thread: the core runs in a worker the package starts.
  const { failures, instances } = browsed.result as Parted;
  deepEqual({ failures, instances: [...new Set(instances)] }, { failures: [], instances: [0] });
});

test("failures and disagreements come once and in suite order on a browser main thread", async () => {
  const browsed = await browse(await installed(), scenario("frames", [FAILING, null]));
  deepEqual(browsed.result, { failures: FAILURES, instances: [0, 0, 0, 0] });
});

test("a filter no case has fails once on a browser main thread", async () => {
  const browsed = await browse(await installed(), scenario("frames", [FAILING, "a.tsv:1"]));
  deepEqual(browsed.result, { failures: ["no case matches a.tsv:1"], instances: [] });
});
