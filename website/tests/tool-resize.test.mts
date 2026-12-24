// The panel that scales pages with their content.
import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, inTray, LIMIT, onTool, type ToolPage } from "./tool.mts";

/** Five pages (tests/corpus-generators/split.py). */
const PAGES = corpus("split", "pages.pdf");
const LINKS = corpus("insert", "links.pdf");
const FORM = corpus("split", "form-fields.pdf");
const PROTECTED = corpus("encryption", "r4-aes-128.pdf");
/** Points per millimetre: an inch is 72 of the one and 25.4 of the other. */
const MM = 72 / 25.4;
const REFUSED =
  '[...document.querySelectorAll("[role=dialog] button")].find((key) => nameOf(key) === "Resize now")?.ariaDisabled === "true"';
/** Whether it is refused, and no job runs. */
const DONE = `${REFUSED} && document.querySelector(".panel-cancel") === null`;
const TOLD = 'await until("the end", () => document.querySelector("[role=dialog] .panel-told"));';
/** The size of each annotation of the first page, in points. */
const RECTS = `const found = [];
for await (const annotation of (await pdf.page({ index: 0 })).annotations()) {
  const { height, width } = await annotation.info();
  found.push([width, height]);
}
return found;`;

async function sizesOf(page: ToolPage, name: string): Promise<(readonly number[])[]> {
  return (await page.pages(name)).map(({ size }) => size);
}

/** `sizes` in tenths of a point, as the library writes numbers to a few digits. */
function near(sizes: readonly (readonly number[])[]): number[][] {
  return sizes.map((sides) => sides.map((side) => Math.round(side * 10)));
}

function times(sizes: readonly (readonly number[])[], factor: number): number[][] {
  return sizes.map((sides) => sides.map((side) => side * factor));
}

it("by percent the pages selected become as large as that, as one step", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    const before = await sizesOf(page, "pages.pdf");
    assert.equal(before.length, 5);
    await page.pick("pages.pdf", 2);
    await page.pick("pages.pdf", 4, "ctrlKey");
    await page.click("Resize");
    await page.check("Percent");
    await page.fill("Percent", "50");
    await page.click("Resize now");
    await page.run(TOLD);
    const half = times(before, 0.5);
    assert.deepEqual(
      near(await sizesOf(page, "pages.pdf")),
      near(before.map((size, index) => (index === 1 || index === 3 ? (half[index] ?? []) : size))),
    );
    // The same two are selected still.
    await page.click("Resize now");
    const quarter = times(before, 0.25);
    const small =
      'document.querySelector("[role=dialog] .panel-told") !== null && document.querySelector(".panel-cancel") === null';
    assert.equal(await page.settled(small, true), true);
    assert.deepEqual(
      near(await sizesOf(page, "pages.pdf")),
      near(before.map((size, index) => (index === 1 || index === 3 ? (quarter[index] ?? []) : size))),
    );
    await page.click("Undo");
    await page.click("Undo");
    assert.deepEqual(near(await sizesOf(page, "pages.pdf")), near(before));
  });
});

it("a page fits inside the paper chosen, turned as the page is", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give(
      "mixed.pdf",
      `const pdf = await Document.create();
await pdf.insertBlankPage({ height: 1200, width: 600 });
await pdf.insertBlankPage({ height: 300, width: 400 });
await pdf.insertBlankPage({ height: 1200, width: 600 });
await (await pdf.page({ index: 2 })).rotateBy({ degrees: 90 });`,
    );
    await page.click("Resize");
    await page.check("Letter");
    await page.click("Resize now");
    // Once they fit there is nothing more to do.
    assert.equal(await page.settled(DONE, true), true);
    // What size they have is still there to check.
    assert.equal(await page.settled('document.querySelector("[role=dialog] .makes") !== null', true), true);
    // Upright Letter is 612 by 792: 792 / 1200 is the smaller factor. On its side 612 / 300 is larger than 792 / 400.
    // The third shows on its side; its box is written upright (ISO 32000-2:2020, 7.7.3.3).
    assert.deepEqual(
      near(await sizesOf(page, "mixed.pdf")),
      near([
        [396, 792],
        [792, 594],
        [396, 792],
      ]),
    );
    await page.check("A3");
    assert.equal(await page.settled(REFUSED, false), false);
    await page.click("Resize now");
    assert.equal(await page.settled(DONE, true), true);
    const [tall] = await sizesOf(page, "mixed.pdf");
    assert.deepEqual(near([tall ?? []]), near([[210 * MM, 420 * MM]]));
  });
});

it("what is on the pages is scaled with them, and the file keeps the rest", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS, FORM);
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    const before = (await page.read("links.pdf", RECTS)) as number[][];
    const catalog = "return /AcroForm/u.test(await pdf.object({ id: await pdf.catalog() }));";
    assert.equal(before.length > 0, true);
    await page.click("Resize");
    await page.check("Percent");
    await page.fill("Percent", "200");
    await page.click("Resize now");
    await page.run(TOLD);
    assert.deepEqual(near((await page.read("links.pdf", RECTS)) as number[][]), near(times(before, 2)));
    assert.equal(await page.read("form-fields.pdf", catalog), true);
    assert.equal(await page.run('return document.querySelectorAll(".tray-mark[data-mark=loss]").length;'), 0);
  });
  await onTool(async (page) => {
    await page.choose(PROTECTED);
    await page.fill("Password", "user");
    await page.press("enter");
    await page.run('await until("it", () => document.querySelector(".tray"));');
    await page.click("Resize");
    await page.check("Percent");
    await page.fill("Percent", "50");
    await page.click("Resize now");
    await page.run(TOLD);
    assert.equal(await page.read("r4-aes-128.pdf", "return (await pdf.encryption()).cipher;", "user"), "Aes128");
    assert.equal(await page.settled(`${inTray("r4-aes-128.pdf", "[data-mark=password]")} !== null`, true), true);
  });
});

it("a percentage that is wrong, or changes nothing, is refused", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    await page.click("Resize");
    await page.check("Percent");
    for (const [percent, refused] of [
      ["", true],
      ["50", false],
      ["0", true],
      ["200", false],
      ["100", true],
      ["99999", true],
    ] as const) {
      await page.fill("Percent", percent);
      assert.equal(await page.settled(REFUSED, refused), refused, percent);
    }
  });
});

it("no page becomes longer than viewers take", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give(
      "large.pdf",
      "const pdf = await Document.create();\nawait pdf.insertBlankPage({ height: 1500, width: 2000 });",
    );
    await page.click("Resize");
    await page.check("Percent");
    // 14 400 points are 720 % of 2000 (ISO 32000-1:2008, Annex C.2).
    for (const [percent, refused] of [
      ["721", true],
      ["720", false],
    ] as const) {
      await page.fill("Percent", percent);
      assert.equal(await page.settled(REFUSED, refused), refused, percent);
    }
  });
});

it("bookmarks and links that may miss their place are said before", { timeout: LIMIT }, async () => {
  const hint = 'document.querySelector("[role=dialog] .may-miss") !== null';
  await onTool(async (page) => {
    await page.give(
      "places.pdf",
      `const pdf = await Document.create();
for (let index = 0; index < 3; index += 1) {
  await pdf.insertBlankPage({ height: 200, width: 200 });
}
await pdf.addBookmark(null, { target: "#page=1", title: "A page" });
await pdf.addBookmark(await pdf.addBookmark(null, { target: "", title: "Heading" }), { target: "#page=2&zoom=100,20,20", title: "A place" });`,
    );
    await page.click("Resize");
    // A page as a whole is found at any size.
    for (const [number, misses] of [
      [1, false],
      [2, true],
      [3, false],
    ] as const) {
      await page.pick("places.pdf", number);
      assert.equal(await page.settled(REFUSED, false), false);
      assert.equal(await page.settled(hint, misses), misses, String(number));
    }
  });
  await onTool(async (page) => {
    await page.choose(LINKS);
    await page.click("Resize");
    assert.equal(await page.settled(hint, true), true);
  });
});
