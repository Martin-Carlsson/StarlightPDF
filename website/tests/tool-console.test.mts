// The console, its display and panels, and the page around it.
import assert from "node:assert/strict";
import { it } from "node:test";
import { browse } from "./browser.mts";
import { corpus, inTray, LIMIT, onTool, unzip } from "./tool.mts";

/** What the browser's console says when the library or a panel does not load. */
const NO_WORKER = /the StarlightPDF worker failed to start/u;
const NO_PANEL = /^TypeError: Failed to fetch dynamically imported module/u;
const TARGET = corpus("insert", "target.pdf");
const LINKS = corpus("insert", "links.pdf");
/** Opens with the password `user`. */
const ENCRYPTED = corpus("encryption", "r4-aes-128.pdf");
/** Opens with the empty password. */
const NO_PASSWORD = corpus("encryption", "r3-empty-user-password.pdf");
const TWO = ["target.pdf", "Page 1", "Page 2"];
const THREE = ["links.pdf", "Page 1", "Page 2", "Page 3"];
const PLANNED = ["Sign digitally", "OCR", "Convert to other formats"];
/** The name of the key of each, and how its panel's heading starts. */
const PANELS = [
  ["Split", "Split"],
  ["Pages per sheet", "Pages per sheet (N-up):"],
  ["Resize", "Resize"],
  ["Compress", "Compress"],
  ["Details", "Details of"],
  ["Images", "Images of"],
  ["Repair", "Repair"],
  ["Watermark", "Watermark on"],
  ["Page numbers", "Page numbers on"],
  ["Comments", "Comments in"],
  ["Find", "Find in"],
  ["Protect", "Protect"],
] as const;
const TITLE = 'document.querySelector("[role=dialog] h2")?.textContent ?? null';
const TOOLTIP =
  '[...document.querySelectorAll("[role=tooltip]")].find((tip) => tip.checkVisibility())?.textContent.trim() ?? null';
const SPLIT = "Split target.pdf";
const FITS = `document.documentElement.scrollWidth <= document.documentElement.clientWidth &&
  [...document.querySelectorAll(".masthead *")].every((found) => found.getBoundingClientRect().right <= innerWidth)`;

it("the root page has the GitHub link and theme key of the docs, shares the theme, and follows the system again", {
  timeout: LIMIT,
}, async () => {
  const { report } = await browse(`const visible = (element) => element.checkVisibility({ visibilityProperty: true });
const toggleOf = (frame) => frame.contentDocument.querySelector('button[aria-label="Theme"]');
const header = (frame) => {
  const link = frame.contentDocument.querySelector('a[href="https://github.com/Martin-Carlsson/StarlightPDF"]');
  const toggle = toggleOf(frame);
  return {
    // Of the scheme there is.
    icons: toggle && [...toggle.querySelectorAll("svg")].filter(visible).map((found) => found.classList.contains("moon")),
    link: link && visible(link) && link.innerText.trim(),
    toggle: toggle && visible(toggle),
  };
};
const scheme = (frame) => frame.contentWindow.getComputedStyle(frame.contentDocument.documentElement).colorScheme;
const tool = await open("/");
await started(tool);
const docs = await open("/docs");
const headers = { docs: header(docs), tool: header(tool) };
if (!headers.tool.toggle) {
  return { headers };
}
const system = matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
toggleOf(tool).click();
const chosen = await open("/docs");
const onDocs = scheme(chosen);
await started(chosen);
toggleOf(chosen).click();
const last = await open("/");
const followed = last.contentDocument.documentElement.dataset.colorScheme ?? "system";
return { followed, headers, themes: { onDocs: onDocs !== system && onDocs, onTool: scheme(last) }, system };`);
  const { text } = report as { text?: { headers?: { docs?: { link?: string } }; system?: string } };
  const header = { icons: [text?.system === "dark"], link: text?.headers?.docs?.link, toggle: true };
  assert.ok(header.link?.startsWith("GitHub"), JSON.stringify(report));
  const system = text?.system;
  assert.deepEqual(report, {
    ok: true,
    text: {
      followed: "system",
      headers: { docs: header, tool: header },
      system,
      themes: { onDocs: system === "dark" ? "light" : "dark", onTool: "light dark" },
    },
  });
});

it("the display says what the keys act on: everything, a file, pages", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    assert.deepEqual(...(await page.display("No files", "Ready")));
    await page.choose(TARGET);
    assert.deepEqual(...(await page.display("target.pdf", "target.pdf added")));
    await page.choose(LINKS);
    assert.deepEqual(...(await page.display("All 2 files", "links.pdf added")));
    await page.click("Select links.pdf", "checkbox");
    assert.deepEqual(...(await page.display("links.pdf", "Ready")));
    await page.pick("links.pdf", 1);
    assert.deepEqual(...(await page.display("1 page in links.pdf", "Ready")));
    await page.pick("target.pdf", 1, "ctrlKey");
    assert.deepEqual(...(await page.display("2 pages in 2 files", "Ready")));
    await page.shortcut("a");
    assert.deepEqual(...(await page.display("All 5 pages selected", "Ready")));
    await page.pick("links.pdf", 1);
    await page.pick("target.pdf", 1, "ctrlKey");
    await page.click("Delete");
    assert.deepEqual(...(await page.display("All 2 files", "2 pages deleted")));
    await page.click("Undo");
    assert.deepEqual(...(await page.display("2 pages in 2 files", "Undone: 2 pages deleted")));
  });
});

it("what a tool acts on is on its key, on its panel and, once done, on the display", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(NO_PASSWORD, TARGET, LINKS);
    assert.deepEqual(...(await page.desk(["r3-empty-user-password.pdf", "Page 1"], TWO, THREE)));
    const compress = '[...document.querySelectorAll(".console button")].find((key) => nameOf(key) === "Compress")';
    await page.hover(compress);
    assert.equal(await page.settled(TOOLTIP, "Compress all 3 files"), "Compress all 3 files");
    await page.click("Compress");
    assert.equal(await page.settled(TITLE, "Compress all 3 files"), "Compress all 3 files");
    await page.pick("links.pdf", 2);
    assert.equal(await page.settled(TITLE, "Compress links.pdf"), "Compress links.pdf");
    await page.pick("target.pdf", 2, "ctrlKey");
    assert.equal(await page.settled(TITLE, "Compress 2 files"), "Compress 2 files");
    await page.click("Images");
    assert.equal(await page.settled(TITLE, "Images of 2 pages in 2 files"), "Images of 2 pages in 2 files");
    await page.click("Comments");
    assert.equal(await page.settled(TITLE, "Comments on 2 pages of 2 files"), "Comments on 2 pages of 2 files");
    await page.click("Close");
    await page.click("Clear selection");
    assert.deepEqual(...(await page.display("All 3 files", "Nothing selected: acting on all")));
    await page.click("Unlock");
    assert.deepEqual(...(await page.display("All 3 files", "Unlocked r3-empty-user-password.pdf")));
  });
});

it("a disabled key says why", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    /** What the keys of `expected` say on hover. */
    async function check(expected: Readonly<Record<string, string>>): Promise<void> {
      for (const [name, reason] of Object.entries(expected)) {
        await page.hover(`[...document.querySelectorAll(".console button")].find((key) => nameOf(key) === "${name}")`);
        assert.equal(await page.settled(TOOLTIP, reason), reason, name);
      }
    }
    await check({ Delete: "Add files first", Merge: "Add files first", Unlock: "Add files first" });
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    const reasons = {
      Delete: "Select pages first",
      Merge: "Needs two files",
      "Move to": "Select pages first",
      Later: "Tools that are not implemented yet",
      "Fill form": "No file has a form",
      Signatures: "No file has a signature",
      Redo: "Nothing to redo",
      Unlock: "No file has a password",
    };
    await check(reasons);
  });
});

it("a panel whose files are merged or gone says so, and goes on once they are back", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(`globalThis.thrown = [];
for (const type of ["error", "unhandledrejection"]) {
  addEventListener(type, ({ message, reason }) => globalThis.thrown.push(String(reason ?? message)));
}`);
    await page.choose(TARGET, LINKS);
    assert.deepEqual(...(await page.desk(TWO, THREE)));
    for (const [name, title] of PANELS) {
      // Details is about one file unless told otherwise.
      const both = `${title} ${name === "Details" ? "target.pdf" : "all 2 files"}`;
      await page.click(name);
      assert.equal(await page.settled(TITLE, both), both);
      await page.click("Merge");
      assert.equal(await page.settled(TITLE, `${title} merged.pdf`), `${title} merged.pdf`);
      await page.click("More for merged.pdf");
      await page.click("Remove", "menuitem");
      assert.equal(await page.settled(TITLE, `${name}: no files`), `${name}: no files`);
      await page.click("Undo");
      await page.click("Undo");
      assert.equal(await page.settled(TITLE, both), both);
      await page.click("Close");
    }
    assert.deepEqual(await page.run("return globalThis.thrown;"), []);
  });
});

it("with only a locked file, every control says to unlock it", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(ENCRYPTED);
    await page.fill("Password", "user");
    await page.press("enter");
    assert.deepEqual(...(await page.desk(["r4-aes-128.pdf", "Page 1"])));
    await page.run('await until("it is remembered", () => document.querySelector(".kept"));');
    await page.reload();
    assert.deepEqual(...(await page.desk(["r4-aes-128.pdf", "Page 1, locked"])));
    assert.deepEqual(...(await page.display("r4-aes-128.pdf is locked", "Restored r4-aes-128.pdf from last time")));
    const why = "Enter the file's password first";
    for (const name of [
      "Rotate right",
      "Move to",
      "Compress",
      "Download",
      "Download r4-aes-128.pdf",
      "Add files to r4-aes-128.pdf",
      "Add blank page to r4-aes-128.pdf",
    ]) {
      await page.hover(`[...document.querySelectorAll("button")].find((key) => nameOf(key) === "${name}")`);
      assert.equal(await page.settled(TOOLTIP, why), why, name);
    }
    await page.click("More for r4-aes-128.pdf");
    const items = `Object.fromEntries([...document.querySelectorAll("[role=menuitem][aria-disabled=true]")].map((item) =>
  item.innerText.trim().split(/\\s*\\n\\s*/u)))`;
    const reasons = {
      "Append to…": why,
      Download: why,
      Duplicate: why,
      "Move down": "Already last",
      "Move up": "Already first",
      "Show all pages": "All pages show",
    };
    assert.deepEqual(
      await page.settled(`Object.entries(${items}).sort()`, Object.entries(reasons)),
      Object.entries(reasons),
    );
    await page.press("escape");
    // With one that is not, it is not said that there are too few, nor that a password would help.
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(["r4-aes-128.pdf", "Page 1, locked"], TWO)));
    for (const [name, reason, picked] of [
      ["Merge", why, false],
      ["Unlock", "The files selected have no password", true],
    ] as const) {
      if (picked) {
        await page.pick("target.pdf", 1);
      }
      await page.hover(`[...document.querySelectorAll(".console button")].find((key) => nameOf(key) === "${name}")`);
      assert.equal(await page.settled(TOOLTIP, reason), reason, name);
    }
    await page.shortcut("z");
    // Files are refused with that reason too.
    await page.drop([TARGET], inTray("r4-aes-128.pdf", "[data-end]"));
    const toast =
      'document.querySelector("[data-slot=toast]")?.innerText.includes("Enter the file\'s password first") ?? false';
    assert.equal(await page.settled(toast, true), true);
    assert.deepEqual(...(await page.desk(["r4-aes-128.pdf", "Page 1, locked"])));
    // Unlock opens it; pressed again it takes the password off.
    await page.click("Unlock");
    await page.fill("Password", "user");
    await page.press("enter");
    assert.deepEqual(...(await page.desk(["r4-aes-128.pdf", "Page 1"])));
    await page.click("Unlock");
    assert.deepEqual(...(await page.display("r4-aes-128.pdf", "Unlocked r4-aes-128.pdf")));
  });
});

it("a password given by the keyboard does not lose the focus", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    async function give(): Promise<void> {
      await page.fill("Password", "user");
      await page.press("enter");
      assert.deepEqual(...(await page.desk(["r4-aes-128.pdf", "Page 1"])));
    }
    // The key of the empty page, which goes.
    await page.run('document.querySelector("main button").focus();');
    await page.choose(ENCRYPTED);
    await give();
    // At the file, or on the console if that is there first.
    const near = 'document.activeElement.closest(".tray, .console") !== null';
    assert.equal(await page.settled(near, true), true);
    await page.run('await until("it is remembered", () => document.querySelector(".kept"));');
    await page.reload();
    assert.deepEqual(...(await page.desk(["r4-aes-128.pdf", "Page 1, locked"])));
    await page.run('(await named("button", "Unlock")).focus();');
    await page.press("enter");
    await give();
    assert.equal(await page.settled("nameOf(document.activeElement)", "Unlock"), "Unlock");
  });
});

it("a key that is an icon alone has a tooltip", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.emulate("prefers-color-scheme", "light");
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    for (const [name, told] of [
      ["Download target.pdf", "Download target.pdf"],
      ["More for target.pdf", "More for target.pdf"],
      ["Select target.pdf", "Select target.pdf"],
    ] as const) {
      await page.hover(`[...document.querySelectorAll("button")].find((key) => nameOf(key) === "${name}")`);
      assert.equal(await page.settled(TOOLTIP, told), told);
    }
    // In the header one follows another, and none stays.
    for (const [name, told] of [
      ["Sounds", "Sounds are off. Press to turn them on."],
      ["Theme", "Light theme. Press for dark."],
    ] as const) {
      await page.hover(`document.querySelector("[aria-label=${name}]")`);
      assert.equal(await page.settled(TOOLTIP, told), told);
    }
    await page.hover('document.querySelector("nav a")');
    assert.equal(await page.settled(TOOLTIP, null), null);
  });
});

it("the item with a menu of its own looks as the others, in a file's menu", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, LINKS);
    assert.deepEqual(...(await page.desk(TWO, THREE)));
    await page.click("More for target.pdf");
    const widths = `[...new Set([...document.querySelectorAll("[role=menu] [role=menuitem]")]
  .map((item) => [item.offsetWidth, getComputedStyle(item).boxShadow].join()))].length`;
    assert.equal(await page.settled(widths, 1), 1);
  });
});

it("removing all files for good is marked as dangerous", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await page.click("Remove all files");
    const variants = `[...document.querySelectorAll("[role=alertdialog] button")].map((key) => [nameOf(key), key.dataset.variant ?? ""])`;
    const expected = [
      ["Cancel", ""],
      ["Remove all", "destructive"],
    ];
    assert.deepEqual(await page.settled(variants, expected), expected);
  });
});

it("by touch the page speaks of tapping, not of dropping and clicking", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const texts = `[...document.querySelectorAll(".desk .hint, .new-file")].map((found) => found.innerText.trim())
  .filter((text) => /\\b(?:click|drop|tap)/iu.test(text))`;
    const dropped = ["Drop PDFs, JPEGs or PNGs anywhere. Everything stays on this device."];
    assert.deepEqual(await page.settled(texts, dropped), dropped);
    await page.touchOnly();
    const empty = '[...document.querySelectorAll(".empty-desk .hint")].map((found) => found.innerText.trim())';
    const added = ["Tap Add files for PDFs, JPEGs or PNGs. Everything stays on this device."];
    assert.deepEqual(await page.settled(empty, added), added);
    await page.choose(TARGET);
    const area = ["Tap to add files"];
    assert.deepEqual(await page.settled(texts, area), area);
  });
});

it("keys that act on pages wait for a selection", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    const waiting = `[...document.querySelectorAll("[aria-label=Pages] button")].map((key) =>
  key.ariaDisabled === "true")`;
    const [none, all] = [false, true].map((disabled) => Array.from({ length: 7 }, () => disabled));
    assert.deepEqual(await page.settled(waiting, all), all);
    await page.pick("target.pdf", 1);
    assert.deepEqual(await page.settled(waiting, none), none);
  });
});

it("tools to come are listed, disabled, and say so on hover and on focus", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.click("Later");
    const items = `[...document.querySelectorAll("[role=menuitem]")].map((item) => [nameOf(item), item.ariaDisabled])`;
    const expected = PLANNED.map((name) => [name, "true"]);
    assert.deepEqual(await page.settled(items, expected), expected);
    await page.hover('[...document.querySelectorAll("[role=menuitem]")].find((item) => nameOf(item) === "OCR")');
    assert.equal(await page.settled(TOOLTIP, "Not implemented yet"), "Not implemented yet");
    await page.hover("document.querySelector('h1')");
    assert.equal(await page.settled(TOOLTIP, null), null);
    await page.reach("Sign digitally", "up");
    assert.equal(await page.settled(TOOLTIP, "Not implemented yet"), "Not implemented yet");
    await page.press("enter");
    assert.deepEqual(await page.settled(items, expected), expected);
  });
});

it("each tool opens its panel, beside which the desk still works", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    for (const [name, title] of PANELS) {
      await page.click(name);
      assert.equal(await page.settled(TITLE, `${title} target.pdf`), `${title} target.pdf`);
      await page.click("Close");
      assert.equal(await page.settled(TITLE, null), null);
    }
    await page.click("Split");
    assert.equal(await page.settled(TITLE, SPLIT), SPLIT);
    await page.sweep(inTray("target.pdf", "[role=option]"), { x: 0.5, y: 0.5 }, { x: 0.5, y: 0.5 });
    assert.deepEqual(...(await page.display("1 page in target.pdf", "Ready")));
    assert.equal(await page.settled(TITLE, SPLIT), SPLIT);
  });
});

it("Fill form goes to the first field of the first form", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, corpus("forms", "text.pdf"));
    assert.deepEqual(...(await page.desk(TWO, ["text.pdf", "Page 1", "Page 2"])));
    await page.hover('[...document.querySelectorAll(".console button")].find((key) => nameOf(key) === "Fill form")');
    assert.equal(await page.settled(TOOLTIP, "Fill the form in text.pdf"), "Fill the form in text.pdf");
    await page.click("Fill form");
    assert.equal(await page.settled("nameOf(document.activeElement)", "Left"), "Left");
  });
});

it("Fill form is off while no field can be filled, and says so; a file remembered without that fact has it on", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    const key = `[...document.querySelectorAll(".console button")].find((one) => nameOf(one) === "Fill form")`;
    const off = `${key}?.ariaDisabled ?? null`;
    const why = "Only fields that cannot be filled here yet";
    // A signature field in one, checkboxes and a button in the other.
    await page.choose(corpus("signatures", "approval.pdf"), corpus("forms", "buttons.pdf"));
    assert.equal(await page.settled(`document.querySelectorAll("[data-file]").length`, 2), 2);
    assert.equal(await page.settled(off, "true"), "true");
    await page.hover(key);
    assert.equal(await page.settled(TOOLTIP, why), why);
    await page.choose(corpus("forms", "text.pdf"));
    assert.equal(await page.settled(`${off} !== "true"`, true), true);
    // As an earlier version of the page kept it.
    await page.run(`const home = await (await navigator.storage.getDirectory()).getDirectoryHandle("desk");
let text = "";
for (let left = 100; left > 0 && !text.includes("text.pdf"); left -= 1) {
  await new Promise((done) => setTimeout(done, 100));
  text = await home.getFileHandle("desk.json").then((handle) => handle.getFile()).then((file) => file.text()).catch(() => "");
}
const kept = JSON.parse(text);
for (const source of kept.sources) {
  delete source.fillable;
}
kept.files.find(({ name }) => name === "text.pdf").name = "earlier.pdf";
const writable = await (await home.getFileHandle("desk.json")).createWritable();
await writable.write(JSON.stringify(kept));
await writable.close();`);
    await page.reload();
    assert.equal(await page.settled(`document.body.textContent.includes("earlier.pdf")`, true), true);
    assert.equal(await page.settled(`${off} !== "true"`, true), true);
  });
});

it("the panels open without a connection", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Once idle, the page has them all.
    await page.reload(`globalThis.idled = [];
const { requestIdleCallback: idle } = globalThis;
globalThis.requestIdleCallback = (run) => {
  idled.push(new Promise((done) => idle((...given) => done(run(...given)))));
  return 0;
};`);
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    assert.equal(await page.run("return (await Promise.all(idled)).length > 0;"), true);
    await page.block("*");
    for (const [name, title] of PANELS) {
      await page.click(name);
      assert.equal(await page.settled(TITLE, `${title} target.pdf`), `${title} target.pdf`);
      const shows =
        'document.querySelector("[role=dialog] .panel-body button") !== null && !document.body.textContent.includes("Cannot show")';
      assert.equal(await page.settled(shows, true), true, name);
      await page.click("Close");
    }
  });
});

it("without the library the page says so, and tries again", { timeout: LIMIT }, async () => {
  await onTool(
    async (page) => {
      // Before any script runs, nothing looks ready.
      const text = "document.body.innerText";
      const early = `const html = await (await fetch("/")).text();
const parts = new DOMParser().parseFromString(html, "text/html");
return [parts.querySelector(".display").textContent.includes("Loading"),
  [...parts.querySelectorAll("button")].filter((key) => ["Add files", "Try a sample"].includes(nameOf(key))).map((key) => key.ariaDisabled)];`;
      assert.deepEqual(await page.run(early), [true, ["true", "true", "true"]]);
      // As when its worker does not load, without a copy of the site to drop, which loads the page again (static/heal.js).
      await page.reload(
        "delete Navigator.prototype.serviceWorker; globalThis.Worker = class { constructor() { throw new Error(); } };",
        false,
      );
      const failed = "The PDF tools could not be loaded. Check your connection.";
      assert.equal(await page.settled(`${text}.includes(${JSON.stringify(failed)})`, true), true);
      const header = 'nameOf(document.querySelector("h1"))';
      assert.equal(await page.settled(header, "StarlightPDF"), "StarlightPDF");
      const working = '[...document.querySelectorAll(".console .key:not([aria-disabled=true])")].map(nameOf)';
      assert.deepEqual(await page.settled(working, ["Later"]), ["Later"]);
      await page.click("Try again");
      assert.deepEqual(...(await page.display("No files", "Ready")));
    },
    { expected: NO_WORKER },
  );
});

it("a panel that fails to load can be tried again", { timeout: LIMIT }, async () => {
  await onTool(
    async (page) => {
      await page.choose(TARGET);
      assert.deepEqual(...(await page.desk(TWO)));
      // As in a browser that is never idle, where the panels are not there before.
      await page.run('await until("it is remembered", () => document.querySelector(".kept"));');
      await page.reload("globalThis.requestIdleCallback = () => 0;");
      assert.deepEqual(...(await page.desk(TWO)));
      await page.block("*/_app/immutable/*");
      await page.click("Split");
      await page.run('await named("button", "Try again");');
      await page.block();
      await page.reach("Try again");
      await page.press("enter");
      await page.run('await named("button", "Split now");');
      // It has the first field.
      const first =
        "document.activeElement === document.querySelector(\"[role=dialog] form [role=radio][tabindex='0']\")";
      assert.equal(await page.settled(first, true), true);
    },
    { expected: NO_PANEL },
  );
});

it("on a phone the console is at the bottom, with every key a drawer away", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(320, 640);
    const empty = await page.settled(FITS, true);
    await page.choose(TARGET, LINKS);
    assert.deepEqual(...(await page.desk(TWO, THREE)));
    assert.deepEqual([empty, await page.settled(FITS, true)], [true, true]);
    const keys = `(() => {
  const bar = document.querySelector("[role=toolbar]");
  return [
    innerHeight - bar.getBoundingClientRect().bottom < 16,
    ...[...bar.querySelectorAll("button")].map(nameOf),
  ];
})()`;
    const files = [true, "Add files", "Merge", "Download all", "Undo", "More"];
    assert.deepEqual(await page.settled(keys, files), files);
    await page.pick("links.pdf", 1);
    const pages = [true, "Clear selection", "Add files", "Move to", "Rotate right", "Delete", "Undo", "More"];
    assert.deepEqual(await page.settled(keys, pages), pages);
    await page.click("More");
    const listed = `["Rotate left", "Extract to a new file", "Merge", "Unlock", "Redo", "Redact", "Fill form", "Signatures", ...${JSON.stringify([...PANELS.map(([name]) => name), ...PLANNED])}]
  .filter((name) => ![...document.querySelectorAll("[role=dialog] button")].some((key) => nameOf(key) === name))`;
    assert.deepEqual(await page.settled(listed, []), []);
    assert.equal(await page.settled(FITS, true), true);
    await page.click("Rotate left");
    assert.deepEqual(...(await page.desk(TWO, ["links.pdf", "Page 1, turned 270°", "Page 2", "Page 3"])));
    await page.click("More");
    await page.click("Details");
    assert.equal(await page.settled(TITLE, "Details of links.pdf"), "Details of links.pdf");
  });
});

it("on a phone, Move to in the drawer closes it, and says why it is disabled", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(390, 844);
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    await page.click("More");
    const key = '[...document.querySelectorAll("[role=dialog] button")].find((found) => nameOf(found) === "Move to")';
    assert.equal(
      await page.settled(`${key}?.getAttribute("aria-description")`, "Select pages first"),
      "Select pages first",
    );
    await page.click("Close");
    await page.pick("target.pdf", 1);
    await page.click("More");
    await page.run(`(await until("Move to", () => ${key})).click();`);
    await page.click("New file", "menuitem");
    const moved = [
      ["target.pdf", "Page 1, page 2 of target.pdf"],
      ["target (2).pdf", "Page 1"],
    ] as const;
    assert.deepEqual(...(await page.desk(...moved)));
    assert.equal(await page.settled(TITLE, null), null);
  });
});

it("on a phone the drawer scrolls to its last key", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    for (const [width, height] of [
      [375, 667],
      [844, 390],
    ] as const) {
      await page.resize(width, height);
      await page.click("More");
      const last = '[...document.querySelectorAll("[role=dialog] .more-key")].at(-1)';
      await page.rested('document.querySelector("[role=dialog] .scroll-view")');
      for (let swipes = 0; swipes < 8; swipes += 1) {
        await page.swipe('document.querySelector("[role=dialog] .scroll-view")', { x: 0, y: -120 });
      }
      const hit = `(() => {
  const { height, width, x, y } = ${last}.getBoundingClientRect();
  return document.elementFromPoint(x + width / 2, y + height / 2)?.closest(".more-key") === ${last};
})()`;
      assert.equal(await page.settled(hit, true), true, `${width} by ${height}`);
      await page.click("Close");
      // Opened again while it closes, it would keep the driver, for mouse or touch, that it has.
      assert.equal(await page.settled('document.querySelector("[role=dialog]")', null), null);
    }
  });
});

it("by touch a disabled key tells on the display why", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(390, 844);
    await page.run('await until("the dock", () => document.querySelector("[data-layout=dock]"));');
    await page.swipe('[...document.querySelectorAll(".console button")].find((key) => nameOf(key) === "Split")', {
      x: 0,
      y: 0,
    });
    assert.deepEqual(...(await page.display("No files", "Add files first")));
  });
});

it("Download takes the files selected whole, else every file", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, LINKS, NO_PASSWORD);
    assert.deepEqual(...(await page.desk(TWO, THREE, ["r3-empty-user-password.pdf", "Page 1"])));
    const label = `nameOf(document.querySelector(".console > .key[data-variant=solid]"))`;
    assert.equal(await page.settled(label, "Download all"), "Download all");
    await page.click("Select target.pdf", "checkbox");
    assert.equal(await page.settled(label, "Download 1 file"), "Download 1 file");
    await page.click("Select links.pdf", "checkbox");
    assert.deepEqual([...unzip(await page.download("Download 2 files")).keys()], ["target.pdf", "links.pdf"]);
    // Some pages narrow nothing.
    await page.pick("links.pdf", 1);
    assert.equal(await page.settled(label, "Download all"), "Download all");
  });
});

it("keys without a modifier act only among the pages, and a list tells of every shortcut", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    // Its keyboard has no Delete.
    await page.reload('Object.defineProperty(Navigator.prototype, "platform", { get: () => "MacIntel" });');
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    await page.pick("target.pdf", 1);
    await page.hover('[...document.querySelectorAll(".console button")].find((key) => nameOf(key) === "Delete")');
    assert.equal(await page.settled(`(${TOOLTIP})?.includes("⌫")`, true), true);
    // WCAG 2.2, 2.1.4.
    await page.run('document.querySelector("nav a").focus();');
    await page.press("delete");
    await page.run('document.querySelector(".tray [role=option]").focus();');
    assert.deepEqual(...(await page.desk(TWO)));
    await page.press("question");
    assert.equal(await page.settled(TITLE, "Keyboard shortcuts"), "Keyboard shortcuts");
    const missing = `["Copy", "Cut", "Paste pages, images or PDFs", "Select all", "Clear the selection", "View the page", "Delete", "Undo", "Redo"]
  .filter((name) => ![...document.querySelectorAll("[role=dialog] dt")].some((found) => nameOf(found) === name))`;
    assert.deepEqual(await page.settled(missing, []), []);
    await page.press("escape");
    assert.equal(await page.settled(TITLE, null), null);
    await page.run('document.querySelector(".tray [role=option]").focus();');
    await page.press("delete");
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1, page 2 of target.pdf"])));
    await page.hover('[...document.querySelectorAll(".console button")].find((key) => nameOf(key) === "Undo")');
    const said = `(${TOOLTIP})?.includes("Undo: 1 page deleted")`;
    assert.equal(await page.settled(said, true), true);
  });
});

it("screen readers hear each thing done, also twice the same", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    assert.deepEqual(...(await page.desk(THREE)));
    await page.run(`globalThis.heard = [];
await new Promise((done) => setTimeout(done, 200));
new MutationObserver((changes) => {
  for (const { addedNodes, target } of changes) {
    if (addedNodes.length > 0 && target.nodeType === 1 && target.closest("[aria-live=polite], output, [role=status]")) {
      globalThis.heard.push(target.textContent.trim());
    }
  }
}).observe(document.body, { childList: true, subtree: true });`);
    const heard = 'globalThis.heard.filter((text) => text.includes("rotated"))';
    await page.pick("links.pdf", 1);
    assert.equal(await page.settled("globalThis.heard.at(-1)", "1 page in links.pdf"), "1 page in links.pdf");
    for (const times of [1, 2]) {
      await page.click("Rotate right");
      const told = Array.from({ length: times }, () => "1 page rotated right");
      assert.deepEqual(await page.settled(heard, told), told);
    }
  });
});

it("the display keeps to what a job works on, tells what is done meanwhile, and ends with what came of it", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, LINKS);
    assert.deepEqual(...(await page.desk(TWO, THREE)));
    // Saving needs the library, which gets nothing to do until told.
    await page.shortcut("a");
    await page.click("Rotate right");
    await page.click("Clear selection");
    assert.deepEqual(...(await page.display("All 2 files", "Nothing selected: acting on all")));
    await page.run(`const { postMessage } = Worker.prototype;
const waiting = [];
Worker.prototype.postMessage = function (...message) {
  waiting.push(() => postMessage.apply(this, message));
};
globalThis.release = () => {
  Worker.prototype.postMessage = postMessage;
  for (const send of waiting) {
    send();
  }
};`);
    await page.click("Download all");
    assert.deepEqual(...(await page.display("2 files", "Saving 1/2")));
    await page.pick("links.pdf", 1);
    await page.click("Rotate right");
    assert.deepEqual(...(await page.display("2 files", "1 page rotated right")));
    assert.deepEqual(...(await page.display("2 files", "Saving 1/2")));
    // Files added meanwhile open after it, but do not hide what came of it.
    await page.choose(NO_PASSWORD);
    await page.run("release();");
    const saved = 'document.querySelector(".display-status").textContent.startsWith("Saved starlightpdf.zip, ")';
    assert.equal(await page.settled(saved, true), true);
    assert.equal(await page.settled('document.querySelectorAll(".tray").length', 3), 3);
  });
});

it("a name too long gives way to what the display says of it", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(390, 844);
    await page.give(
      `${"a long name ".repeat(9)}7.pdf`,
      `const pdf = await Document.create();
await pdf.insertBlankPage({ height: 100, width: 100 });`,
    );
    const shows = `[...document.querySelectorAll(".display-status span")].map((found) => found.textContent).join("").endsWith(" added") &&
  [...document.querySelectorAll(".display-words")].every((words) => words.scrollWidth <= words.clientWidth + 1 &&
    words.getBoundingClientRect().right <= document.querySelector(".display").getBoundingClientRect().right)`;
    assert.equal(await page.settled(shows, true), true);
  });
});

it("the display is one line of text, whose names end with their extension and never reach Clear", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    // Of each line: whether two parts are cut, or a name has room that it does not fill or an end that does not show.
    const wrong = `[...document.querySelectorAll(".display-text > span")].flatMap((line) => {
  const end = Math.min(line.getBoundingClientRect().right, (document.querySelector(".display-clear")?.getBoundingClientRect().left ?? Infinity) - 4);
  const cut = [...line.querySelectorAll(".display-words, .line-start")].filter((part) =>
    part.clientWidth > 0 && part.scrollWidth > part.clientWidth + 1);
  return [...line.querySelectorAll(".display-name")].filter((name) => {
    const [text, box] = [document.createRange(), name.getBoundingClientRect()];
    text.selectNodeContents(name);
    const loose = box.width - text.getBoundingClientRect().width;
    const last = document.createTreeWalker(name, NodeFilter.SHOW_TEXT);
    while (last.nextNode());
    text.setStart(last.currentNode, last.currentNode.length - 4);
    text.setEnd(last.currentNode, last.currentNode.length);
    const { right } = text.getBoundingClientRect();
    return cut.length > 1 || loose > 8 || right > Math.min(end, box.right) + 1;
  }).map((name) => name.textContent + " in " + line.textContent);
})`;
    const ids = "document.querySelectorAll('.tray').length";
    await page.give(
      "a.pdf",
      "const pdf = await Document.create();\nawait pdf.insertBlankPage({ height: 9, width: 9 });",
    );
    assert.equal(await page.settled(ids, 1), 1);
    assert.deepEqual(await page.settled(wrong, []), []);
    await page.choose(TARGET, LINKS);
    assert.equal(await page.settled(ids, 3), 3);
    // One that is shortened only if it has to be.
    await page.give(
      "sample two.pdf",
      "const pdf = await Document.create();\nawait pdf.insertBlankPage({ height: 9, width: 9 });",
    );
    assert.equal(await page.settled(ids, 4), 4);
    await page.pick("target.pdf", 1);
    await page.click("Move to");
    await page.click("End of sample two.pdf", "menuitem");
    await page.click("Undo");
    await page.pick("target.pdf", 1);
    for (const width of [1600, 1440, 1360, 800, 390]) {
      await page.resize(width, 844);
      assert.deepEqual(await page.settled(wrong, []), [], String(width));
    }
  });
});

it("the keys keep their places whatever is selected, and nothing shows over their bar", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, LINKS, NO_PASSWORD);
    assert.deepEqual(...(await page.desk(TWO, THREE, ["r3-empty-user-password.pdf", "Page 1"])));
    const places =
      'return [...document.querySelectorAll(".console .key")].map((key) => Math.round(key.getBoundingClientRect().left)).join();';
    for (const width of [1500, 1360, 800]) {
      await page.resize(width, 500);
      const seen = [await page.run(places)];
      await page.pick("target.pdf", 1);
      seen.push(await page.run(places));
      await page.pick("target.pdf", 2, "ctrlKey");
      seen.push(await page.run(places));
      for (const number of [1, 2, 3]) {
        await page.pick("links.pdf", number, "ctrlKey");
      }
      seen.push(await page.run(places));
      await page.click("Clear selection");
      assert.deepEqual(new Set(seen).size, 1, `${width}: ${seen.join(" | ")}`);
      const over = `scrollTo({ behavior: "instant", top: 200 });
await new Promise((done) => requestAnimationFrame(done));
const found = [0.05, 0.3, 0.5, 0.7].some((x) => document.elementFromPoint(x * innerWidth, 3)?.closest(".tray"));
scrollTo({ behavior: "instant", top: 0 });
return found;`;
      assert.equal(await page.run(over), false);
    }
  });
});

it("Clear by the keyboard gives the focus back to the page it was on", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    await page.pick("target.pdf", 2);
    await page.run('(await named("button", "Clear selection")).focus();');
    await page.press("enter");
    assert.equal(await page.settled("nameOf(document.activeElement)", "Page 2"), "Page 2");
  });
});

it("a panel stays at its key when pages are picked in a narrow window", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(600, 800);
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    await page.click("Split");
    assert.equal(await page.settled(TITLE, SPLIT), SPLIT);
    await page.pick("target.pdf", 1);
    assert.deepEqual(
      await page.settled('document.querySelector(".display-target").textContent', "1 page in target.pdf"),
      "1 page in target.pdf",
    );
    const beside = `(() => {
  const key = [...document.querySelectorAll(".console button")].find((found) => nameOf(found) === "Split");
  const panel = document.querySelector("[role=dialog]").getBoundingClientRect();
  return key !== undefined && Math.abs(key.getBoundingClientRect().top - panel.bottom) < 32;
})()`;
    assert.equal(await page.settled(beside, true), true);
    await page.click("Close");
    await page.run('(await named("button", "Delete")).focus();');
    await page.press("enter");
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1, page 2 of target.pdf"])));
    // The key that had the focus is gone.
    assert.equal(await page.settled("nameOf(document.activeElement)", "Add files"), "Add files");
  });
});

it("an open panel stays in view as the window gets narrow and wide", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(1280, 800);
    // With two files Merge takes the place of Split, so no key of a panel is left in the small bar.
    await page.choose(TARGET, LINKS);
    await page.click("Find");
    assert.equal(await page.settled(TITLE, "Find in all 2 files"), "Find in all 2 files");
    const inside = `(() => {
  const { left, right } = document.querySelector("[role=dialog]").getBoundingClientRect();
  return left >= 0 && right <= innerWidth;
})()`;
    for (const width of [390, 1280]) {
      await page.resize(width, 800);
      assert.equal(await page.settled(inside, true), true, String(width));
    }
  });
});

it("a key that goes as the window narrows leaves the focus in the console", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    // Its order against the frame that hides the key is up to the browser.
    for (let turn = 0; turn < 5; turn += 1) {
      await page.resize(1280);
      await page.run('await until("the bar", () => document.querySelector("[data-layout=bar]"));');
      await page.pick("target.pdf", 1);
      await page.run('(await named("button", "Delete")).focus();');
      await page.resize(390);
      assert.equal(await page.settled("nameOf(document.activeElement)", "Add files"), "Add files");
    }
  });
});

it("an empty desk offers to add files, and a sample to try; nothing says desk", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    /** What the page shows or has screen readers say with our own word in it. */
    const ours = `[document.title, document.body.innerText, ...[...document.querySelectorAll("*")].flatMap((found) =>
  ["alt", "aria-description", "aria-label", "aria-valuetext", "placeholder", "title"].map((name) => found.getAttribute(name) ?? ""),
)].flatMap((text) => text.split("\\n")).filter((text) => /desk/iu.test(text))`;
    assert.deepEqual(await page.run(`return ${ours};`), []);
    const adding = '[...document.querySelectorAll("button")].filter((key) => nameOf(key) === "Add files").length';
    // In the middle, and where it stays, so that no key moves when the first file comes.
    assert.equal(await page.run(`return ${adding};`), 2);
    await page.click("Try a sample");
    const pages = Array.from({ length: 7 }, (_, index) => `Page ${index + 1}`);
    assert.deepEqual(...(await page.desk(["sample.pdf", ...pages])));
    assert.equal(await page.run(`return ${adding};`), 1);
    assert.equal((await page.pages("sample.pdf")).length, 7);
    assert.deepEqual(await page.run(`return ${ours};`), []);
    await page.resize(390);
    await page.click("More");
    await page.run('await until("all keys", () => document.querySelector("[role=dialog] .more-keys"));');
    assert.deepEqual(await page.run(`return ${ours};`), []);
  });
});

it("nothing moves for those who prefer reduced motion", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.emulate("prefers-reduced-motion", "reduce");
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    const durations = await page.run(`const found = [...document.querySelectorAll(".tool *")]
  .flatMap((element) => getComputedStyle(element).transitionDuration.split(", "));
return [...new Set(found)];`);
    assert.deepEqual(durations, ["0s"]);
  });
});
