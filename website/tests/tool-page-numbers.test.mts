// The panel that numbers pages.
import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, LIMIT, onTool, type ToolPage } from "./tool.mts";

/** Points per millimetre: an inch is 72 of the one and 25.4 of the other. */
const MM = 72 / 25.4;
/** Of a line, by its size, as the library sets it by default. */
const LINE = 1.2;
const REFUSED = `[...document.querySelectorAll("[role=dialog] button")].find((key) => nameOf(key) === "Add numbers")?.ariaDisabled === "true"`;
/** Of each page: each line, and where it is, in points from the top left as shown. */
const LINES = `const pages = [];
for (let index = 0; index < (await pdf.pageCount()); index += 1) {
  const lines = [];
  for await (const { text, width, x, y } of (await pdf.page({ index })).blocks({ unit: "Line" })) {
    lines.push({ text, width, x, y });
  }
  pages.push(lines);
}
return pages;`;

interface Line {
  readonly text: string;
  readonly width: number;
  readonly x: number;
  readonly y: number;
}

function pages(count: number): string {
  return `const pdf = await Document.create();
for (let left = ${count}; left > 0; left -= 1) {
  await pdf.insertBlankPage({ height: 800, width: 600 });
}`;
}

async function linesOf(page: ToolPage, name: string): Promise<Line[][]> {
  return (await page.read(name, LINES)) as Line[][];
}

async function textsOf(page: ToolPage, name: string): Promise<string[]> {
  return (await linesOf(page, name)).map((lines) => lines.map(({ text }) => text).join("\n"));
}

/** In tenths of a point, as the library writes numbers to a few digits. */
function tenths(value: number): number {
  return Math.round(value * 10);
}

/** Applies the panel, which closes. */
async function add(page: ToolPage): Promise<void> {
  await page.click("Add numbers");
  await page.run(`await until("the panel to close", () => !document.querySelector("[role=dialog]"));`);
}

it("each page has its number in the middle of its foot, until undone", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("one.pdf", pages(3));
    await page.click("Page numbers");
    await page.fill("Margin (mm)", "15");
    await page.fill("Size (points)", "20");
    await add(page);
    const lines = (await linesOf(page, "one.pdf")).flat();
    assert.deepEqual(
      lines.map(({ text }) => text),
      ["1", "2", "3"],
    );
    for (const { width, x, y } of lines) {
      assert.equal(tenths(x + width / 2), tenths(300));
      assert.equal(tenths(y), tenths(800 - 15 * MM - LINE * 20));
    }
    await page.click("Undo");
    assert.deepEqual(await textsOf(page, "one.pdf"), ["", "", ""]);
  });
});

it("each file is counted on its own, without its first page, up to the last number", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("one.pdf", pages(3));
    await page.give("two.pdf", pages(4));
    await page.click("Page numbers");
    await page.check("Custom");
    await page.fill("Custom format", "– {n} of {total} –");
    await page.check("Top right");
    await page.fill("Start at", "9");
    await page.click("Skip page 1 of each file", "checkbox");
    await add(page);
    assert.deepEqual(await textsOf(page, "one.pdf"), ["", "– 9 of 10 –", "– 10 of 10 –"]);
    const two = await linesOf(page, "two.pdf");
    assert.deepEqual(
      two.map(([line]) => line?.text ?? ""),
      ["", "– 9 of 11 –", "– 10 of 11 –", "– 11 of 11 –"],
    );
    for (const { width, x, y } of two.flat()) {
      assert.equal(tenths(x + width), tenths(600 - 10 * MM));
      assert.equal(tenths(y), tenths(10 * MM));
    }
  });
});

it("only the pages selected are counted, and a format needs a number", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("one.pdf", pages(4));
    await page.pick("one.pdf", 2);
    await page.pick("one.pdf", 4, "ctrlKey");
    await page.click("Page numbers");
    await page.check("Custom");
    await page.fill("Custom format", "Page");
    assert.equal(await page.settled(REFUSED, true), true);
    await page.check("Page 1 of 9");
    await add(page);
    assert.deepEqual(await textsOf(page, "one.pdf"), ["", "Page 1 of 2", "", "Page 2 of 2"]);
  });
});

it("only page 1 of a file is skipped, whichever are selected", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("one.pdf", pages(4));
    await page.pick("one.pdf", 2);
    await page.pick("one.pdf", 3, "ctrlKey");
    await page.pick("one.pdf", 4, "ctrlKey");
    await page.click("Page numbers");
    await page.click("Skip page 1 of each file", "checkbox");
    await add(page);
    assert.deepEqual(await textsOf(page, "one.pdf"), ["", "1", "2", "3"]);
    await page.click("Undo");
    await page.pick("one.pdf", 1);
    await page.pick("one.pdf", 2, "ctrlKey");
    await page.click("Page numbers");
    await add(page);
    assert.deepEqual(await textsOf(page, "one.pdf"), ["", "1", "", ""]);
  });
});

it("a number is where the page shows it, cropped or in larger units", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Shown is the crop box, in units of 1/72 inch times UserUnit (ISO 32000-2:2020, 14.11.2, Table 31).
    await page.give(
      "boxes.pdf",
      `const pdf = await Document.open(await Source.fromBytes(new TextEncoder().encode(\`%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /CropBox [50 20 250 320] >> endobj
4 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] /UserUnit 2 >> endobj
trailer << /Size 5 /Root 1 0 R >>
\`)), null, { strict: false });`,
    );
    await page.click("Page numbers");
    await add(page);
    const lines = await linesOf(page, "boxes.pdf");
    for (const [index, [width, height]] of (
      [
        [200, 300],
        [600, 800],
      ] as const
    ).entries()) {
      const [line, ...more] = lines[index] ?? [];
      assert.deepEqual([line?.text, more.length], [String(index + 1), 0]);
      assert.equal(tenths((line?.x ?? 0) + (line?.width ?? 0) / 2), tenths(width / 2));
      assert.equal(tenths(line?.y ?? 0), tenths(height - 10 * MM - LINE * 11));
    }
  });
});

it("a signed file says that numbers break its signature, which they do", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("signatures", "approval.pdf"));
    await page.click("Page numbers");
    const said = `document.querySelector("[role=dialog] .signature-note")?.textContent.includes("approval.pdf") ?? false`;
    assert.equal(await page.settled(said, true), true);
    await add(page);
    assert.deepEqual(await textsOf(page, "approval.pdf"), ["1"]);
    await page.click("Signatures");
    const state = 'document.querySelector("[role=dialog] [data-state=broken]") !== null';
    assert.equal(await page.settled(state, true), true);
  });
});
