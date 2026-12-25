// Memory is bounded by work, not file size (.architecture-decisions/memory-is-bounded-by-work-not-file-size.md).
// Apart from memory.test.mts, in an area of its own (ci/check/javascript-split.sh), so each job keeps within its time.
import { deepEqual, ok } from "node:assert/strict";
import { test } from "node:test";
import { browse, installed, scenario } from "./harness.mts";

/** Most bytes of WebAssembly memory opening, splitting and saving may take: the first measurement, 100728832, with headroom. */
const SPLIT_BOUND = 104 * 1024 * 1024;

test("splitting and saving two 1 GiB files keeps WebAssembly memory within its bound", async (context) => {
  const { result } = await browse(await installed(), scenario("worker", ["splitting"]));
  const { bytes, floors, memories, saved } = result as {
    bytes: number;
    floors: number[][];
    memories: number;
    saved: number[][];
  };
  context.diagnostic(`peak WebAssembly memory: ${bytes} bytes; parts saved: ${JSON.stringify(saved)} bytes`);
  deepEqual(
    saved.map((parts, file) => parts.map((part, index) => part >= (floors[file]?.[index] ?? Infinity))),
    floors.map((parts) => parts.map(() => true)),
  );
  ok(memories > 0, "no WebAssembly memory");
  ok(bytes <= SPLIT_BOUND, `${bytes} bytes`);
});
