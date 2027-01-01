// The root page's tool in headless Chrome, driven through DevTools, for its tests.
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { extname, join, resolve } from "node:path";
import { crc32 } from "node:zlib";
import { serve, UNTIL } from "./browser.mts";
import { type Event, evaluate, type SendTo, withPage } from "./library.mts";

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
  home: { code: "Home", key: "Home", windowsVirtualKeyCode: 36 },
  left: { code: "ArrowLeft", key: "ArrowLeft", windowsVirtualKeyCode: 37 },
  pageDown: { code: "PageDown", key: "PageDown", windowsVirtualKeyCode: 34 },
  pageUp: { code: "PageUp", key: "PageUp", windowsVirtualKeyCode: 33 },
  question: { code: "Slash", key: "?", text: "?", windowsVirtualKeyCode: 191 },
  r: { code: "KeyR", key: "r", windowsVirtualKeyCode: 82 },
  right: { code: "ArrowRight", key: "ArrowRight", windowsVirtualKeyCode: 39 },
  space: { code: "Space", key: " ", text: " ", windowsVirtualKeyCode: 32 },
  tab: { code: "Tab", key: "Tab", windowsVirtualKeyCode: 9 },
  up: { code: "ArrowUp", key: "ArrowUp", windowsVirtualKeyCode: 38 },
  zero: { code: "Digit0", key: "0", text: "0", windowsVirtualKeyCode: 48 },
};
type Key = keyof typeof KEYS;
const TYPES: Readonly<Record<string, string>> = {
  ".jpg": "image/jpeg",
  ".pdf": "application/pdf",
  ".png": "image/png",
};
/** Keys held, as DevTools counts them. */
const [CONTROL, COMMAND, SHIFT] = [2, 4, 8];

/** Page script: `named`, which waits for an element of `role` that a user can press, by its accessible name. */
const NAMED = `// Only a text for touch, or for a mouse, shows.
const textOf = (element) => (element.querySelector(".by-touch") ? element.innerText : element.textContent);
const nameOf = (element) =>
  (element.getAttribute("aria-label") ?? element.labels?.[0]?.textContent ?? textOf(element)).trim();
const SELECTORS = {
  button: "button:not([role]), [role=button]",
  checkbox: "[role=checkbox]",
  menuitem: "[role^=menuitem]",
  option: "[role=option]",
  switch: "[role=switch]",
};
const named = (role, name) =>
  until("the " + role + " " + name, () =>
    [...document.querySelectorAll(SELECTORS[role])].find(
      (found) =>
        nameOf(found) === name &&
        // A sheet that is closing still shows, but takes nothing.
        !found.matches(":disabled, [aria-disabled=true], [data-closed][inert] *") &&
        found.checkVisibility(),
    ),
  );`;

/** The files on the desk: the name of each and what screen readers hear of its pages. */
const DESK = `[...document.querySelectorAll(".tray")].map((tray) => [
  nameOf(tray),
  ...[...tray.querySelectorAll("[role=option]")].map(nameOf),
])`;

type Role = "button" | "checkbox" | "menuitem" | "option" | "switch";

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

type Matrix = readonly [number, number, number, number, number, number];

const COMMENT = /%.*/gu;
const SPACES = /\s+/u;
const PLACING = /(?<matrix>(?:-?[\d.]+\s+){6})cm\b|\b(?<operator>q|Q|Do)\b/gu;

/**
 * Where `content` puts each XObject that it paints, whatever its other operators: all matrices in force at the `Do`, as
 * one (ISO 32000-2:2020, 8.3.4, 8.4.2).
 */
function placesOf(content: string): Matrix[] {
  const places: Matrix[] = [];
  const saved: Matrix[] = [];
  let now: Matrix = [1, 0, 0, 1, 0, 0];
  for (const { groups } of content.replaceAll(COMMENT, "").matchAll(PLACING)) {
    const { matrix, operator } = groups ?? {};
    if (operator === "q") {
      saved.push(now);
    } else if (operator === "Q") {
      now = saved.pop() ?? now;
    } else if (operator === "Do") {
      places.push(now);
    } else {
      const [a = 0, b = 0, c = 0, d = 0, e = 0, f = 0] = matrix?.trim().split(SPACES).map(Number) ?? [];
      const [g, h, i, j, k, l] = now;
      now = [a * g + b * i, a * h + b * j, c * g + d * i, c * h + d * j, e * g + f * i + k, e * h + f * j + l];
    }
  }
  return places;
}

/** Page expression for a page, by the name of its file and its number. */
function pageOf(file: string, number: number): string {
  return `document.querySelector(${JSON.stringify(`.tray[aria-label="${file}"] [role=option]:nth-child(${number})`)})`;
}

/** Page expression for what the tray of `file` has at `selector`. */
function inTray(file: string, selector: string): string {
  return `document.querySelector(${JSON.stringify(`.tray[aria-label="${file}"] ${selector}`)})`;
}

const SWIPE_STEPS = 10;
const MIDDLE: Point = { x: 0.5, y: 0.5 };

/** The name of the file at `path`. */
function fileName(path: string): string {
  return path.slice(path.lastIndexOf("/") + 1);
}

/** The path of a file of tests/corpus. */
function corpus(...path: string[]): string {
  return join(CORPUS, ...path);
}

/**
 * Page script, to run before the page's own: a stand-in for how Chrome gives a page the files it is opened with. What is
 * given before the page takes any, such as `globalThis.waiting`, waits. `launch` opens some, by name, all with what the
 * file at `path` has but `gone.pdf`, which cannot be read.
 */
async function launching(path: string): Promise<string> {
  return `const file = (name) => ({
  name,
  getFile: async () => {
    if (name === "gone.pdf") {
      throw new DOMException("It is gone", "NotFoundError");
    }
    return new File([new Uint8Array([${(await readFile(path)).join(",")}])], name);
  },
});
Object.defineProperty(globalThis, "launchQueue", {
  value: {
    setConsumer(consumer) {
      globalThis.launch = (...names) => consumer({ files: names.map(file) });
      if (globalThis.waiting) {
        globalThis.launch(...globalThis.waiting);
      }
    },
  },
});`;
}

function expectAt(view: DataView, at: number, value: number): void {
  if (view.getUint32(at, true) !== value) {
    throw new Error(`The ZIP does not have ${value} at ${at}`);
  }
}

/** The names and contents of a ZIP's stored files, as its central directory has them (APPNOTE 6.3.10, 4.3). */
function unzip(bytes: Uint8Array): Map<string, Uint8Array> {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const end = bytes.length - 22;
  expectAt(view, end, 0x06_05_4b_50);
  const files = new Map<string, Uint8Array>();
  let at = view.getUint32(end + 16, true);
  for (let left = view.getUint16(end + 10, true); left > 0; left -= 1) {
    const local = view.getUint32(at + 42, true);
    const nameEnd = at + 46 + view.getUint16(at + 28, true);
    const from = local + 30 + view.getUint16(local + 26, true) + view.getUint16(local + 28, true);
    const file = bytes.slice(from, from + view.getUint32(at + 20, true));
    expectAt(view, at, 0x02_01_4b_50);
    expectAt(view, at + 16, crc32(file));
    expectAt(view, local, 0x04_03_4b_50);
    files.set(new TextDecoder().decode(bytes.subarray(at + 46, nameEnd)), file);
    at = nameEnd;
  }
  return files;
}

/** Page script: what the page shows, for a test that is stuck. */
const SHOWN = `const text = (found) => found?.textContent.trim().replace(/\\s+/gu, " ");
return {
  address: location.href,
  dialogs: [...document.querySelectorAll("[role=dialog], [role=alertdialog], [data-slot=toast]")].map(text),
  display: text(document.querySelector(".display")),
  trays: [...document.querySelectorAll(".tray")].map((tray) => [tray, ...tray.querySelectorAll("[role=option]")].map(nameOf)),
  visibility: document.visibilityState,
};`;
/** In milliseconds: how long a page that is stuck may take to say what it shows. */
const STUCK = 3000;

/** Page script: makes `count` JPEG files of 4000 by 3000 pixels for `ADD_PHOTOS`, each of its own shapes and grain. */
function photos(count: number): string {
  return `globalThis.photos = [];
for (let number = 1; number <= ${count}; number += 1) {
  const canvas = new OffscreenCanvas(4000, 3000);
  const context = canvas.getContext("2d");
  let state = number;
  const next = (limit) => {
    state = (state * 48271) % 2147483647;
    return state % limit;
  };
  for (let left = 4000; left > 0; left -= 1) {
    context.fillStyle = "rgb(" + [next(256), next(256), next(256)].join() + ")";
    context.fillRect(next(4000), next(3000), next(400), next(400));
  }
  // As a camera's, which makes encoding slow: of any colour, hardly opaque.
  const grain = new OffscreenCanvas(4000, 250);
  const pixels = new ImageData(4000, 250);
  new Uint32Array(pixels.data.buffer).forEach((_, at, all) => {
    all[at] = 0x02000000 + next(0x1000000);
  });
  grain.getContext("2d").putImageData(pixels, 0, 0);
  context.fillStyle = context.createPattern(grain, "repeat");
  context.fillRect(0, 0, 4000, 3000);
  const blob = await canvas.convertToBlob({ type: "image/jpeg" });
  globalThis.photos.push(new File([blob], "photo-" + number + ".jpg", { type: blob.type }));
}`;
}

/** Page script: adds the files that `photos` made, all at once. */
const ADD_PHOTOS = `const files = new DataTransfer();
for (const photo of globalThis.photos) {
  files.items.add(photo);
}
const input = await until("a file input", () => document.querySelector("input[type=file]"));
input.files = files.files;
input.dispatchEvent(new Event("change", { bubbles: true }));`;

/** Page script: a stand-in for a page that is never idle, on whose own thread Chrome puts off making these images. */
const NEVER_IDLE = `OffscreenCanvas.prototype.convertToBlob = () => new Promise(() => undefined);
HTMLCanvasElement.prototype.toBlob = () => undefined;`;

class ToolPage {
  readonly #directory: string;
  readonly #downloads: AsyncIterator<string>;
  readonly #send: SendTo;
  readonly #workers: readonly Worker[];
  /** Whether it leaves the page when the browser asks first. */
  leaves = true;
  /** What was asked of the page last: a DevTools command, or page script. */
  #last = "";

  constructor(send: SendTo, directory: string, downloads: AsyncIterator<string>, workers: readonly Worker[]) {
    this.#send = async (method, params, sessionId) => {
      this.#last = method === "Runtime.evaluate" ? this.#last : `${method} ${JSON.stringify(params)}`;
      return await send(method, params, sessionId);
    };
    this.#workers = workers;
    this.#directory = directory;
    this.#downloads = downloads;
  }

  /** Where a test is that takes too long: what it waits for, what the page shows, and the path of a picture of that. */
  async stuck(): Promise<string> {
    const last = this.#last;
    const picture = join(tmpdir(), `starlightpdf-stuck-${crypto.randomUUID()}.png`);
    const silent = new Promise<string>((done) => {
      setTimeout(() => {
        done("no answer");
      }, STUCK);
    });
    const shown = this.run(SHOWN).then((found) => JSON.stringify(found), String);
    // A page behind another draws nothing.
    const drawn = this.#send("Page.captureScreenshot", {}).then(async (found) => {
      const { data = "" } = found as { data?: string };
      await writeFile(
        picture,
        Uint8Array.from(atob(data), (byte) => byte.charCodeAt(0)),
      );
      return picture;
    }, String);
    const [page, path] = await Promise.all([Promise.race([shown, silent]), Promise.race([drawn, silent])]);
    return `it waits for:\n${last}\nthe page: ${page}\na picture: ${path}`;
  }

  /** Has pages run `script` before their own, until what this gives is called. */
  async #before(script: string): Promise<() => Promise<void>> {
    const { identifier } = (await this.#send("Page.addScriptToEvaluateOnNewDocument", { source: script })) as {
      identifier?: string;
    };
    return async () => {
      await this.#send("Page.removeScriptToEvaluateOnNewDocument", { identifier }).catch((error: unknown) => {
        // It goes with its process, if the page loaded itself again in another.
        if (!String(error).includes("Script not found")) {
          throw error;
        }
      });
    };
  }

  /** Loads the page again, after `first`, page script that runs before its own; its library too if that `works`. */
  async reload(first = "", works = true): Promise<void> {
    await this.#send("Page.enable", {});
    const remove = await this.#before(first);
    await this.run("globalThis.old = true;");
    await this.#send("Page.reload", {});
    await this.run(`await until("another page", () => !globalThis.old);
await started({ contentWindow: window });
${works ? 'await until("globalThis.starlightpdf", () => globalThis.starlightpdf);' : ""}`);
    await remove();
  }

  /** Waits until all that is on the desk is on the device, with the list of its files, which is written last. */
  async remembered(): Promise<void> {
    await this.run('await until("the files to be remembered", () => document.querySelector(".kept"));');
  }

  /** Goes to `path` of the site, or an address, as by typing it, with `first` run before the page's own script. */
  async visit(path: string, first = ""): Promise<void> {
    await this.#send("Page.enable", {});
    const remove = await this.#before(first);
    const origin = await this.run("globalThis.old = true;\nreturn location.origin;");
    await this.#send("Page.navigate", { url: URL.canParse(path) ? path : `${origin}${path}` });
    await this.run(`await until("another page", () => !globalThis.old);
await started({ contentWindow: window });`);
    await remove();
  }

  /** Gives the page's site room for `bytes` on the device. */
  async limit(bytes: number): Promise<void> {
    const origin = await this.run("return location.origin;");
    await this.#send("Storage.overrideQuotaForOrigin", { origin, quotaSize: bytes });
  }

  /** Runs `script` in the worker of `type` that started last; only if what is asked of a network is listened to. */
  async runInWorker(script: string, type: "service_worker" | "worker" = "worker"): Promise<unknown> {
    const worker = this.#workers.findLast((found) => found.type === type);
    if (!worker) {
      throw new Error(`no ${type} is listened to`);
    }
    return await evaluate(
      async (method, params) => worker.send(method, params, worker.session),
      `(async () => {\n${script}\n})()`,
    );
  }

  /** Runs page script, which may use `until` and `named`. */
  async run(script: string): Promise<unknown> {
    this.#last = script;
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

  /** Drops the files at `files` on what page expression `target` gives, as a user does: only where a dragover accepts them. */
  async drop(files: readonly string[], target = 'document.querySelector("main")'): Promise<void> {
    await this.run('await until("a file input", () => document.querySelector("input[type=file]"));');
    await this.dragOver(files, target);
    await this.letGo(files, target);
  }

  /** Lets go of the files at `files`, which `dragOver` holds, over what page expression `target` gives. */
  async letGo(files: readonly string[], target: string): Promise<void> {
    const data = { dragOperationsMask: 1, files, items: [] };
    await this.#send("Input.dispatchDragEvent", { ...(await this.#point(target)), data, type: "drop" });
  }

  /** Where a fraction `at` of the size of what page expression `element` gives is in the window. */
  async #point(element: string, at: Point = MIDDLE): Promise<Point> {
    return (await this.run(`const box = (${element}).getBoundingClientRect();
return { x: box.x + ${at.x} * box.width, y: box.y + ${at.y} * box.height };`)) as Point;
  }

  async #mouse(type: string, at: Point, clickCount = 1): Promise<void> {
    await this.#send("Input.dispatchMouseEvent", { ...at, button: "left", clickCount, type });
  }

  /** Moves the mouse to a fraction `at` of the size of what page expression `element` gives. */
  async hover(element: string, at?: Point): Promise<void> {
    await this.#send("Input.dispatchMouseEvent", { ...(await this.#point(element, at)), type: "mouseMoved" });
  }

  /**
   * Drags the files at `files` over a fraction `at` of the size of what page expression `target` gives, without dropping
   * them; `types` are the events sent.
   */
  async dragOver(
    files: readonly string[],
    target: string,
    at?: Point,
    types: readonly ("dragEnter" | "dragOver")[] = ["dragEnter", "dragOver"],
  ): Promise<void> {
    const place = await this.#point(target, at);
    const items = files.map((file) => ({ data: "", mimeType: TYPES[extname(file)] ?? "text/plain" }));
    const data = { dragOperationsMask: 1, files, items };
    for (const type of types) {
      await this.#send("Input.dispatchDragEvent", { ...place, data, type });
    }
  }

  /** Drags what page expression `from` gives to a fraction `at` of the size of what `to` gives. */
  async drag(from: string, to: string, at: Point = MIDDLE): Promise<void> {
    const end = await this.carry(from, to, at);
    await this.#mouse("mouseReleased", end);
    // Until a task after the drop, UI SDK swallows a click that no press precedes, as `click` makes.
    await this.run("await new Promise((done) => setTimeout(done));");
  }

  /** Lets go of what `carry` holds. */
  async release(at: Point): Promise<void> {
    await this.#mouse("mouseReleased", at);
    await this.run("await new Promise((done) => setTimeout(done));");
  }

  /** As `drag`, without letting go; gives where the mouse is. */
  async carry(from: string, to: string, at: Point): Promise<Point> {
    const start = await this.#point(from);
    const end = await this.#point(to, at);
    await this.#mouse("mousePressed", start);
    await this.#mouse("mouseMoved", { x: (start.x + end.x) / 2, y: (start.y + end.y) / 2 });
    await this.#mouse("mouseMoved", end);
    return end;
  }

  /** Waits until the dialog around what page expression `element` gives rests and the mouse reaches that element. */
  async rested(element: string): Promise<void> {
    // A drawer whose code still loads does not move either; one opened by touch keeps animations tied to its scrolling.
    await this.run(`await until("the dialog to rest", () => {
  const found = ${element};
  const { height, width, x, y } = found?.getBoundingClientRect() ?? {};
  return found?.closest("[role=dialog]").getAnimations().every(({ timeline }) => timeline !== document.timeline) &&
    found.contains(document.elementFromPoint(x + width / 2, y + height / 2));
});`);
  }

  /** Draws a finger from the middle of what page expression `element` gives, by `by` pixels. */
  async swipe(element: string, by: Point): Promise<void> {
    // First, as what a touch screen gets may be elsewhere.
    await this.#send("Emulation.setTouchEmulationEnabled", { enabled: true });
    const start = await this.#point(element);
    await this.#send("Input.dispatchTouchEvent", { touchPoints: [start], type: "touchStart" });
    for (let step = 1; step <= SWIPE_STEPS; step += 1) {
      const [x, y] = [start.x + (by.x * step) / SWIPE_STEPS, start.y + (by.y * step) / SWIPE_STEPS];
      await this.#send("Input.dispatchTouchEvent", { touchPoints: [{ x, y }], type: "touchMove" });
      await this.run("await new Promise(requestAnimationFrame);");
    }
    await this.#send("Input.dispatchTouchEvent", { touchPoints: [], type: "touchEnd" });
    await this.#send("Emulation.setTouchEmulationEnabled", { enabled: false });
  }

  /** Clicks what has `role` and `name`, once enabled. */
  async click(name: string, role: Role = "button"): Promise<void> {
    await this.run(`(await named(${JSON.stringify(role)}, ${JSON.stringify(name)})).click();`);
  }

  /** Clicks a page, by the name of its file and its number, holding the keys of `held`. */
  async pick(file: string, number: number, held: "ctrlKey" | "none" | "shiftKey" = "none"): Promise<void> {
    await this.run(`const page = await until("page ${number}", () => ${pageOf(file, number)});
page.focus();
page.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, ${held}: true }));`);
  }

  /** The files on the desk once they are `expected` or time runs out, the name of each then its pages; and `expected`. */
  async desk(...expected: readonly (readonly string[])[]): Promise<[found: unknown, expected: unknown]> {
    return [await this.settled(DESK, expected), expected];
  }

  /** The two lines of the display once they are `expected` or time runs out, and `expected`. */
  async display(...expected: readonly [target: string, status: string]): Promise<[found: unknown, expected: unknown]> {
    return [
      await this.settled(
        '[...document.querySelectorAll(".display-text > span")].map((line) => line.textContent.trim())',
        expected,
      ),
      expected,
    ];
  }

  /** Double-clicks what page expression `element` gives with the mouse. */
  async doubleClick(element: string): Promise<void> {
    const at = await this.#point(element);
    for (const count of [1, 2]) {
      await this.#mouse("mousePressed", at, count);
      await this.#mouse("mouseReleased", at, count);
    }
  }

  /** Makes the window `width` pixels wide. */
  async resize(width: number, height = WINDOW.height): Promise<void> {
    await this.#send("Emulation.setDeviceMetricsOverride", { ...WINDOW, height, width });
    // The styles are for it already, but scripts hear of it only as the next frame is drawn (HTML, "update the rendering").
    await this.run("await new Promise(requestAnimationFrame);");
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

  /** As `sweep`, but halfway the wheel turns by `by` pixels, and the mouse then goes to where `to` has moved. */
  async sweepScrolled(element: string, from: Point, to: Point, by: number): Promise<void> {
    const [start, end] = [await this.#point(element, from), await this.#point(element, to)];
    const halfway = { x: (start.x + end.x) / 2, y: (start.y + end.y) / 2 };
    await this.#mouse("mousePressed", start);
    await this.#mouse("mouseMoved", halfway);
    await this.wheel(element, by, halfway);
    const moved = await this.#point(element, to);
    if (Math.round(end.y - moved.y) !== by) {
      throw new Error(`${element} moved by ${end.y - moved.y}, not ${by}`);
    }
    await this.#mouse("mouseMoved", moved);
    await this.#mouse("mouseReleased", moved);
    await this.run("await new Promise((done) => setTimeout(done));");
  }

  /** Turns the wheel by `by` pixels at `at` in the window, or over the middle of what `element` gives; `held` keys as DevTools has them. */
  async wheel(element: string, by: number, at?: Point, held: "control" | "none" = "none"): Promise<void> {
    const place = at ?? (await this.#point(element));
    const modifiers = held === "control" ? CONTROL : 0;
    await this.#send("Input.dispatchMouseEvent", { ...place, deltaX: 0, deltaY: by, modifiers, type: "mouseWheel" });
    await this.run("await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));");
  }

  /** Moves fingers over what page expression `element` gives, each along a path of fractions of its size as it was. */
  async touch(element: string, ...paths: readonly (readonly [from: Point, to: Point])[]): Promise<void> {
    const box = (await this.run(`const { height, width, x, y } = (${element}).getBoundingClientRect();
return { height, width, x, y };`)) as Point & { height: number; width: number };
    function at(step: number): (Point & { readonly id: number })[] {
      return paths.map(([from, to], id) => ({
        id,
        x: box.x + box.width * (from.x + ((to.x - from.x) * step) / SWIPE_STEPS),
        y: box.y + box.height * (from.y + ((to.y - from.y) * step) / SWIPE_STEPS),
      }));
    }
    await this.#send("Emulation.setTouchEmulationEnabled", { enabled: true, maxTouchPoints: 2 });
    for (let count = 1; count <= paths.length; count += 1) {
      await this.#send("Input.dispatchTouchEvent", { touchPoints: at(0).slice(0, count), type: "touchStart" });
    }
    for (let step = 1; step <= SWIPE_STEPS; step += 1) {
      await this.#send("Input.dispatchTouchEvent", { touchPoints: at(step), type: "touchMove" });
      await this.run("await new Promise(requestAnimationFrame);");
    }
    await this.#send("Input.dispatchTouchEvent", { touchPoints: [], type: "touchEnd" });
    await this.#send("Emulation.setTouchEmulationEnabled", { enabled: false });
    // As in `drag`.
    await this.run("await new Promise((done) => setTimeout(done));");
  }

  /** The colours of page 1 of the file `name` as it downloads, at places in points, sampled at 10 pixels per point. */
  async colours(name: string, places: readonly (readonly [x: number, y: number])[]): Promise<unknown> {
    return await this.read(
      name,
      `const sink = await Sink.inMemory();
await (await pdf.page({ index: 0 })).render(sink, null, { resolution: 720 });
const image = await createImageBitmap(new Blob([await sink.takeBytes()], { type: "image/png" }));
const canvas = new OffscreenCanvas(image.width, image.height).getContext("2d");
canvas.drawImage(image, 0, 0);
return ${JSON.stringify(places)}.map(([x, y]) => [...canvas.getImageData(10 * x, 10 * y, 1, 1).data.subarray(0, 3)]);`,
    );
  }

  /** Waits for the image of page `number` in the page editor, sharp and at rest. */
  async shown(number = 1): Promise<void> {
    await this.run(`const image = await until("page ${number}", () =>
  document.querySelector("svg[aria-label='Page ${number}'] image[data-sharp]"));
const copy = new Image();
copy.src = image.getAttribute("href");
await copy.decode();
let before;
await until("the page to rest", () => {
  const { height, left, top, width } = image.getBoundingClientRect();
  const place = [height, left, top, width].join();
  const rests = place === before;
  before = place;
  return rests;
});`);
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

  /** Makes the window that of a device with a touch screen and no mouse. */
  async touchOnly(): Promise<void> {
    await this.#send("Emulation.setDeviceMetricsOverride", { ...WINDOW, height: 844, mobile: true, width: 390 });
    await this.#send("Emulation.setTouchEmulationEnabled", { enabled: true });
    // As in `resize`.
    await this.run("await new Promise(requestAnimationFrame);");
  }

  async type(text: string): Promise<void> {
    await this.#send("Input.insertText", { text });
  }

  /** Shows `text` as what an input method composes, in place of what it did; `type` then ends that. */
  async compose(text: string): Promise<void> {
    await this.#send("Input.imeSetComposition", { selectionEnd: text.length, selectionStart: text.length, text });
  }

  /** Replaces the text of the input or text area `name`, once it shows, and keeps the focus on it. */
  async fill(name: string, text: string): Promise<void> {
    await this.run(`(await until(${JSON.stringify(name)}, () =>
  [...document.querySelectorAll("input, textarea")]
    .find((input) => input.checkVisibility() && nameOf(input) === ${JSON.stringify(name)}),
)).select();`);
    await this.type(text);
  }

  /** Chooses `option` in the select of the field `label`. */
  async select(label: string, option: string): Promise<void> {
    await this.run(`(await until(${JSON.stringify(label)}, () =>
  [...document.querySelectorAll("[data-slot=field]")]
    .find((field) => field.querySelector("[data-slot=field-label]")?.textContent === ${JSON.stringify(label)})
    ?.querySelector("[role=combobox]"),
)).click();`);
    await this.run(`(await until(${JSON.stringify(option)}, () =>
  [...document.querySelectorAll("[data-slot=select-item]")]
    .find((item) => item.checkVisibility() && item.textContent.trim() === ${JSON.stringify(option)}),
)).click();`);
  }

  /** Checks the radio `name`, once it shows. */
  async check(name: string): Promise<void> {
    await this.run(`(await until(${JSON.stringify(name)}, () =>
  [...document.querySelectorAll("[role=radio]")].find((radio) => radio.checkVisibility() && nameOf(radio) === ${JSON.stringify(name)}),
)).click();`);
  }

  async press(key: Key): Promise<void> {
    await this.#hit(KEYS[key], 0);
  }

  /** Presses `key` with Shift. */
  async pressShifted(key: Key): Promise<void> {
    await this.#hit(KEYS[key], SHIFT);
  }

  /** Presses the shortcut of `letter` with Command or Control, and with Shift if it is a capital. */
  async shortcut(letter: string): Promise<void> {
    const upper = letter.toUpperCase();
    const mod = (await this.run('return navigator.platform.startsWith("Mac");')) ? COMMAND : CONTROL;
    const key = { code: `Key${upper}`, key: letter, windowsVirtualKeyCode: upper.charCodeAt(0) };
    // What the browser does on it, which DevTools leaves out.
    const commands = letter === "v" ? ["paste"] : [];
    await this.#hit({ ...key, commands }, letter === upper ? mod + SHIFT : mod);
  }

  /** Right-clicks the middle of what page expression `element` gives. */
  async rightClick(element: string): Promise<void> {
    const at = await this.#point(element);
    for (const type of ["mousePressed", "mouseReleased"]) {
      await this.#send("Input.dispatchMouseEvent", { ...at, button: "right", clickCount: 1, type });
    }
  }

  async #hit(key: object, modifiers: number): Promise<void> {
    await this.#send("Input.dispatchKeyEvent", { ...key, modifiers, type: "keyDown" });
    await this.#send("Input.dispatchKeyEvent", { ...key, modifiers, type: "keyUp" });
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

  /** The bytes that clicking the button `name` downloads. */
  async download(name: string): Promise<Uint8Array> {
    await this.click(name);
    const { value } = await this.#downloads.next();
    return await readFile(join(this.#directory, String(value)));
  }

  /** The pages of the file `name` on the desk as it downloads. */
  async pages(name: string): Promise<PdfPage[]> {
    return await this.pagesIn(await this.download(`Download ${name}`));
  }

  /** The pages of the PDF in `bytes`, read by the library. */
  async pagesIn(bytes: Uint8Array): Promise<PdfPage[]> {
    return (await this.run(`const { Document, Sink, Source } = globalThis.starlightpdf;
const pdf = await Document.open(await Source.fromBytes(new Uint8Array([${bytes.join(",")}])));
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

  /** What page script gives, with `pdf` the file `name` on the desk as it downloads, opened strictly with `password`. */
  async read(name: string, script: string, password: string | null = null): Promise<unknown> {
    const bytes = (await this.download(`Download ${name}`)).join(",");
    return await this.run(`const { Document, Sink, Source } = globalThis.starlightpdf;
const pdf = await Document.open(await Source.fromBytes(new Uint8Array([${bytes}])), null, {
  password: ${JSON.stringify(password)} ?? undefined,
  strict: true,
});
${script}`);
  }

  /**
   * Opens the document that page script makes as `pdf`, as the file `name`, until its tray is there or its password is asked
   * for; gives its size in bytes.
   */
  async give(name: string, script: string): Promise<number> {
    return (await this.run(`const { Document, Sink, Source } = globalThis.starlightpdf;
const trays = () => document.querySelectorAll(".tray").length;
const before = trays();
${script}
const sink = await Sink.inMemory();
await pdf.save(sink);
const bytes = await sink.takeBytes();
const files = new DataTransfer();
files.items.add(new File([bytes], ${JSON.stringify(name)}));
const input = await until("a file input", () => document.querySelector("input[type=file]"));
input.files = files.files;
input.dispatchEvent(new Event("change", { bubbles: true }));
await until("the file to open", () =>
  (trays() > before && !document.querySelector(".opening")) || document.querySelector("[role=dialog] input[type=password]"));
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

/** What DevTools can attach to. */
interface Target {
  readonly type: string;
  readonly url: string;
}

/** A worker of the page that is listened to. */
interface Worker {
  readonly send: SendTo;
  /** As DevTools names it. */
  readonly session: string;
  readonly type: string;
}

/**
 * What the page or a worker of it asked of a network: `method` is of HTTP, or what is used in its place. A shared or a
 * service worker counts too, as it may ask when the page does not; what a shared one asks is not heard. So does what a
 * CSP refused.
 */
interface Asked {
  readonly body: boolean;
  /** Whether the service worker asked, and not for the page. */
  readonly byService?: boolean;
  readonly method: string;
  readonly url: string;
}

const OUTLIVING = new Set(["service_worker", "shared_worker"]);
/** What a CSP keeps from being asked is only logged. */
const REFUSED = /'(?<refused>[a-z]+:[^']+)' violates the following Content Security Policy/u;
/** Of the extensions that Chrome comes with. */
const EXTENSION = "chrome-extension:";

/** What a DevTools event says was asked of a network, if so. */
function askedIn({ method, params }: Event): Asked | null {
  const { entry, request, targetInfo, url } = (params ?? {}) as {
    entry?: { source: string; text: string };
    request?: { hasPostData?: boolean; method: string; url: string };
    targetInfo?: Target;
    url?: string;
  };
  if (
    method === "Target.targetCreated" &&
    targetInfo &&
    OUTLIVING.has(targetInfo.type) &&
    !targetInfo.url.startsWith(EXTENSION)
  ) {
    return { body: true, method: targetInfo.type, url: targetInfo.url };
  }
  const { refused } = (method === "Log.entryAdded" && REFUSED.exec(entry?.text ?? "")?.groups) || {};
  if (refused !== undefined) {
    return { body: true, method: "refused", url: refused };
  }
  if (method === "Network.requestWillBeSent" && request) {
    return { body: request.hasPostData === true, method: request.method, url: request.url };
  }
  return (method === "Network.webSocketCreated" || method === "Network.webTransportCreated") && url !== undefined
    ? { body: true, method, url }
    : null;
}

/**
 * Runs `use` on the page at `url`, hydrated and its library loaded; gives what `problemOf` finds meanwhile. What is asked
 * of a network from then on goes to `asked`, if given.
 */
async function onToolAt(url: string, use: (page: ToolPage) => Promise<void>, asked?: Asked[]): Promise<string[]> {
  const directory = await mkdtemp(join(tmpdir(), "starlightpdf-downloads-"));
  const { readable, writable } = new TransformStream<string, string>(undefined, undefined, { highWaterMark: 9 });
  const writer = writable.getWriter();
  const problems: string[] = [];
  const workers: Worker[] = [];
  let agree: (() => Promise<unknown>) | undefined;
  let stuck: (() => Promise<string>) | undefined;
  let hear: ((session: string, target: Target) => Promise<unknown>) | undefined;
  try {
    await withPage(
      asked ? "about:blank" : url,
      async (send, browser) => {
        // Names each download by its guid.
        await browser("Browser.setDownloadBehavior", {
          behavior: "allowAndName",
          downloadPath: directory,
          eventsEnabled: true,
        });
        await send("Runtime.enable", {});
        await send("Page.enable", {});
        agree = async () => send("Page.handleJavaScriptDialog", { accept: true });
        await send("Emulation.setDeviceMetricsOverride", WINDOW);
        if (asked) {
          // Workers wait until they are listened to.
          const attached = { autoAttach: true, flatten: true, waitForDebuggerOnStart: true };
          const others = { ...attached, filter: [{ exclude: true, type: "service_worker" }, {}] };
          async function listen(to: SendTo, session?: string): Promise<void> {
            await Promise.all([
              to("Network.enable", {}, session),
              to("Log.enable", {}, session),
              to("Target.setAutoAttach", others, session),
              to("Runtime.runIfWaitingForDebugger", {}, session),
            ]);
          }
          hear = async (session, { type, url: from }) => {
            if (from.startsWith(EXTENSION)) {
              await browser("Runtime.runIfWaitingForDebugger", {}, session);
              return;
            }
            const to = type === "service_worker" ? browser : send;
            workers.push({ send: to, session, type });
            await listen(to, session);
          };
          await listen(send);
          await browser("Target.setDiscoverTargets", { discover: true });
          // By the browser, as a service worker may start while the page is going.
          await browser("Target.setAutoAttach", { ...attached, filter: [{ type: "service_worker" }] });
          await send("Page.navigate", { url });
        }
        const page = new ToolPage(send, directory, readable.values(), workers);
        agree = async () => send("Page.handleJavaScriptDialog", { accept: page.leaves });
        stuck = async () => {
          const { targetInfos = [] } = (await browser("Target.getTargets", {})) as {
            targetInfos?: Target[];
          };
          return `${await page.stuck()}\nits tabs: ${targetInfos.flatMap(({ type, url: open }) => (type === "page" ? [open] : [])).join(", ")}`;
        };
        await page.run(`await started({ contentWindow: window });
await until("globalThis.starlightpdf", () => globalThis.starlightpdf);
await until("it is ready", () => !document.querySelector(".display")?.textContent.includes("Loading"));`);
        await use(page);
      },
      (event) => {
        // The browser asks before it leaves a page whose files would be lost.
        if (event.method === "Page.javascriptDialogOpening") {
          agree?.().catch(() => undefined);
        }
        const { guid, sessionId, state, targetInfo } = event.params ?? {};
        if (event.method === "Target.attachedToTarget") {
          // One that ends at once needs none.
          hear?.(String(sessionId), targetInfo as Target).catch(() => undefined);
        }
        const found = askedIn(event);
        if (found) {
          const byService = workers.some(
            ({ session, type }) => session === event.sessionId && type === "service_worker",
          );
          asked?.push({ ...found, byService });
        }
        if (event.method === "Browser.downloadProgress" && state === "completed") {
          writer.write(String(guid)).catch(() => undefined);
        }
        const problem = problemOf(event);
        if (problem !== null) {
          problems.push(problem);
        }
      },
      async () => (await stuck?.()) ?? "the page was not there yet",
    );
  } finally {
    await rm(directory, { force: true, maxRetries: 10, recursive: true });
  }
  return problems;
}

/**
 * Runs `use` on the built root page, which fails if the page has a problem that `expected` does not match. `asked` is as
 * for `onToolAt`.
 */
async function onTool(
  use: (page: ToolPage) => Promise<void>,
  { asked, expected }: { asked?: Asked[]; expected?: RegExp } = {},
): Promise<void> {
  const site = await serve("");
  try {
    const problems = await onToolAt(`${site.origin}/`, use, asked);
    const wrong = problems.filter((problem) => !expected?.test(problem));
    if (wrong.length > 0) {
      throw new Error(`the page has errors or warnings:\n${wrong.join("\n")}`);
    }
  } finally {
    await site.close();
  }
}

/** Page script: opens `objects`, numbered from 1, as a file; the library makes the table they lack. */
function raw(...objects: readonly string[]): string {
  const numbered = objects.map((object, index) => `${index + 1} 0 obj ${object} endobj`).join("\n");
  const text = `%PDF-1.7\n${numbered}\ntrailer << /Root 1 0 R >>\n`;
  return `const pdf = await Document.open(await Source.fromBytes(new TextEncoder().encode(${JSON.stringify(text)})), null, { strict: false });`;
}

export {
  ADD_PHOTOS,
  type Asked,
  corpus,
  fileName,
  inTray,
  LIMIT,
  launching,
  NEVER_IDLE,
  onTool,
  onToolAt,
  type PdfPage,
  type Point,
  pageOf,
  photos,
  placesOf,
  raw,
  ToolPage,
  unzip,
};
