// What the page editor adds to a signed file, whose signatures stay valid if it only adds. The files are described in
// tests/corpus-generators/signatures.py; what their signatures allow is in ISO 32000-2:2020, 12.8.2.2.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { it } from "node:test";
import { corpus, fileName, LIMIT, onTool, pageOf, type ToolPage } from "./tool.mts";

const APPROVAL = corpus("signatures", "approval.pdf");
const FORM = corpus("signatures", "approval-form.pdf");
const EDITOR = 'document.querySelector("[role=dialog]")';
/** Page expression: what is said of the signatures before Apply. */
const TOLD = '[...document.querySelectorAll("[role=dialog] .signature-note")].map((note) => note.textContent.trim())';
const SAID = 'document.querySelector(".editor-said").textContent';
const MARKS = '[...document.querySelectorAll(".tray-mark")].map((mark) => mark.textContent.trim())';
/** Page script: what became of each signature of `pdf`. */
const VERIFIED = `const found = [];
for await (const signature of pdf.signatures()) {
  const { changes, intact } = await signature.verify().catch(() => ({ changes: "Unknown", intact: true }));
  found.push(intact ? changes : "Broken");
}
return found;`;

/** What `added` gives of a file that is only added to. */
const VALID = [true, ["Allowed"]];

/** Page script: the kinds of the annotations of `pdf` but its fields and what notes open in, sorted. */
const KINDS = `const kinds = [];
for await (const annotation of (await pdf.page({ index: 0 })).annotations()) {
  kinds.push((await annotation.info()).kind);
}
return kinds.filter((kind) => !["Popup", "Widget"].includes(kind)).toSorted();`;
/** Page script: waits until the files are on the device. */
const REMEMBERED =
  'await until("all to be remembered", () => dispatchEvent(new Event("beforeunload", { cancelable: true })));';
const BOARD = 'document.querySelector("svg[role=group]")';
const LATIN = new TextDecoder("latin1");
/** The data of each stream (ISO 32000-2:2020, 7.3.8). */
const STREAM = /stream\r?\n(?<data>.*?)\r?\nendstream/dgsu;

/** `data` decompressed; empty if it is not compressed with Flate. */
async function inflated(data: Uint8Array<ArrayBuffer>): Promise<string> {
  const stream = new Blob([data]).stream().pipeThrough(new DecompressionStream("deflate"));
  return await new Response(stream).arrayBuffer().then(
    (bytes) => LATIN.decode(bytes),
    () => "",
  );
}

/** Whether the file of `bytes`, which is not encrypted, has `text` anywhere, be it in a stream that is compressed. */
async function holds(bytes: Uint8Array, text: string): Promise<boolean> {
  // A character for each byte.
  const file = LATIN.decode(bytes);
  const streams = [...file.matchAll(STREAM)].map(async ({ indices }) => {
    const [start, end] = indices?.groups?.["data"] ?? [0, 0];
    return await inflated(new Uint8Array(bytes.subarray(start, end)));
  });
  return [file, ...(await Promise.all(streams))].some((part) => part.includes(text));
}

async function use(page: ToolPage, tool: string): Promise<void> {
  await page.run(`(await until("${tool}", () =>
  ${EDITOR}.querySelector("[aria-label='${tool}']:not([aria-disabled=true])"))).click();`);
}

/** Opens the first page of the file `name` in the editor, with its tool `tool`. */
async function open(page: ToolPage, name: string, tool: string): Promise<void> {
  await page.run(`await until("the page", () => ${pageOf(name, 1)});`);
  await page.doubleClick(pageOf(name, 1));
  await page.shown(1);
  await use(page, tool);
}

async function note(page: ToolPage, text: string): Promise<void> {
  await page.click("Add note");
  await page.fill("Note", text);
}

async function apply(page: ToolPage): Promise<void> {
  await page.click("Apply");
  await page.run(`await until("the end", () => ${SAID}.startsWith("Applied."));`);
}

async function close(page: ToolPage): Promise<void> {
  await page.click("Close");
  await page.run(`await until("the files", () => !${EDITOR});`);
}

/** Whether the file `name` downloads as what is at `path` with more after it, and what became of its signatures. */
async function added(page: ToolPage, name: string, path: string, password?: string): Promise<unknown[]> {
  const before = await readFile(path);
  const after = await page.download(`Download ${name}`);
  const isAdded = after.length > before.length && before.every((byte, at) => byte === after[at]);
  return [isAdded, await page.read(name, VERIFIED, password)];
}

it("a note on a signed file keeps its signature valid; a change of that note, or a drawing, does not, and says so", {
  timeout: LIMIT,
}, async () => {
  const [keeps, breaks] = [["Keeps the signatures of approval.pdf."], ["Breaks the signatures of approval.pdf."]];
  await onTool(async (page) => {
    await page.choose(APPROVAL);
    await open(page, "approval.pdf", "Note");
    await note(page, "Seen");
    assert.deepEqual(await page.settled(TOLD, keeps), keeps);
    await apply(page);
    assert.equal(await page.run(`return ${SAID}.includes("broken");`), false);
    await close(page);
    assert.deepEqual(await page.settled(MARKS, ["Signed"]), ["Signed"]);
    assert.deepEqual(await added(page, "approval.pdf", APPROVAL), VALID);
    // As the browser remembers it too.
    await page.run(REMEMBERED);
    await page.reload();
    await open(page, "approval.pdf", "Note");
    await note(page, "Again");
    assert.deepEqual(await page.settled(TOLD, keeps), keeps);
    await page.click("Draw");
    await page.click("Add shape");
    assert.deepEqual(await page.settled(TOLD, breaks), breaks);
    await use(page, "Undo");
    assert.deepEqual(await page.settled(TOLD, keeps), keeps);
    await apply(page);
    await use(page, "Note");
    assert.ok(await holds(await page.download("Download approval.pdf"), "Seen"));
    await page.click("Note Seen");
    await page.fill("Text of note", "Changed");
    assert.deepEqual(await page.settled(TOLD, breaks), breaks);
    await page.fill("Text of note", "Seen");
    assert.deepEqual(await page.settled(TOLD, []), []);
    await page.click("Delete note 1");
    assert.deepEqual(await page.settled(TOLD, breaks), breaks);
    await apply(page);
    await close(page);
    assert.deepEqual(await page.settled(MARKS, ["Signature broken"]), ["Signature broken"]);
    assert.deepEqual(await added(page, "approval.pdf", APPROVAL), [false, ["Broken"]]);
    const left = await page.download("Download approval.pdf");
    assert.deepEqual([await holds(left, "Seen"), await holds(left, "Again")], [false, true]);
  });
});

it("a watermark on a signed file breaks its signature, and says so before", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(APPROVAL);
    await page.click("Watermark");
    await page.fill("Text", "Draft");
    const told = ["Breaks the signatures of approval.pdf."];
    assert.deepEqual(await page.settled(TOLD, told), told);
    await page.click("Add watermark");
    await page.run(`await until("the panel to close", () => !${EDITOR});`);
    assert.deepEqual(await page.read("approval.pdf", VERIFIED), ["Broken"]);
  });
});

it("an empty field of a signed form that is filled keeps its signature valid; one that has a value does not", {
  timeout: LIMIT,
}, async () => {
  const [keeps, breaks] = [
    ["Keeps the signatures of approval-form.pdf."],
    ["Breaks the signatures of approval-form.pdf."],
  ];
  await onTool(async (page) => {
    await page.choose(FORM);
    await open(page, "approval-form.pdf", "Fill form");
    await page.fill("Name", "Ada");
    assert.deepEqual(await page.settled(TOLD, keeps), keeps);
    await apply(page);
    await close(page);
    assert.deepEqual(await added(page, "approval-form.pdf", FORM), VALID);
    await open(page, "approval-form.pdf", "Fill form");
    for (const value of ["Eve", ""]) {
      await page.fill("Name", value);
      assert.deepEqual(await page.settled(TOLD, breaks), breaks, value);
    }
    await page.fill("Name", "Ada");
    await page.click("Delete field Name");
    assert.deepEqual(await page.settled(TOLD, breaks), breaks);
  });
});

it("a note, a highlight and a link together keep each of several signatures valid", { timeout: LIMIT }, async () => {
  const name = "approval-twice.pdf";
  const path = corpus("signatures", "approval-twice.pdf");
  await onTool(async (page) => {
    await page.choose(path);
    await open(page, name, "Highlight");
    await page.click("Mark a word");
    await use(page, "Link");
    await page.click("Add link");
    await page.fill("Address", "https://example.com/");
    await use(page, "Note");
    await note(page, "Seen");
    const keeps = [`Keeps the signatures of ${name}.`];
    assert.deepEqual(await page.settled(TOLD, keeps), keeps);
    await apply(page);
    await close(page);
    const both = [true, ["Allowed", "Allowed"]];
    assert.deepEqual(await added(page, name, path), both);
    assert.deepEqual(await page.read(name, KINDS), ["Highlight", "Link", "Note"]);
  });
});

it("a signed file with a password keeps its signature and its password, also once it comes back", {
  timeout: LIMIT,
}, async () => {
  const name = "approval-encrypted.pdf";
  const path = corpus("signatures", "approval-encrypted.pdf");
  const keeps = [`Keeps the signatures of ${name}.`];
  await onTool(async (page) => {
    await page.choose(path);
    await page.fill("Password", "user");
    await page.press("enter");
    for (const text of ["Seen", "Again"]) {
      await open(page, name, "Note");
      await note(page, text);
      assert.deepEqual(await page.settled(TOLD, keeps), keeps);
      await apply(page);
      await close(page);
      assert.deepEqual(await added(page, name, path, "user"), VALID);
      await page.run(REMEMBERED);
      await page.reload();
      await page.click(`Enter password for ${name}`);
      await page.fill("Password", "user");
      await page.press("enter");
      assert.deepEqual(...(await page.desk([name, "Page 1"])));
    }
    assert.equal(await holds(await page.download(`Download ${name}`), "Seen"), false);
  });
});

for (const [what, change] of Object.entries({
  "a crop": async (page: ToolPage) => {
    await use(page, "Crop");
    await page.sweep(BOARD, { x: 0.2, y: 0.2 }, { x: 0.8, y: 0.8 });
  },
  "a redaction": async (page: ToolPage) => {
    await use(page, "Redact");
    await page.sweep(BOARD, { x: 0.01, y: 0.01 }, { x: 0.99, y: 0.99 });
  },
})) {
  it(`${what} breaks a signature, says so, and leaves nothing of what was added before; so does a note after it`, {
    timeout: LIMIT,
  }, async () => {
    const breaks = ["Breaks the signatures of approval.pdf."];
    await onTool(async (page) => {
      await page.choose(APPROVAL);
      await open(page, "approval.pdf", "Note");
      await note(page, "Seen");
      await apply(page);
      assert.deepEqual(await page.settled(TOLD, []), []);
      if (what === "a crop") {
        await page.click("Delete note 1");
      }
      await change(page);
      assert.deepEqual(await page.settled(TOLD, breaks), breaks);
      await apply(page);
      await use(page, "Note");
      await note(page, "After");
      // There is none left to break.
      assert.deepEqual(await page.settled(TOLD, []), []);
      await apply(page);
      await close(page);
      const after = await page.download("Download approval.pdf");
      assert.deepEqual([await holds(after, "Seen"), await holds(after, "After")], [false, true]);
      assert.deepEqual(await added(page, "approval.pdf", APPROVAL), [false, ["Broken"]]);
    });
  });
}

for (const [what, change] of Object.entries({
  "a page turned": async (page: ToolPage) => page.click("Rotate right"),
  "a page more": async (page: ToolPage) => page.click("Duplicate"),
})) {
  it(`a note on a signed file with ${what} breaks its signature, as it says`, { timeout: LIMIT }, async () => {
    await onTool(async (page) => {
      await page.choose(APPROVAL);
      await page.pick("approval.pdf", 1);
      await change(page);
      await open(page, "approval.pdf", "Note");
      await note(page, "Seen");
      const breaks = ["Breaks the signatures of approval.pdf."];
      assert.deepEqual(await page.settled(TOLD, breaks), breaks);
      await apply(page);
      await close(page);
      const [isAdded, left] = await added(page, "approval.pdf", APPROVAL);
      assert.equal(isAdded, false);
      assert.ok(!String(left).includes("Allowed"));
    });
  });
}

/** What Apply does to a signature with a tool, what is left of it, and a text that is not to be. */
type Row = readonly [path: string, tool: "Fill form" | "Note", word: "Breaks" | "Keeps", left: string, gone?: string];
const TABLE: readonly Row[] = [
  [corpus("signatures", "certification-p1.pdf"), "Note", "Breaks", "Broken"],
  [corpus("signatures", "certification-p2.pdf"), "Note", "Breaks", "Broken"],
  [corpus("signatures", "certification-p2.pdf"), "Fill form", "Breaks", "Broken"],
  [corpus("signatures", "certification-p3.pdf"), "Note", "Keeps", "Allowed"],
  [corpus("signatures", "certification-p3.pdf"), "Fill form", "Breaks", "Broken"],
  // One whose signature the library cannot check.
  [corpus("signatures", "curve-p521.pdf"), "Note", "Breaks", "Unknown"],
  // Its signature locks the fields (12.8.2.4), as an object in an object stream says.
  [corpus("signatures", "approval-form-locked.pdf"), "Fill form", "Breaks", "Broken"],
  [corpus("signatures", "approval-form-locked.pdf"), "Note", "Keeps", "Allowed"],
  // The library gives both fields as empty (12.7.4.3, 12.7.5.3).
  [corpus("signatures", "approval-form-shown.pdf"), "Fill form", "Breaks", "Broken", "Ada Lovelace"],
  [corpus("signatures", "approval-form-number.pdf"), "Fill form", "Breaks", "Broken", "/V 1815"],
  // Its widget is a kid, two references away, and blank (12.7.4.1).
  [corpus("signatures", "approval-form-kids.pdf"), "Fill form", "Keeps", "Allowed"],
  // What tells of a value, or a lock, is easily misread.
  [corpus("signatures", "approval-form-chain-kids.pdf"), "Fill form", "Breaks", "Broken", "Ada Lovelace"],
  [corpus("signatures", "approval-form-chain-lock.pdf"), "Fill form", "Breaks", "Broken"],
  [corpus("signatures", "approval-form-inherited.pdf"), "Fill form", "Breaks", "Broken"],
  [corpus("signatures", "approval-form-name-lock.pdf"), "Fill form", "Breaks", "Broken"],
  [corpus("signatures", "approval-form-name-shown.pdf"), "Fill form", "Breaks", "Broken", "Ada Lovelace"],
  [corpus("signatures", "approval-form-name-value.pdf"), "Fill form", "Breaks", "Broken", "/V 1815"],
  [corpus("signatures", "approval-form-nested.pdf"), "Fill form", "Breaks", "Broken", "Ada Lovelace"],
  [corpus("signatures", "approval-form-repeated.pdf"), "Fill form", "Breaks", "Broken", "/V 1815"],
  [corpus("signatures", "approval-form-uneven.pdf"), "Fill form", "Breaks", "Broken", "Ada Lovelace"],
];
for (const [path, tool, word, left, gone] of TABLE) {
  const name = fileName(path);
  it(`${tool} in ${name}: ${word.toLowerCase()} its signature, as it said`, { timeout: LIMIT }, async () => {
    await onTool(async (page) => {
      await page.choose(path);
      await open(page, name, tool);
      await (tool === "Note" ? note(page, "Seen") : page.fill("Name", "Eve"));
      const told = [`${word} the signatures of ${name}.`];
      assert.deepEqual(await page.settled(TOLD, told), told);
      await apply(page);
      await close(page);
      const mark = [word === "Keeps" ? "Signed" : "Signature broken"];
      assert.deepEqual(await page.settled(MARKS, mark), mark);
      assert.deepEqual(await added(page, name, path), [word === "Keeps", [left]]);
      const files = [await readFile(path), await page.download(`Download ${name}`)];
      const there = await Promise.all(files.map(async (bytes) => gone !== undefined && holds(bytes, gone)));
      assert.deepEqual(there, [gone !== undefined, false]);
    });
  });
}

it("if a signature turns out not to stay valid, nothing changes until the user applies it all the same", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(APPROVAL);
    await open(page, "approval.pdf", "Note");
    await note(page, "Seen");
    const keeps = ["Keeps the signatures of approval.pdf."];
    assert.deepEqual(await page.settled(TOLD, keeps), keeps);
    await page.run(`const { prototype } = globalThis.starlightpdf.Signature;
globalThis.verify = prototype.verify;
prototype.verify = async function (...given) {
  return { ...(await globalThis.verify.apply(this, given)), changes: "Disallowed" };
};`);
    await page.click("Apply");
    const why = `[...document.querySelectorAll("[data-slot=toast]")].some(({ innerText }) =>
  innerText.includes("Apply again to save it anyway, which breaks them"))`;
    assert.equal(await page.settled(why, true), true);
    await page.run("globalThis.starlightpdf.Signature.prototype.verify = globalThis.verify;");
    const breaks = ["Breaks the signatures of approval.pdf."];
    assert.deepEqual(await page.settled(TOLD, breaks), breaks);
    assert.deepEqual(await page.settled(MARKS, ["Signed"]), ["Signed"]);
    await apply(page);
    await close(page);
    assert.deepEqual(await page.settled(MARKS, ["Signature broken"]), ["Signature broken"]);
  });
});
