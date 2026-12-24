import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, LIMIT, onTool } from "./tool.mts";

const DAMAGED = corpus("repair", "two-faults.pdf");
const CLEAN = corpus("insert", "target.pdf");
// ISO 32000-2:2020: bytes before the header, seen on opening, and a wrong stream Length, seen on reading the stream.
const HEADER = "7.5.2";
const LENGTH = "7.3.8.2";
/** What screen readers were last told. */
const ANNOUNCED = "document.querySelector(\"[data-ui-sdk-announcer='']\")?.textContent ?? null";
/** The clauses of the problems listed. */
const CLAUSES = `[...document.querySelectorAll("[role=dialog] li")].flatMap((item) =>
  /ISO 32000-2:2020, (?<clause>[\\d.]+)/u.exec(item.textContent)?.groups.clause ?? [])`;
/** The files whose problems are listed. */
const FAULTY = '[...document.querySelectorAll("[role=dialog] h3")].map((name) => name.textContent)';

const NOTHING = "No problems found";
/** The key that repairs: whether it is disabled, and why. */
const REFUSED = `(() => {
  const key = [...document.querySelectorAll("[role=dialog] button")].find((found) => nameOf(found) === "Repair now");
  return [key?.ariaDisabled ?? null, document.getElementById(key?.getAttribute("aria-describedby"))?.textContent.trim() ?? ""];
})()`;
/** Page script: what is wrong with `pdf`, which is opened strictly; the save reads all of it. */
const FAULTS = "await pdf.save(await Sink.inMemory());\nreturn (await Array.fromAsync(pdf.warnings())).length;";
const DAMAGED_TRAY = ["two-faults.pdf", "Page 1"];
const CLEAN_TRAY = ["target.pdf", "Page 1", "Page 2"];

it("opening the panel finds a file's faults, and it still knows them once opened again", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(DAMAGED);
    await page.click("Repair");
    assert.deepEqual(await page.settled(CLAUSES, [HEADER, LENGTH]), [HEADER, LENGTH]);
    // Screen readers hear how many there are, not each.
    const read = "2 problems found";
    assert.equal(await page.settled(ANNOUNCED, read), read);
    assert.equal(await page.run('return document.querySelector("[role=dialog] li").closest("[aria-live]");'), null);
    await page.click("Close");
    await page.run('await until("the panel to go", () => document.querySelector("[role=dialog]") === null);');
    // Nothing is read again.
    await page.run(`globalThis.starlightpdf.Document.prototype.save = async () => {
  throw new Error("It was saved again");
};`);
    await page.click("Repair");
    assert.deepEqual(await page.settled(CLAUSES, [HEADER, LENGTH]), [HEADER, LENGTH]);
  });
});

it("Repair puts clean copies in place of the damaged files, as one step", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(DAMAGED, CLEAN);
    assert.deepEqual(...(await page.desk(DAMAGED_TRAY, CLEAN_TRAY)));
    const clean = await page.download("Download target.pdf");
    await page.click("Repair");
    assert.deepEqual(await page.settled(FAULTY, ["two-faults.pdf"]), ["two-faults.pdf"]);
    await page.click("Repair now");
    assert.deepEqual(await page.settled(FAULTY, []), []);
    // It says so once, and not that there was nothing.
    const repaired = "Repaired two-faults.pdf.";
    assert.deepEqual(await page.settled(REFUSED, ["true", repaired]), ["true", repaired]);
    const told = `[...document.querySelectorAll("[role=dialog] form p")].map((line) => line.textContent.trim())`;
    assert.deepEqual(await page.settled(told, [repaired]), [repaired]);
    assert.equal(await page.read("two-faults.pdf", FAULTS), 0);
    assert.equal(String(await page.download("Download target.pdf")), String(clean));
    await page.click("Undo");
    assert.deepEqual(await page.settled(CLAUSES, [HEADER, LENGTH]), [HEADER, LENGTH]);
  });
});

it("the list follows the selection, also while files are checked", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const image = ["c2-b8.pdf", "Page 1, c2-b8.png"];
    await page.choose(DAMAGED, CLEAN, corpus("images", "c2-b8.png"));
    assert.deepEqual(...(await page.desk(DAMAGED_TRAY, CLEAN_TRAY, image)));
    // Holds the check until released.
    await page.run(`const held = Promise.withResolvers();
globalThis.release = held.resolve;
const { prototype } = globalThis.starlightpdf.Document;
const { save } = prototype;
prototype.save = async function (...options) {
  await held.promise;
  return await save.apply(this, options);
};`);
    await page.click("Repair");
    // Seen on opening the file.
    assert.deepEqual(await page.settled(CLAUSES, [HEADER]), [HEADER]);
    await page.click("Select target.pdf", "checkbox");
    assert.deepEqual(await page.settled(FAULTY, []), []);
    await page.run("release();");
    assert.equal(await page.settled(ANNOUNCED, NOTHING), NOTHING);
    await page.click("Select target.pdf", "checkbox");
    assert.deepEqual(await page.settled(CLAUSES, [HEADER, LENGTH]), [HEADER, LENGTH]);

    // An image has nothing to check.
    await page.click("Select c2-b8.pdf", "checkbox");
    assert.deepEqual(await page.settled(FAULTY, []), []);
    assert.deepEqual(await page.settled(`(${REFUSED})[0]`, "true"), "true");

    // Nor has an empty desk, whatever the panel showed.
    await page.pick("c2-b8.pdf", 1);
    await page.shortcut("a");
    await page.press("delete");
    assert.deepEqual(...(await page.desk()));
    assert.deepEqual(await page.settled(`(${REFUSED})[0]`, "true"), "true");
    await page.shortcut("z");
    assert.deepEqual(await page.settled(FAULTY, ["two-faults.pdf"]), ["two-faults.pdf"]);
  });
});

it("a file that cannot be checked is named, and the others are", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(CLEAN, DAMAGED);
    assert.deepEqual(...(await page.desk(CLEAN_TRAY, DAMAGED_TRAY)));
    await page.run(`const { prototype } = globalThis.starlightpdf.Document;
const { save } = prototype;
let first = true;
prototype.save = async function (...options) {
  if (first) {
    first = false;
    throw new Error("It broke");
  }
  return await save.apply(this, options);
};`);
    await page.click("Repair");
    assert.deepEqual(await page.settled(CLAUSES, [HEADER, LENGTH]), [HEADER, LENGTH]);
    const failed = 'document.querySelector("[role=dialog]").textContent.includes("target.pdf: It broke")';
    assert.equal(await page.settled(failed, true), true);
  });
});

it("a file whose problem a save does not repair stays as it is, and says so", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Its page tree has no Count (ISO 32000-2:2020, 7.7.3.2), which a save leaves so.
    await page.choose(corpus("page-count", "count-missing.pdf"), DAMAGED);
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    const before = await page.download("Download count-missing.pdf");
    await page.click("Repair");
    assert.deepEqual(await page.settled(FAULTY, ["count-missing.pdf", "two-faults.pdf"]), [
      "count-missing.pdf",
      "two-faults.pdf",
    ]);
    await page.click("Repair now");
    assert.deepEqual(await page.settled(FAULTY, ["count-missing.pdf"]), ["count-missing.pdf"]);
    assert.deepEqual(await page.settled(CLAUSES, ["7.7.3.2"]), ["7.7.3.2"]);
    const why = "1 problem could not be repaired";
    assert.deepEqual(await page.settled(REFUSED, ["true", why]), ["true", why]);
    const marks = '[...document.querySelectorAll(".tray-mark")].map((mark) => mark.textContent.trim())';
    assert.deepEqual(await page.settled(marks, [why, "Repaired"]), [why, "Repaired"]);
    assert.equal(String(await page.download("Download count-missing.pdf")), String(before));
    // Only the other was a step.
    await page.click("Undo");
    assert.deepEqual(await page.settled(FAULTY, ["two-faults.pdf", "count-missing.pdf"]), [
      "two-faults.pdf",
      "count-missing.pdf",
    ]);
  });
});
