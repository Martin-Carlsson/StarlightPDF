// The library on a page opened top-level, as only such a page's own headers isolate it, run through Chrome's DevTools on
// the module the page sets as globalThis.starlightpdf.
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { UNTIL, withChrome } from "./browser.mts";

const PDF = resolve(import.meta.dirname, "..", "..", "tests", "corpus", "insert", "target.pdf");
/** Errors of a script whose page navigated: to its URL at first, and as Vite reloads it on finding a dependency late. */
const NAVIGATED = /context|navigated/u;

interface Result {
  readonly exceptionDetails?: { readonly exception?: { readonly description?: string }; readonly text: string };
  readonly result?: { readonly objectId?: string; readonly value?: unknown };
  readonly targetId?: string;
}

interface Reply {
  readonly error?: { readonly message: string };
  readonly id?: number;
  readonly result?: Result;
}

/** What a page script throws. */
class PageError extends Error {}

interface Event {
  readonly method?: string;
  readonly params?: Record<string, unknown>;
  /** Of the worker it is from. */
  readonly sessionId?: string;
}

/** The result of a DevTools command, for the worker with that session if given. */
type SendTo = (method: string, params: Record<string, unknown>, sessionId?: string) => Promise<Result>;

/** Gives the result of a DevTools command. */
type Send = (method: string, params: Record<string, unknown>) => Promise<Result>;

/** What `use` gives, connected to DevTools at `address`; `heard` gets each event. */
async function connected<T>(
  address: string,
  use: (send: SendTo) => Promise<T>,
  heard: (event: Event) => void = () => undefined,
): Promise<T> {
  const socket = new WebSocket(address);
  const waiting = new Map<number, (reply: Reply) => void>();
  const opened = Promise.withResolvers<void>();
  const closed = Promise.withResolvers<never>();
  closed.promise.catch(() => undefined);
  let id = 0;
  socket.addEventListener("open", () => {
    opened.resolve();
  });
  socket.addEventListener("message", ({ data }) => {
    const message = JSON.parse(String(data)) as Event & Reply;
    if (message.id === undefined) {
      heard(message);
    } else {
      waiting.get(message.id)?.(message);
      waiting.delete(message.id);
    }
  });
  socket.addEventListener("close", () => {
    closed.reject(new Error(`DevTools closed ${address}`));
  });
  try {
    await Promise.race([opened.promise, closed.promise]);
    return await use(async (method, params, sessionId) => {
      id += 1;
      const reply = Promise.withResolvers<Reply>();
      waiting.set(id, reply.resolve);
      socket.send(JSON.stringify({ id, method, params, sessionId }));
      const { error, result } = await Promise.race([reply.promise, closed.promise]);
      if (error !== undefined) {
        throw new Error(`${method}: ${error.message}`);
      }
      return result ?? {};
    });
  } finally {
    socket.close();
  }
}

/** What `expression`'s promise gives on the page `send` reaches, run again if the page navigates meanwhile. */
async function evaluate(send: Send, expression: string): Promise<unknown> {
  try {
    const { exceptionDetails: thrown, result } = await send("Runtime.evaluate", {
      awaitPromise: true,
      expression,
      returnByValue: true,
    });
    if (thrown === undefined) {
      return result?.value;
    }
    throw new PageError(thrown.exception?.description ?? thrown.text);
  } catch (error) {
    if (!(error instanceof PageError) && NAVIGATED.test(String(error))) {
      return evaluate(send, expression);
    }
    throw error;
  }
}

/**
 * What `use` gives, given the DevTools of the page at `url` and of its browser; `heard` gets the events of both. `stuck` is
 * as for `withChrome`.
 */
async function withPage<T>(
  url: string,
  use: (page: SendTo, browser: SendTo) => Promise<T>,
  heard?: (event: Event) => void,
  stuck?: () => Promise<string>,
): Promise<T> {
  return await withChrome(
    "--remote-debugging-port=0",
    async (devtools) => {
      const address = await devtools;
      return connected(
        address,
        async (browser) => {
          const { targetId } = await browser("Target.createTarget", { url });
          const page = new URL(`/devtools/page/${targetId}`, address).href;
          return connected(page, (send) => use(send, browser), heard);
        },
        heard,
      );
    },
    stuck,
  );
}

/** What `run` (page script, inside an async function) returns at `url`, given `library` and `pdf`, PDF opened with it. */
async function onPage(url: string, run: string): Promise<unknown> {
  const bytes = (await readFile(PDF)).join(",");
  const expression = `(async () => {
${UNTIL}
const library = await until("globalThis.starlightpdf", () => globalThis.starlightpdf);
const pdf = await library.Document.open(await library.Source.fromBytes(new Uint8Array([${bytes}])));
${run}
})()`;
  return withPage(url, (page) => evaluate(page, expression));
}

/** Page 1 rendered to PNG at `url`: its first 8 bytes, and its size as the browser decodes it. */
async function render(url: string): Promise<unknown> {
  return await onPage(
    url,
    `const page = await pdf.page({ index: 0 });
const sink = await library.Sink.inMemory();
await page.render(sink);
const png = await sink.takeBytes();
const { height, width } = await createImageBitmap(new Blob([png], { type: "image/png" }));
return { height, signature: [...png.subarray(0, 8)], width };`,
  );
}

/** What `save` gives once a save reports progress and writes a PDF header (ISO 32000-2, 7.5.2). */
const SAVED = { header: "%PDF-", reported: true };

/** Saves with a progress callback on the main thread at `url`. */
async function save(url: string): Promise<unknown> {
  return await onPage(
    url,
    `const sink = await library.Sink.inMemory();
let reported = false;
await pdf.save(sink, () => {
  reported = true;
  return true;
});
return { header: String.fromCharCode(...(await sink.takeBytes()).subarray(0, 5)), reported };`,
  );
}

export { type Event, evaluate, render, SAVED, type Send, type SendTo, save, withPage };
