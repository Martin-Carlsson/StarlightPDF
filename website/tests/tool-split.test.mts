import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, LIMIT, onTool, type PdfPage, type ToolPage } from "./tool.mts";

const PAGES = corpus("split", "pages.pdf");
const FORM = corpus("split", "form-fields.pdf");
/** Opens with the password `user`. */
const ENCRYPTED = corpus("encryption", "r4-aes-128.pdf");

// What tests/corpus-generators/split.py gives the pages; `pages` reads no array of contents.
const FIRST: PdfPage = { content: "BT /F1 24 Tf 72 700 Td (a) Tj ET", rotation: 90, size: [612, 792] };
const SECOND: PdfPage = { content: "q 100 0 0 100 50 50 cm /Im1 Do Q", rotation: 180, size: [590, 770] };
const THIRD: PdfPage = { content: "BT /F1 12 Tf 30 30 Td (aa) Tj ET", rotation: 270, size: [280, 380] };
const FOURTH: PdfPage = { content: "", rotation: 0, size: [420, 595] };
const FIFTH: PdfPage = { content: "BT /F1 12 Tf 60 60 Td (aaaa) Tj ET", rotation: 90, size: [450, 650] };
const SOURCES = [FIRST, SECOND, THIRD, FOURTH, FIFTH];

const QUESTION = 'document.querySelector("[role=alertdialog]") !== null';
/** Whether the page refuses what the focused input holds, and the split. */
const REFUSED = `[
  document.activeElement.getAttribute("aria-invalid") === "true",
  [...document.querySelectorAll("button:not([role])")].find((key) => nameOf(key) === "Split").matches("[aria-disabled=true]"),
]`;

/** Per page of the strip: the numbers of the files that start there, and whether any file has it. */
const MARKS = `[...document.querySelectorAll(".strip-page")].map((page) => [
  [...page.querySelector(".strip-start").textContent.matchAll(/\\d+/gu)].map(Number),
  page.matches("[data-picked]"),
])`;

/** What `MARKS` gives if the strip tells what the results `names` hold. */
async function marksOf(page: ToolPage, names: readonly string[]): Promise<unknown> {
  const files: number[][] = [];
  for (const name of names) {
    const found = (await page.pages(name)).map((made) => JSON.stringify(made));
    files.push(found.map((made) => SOURCES.findIndex((source) => JSON.stringify(source) === made)));
  }
  return SOURCES.map((_, index) => [
    files.flatMap(([start], file) => (start === index ? [file + 1] : [])),
    files.flat().includes(index),
  ]);
}

it("the strip marks where each file made starts and what is left out", { timeout: LIMIT }, async () => {
  await onTool("#split", async (page) => {
    await page.choose(PAGES);
    await page.fill("Pages per file", "2");
    await page.click("Split");
    const names = ["pages-1.pdf", "pages-2.pdf", "pages-3.pdf"];
    assert.deepEqual(await page.tray("output", names), names);
    const every = await marksOf(page, names);
    assert.deepEqual(await page.settled(MARKS, every), every);

    await page.check("Ranges");
    await page.fill("Page ranges", "3-2, 5, 3,");
    assert.deepEqual(await page.settled(REFUSED, [true, true]), [true, true]);
    const top = "Math.round(document.activeElement.getBoundingClientRect().top)";
    const place = await page.run(`return ${top};`);
    await page.fill("Page ranges", "3-2, 5, 3");
    assert.deepEqual(await page.settled(REFUSED, [false, false]), [false, false]);
    assert.equal(await page.run(`return ${top};`), place);
    await page.click("Split");
    const more = names.map((name) => name.replace(".pdf", " (2).pdf"));
    assert.deepEqual(await page.tray("output", [...names, ...more]), [...names, ...more]);
    const ranges = await marksOf(page, more);
    assert.deepEqual(await page.settled(MARKS, ranges), ranges);
  });
});

it("splitting every 2 pages leaves the rest in the last part", { timeout: LIMIT }, async () => {
  await onTool("#split", async (page) => {
    await page.choose(PAGES);
    await page.fill("Pages per file", "1.5");
    assert.deepEqual(await page.settled(REFUSED, [true, true]), [true, true]);
    await page.fill("Pages per file", "2");
    await page.click("Split");
    const names = ["pages-1.pdf", "pages-2.pdf", "pages-3.pdf"];
    assert.deepEqual(await page.tray("output", names), names);
    assert.deepEqual(await page.pages("pages-1.pdf"), [FIRST, SECOND]);
    assert.deepEqual(await page.pages("pages-2.pdf"), [THIRD, FOURTH]);
    assert.deepEqual(await page.pages("pages-3.pdf"), [FIFTH]);
  });
});

it("ranges make a file each, once they are right", { timeout: LIMIT }, async () => {
  await onTool("#split", async (page) => {
    await page.choose(PAGES);
    await page.check("Ranges");
    await page.reach("Page ranges");
    assert.deepEqual(await page.settled(REFUSED, [false, true]), [false, true]);
    for (const wrong of ["1-3, 6", "0", "2-", "1;2", "1,,2"]) {
      await page.fill("Page ranges", wrong);
      assert.deepEqual(await page.settled(REFUSED, [true, true]), [true, true], wrong);
      await page.fill("Page ranges", "1");
      assert.deepEqual(await page.settled(REFUSED, [false, false]), [false, false]);
    }
    await page.fill("Page ranges", " 2 - 3,5-4, 2");
    await page.click("Split");
    const names = ["pages-1.pdf", "pages-2.pdf", "pages-3.pdf"];
    assert.deepEqual(await page.tray("output", names), names);
    assert.deepEqual(await page.pages("pages-1.pdf"), [SECOND, THIRD]);
    assert.deepEqual(await page.pages("pages-2.pdf"), [FIFTH, FOURTH]);
    assert.deepEqual(await page.pages("pages-3.pdf"), [SECOND]);
  });
});

it("each part keeps the information dictionary", { timeout: LIMIT }, async () => {
  await onTool("#split", async (page) => {
    await page.choose(corpus("info", "full.pdf"));
    await page.click("Split");
    // What tests/conformance/info.tsv lists of full.pdf.
    assert.deepEqual(await page.read("full-1.pdf", "return await pdf.infoDictionary();"), {
      author: "日本語",
      created: "1998-12-23T19:52:00-08:00",
      creator: "Hand (written)",
      keywords: "PDF, 😀",
      modified: "2024-02-29T12:34:56Z",
      producer: "StarlightPDF tests",
      subject: "Ελληνικά",
      title: "Café — € 5",
    });
  });
});

it("splitting asks once, for all parts, before dropping content", { timeout: LIMIT }, async () => {
  await onTool("#split", async (page) => {
    await page.choose(FORM);
    await page.click("Split");
    assert.equal(await page.settled(QUESTION, true), true);
    assert.deepEqual(await page.tray("output", []), []);
    await page.click("Continue anyway");
    const names = ["form-fields-1.pdf", "form-fields-2.pdf"];
    assert.deepEqual(await page.tray("output", names), names);
  });
});

it("splitting a locked file asks for its password first", { timeout: LIMIT }, async () => {
  await onTool("#split", async (page) => {
    await page.choose(ENCRYPTED);
    await page.click("Cancel");
    await page.click("Split");
    await page.fill("Password", "user");
    await page.press("enter");
    // Its parts are not encrypted.
    await page.click("Continue anyway");
    assert.deepEqual(await page.tray("output", ["r4-aes-128-1.pdf"]), ["r4-aes-128-1.pdf"]);
  });
});
