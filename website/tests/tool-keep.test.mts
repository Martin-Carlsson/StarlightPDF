// The files as the browser remembers them, and brings them back.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { it } from "node:test";
import { corpus, inTray, LIMIT, onTool, type PdfPage, pageOf, type ToolPage } from "./tool.mts";

const TARGET = corpus("insert", "target.pdf");
const FORM = corpus("split", "form-fields.pdf");
const LINKS = corpus("insert", "links.pdf");
/** Opens with the password `user`. */
const ENCRYPTED = corpus("encryption", "r4-aes-128.pdf");
// What tests/corpus-generators/insert.py and split.py give the pages.
const FIRST: PdfPage = { content: "/X Do", rotation: 270, size: [100, 50] };
const SECOND: PdfPage = { ...FIRST, content: "3 w /X Do" };
const FORM_PAGE: PdfPage = { content: "0 0 m 100 100 l S", rotation: 0, size: [200, 200] };
const TITLE = "return (await pdf.infoDictionary()).title;";
const CIPHER = "return (await pdf.encryption()).cipher;";
const TOASTS = `[...document.querySelectorAll("[data-slot=toast]")].map((toast) => toast.textContent).join()`;
const REMEMBER = "Remember my files in this browser";
const KEY = 'document.querySelector("header .keep-key")';
const KEEPS = "on. Your files are remembered.";
const GONE = "off. Files are gone once you close this page.";
/** What there is when no file is. */
const WAITS = "on. Files you add are remembered.";

/** Whether the key that has files remembered can be pressed, and its tooltip, once they are `can` and `why`; and both. */
async function remembers(page: ToolPage, can: boolean, why: string): Promise<[found: unknown, expected: unknown]> {
  // Once pressed, a key has no tooltip until the pointer has left it.
  await page.hover(KEY);
  await page.hover('document.querySelector("h1")');
  await page.hover(KEY);
  const told = `[${KEY}?.ariaDisabled !== "true", [...document.querySelectorAll("[role=tooltip]")].find((tip) =>
  tip.checkVisibility())?.textContent.trim().replace(/\\s+/gu, " ")]`;
  const expected = [can, `${REMEMBER}: ${why}`];
  return [await page.settled(told, expected), expected];
}

/** Page script: `stored`, which gives the text of each file on the device, by its path. */
const STORED = `const stored = async (directory, path = "", found = {}) => {
  for await (const [name, handle] of (directory ?? (await navigator.storage.getDirectory())).entries()) {
    if (handle.kind === "directory") {
      await stored(handle, path + name + "/", found);
    } else {
      found[path + name] = new TextDecoder("latin1").decode(await (await handle.getFile()).arrayBuffer());
    }
  }
  return found;
};`;

/** The text of each file on the device, by its path, once page expression `check` of them, as `found`, is true. */
async function stored(page: ToolPage, check: string): Promise<Record<string, string>> {
  return (await page.run(`${STORED}
for (let left = 100; left > 0; left -= 1) {
  // One may be going just now.
  const found = await stored().catch(() => null);
  if (found && (${check})) {
    return found;
  }
  await new Promise((done) => setTimeout(done, 50));
}
throw new Error("timed out waiting for ${check.replaceAll('"', "'")} in " + JSON.stringify(Object.keys(await stored())));`)) as Record<
    string,
    string
  >;
}

/** Waits until the desk kept has files of `names`, and no write is under way, for which Chrome has a file beside it. */
async function kept(page: ToolPage, ...names: string[]): Promise<Record<string, string>> {
  const list = names.map((name) => `"name":${JSON.stringify(name)}`);
  const files = `((found["desk/desk.json"] ?? "").split('"sources":[')[0].match(/"name":"[^"]*"/gu)?.join() ?? "")`;
  const written = '!Object.keys(found).some((path) => path.endsWith(".crswap"))';
  return await stored(page, `${written} && ${files} === ${JSON.stringify(list.join())}`);
}

/** A PNG of one pixel, in Base64. */
const DOT = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAAAAAA6fptVAAAACklEQVR4nGNgAAAAAgABSK+kcQAAAABJRU5ErkJggg==";
const NOTHING = "Object.keys(found).length === 0";
/** Page expression: whether the browser asks before the page closes. */
const ASKS = "!dispatchEvent(new Event('beforeunload', { cancelable: true }))";
const TITLES = `[...document.querySelectorAll("[data-slot=toast-title]")].map((title) => title.textContent.trim())`;
/** Waits until all that is on the page is on the device. */
async function saved(page: ToolPage): Promise<void> {
  await page.run(`await until("all to be on the device", () => !(${ASKS}));`);
}

/** Runs `change` on each kept `source`. */
async function rewrite(page: ToolPage, change: string): Promise<void> {
  await page.run(`const home = await (await navigator.storage.getDirectory()).getDirectoryHandle("desk");
const handle = await home.getFileHandle("desk.json");
const desk = JSON.parse(await (await handle.getFile()).text());
for (const source of desk.sources) {
  ${change}
}
const writable = await handle.createWritable();
await writable.write(JSON.stringify(desk));
await writable.close();`);
}

/** Page script: has `name` of `holder` wait for `go()`. */
function hold(holder: string, name: string): string {
  return `{
  const held = ${holder}.${name};
  const gate = Promise.withResolvers();
  globalThis.go = gate.resolve;
  globalThis.reached = false;
  ${holder}.${name} = async function (...given) {
    globalThis.reached = true;
    await gate.promise;
    return await held.apply(this, given);
  };
}`;
}
/** Page script: waits until something waits for `go()`. */
const REACHED = 'await until("something held", () => globalThis.reached);';

/** Page script: makes `pdf` of 3 MB: pixels that differ, which a PDF holds as they are. */
const LARGE = `const pdf = await Document.create();
const canvas = new OffscreenCanvas(1000, 1000);
const context = canvas.getContext("2d");
const pixels = context.createImageData(1000, 1000);
pixels.data.forEach((_, index) => {
  pixels.data[index] = index % 4 === 3 ? 255 : (index * index) % 251;
});
context.putImageData(pixels, 0, 0);
const sheet = await pdf.insertBlankPage({ height: 100, width: 100 });
const image = new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer());
await sheet.drawImage(await Source.fromBytes(image), null, null, { height: 100, width: 100, x: 0, y: 0 });`;

/** Page expression: whether the button `name` can be pressed; null if it is not there. */
function enabled(name: string): string {
  return `([...document.querySelectorAll("button")].find((key) => nameOf(key) === ${JSON.stringify(name)})
  ?.matches(":not(:disabled, [aria-disabled=true])") ?? null)`;
}

it("on a first visit files are remembered without asking", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    assert.equal(await page.run('return localStorage.getItem("starlightpdf:keep");'), null);
    assert.equal(await page.settled(`${KEY}.ariaPressed`, "true"), "true");
    assert.deepEqual(...(await remembers(page, true, WAITS)));
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    assert.deepEqual(...(await remembers(page, true, KEEPS)));
    await page.reload();
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1", "Page 2"])));
  });
});

it("without files the page says that those added are kept, or why not, and nothing moves for it", {
  timeout: LIMIT,
}, async () => {
  const line = `document.querySelector(".empty-desk .keeping")?.innerText.replace(/\\s+/gu, " ").trim() ?? null`;
  const on = "Files you add are kept in this browser until you remove them. The pin at the top switches that off.";
  const places = `[".empty-desk", ".empty-desk h2", ".empty-desk .actions"].map((name) => {
  const { height, y } = document.querySelector(name).getBoundingClientRect();
  return [y, height].map(Math.round);
})`;
  for (const width of [1360, 390]) {
    await onTool(async (page) => {
      await page.resize(width, 844);
      assert.equal(await page.settled(line, on), on);
      const before = await page.run(`return ${places};`);
      await page.click(REMEMBER);
      assert.equal(await page.settled(line, ""), "");
      assert.deepEqual(await page.run(`return ${places};`), before);
      await page.click(REMEMBER);
      assert.equal(await page.settled(line, on), on);
      await page.reload("delete FileSystemFileHandle.prototype.createWritable;");
      const why = "This browser cannot remember files: download them before you close this page.";
      assert.equal(await page.settled(line, why), why);
      assert.deepEqual(await page.run(`return ${places};`), before);
    });
  }
});

it("a reload brings back the files, their order, names, turns, rows and details", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, FORM);
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1", "Page 2"], ["form-fields.pdf", "Page 1", "Page 2"])));
    await page.drag(pageOf("target.pdf", 1), pageOf("form-fields.pdf", 2), { x: 0.1, y: 0.5 });
    await page.click("Rotate right");
    await page.press("escape");
    await page.click("Rename form-fields.pdf");
    await page.fill("File name", "mixed");
    await page.press("enter");
    await page.click("Details");
    await page.fill("Title", "Kept title");
    await page.press("enter");
    await page.click("Close");
    await page.give(
      "long.pdf",
      `const pdf = await Document.create();
for (let index = 0; index < 30; index += 1) {
  await pdf.insertBlankPage({ height: 100, width: 100 });
}`,
    );
    await page.run(`await until("the long file", () => ${pageOf("long.pdf", 30)});`);
    await page.reach("Rows shown of long.pdf");
    await page.press("down");
    await page.click("More for long.pdf");
    await page.click("Move up", "menuitem");
    const desk = [
      ["target.pdf", "Page 1, page 2 of target.pdf"],
      ["long.pdf", ...Array.from({ length: 30 }, (_, index) => `Page ${index + 1}`)],
      ["mixed.pdf", "Page 1", "Page 2, page 1 of target.pdf, turned 90°", "Page 3, page 2 of form-fields.pdf"],
    ];
    assert.deepEqual(...(await page.desk(...desk)));
    await kept(page, "target.pdf", "long.pdf", "mixed.pdf");
    await page.reload();
    assert.deepEqual(...(await page.desk(...desk)));
    assert.deepEqual(...(await page.display("All 3 files", "Restored 3 files from last time")));
    const rows = `${inTray("long.pdf", "[role=separator]")}?.getAttribute("aria-valuetext") ?? null`;
    assert.equal(await page.settled(rows, "2 rows"), "2 rows");
    assert.equal(await page.settled(enabled("Undo"), false), false);
    assert.deepEqual(await page.pages("mixed.pdf"), [FORM_PAGE, { ...FIRST, rotation: 0 }, FORM_PAGE]);
    assert.deepEqual(await page.pages("target.pdf"), [SECOND]);
    assert.equal(await page.read("target.pdf", TITLE), "Kept title");
  });
});

it("a file that asks for its password comes back locked, and no password is kept", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(ENCRYPTED, LINKS);
    await page.fill("Password", "user");
    await page.press("enter");
    const before = await kept(page, "r4-aes-128.pdf", "links.pdf");
    assert.equal(String(before["desk/desk.json"]).includes("user"), false);
    await page.reload();
    const locked = ["r4-aes-128.pdf", "Page 1, locked"];
    const links = ["links.pdf", "Page 1", "Page 2", "Page 3"];
    assert.deepEqual(...(await page.desk(locked, links)));
    assert.equal(await page.settled(enabled("Download r4-aes-128.pdf"), false), false);
    // They take the focus, not the selection.
    await page.pick("r4-aes-128.pdf", 1);
    assert.equal(await page.settled('document.querySelectorAll("[role=option][aria-selected=true]").length', 0), 0);
    assert.equal(await page.settled("nameOf(document.activeElement)", "Page 1, locked"), "Page 1, locked");
    // Neither do its pages go, nor do others come.
    await page.drag(pageOf("r4-aes-128.pdf", 1), pageOf("links.pdf", 2), { x: 0.1, y: 0.5 });
    await page.drag(pageOf("links.pdf", 1), pageOf("r4-aes-128.pdf", 1), { x: 0.9, y: 0.5 });
    assert.deepEqual(...(await page.desk(locked, links)));
    await page.press("escape");
    // All but it.
    const all = await page.download("Download 1 file");
    const status = `nameOf(document.querySelector(".display-status"))`;
    const left = `${status}.startsWith("Saved without r4-aes-128.pdf (locked): links.pdf, ")`;
    assert.equal(await page.settled(left, true), true);
    assert.deepEqual(await page.pagesIn(all), await page.pages("links.pdf"));
    await page.click("Enter password for r4-aes-128.pdf");
    await page.fill("Password", "wrong");
    await page.press("enter");
    await page.run('await until("the error", () => document.body.textContent.includes("Wrong password"));');
    await page.press("escape");
    assert.deepEqual(...(await page.desk(locked, links)));
    await page.click("Enter password for r4-aes-128.pdf");
    await page.fill("Password", "user");
    await page.press("enter");
    assert.deepEqual(...(await page.desk(["r4-aes-128.pdf", "Page 1"], links)));
    assert.equal(await page.read("r4-aes-128.pdf", CIPHER, "user"), "Aes128");
    // What is kept has not changed by it, and is written again.
    await page.click("Rename links.pdf");
    await page.fill("File name", "other");
    await page.press("enter");
    const { "desk/desk.json": desk, ...sources } = await kept(page, "r4-aes-128.pdf", "other.pdf");
    const { "desk/desk.json": _, ...others } = before;
    assert.deepEqual(sources, others);
    assert.equal(String(desk).includes("user"), false);
    await page.reload();
    assert.deepEqual(...(await page.desk(locked, ["other.pdf", "Page 1", "Page 2", "Page 3"])));
  });
});

it("Remove all files empties the page and the browser, once agreed to", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    assert.equal(await page.settled(enabled("Remove all files"), null), null);
    await page.choose(TARGET, LINKS);
    await kept(page, "target.pdf", "links.pdf");
    await page.click("Remove all files");
    await page.click("Cancel");
    await kept(page, "target.pdf", "links.pdf");
    await page.click("Remove all files");
    const asked = `document.querySelector("[role=alertdialog]")?.textContent`;
    const text = "This removes them from this page and from this browser. It cannot be undone.";
    assert.equal(await page.settled(`${asked}?.includes(${JSON.stringify(text)})`, true), true);
    await page.click("Remove all");
    assert.deepEqual(...(await page.desk()));
    await stored(page, NOTHING);
    assert.equal(await page.settled(enabled("Undo"), false), false);
    await page.reload();
    assert.equal(await page.settled(enabled("Try a sample"), true), true);
    // The next file is remembered again, even once it is off the page, as Undo brings it back.
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    await page.click("More for target.pdf");
    await page.click("Remove", "menuitem");
    await kept(page);
    await page.click("Remove all files");
    await page.click("Remove all");
    await stored(page, NOTHING);
    assert.equal(await page.settled(enabled("Remove all files"), null), null);
  });
});

it("switched off, nothing is in the browser, and the files stay on the page", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    await page.click(REMEMBER);
    await stored(page, NOTHING);
    assert.deepEqual(await page.pages("target.pdf"), [FIRST, SECOND]);
    await page.choose(LINKS);
    assert.deepEqual(
      ...(await page.desk(["target.pdf", "Page 1", "Page 2"], ["links.pdf", "Page 1", "Page 2", "Page 3"])),
    );
    await page.click(REMEMBER);
    await kept(page, "target.pdf", "links.pdf");
    await page.click(REMEMBER);
    await stored(page, NOTHING);
    await page.reload();
    assert.equal(await page.settled(enabled("Try a sample"), true), true);
    assert.equal(await page.settled(`${KEY}.ariaPressed`, "false"), "false");
    assert.deepEqual(...(await remembers(page, true, GONE)));
  });
});

it("a second tab has files of its own that are not remembered, and says so", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    const before = await kept(page, "target.pdf");
    // Only a click lets a page open another tab.
    await page.run('document.querySelector("h1").onclick = () => { globalThis.tab ??= open("/"); };');
    await page.doubleClick('document.querySelector("h1")');
    const other = await page.run(`await until("the other page", () => tab.document?.querySelector(".display-status"));
await started({ contentWindow: tab });
const status = () => tab.document.querySelector(".display-status").textContent.trim();
await until("the other page to say so", () => status().startsWith("Open"));
const said = status();
const input = await until("its input", () => tab.document.querySelector("input[type=file]"));
const files = new tab.DataTransfer();
files.items.add(new tab.File([Uint8Array.fromBase64("${DOT}")], "dot.png"));
input.files = files.files;
input.dispatchEvent(new tab.Event("change", { bubbles: true }));
await until("its tray", () => tab.document.querySelector(".tray"));
await new Promise((done) => setTimeout(done, 500));
const key = tab.document.querySelector(".keep-key");
tab.document.querySelector(".promise-key").click();
const panel = await until("the panel", () => tab.document.querySelector("[role=dialog]")?.innerText);
return [said, panel.includes(said + "."), key.matches(":disabled, [aria-disabled=true]")];`);
    assert.deepEqual(other, ["Open in another tab: files here are remembered once it is closed", true, false]);
    assert.deepEqual(await kept(page, "target.pdf"), before);
    // Loaded again, the first has its files, not the second.
    await page.reload();
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1", "Page 2"])));
    assert.deepEqual(...(await remembers(page, true, KEEPS)));
  });
});

it("once the tab that had the files is closed, another brings them in, however long it took", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, FORM);
    await kept(page, "target.pdf", "form-fields.pdf");
    const icon = `${KEY}.querySelector("svg").innerHTML`;
    const on = await page.run(`return ${icon};`);
    // As a tab opened beside one that stays open for long: longer than anyone would let a page wait.
    await page.reload(`sessionStorage.clear();
navigator.locks.request("starlightpdf:desk", () => new Promise((done) => { globalThis.closeOther = done; }));`);
    await page.run("await new Promise((done) => setTimeout(done, 12_000));");
    const why = "Open in another tab: files here are remembered once it is closed.";
    assert.deepEqual(...(await remembers(page, true, `on. ${why}`)));
    assert.equal(await page.settled(icon, on), on);
    await page.choose(LINKS);
    const links = ["links.pdf", "Page 1", "Page 2", "Page 3"];
    assert.deepEqual(...(await page.desk(links)));
    await page.run("closeOther();");
    const all = [links, ["target.pdf", "Page 1", "Page 2"], ["form-fields.pdf", "Page 1", "Page 2"]];
    assert.deepEqual(...(await page.desk(...all)));
    assert.deepEqual(...(await page.display("All 3 files", "Brought in 2 files from the other tab")));
    await kept(page, "links.pdf", "target.pdf", "form-fields.pdf");
  });
});

it("files come back even if the page before is slow to go", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    // As a page that is still being closed has it.
    await page.reload(
      'navigator.locks.request("starlightpdf:desk", () => new Promise((done) => setTimeout(done, 5000)));',
    );
    const why = "Open in another tab: files here are remembered once it is closed.";
    assert.deepEqual(...(await remembers(page, true, `on. ${why}`)));
    // What was added meanwhile stays.
    await page.choose(LINKS);
    const files = [
      ["links.pdf", "Page 1", "Page 2", "Page 3"],
      ["target.pdf", "Page 1", "Page 2"],
    ];
    assert.deepEqual(...(await page.desk(...files)));
    await kept(page, "links.pdf", "target.pdf");
    await page.reload();
    assert.deepEqual(...(await page.desk(...files)));
  });
});

it("left for another page and come back to by its address, the page never speaks of another tab", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    const status = 'document.querySelector(".display-status")?.textContent.trim()';
    const keeping = 'document.querySelector("[data-keeping]")?.dataset.keeping';
    // The page left still has its turn while the next one starts, for as long as the browser takes: so more than once.
    await page.visit("/docs");
    for (const path of ["/?a", "/?b", "/?c", "/?d"]) {
      await page.visit(
        path,
        `globalThis.told = new Set();
setInterval(() => {
  told.add(${keeping});
  told.add(${status});
}, 10);`,
      );
      assert.equal(await page.settled(keeping, "on"), "on");
      const restored = "Restored target.pdf from last time";
      assert.equal(await page.settled(status, restored), restored);
      const wrong = await page.run("return [...told].filter((text) => /elsewhere|other tab|another tab/u.test(text));");
      assert.deepEqual(wrong, []);
    }
  });
});

it("a file that the browser has no room for is named once, and remembered when there is room", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    await page.limit(1);
    await page.choose(LINKS, FORM, corpus("images", "c2-b8.png"));
    const names = "links.pdf, form-fields.pdf, and c2-b8.pdf";
    const titles = `[...document.querySelectorAll("[data-slot=toast-title]")].map((title) => title.textContent.trim())`;
    assert.deepEqual(await page.settled(titles, ["3 files are not remembered"]), ["3 files are not remembered"]);
    const why = `${names} are not remembered: the browser has no room left.`;
    assert.deepEqual(...(await remembers(page, true, `on. ${why}`)));
    assert.equal(await page.settled('document.querySelector(".kept")', null), null);
    assert.equal((await page.pages("links.pdf")).length, 3);
    // With room again, the next change remembers all.
    await page.limit(100_000_000);
    await page.pick("target.pdf", 1);
    await page.click("Rotate right");
    await kept(page, "target.pdf", "links.pdf", "form-fields.pdf", "c2-b8.pdf");
    assert.deepEqual(...(await remembers(page, true, KEEPS)));
    assert.deepEqual(await page.settled(titles, []), []);
  });
});

it("with no room left, switching off still deletes what is remembered", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    await page.limit(1);
    await page.choose(LINKS);
    const why = "links.pdf is not remembered: the browser has no room left.";
    assert.deepEqual(...(await remembers(page, true, `on. ${why}`)));
    await page.click(REMEMBER);
    await stored(page, NOTHING);
    assert.deepEqual(await page.pages("target.pdf"), [FIRST, SECOND]);
  });
});

it("switched off while the files are being brought back, none stays in the browser", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    await saved(page);
    await page.reload(hold("FileSystemDirectoryHandle.prototype", "getFileHandle"));
    await page.run(REACHED);
    await page.click(REMEMBER);
    await page.run("globalThis.go();");
    await stored(page, NOTHING);
    assert.deepEqual(await page.pages("target.pdf"), [FIRST, SECOND]);
  });
});

/** Page script: has `name` of `holder` fail once if its first argument is `given`, if that is not undefined. */
function failOnce(holder: string, name: string, given?: string): string {
  return `{
  const held = ${holder}.${name};
  ${holder}.${name} = async function (...all) {
    if (${given === undefined} || all[0] === ${JSON.stringify(given)}) {
      ${holder}.${name} = held;
      throw new DOMException("Not now", "InvalidStateError");
    }
    return await held.apply(this, all);
  };
}`;
}

it("what cannot be read when the page opens can be deleted, and files are remembered again", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    await saved(page);
    await page.reload(failOnce("FileSystemFileHandle.prototype", "getFile"));
    const why = "What was remembered cannot be read, so files are not remembered. Remove all files to start again.";
    assert.deepEqual(...(await remembers(page, false, `off. ${why}`)));
    await page.click("Remove all files");
    await page.click("Remove all");
    await stored(page, NOTHING);
    assert.deepEqual(...(await remembers(page, true, WAITS)));
    await page.choose(LINKS);
    await kept(page, "links.pdf");
  });
});

it("if the files cannot be deleted, the switch stays on and they stay remembered", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    await saved(page);
    await page.run(failOnce("FileSystemDirectoryHandle.prototype", "removeEntry", "desk"));
    await page.click(REMEMBER);
    const told = ["Your files are still in this browser"];
    assert.deepEqual(await page.settled(TITLES, told), told);
    const on = `${KEY}.ariaPressed`;
    assert.equal(await page.settled(on, "true"), "true");
    await kept(page, "target.pdf");
    await page.click(REMEMBER);
    await stored(page, NOTHING);
  });
});

it("a second tab can switch remembering off for all, but removes only its own files", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    await page.run('document.querySelector("h1").onclick = () => { globalThis.tab ??= open("/"); };');
    await page.doubleClick('document.querySelector("h1")');
    // In the other tab.
    const there = `const all = (selector) => [...tab.document.querySelectorAll(selector)];
const press = async (name) => (await until(name, () => all("button").find((key) => key.textContent.trim() === name))).click();
const flip = () => all(".keep-key")[0].click();
`;
    await page.run(`await until("the other page", () => tab.document?.querySelector("[data-keeping=elsewhere]"));
${there}
const files = new tab.DataTransfer();
files.items.add(new tab.File([Uint8Array.fromBase64("${DOT}")], "dot.png"));
const input = all("input[type=file]")[0];
input.files = files.files;
input.dispatchEvent(new tab.Event("change", { bubbles: true }));
await until("its tray", () => all(".tray")[0]);
flip();`);
    await stored(page, NOTHING);
    assert.deepEqual(...(await remembers(page, true, GONE)));
    assert.deepEqual(await page.pages("target.pdf"), [FIRST, SECOND]);
    await page.run(`${there}flip();`);
    const before = await kept(page, "target.pdf");
    const said = await page.run(`${there}
await press("Your files stay on your device");
const panel = await until("the panel", () => all("[role=dialog]")[0]?.innerText);
await press("Remove all files");
const asked = await until("the question", () => all("[role=alertdialog]")[0]?.innerText);
await press("Remove all");
await until("no files", () => all(".tray").length === 0);
return [panel, asked].map((text) => text.includes("from this page only") && text.includes("the other tab"));`);
    assert.deepEqual(said, [true, true]);
    assert.deepEqual(await kept(page, "target.pdf"), before);
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1", "Page 2"])));
  });
});

it("the browser asks before the page closes only if files would be lost", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    assert.equal(await page.run(`return ${ASKS};`), false);
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    await saved(page);
    // While a file is being written, as a page that closes ends no write.
    await page.run(hold("FileSystemFileHandle.prototype", "createWritable"));
    await page.choose(LINKS);
    await page.run(REACHED);
    assert.equal(await page.settled(ASKS, true), true);
    assert.deepEqual(...(await remembers(page, true, "on. Saving…")));
    // Closed all the same, what was not whole does not come back.
    await page.reload();
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1", "Page 2"])));
    assert.deepEqual(await page.settled(TITLES, []), []);
    await saved(page);
    assert.deepEqual(...(await remembers(page, true, KEEPS)));
    await page.click(REMEMBER);
    assert.equal(await page.settled(ASKS, true), true);
  });
});

it("switched off and on again at once, the files are remembered", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    // Once switched off, the files are read into memory first.
    await page.run(hold("Blob.prototype", "arrayBuffer"));
    await page.click(REMEMBER);
    await page.run(REACHED);
    await page.click(REMEMBER);
    await page.run("globalThis.go();");
    await saved(page);
    await kept(page, "target.pdf");
    assert.deepEqual(...(await remembers(page, true, KEEPS)));
    await page.reload();
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1", "Page 2"])));
  });
});

/** The titles of the bookmarks of `pdf`, and its own. */
const TEXTS = `const infos = await Promise.all((await Array.fromAsync(pdf.bookmarks())).map((found) => found.info()));
return [(await pdf.infoDictionary()).title, ...infos.map(({ title }) => title)];`;

it("of a PDF that takes a password, no text is kept that it protects, nor what was typed into it", {
  timeout: LIMIT,
}, async () => {
  const secrets = ["Merger", "Typed title", "Typed note"];
  await onTool(async (page) => {
    /** Fails if a secret is on the device, as Latin or UTF-16 text (ISO 32000-2:2020, 7.9.2.2). */
    async function clean(): Promise<void> {
      await saved(page);
      const found = Object.values(await stored(page, `"desk/desk.json" in found`)).join("\n");
      for (const secret of secrets) {
        assert.equal(found.includes(secret), false, secret);
        assert.equal(found.includes([...secret].join("\0")), false, secret);
      }
    }
    async function unlock(name: string): Promise<void> {
      await page.click(`Enter password for ${name}`);
      await page.fill("Password", "user");
      await page.press("enter");
    }
    const bytes = (await readFile(ENCRYPTED)).join(",");
    await page.give(
      "secret.pdf",
      `const pdf = await Document.open(await Source.fromBytes(new Uint8Array([${bytes}])), null, { password: "user" });
await pdf.insertBlankPage({ height: 100, width: 100 });
await pdf.addBookmark(null, { target: "#page=1", title: "Merger" });`,
    );
    await page.fill("Password", "user");
    await page.press("enter");
    assert.deepEqual(...(await page.desk(["secret.pdf", "Page 1", "Page 2"])));
    await clean();
    await page.click("Details");
    await page.fill("Title", "Typed title");
    await page.fill("New bookmark", "Typed note");
    await page.press("enter");
    await page.click("Close");
    await clean();
    await page.reload();
    assert.deepEqual(...(await page.desk(["secret.pdf", "Page 1, locked", "Page 2, locked"])));
    // Written again while it is locked.
    await page.click("Rename secret.pdf");
    await page.fill("File name", "other");
    await page.press("enter");
    await kept(page, "other.pdf");
    await clean();
    await page.reload();
    await unlock("other.pdf");
    assert.deepEqual(...(await page.desk(["other.pdf", "Page 1", "Page 2"])));
    assert.deepEqual(await page.read("other.pdf", TEXTS, "user"), ["Typed title", "Merger", "Typed note"]);
    // A download of what is left takes no password; what is kept does.
    await page.pick("other.pdf", 2);
    await page.click("Delete");
    assert.deepEqual(...(await page.desk(["other.pdf", "Page 1"])));
    await clean();
    await page.reload();
    await unlock("other.pdf");
    assert.deepEqual(...(await page.desk(["other.pdf", "Page 1"])));
    assert.deepEqual(await page.read("other.pdf", TEXTS), ["Typed title", "Merger", "Typed note"]);
  });
});

it("while a file takes a password, no copy that opens without one is kept for undo and redo", {
  timeout: LIMIT,
}, async () => {
  /** Waits until the device has `count` PDFs that do not say that they are encrypted (ISO 32000-2:2020, 7.5.5). */
  async function bare(page: ToolPage, count: number): Promise<void> {
    const pdfs = 'Object.values(found).filter((text) => text.startsWith("%PDF-") && !text.includes("/Encrypt"))';
    await stored(page, `"desk/desk.json" in found && ${pdfs}.length === ${count}`);
  }
  await onTool(async (page) => {
    await page.choose(ENCRYPTED);
    await page.fill("Password", "user");
    await page.press("enter");
    await page.click("Unlock");
    await page.click("Resize");
    await page.click("Resize now");
    await bare(page, 1);
    await page.click("Undo");
    await bare(page, 0);
    await page.click("Undo");
    await saved(page);
    await bare(page, 0);
    await page.click("Redo");
    await page.click("Redo");
    await bare(page, 1);
    await saved(page);
    await page.reload();
    assert.deepEqual(...(await page.desk(["r4-aes-128.pdf", "Page 1"])));
    assert.equal(await page.read("r4-aes-128.pdf", CIPHER), "Unencrypted");
  });
});

it("what is off the page makes room, at once if there is none", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.limit(5_000_000);
    await page.give("one.pdf", LARGE);
    await kept(page, "one.pdf");
    await page.click("More for one.pdf");
    await page.click("Remove", "menuitem");
    await kept(page);
    await page.give("two.pdf", LARGE);
    await kept(page, "two.pdf");
    assert.deepEqual(...(await remembers(page, true, KEEPS)));
    // What only undo has is there still.
    await page.click("Undo");
    await page.click("Undo");
    assert.equal((await page.pages("one.pdf")).length, 1);
    // Once neither undo nor redo has it, it goes from the device.
    await page.pick("one.pdf", 1);
    await page.click("Rotate right");
    await kept(page, "one.pdf");
    await stored(page, "Object.keys(found).length === 2");
  });
});

it("that the last changes are not remembered is told until they are", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    await page.limit(1);
    await page.pick("target.pdf", 1);
    await page.click("Rotate right");
    const told = ["Your last changes are not remembered"];
    assert.deepEqual(await page.settled(TITLES, told), told);
    const why = "Your last changes are not remembered: the browser has no room left.";
    assert.deepEqual(...(await remembers(page, true, `on. ${why}`)));
    assert.equal(await page.settled(ASKS, true), true);
    await page.limit(100_000_000);
    await page.click("Rotate right");
    await saved(page);
    assert.deepEqual(await page.settled(TITLES, []), []);
  });
});

it("a form with no field that can be filled is told from none, also as an earlier version kept it", {
  timeout: LIMIT,
}, async () => {
  const kinds = (await readFile(corpus("forms", "kinds.pdf"))).join(",");
  const key = '[...document.querySelectorAll(".console button")].find((one) => nameOf(one) === "Fill form")';
  const tip = `[...document.querySelectorAll("[role=tooltip]")].find((one) => one.checkVisibility())?.textContent.trim()`;
  const why = "Only fields that cannot be filled here yet";
  await onTool(async (page) => {
    // Left are its push button and its signature field, which is not signed.
    await page.give(
      "unfillable.pdf",
      `const pdf = await Document.open(await Source.fromBytes(new Uint8Array([${kinds}])));
for (const field of await Array.fromAsync(pdf.fields())) {
  if (!["Button", "Signature"].includes((await field.info()).kind)) {
    await field.delete();
  }
}`,
    );
    await kept(page, "unfillable.pdf");
    await saved(page);
    await page.hover(key);
    assert.equal(await page.settled(tip, why), why);
    await rewrite(page, 'delete source.formed; source.loses = ["form fields"];');
    await page.reload();
    await kept(page, "unfillable.pdf");
    await page.hover(key);
    assert.equal(await page.settled(tip, why), why);
  });
});

it("a file kept when no tick box could be filled is asked about again, once", { timeout: LIMIT }, async () => {
  const files = [
    [corpus("forms", "buttons.pdf"), "buttons.pdf", true],
    // It has a signature field alone.
    [corpus("signatures", "approval.pdf"), "approval.pdf", false],
  ] as const;
  for (const [file, name, fills] of files) {
    await onTool(async (page) => {
      await page.choose(file);
      await kept(page, name);
      await saved(page);
      await rewrite(page, "delete source.fills; source.fillable = false;");
      await page.reload();
      const off = `[...document.querySelectorAll(".console button")].find((key) => nameOf(key) === "Fill form")?.ariaDisabled === "true"`;
      assert.equal(await page.settled(off, !fills), !fills, name);
      await stored(page, `found["desk/desk.json"]?.includes('"fills":${fills}')`);
      // The answer kept now is taken, though it is false.
      await rewrite(page, `source.fills = ${!fills};`);
      await page.reload();
      await kept(page, name);
      // Written after anything asked.
      await page.pick(name, 1);
      await page.click("Rotate right");
      await saved(page);
      assert.equal(await page.settled(off, fills), fills, name);
      await stored(page, `found["desk/desk.json"]?.includes('"fills":${!fills}')`);
    });
  }
});

it("what changes is kept while a second form is still to be asked about", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("forms", "buttons.pdf"));
    await kept(page, "buttons.pdf");
    await page.choose(FORM);
    await kept(page, "buttons.pdf", "form-fields.pdf");
    await saved(page);
    await rewrite(page, "delete source.fills; source.fillable = false;");
    // Each is asked for its fields once `go()` was called as many times.
    await page.reload(`let library;
const gates = [Promise.withResolvers(), Promise.withResolvers()];
globalThis.asked = 0;
let gone = 0;
globalThis.go = () => gates[gone++].resolve();
Object.defineProperty(globalThis, "starlightpdf", {
  configurable: true,
  get: () => library,
  set(given) {
    library = given;
    const { fields } = given.Document.prototype;
    given.Document.prototype.fields = async function* () {
      await gates[globalThis.asked++]?.promise;
      yield* fields.call(this);
    };
  },
});`);
    await page.run('await until("the first asked about", () => globalThis.asked === 1);');
    await page.pick("buttons.pdf", 1);
    await page.click("Rotate right");
    await page.run('globalThis.go();\nawait until("the second asked about", () => globalThis.asked === 2);');
    assert.equal(await page.settled(ASKS, false), false);
    await page.run("globalThis.go();");
  });
});

it("a file that cannot be brought back is named once", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    await kept(page, "links.pdf");
    await page.run(`const home = await (await navigator.storage.getDirectory()).getDirectoryHandle("desk");
const { sources } = JSON.parse(await (await (await home.getFileHandle("desk.json")).getFile()).text());
await home.removeEntry(sources[0].id);`);
    await page.reload();
    const told = ["Cannot bring back links.pdf"];
    assert.deepEqual(await page.settled(TITLES, told), told);
    await stored(page, '!("desk/desk.json" in found)');
    await page.reload();
    assert.deepEqual(...(await remembers(page, true, WAITS)));
    assert.deepEqual(await page.run(`return ${TITLES};`), []);
  });
});

it("a tab loaded again has its files, also beside one opened from it that was", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    await page.run('document.querySelector("h1").onclick = () => { globalThis.tab ??= open("/"); };');
    await page.doubleClick('document.querySelector("h1")');
    const elsewhere = `await until("the other page", () => !tab.old && tab.document?.querySelector("[data-keeping=elsewhere]"));`;
    await page.run(`${elsewhere}
tab.old = true;
tab.location.reload();
${elsewhere}`);
    await page.reload();
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1", "Page 2"])));
    assert.deepEqual(...(await remembers(page, true, KEEPS)));
  });
});

it("switching off waits for a check that reads the files", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    await page.run(hold("globalThis.starlightpdf.Source", "fromBlob"));
    await page.click("Repair");
    await page.run(REACHED);
    await page.click(REMEMBER);
    // As long as deleting them would take.
    await page.run("await new Promise((done) => setTimeout(done, 500)); globalThis.go();");
    await stored(page, NOTHING);
    const said = 'document.querySelector("[role=dialog]").textContent.includes("No problems found")';
    assert.equal(await page.settled(said, true), true);
  });
});

it("a file that still does not open is said to be so by the display too", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(FORM);
    await kept(page, "form-fields.pdf");
    await saved(page);
    await page.run(`const home = await (await navigator.storage.getDirectory()).getDirectoryHandle("desk");
const { sources } = JSON.parse(await (await (await home.getFileHandle("desk.json")).getFile()).text());
const writable = await (await home.getFileHandle(sources[0].id)).createWritable();
await writable.write(new Uint8Array(sources[0].size));
await writable.close();`);
    await page.reload();
    await page.click("Try form-fields.pdf again");
    assert.deepEqual(...(await page.display("form-fields.pdf is not readable", "form-fields.pdf not opened")));
  });
});

it("what a check found is there after a reload", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Opening it finds one of its two faults, reading all of it the other.
    await page.choose(corpus("repair", "two-faults.pdf"));
    await kept(page, "two-faults.pdf");
    await page.click("Repair");
    const marks = '[...document.querySelectorAll(".tray-mark")].map((mark) => mark.textContent.trim())';
    assert.deepEqual(await page.settled(marks, ["2 problems found"]), ["2 problems found"]);
    await stored(page, `found["desk/desk.json"]?.includes('"complete":true')`);
    await page.reload();
    assert.deepEqual(await page.settled(marks, ["2 problems found"]), ["2 problems found"]);
  });
});

it("what is damaged in the browser is named, and the rest comes back", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, LINKS, FORM);
    await kept(page, "target.pdf", "links.pdf", "form-fields.pdf");
    // One file's bytes are gone, and another's are of no PDF.
    await page.run(`const home = await (await navigator.storage.getDirectory()).getDirectoryHandle("desk");
const { sources } = JSON.parse(await (await (await home.getFileHandle("desk.json")).getFile()).text());
await home.removeEntry(sources.find(({ name }) => name === "links.pdf").id);
const { id, size } = sources.find(({ name }) => name === "form-fields.pdf");
const writable = await (await home.getFileHandle(id)).createWritable();
await writable.write(new Uint8Array(size));
await writable.close();`);
    await page.reload();
    assert.equal(await page.settled(`${TOASTS}.includes("Cannot bring back links.pdf")`, true), true);
    const why = `${inTray("form-fields.pdf", ".tray-why")}?.textContent.trim()`;
    assert.equal(await page.settled(why, "It cannot be read any more."), "It cannot be read any more.");
    assert.deepEqual(await page.pages("target.pdf"), [FIRST, SECOND]);
    await page.click("More for form-fields.pdf");
    await page.click("Remove", "menuitem");
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1", "Page 2"])));
    for (const text of ['{"files":[', '{"files":[],"sources":[],"version":"0"}']) {
      await kept(page, "target.pdf");
      await page.run(`const home = await (await navigator.storage.getDirectory()).getDirectoryHandle("desk");
const writable = await (await home.getFileHandle("desk.json")).createWritable();
await writable.write(${JSON.stringify(text)});
await writable.close();`);
      await page.reload();
      assert.equal(await page.settled(`${TOASTS}.includes("cannot be read")`, true), true, text);
      await page.choose(TARGET);
      assert.deepEqual(...(await page.desk(["target.pdf", "Page 1", "Page 2"])));
    }
  });
});

it("what a newer version of the page remembered stays as it is, and the page says so", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await kept(page, "target.pdf");
    await saved(page);
    await rewrite(page, "desk.version = String(Number(desk.version) + 1);");
    const before = await kept(page, "target.pdf");
    await page.reload();
    assert.equal(await page.settled(`${TOASTS}.includes("newer version")`, true), true);
    await page.choose(LINKS);
    const why =
      "What was remembered is from a newer version of this page, so files are not remembered. Reload for that version.";
    assert.deepEqual(...(await remembers(page, false, `off. ${why}`)));
    await page.click("Remove all files");
    await page.click("Remove all");
    assert.deepEqual(...(await page.desk()));
    // Once it is done, there is nothing more to remove.
    assert.equal(await page.settled(enabled("Remove all files"), null), null);
    assert.deepEqual(await stored(page, "true"), before);
  });
});

it("a browser that cannot remember files says so, and has them", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.reload("delete FileSystemFileHandle.prototype.createWritable;");
    const why = "This browser cannot remember files: download them before you close this page.";
    assert.deepEqual(...(await remembers(page, false, `off. ${why}`)));
    await page.choose(TARGET);
    assert.deepEqual(await page.pages("target.pdf"), [FIRST, SECOND]);
    await stored(page, NOTHING);
  });
});
