import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, LIMIT, onTool } from "./tool.mts";

const DAMAGED = corpus("repair", "two-faults.pdf");
const CLEAN = corpus("insert", "target.pdf");
const LOCKED = corpus("encryption", "r6-aes-256.pdf");
// ISO 32000-2:2020: bytes before the header, seen on opening, and a wrong stream Length, seen on reading the stream.
const HEADER = "7.5.2";
const LENGTH = "7.3.8.2";
/** What screen readers were last told. */
const ANNOUNCED = "document.querySelector(\"[data-ui-sdk-announcer='']\")?.textContent ?? null";
/** The clauses of the problems listed. */
const CLAUSES = `[...document.querySelectorAll("main li")].flatMap((item) =>
  /ISO 32000-2:2020, (?<clause>[\\d.]+)/u.exec(item.textContent)?.groups.clause ?? [])`;

it("a damaged file's faults are listed and its clean copy has none", { timeout: LIMIT }, async () => {
  await onTool("#repair", async (page) => {
    await page.choose(DAMAGED);
    assert.deepEqual(await page.settled(CLAUSES, [HEADER]), [HEADER]);
    await page.click("Save clean copy");
    assert.deepEqual(await page.settled(CLAUSES, [HEADER, LENGTH]), [HEADER, LENGTH]);
    assert.equal(await page.read("two-faults-repaired.pdf", "return await pdf.pageCount();"), 1);
    await page.click("Use two-faults-repaired.pdf as input");
    await page.click("Remove two-faults.pdf");
    assert.deepEqual(await page.settled(CLAUSES, []), []);
    await page.click("Save clean copy");
    assert.deepEqual(await page.tray("output", ["two-faults-repaired.pdf", "two-faults-repaired-repaired.pdf"]), [
      "two-faults-repaired.pdf",
      "two-faults-repaired-repaired.pdf",
    ]);
    assert.deepEqual(await page.settled(CLAUSES, []), []);
  });
});

it("a file saved while another shows lists all its faults", { timeout: LIMIT }, async () => {
  await onTool("#repair", async (page) => {
    await page.choose(DAMAGED, CLEAN);
    assert.deepEqual(await page.settled(CLAUSES, [HEADER]), [HEADER]);
    // Holds the save until released.
    await page.run(`const held = Promise.withResolvers();
globalThis.release = held.resolve;
const { prototype } = globalThis.starlightpdf.Document;
const { save } = prototype;
prototype.save = async function (...options) {
  await held.promise;
  return await save.apply(this, options);
};`);
    await page.click("Save clean copy");
    for (const [name, clauses] of [
      ["target.pdf", []],
      ["two-faults.pdf", [HEADER]],
    ] as const) {
      await page.reach("File");
      await page.press("enter");
      await page.click(name, "option");
      assert.deepEqual(await page.settled(CLAUSES, clauses), clauses);
    }
    await page.run("release();");
    assert.deepEqual(await page.tray("output", ["two-faults-repaired.pdf"]), ["two-faults-repaired.pdf"]);
    assert.deepEqual(await page.settled(CLAUSES, [HEADER, LENGTH]), [HEADER, LENGTH]);
  });
});

it("screen readers hear how many faults there are, not each", { timeout: LIMIT }, async () => {
  await onTool("#repair", async (page) => {
    await page.choose(DAMAGED);
    const opened = "two-faults.pdf: 1 problem found";
    assert.equal(await page.settled(ANNOUNCED, opened), opened);
    assert.equal(await page.run('return document.querySelector("main li p").closest("[aria-live]");'), null);
    await page.click("Save clean copy");
    const saved = "Clean copy added, 2 problems found";
    assert.equal(await page.settled(ANNOUNCED, saved), saved);
  });
});

it("unlocking a file keeps the focus in the panel", { timeout: LIMIT }, async () => {
  await onTool("#repair", async (page) => {
    await page.choose(LOCKED);
    await page.click("Cancel");
    await page.click("Unlock");
    await page.fill("Password", "user");
    await page.press("enter");
    assert.equal(await page.settled("nameOf(document.activeElement)", "Save clean copy"), "Save clean copy");
  });
});
