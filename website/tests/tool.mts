// The root page's tool in headless Chrome, driven through DevTools, for each tool's tests.
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { serve, UNTIL } from "./browser.mts";
import { type Event, evaluate, type Send, withPage } from "./library.mts";

const CORPUS = resolve(import.meta.dirname, "..", "..", "tests", "corpus");
/** For one test, which starts Chrome once or twice. */
const LIMIT = 60_000;
const PRESSES = 80;
const WINDOW = { deviceScaleFactor: 1, height: 1000, mobile: false, width: 1360 };

const KEYS = {
  delete: { code: "Delete", key: "Delete", windowsVirtualKeyCode: 46 },
  end: { code: "End", key: "End", windowsVirtualKeyCode: 35 },
  down: { code: "ArrowDown", key: "ArrowDown", windowsVirtualKeyCode: 40 },
  enter: { code: "Enter", key: "Enter", text: "\r", windowsVirtualKeyCode: 13 },
  escape: { code: "Escape", key: "Escape", windowsVirtualKeyCode: 27 },
  left: { code: "ArrowLeft", key: "ArrowLeft", windowsVirtualKeyCode: 37 },
  right: { code: "ArrowRight", key: "ArrowRight", windowsVirtualKeyCode: 39 },
  space: { code: "Space", key: " ", text: " ", windowsVirtualKeyCode: 32 },
  tab: { code: "Tab", key: "Tab", windowsVirtualKeyCode: 9 },
};
type Key = keyof typeof KEYS;

/** Page script: `named`, which waits for a visible, enabled element of `role` by its accessible name. */
const NAMED = `const nameOf = (element) =>
  (element.getAttribute("aria-label") ?? element.labels?.[0]?.textContent ?? element.textContent).trim();
const SELECTORS = {
  button: "button:not([role]), [role=button]",
  option: "[role=option]",
  tab: "[role=tab]",
};
const named = (role, name) =>
  until("the " + role + " " + name, () =>
    [...document.querySelectorAll(SELECTORS[role])].find(
      (found) =>
        nameOf(found) === name && !found.matches(":disabled, [aria-disabled=true]") && found.checkVisibility(),
    ),
  );`;

interface Point {
  readonly x: number;
  readonly y: number;
}

/** A page of a PDF, as the library reads it. */
interface PdfPage {
  /** Its content stream; empty if it has none. */
  readonly content: string;
  readonly rotation: number;
  /** The width and height of its CropBox. */
  readonly size: readonly number[];
}

/** The path of a file of tests/corpus. */
function corpus(...path: string[]): string {
  return join(CORPUS, ...path);
}

class ToolPage {
  readonly #directory: string;
  readonly #downloads: AsyncIterator<string>;
  readonly #send: Send;

  constructor(send: Send, directory: string, downloads: AsyncIterator<string>) {
    this.#send = send;
    this.#directory = directory;
    this.#downloads = downloads;
  }

  /** Runs page script, which may use `until` and `named`. */
  async run(script: string): Promise<unknown> {
    return await evaluate(this.#send, `(async () => {\n${UNTIL}\n${NAMED}\n${script}\n})()`);
  }

  /** What page expression `found` gives once it is `expected` or time runs out. */
  async settled(found: string, expected: unknown): Promise<unknown> {
    return await this.run(`let found;
await until("it", () => {
  found = ${found};
  return JSON.stringify(found) === ${JSON.stringify(JSON.stringify(expected))};
}).catch(() => undefined);
return found;`);
  }

  /** Chooses files in the page's file input. */
  async choose(...paths: string[]): Promise<void> {
    await this.run('await until("a file input", () => document.querySelector("input[type=file]"));');
    const { result: input } = await this.#send("Runtime.evaluate", {
      expression: 'document.querySelector("input[type=file]")',
    });
    await this.#send("DOM.setFileInputFiles", { files: paths, objectId: input?.objectId });
  }

  /** Drops the file at `path` on the middle of `main`, as a user does: only where a dragover accepts it. */
  async drop(path: string): Promise<void> {
    await this.run('await until("a file input", () => document.querySelector("input[type=file]"));');
    const at = await this.#middle('document.querySelector("main")');
    const data = { dragOperationsMask: 1, files: [path], items: [] };
    await this.#send("Input.dispatchDragEvent", { ...at, data, type: "dragEnter" });
    await this.#send("Input.dispatchDragEvent", { ...at, data, type: "dragOver" });
    await this.#send("Input.dispatchDragEvent", { ...at, data, type: "drop" });
  }

  async #middle(element: string): Promise<Point> {
    return (await this.run(`const box = (${element}).getBoundingClientRect();
return { x: box.x + box.width / 2, y: box.y + box.height / 2 };`)) as Point;
  }

  async #mouse(type: string, at: Point, clickCount = 1): Promise<void> {
    await this.#send("Input.dispatchMouseEvent", { ...at, button: "left", clickCount, type });
  }

  /** Moves the mouse to the middle of what page expression `element` gives. */
  async hover(element: string): Promise<void> {
    await this.#send("Input.dispatchMouseEvent", { ...(await this.#middle(element)), type: "mouseMoved" });
  }

  /** Drags the option `name` to `by` of its widths right of its middle. */
  async drag(name: string, by: number): Promise<void> {
    const option = `await named("option", ${JSON.stringify(name)})`;
    const from = await this.#middle(option);
    const width = (await this.run(`return (${option}).offsetWidth;`)) as number;
    const to = { x: from.x + by * width, y: from.y };
    await this.#mouse("mousePressed", from);
    await this.#mouse("mouseMoved", { x: (from.x + to.x) / 2, y: from.y });
    await this.#mouse("mouseMoved", to);
    await this.#mouse("mouseReleased", to);
    // Until a task after the drop, UI SDK swallows a click that no press precedes, as `click` makes.
    await this.run("await new Promise((done) => setTimeout(done));");
  }

  /** Clicks the button, option or tab `name`, once enabled. */
  async click(name: string, role: "button" | "option" | "tab" = "button"): Promise<void> {
    await this.run(`(await named(${JSON.stringify(role)}, ${JSON.stringify(name)})).click();`);
  }

  /** Double-clicks the option `name` with the mouse. */
  async doubleClick(name: string): Promise<void> {
    const at = await this.#middle(`await named("option", ${JSON.stringify(name)})`);
    for (const count of [1, 2]) {
      await this.#mouse("mousePressed", at, count);
      await this.#mouse("mouseReleased", at, count);
    }
  }

  /** Makes the window `width` pixels wide. */
  async resize(width: number): Promise<void> {
    await this.#send("Emulation.setDeviceMetricsOverride", { ...WINDOW, width });
  }

  /** Drags the mouse over what page expression `element` gives; `from` and `to` are fractions of its size. */
  async sweep(element: string, from: Point, to: Point): Promise<void> {
    const [start, end] = (await this.run(`const box = (${element}).getBoundingClientRect();
return ${JSON.stringify([from, to])}.map(({ x, y }) => ({ x: box.x + x * box.width, y: box.y + y * box.height }));`)) as [
      Point,
      Point,
    ];
    await this.#mouse("mousePressed", start);
    await this.#mouse("mouseMoved", { x: (start.x + end.x) / 2, y: (start.y + end.y) / 2 });
    await this.#mouse("mouseMoved", end);
    await this.#mouse("mouseReleased", end);
    // As in `drag`.
    await this.run("await new Promise((done) => setTimeout(done));");
  }

  /** As `sweep`, but the page scrolls down by `by` pixels halfway and the mouse then goes to where `to` has moved. */
  async sweepScrolled(element: string, from: Point, to: Point, by: number): Promise<void> {
    const places = `const box = (${element}).getBoundingClientRect();
return ${JSON.stringify([from, to])}.map(({ x, y }) => ({ x: box.x + x * box.width, y: box.y + y * box.height }));`;
    const [start, end] = (await this.run(places)) as [Point, Point];
    await this.#mouse("mousePressed", start);
    await this.#mouse("mouseMoved", { x: (start.x + end.x) / 2, y: (start.y + end.y) / 2 });
    await this.run(`document.body.style.paddingBottom = "100vh";
const before = scrollY;
scrollBy({ behavior: "instant", top: ${by} });
await until("a scroll", () => scrollY === before + ${by});`);
    const [, moved] = (await this.run(places)) as [Point, Point];
    await this.#mouse("mouseMoved", moved);
    await this.#mouse("mouseReleased", moved);
  }

  /** Fails the page's requests for `urls`, patterns where `*` is anything, until called again. */
  async block(...urls: string[]): Promise<void> {
    await this.#send("Network.enable", {});
    await this.#send("Network.setBlockedURLs", { urls });
  }

  /** Has the browser report `value` for the media feature `name`. */
  async emulate(name: string, value: string): Promise<void> {
    await this.#send("Emulation.setEmulatedMedia", { features: [{ name, value }] });
  }

  async type(text: string): Promise<void> {
    await this.#send("Input.insertText", { text });
  }

  /** Replaces the text of the input `name`, once it shows, and keeps the focus on it. */
  async fill(name: string, text: string): Promise<void> {
    await this.run(`(await until(${JSON.stringify(name)}, () =>
  [...document.querySelectorAll("input")].find((input) => input.checkVisibility() && nameOf(input) === ${JSON.stringify(name)}),
)).select();`);
    await this.type(text);
  }

  /** Checks the radio `name`, once it shows. */
  async check(name: string): Promise<void> {
    await this.run(`(await until(${JSON.stringify(name)}, () =>
  [...document.querySelectorAll("[role=radio]")].find((radio) => radio.checkVisibility() && nameOf(radio) === ${JSON.stringify(name)}),
)).click();`);
  }

  async press(key: Key): Promise<void> {
    await this.#send("Input.dispatchKeyEvent", { ...KEYS[key], type: "keyDown" });
    await this.#send("Input.dispatchKeyEvent", { ...KEYS[key], type: "keyUp" });
  }

  /** Presses `key` with Shift. */
  async pressShifted(key: Key): Promise<void> {
    await this.#send("Input.dispatchKeyEvent", { ...KEYS[key], modifiers: 8, type: "keyDown" });
    await this.#send("Input.dispatchKeyEvent", { ...KEYS[key], modifiers: 8, type: "keyUp" });
  }

  /** Presses `key` until the focus is on the element `name`. */
  async reach(name: string, key: Key = "tab", left = PRESSES): Promise<void> {
    if ((await this.run("return document.activeElement && nameOf(document.activeElement);")) === name) {
      return;
    }
    if (left === 0) {
      throw new Error(`${PRESSES} presses of ${key} do not reach ${name}`);
    }
    await this.press(key);
    await this.reach(name, key, left - 1);
  }

  /** The names in the tray, once they are `expected` or time runs out. */
  async tray(tray: "input" | "output", expected: readonly string[]): Promise<unknown> {
    return await this.settled(
      `[...document.querySelectorAll("[aria-labelledby=${tray}-tray] li .entry-name")].map((name) => name.textContent)`,
      expected,
    );
  }

  /** The bytes that clicking the button `name` downloads. */
  async download(name: string): Promise<Uint8Array> {
    await this.click(name);
    const { value } = await this.#downloads.next();
    return await readFile(join(this.#directory, String(value)));
  }

  /** The pages of the result `name`, read by the library. */
  async pages(name: string): Promise<PdfPage[]> {
    const bytes = (await this.download(`Download ${name}`)).join(",");
    return (await this.run(`const { Document, Sink, Source } = globalThis.starlightpdf;
const pdf = await Document.open(await Source.fromBytes(new Uint8Array([${bytes}])));
const count = await pdf.pageCount();
const pages = [];
for (let index = 0; index < count; index += 1) {
  const page = await pdf.page({ index });
  const id = /\\/Contents (?<number>\\d+) (?<generation>\\d+) R/u.exec(await pdf.object({ id: await page.id() }))?.groups;
  const sink = await Sink.inMemory();
  if (id) {
    const { generation, number } = id;
    await pdf.streamData(sink, { decode: true, id: { generation: Number(generation), number: Number(number) } });
  }
  const { height, width } = await page.boundary();
  pages.push({
    content: new TextDecoder().decode(await sink.takeBytes()).trim(),
    rotation: await page.rotation(),
    size: [width, height],
  });
}
return pages;`)) as PdfPage[];
  }

  /** What page script gives, with `pdf` the result `name`, opened strictly. */
  async read(name: string, script: string): Promise<unknown> {
    const bytes = (await this.download(`Download ${name}`)).join(",");
    return await this.run(`const { Document, Sink, Source } = globalThis.starlightpdf;
const pdf = await Document.open(await Source.fromBytes(new Uint8Array([${bytes}])), null, { strict: true });
${script}`);
  }

  /** Opens the document that page script makes as `pdf`, as the input `name`; gives its size in bytes. */
  async give(name: string, script: string): Promise<number> {
    return (await this.run(`const { Document, Sink, Source } = globalThis.starlightpdf;
${script}
const sink = await Sink.inMemory();
await pdf.save(sink);
const bytes = await sink.takeBytes();
const files = new DataTransfer();
files.items.add(new File([bytes], ${JSON.stringify(name)}));
const input = await until("a file input", () => document.querySelector("input[type=file]"));
input.files = files.files;
input.dispatchEvent(new Event("change", { bubbles: true }));
return bytes.length;`)) as number;
  }
}

interface Told {
  readonly args?: readonly { readonly description?: string; readonly value?: unknown }[];
  readonly exceptionDetails?: { readonly exception?: { readonly description?: string }; readonly text: string };
  readonly type?: string;
}

/** The text of a DevTools event if it is a console warning or error, or an uncaught exception. */
function problemOf({ method, params }: Event): string | null {
  const { args = [], exceptionDetails: thrown, type = "" }: Told = params ?? {};
  if (method === "Runtime.exceptionThrown") {
    return thrown?.exception?.description ?? String(thrown?.text);
  }
  if (method === "Runtime.consoleAPICalled" && ["assert", "error", "warning"].includes(type)) {
    return args.map(({ description, value }) => description ?? String(value)).join(" ");
  }
  return null;
}

/** Runs `use` on the page at `url`, hydrated and its library loaded; gives what `problemOf` finds meanwhile. */
async function onToolAt(url: string, use: (page: ToolPage) => Promise<void>): Promise<string[]> {
  const directory = await mkdtemp(join(tmpdir(), "starlightpdf-downloads-"));
  const { readable, writable } = new TransformStream<string, string>(undefined, undefined, { highWaterMark: 9 });
  const writer = writable.getWriter();
  const problems: string[] = [];
  try {
    await withPage(
      url,
      async (send, browser) => {
        // Names each download by its guid.
        await browser("Browser.setDownloadBehavior", {
          behavior: "allowAndName",
          downloadPath: directory,
          eventsEnabled: true,
        });
        await send("Runtime.enable", {});
        await send("Emulation.setDeviceMetricsOverride", WINDOW);
        const page = new ToolPage(send, directory, readable.values());
        await page.run(`await started({ contentWindow: window });
await until("globalThis.starlightpdf", () => globalThis.starlightpdf);`);
        await use(page);
      },
      (event) => {
        const { guid, state } = event.params ?? {};
        if (event.method === "Browser.downloadProgress" && state === "completed") {
          writer.write(String(guid)).catch(() => undefined);
        }
        const problem = problemOf(event);
        if (problem !== null) {
          problems.push(problem);
        }
      },
    );
  } finally {
    await rm(directory, { force: true, maxRetries: 10, recursive: true });
  }
  return problems;
}

/** Runs `use` on the built root page at `hash`. */
async function onTool(hash: string, use: (page: ToolPage) => Promise<void>): Promise<void> {
  const site = await serve("");
  try {
    await onToolAt(`${site.origin}/${hash}`, use);
  } finally {
    await site.close();
  }
}

export { corpus, LIMIT, onTool, onToolAt, type PdfPage, type Point, type ToolPage };
