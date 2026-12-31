// The repository's files, for tests and the worker threads they start: harness.mts, a node:test user, cannot load there.
import { readFile } from "node:fs/promises";
import { join, resolve } from "node:path";

/** The repository root. */
export const ROOT = resolve(import.meta.dirname, "..", "..", "..");

/** The bytes of the repository file at `path`. */
export async function corpus(path: string): Promise<Uint8Array> {
  return new Uint8Array(await readFile(join(ROOT, path)));
}
