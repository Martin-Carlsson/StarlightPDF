// Memory is bounded by work, not file size (.architecture-decisions/memory-is-bounded-by-work-not-file-size.md).
// Apart from memory.test.mts, in an area of its own (ci/check/javascript-join.sh), so each job keeps within its time.
import { deepEqual, ok } from "node:assert/strict";
import { test } from "node:test";
import { browse, installed, scenario } from "./harness.mts";

/** Most bytes of WebAssembly memory opening both files, inserting the pages of one into the other and saving may take. */
const JOIN_BOUND = 104_857_600;

test("joining and saving two 1 GiB files keeps WebAssembly memory within its bound", async (context) => {
  const { result } = await browse(await installed(), scenario("worker", ["joining"]));
  const { bytes, floor, memories, pages, saved } = result as {
    bytes: number;
    floor: number;
    memories: number;
    pages: number;
    saved: number;
  };
  context.diagnostic(`peak WebAssembly memory: ${bytes} bytes; saved: ${saved} bytes`);
  // The page of the file of large streams, then the 7,400,000 of the file of small objects.
  deepEqual({ pages, saved: saved >= floor }, { pages: 7_400_001, saved: true });
  ok(memories > 0, "no WebAssembly memory");
  ok(bytes <= JOIN_BOUND, `${bytes} bytes`);
});
