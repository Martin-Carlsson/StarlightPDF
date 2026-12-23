// The library on a page opened top-level, as only such a page's own headers isolate it, run through Chrome's DevTools on
// the module the page sets as globalThis.starlightpdf.
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { UNTIL, withChrome } from "./browser.mts";

const PDF = resolve(import.meta.dirname, "..", "..", "tests", "corpus", "insert", "target.pdf");
/** Errors of a script whose page navigated: to its URL at first, and as Vite reloads it on finding a dependency late. */
const NAVIGATED = /context|navigated/u;

interface Reply {
  readonly error?: { readonly message: string };
  readonly id?: number;
  readonly result?: {
    readonly exceptionDetails?: { readonly exception?: { readonly description?: string }; readonly text: string };
    readonly result?: { readonly value?: unknown };
    readonly targetId?: string;
  };
}

/** The reply to one DevTools command sent to `address`. */
async function command(address: string, method: string, params: Record<string, unknown>): Promise<Reply> {
  const socket = new WebSocket(address);
  try {
    return await new Promise<Reply>((done, fail) => {
      socket.addEventListener("open", () => {
        socket.send(JSON.stringify({ id: 1, method, params }));
      });
      socket.addEventListener("message", ({ data }) => {
        const reply = JSON.parse(String(data)) as Reply;
        if (reply.id === 1) {
          done(reply);
        }
      });
      socket.addEventListener("close", () => {
        fail(new Error(`DevTools closed ${address} before it answered ${method}`));
      });
    });
  } finally {
    socket.close();
  }
}

/** What `expression`'s promise gives on the page at DevTools `address`, run again if the page navigates meanwhile. */
async function evaluate(address: string, expression: string): Promise<unknown> {
  const { error, result } = await command(address, "Runtime.evaluate", {
    awaitPromise: true,
    expression,
    returnByValue: true,
  });
  if (error !== undefined) {
    if (NAVIGATED.test(error.message)) {
      return evaluate(address, expression);
    }
    throw new Error(error.message);
  }
  const { exceptionDetails: thrown } = result ?? {};
  if (thrown !== undefined) {
    throw new Error(thrown.exception?.description ?? thrown.text);
  }
  return result?.result?.value;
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
  return withChrome("--remote-debugging-port=0", async (devtools) => {
    const address = await devtools;
    const { result } = await command(address, "Target.createTarget", { url });
    return evaluate(new URL(`/devtools/page/${result?.targetId}`, address).href, expression);
  });
}

/** Page 1 rendered to PNG at `url`: its first 8 bytes, and its size as the browser decodes it. */
export async function render(url: string): Promise<unknown> {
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
export const SAVED = { header: "%PDF-", reported: true };

/** Saves with a progress callback on the main thread at `url`. */
export async function save(url: string): Promise<unknown> {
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
