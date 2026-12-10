// The conformance suite's files and its Node.js environment, shared by the conformance tests.
import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import type { Api } from "./api.mts";
import { corpus, ROOT } from "./harness.mts";
import type { Environment } from "./runner.mjs";

const DIR = join(ROOT, "tests", "conformance");

/** Every suite file's name. */
export async function names(): Promise<string[]> {
  return (await readdir(DIR)).filter((name) => name.endsWith(".tsv")).sort();
}

/** Every suite, named. */
export async function suites(): Promise<(readonly [string, string])[]> {
  return Promise.all((await names()).map(async (name) => [name, await readFile(join(DIR, name), "utf8")] as const));
}

/**
 * Case files from disk; `*_file` takes their bytes, standing in for a path source, so an unreadable file is `Io`.
 * Positions go to standard error.
 */
export function node(api: Api): Environment {
  return {
    announce: async (position) => {
      console.error(position);
    },
    bytes: corpus,
    file: async (path) => {
      const bytes = await corpus(path).catch(() => undefined);
      return bytes === undefined ? "Io" : api.Source.fromBytes(bytes);
    },
  };
}
