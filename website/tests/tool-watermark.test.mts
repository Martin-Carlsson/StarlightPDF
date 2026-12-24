// The panel that draws a text over pages.
import assert from "node:assert/strict";
import { it } from "node:test";
import { LIMIT, onTool, type ToolPage } from "./tool.mts";

/** In points: 10 mm, of which an inch has 25.4. */
const MARGIN = (10 * 72) / 25.4;
const REFUSED = `[...document.querySelectorAll("[role=dialog] button")].find((key) => nameOf(key) === "Add watermark")?.ariaDisabled === "true"`;
/** Page script: an upright page, one that lies on its side as shown, and one more. */
const PAGES = `const pdf = await Document.create();
await pdf.insertBlankPage({ height: 800, width: 600 });
await pdf.insertBlankPage({ height: 300, width: 500 });
await (await pdf.page({ index: 1 })).rotateBy({ degrees: 90 });
await pdf.insertBlankPage({ height: 800, width: 600 });`;
/** Of each page: each line, and where it is, in tenths of a point from the top left as shown. */
const LINES = `const pages = [];
for (let index = 0; index < (await pdf.pageCount()); index += 1) {
  const lines = [];
  for await (const { text, width, x, y } of (await pdf.page({ index })).blocks({ unit: "Line" })) {
    lines.push({ right: Math.round(10 * (x + width)), text, x: Math.round(10 * x), y: Math.round(10 * y) });
  }
  pages.push(lines);
}
return pages;`;

interface Line {
  readonly right: number;
  readonly text: string;
  readonly x: number;
  readonly y: number;
}

async function linesOf(page: ToolPage): Promise<Line[][]> {
  return (await page.read("pages.pdf", LINES)) as Line[][];
}

/** Applies the panel, which closes. */
async function add(page: ToolPage): Promise<void> {
  await page.click("Add watermark");
  await page.run(`await until("the panel to close", () => !document.querySelector("[role=dialog]"));`);
}

it("the text is over the pages selected, where it was put, as one step", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("pages.pdf", PAGES);
    await page.pick("pages.pdf", 1);
    await page.pick("pages.pdf", 2, "ctrlKey");
    await page.click("Watermark");
    await page.fill("Text", "Draft");
    await page.fill("Size (points)", "40");
    await page.check("Top right");
    await add(page);
    const [first, second, third] = await linesOf(page);
    for (const [found, width] of [
      [first, 600],
      // As it is turned.
      [second, 300],
    ] as const) {
      assert.deepEqual(
        found?.map(({ right, text, y }) => ({ right, text, y })),
        [{ right: Math.round(10 * (width - MARGIN)), text: "Draft", y: Math.round(10 * MARGIN) }],
      );
    }
    assert.deepEqual(third, []);
    await page.click("Undo");
    assert.deepEqual(await linesOf(page), [[], [], []]);
  });
});

it("the text has the color and opacity chosen", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give(
      "pages.pdf",
      "const pdf = await Document.create();\nawait pdf.insertBlankPage({ height: 200, width: 200 });",
    );
    await page.click("Watermark");
    // As wide as its size, and from 0.227 to 0.333 of that above the baseline in the font's own metrics.
    await page.fill("Text", "—");
    await page.fill("Size (points)", "100");
    await page.fill("Colour code", "#ff0000");
    await page.press("tab");
    await page.run(`const slider = await until("the slider", () => document.querySelector("[role=dialog] input[type=range]"));
slider.focus();`);
    await page.press("end");
    await add(page);
    // The middle of a line of 1.2 times the size is 0.345 of it above the baseline.
    const middle = 100 + 34.5 - 28;
    assert.deepEqual(
      await page.colours("pages.pdf", [
        [100, middle],
        [100, 150],
      ]),
      [
        [255, 0, 0],
        [255, 255, 255],
      ],
    );
  });
});

it("a text too wide is smaller, on one line", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("pages.pdf", PAGES);
    await page.click("Watermark");
    const text = "Strictly confidential, for the board only";
    await page.fill("Text", text);
    await add(page);
    const lines = await linesOf(page);
    for (const [index, width] of [600, 300, 600].entries()) {
      const [line, ...more] = lines[index] ?? [];
      assert.deepEqual([line?.text, more.length], [text, 0]);
      assert.ok(Math.abs((line?.x ?? 0) - 10 * MARGIN) < 10, `from ${line?.x}`);
      assert.ok(Math.abs((line?.right ?? 0) - 10 * (width - MARGIN)) < 10, `to ${line?.right}`);
    }
  });
});

it("what the fonts lack is named before anything is drawn", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("pages.pdf", PAGES);
    await page.click("Watermark");
    // Not in WinAnsiEncoding (ISO 32000-2:2020, D.2); the others are.
    await page.fill("Text", "é ж € א");
    await page.run(`const error = await until("why", () => document.querySelector("[role=dialog] [data-slot=field-error]")?.textContent);
if (!(error.includes("ж") && error.includes("א")) || error.includes("é") || error.includes("€")) {
  throw new Error(error);
}`);
    assert.equal(await page.settled(REFUSED, true), true);
    await page.fill("Text", "é €");
    assert.equal(await page.settled(REFUSED, false), false);
  });
});
