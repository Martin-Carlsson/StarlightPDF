// Crop in the page editor: what is drawn is the crop box (ISO 32000-2:2020, 14.11.2), in user space, y up.
import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, LIMIT, onTool, type Point, type ToolPage } from "./tool.mts";

/** Left, top, width and height; of a boundary, left, bottom, width and height. */
type Area = readonly [number, number, number, number];
type Place = readonly [x: number, y: number];

const BOARD = 'document.querySelector("svg[role=group]")';
const CROP = "document.querySelector(\"rect[aria-label='Crop']\")";
const SAID = 'document.querySelector(".editor-said")?.textContent';
/** The page as the board has it, and the crop on it, in whole points. */
const SHEET = `(({ height, width }) => [width, height].map(Math.round))(${BOARD}.viewBox.baseVal)`;
const DRAWN = `(${CROP} && ["x", "y", "width", "height"].map((side) => Math.round(Number(${CROP}.getAttribute(side)))))`;
/** The rows of edits, in full. */
const ROWS = `[...document.querySelectorAll("[role=dialog] li .edit-row")].map((row) =>
  [...row.children].map((part) => part.textContent.trim()).join(": "))`;
/** The characters of blocks/order.pdf. */
const ORDER: readonly Place[] = [
  [20, 92],
  [25, 92],
  [40, 146],
  [20, 172],
  [36, 172],
];

/** Page script: `boxes`, the crop box of each page in whole units, and `characters`, those of page 1 once it shows whole. */
const READ = `const round = ({ height, width, x, y }) => [x, y, width, height].map(Math.round);
const boxes = [];
for (let index = 0; index < (await pdf.pageCount()); index += 1) {
  boxes.push(round(await (await pdf.page({ index })).boundary()));
}
const first = await pdf.page({ index: 0 });
await first.setBoundary(await first.boundary({ kind: "Media" }));
const characters = [];
for await (const { x, y } of first.blocks({ unit: "Character" })) {
  characters.push([Math.round(x), Math.round(y)]);
}`;

async function boxesOf(page: ToolPage, name: string): Promise<unknown> {
  return await page.read(name, `${READ}\nreturn boxes;`);
}

/** Opens the editor with the tool; on a small screen from its drawer. */
async function open(page: ToolPage, tool = "Crop", number = 1): Promise<void> {
  await page.run(`await until("the files", () => document.querySelector("[role=option]"));
if (innerWidth < 768) {
  (await named("button", "More")).click();
}`);
  await page.click("Redact");
  await page.shown(number);
  if (tool !== "Redact") {
    await page.click(tool);
  }
}

/** Drags from one point of the sheet, `width` by `height` points, to another. */
async function drag(page: ToolPage, [width, height]: Place, from: Place, to: Place): Promise<void> {
  const [start, end] = [from, to].map(([x, y]) => ({ x: x / width, y: y / height })) as [Point, Point];
  await page.sweep(BOARD, start, end);
}

/** The crop drawn, once it is at `area` or time runs out, and `area`. */
async function drawn(page: ToolPage, area: Area): Promise<[found: unknown, expected: Area]> {
  return [await page.settled(DRAWN, area), area];
}

/** Applies the edits and gives what the editor says then. */
async function apply(page: ToolPage): Promise<unknown> {
  await page.click("Apply");
  await page.run(`await until("the end", () => ${SAID}?.startsWith("Applied."));`);
  return await page.run(`return ${SAID};`);
}

const HIDDEN = "Applied. What is outside a crop is hidden, not removed. Undo brings the original back.";
/** The shape of each page in the filmstrip, its width over its height. */
const FILM = `[...document.querySelectorAll(".film-page .paper")].map((paper) =>
  Math.round(100 * Number(paper.style.getPropertyValue("--ratio"))) / 100)`;

it("a crop starts at the one the page has, and can be made larger than that", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // MediaBox [0 0 612 792], CropBox [10 20 600 780].
    await page.choose(corpus("blocks", "ab-crop.pdf"));
    await open(page);
    const letter: Place = [612, 792];
    assert.deepEqual(await page.settled(SHEET, letter), letter);
    assert.deepEqual(...(await drawn(page, [10, 12, 590, 760])));
    await page.shown();
    assert.deepEqual(await page.run(`return ${ROWS};`), []);
    // The first corner in, the last out to that of the page.
    await drag(page, letter, [13, 15], [63, 55]);
    assert.deepEqual(...(await drawn(page, [60, 52, 540, 720])));
    await drag(page, letter, [597, 769], [611, 791]);
    assert.deepEqual(...(await drawn(page, [60, 52, 552, 740])));
    assert.deepEqual(await page.run(`return ${ROWS};`), ["Page 1, crop: 195 × 261 mm, hides the rest"]);
    assert.equal(await apply(page), HIDDEN);
    assert.deepEqual(await boxesOf(page, "ab-crop.pdf"), [[60, 0, 552, 740]]);
  });
});

it("a crop is where it is drawn on a turned page, which shows cropped", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // MediaBox [0 0 300 200], CropBox [50 20 250 180], turned 90 degrees clockwise: shows the point x, y at y, x.
    await page.choose(corpus("redact", "rotated.pdf"));
    await open(page);
    const sheet: Place = [200, 300];
    assert.deepEqual(await page.settled(SHEET, sheet), sheet);
    assert.deepEqual(...(await drawn(page, [20, 50, 160, 200])));
    await page.shown();
    await drag(page, sheet, [22, 52], [52, 72]);
    await drag(page, sheet, [178, 248], [188, 278]);
    assert.deepEqual(...(await drawn(page, [50, 70, 140, 210])));
    assert.equal(await apply(page), HIDDEN);
    assert.deepEqual(await boxesOf(page, "rotated.pdf"), [[70, 50, 210, 140]]);
    await page.click("Close");
    // 140 by 210; it was 160 by 200.
    const shape = `(({ naturalHeight, naturalWidth }) => Math.round((10 * naturalWidth) / naturalHeight) / 10)(
  document.querySelector(".tray [role=option] img") ?? {})`;
    assert.equal(await page.settled(shape, 0.7), 0.7);
  });
});

it("a crop is where it is drawn on a page with a UserUnit", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // MediaBox [0 0 50 50], UserUnit 2: 100 by 100 points.
    await page.choose(corpus("render", "output-user-unit.pdf"));
    await open(page);
    // All of it shows, so a drag draws another.
    assert.deepEqual(...(await drawn(page, [0, 0, 100, 100])));
    await drag(page, [100, 100], [20, 10], [70, 60]);
    assert.deepEqual(...(await drawn(page, [20, 10, 50, 50])));
    await apply(page);
    assert.deepEqual(await boxesOf(page, "output-user-unit.pdf"), [[10, 20, 25, 25]]);
  });
});

it("a page that came cropped can show whole, wherever it starts", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // MediaBox [10 20 110 100], CropBox [0 0 200 90].
    await page.choose(corpus("render", "output-crop-clamped.pdf"));
    await open(page);
    assert.deepEqual(...(await drawn(page, [0, 10, 100, 70])));
    await page.click("Show whole page");
    assert.deepEqual(...(await drawn(page, [0, 0, 100, 80])));
    assert.deepEqual(await page.run(`return ${ROWS};`), ["Page 1, crop: Whole page"]);
    assert.equal(await apply(page), "Applied. Undo brings the original back.");
    assert.deepEqual(await boxesOf(page, "output-crop-clamped.pdf"), [[10, 20, 100, 80]]);
    await page.click("Close");
    await page.click("Undo");
    assert.deepEqual(...(await page.display("output-crop-clamped.pdf", "Undone: output-crop-clamped.pdf uncropped")));
  });
});

it("a box outside the crop still removes, the crop only hides, and one Undo takes both and an image back", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page, "Redact");
    // The first character.
    await drag(page, [200, 200], [15, 88], [23, 104]);
    await page.run('await until("the box", () => document.querySelector("rect[data-kind=box]"));');
    // 15 points wide, from the middle of the page to 150, 150.
    await page.run(`const canvas = new OffscreenCanvas(20, 20);
const context = canvas.getContext("2d");
context.fillStyle = "#00f";
context.fillRect(0, 0, 20, 20);
const files = new DataTransfer();
files.items.add(new File([await canvas.convertToBlob()], "dot.png", { type: "image/png" }));
const input = document.querySelector("[role=dialog] input[type=file]");
input.files = files.files;
input.dispatchEvent(new Event("change", { bubbles: true }));
await until("the image", () => document.querySelector("rect[data-kind=image]"));`);
    await drag(page, [200, 200], [100, 100], [150, 150]);
    await page.click("Crop");
    assert.deepEqual(...(await drawn(page, [0, 0, 200, 200])));
    await drag(page, [200, 200], [10, 120], [188, 190]);
    const rows = [
      "Page 1, box 1: Outside the crop: still removed",
      "Page 1, image 1: dot.png",
      "Page 1, crop: 63 × 25 mm, hides the rest",
    ];
    assert.deepEqual(await page.settled(ROWS, rows), rows);
    const note = "A crop hides what is outside it, but leaves it in the file. Redact removes it.";
    assert.equal(
      await page.run(`return document.querySelector("[role=dialog]").textContent.includes("${note}");`),
      true,
    );
    await apply(page);
    const both = `${READ}\nreturn { boxes, characters };`;
    assert.deepEqual(await page.read("order.pdf", both), { boxes: [[10, 10, 178, 70]], characters: ORDER.slice(1) });
    // Less the corner of the crop.
    assert.deepEqual(await page.colours("order.pdf", [[140, 30]]), [[0, 0, 255]]);
    await page.shortcut("z");
    assert.deepEqual(await page.settled(ROWS, rows), rows);
    assert.deepEqual(await page.read("order.pdf", both), { boxes: [[0, 0, 200, 200]], characters: ORDER });
    assert.deepEqual(await page.colours("order.pdf", [[150, 150]]), [[255, 255, 255]]);
  });
});

// The page shows the point x, y at 350 - x, y - 100, or at 500 - y, 350 - x.
for (const [degrees, sheet, start, from, to, left, box] of [
  [180, [300, 400], [50, 50, 220, 300], [52, 52], [72, 82], [70, 80, 200, 270], [80, 180, 200, 270]],
  [270, [400, 300], [50, 50, 300, 220], [52, 52], [72, 82], [70, 80, 280, 190], [80, 150, 190, 280]],
] as const) {
  it(`a crop is where it is drawn on a page turned ${degrees} degrees`, { timeout: LIMIT }, async () => {
    await onTool(async (page) => {
      await page.give(
        "turned.pdf",
        `const pdf = await Document.create();
const page = await pdf.insertBlankPage({ height: 400, width: 300 });
await page.setBoundary({ height: 400, kind: "Media", width: 300, x: 50, y: 100 });
await page.setBoundary({ height: 300, width: 220, x: 80, y: 150 });
await page.setRotation({ degrees: ${degrees} });`,
      );
      await open(page);
      assert.deepEqual(...(await drawn(page, start)));
      await page.shown();
      await drag(page, sheet, from, to);
      assert.deepEqual(...(await drawn(page, left)));
      await apply(page);
      assert.deepEqual(await boxesOf(page, "turned.pdf"), [box]);
    });
  });
}

it("a crop is drawn on a page whose sides are no whole numbers", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // MediaBox [44.1 132.3 639.38 974.19].
    await page.give(
      "scan.pdf",
      `const pdf = await Document.create();
const page = await pdf.insertBlankPage({ height: 841.89, width: 595.28 });
await page.setBoundary({ height: 841.89, kind: "Media", width: 595.28, x: 44.1, y: 132.3 });`,
    );
    await open(page);
    assert.deepEqual(...(await drawn(page, [0, 0, 595, 842])));
    await drag(page, [595.28, 841.89], [100, 100], [400, 500]);
    assert.deepEqual(...(await drawn(page, [100, 100, 300, 400])));
    await apply(page);
    assert.deepEqual(await boxesOf(page, "scan.pdf"), [[144, 474, 300, 400]]);
  });
});

it("an edit that breaks a signature says so before and after", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("save", "signed.pdf"));
    await open(page);
    const notes =
      '[...document.querySelectorAll("[role=dialog] .signature-note")].map((note) => note.textContent.trim())';
    assert.deepEqual(...(await drawn(page, [0, 0, 612, 792])));
    assert.deepEqual(await page.run(`return ${notes};`), []);
    await drag(page, [612, 792], [100, 100], [400, 500]);
    const expected = ["Breaks the signatures of signed.pdf."];
    assert.deepEqual(await page.settled(notes, expected), expected);
    assert.equal(
      await apply(page),
      "Applied. What is outside a crop is hidden, not removed. The signatures of signed.pdf are broken. Undo brings the original back.",
    );
  });
});

it("a crop keeps the password of a file, unless its pages changed, which is said before and after", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("encryption", "r4-aes-128.pdf"));
    await page.fill("Password", "user");
    await page.press("enter");
    await open(page);
    const told = `[...document.querySelectorAll("[role=dialog] .loses")].map((note) => note.textContent.trim())`;
    const script = `const { cipher } = await pdf.encryption();
const { height, width } = await (await pdf.page({ index: 0 })).boundary();
return [cipher, Math.round(width), Math.round(height)];`;
    assert.deepEqual(...(await drawn(page, [0, 0, 612, 792])));
    await drag(page, [612, 792], [100, 100], [400, 500]);
    assert.deepEqual(...(await drawn(page, [100, 100, 300, 400])));
    assert.deepEqual(await page.run(`return ${told};`), []);
    assert.equal(await apply(page), HIDDEN);
    assert.deepEqual(await page.read("r4-aes-128.pdf", script, "user"), ["Aes128", 300, 400]);
    await page.shortcut("z");
    await page.click("Close");
    await page.click("Discard edit");
    await page.pick("r4-aes-128.pdf", 1);
    await page.click("Duplicate");
    // The copy is selected.
    await open(page, "Crop", 2);
    await drag(page, [612, 792], [100, 100], [400, 500]);
    const loses = ["r4-aes-128.pdf loses its password, as its pages have changed."];
    assert.deepEqual(await page.settled(told, loses), loses);
    assert.equal(
      await apply(page),
      "Applied. What is outside a crop is hidden, not removed. r4-aes-128.pdf lost its password. Undo brings the original back.",
    );
  });
});

it("a crop turns with its page", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    assert.deepEqual(...(await drawn(page, [0, 0, 200, 200])));
    await drag(page, [200, 200], [10, 120], [190, 190]);
    assert.deepEqual(...(await drawn(page, [10, 120, 180, 70])));
    await page.run(`document.querySelector("[role=dialog] [aria-label='Rotate right']").click();`);
    assert.deepEqual(...(await drawn(page, [10, 10, 70, 180])));
    await apply(page);
    assert.deepEqual(await boxesOf(page, "order.pdf"), [[10, 10, 180, 70]]);
  });
});

it("a crop is repeated on pages of other sizes, turns and crops, and the filmstrip shows it", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.give(
      "mixed.pdf",
      `const pdf = await Document.create();
for (const [width, height] of [[612, 792], [612, 792], [612, 792], [300, 300]]) {
  await pdf.insertBlankPage({ height, width });
}
await (await pdf.page({ index: 1 })).setBoundary({ height: 500, width: 400, x: 100, y: 100 });
await (await pdf.page({ index: 2 })).setRotation({ degrees: 90 });`,
    );
    await open(page);
    assert.deepEqual(...(await drawn(page, [0, 0, 612, 792])));
    const before = [0.77, 0.8, 1.29, 1];
    assert.deepEqual(await page.settled(FILM, before), before);
    await drag(page, [612, 792], [36, 36], [576, 756]);
    assert.deepEqual(...(await drawn(page, [36, 36, 540, 720])));
    await page.click("Repeat on pages…");
    await page.click("Repeat");
    const said = "Repeated on 3 pages";
    assert.equal(await page.settled(SAID, said), said);
    await apply(page);
    const after = [0.75, 0.75, 0.75, 0.75];
    assert.deepEqual(await page.settled(FILM, after), after);
    assert.deepEqual(await boxesOf(page, "mixed.pdf"), [
      [36, 36, 540, 720],
      // Measured from the corner of the whole page, not of what showed.
      [36, 36, 540, 720],
      // 792 by 612 as shown: 612 / 720 as large, 459 by 612 at 36, 0; x is down, y across.
      [0, 36, 612, 459],
      // 300 / 720 as large, 225 by 300 at 36, 0.
      [36, 0, 225, 300],
    ]);
  });
});

it("a crop repeated on a much smaller page is 18 points wide at least", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give(
      "sizes.pdf",
      `const pdf = await Document.create();
await pdf.insertBlankPage({ height: 792, width: 612 });
await pdf.insertBlankPage({ height: 100, width: 100 });`,
    );
    await open(page);
    assert.deepEqual(...(await drawn(page, [0, 0, 612, 792])));
    await drag(page, [612, 792], [36, 36], [72, 756]);
    assert.deepEqual(...(await drawn(page, [36, 36, 36, 720])));
    await page.click("Repeat on pages…");
    await page.click("Repeat");
    await apply(page);
    assert.deepEqual(await boxesOf(page, "sizes.pdf"), [
      [36, 36, 36, 720],
      // 100 / 720 as large is 5 by 100.
      [36, 0, 18, 100],
    ]);
  });
});

it("a slip of the pointer leaves the crop, which is never under 18 points a side", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    const sheet: Place = [200, 200];
    assert.deepEqual(...(await drawn(page, [0, 0, 200, 200])));
    await drag(page, sheet, [20, 20], [120, 120]);
    assert.deepEqual(...(await drawn(page, [20, 20, 100, 100])));
    const { x, y } = (await page.run(`const { height, width } = ${BOARD}.getBoundingClientRect();
return { x: 200 / width, y: 200 / height };`)) as Point;
    await drag(page, sheet, [150, 150], [150 + 4 * x, 150 + 3 * y]);
    assert.deepEqual(...(await drawn(page, [20, 20, 100, 100])));
    // Level, then by its last corner, then by key.
    await drag(page, sheet, [40, 150], [160, 150]);
    assert.deepEqual(...(await drawn(page, [40, 150, 120, 18])));
    await drag(page, sheet, [158, 166], [42, 151]);
    assert.deepEqual(...(await drawn(page, [40, 150, 18, 18])));
    await page.pressShifted("left");
    await page.pressShifted("up");
    await page.press("up");
    assert.deepEqual(...(await drawn(page, [40, 149, 18, 18])));
    await apply(page);
    assert.deepEqual(await boxesOf(page, "order.pdf"), [[40, 33, 18, 18]]);
  });
});

it("a crop just drawn takes the arrow keys", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    assert.deepEqual(...(await drawn(page, [0, 0, 200, 200])));
    // As one just changed by a corner.
    await drag(page, [200, 200], [2, 2], [22, 12]);
    await page.press("left");
    assert.deepEqual(...(await drawn(page, [19, 10, 180, 190])));
    await page.press("delete");
    await drag(page, [200, 200], [20, 20], [120, 120]);
    await page.press("right");
    await page.pressShifted("down");
    assert.deepEqual(...(await drawn(page, [21, 20, 100, 101])));
    // Another one in its place too.
    await drag(page, [200, 200], [130, 130], [190, 180]);
    await page.press("left");
    assert.deepEqual(...(await drawn(page, [129, 130, 60, 50])));
  });
});

it("a page zoomed in stays where it is as a crop larger than the window is dragged", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    assert.deepEqual(...(await drawn(page, [0, 0, 200, 200])));
    await drag(page, [200, 200], [2, 2], [7, 7]);
    await drag(page, [200, 200], [198, 198], [183, 193]);
    assert.deepEqual(...(await drawn(page, [5, 5, 180, 190])));
    await page.fill("Zoom", "800");
    await page.press("enter");
    const width = `Math.round(${BOARD}.getBoundingClientRect().width)`;
    // 200 points, 96 pixels to the inch, eight times.
    assert.equal(await page.settled(width, 2133), 2133);
    await page.run(`${BOARD}.focus();`);
    const place = `return (({ x, y }) => [x, y].map(Math.round))(${BOARD}.getBoundingClientRect());`;
    const before = await page.run(place);
    await drag(page, [200, 200], [100, 100], [110, 105]);
    assert.deepEqual(...(await drawn(page, [15, 10, 180, 190])));
    assert.deepEqual(await page.run(place), before);
  });
});

it("a tap on a crop larger than the window leaves the page, which Tab to it moves", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(390, 844);
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    assert.deepEqual(...(await drawn(page, [0, 0, 200, 200])));
    await drag(page, [200, 200], [198, 100], [180, 100]);
    assert.deepEqual(...(await drawn(page, [0, 0, 182, 200])));
    await page.fill("Zoom", "800");
    await page.press("enter");
    const width = `Math.round(${BOARD}.getBoundingClientRect().width)`;
    assert.equal(await page.settled(width, 2133), 2133);
    await page.run(`${BOARD}.focus();`);
    const left = `${BOARD}.getBoundingClientRect().x`;
    const before = Number(await page.run(`return ${left};`));
    const middle = { x: 0.5, y: 0.5 };
    await page.touch(BOARD, [middle, middle]);
    const focused = `document.activeElement === ${CROP}`;
    assert.equal(await page.settled(focused, true), true);
    assert.equal(await page.run(`return ${left};`), before);
    await page.run(`${BOARD}.focus();`);
    await page.press("tab");
    assert.equal(await page.settled(focused, true), true);
    // Its middle is 9 points left of that of the page, at 32 / 3 pixels each.
    assert.equal(await page.settled(`Math.abs(${left} - ${before + 96}) < 1`, true), true);
  });
});

it("a crop is pulled by one side on a turned page, and moves alone by its middle", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // As above: shows the point x, y at y, x.
    await page.choose(corpus("redact", "rotated.pdf"));
    await open(page);
    const sheet: Place = [200, 300];
    assert.deepEqual(...(await drawn(page, [20, 50, 160, 200])));
    await page.shown();
    // Only across, however the mouse goes, by the left one; only down by the last.
    await drag(page, sheet, [22, 130], [52, 170]);
    assert.deepEqual(...(await drawn(page, [50, 50, 130, 200])));
    await drag(page, sheet, [90, 248], [60, 218]);
    assert.deepEqual(...(await drawn(page, [50, 50, 130, 170])));
    await drag(page, sheet, [100, 120], [110, 130]);
    assert.deepEqual(...(await drawn(page, [60, 60, 130, 170])));
    await apply(page);
    assert.deepEqual(await boxesOf(page, "rotated.pdf"), [[60, 60, 170, 130]]);
  });
});

it("a side of a crop is moved by keyboard, which tells its place in the unit shown", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    assert.deepEqual(...(await drawn(page, [0, 0, 200, 200])));
    await page.run(`${CROP}.focus();`);
    await page.press("tab");
    await page.press("right");
    await page.pressShifted("right");
    // Along the side.
    await page.press("down");
    assert.deepEqual(...(await drawn(page, [11, 0, 189, 200])));
    // 11 points are 3.88 mm; 189 are 66.7 and 200 are 70.6.
    const focused = `["role", "aria-label", "aria-orientation", "aria-valuenow", "aria-valuetext"].map((name) =>
  document.activeElement.getAttribute(name))`;
    const side = ["separator", "Left side of crop", "vertical", "6", "3.9 mm from the left"];
    assert.deepEqual(await page.settled(focused, side), side);
    const heard = "document.querySelector('[data-ui-sdk-announcer=assertive]')?.textContent ?? null";
    assert.equal(await page.settled(heard, "Crop resized to 66.7 by 70.6 mm."), "Crop resized to 66.7 by 70.6 mm.");
    const rows = ["Page 1, crop: 67 × 71 mm, hides the rest"];
    assert.deepEqual(await page.settled(ROWS, rows), rows);
    for (const _ of ["top", "right", "bottom"]) {
      await page.press("tab");
    }
    await page.pressShifted("up");
    assert.deepEqual(...(await drawn(page, [11, 0, 189, 190])));
  });
});

it("a finger pulls a side of a crop, and moves a small one by its middle", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(390, 844);
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    assert.deepEqual(...(await drawn(page, [0, 0, 200, 200])));
    await page.touch(BOARD, [
      { x: 198 / 200, y: 0.5 },
      { x: 118 / 200, y: 0.6 },
    ]);
    assert.deepEqual(...(await drawn(page, [0, 0, 120, 200])));
    await drag(page, [200, 200], [150, 150], [170, 170]);
    assert.deepEqual(...(await drawn(page, [150, 150, 20, 20])));
    await page.touch(BOARD, [
      { x: 160 / 200, y: 160 / 200 },
      { x: 110 / 200, y: 60 / 200 },
    ]);
    assert.deepEqual(...(await drawn(page, [100, 50, 20, 20])));
  });
});

it("a crop is made by keyboard, and on a phone", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(390, 844);
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    assert.deepEqual(...(await drawn(page, [0, 0, 200, 200])));
    await page.run(`${CROP}.focus();`);
    await page.pressShifted("left");
    await page.pressShifted("left");
    await page.pressShifted("up");
    await page.press("right");
    assert.deepEqual(...(await drawn(page, [1, 0, 198, 199])));
    await page.press("delete");
    assert.deepEqual(...(await drawn(page, [0, 0, 200, 200])));
    await drag(page, [200, 200], [3, 3], [23, 23]);
    assert.deepEqual(...(await drawn(page, [20, 20, 180, 180])));
    await page.click("Edits, 1");
    assert.equal(await apply(page), HIDDEN);
    assert.deepEqual(await boxesOf(page, "order.pdf"), [[20, 0, 180, 180]]);
  });
});
