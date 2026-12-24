// How many rows of its pages a file's tray shows.
import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, inTray, LIMIT, onTool, pageOf, type ToolPage } from "./tool.mts";

const HANDLE = inTray("long.pdf", "[role=separator]");
const ROWS = `${HANDLE}?.getAttribute("aria-valuetext") ?? null`;
const STRIP = inTray("long.pdf", ".strip");
const PAGES = '.tray[aria-label="long.pdf"] [role=option]';
const FOCUSED = "[...document.activeElement.parentElement.children].indexOf(document.activeElement) + 1";
/** Page expression: the numbers of the pages of long.pdf that are in its strip, whole. */
const SHOWN = `((strip) => [...document.querySelectorAll('${PAGES}')].flatMap((found, index) => {
  const { bottom, left, right, top } = found.getBoundingClientRect();
  const inside = left > strip.left - 1 && right < strip.right + 1 && top > strip.top - 1 && bottom < strip.bottom + 1;
  return inside ? [index + 1] : [];
}))(${STRIP}.getBoundingClientRect())`;
const BARS = `[...document.querySelectorAll("[data-slot=scroll-area-scrollbar]")].filter((bar) => bar.checkVisibility())
  .map((bar) => bar.dataset.orientation)`;

/** The numbers from `first` to `last`. */
function range(first: number, last: number): number[] {
  return Array.from({ length: last - first + 1 }, (_, index) => first + index);
}

/** Opens long.pdf, of `count` pages; gives how many are in the row it shows. */
async function openLong(page: ToolPage, count = 30): Promise<number> {
  await page.give(
    "long.pdf",
    `const pdf = await Document.create();
for (let index = 0; index < ${count}; index += 1) {
  await pdf.insertBlankPage({ height: 100, width: 100 });
}`,
  );
  await page.run(`await until("the pages", () => document.querySelectorAll('${PAGES}').length === ${count});`);
  await page.settled(ROWS, "1 row");
  return ((await page.run(`return ${SHOWN};`)) as number[]).length;
}

/** Drags the bottom edge of long.pdf down by the height of `rows` rows. */
async function pull(page: ToolPage, rows: number): Promise<void> {
  const y = await page.run(`const row = ${pageOf("long.pdf", 1)}.offsetHeight;
return 0.5 + (${rows} * row) / ${HANDLE}.offsetHeight;`);
  await page.drag(HANDLE, HANDLE, { x: 0.5, y: Number(y) });
}

it("the bottom edge of a tray pulls down whole rows of its pages, which is no step of undo", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    const row = await openLong(page);
    assert.equal(await page.run(`return ${ROWS};`), "1 row");
    assert.deepEqual(await page.settled(SHOWN, range(1, row)), range(1, row));
    assert.deepEqual(await page.settled(BARS, ["horizontal"]), ["horizontal"]);
    await page.pick("long.pdf", 1);
    await page.click("Rotate right");
    // Let go near two rows, it goes to them.
    await pull(page, 1.1);
    assert.equal(await page.settled(ROWS, "2 rows"), "2 rows");
    assert.deepEqual(await page.settled(SHOWN, range(1, 2 * row)), range(1, 2 * row));
    assert.deepEqual(await page.settled(BARS, ["vertical"]), ["vertical"]);
    await page.click("Undo");
    assert.equal(await page.settled(`nameOf(${pageOf("long.pdf", 1)})`, "Page 1"), "Page 1");
    assert.equal(await page.run(`return ${ROWS};`), "2 rows");
    // Not past its last page.
    await pull(page, 30);
    assert.deepEqual(await page.settled(SHOWN, range(1, 30)), range(1, 30));
    assert.deepEqual(await page.settled(BARS, []), []);
    await page.run(`${HANDLE}.scrollIntoView({ behavior: "instant", block: "center" });`);
    await page.swipe(HANDLE, { x: 0, y: -400 });
    assert.deepEqual(await page.settled(BARS, ["vertical"]), ["vertical"]);
  });
});

it("a tray is resized by keyboard, by double-click and from its menu", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const row = await openLong(page);
    const all = `${Math.ceil(30 / row)} rows`;
    await page.reach("Rows shown of long.pdf");
    for (const [key, rows] of [
      ["down", "2 rows"],
      ["down", "3 rows"],
      ["up", "2 rows"],
      ["end", all],
      ["down", all],
      ["home", "1 row"],
      ["enter", all],
      ["enter", "1 row"],
    ] as const) {
      await page.press(key);
      assert.equal(await page.settled(ROWS, rows), rows, key);
    }
    await page.doubleClick(HANDLE);
    assert.equal(await page.settled(ROWS, all), all);
    assert.deepEqual(await page.settled(SHOWN, range(1, 30)), range(1, 30));
    assert.deepEqual(await page.settled(BARS, []), []);
    await page.click("More for long.pdf");
    await page.click("Show one row", "menuitem");
    assert.equal(await page.settled(ROWS, "1 row"), "1 row");
    await page.click("More for long.pdf");
    await page.click("Show all pages", "menuitem");
    assert.equal(await page.settled(ROWS, all), all);
    // Undo brings them back with the file.
    await page.click("More for long.pdf");
    await page.click("Remove", "menuitem");
    assert.deepEqual(...(await page.desk()));
    await page.click("Undo");
    assert.equal(await page.settled(ROWS, all), all);
  });
});

it("a page of the second row drops where it is let go, in its file or another", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const row = await openLong(page);
    await page.choose(corpus("insert", "links.pdf"));
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    await page.reach("Rows shown of long.pdf");
    await page.press("down");
    assert.deepEqual(await page.settled(SHOWN, range(1, 2 * row)), range(1, 2 * row));
    await page.drag(pageOf("long.pdf", row + 2), pageOf("links.pdf", 2), { x: 0.1, y: 0.5 });
    const names = `[...${inTray("links.pdf", ".pages")}.children].map(nameOf)`;
    const moved = [
      "Page 1",
      `Page 2, page ${row + 2} of long.pdf`,
      "Page 3, page 2 of links.pdf",
      "Page 4, page 3 of links.pdf",
    ];
    assert.deepEqual(await page.settled(names, moved), moved);
    // The end of the first row is not the start of the second: the mark is where the pointer is.
    await page.carry(pageOf("long.pdf", 1), pageOf("long.pdf", row), { x: 0.9, y: 0.5 });
    const marked = `[...document.querySelectorAll('${PAGES}')].findIndex((found) => found.dataset.drop === "after") + 1`;
    assert.equal(await page.settled(marked, row), row);
    await page.press("escape");
    await page.drag(pageOf("long.pdf", 1), pageOf("long.pdf", row), { x: 0.9, y: 0.5 });
    const first = `nameOf(${pageOf("long.pdf", row)})`;
    assert.equal(await page.settled(first, `Page ${row}, page 1 of long.pdf`), `Page ${row}, page 1 of long.pdf`);
  });
});

it("arrows go along the rows of a tray, and between them", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const row = await openLong(page);
    await page.reach("Rows shown of long.pdf");
    await page.press("down");
    await page.pick("long.pdf", row);
    for (const [key, number] of [
      ["right", row + 1],
      ["left", row],
      ["down", 2 * row],
      ["down", 3 * row],
      ["up", 2 * row],
    ] as const) {
      await page.press(key);
      assert.equal(await page.settled(FOCUSED, number), number, key);
    }
  });
});

it("a long file draws only the pages in sight, wherever its rows are scrolled to", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const row = await openLong(page, 300);
    await page.reach("Rows shown of long.pdf");
    await page.press("down");
    await page.press("down");
    const drawn = `[...document.querySelectorAll('${PAGES}')].flatMap((found, index) => found.querySelector("img") ? [index + 1] : [])`;
    assert.deepEqual(await page.settled(drawn, range(1, 3 * row)), range(1, 3 * row));
    await page.run(`${STRIP}.scrollTop = 10 * ${pageOf("long.pdf", 1)}.offsetHeight;`);
    const last = `${drawn}.every((number) => number > 9 * ${row} && number <= 15 * ${row}) && ${drawn}.length >= 3 * ${row}`;
    assert.equal(await page.settled(last, true), true);
  });
});
