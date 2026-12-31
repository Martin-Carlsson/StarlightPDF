// The conformance suite inside a browser worker.
import { deepEqual } from "node:assert/strict";
import { test } from "node:test";
import { FAILING, FAILURES, type Parted, suites } from "./conformance.mts";
import { browse, installed, scenario } from "./harness.mts";

test("conformance passes inside a browser worker", async () => {
  const browsed = await browse(
    await installed(),
    scenario("workers", [await suites(), process.env["STARLIGHTPDF_CASE"] ?? null]),
  );
  const { failures, instances } = browsed.result as Parted;
  deepEqual({ failures, instances: [...new Set(instances)] }, { failures: [], instances: [1] });
});

test("failures and disagreements come once and in suite order inside a browser worker", async () => {
  const browsed = await browse(await installed(), scenario("workers", [FAILING, null]));
  deepEqual(browsed.result, { failures: FAILURES, instances: [1, 1, 1, 1] });
});

test("a filter no case has fails once inside a browser worker", async () => {
  const browsed = await browse(await installed(), scenario("workers", [FAILING, "a.tsv:1"]));
  deepEqual(browsed.result, { failures: ["no case matches a.tsv:1"], instances: [] });
});
