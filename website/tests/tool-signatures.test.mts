// The panel that shows signatures.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { it } from "node:test";
import { corpus, LIMIT, onTool, type ToolPage } from "./tool.mts";

const TARGET = corpus("insert", "target.pdf");
const FACTS = "Ada Signer|Example Signers, Ltd.|I approve this document|Malmö|2025-06-15T10:30:00+02:00";

const APPROVAL = corpus("signatures", "approval.pdf");

/** Page expression: whether the key of the panel can be used. */
const USABLE = `[...document.querySelectorAll("button")].find((key) => nameOf(key) === "Signatures")
  ?.matches(":not(:disabled, [aria-disabled=true])") ?? null`;
/** Page expression: what became of each signature shown. */
const STATES = `[...document.querySelectorAll("[role=dialog] [data-state]")].flatMap(({ dataset }) =>
  ["broken", "changed", "damaged", "disallowed", "unchanged", "unknown"].filter((state) => state === dataset.state))`;

/** What follows a signature in the space for it. */
const FILL = /(?:00)+>/u;

/** The file at `path`, a character a byte. */
async function textOf(path: string): Promise<string> {
  return Array.from(await readFile(path), (byte) => String.fromCharCode(byte)).join("");
}

/** Opens `text`, a byte a character, as the file `name`. */
async function open(page: ToolPage, name: string, text: string): Promise<void> {
  await page.run(`const files = new DataTransfer();
files.items.add(new File([Uint8Array.from(atob("${btoa(text)}"), (character) => character.charCodeAt(0))], "${name}"));
const input = await until("a file input", () => document.querySelector("input[type=file]"));
input.files = files.files;
input.dispatchEvent(new Event("change", { bubbles: true }));`);
}

/** `file` with `objects`, by number, in an update after it (ISO 32000-2:2020, 7.5.6). */
function updated(file: string, objects: ReadonlyMap<number, string>): string {
  let text = file;
  let table = "xref\n";
  for (const [number, body] of objects) {
    table += `${number} 1\n${String(text.length).padStart(10, "0")} 00000 n \n`;
    text += `${number} 0 obj\n${body}\nendobj\n`;
  }
  const previous = file.slice(file.lastIndexOf("startxref")).split("\n")[1];
  const trailer = `trailer\n<< /Size 11 /Root 1 0 R /Prev ${previous} >>`;
  return `${text}${table}${trailer}\nstartxref\n${text.length}\n%%EOF\n`;
}

// How tests/corpus-generators/signatures.py makes each: signed, then the page is drawn anew (approval-changed) or a
// field is filled (p1-changed, p2-filled) in an update, or a signed byte is another. P 1 permits no change, P 2 filling
// (ISO 32000-2:2020, 12.8.2.2); others may be denied elsewhere (12.8.2.4), so none is said to be permitted.
for (const [path, state] of [
  [APPROVAL, "unchanged"],
  [corpus("signatures", "approval-changed.pdf"), "changed"],
  [corpus("signatures", "p2-filled.pdf"), "changed"],
  [corpus("signatures", "p1-changed.pdf"), "disallowed"],
  [corpus("signatures", "byte-changed.pdf"), "broken"],
  [corpus("signatures", "curve-p521.pdf"), "unknown"],
] as const) {
  it(`the signature of ${path.split("/").at(-1)} shows as ${state}`, { timeout: LIMIT }, async () => {
    await onTool(async (page) => {
      await page.choose(path);
      await page.click("Signatures");
      assert.deepEqual(await page.settled(STATES, [state]), [state]);
    });
  });
}

it("a signature made a certification by a later change is shown as what it was", { timeout: LIMIT }, async () => {
  const file = await textOf(APPROVAL);
  const start = file.lastIndexOf("\n6 0 obj\n") + "\n6 0 obj\n".length;
  const signature = file.slice(start, file.indexOf("\nendobj", start));
  const rights = "/Reference [<< /TransformMethod /DocMDP /TransformParams << /P 2 /V /1.2 >> >>]";
  const drawn = "0 0 1 RG 20 180 m 180 20 l S";
  const forged = updated(
    file,
    new Map([
      [4, `<< /Length ${drawn.length} >>\nstream\n${drawn}\nendstream`],
      [6, signature.replace("<<", `<< ${rights}`)],
    ]),
  );
  await onTool(async (page) => {
    await open(page, "forged.pdf", forged);
    await page.click("Signatures");
    assert.deepEqual(await page.settled(STATES, ["changed"]), ["changed"]);
    const kind = 'document.querySelector("[role=dialog] dd:not(:has(time))")?.textContent ?? null';
    const now = await page.run(`return ${kind};`);
    await page.click("Close");
    await page.choose(APPROVAL);
    await page.run(`await until("both trays", () => document.querySelectorAll(".tray").length === 2);`);
    await page.pick("approval.pdf", 1);
    await page.click("Signatures");
    assert.deepEqual(await page.settled(STATES, ["unchanged"]), ["unchanged"]);
    assert.equal(await page.run(`return ${kind};`), now);
  });
});

it("a damaged signature shows as such, beside the others", { timeout: LIMIT }, async () => {
  const file = await textOf(APPROVAL);
  // The value of the signature is the last thing in it (RFC 5652, 5.3); zeros fill the rest.
  const last = file.search(FILL) - 9;
  const value = `${file.slice(0, last)}${file[last] === "0" ? "1" : "0"}${file.slice(last + 1)}`;
  // Of the two signatures the second covers the first, so that a change in that is one of what the second signed.
  const two = await textOf(corpus("signatures", "p2-signed.pdf"));
  const range = two.replace("/ByteRange [0", "/ByteRange [x");
  await onTool(async (page) => {
    await open(page, "value.pdf", value);
    await page.click("Signatures");
    assert.deepEqual(await page.settled(STATES, ["damaged"]), ["damaged"]);
    await page.click("Close");
    await open(page, "range.pdf", range);
    await page.run(`await until("both trays", () => document.querySelectorAll(".tray").length === 2);`);
    await page.click("Signatures");
    const all = ["damaged", "damaged", "broken"];
    assert.deepEqual(await page.settled(STATES, all), all);
  });
});

it("a signature says who signed, when, where and why", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(APPROVAL);
    await page.click("Signatures");
    const missing = `${JSON.stringify(FACTS.split("|"))}.filter((fact) =>
  !document.querySelector("[role=dialog]")?.innerText.includes(fact) &&
  document.querySelector("[role=dialog] time")?.dateTime !== fact)`;
    assert.deepEqual(await page.settled(missing, []), []);
  });
});

it("the key is off without signatures, and a change here shows in them", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await page.run(`await until("its tray", () => document.querySelector(".tray"));`);
    assert.equal(await page.settled(USABLE, false), false);
    await page.choose(APPROVAL, corpus("signatures", "p2-signed.pdf"));
    await page.run(`await until("the trays", () => document.querySelectorAll(".tray").length === 3);`);
    await page.click("Signatures");
    const all = ["unchanged", "changed", "unchanged"];
    assert.deepEqual(await page.settled(STATES, all), all);
    await page.pick("target.pdf", 1);
    assert.equal(await page.settled(USABLE, false), false);
    await page.pick("approval.pdf", 1);
    await page.click("Protect");
    await page.fill("Password to open", "secret");
    await page.click("Protect now");
    await page.run(`await until("the panel to close", () => !document.querySelector("[role=dialog]"));`);
    await page.click("Signatures");
    assert.deepEqual(await page.settled(STATES, ["broken"]), ["broken"]);
  });
});
