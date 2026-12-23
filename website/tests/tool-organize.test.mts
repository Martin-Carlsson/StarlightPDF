import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, LIMIT, onTool, type PdfPage, type ToolPage } from "./tool.mts";

const TARGET = corpus("insert", "target.pdf");
const FORM = corpus("split", "form-fields.pdf");
const LINKS = corpus("insert", "links.pdf");
const UNMERGEABLE = corpus("pages", "page-stream.pdf");

const PAGE_1 = "target.pdf page 1";
const PAGE_2 = "target.pdf page 2";
const BOTH = [PAGE_1, PAGE_2];
const FORMS = ["form-fields.pdf page 1", "form-fields.pdf page 2"];
// What tests/corpus-generators/insert.py and split.py give the pages.
const FIRST: PdfPage = { content: "/X Do", rotation: 270, size: [100, 50] };
const SECOND: PdfPage = { ...FIRST, content: "3 w /X Do" };
const FORM_PAGE: PdfPage = { content: "0 0 m 100 100 l S", rotation: 0, size: [200, 200] };
const LINKED: PdfPage = { content: "0.4 g", rotation: 0, size: [100, 100] };

const QUESTION = 'document.querySelector("[role=alertdialog]") !== null';

/** The names of the sheets, null until their page shows, once they are `names` or time runs out. */
async function sheets(page: ToolPage, names: readonly string[]): Promise<unknown> {
  return await page.settled(
    `[...document.querySelectorAll("[role=option]")].map((sheet) =>
  nameOf(sheet) === "Blank page" || sheet.querySelector("img")?.naturalWidth > 0 ? nameOf(sheet) : null)`,
    names,
  );
}

it("dragging page 1 after page 2 merges the pages swapped", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(await sheets(page, BOTH), BOTH);
    await page.drag(PAGE_1, 1.5);
    assert.deepEqual(await sheets(page, [PAGE_2, PAGE_1]), [PAGE_2, PAGE_1]);
    await page.click("Merge");
    assert.deepEqual(await page.pages("merged.pdf"), [SECOND, FIRST]);
  });
});

it("pages can be turned, duplicated, extracted and deleted", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.choose(TARGET);
    await page.click(PAGE_1, "option");
    await page.click("Rotate right");
    await page.click("Duplicate");
    await page.click("Rotate left");
    await page.click("Rotate left");
    await page.click("Extract");
    assert.deepEqual(await page.pages("extracted.pdf"), [{ ...FIRST, rotation: 180 }]);
    await page.click(PAGE_2, "option");
    await page.click("Delete");
    await page.click("Merge");
    assert.deepEqual(await page.pages("merged.pdf"), [
      { ...FIRST, rotation: 180 },
      { ...FIRST, rotation: 0 },
    ]);
  });
});

it("a blank page follows the selection, as large as the page before it shows", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.choose(TARGET);
    await page.click(PAGE_1, "option");
    await page.click("Add blank page");
    const names = [PAGE_1, "Blank page", PAGE_2];
    assert.deepEqual(await sheets(page, names), names);
    await page.click("Merge");
    assert.deepEqual(await page.pages("merged.pdf"), [FIRST, { content: "", rotation: 0, size: [50, 100] }, SECOND]);
  });
});

it("a blank page after one with a UserUnit is as large in points", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.choose(corpus("render", "output-user-unit.pdf"));
    await page.click("output-user-unit.pdf page 1", "option");
    await page.click("Add blank page");
    await page.click("Blank page", "option");
    await page.click("Extract");
    // 50 by 50 units of 2 points (ISO 32000-2, 7.7.3.3).
    assert.deepEqual(await page.pages("extracted.pdf"), [{ content: "", rotation: 0, size: [100, 100] }]);
  });
});

it("the pages follow the files opened and removed", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(await sheets(page, BOTH), BOTH);
    await page.choose(FORM);
    assert.deepEqual(await sheets(page, [...BOTH, ...FORMS]), [...BOTH, ...FORMS]);
    await page.click("Remove target.pdf");
    assert.deepEqual(await sheets(page, FORMS), FORMS);
    await page.click("Select all");
    await page.click("Delete");
    assert.deepEqual(await sheets(page, []), []);
  });
});

it("merging asks before dropping content", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.choose(TARGET, FORM);
    assert.deepEqual(await sheets(page, [...BOTH, ...FORMS]), [...BOTH, ...FORMS]);
    await page.click("Merge");
    assert.equal(await page.settled(QUESTION, true), true);
    await page.run(
      '[...document.querySelectorAll("[role=alertdialog] button")].find((key) => nameOf(key) === "Cancel").click();',
    );
    assert.equal(await page.settled(QUESTION, false), false);
    // Merges once the first job has ended.
    await page.click("Merge");
    assert.equal(await page.settled(QUESTION, true), true);
    assert.deepEqual(await page.tray("output", []), []);
    await page.click("Continue anyway");
    assert.deepEqual(await page.pages("merged.pdf"), [FIRST, SECOND, FORM_PAGE, FORM_PAGE]);
  });
});

it("a page between pages that link each other loses nothing", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    const [first, ...rest] = ["links.pdf page 1", "links.pdf page 2", "links.pdf page 3"];
    await page.choose(LINKS, TARGET);
    assert.deepEqual(await sheets(page, [first, ...rest, ...BOTH]), [first, ...rest, ...BOTH]);
    await page.click(PAGE_1, "option");
    await page.click("Move earlier");
    await page.click("Move earlier");
    const mixed = [first, PAGE_1, ...rest, PAGE_2];
    assert.deepEqual(await sheets(page, mixed), mixed);
    await page.click("Merge");
    // Completes only if no question is asked.
    assert.deepEqual(await page.pages("merged.pdf"), [
      LINKED,
      FIRST,
      { ...LINKED, content: "0.5 g" },
      { ...LINKED, content: "0.6 g" },
      SECOND,
    ]);
  });
});

it("a result shows on the screen though many pages are above or below it", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.give(
      "long.pdf",
      `const pdf = await Document.create();
for (let index = 0; index < 300; index += 1) {
  await pdf.insertBlankPage({ height: 100, width: 100 });
}`,
    );
    for (const [index, width] of [1280, 390].entries()) {
      await page.resize(width);
      await page.run(`await until("the pages", () => document.querySelectorAll("[role=option]").length === 300);
(await named("button", "Merge")).scrollIntoView({ behavior: "instant", block: "end" });`);
      await page.click("Merge");
      const shown = `[[...document.querySelectorAll(".result")][${index}]].map((result) => {
  const { bottom, top } = result?.getBoundingClientRect() ?? {};
  return top >= 0 && bottom <= innerHeight;
})[0]`;
      assert.equal(await page.settled(shown, true), true, String(width));
    }
  });
});

it("a failed merge shows an error and no result", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    const names = [...BOTH, "page-stream.pdf page 1"];
    await page.choose(TARGET, UNMERGEABLE);
    assert.deepEqual(await sheets(page, names), names);
    await page.click("Merge");
    await page.run('await until("an error", () => document.body.textContent.includes("Merge failed"));');
    assert.deepEqual(await page.tray("output", []), []);
  });
});

it("organizing works by keyboard alone", { timeout: LIMIT }, async () => {
  await onTool("", async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(await sheets(page, BOTH), BOTH);
    await page.reach(PAGE_1);
    await page.press("enter");
    await page.press("right");
    await page.press("enter");
    assert.deepEqual(await sheets(page, [PAGE_2, PAGE_1]), [PAGE_2, PAGE_1]);
    await page.press("delete");
    assert.deepEqual(await sheets(page, [PAGE_2]), [PAGE_2]);
    await page.press("space");
    await page.reach("Extract");
    await page.press("enter");
    assert.deepEqual(await page.tray("output", ["extracted.pdf"]), ["extracted.pdf"]);
    await page.reach("Download extracted.pdf");
    assert.deepEqual(await page.pages("extracted.pdf"), [SECOND]);
  });
});
