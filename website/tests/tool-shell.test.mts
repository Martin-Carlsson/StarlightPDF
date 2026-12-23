// The root page around its tools: header, navbar, trays and password prompt.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { it } from "node:test";
import { crc32 } from "node:zlib";
import { browse } from "./browser.mts";
import { corpus, LIMIT, onTool } from "./tool.mts";

const TARGET = corpus("insert", "target.pdf");
/** Opens with the password `user`. */
const ENCRYPTED = corpus("encryption", "r4-aes-128.pdf");
const ALSO_ENCRYPTED = corpus("encryption", "r4-rc4-128.pdf");

const WORKING = [
  "Organize",
  "Split",
  "Compress",
  "Unlock",
  "PDF to images",
  "Images to PDF",
  "Redact",
  "Metadata",
  "Repair",
];
const PLANNED = [
  "Add password",
  "Watermark, page numbers",
  "Forms, signatures",
  "Text, search, OCR",
  "Crop, resize, N-up",
  "Annotations",
  "Convert",
];
const SHOWN =
  '[...document.querySelectorAll("[role=tabpanel] h2")].filter((title) => title.checkVisibility())[0]?.textContent';
const TOOLTIP =
  '[...document.querySelectorAll("[role=tooltip]")].find((tip) => tip.checkVisibility())?.textContent.trim() ?? null';
const DIALOG = 'document.querySelector("[role=dialog]") !== null';
const ASKED = 'document.querySelector("[role=dialog] p")?.textContent ?? null';
const FOCUSED = "nameOf(document.activeElement)";
const ANNOUNCED = "document.querySelector(\"[data-ui-sdk-announcer='']\")?.textContent ?? null";
const FAILED = `[...document.querySelectorAll("[data-slot=toast-title]")].map((title) => title.textContent.trim())`;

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

it("the root page has the GitHub link and theme toggle of the docs and shares the theme", {
  timeout: LIMIT,
}, async () => {
  const { report } = await browse(`const visible = (element) => element.checkVisibility({ visibilityProperty: true });
const toggleOf = (frame) => frame.contentDocument.querySelector('button[aria-label="Toggle theme"]');
const header = (frame) => {
  const link = frame.contentDocument.querySelector('a[href="https://github.com/Martin-Carlsson/StarlightPDF"]');
  const toggle = toggleOf(frame);
  return {
    // The toggle's style sheet shows one of its two icons.
    icons: toggle && [...toggle.querySelectorAll("svg")].filter(visible).length,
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
const onTool = scheme(await open("/"));
return { headers, themes: { onDocs: onDocs !== system && onDocs, onTool: onTool === system && onTool }, system };`);
  const { text } = report as { text?: { headers?: { docs?: { link?: string } }; system?: string } };
  const header = { icons: 1, link: text?.headers?.docs?.link, toggle: true };
  assert.ok(header.link?.startsWith("GitHub"), JSON.stringify(report));
  const system = text?.system;
  assert.deepEqual(report, {
    ok: true,
    text: {
      headers: { docs: header, tool: header },
      system,
      themes: { onDocs: system === "dark" ? "light" : "dark", onTool: system },
    },
  });
});

it("the navbar shows every tool, and a disabled key says why on hover and on focus", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    const keys = await page.run(`const found = { false: [], true: [] };
for (const key of document.querySelectorAll("[role=tab]")) {
  found[key.getAttribute("aria-disabled") === "true"].push(nameOf(key));
}
return found;`);
    assert.deepEqual(keys, { false: WORKING, true: PLANNED });
    await page.hover('[...document.querySelectorAll("[role=tab]")].find((key) => nameOf(key) === "Convert")');
    assert.equal(await page.settled(TOOLTIP, "Convert: not implemented yet"), "Convert: not implemented yet");
    await page.hover("document.querySelector('h1')");
    assert.equal(await page.settled(TOOLTIP, null), null);
    await page.reach("Organize");
    await page.reach("Add password", "right");
    const why = "Add password: not implemented yet";
    assert.equal(await page.settled(TOOLTIP, why), why);
    await page.press("enter");
    assert.equal(await page.settled(SHOWN, "Organize"), "Organize");
  });
});

it("disabled keys without room for their names still have them", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    // What is shown or only read out, and whether it is as wide as its icon.
    const keys = `[...document.querySelectorAll("[role=tab][aria-disabled=true]")].map((key) =>
  [key.innerText.trim(), key.offsetWidth < 48])`;
    const row = 'new Set([...document.querySelectorAll("[role=tab]")].map((key) => key.offsetTop)).size';
    for (const [width, narrow] of [
      [2560, false],
      [1024, true],
      // Without a tooltip by touch.
      [390, false],
    ] as const) {
      await page.resize(width);
      const expected = PLANNED.map((name) => [name, narrow]);
      assert.deepEqual(await page.settled(keys, expected), expected);
      assert.equal(await page.run(`return ${row};`), 1);
    }
    await page.reach("Organize");
    await page.reach("Crop, resize, N-up", "right");
    const told = `(${TOOLTIP})?.includes("Crop, resize, N-up") ?? false`;
    assert.equal(await page.settled(told, true), true);
  });
});

it("a tool reached by arrow key shows whole on a phone", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.resize(390);
    await page.reach("Organize");
    const whole = `[document.activeElement].map((key) => {
  const inner = key.getBoundingClientRect();
  const outer = key.parentElement.getBoundingClientRect();
  return inner.left >= outer.left && inner.right <= outer.right && scrollY === 0;
})[0]`;
    for (const name of WORKING) {
      await page.reach(name, "right");
      assert.equal(await page.settled(whole, true), true, name);
    }
  });
});

it("without files the page is where to add them, then a sidebar has them", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    // How many keys add files, whether one of them has the focus, and the trays shown.
    const shown = `[
  [...document.querySelectorAll("button")].filter((key) => nameOf(key) === "Add files" && key.checkVisibility()).length,
  ${FOCUSED} === "Add files",
  [...document.querySelectorAll("main section h2")].map((title) => title.textContent),
]`;
    await page.reach("Add files");
    assert.deepEqual(await page.settled(shown, [1, true, []]), [1, true, []]);
    await page.drop(TARGET);
    assert.deepEqual(await page.tray("input", ["target.pdf"]), ["target.pdf"]);
    assert.deepEqual(await page.settled(shown, [1, true, ["Input"]]), [1, true, ["Input"]]);
    await page.click("Merge");
    assert.deepEqual(await page.settled(shown, [1, true, ["Input", "Output"]]), [1, true, ["Input", "Output"]]);
    for (const key of ["Remove target.pdf", "Discard merged.pdf"]) {
      await page.reach(key);
      await page.press("enter");
    }
    assert.deepEqual(await page.settled(shown, [1, true, []]), [1, true, []]);
  });
});

it("the URL's hash chooses the tool, and a key sets it", { timeout: LIMIT }, async () => {
  await onTool("#split", async (page) => {
    assert.equal(await page.settled(SHOWN, "Split"), "Split");
    await page.click("Redact", "tab");
    assert.equal(await page.settled(SHOWN, "Redact"), "Redact");
    assert.equal(await page.run("return location.hash;"), "#redact");
    await page.run("history.back();");
    assert.equal(await page.settled(SHOWN, "Split"), "Split");
    await page.run('location.hash = "unknown";');
    assert.equal(await page.settled(SHOWN, "Organize"), "Organize");
  });
});

it("a tool that fails to load can be tried again, and the files stay", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.choose(TARGET);
    await page.run('await until("a sheet", () => document.querySelector("[role=option]"));');
    // Redact's code and its styles.
    await page.block("*/_app/immutable/*");
    await page.click("Redact", "tab");
    assert.equal(await page.settled(ANNOUNCED, "Cannot show Redact"), "Cannot show Redact");
    await page.block();
    await page.reach("Try again");
    await page.press("enter");
    await page.run('await until("the board", () => document.querySelector("svg[aria-label=\'Page 1\'] image"));');
    const styled = "getComputedStyle(document.querySelector(\"svg[aria-label='Page 1']\")).cursor";
    assert.equal(await page.settled(styled, "crosshair"), "crosshair");
    assert.equal(await page.run(`return ${FOCUSED};`), "Redact");
    assert.deepEqual(await page.tray("input", ["target.pdf"]), ["target.pdf"]);
  });
});

it("no tool is wider than a phone 320 pixels wide", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.choose(TARGET);
    await page.resize(320);
    for (const tool of WORKING) {
      await page.click(tool, "tab");
      assert.equal(await page.settled(SHOWN, tool), tool);
      const fits = "document.documentElement.scrollWidth <= document.documentElement.clientWidth";
      assert.equal(await page.settled(fits, true), true, tool);
    }
  });
});

it("a file shows while it opens", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    // Holds the file until released.
    await page.run(`const held = Promise.withResolvers();
globalThis.release = held.resolve;
const { Source } = globalThis.starlightpdf;
const { fromBytes } = Source;
Source.fromBytes = async (...given) => {
  await held.promise;
  return fromBytes.apply(Source, given);
};`);
    await page.choose(TARGET);
    const opening = `[...document.querySelectorAll("[aria-labelledby=input-tray] li")].map((item) =>
  [item.textContent.includes("target.pdf"), item.querySelector("[role=progressbar]:not([aria-valuenow])") !== null])`;
    assert.deepEqual(await page.settled(opening, [[true, true]]), [[true, true]]);
    const told = `(${ANNOUNCED})?.includes("target.pdf") ?? false`;
    assert.equal(await page.settled(told, true), true);
    await page.run("release();");
    assert.deepEqual(await page.settled(opening, [[true, false]]), [[true, false]]);
    assert.deepEqual(await page.tray("input", ["target.pdf"]), ["target.pdf"]);
  });
});

it("files open by picker and by drop, and can be removed", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(await page.tray("input", ["target.pdf"]), ["target.pdf"]);
    assert.equal(await page.settled(ANNOUNCED, "target.pdf added, 1 input"), "target.pdf added, 1 input");
    await page.drop(corpus("insert", "links.pdf"));
    assert.deepEqual(await page.tray("input", ["target.pdf", "links.pdf"]), ["target.pdf", "links.pdf"]);
    await page.click("Remove target.pdf");
    assert.deepEqual(await page.tray("input", ["links.pdf"]), ["links.pdf"]);
  });
});

it("an encrypted PDF asks for its password until it is right, once for all tools", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.choose(ENCRYPTED);
    assert.equal(await page.settled(DIALOG, true), true);
    await page.click("Cancel");
    // It stays, locked.
    const lock = `[...document.querySelectorAll("[aria-labelledby=input-tray] li")].map((item) =>
  [item.querySelector("[data-locked] svg") !== null, item.querySelector("img")?.naturalWidth > 0])`;
    assert.deepEqual(await page.settled(lock, [[true, false]]), [[true, false]]);
    await page.click("Unlock r4-aes-128.pdf");
    assert.equal(await page.settled(DIALOG, true), true);
    await page.type("wrong");
    await page.press("enter");
    await page.run('await until("the error", () => document.body.textContent.includes("Wrong password"));');
    await page.run("document.activeElement.select();");
    await page.type("user");
    await page.press("enter");
    assert.equal(await page.settled(DIALOG, false), false);
    assert.equal(await page.settled(FOCUSED, "Remove r4-aes-128.pdf"), "Remove r4-aes-128.pdf");
    assert.deepEqual(await page.settled(lock, [[false, true]]), [[false, true]]);
    await page.run('await until("its page", () => document.querySelector("[role=option] img")?.naturalWidth > 0);');
    assert.equal(await page.settled(DIALOG, false), false);
  });
});

it("two encrypted PDFs ask for their passwords one after the other", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.choose(ENCRYPTED);
    assert.equal(await page.settled(DIALOG, true), true);
    await page.click("Cancel");
    await page.click("Unlock r4-aes-128.pdf");
    assert.equal(await page.settled(ASKED, "r4-aes-128.pdf is encrypted."), "r4-aes-128.pdf is encrypted.");
    await page.choose(ALSO_ENCRYPTED);
    await page.type("user");
    await page.press("enter");
    assert.equal(await page.settled(ASKED, "r4-rc4-128.pdf is encrypted."), "r4-rc4-128.pdf is encrypted.");
    await page.type("user");
    await page.press("enter");
    const pages = ["r4-aes-128.pdf page 1", "r4-rc4-128.pdf page 1"];
    const shown = '[...document.querySelectorAll("[role=option]")].map(nameOf)';
    assert.deepEqual(await page.settled(shown, pages), pages);
  });
});

it("a PDF damaged past its password shows an error naming it", { timeout: LIMIT }, async () => {
  // Its /UE, 32 bytes long (ISO 32000-2, 7.6.4.4.7), loses two.
  const bytes = await readFile(corpus("encryption", "r6-aes-256.pdf"));
  const at = new TextDecoder("latin1").decode(bytes).indexOf("/UE <") + "/UE <".length;
  bytes.fill(" ".charCodeAt(0), at, at + 4);
  await onTool("", async (page) => {
    await page.run(`const input = await until("a file input", () => document.querySelector("input[type=file]"));
const files = new DataTransfer();
files.items.add(new File([new Uint8Array([${bytes.join(",")}])], "damaged.pdf"));
input.files = files.files;
input.dispatchEvent(new Event("change", { bubbles: true }));`);
    assert.equal(await page.settled(DIALOG, true), true);
    await page.type("user");
    await page.press("enter");
    assert.deepEqual(await page.settled(FAILED, ["Cannot open damaged.pdf"]), ["Cannot open damaged.pdf"]);
    assert.equal(await page.settled(DIALOG, false), false);
  });
});

it("a file that cannot be opened shows an error naming it", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.choose(corpus("encryption", "unknown-handler.pdf"));
    assert.deepEqual(await page.settled(FAILED, ["Cannot open unknown-handler.pdf"]), [
      "Cannot open unknown-handler.pdf",
    ]);
    assert.deepEqual(await page.tray("input", []), []);
  });
});

it("nothing moves for those who prefer reduced motion", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.emulate("prefers-reduced-motion", "reduce");
    await page.choose(TARGET);
    await page.run('await until("a sheet", () => document.querySelector("[role=option]"));');
    const durations = await page.run(`const found = [...document.querySelectorAll(".tool *")]
  .flatMap((element) => getComputedStyle(element).transitionDuration.split(", "));
return [...new Set(found)];`);
    assert.deepEqual(durations, ["0s"]);
  });
});

it("cancelling the ZIP of all results downloads nothing", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.choose(TARGET);
    await page.click("Merge");
    await page.click("Merge");
    assert.deepEqual(await page.tray("output", ["merged.pdf", "merged (2).pdf"]), ["merged.pdf", "merged (2).pdf"]);
    // Holds the ZIP at its first entry until released.
    await page.run(`const held = Promise.withResolvers();
globalThis.release = held.resolve;
globalThis.links = 0;
HTMLAnchorElement.prototype.click = () => { globalThis.links += 1; };
const { stream } = Blob.prototype;
Blob.prototype.stream = function () {
  return stream.call(this).pipeThrough(new TransformStream({ start: () => held.promise }));
};`);
    await page.reach("Download all");
    await page.press("enter");
    await page.click("Cancel");
    await page.run("release();");
    // Enabled again once the job has ended.
    await page.run('await named("button", "Download all");');
    assert.equal(await page.run("return globalThis.links;"), 0);
    assert.equal(await page.settled(FOCUSED, "Download all"), "Download all");
  });
});

it("results download as one ZIP and serve as inputs", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.choose(TARGET);
    await page.click("Merge");
    assert.deepEqual(await page.tray("output", ["merged.pdf"]), ["merged.pdf"]);
    assert.equal(await page.settled(ANNOUNCED, "merged.pdf added, 1 result"), "merged.pdf added, 1 result");
    await page.click("target.pdf page 1", "option");
    await page.click("Delete");
    await page.click("Merge");
    const names = ["merged.pdf", "merged (2).pdf"];
    assert.deepEqual(await page.tray("output", names), names);
    const single = [await page.download("Download merged.pdf"), await page.download("Download merged (2).pdf")];
    const files = unzip(await page.download("Download all"));
    assert.deepEqual([...files.keys()], names);
    assert.deepEqual(
      [...files.values()].map((file) => file.join()),
      single.map((file) => file.join()),
    );
    await page.click("Use merged (2).pdf as input");
    assert.deepEqual(await page.tray("input", ["target.pdf", "merged (2).pdf"]), ["target.pdf", "merged (2).pdf"]);
    await page.click("Discard merged.pdf");
    assert.deepEqual(await page.tray("output", ["merged (2).pdf"]), ["merged (2).pdf"]);
  });
});
