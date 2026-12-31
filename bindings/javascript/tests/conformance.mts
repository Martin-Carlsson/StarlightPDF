// The conformance suite's files and its Node.js environment, shared by the conformance tests.
import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { Worker } from "node:worker_threads";
import type { Api } from "./api.mts";
import { corpus, ROOT } from "./files.mts";
import { deal, type Environment, type Failure, PARTS } from "./runner.mjs";

const DIR = join(ROOT, "tests", "conformance");

/** What a browser reports of the suite run in parts: the failures and each part's WebAssembly instances. */
export interface Parted {
  readonly failures: readonly string[];
  readonly instances: readonly number[];
}

/** Every suite, named. */
export async function suites(): Promise<(readonly [string, string])[]> {
  const names = (await readdir(DIR)).filter((name) => name.endsWith(".tsv")).sort();
  return Promise.all(names.map(async (name) => [name, await readFile(join(DIR, name), "utf8")] as const));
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

/**
 * Runs `suites`, or only the cases `only` names, in parts, each in a worker thread that loads the package from `loader`;
 * the failures. The digests go to the file `digests` names.
 */
export async function inParts(
  loader: string,
  suites: readonly (readonly [string, string])[],
  only?: string,
  digests?: string,
): Promise<string[]> {
  return deal(PARTS, suites, only, async (cases, part) => {
    const done = Promise.withResolvers<Failure[]>();
    const thread = new Worker(new URL("part.mts", import.meta.url), { workerData: { cases, digests, loader } });
    thread.on("message", (message: string | Failure[]) => {
      if (typeof message === "string") {
        console.error(message);
        thread.postMessage(null);
      } else {
        done.resolve(message);
      }
    });
    thread.on("error", done.reject);
    thread.on("exit", () => {
      done.reject(new Error(`part ${part + 1} of the suite ended without its result`));
    });
    return done.promise;
  });
}
