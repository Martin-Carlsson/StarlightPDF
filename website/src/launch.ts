// Files that the system opens with the app (static/manifest.webmanifest, file_handlers), on whichever page it shows.
import { ask } from "./service.ts";

/** One that cannot be read has the reason. */
export type Launched = File | { readonly error: unknown; readonly name: string };

/** Not in TypeScript's library: Web App Launch Handler API. */
interface LaunchQueue {
  readonly setConsumer: (consumer: (launch: { readonly files: readonly FileSystemFileHandle[] }) => void) => void;
}

declare global {
  var launchQueue: LaunchQueue | undefined;
}

export async function readLaunched(handles: readonly FileSystemFileHandle[]): Promise<Launched[]> {
  return await Promise.all(
    handles.map(async (handle) => await handle.getFile().catch((error: unknown) => ({ error, name: handle.name }))),
  );
}

/** What the address of the tool ends with if another page passed files on: how many. */
const PASSED = "#opened=";
/** In milliseconds: how long a service worker may take, as one that fails never answers. */
const PATIENCE = 5000;

/** What the service worker answers to `message`; null if it does not. */
async function answered<Answer>(message: unknown): Promise<Answer | null> {
  const answer = navigator.serviceWorker.ready.then(async ({ active }) =>
    active ? await ask<Answer>(active, message) : null,
  );
  const late = new Promise<null>((done) => {
    setTimeout(done, PATIENCE, null);
  });
  return await Promise.race([answer.catch(() => null), late]);
}

/** Has the service worker hold `launched` for the page that is loaded next; gives the address for that. */
export async function passOn(launched: readonly Launched[]): Promise<string> {
  await answered(launched);
  return `/${PASSED}${launched.length}`;
}

/** Goes to the tool with them: it needs a page loaded for it, as only that is isolated. */
export function passLaunched(): void {
  globalThis.launchQueue?.setConsumer(async ({ files }) => {
    if (files.length > 0) {
      location.href = await passOn(await readLaunched(files));
    }
  });
}

/** Those that another page passed on, and how many of them are lost, as the browser may stop a service worker. */
export async function passedOn(): Promise<{ readonly launched: readonly Launched[]; readonly lost: number }> {
  const count = location.hash.startsWith(PASSED) ? Number(location.hash.slice(PASSED.length)) : 0;
  if (!(count > 0)) {
    return { launched: [], lost: 0 };
  }
  const launched = (await answered<readonly Launched[]>("give the files")) ?? [];
  return { launched, lost: Math.max(0, count - launched.length) };
}
