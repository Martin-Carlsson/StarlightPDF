// One part of the conformance suite in a worker thread; the thread that started it prints the positions.
import { once } from "node:events";
import { appendFile } from "node:fs/promises";
import { parentPort, workerData } from "node:worker_threads";
import type { Api } from "./api.mts";
import { node } from "./conformance.mts";
import { type Case, type Environment, runPart } from "./runner.mjs";

const { cases, digests, loader }: { cases: Case[]; digests?: string; loader: string } = workerData;
const { api }: { readonly api: Api } = await import(loader);
const environment: Environment = {
  ...node(api),
  // Printed before it is answered, so before the case runs.
  announce: async (position) => {
    parentPort.postMessage(position);
    await once(parentPort, "message");
  },
  ...(digests === undefined ? {} : { digest: async (line: string) => appendFile(digests, line) }),
};
parentPort.postMessage(await runPart(api, environment, cases));
