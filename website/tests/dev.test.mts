// The dev server, started as `vite dev` on a free port, beside any dev server already running.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { join, resolve } from "node:path";
import { it } from "node:test";
import { SAVED, save } from "./library.mts";
import { corpus, onToolAt, type ToolPage } from "./tool.mts";

const WEBSITE = resolve(import.meta.dirname, "..");
const WASM = resolve(WEBSITE, "../target/website/package/wasm/starlightpdf_javascript_bg.wasm");
const ARGS = ["dev", "--port", "0", "--bypass-lock"];
// The port between the escape sequences Vite colours it with in CI; the slash ends it, as a chunk may split it.
const PORT = /http:\/\/localhost:(?:\D\[\d+m)?(?<port>\d+)(?:\D\[\d+m)?\//u;
const LIMIT = 60_000;
// Of each step, so that a stuck one fails and the server is stopped before LIMIT.
const STEP_LIMIT = 20_000;
const STDERR_LIMIT = 4096;
const OK = 200;
const TOOLTIP = `await until("a tooltip", () =>
  [...document.querySelectorAll("[role=tooltip]")].some((tip) => tip.checkVisibility()));`;
const MIDDLE = { x: 0.5, y: 0.5 };
const BOARD = 'document.querySelector("svg[role=group]")';

/** Runs `use` with the origin of a dev server, which must not exit meanwhile. */
async function withDev(use: (origin: string) => Promise<void>): Promise<void> {
  const server = spawn(join(WEBSITE, "node_modules", ".bin", "vite"), ARGS, {
    cwd: WEBSITE,
    stdio: ["ignore", "pipe", "pipe"],
  });
  const listening = Promise.withResolvers<string>();
  const exited = Promise.withResolvers<never>();
  const decoders = { stderr: new TextDecoder(), stdout: new TextDecoder() };
  let stderr = "";
  let stdout = "";
  server.stderr?.on("data", (chunk) => {
    stderr = `${stderr}${decoders.stderr.decode(chunk, { stream: true })}`.slice(-STDERR_LIMIT);
  });
  server.stdout?.on("data", (chunk) => {
    stdout = `${stdout}${decoders.stdout.decode(chunk, { stream: true })}`;
    const { port } = PORT.exec(stdout)?.groups ?? {};
    if (port !== undefined) {
      listening.resolve(`http://localhost:${port}`);
    }
  });
  server.once("error", exited.reject);
  server.once("close", () => {
    exited.reject(new Error(`vite dev exited; the end of its stderr:\n${stderr}`));
  });
  const timer = setTimeout(() => {
    listening.reject(new Error(`vite dev did not listen in ${STEP_LIMIT} ms; the end of its stderr:\n${stderr}`));
  }, STEP_LIMIT);
  try {
    await Promise.race([listening.promise.then(use), exited.promise]);
  } finally {
    clearTimeout(timer);
    server.kill();
  }
}

/** Clicks what page expression `found` gives with the mouse, once it is at rest and nothing covers it. */
async function tapOn(page: ToolPage, found: string): Promise<void> {
  await page.run(`let before;
await until(${JSON.stringify(found)}, () => {
  const element = ${found};
  element?.scrollIntoView({ behavior: "instant", block: "center" });
  const { height, width, x, y } = element?.getBoundingClientRect() ?? {};
  const place = [x, y, width, height].join();
  const rests = place === before;
  before = place;
  return element && rests && element.contains(document.elementFromPoint(x + width / 2, y + height / 2));
});`);
  await page.sweep(found, MIDDLE, MIDDLE);
}

/** Clicks the button `name` with the mouse, or what has `role`. */
async function tap(page: ToolPage, name: string, role?: string): Promise<void> {
  const selector = role === undefined ? "button:not([role]), a" : `[role=${role}]`;
  await tapOn(
    page,
    `[...document.querySelectorAll(${JSON.stringify(selector)})].find((found) =>
  nameOf(found) === ${JSON.stringify(name)} && !found.matches(":disabled, [aria-disabled=true]") && found.checkVisibility())`,
  );
}

/** Selects the option `name` by mouse, then selects and moves it on the keyboard. */
async function reorder(page: ToolPage, name: string, forward: "down" | "right"): Promise<void> {
  await tap(page, name, "option");
  for (const key of ["space", "enter", forward, "enter"] as const) {
    await page.press(key);
  }
  await page.pressShifted(forward);
}

/** Opens the viewer with the button `name`, turns a page and closes it. */
async function look(page: ToolPage, name: string): Promise<void> {
  await tap(page, name);
  await page.run('await until("a page", () => document.querySelector("[role=dialog] img"));');
  await page.press("right");
  await tap(page, "Close");
}

async function organize(page: ToolPage): Promise<void> {
  await tap(page, "pages.pdf page 1", "option");
  for (const key of ["Move later", "Move earlier", "Rotate left", "Rotate right", "Duplicate", "Add blank page"]) {
    await tap(page, key);
  }
  await page.drag("pages.pdf page 1", 1.5);
  await tap(page, "Blank page", "option");
  await page.press("delete");
  await reorder(page, "pages.pdf page 2", "right");
  await tap(page, "Select all");
  await look(page, "View");
  await tap(page, "Extract");
  await tap(page, "Continue anyway");
  await tap(page, "Discard extracted.pdf");
  await tap(page, "Merge");
  await tap(page, "Continue anyway");
  await tap(page, "Use merged.pdf as input");
}

async function split(page: ToolPage): Promise<void> {
  await tap(page, "Split", "tab");
  await look(page, "Page 1, File 1 starts");
  await tap(page, "More pages");
  await page.reach("Pages per file");
  await page.press("down");
  await page.fill("Pages per file", "0");
  await tap(page, "Ranges", "radio");
  await page.fill("Page ranges", "9");
  await page.fill("Page ranges", "1");
  await tap(page, "Split");
  await tap(page, "Discard pages-1.pdf");
}

async function compress(page: ToolPage): Promise<void> {
  await tap(page, "Compress", "tab");
  await tap(page, "Downsample images", "switch");
  await page.reach("Image quality");
  await page.press("left");
  await tap(page, "Increase");
  await tap(page, "Subset fonts", "checkbox");
  await tap(page, "Compress");
  await look(page, "View pages-compressed.pdf");
  await tap(page, "Discard pages-compressed.pdf");
}

/** Waits for the redact tool's page `number`. */
async function shown(page: ToolPage, number: number): Promise<void> {
  await page.run(
    `await until("page ${number}", () => document.querySelector("svg[aria-label='Page ${number}'] image"));`,
  );
}

async function toImages(page: ToolPage): Promise<void> {
  await tap(page, "PDF to images", "tab");
  await tap(page, "JPEG", "radio");
  await page.reach("Quality");
  await page.press("left");
  await tap(page, "72", "radio");
  await tap(page, "Lower resolution");
  await page.fill("Pages", "9");
  await page.fill("Pages", "1");
  await tap(page, "Make images");
  await tap(page, "Discard pages-1.jpg");
}

async function fromImages(page: ToolPage): Promise<void> {
  await tap(page, "Images to PDF", "tab");
  await reorder(page, "baseline-rgb.jpg", "down");
  await page.drag("baseline-rgb.jpg", 0.1);
  await look(page, "View");
  await tap(page, "Move up");
  await tap(page, "Move down");
  await tap(page, "A4", "radio");
  await tap(page, "Larger margin");
  await tap(page, "Make PDF");
  await tap(page, "Discard images.pdf");
}

/** Picks the file `name` in the tool shown. */
async function pick(page: ToolPage, name: string): Promise<void> {
  await tap(page, "File", "combobox");
  await tap(page, name, "option");
}

async function metadata(page: ToolPage): Promise<void> {
  await tap(page, "Metadata", "tab");
  await page.fill("Title", "Title");
  await tapOn(page, 'document.querySelector("[role=treeitem] .hint")');
  for (const key of ["left", "right", "down"] as const) {
    await page.press(key);
  }
  await page.fill("New bookmark", "Chapter");
  await page.press("enter");
  await tap(page, "Undo");
  await tap(page, "Save");
  await tap(page, "Discard read-edited.pdf");
}

async function repair(page: ToolPage): Promise<void> {
  await tap(page, "Repair", "tab");
  await tap(page, "Save clean copy");
  await tap(page, "Use read-repaired.pdf as input");
}

/** Opens an encrypted file, whose password is refused, given up on and asked for again. */
async function unlock(page: ToolPage): Promise<void> {
  await tap(page, "Unlock", "tab");
  await page.choose(corpus("encryption", "r4-aes-128.pdf"));
  await page.fill("Password", "wrong");
  await tap(page, "Show password");
  await tap(page, "Open");
  await page.run('await until("the error", () => document.body.textContent.includes("Wrong password"));');
  await tap(page, "Cancel");
  await pick(page, "r4-aes-128.pdf");
  await page.fill("Password", "wrong");
  await page.press("enter");
  await page.run('await until("the error", () => document.body.textContent.includes("Wrong password"));');
  await page.fill("Password", "user");
  await page.press("enter");
  await tap(page, "Use r4-aes-128-unlocked.pdf as input");
}

/** The trays, a planned tool's tooltip, a file that cannot be opened and the header. */
async function shell(page: ToolPage): Promise<void> {
  await page.hover('[...document.querySelectorAll("[role=tab]")].find((key) => nameOf(key) === "Convert")');
  await page.run(TOOLTIP);
  await page.reach("Unlock");
  await page.reach("Add password", "right");
  await page.run(TOOLTIP);
  await page.press("enter");
  await page.choose(corpus("encryption", "unknown-handler.pdf"));
  await page.run('await until("a toast", () => document.querySelector("[data-slot=toast-title]"));');
  await page.drop(corpus("insert", "links.pdf"));
  await tap(page, "Remove links.pdf");
  await page.download("Download all");
  await tap(page, "Toggle theme");
}

/** Draws, selects, moves, adds and applies boxes, by pointer and keyboard. */
async function redact(page: ToolPage): Promise<void> {
  await tap(page, "Redact", "tab");
  await shown(page, 1);
  await page.sweep(BOARD, { x: 0.1, y: 0.1 }, { x: 0.4, y: 0.4 });
  await page.sweep(BOARD, { x: 0.2, y: 0.2 }, { x: 0.3, y: 0.3 });
  await page.reach("Add box");
  await page.press("enter");
  await page.reach("Box 1");
  await page.press("enter");
  await page.press("left");
  await page.pressShifted("left");
  await page.press("delete");
  await tap(page, "Next page");
  await shown(page, 2);
  await tap(page, "Show mark 1 on page 1");
  await shown(page, 1);
  await tap(page, "Apply");
  await tap(page, "Redact");
  await tap(page, "Use pages-redacted.pdf as input");
}

it("the dev server serves the library's WebAssembly module", { timeout: LIMIT }, async () => {
  await withDev(async (origin) => {
    const response = await fetch(`${origin}/@fs${WASM}`, { signal: AbortSignal.timeout(STEP_LIMIT) });
    assert.equal(response.status, OK);
  });
});

it("vite dev saves with a progress callback on the main thread", { timeout: LIMIT }, async () => {
  await withDev(async (origin) => {
    assert.deepEqual(await save(`${origin}/`), SAVED);
  });
});

it("every tool works without a warning, which would end vite dev", { timeout: LIMIT }, async () => {
  await withDev(async (origin) => {
    // Of two browsers, as one is given half a minute.
    const problems = await onToolAt(`${origin}/`, async (page) => {
      await page.choose(corpus("redact", "pages.pdf"), corpus("bookmarks", "read.pdf"));
      await organize(page);
      await split(page);
      await compress(page);
      await redact(page);
      await toImages(page);
    });
    const more = await onToolAt(`${origin}/`, async (page) => {
      await page.choose(
        corpus("bookmarks", "read.pdf"),
        corpus("images", "baseline-rgb.jpg"),
        corpus("images", "orientation-6.jpg"),
      );
      await fromImages(page);
      await metadata(page);
      await repair(page);
      await unlock(page);
      await shell(page);
    });
    assert.deepEqual([...problems, ...more], []);
  });
});
