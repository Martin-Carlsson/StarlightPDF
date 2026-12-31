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

/** Suites with two failing cases and two that disagree; dealt in turn to four parts, these fall to parts 1, 0, 2 and 3. */
export const FAILING: readonly (readonly [string, string])[] = [
  [
    "a.tsv",
    [
      "# operation\targuments\texpected",
      "header_version\ttests/corpus/header/version-1.7.pdf\t1.7",
      "header_version\ttests/corpus/header/version-2.9.pdf\t1.7",
      "page_count_bytes\ttests/corpus/page-count/one-page.pdf\t1",
      "open_bytes\ttests/corpus/header/version-1.7.pdf\tok",
      "",
    ].join("\n"),
  ],
  [
    "b.tsv",
    [
      "open_bytes\ttests/corpus/header/empty.pdf\tok",
      "# operation\targuments\texpected",
      "page_count_bytes\ttests/corpus/page-count/nested-tree.pdf\t3",
      "open_bytes\ttests/corpus/header/version-2.9.pdf\tok",
      "page_count_bytes\ttests/corpus/page-count/one-page.pdf\t2",
      "",
    ].join("\n"),
  ],
];

/** The failures of {@link FAILING}. */
export const FAILURES: readonly string[] = [
  "a.tsv:3: header_version: expected '1.7', got '2.9'",
  "b.tsv:1: open_bytes: expected 'ok', got 'InvalidHeader'",
  "b.tsv:5: expects '2', a.tsv:4 expects '1'",
  "b.tsv:5: page_count_bytes: expected '2', got '1'",
];

/** Runs `suites`, or only the cases `only` names, in worker threads that load the package from `loader`; the failures. */
export async function inParts(
  _loader: string,
  _suites: readonly (readonly [string, string])[],
  _only?: string,
): Promise<string[]> {
  throw new Error("not implemented");
}
