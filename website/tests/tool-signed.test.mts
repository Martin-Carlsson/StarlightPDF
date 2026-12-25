// What the page editor adds to a signed file, after what was signed if it only adds. The files are described in
// tests/corpus-generators/signatures.py; what their signatures allow is in ISO 32000-2:2020, 12.8.2.2.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { it } from "node:test";
import { corpus, fileName, LIMIT, onTool, pageOf, type ToolPage } from "./tool.mts";

/** What is said before notes, highlights and links are added to the file `name`. */
function addedTo(name: string): string {
  return `Added after the signatures of ${name}, which stay as they are. A reader may report changes after signing.`;
}

const APPROVAL = corpus("signatures", "approval.pdf");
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

it("a note is added after the signature of a file; a change of that note, or a drawing, breaks it, and says so", {
  timeout: LIMIT,
}, async () => {
  const [adds, breaks] = [[addedTo("approval.pdf")], ["Breaks the signatures of approval.pdf."]];
  await onTool(async (page) => {
    await page.choose(APPROVAL);
    await open(page, "approval.pdf", "Note");
    await note(page, "Seen");
    assert.deepEqual(await page.settled(TOLD, adds), adds);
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
    assert.deepEqual(await page.settled(TOLD, adds), adds);
    await page.click("Draw");
    await page.click("Add shape");
    assert.deepEqual(await page.settled(TOLD, breaks), breaks);
    await use(page, "Undo");
    assert.deepEqual(await page.settled(TOLD, adds), adds);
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

/** Page script: whether any object or stream of `pdf` has the text that starts with Ada. */
const ADA = `let all = "";
for (let number = 1; number < 60; number += 1) {
  const id = { generation: 0, number };
  all += await pdf.object({ id });
  const sink = await Sink.inMemory();
  await pdf.streamData(sink, { decode: true, id }).catch(() => null);
  all += new TextDecoder().decode((await sink.takeBytes()).slice());
}
return all.includes("(Ada");`;

/** Whether the file `name` has that text as the library reads it, and as it is written. */
async function hasAda(page: ToolPage, name: string, password?: string): Promise<unknown[]> {
  return [await page.read(name, ADA, password), await holds(await page.download(`Download ${name}`), "(Ada")];
}

// The library gives both values as empty. The first is shown all the same; the second is not encrypted, but the file is
// (7.6.3.1), so that only its bytes show it.
for (const [path, password, had] of [
  [corpus("signatures", "approval-form-shown.pdf"), undefined, [true, true]],
  [corpus("signatures", "approval-form-unsealed.pdf"), "user", [false, true]],
] as const) {
  const name = fileName(path);
  it(`a form that is filled is saved anew, which breaks its signature and leaves no old value: ${name}`, {
    timeout: LIMIT,
  }, async () => {
    const breaks = [`Breaks the signatures of ${name}.`];
    await onTool(async (page) => {
      await page.choose(path);
      if (password !== undefined) {
        await page.fill("Password", password);
        await page.press("enter");
      }
      await page.run(`await until("the page", () => ${pageOf(name, 1)});`);
      assert.deepEqual(await hasAda(page, name, password), had);
      await open(page, name, "Fill form");
      await page.fill("Name", "Eve");
      assert.deepEqual(await page.settled(TOLD, breaks), breaks);
      await apply(page);
      await close(page);
      assert.deepEqual(await added(page, name, path, password), [false, ["Broken"]]);
      assert.deepEqual(await hasAda(page, name, password), [false, false]);
    });
  });
}

it("a box that is ticked breaks the signature, and says so before", { timeout: LIMIT }, async () => {
  const name = "approval-form-ticks.pdf";
  const breaks = [`Breaks the signatures of ${name}.`];
  await onTool(async (page) => {
    await page.choose(corpus("signatures", "approval-form-ticks.pdf"));
    await open(page, name, "Fill form");
    await page.click("Agree", "checkbox");
    assert.deepEqual(await page.settled(TOLD, breaks), breaks);
    await apply(page);
    await close(page);
    assert.deepEqual(await page.settled(MARKS, ["Signature broken"]), ["Signature broken"]);
  });
});

it("a note, a highlight and a link together are added after each of several signatures", {
  timeout: LIMIT,
}, async () => {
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
    const adds = [addedTo(name)];
    assert.deepEqual(await page.settled(TOLD, adds), adds);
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
  const adds = [addedTo(name)];
  await onTool(async (page) => {
    await page.choose(path);
    await page.fill("Password", "user");
    await page.press("enter");
    for (const text of ["Seen", "Again"]) {
      await open(page, name, "Note");
      await note(page, text);
      assert.deepEqual(await page.settled(TOLD, adds), adds);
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

/** Whether a note is only added to a file, and what is left of its signature. */
const TABLE: readonly (readonly [path: string, isAdded: boolean, left: string])[] = [
  [corpus("signatures", "certification-p1.pdf"), false, "Broken"],
  [corpus("signatures", "certification-p2.pdf"), false, "Broken"],
  [corpus("signatures", "certification-p3.pdf"), true, "Allowed"],
  // One whose signature the library cannot check.
  [corpus("signatures", "curve-p521.pdf"), false, "Unknown"],
  // Its signature permits no change (12.7.5.5), which the library does not tell: so only what is true of any is said.
  [corpus("signatures", "approval-form-locked.pdf"), true, "Allowed"],
];
for (const [path, isAdded, left] of TABLE) {
  const name = fileName(path);
  it(`a note ${isAdded ? "is added after" : "breaks"} the signature of ${name}, as it says`, {
    timeout: LIMIT,
  }, async () => {
    await onTool(async (page) => {
      await page.choose(path);
      await open(page, name, "Note");
      await note(page, "Seen");
      const told = [isAdded ? addedTo(name) : `Breaks the signatures of ${name}.`];
      assert.deepEqual(await page.settled(TOLD, told), told);
      await apply(page);
      await close(page);
      const mark = [isAdded ? "Signed" : "Signature broken"];
      assert.deepEqual(await page.settled(MARKS, mark), mark);
      assert.deepEqual(await added(page, name, path), [isAdded, [left]]);
    });
  });
}

// No file can cause the second, as what was signed is not written again.
for (const [what, found, why] of [
  ["permit it", '{ changes: "Disallowed" }', "Its signatures do not permit this"],
  ["stay intact", "{ intact: false }", "Its signatures would not stay intact"],
] as const) {
  it(`if a signature turns out not to ${what}, nothing changes until the user applies it all the same`, {
    timeout: LIMIT,
  }, async () => {
    await onTool(async (page) => {
      await page.choose(APPROVAL);
      await open(page, "approval.pdf", "Note");
      await note(page, "Seen");
      const adds = [addedTo("approval.pdf")];
      assert.deepEqual(await page.settled(TOLD, adds), adds);
      await page.run(`const { prototype } = globalThis.starlightpdf.Signature;
globalThis.verify = prototype.verify;
prototype.verify = async function (...given) {
  return { ...(await globalThis.verify.apply(this, given)), ...${found} };
};`);
      await page.click("Apply");
      const said = `[...document.querySelectorAll("[data-slot=toast]")].some(({ innerText }) =>
  innerText.includes("${why}. Nothing was changed. Apply again to save it anyway, which breaks them"))`;
      assert.equal(await page.settled(said, true), true);
      await page.run("globalThis.starlightpdf.Signature.prototype.verify = globalThis.verify;");
      const breaks = ["Breaks the signatures of approval.pdf."];
      assert.deepEqual(await page.settled(TOLD, breaks), breaks);
      assert.deepEqual(await page.settled(MARKS, ["Signed"]), ["Signed"]);
      await apply(page);
      await close(page);
      assert.deepEqual(await page.settled(MARKS, ["Signature broken"]), ["Signature broken"]);
    });
  });
}
