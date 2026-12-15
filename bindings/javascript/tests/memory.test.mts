// Memory is bounded by work, not file size (.architecture-decisions/memory-is-bounded-by-work-not-file-size.md).
import { deepEqual, ok } from "node:assert/strict";
import { test } from "node:test";
import { browse, installed, scenario } from "./harness.mts";

/** Bytes of the data rendering bundles, core/data, which sits in WebAssembly memory. */
const DATA = 1_151_451;

/** Most bytes of WebAssembly memory the count may take: the first measurement, 1179648, with headroom, and the data. */
const BOUND = 2 * 1024 * 1024 + DATA;

/** Most bytes of WebAssembly memory opening both files, inserting the pages of one into the other and saving may take. */
const JOIN_BOUND = 104_857_600;

/** Most bytes of WebAssembly memory opening, splitting and saving may take: the first measurement, 100728832, with headroom. */
const SPLIT_BOUND = 104 * 1024 * 1024;

test("counting the pages of a 1 GiB Blob keeps WebAssembly memory within its bound", async (context) => {
  const { result } = await browse(await installed(), scenario("worker", ["memory"]));
  const { bytes, count, memories, size } = result as {
    bytes: number;
    count: number;
    memories: number;
    size: number;
  };
  context.diagnostic(`peak WebAssembly memory: ${bytes} bytes`);
  deepEqual({ count, large: size > 2 ** 30, used: memories > 0 }, { count: 2, large: true, used: true });
  ok(bytes <= BOUND, `${bytes} bytes`);
});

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
