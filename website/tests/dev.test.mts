// The dev server, started as `vite dev` on a free port, beside any dev server already running.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { join, resolve } from "node:path";
import { it } from "node:test";
import { SAVED, save } from "./library.mts";
import { corpus, inTray, onToolAt, pageOf, type ToolPage } from "./tool.mts";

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

/** Has the server at `origin` make its first page, which takes seconds, before a browser counts them. */
async function warm(origin: string): Promise<string> {
  await (await fetch(`${origin}/`, { signal: AbortSignal.timeout(STEP_LIMIT) })).text();
  return origin;
}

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
    await Promise.race([listening.promise.then(warm).then(use), exited.promise]);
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
  const selector = role === undefined ? "button:not([role]), [role=button], a" : `[role=${role}]`;
  await tapOn(
    page,
    `[...document.querySelectorAll(${JSON.stringify(selector)})].find((found) =>
  nameOf(found) === ${JSON.stringify(name)} && !found.matches(":disabled, [aria-disabled=true]") && found.checkVisibility())`,
  );
}

/** Waits until what the desk has is `pages` per file. */
async function has(page: ToolPage, ...pages: readonly number[]): Promise<void> {
  await page.run(`const expected = ${JSON.stringify(JSON.stringify(pages))};
await until("the pages " + expected, () => JSON.stringify([...document.querySelectorAll(".tray")]
  .map((tray) => tray.querySelectorAll("[role=option]").length)) === expected);`);
}

/** Opens, selects, drags, cuts, renames and removes files and pages, by pointer and keyboard. */
async function arrange(page: ToolPage): Promise<void> {
  await tap(page, "Try a sample");
  await has(page, 7);
  await page.choose(
    corpus("bookmarks", "read.pdf"),
    corpus("images", "baseline-rgb.jpg"),
    corpus("images", "c2-b8.png"),
  );
  await has(page, 7, 4, 2);
  await tapOn(page, pageOf("sample.pdf", 1));
  await page.press("right");
  await page.pressShifted("right");
  await page.drag(pageOf("sample.pdf", 2), pageOf("read.pdf", 2));
  await has(page, 4, 7, 2);
  await page.drag(pageOf("sample.pdf", 1), 'document.querySelector(".new-file")');
  await has(page, 3, 7, 2, 1);
  await page.drag(inTray("sample (2).pdf", ".tray-grip"), inTray("images.pdf", ".strip"));
  await has(page, 3, 7, 3);
  await page.shortcut("x");
  await page.shortcut("v");
  await page.shortcut("a");
  await page.press("escape");
  await page.hover(pageOf("sample.pdf", 2), { x: 0.1, y: 0.5 });
  await tap(page, "Cut sample.pdf before page 2");
  await tap(page, "Rename sample.pdf");
  await page.type("cut");
  await page.press("enter");
  await tap(page, "Add blank page to cut.pdf");
  await tap(page, "Select images.pdf", "checkbox");
  await tap(page, "Clear selection");
  await tap(page, "More for images.pdf");
  await tap(page, "Letter", "menuitemradio");
  await page.press("escape");
  await tap(page, "More for images.pdf");
  await tap(page, "Append to…", "menuitem");
  await tap(page, "read.pdf", "menuitem");
  await tap(page, "Undo");
  await tap(page, "Clear selection");
  await tap(page, "Merge");
  await tap(page, "Undo");
  for (const item of ["Duplicate", "Move up", "Remove"]) {
    await tap(page, "More for images.pdf");
    await tap(page, item, "menuitem");
  }
  await page.drop([corpus("insert", "links.pdf"), corpus("images", "c2-b8.png")], pageOf("read.pdf", 1));
}

/** Presses each key of the console for pages. */
async function press(page: ToolPage): Promise<void> {
  await tapOn(page, pageOf("read.pdf", 1));
  const keys = ["Rotate left", "Rotate right", "Duplicate", "Extract to a new file", "Delete", "Undo", "Redo", "Undo"];
  for (const key of keys) {
    await tap(page, key);
  }
  await tapOn(page, pageOf("read.pdf", 1));
  for (const item of ["One place later", "One place earlier", "End of cut.pdf", "New file"]) {
    await tap(page, "Move to");
    await tap(page, item, "menuitem");
  }
}

/** Presses the key `name` of the page editor, which the console may have too. */
async function inEditor(page: ToolPage, name: string): Promise<void> {
  const found = `document.querySelector(".editor button[aria-label='${name}']:not([aria-disabled=true])")`;
  await page.run(`await until(${JSON.stringify(name)}, () => ${found});`);
  await tapOn(page, found);
}

/** Looks at pages in the editor, zooms, pans, and turns and deletes one. */
async function look(page: ToolPage): Promise<void> {
  const board = 'document.querySelector("svg[role=group]")';
  await tapOn(page, pageOf("read.pdf", 1));
  await tap(page, "View");
  await page.shown();
  for (const key of ["Zoom in", "Zoom out", "Fit width", "Next page", "Previous page", "Fit page"]) {
    await inEditor(page, key);
  }
  await page.wheel(board, -40, undefined, "control");
  await page.sweep(board, { x: 0.5, y: 0.5 }, { x: 0.4, y: 0.4 });
  await page.press("right");
  await tapOn(page, 'document.querySelector("[role=dialog] [role=option]:last-child")');
  await page.press("left");
  await inEditor(page, "Rotate right");
  await inEditor(page, "Delete page");
  await inEditor(page, "Undo");
  await inEditor(page, "Redo");
  await page.fill("Zoom", "120");
  await page.press("enter");
  await page.hover("document.querySelector(\"[aria-label='Sign digitally']\")");
  await page.run(TOOLTIP);
  await inEditor(page, "Close");
  await tap(page, "Undo");
  await tap(page, "Undo");
}

/** Splits, compresses, resizes, checks and makes images and sheets of files, with each control of those panels. */
async function workTools(page: ToolPage): Promise<void> {
  await tap(page, "Repair");
  await page.run('await until("a check", () => document.querySelector("[role=dialog] .panel-cancel") === null);');
  await tap(page, "Images");
  await tap(page, "JPEG", "radio");
  await page.reach("Quality");
  await page.press("left");
  await page.download("Download images");
  await tap(page, "Compress");
  for (const preset of ["Smaller", "Keep images", "Custom"]) {
    await tap(page, preset, "radio");
  }
  for (const name of ["Recompress images", "Recompress images", "Reduce image resolution", "Greyscale"]) {
    await tap(page, name, "switch");
  }
  await tapOn(page, '[...document.querySelectorAll("[role=dialog] span")].find((stop) => stop.textContent === "72")');
  await page.fill("Resolution (DPI)", "601");
  await page.fill("Resolution (DPI)", "144");
  await tap(page, "Drop unused letters from fonts", "checkbox");
  await tap(page, "Compress now");
  await tap(page, "Split");
  await tap(page, "More pages");
  await tap(page, "Into N", "radio");
  await tap(page, "More files");
  await tap(page, "Ranges", "radio");
  await page.fill("Page ranges", "1");
  await tap(page, "Split now");
  await tap(page, "Undo");
  await tap(page, "Pages per sheet");
  await tap(page, "Custom", "radio");
  await tap(page, "Fewer columns");
  await tap(page, "Fewer rows");
  await tap(page, "Larger margin");
  await tap(page, "A3", "radio");
  await tap(page, "Landscape", "radio");
  await tap(page, "Make sheets");
  await page.run('await until("the sheets", () => document.querySelector("[role=dialog]") === null);');
  await tap(page, "Undo");
  await tap(page, "Resize");
  await tap(page, "Letter", "radio");
  await tap(page, "Percent", "radio");
  await tap(page, "Larger");
  await tap(page, "Resize now");
  await page.run('await until("the end", () => document.querySelector("[role=dialog] .panel-told"));');
  await tap(page, "Undo");
}

/** Draws a box and puts an image on a page, and applies both after being asked about them. */
async function redact(page: ToolPage): Promise<void> {
  const board = 'document.querySelector("svg[role=group]")';
  await tapOn(page, pageOf("read.pdf", 1));
  await tap(page, "Redact");
  await page.shown();
  await tapOn(page, board);
  await page.sweep(board, { x: 0.2, y: 0.2 }, { x: 0.6, y: 0.4 });
  await page.run(`const canvas = new OffscreenCanvas(20, 20);
canvas.getContext("2d").fillRect(0, 0, 20, 20);
const files = new DataTransfer();
files.items.add(new File([await canvas.convertToBlob()], "stamp.png", { type: "image/png" }));
const input = document.querySelector("[role=dialog] input[type=file]");
input.files = files.files;
input.dispatchEvent(new Event("change", { bubbles: true }));`);
  await page.run('await until("the image", () => document.querySelector("rect[aria-label=\'Image 1\']"));');
  await page.pressShifted("right");
  await inEditor(page, "Close");
  await tap(page, "Keep editing");
  await tap(page, "Add box");
  await page.press("right");
  await page.press("delete");
  await tap(page, "Page 1, box 1");
  await tap(page, "Repeat on pages…");
  await tap(page, "Some pages", "radio");
  await page.fill("Repeat on", "2");
  await tap(page, "Repeat");
  await tap(page, "Crop");
  await page.run('await until("the crop", () => document.querySelector("rect[aria-label=Crop]"));');
  await page.sweep(board, { x: 0.1, y: 0.1 }, { x: 0.9, y: 0.7 });
  await tap(page, "Repeat on pages…");
  await tap(page, "Repeat");
  await tap(page, "Remove crop on page 1");
  await page.sweep(board, { x: 0.1, y: 0.1 }, { x: 0.9, y: 0.7 });
  await tap(page, "Show whole page");
  await page.sweep(board, { x: 0.1, y: 0.1 }, { x: 0.9, y: 0.7 });
  await tap(page, "Apply");
  await page.run(
    'await until("the end", () => document.querySelector(".editor-said").textContent.startsWith("Applied."));',
  );
  await inEditor(page, "Close");
}

/** Puts text, drawings, a highlight, a note and a link on a page, changes them, and fills in a form. */
async function write(page: ToolPage): Promise<void> {
  const board = 'document.querySelector("svg[role=group]")';
  await page.choose(corpus("forms", "text.pdf"), corpus("blocks", "order.pdf"), corpus("forms", "kinds.pdf"));
  await page.run(`await until("the files", () => ${pageOf("kinds.pdf", 1)});`);
  await tapOn(page, pageOf("order.pdf", 1));
  await tap(page, "View");
  await page.shown();
  await inEditor(page, "Text");
  await page.sweep(board, MIDDLE, MIDDLE);
  await page.fill("Text", "ж");
  await page.fill("Text", "Some text");
  await tap(page, "Bold", "checkbox");
  await tap(page, "Centre", "radio");
  await page.select("Font", "Times");
  await page.fill("Size, points", "20");
  // Pressed by script, which leaves the focus in what goes.
  await page.run(`const [draw, text] = ["Draw", "Text"].map((name) => document.querySelector(\`.editor button[aria-label="\${name}"]\`));
if (!document.activeElement.matches("input")) {
  throw new Error("nothing is typed in");
}
draw.click();
await until("the shapes", () => document.querySelector(".editor-side [role=radio]"));
text.click();`);
  await inEditor(page, "Rotate right");
  await inEditor(page, "Draw");
  await tap(page, "Fill", "checkbox");
  await page.sweep(board, { x: 0.1, y: 0.1 }, { x: 0.4, y: 0.3 });
  await tap(page, "Pen", "radio");
  await page.sweep(board, { x: 0.6, y: 0.1 }, { x: 0.9, y: 0.3 });
  await inEditor(page, "Highlight");
  await tap(page, "Underline", "radio");
  await tap(page, "Mark a word");
  await page.pressShifted("right");
  await page.press("delete");
  await inEditor(page, "Note");
  await page.sweep(board, { x: 0.8, y: 0.8 }, { x: 0.8, y: 0.8 });
  await page.type("A note");
  await inEditor(page, "Link");
  await page.sweep(board, { x: 0.1, y: 0.7 }, { x: 0.4, y: 0.8 });
  await page.fill("Address", "javascript:0");
  await tap(page, "Page of this file", "radio");
  await tap(page, "Apply");
  const applied =
    'await until("the end", () => document.querySelector(".editor-said").textContent.startsWith("Applied."));';
  await page.run(applied);
  await inEditor(page, "Hand");
  await tapOn(page, 'document.querySelector("[role=dialog] .edit-row")');
  await page.fill("Text of note", "Another");
  await tap(page, "Clear all");
  await inEditor(page, "Close");
  await tapOn(page, pageOf("text.pdf", 1));
  await tap(page, "Fill form");
  await page.shown();
  await page.fill("Left", "Ada");
  await tap(page, "Delete field Right");
  await tap(page, "Put back Right on page 1");
  await tap(page, "Apply");
  await page.run(applied);
  await inEditor(page, "Close");
  await page.pick("kinds.pdf", 1);
  await tap(page, "View");
  await page.shown();
  await inEditor(page, "Fill form");
  await page.run('await until("the fields", () => document.querySelectorAll(".fields > li").length > 1);');
  await inEditor(page, "Close");
}

/** Edits the details of a file. */
async function edit(page: ToolPage): Promise<void> {
  await tap(page, "Clear selection");
  await page.run('document.querySelector(".display-clear")?.click();');
  await tap(page, "Details");
  await page.fill("Title", "New");
  await page.fill("New bookmark", "Start");
  await tap(page, "Add bookmark");
  await tapOn(
    page,
    '[...document.querySelectorAll("[role=treeitem] span")].find((label) => label.textContent === "Start")',
  );
  await page.fill("New bookmark", "Under");
  await tap(page, "Add bookmark");
  await tap(page, "Remove bookmark");
  await tapOn(
    page,
    '[...document.querySelectorAll("[role=dialog] [role=radio]")].find((radio) => nameOf(radio).startsWith("All "))',
  );
  await page.fill("Author", "Ada");
  await tap(page, "One file", "radio");
  await tap(page, "Close");
}

/** Draws a watermark and numbers, takes comments away, protects a file and looks at its signatures. */
async function workMarks(page: ToolPage): Promise<void> {
  await page.choose(corpus("bookmarks", "read.pdf"));
  await has(page, 4);
  const closed = 'await until("the panel to close", () => !document.querySelector("[role=dialog]"));';
  await tap(page, "Watermark");
  await page.fill("Text", "ж");
  await page.fill("Text", "Draft");
  await tap(page, "Top left", "radio");
  await page.run('await until("the preview", () => document.querySelector("[role=dialog] img"));');
  await tap(page, "Add watermark");
  await page.run(closed);
  await tap(page, "Undo");
  await tap(page, "Page numbers");
  await tap(page, "Custom", "radio");
  await page.fill("Custom format", "Page");
  await tap(page, "1 / 9", "radio");
  await tap(page, "Skip page 1 of each file", "checkbox");
  await tap(page, "Skip page 1 of each file", "checkbox");
  await tap(page, "Add numbers");
  await page.run(closed);
  await tap(page, "Undo");
  await tap(page, "Protect");
  await page.fill("Password to open", "secret");
  await tap(page, "Print", "checkbox");
  await page.fill("Password to change permissions", "ж");
  await tap(page, "Older readers", "radio");
  await tap(page, "Print", "checkbox");
  await tap(page, "Protect now");
  await page.run(closed);
  await tap(page, "Undo");
  await page.choose(corpus("signatures", "approval.pdf"), corpus("annotate", "markup.pdf"));
  await page.run('await until("the signed file", () => document.querySelector("[aria-label=\'approval.pdf\']"));');
  await tap(page, "Signatures");
  await page.run('await until("the signature", () => document.querySelector("[role=dialog] [data-state=unchanged]"));');
  await tap(page, "Comments");
  await tap(page, "Remove polygon on page 1");
  await page.run('await until("its end", () => document.querySelector("[role=dialog] .panel-told"));');
  await tap(page, "Remove all");
  await page.run('await until("no more", () => !document.querySelector("[role=dialog] li"));');
  await tap(page, "Undo");
  await tap(page, "Close");
}

/** Looks for text, looks at a match, takes the matches away, and copies what is left. */
async function find(page: ToolPage): Promise<void> {
  await page.choose(corpus("blocks", "paragraph.pdf"), corpus("render", "text-type0-identity-vertical.pdf"));
  await page.run('await until("the files", () => document.querySelectorAll(".tray").length === 2);');
  await tap(page, "Find");
  await page.fill("Find in all files", "c");
  await page.run('await until("a match", () => document.querySelector("[role=dialog] mark"));');
  await page.press("enter");
  await page.shown();
  await page.press("escape");
  await tap(page, "Select pages with matches");
  await tap(page, "Redact matches");
  // The first file shows (CD) four times, and has no other C.
  await tap(page, "Redact 4 matches");
  await page.run('await until("the end", () => !document.querySelector("[role=dialog] mark"));');
  await tap(page, "Copy text");
  await tap(page, "Close");
}

/** Opens each panel, and the menu of tools to come. */
async function openPanels(page: ToolPage): Promise<void> {
  for (const name of ["Split", "Pages per sheet", "Resize", "Compress", "Details", "Images", "Repair"]) {
    await tap(page, name);
    await page.run(
      `await until("${name}", () => document.querySelector("[role=dialog] h2")?.textContent.startsWith("${name}"));`,
    );
    await tap(page, "Close");
  }
  await workTools(page);
  await tap(page, "Later");
  await page.press("down");
  await page.run(TOOLTIP);
  // The first closes the tooltip.
  await page.press("escape");
  await page.press("escape");
}

/** Opens an encrypted file, whose password is refused and given up on, then given, and unlocks it. */
async function unlock(page: ToolPage): Promise<void> {
  await page.choose(corpus("encryption", "r4-aes-128.pdf"));
  await page.fill("Password", "wrong");
  await tap(page, "Show password");
  await tap(page, "Open");
  await page.run('await until("the error", () => document.body.textContent.includes("Wrong password"));');
  await tap(page, "Cancel");
  await page.choose(corpus("encryption", "r4-aes-128.pdf"));
  await page.fill("Password", "user");
  await page.press("enter");
  await has(page, 1);
  await tap(page, "Unlock");
  await page.choose(corpus("encryption", "unknown-handler.pdf"));
  await page.run('await until("a toast", () => document.querySelector("[data-slot=toast-title]"));');
  await page.download("Download r4-aes-128.pdf");
  await tap(page, "Theme");
}

/** Comes back to a locked file, opens it, and has the files forgotten, remembered again and removed. */
async function keep(page: ToolPage): Promise<void> {
  await page.choose(corpus("encryption", "r4-aes-128.pdf"));
  await page.fill("Password", "user");
  await page.press("enter");
  await page.run('await until("a write", () => document.querySelector(".kept"));');
  await page.reload();
  await tap(page, "Enter password for r4-aes-128.pdf");
  await page.fill("Password", "user");
  await page.press("enter");
  await tap(page, "Download r4-aes-128.pdf");
  await tap(page, "Your files stay on your device");
  await tap(page, "Close");
  await tap(page, "Remember my files in this browser");
  await tap(page, "Remember my files in this browser");
  await tap(page, "Remove all files");
  await tap(page, "Remove all");
  await tap(page, "Try a sample");
}

/** Uses the menus of pages and files, a box that selects, and files held over the page. */
async function menus(page: ToolPage): Promise<void> {
  await page.choose(corpus("insert", "links.pdf"), corpus("insert", "target.pdf"));
  await has(page, 3, 2);
  await page.rightClick(pageOf("links.pdf", 1));
  await tap(page, "Copy", "menuitem");
  await page.rightClick(pageOf("target.pdf", 2));
  await tap(page, "Paste", "menuitem");
  await has(page, 3, 3);
  await page.rightClick(pageOf("target.pdf", 1));
  await tap(page, "Move to", "menuitem");
  await tap(page, "New file", "menuitem");
  await has(page, 3, 2, 1);
  await page.rightClick(inTray("links.pdf", ".tray-readout"));
  await tap(page, "Rename", "menuitem");
  await page.type("renamed");
  await page.press("enter");
  await page.sweep(inTray("target.pdf", ".strip"), { x: 0.9, y: 0.9 }, { x: 0.1, y: 0.2 });
  await tap(page, "Clear selection");
  await page.dragOver([corpus("images", "c2-b8.png")], pageOf("target.pdf", 1));
  await page.drop([corpus("images", "c2-b8.png")], pageOf("target.pdf", 1));
  await has(page, 3, 3, 1);
}

/** Uses the console of a small screen. */
async function shrink(page: ToolPage): Promise<void> {
  await page.choose(corpus("insert", "links.pdf"));
  await has(page, 1, 3);
  await page.resize(390, 844);
  await tap(page, "More for links.pdf");
  await tap(page, "Show all pages", "menuitem");
  const edge = inTray("links.pdf", "[role=separator]");
  await page.drag(edge, edge, { x: 0.5, y: -20 });
  await page.reach("Rows shown of links.pdf");
  await page.press("end");
  // Over the panel's header, and the editor's.
  await tap(page, "Dismiss");
  await tap(page, "More");
  await tap(page, "Repair");
  await tap(page, "Close");
  await tap(page, "More");
  await tap(page, "Redact");
  await page.shown();
  await inEditor(page, "Edits, 0");
  await tap(page, "Add box");
  await inEditor(page, "Edits, 1");
  await tap(page, "Clear all");
  await tap(page, "Close edits");
  await inEditor(page, "Close");
  await page.download("Download all");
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

it("the desk and its console work without a warning, which would end vite dev", { timeout: LIMIT }, async () => {
  await withDev(async (origin) => {
    // Of two browsers, as one is given half a minute.
    const problems = await onToolAt(`${origin}/`, arrange);
    const more = await onToolAt(`${origin}/`, async (page) => {
      await page.choose(corpus("bookmarks", "read.pdf"), corpus("insert", "links.pdf"));
      await has(page, 4, 3);
      await tap(page, "Rename links.pdf");
      await page.type("cut");
      await page.press("enter");
      await press(page);
      await look(page);
      await openPanels(page);
      await redact(page);
      await edit(page);
    });
    assert.deepEqual([...problems, ...more], []);
  });
});

it("marks, protection, signatures and comments give no warning in vite dev either", { timeout: LIMIT }, async () => {
  await withDev(async (origin) => {
    assert.deepEqual(await onToolAt(`${origin}/`, workMarks), []);
    assert.deepEqual(await onToolAt(`${origin}/`, find), []);
  });
});

it("writing on a page and in a form gives no warning in vite dev either", { timeout: LIMIT }, async () => {
  await withDev(async (origin) => {
    assert.deepEqual(await onToolAt(`${origin}/`, write), []);
  });
});

it("a password and a small screen give no warning in vite dev either", { timeout: LIMIT }, async () => {
  await withDev(async (origin) => {
    const problems = await onToolAt(`${origin}/`, async (page) => {
      await unlock(page);
      await shrink(page);
    });
    const more = await onToolAt(`${origin}/`, keep);
    const most = await onToolAt(`${origin}/`, menus);
    assert.deepEqual([...problems, ...more, ...most], []);
  });
});
