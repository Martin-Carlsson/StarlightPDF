// The page editor: looking at pages, and putting images on them. Its boxes have tool-redact.test.mts.
import assert from "node:assert/strict";
import { it } from "node:test";
import { ADD_PHOTOS, corpus, LIMIT, NEVER_IDLE, onTool, type Point, pageOf, photos, type ToolPage } from "./tool.mts";

type Place = readonly [x: number, y: number];

/** Five pages (tests/corpus-generators/split.py), told apart by their shape as displayed. */
const PAGES = corpus("split", "pages.pdf");
const SHAPES = [792 / 612, 590 / 770, 380 / 280, 420 / 595, 650 / 450].map(rounded);
const DIALOG = 'document.querySelector("[role=dialog]")';
const OPEN = `${DIALOG} !== null`;
const FOCUSED = "document.activeElement && nameOf(document.activeElement)";
const BOARD = 'document.querySelector("svg[role=group]")';
const IMAGE = "document.querySelector(\"rect[aria-label='Image 1']\")";
const ZOOM = 'Number.parseInt(document.querySelector(".editor-zoom input").value, 10)';
const SAID = 'document.querySelector(".editor-said").textContent';
const TOASTS = '[...document.querySelectorAll("[data-slot=toast]")].map((toast) => toast.textContent.trim()).join()';
const [RED, GREEN, BLUE, WHITE] = [
  [255, 0, 0],
  [0, 255, 0],
  [0, 0, 255],
  [255, 255, 255],
];
/** The characters of blocks/order.pdf: the first is 5 by 10. */
const ORDER: readonly Place[] = [
  [20, 92],
  [25, 92],
  [40, 146],
  [20, 172],
  [36, 172],
];
/** Of the image that `place` makes, in pixels, and in points at 96 pixels to the inch. */
const [SIDE, PLACED] = [40, 30];

function rounded(ratio: number): number {
  return Math.round(ratio * 10) / 10;
}

/** Page expression: the shape of the page shown, once it is as sharp as it shows. */
const SHAPE = `(() => {
  const image = ${BOARD}?.querySelector("image[data-sharp]");
  const { height, width } = ${BOARD}?.viewBox.baseVal ?? {};
  return image ? Math.round((width / height) * 10) / 10 : null;
})()`;

/** Opens page `number` of the file and waits for its image. */
async function open(page: ToolPage, file: string, number = 1): Promise<void> {
  await page.run(`await until("the page", () => ${pageOf(file, number)});`);
  await page.doubleClick(pageOf(file, number));
  await page.shown(number);
}

/** Presses a key of the editor whose name one of the console has too. */
async function use(page: ToolPage, name: "Hand" | "Redact" | "Redo" | "Rotate right" | "Text" | "Undo"): Promise<void> {
  const key = `document.querySelector("[role=dialog] [aria-label='${name}']:not([aria-disabled=true])")`;
  await page.run(`(await until("${name}", () => ${key})).click();`);
}

/** Chooses a file with the bytes that page script makes for the editor's image. */
async function chooseImage(page: ToolPage, name: string, blob: string): Promise<void> {
  await page.run(`const blob = await (async () => { ${blob} })();
const files = new DataTransfer();
files.items.add(new File([blob], ${JSON.stringify(name)}, { type: blob.type }));
const input = document.querySelector("[role=dialog] input[type=file]");
input.files = files.files;
input.dispatchEvent(new Event("change", { bubbles: true }));`);
}

/** Page script: an image in quarters, red and green over blue and nothing. */
const QUARTERS = `const canvas = new OffscreenCanvas(${SIDE}, ${SIDE});
const context = canvas.getContext("2d");
[["#f00", 0, 0], ["#0f0", ${SIDE / 2}, 0], ["#00f", 0, ${SIDE / 2}]].forEach(([color, x, y]) => {
  context.fillStyle = color;
  context.fillRect(x, y, ${SIDE / 2}, ${SIDE / 2});
});
return await canvas.convertToBlob({ type: "image/png" });`;

/** Puts that image on the page shown, of `size` points, and drags its middle to `to`. */
async function place(page: ToolPage, [width, height]: Place, [x, y]: Place): Promise<void> {
  await chooseImage(page, "quarters.png", QUARTERS);
  await page.run(`await until("the image", () => ${IMAGE});`);
  const start: Point = { x: 0.5, y: 0.5 };
  await page.sweep(BOARD, start, { x: x / width, y: y / height });
}

/** Applies the edits, then closes the editor, which stays open. */
async function apply(page: ToolPage): Promise<void> {
  await page.click("Apply");
  await page.run(`await until("the end", () => ${SAID}.startsWith("Applied."));`);
  await page.click("Close");
  await page.run(`await until("the files", () => !(${OPEN}));`);
}

/** Around an image that `place` put at `x`, `y`: the middle of each quarter, and just off each side. */
function around([x, y]: Place): Place[] {
  const [quarter, off] = [PLACED / 4, PLACED / 2 + 1];
  return [
    [x - quarter, y - quarter],
    [x + quarter, y - quarter],
    [x - quarter, y + quarter],
    [x + quarter, y + quarter],
    [x - off, y - quarter],
    [x + off, y - quarter],
    [x - quarter, y - off],
    [x - quarter, y + off],
  ];
}

const ON_WHITE = [RED, GREEN, BLUE, WHITE, WHITE, WHITE, WHITE, WHITE];

/** The corners of the characters of page 1 of the file, in whole points. */
async function characters(page: ToolPage, name: string): Promise<unknown> {
  return await page.read(
    name,
    `const found = [];
for await (const { x, y } of (await pdf.page({ index: 0 })).blocks({ unit: "Character" })) {
  found.push([Math.round(x), Math.round(y)]);
}
return found;`,
  );
}

it("pages turn by keyboard, sharper than a thumbnail, and the focus goes to the page shown last", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await page.run(`await until("the page", () => ${pageOf("pages.pdf", 1)});`);
    await page.reach("Page 1");
    await page.press("enter");
    assert.equal(await page.settled(SHAPE, SHAPES[0]), SHAPES[0]);
    const long = `(async (image) => {
  const copy = new Image();
  copy.src = image.getAttribute("href");
  await copy.decode();
  return Math.max(copy.naturalWidth, copy.naturalHeight) >= 500;
})(${BOARD}.querySelector("image"))`;
    assert.equal(await page.run(`return await ${long};`), true);
    const turns = [
      ["right", 1],
      ["pageDown", 2],
      ["end", 4],
      ["left", 3],
      ["home", 0],
      ["pageUp", 0],
    ] as const;
    for (const [key, index] of turns) {
      await page.press(key);
      assert.equal(await page.settled(SHAPE, SHAPES[index]), SHAPES[index], key);
    }
    await page.reach("Next page");
    await page.press("enter");
    assert.equal(await page.settled(SHAPE, SHAPES[1]), SHAPES[1]);
    // The filmstrip.
    await page.reach("Page 2");
    await page.press("right");
    assert.equal(await page.settled(SHAPE, SHAPES[2]), SHAPES[2]);
    await page.press("escape");
    assert.equal(await page.settled(OPEN, false), false);
    assert.equal(await page.settled(FOCUSED, "Page 3"), "Page 3");
  });
});

/** A real press in the middle of `element`. */
async function clickOn(page: ToolPage, element: string): Promise<void> {
  const middle = { x: 0.5, y: 0.5 };
  await page.sweep(element, middle, middle);
}

it("page keys go one page, wherever the focus is", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await open(page, "pages.pdf");
    const count = 'document.querySelector(".editor-count").textContent';
    await clickOn(page, 'document.querySelector("[role=dialog] [role=option]:nth-child(2)")');
    assert.equal(await page.settled(count, "Page 2 of 5"), "Page 2 of 5");
    await page.press("pageDown");
    assert.equal(await page.settled(count, "Page 3 of 5"), "Page 3 of 5");
    // The focus goes with it.
    await page.press("right");
    assert.equal(await page.settled(count, "Page 4 of 5"), "Page 4 of 5");
    await page.press("pageUp");
    assert.equal(await page.settled(count, "Page 3 of 5"), "Page 3 of 5");
    await page.shown(3);
    await clickOn(page, BOARD);
    assert.equal(await page.settled(FOCUSED, "Page 3"), "Page 3");
    assert.equal(await page.run(`return document.activeElement === ${BOARD};`), true);
    await page.press("pageDown");
    assert.equal(await page.settled(count, "Page 4 of 5"), "Page 4 of 5");
  });
});

it("a page fills the window, on a phone all of it, and one turned shows whole", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await page.run(`await until("the page", () => ${pageOf("pages.pdf", 1)});`);
    await page.pick("pages.pdf", 1);
    await page.click("Rotate right");
    await page.click("View");
    // Turned, it is upright.
    const upright = rounded(612 / 792);
    assert.equal(await page.settled(SHAPE, upright), upright);
    const covers = `[${DIALOG}.getBoundingClientRect()].map(({ height, width }) => [width / innerWidth, height / innerHeight])[0]`;
    const whole = `[${BOARD}.querySelector("image"), document.querySelector(".editor-stage")]
  .map((element) => element.getBoundingClientRect())
  .reduce((page, stage) => page.width > 100 && Math.abs(page.width / page.height - 612 / 792) < 0.01 &&
    page.left >= stage.left && page.right <= stage.right && page.top >= stage.top && page.bottom <= stage.bottom)`;
    for (const [width, height, least] of [
      [1280, 800, 0.9],
      [390, 844, 1],
    ] as const) {
      await page.resize(width, height);
      assert.equal(await page.settled(whole, true), true);
      const found = (await page.run(`return ${covers};`)) as number[];
      assert.ok(
        found.every((part) => part >= least),
        `${found} at ${width}`,
      );
    }
  });
});

it("a page opens to look at, and to redact, without building the file", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await page.run(`await until("the page", () => ${pageOf("order.pdf", 1)});`);
    await page.pick("order.pdf", 1);
    await page.click("Rotate right");
    // A build saves, and a job says what it does.
    await page.run(`const { prototype } = globalThis.starlightpdf.Document;
const { save } = prototype;
globalThis.saves = 0;
prototype.save = function (...given) {
  globalThis.saves += 1;
  return save.apply(this, given);
};
globalThis.jobs = 0;
new MutationObserver(() => {
  globalThis.jobs += document.querySelectorAll("[role=progressbar]").length;
}).observe(document.body, { childList: true, subtree: true });`);
    await page.click("View");
    await page.shown();
    await use(page, "Redact");
    // Its marks are read.
    await page.run(
      'await until("the list", () => document.querySelector("[role=dialog] .empty")?.textContent === "None yet.");',
    );
    assert.deepEqual(await page.run("return [globalThis.saves, globalThis.jobs];"), [0, 0]);
  });
});

it("a page zooms, sharper once that rests, and a box drawn on it is where it was drawn", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page, "order.pdf");
    const width = `Math.round(${BOARD}.getBoundingClientRect().width)`;
    const sharp = `(${BOARD}.querySelector("image").getAttribute("href"))`;
    const [before, image, zoom] = (await page.run(`return [${width}, ${sharp}, ${ZOOM}];`)) as [number, string, number];
    await page.click("Zoom in");
    await page.click("Zoom in");
    const grown = Math.round(before * 1.25 * 1.25);
    const near = `Math.abs(${width} - ${grown}) < 2`;
    assert.equal(await page.settled(near, true), true);
    assert.equal(await page.settled(`Math.abs(${ZOOM} - ${zoom * 1.25 * 1.25}) < 2`, true), true);
    assert.equal(await page.settled(`${sharp} !== ${JSON.stringify(image)}`, true), true);
    // The wheel with Control zooms the page about the pointer, not the browser.
    const point = { x: 0.35, y: 0.45 };
    const under = `[${BOARD}.getBoundingClientRect()].map(({ height, left, top, width }) =>
  [left + ${point.x} * width, top + ${point.y} * height].map(Math.round))[0]`;
    const at = (await page.run(`return ${under};`)) as [number, number];
    await page.wheel(BOARD, -40, { x: at[0], y: at[1] }, "control");
    assert.equal(await page.settled(`${width} > ${grown} * 1.2`, true), true);
    const after = (await page.run(`return [...${under}, visualViewport.scale, devicePixelRatio];`)) as number[];
    assert.ok(Math.abs((after[0] ?? 0) - at[0]) <= 1 && Math.abs((after[1] ?? 0) - at[1]) <= 1, `${at} ${after}`);
    assert.deepEqual(after.slice(2), [1, 1]);
    // Panned by a drag, then by the wheel, over the first character.
    await page.sweep(BOARD, { x: 0.3, y: 0.45 }, { x: 0.5, y: 0.5 });
    await page.wheel(BOARD, 40);
    await use(page, "Redact");
    await page.sweep(BOARD, { x: 15 / 200, y: 88 / 200 }, { x: 23 / 200, y: 104 / 200 });
    await apply(page);
    assert.deepEqual(await characters(page, "order.pdf"), ORDER.slice(1));
  });
});

it("a page keeps to what it is fitted to, and to the zoom chosen", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await open(page, "pages.pdf");
    const room = `[${BOARD}, document.querySelector(".editor-stage")].map((one) => one.getBoundingClientRect().width)
  .reduce((page, stage) => Math.round(stage - page))`;
    await page.click("Fit width");
    for (const width of [1100, 1300]) {
      await page.resize(width);
      assert.equal(await page.settled(room, 24), 24);
    }
    await page.press("right");
    assert.equal(await page.settled(SHAPE, SHAPES[1]), SHAPES[1]);
    assert.equal(await page.settled(room, 24), 24);
    await page.click("Zoom out");
    const zoom = await page.run(`return ${ZOOM};`);
    await page.press("pageDown");
    assert.equal(await page.settled(SHAPE, SHAPES[2]), SHAPES[2]);
    assert.equal(await page.run(`return ${ZOOM};`), zoom);
  });
});

it("fingers draw a box, and two of them zoom the page instead", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(390, 844);
    await page.choose(corpus("blocks", "order.pdf"));
    await page.run(`await until("the page", () => ${pageOf("order.pdf", 1)});
(await named("button", "More")).click();`);
    await page.click("Redact");
    await page.shown();
    const boxes = 'document.querySelectorAll("rect[role=button]").length';
    const left = { from: { x: 0.45, y: 0.5 }, to: { x: 0.35, y: 0.5 } };
    const right = { from: { x: 0.55, y: 0.5 }, to: { x: 0.65, y: 0.5 } };
    const width = `Math.round(${BOARD}.getBoundingClientRect().width)`;
    const before = (await page.run(`return ${width};`)) as number;
    await page.touch(BOARD, [left.from, left.to], [right.from, right.to]);
    assert.equal(await page.settled(`Math.abs(${width} / ${before} - 3) < 0.4`, true), true);
    assert.deepEqual(await page.run(`return [${boxes}, visualViewport.scale];`), [0, 1]);
    await page.click("Fit page");
    await page.shown();
    await page.touch(BOARD, [
      { x: 15 / 200, y: 88 / 200 },
      { x: 23 / 200, y: 104 / 200 },
    ]);
    assert.equal(await page.settled(boxes, 1), 1);
    await page.click("Edits, 1");
    await apply(page);
    assert.deepEqual(await characters(page, "order.pdf"), ORDER.slice(1));
  });
});

it("an image goes where it is dragged on a turned page with a crop box, see-through where it is", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    // CropBox [50 20 250 180] turned 90 degrees, so 160 by 200, with text from 80, 50 on.
    await page.choose(corpus("redact", "rotated.pdf"));
    await open(page, "rotated.pdf");
    await place(page, [160, 200], [35, 40]);
    await apply(page);
    assert.deepEqual(await page.colours("rotated.pdf", around([35, 40])), ON_WHITE);
  });
});

it("an image goes where it is dragged on a page with a UserUnit", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // 50 by 50 units of 2 points, the left half red: seen through the clear quarter.
    await page.choose(corpus("render", "output-user-unit.pdf"));
    await open(page, "output-user-unit.pdf");
    await place(page, [100, 100], [25, 70]);
    await apply(page);
    const onRed = [RED, GREEN, BLUE, RED, RED, RED, RED, RED];
    assert.deepEqual(await page.colours("output-user-unit.pdf", around([25, 70])), onRed);
  });
});

it("an image and a box on a page turned on the desk are one step, the box over the image", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await page.run(`await until("the page", () => ${pageOf("order.pdf", 1)});`);
    await page.pick("order.pdf", 1);
    await page.click("Rotate right");
    await open(page, "order.pdf");
    await place(page, [200, 200], [150, 150]);
    await use(page, "Redact");
    await page.shown();
    // Over its right half and beside it.
    await page.sweep(BOARD, { x: 0.95, y: 0.95 }, { x: 0.755, y: 0.705 });
    const order = '[...document.querySelectorAll("[role=dialog] [data-slot=board-box]")].map(nameOf)';
    assert.deepEqual(await page.settled(order, ["Image 1", "Box 1"]), ["Image 1", "Box 1"]);
    await apply(page);
    assert.deepEqual(...(await page.display("order.pdf", "order.pdf edited")));
    const black = [0, 0, 0];
    const places: Place[] = [...around([150, 150]), [180, 180]];
    assert.deepEqual(await page.colours("order.pdf", places), [
      RED,
      black,
      BLUE,
      black,
      WHITE,
      black,
      WHITE,
      WHITE,
      black,
    ]);
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(["order.pdf", "Page 1, turned 90°"])));
    assert.deepEqual(await page.colours("order.pdf", [[142, 142]]), [WHITE]);
  });
});

it("an image is moved, resized in proportion and removed by keyboard, and by its corners", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page, "order.pdf");
    // 80 by 40 pixels: 60 by 30 points.
    const wide = `const canvas = new OffscreenCanvas(80, 40);
canvas.getContext("2d").fillRect(0, 0, 80, 40);
return await canvas.convertToBlob({ type: "image/jpeg" });`;
    await chooseImage(page, "wide.jpg", wide);
    assert.equal(await page.settled(FOCUSED, "Image 1"), "Image 1");
    const box = `["x", "y", "width", "height"].map((side) => Math.round(Number(${IMAGE}.getAttribute(side))))`;
    assert.deepEqual(await page.settled(box, [70, 85, 60, 30]), [70, 85, 60, 30]);
    for (let press = 0; press < 10; press += 1) {
      await page.press("left");
      await page.pressShifted("right");
    }
    assert.deepEqual(await page.settled(box, [60, 85, 70, 35]), [60, 85, 70, 35]);
    // From its corner at 130, 120 to the page's: it stops where it no longer fits, in proportion.
    await page.sweep(BOARD, { x: 129 / 200, y: 119 / 200 }, { x: 1, y: 1 });
    assert.deepEqual(await page.settled(box, [60, 85, 140, 70]), [60, 85, 140, 70]);
    await page.press("delete");
    assert.equal(await page.settled(IMAGE, null), null);
    assert.equal(await page.settled(FOCUSED, "Page 1"), "Page 1");
    await page.press("escape");
    assert.equal(await page.settled(OPEN, false), false);
  });
});

/** Of a point on a page of 792 by 612. */
function onPage(x: number, y: number): Point {
  return { x: x / 792, y: y / 612 };
}

it("a very small image is moved by its middle and resized by its corners", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await open(page, "pages.pdf");
    const small = `const canvas = new OffscreenCanvas(12, 8);
canvas.getContext("2d").fillRect(0, 0, 12, 8);
return await canvas.convertToBlob({ type: "image/png" });`;
    await chooseImage(page, "small.png", small);
    assert.equal(await page.settled(FOCUSED, "Image 1"), "Image 1");
    // 9 by 6 points on a page of 792 by 612; a handle is 12 pixels.
    const box = `["x", "y", "width", "height"].map((side) => Number(${IMAGE}.getAttribute(side)))`;
    const [x = 0, y = 0, width, height] = (await page.run(`return ${box};`)) as number[];
    assert.deepEqual([width, height], [9, 6]);
    const point = (await page.run(`return 792 / ${BOARD}.getBoundingClientRect().width;`)) as number;
    await page.sweep(BOARD, onPage(x + 4.5, y + 3), onPage(x + 104.5, y + 53));
    const whole = `${box}.map(Math.round)`;
    const moved = [x + 100, y + 50, 9, 6].map(Math.round);
    assert.deepEqual(await page.settled(whole, moved), moved);
    // By the middle of the handle at its lower right corner, six times as wide.
    const corner = onPage(x + 109 + 5 * point, y + 56 + 5 * point);
    await page.sweep(BOARD, corner, { x: corner.x + 45 / 792, y: corner.y + 30 / 612 });
    const sized = [x + 100, y + 50, 54, 36].map(Math.round);
    assert.deepEqual(await page.settled(whole, sized), sized);
  });
});

it("a box little larger than its handles is moved by its middle", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await open(page, "pages.pdf");
    await use(page, "Redact");
    // 42 pixels on each side; a handle takes up to 24.
    const side = (await page.run(`return (42 * 792) / ${BOARD}.getBoundingClientRect().width;`)) as number;
    await page.sweep(BOARD, onPage(300, 300), onPage(300 + side, 300 + side));
    const box = `[...document.querySelectorAll("rect[data-kind=box]")].map((one) =>
  ["x", "y", "width"].map((name) => Math.round(Number(one.getAttribute(name)))))`;
    const drawn = [[300, 300, Math.round(side)]];
    assert.deepEqual(await page.settled(box, drawn), drawn);
    const middle = 300 + side / 2;
    await page.sweep(BOARD, onPage(middle, middle), onPage(middle + 100, middle + 50));
    const moved = [[400, 350, Math.round(side)]];
    assert.deepEqual(await page.settled(box, moved), moved);
  });
});

it("an image added while a page with a crop box is cropped goes in the middle of it", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // 590 by 760 points of 612 by 792, from 10, 12.
    await page.choose(corpus("blocks", "ab-crop.pdf"));
    await open(page, "ab-crop.pdf");
    await page.click("Crop");
    assert.equal(await page.settled(`${BOARD}.viewBox.baseVal.width`, 612), 612);
    await chooseImage(page, "quarters.png", QUARTERS);
    const at = `["x", "y", "width"].map((side) => Number(${IMAGE}?.getAttribute(side)))`;
    // Around 306, 396 there, less 10, 12.
    const middle = [281, 369, PLACED];
    assert.deepEqual(await page.settled(at, middle), middle);
  });
});

it("an image that is moved is not said to be resized", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await open(page, "pages.pdf");
    // Half as wide as the page of 792 points, so 277.2 high.
    await chooseImage(
      page,
      "wide.png",
      `const canvas = new OffscreenCanvas(1000, 700);
canvas.getContext("2d").fillRect(0, 0, 1000, 700);
return await canvas.convertToBlob();`,
    );
    await page.run(`await until("the image", () => ${IMAGE});`);
    await page.sweep(BOARD, { x: 0.5, y: 0.5 }, { x: 0.6, y: 0.6 });
    await page.run(`await until("the move", () => Number(${IMAGE}.getAttribute("x")) > 250);`);
    await use(page, "Undo");
    assert.equal(
      await page.run(`await until("Undo", () => ${SAID}.startsWith("Undone"));
return ${SAID};`),
      "Undone: image moved",
    );
  });
});

it("what is said does not cover the page", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page, "order.pdf");
    for (const [width, height] of [
      [1280, 720],
      [390, 844],
      [844, 390],
    ] as const) {
      await page.resize(width, height);
      await use(page, "Rotate right");
      await use(page, "Undo");
      const said = "Undone: page rotated";
      assert.equal(await page.settled(SAID, said), said);
      await page.shown();
      const under = `document.querySelector(".editor-said").getBoundingClientRect().top >= ${BOARD}.getBoundingClientRect().bottom`;
      assert.equal(await page.run(`return ${under};`), true, `${width}`);
    }
  });
});

it("what is not a JPEG or PNG is refused, whatever its name", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page, "order.pdf");
    await chooseImage(page, "photo.gif", 'return new Blob(["GIF89a"], { type: "image/gif" });');
    assert.equal(await page.settled(`${TOASTS}.includes("Not a JPEG or PNG: photo.gif")`, true), true);
    await chooseImage(page, "photo.png", 'return new Blob(["GIF89a"], { type: "image/png" });');
    assert.equal(await page.settled(`${TOASTS}.includes("Cannot add photo.png")`, true), true);
    assert.equal(await page.run(`return ${IMAGE};`), null);
  });
});

it("an image that cannot be read is named with its file and page, and nothing changes", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page, "order.pdf");
    await place(page, [200, 200], [150, 50]);
    await page.run(`const { prototype } = globalThis.starlightpdf.Page;
prototype.drawImage = async () => { throw new Error("no ink"); };`);
    await page.click("Apply");
    const named = `${TOASTS}.includes("order.pdf, page 1, quarters.png: no ink")`;
    assert.equal(await page.settled(named, true), true);
    assert.equal(await page.settled(`${IMAGE} !== null`, true), true);
    await page.click("Close");
    await page.click("Discard edit");
    assert.equal(await page.settled(OPEN, false), false);
    await page.click("Undo");
    assert.deepEqual(...(await page.desk()));
  });
});

it("tools to come can be reached and say so", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page, "order.pdf");
    await page.reach("Hand");
    await page.reach("Sign digitally", "down");
    const told = `[document.activeElement.getAttribute("aria-disabled"),
  [...document.querySelectorAll("[role=tooltip]")].filter((tip) => tip.checkVisibility()).map((tip) => tip.textContent.trim())]`;
    const expected = ["true", ["Not implemented yet"]];
    assert.deepEqual(await page.settled(told, expected), expected);
  });
});

it("pages turn and go with what is on them, and Undo is the same in the editor and out of it", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("insert", "target.pdf"));
    const both = ["target.pdf", "Page 1", "Page 2"];
    const turned = ["target.pdf", "Page 1", "Page 2, turned 90°"];
    assert.deepEqual(...(await page.desk(both)));
    await page.pick("target.pdf", 1);
    await page.doubleClick(pageOf("target.pdf", 2));
    await page.shown(2);
    await chooseImage(page, "quarters.png", QUARTERS);
    const images = "document.querySelectorAll(\"[aria-label^='Remove image']\").length";
    assert.equal(await page.settled(images, 1), 1);
    await use(page, "Rotate right");
    await page.click("Delete page");
    await page.shown(1);
    assert.equal(await page.settled(images, 0), 0);
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1"])));
    // The page and its image, then the turn, then the image.
    await page.shortcut("z");
    await page.shown(2);
    assert.equal(await page.settled(images, 1), 1);
    assert.deepEqual(...(await page.desk(turned)));
    await use(page, "Undo");
    assert.deepEqual(...(await page.desk(both)));
    await use(page, "Undo");
    assert.equal(await page.settled(images, 0), 0);
    await use(page, "Redo");
    await use(page, "Redo");
    assert.deepEqual(...(await page.desk(turned)));
    assert.equal(await page.run(`return ${images};`), 1);
    await page.click("Close");
    await page.click("Discard edit");
    assert.equal(await page.settled(OPEN, false), false);
    // Only the turn is a step of the files.
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(both)));
    await page.click("Undo");
    assert.deepEqual(...(await page.desk()));
  });
});

it("deleting the last page of a file closes the editor and says so", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"), corpus("insert", "target.pdf"));
    const other = ["target.pdf", "Page 1", "Page 2"];
    assert.deepEqual(...(await page.desk(["order.pdf", "Page 1"], other)));
    await open(page, "order.pdf");
    await page.click("Delete page");
    assert.equal(await page.settled(OPEN, false), false);
    assert.deepEqual(...(await page.desk(other)));
    const told = '[...document.querySelectorAll(".display-text > span")].at(-1).textContent';
    const expected = "order.pdf removed. Undo brings it back";
    assert.equal(await page.settled(told, expected), expected);
    assert.equal(await page.settled(`document.activeElement.matches("main *")`, true), true);
    // With an edit elsewhere it asks, and keeps the page if that is to stay.
    await page.click("Undo");
    await open(page, "order.pdf");
    await page.reach("File");
    await page.press("enter");
    await page.click("target.pdf", "option");
    await page.shown();
    await place(page, [200, 200], [100, 100]);
    await page.reach("File");
    await page.press("enter");
    await page.click("order.pdf", "option");
    assert.equal(await page.settled(IMAGE, null), null);
    await page.click("Delete page");
    await page.click("Keep editing");
    assert.deepEqual(...(await page.desk(["order.pdf", "Page 1"], other)));
    assert.equal(await page.settled(OPEN, true), true);
  });
});

it("an image turns with its page, and is written as it shows", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // CropBox [50 20 250 180] turned 90 degrees, so 160 by 200, with text from 80, 50 on.
    await page.choose(corpus("redact", "rotated.pdf"));
    await open(page, "rotated.pdf");
    await place(page, [160, 200], [35, 40]);
    await use(page, "Rotate right");
    // The point x, y is now at 200 - y, x.
    const box = `["x", "y"].map((side) => Math.round(Number(${IMAGE}.getAttribute(side))))`;
    assert.deepEqual(await page.settled(box, [145, 20]), [145, 20]);
    await apply(page);
    // Its quarters went round clockwise.
    const turned = [BLUE, RED, WHITE, GREEN, WHITE, WHITE, WHITE, WHITE];
    assert.deepEqual(await page.colours("rotated.pdf", around([160, 35])), turned);
  });
});

it("an image dropped on the page or pasted goes on it, not to the files", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page, "order.pdf");
    await page.drop([corpus("images", "c2-b8.png")], BOARD);
    assert.equal(await page.settled(FOCUSED, "Image 1"), "Image 1");
    // Around the pointer.
    const middle = `[${IMAGE}.getBBox()].map(({ height, width, x, y }) => [x + width / 2, y + height / 2].map(Math.round))[0]`;
    const [x = 0, y = 0] = (await page.run(`return ${middle};`)) as number[];
    assert.ok(Math.abs(x - 100) <= 1 && Math.abs(y - 100) <= 1, `${x}, ${y}`);
    await page.run(`const clipboardData = new DataTransfer();
const blob = await (async () => { ${QUARTERS} })();
clipboardData.items.add(new File([blob], "image.png", { type: blob.type }));
document.activeElement.dispatchEvent(new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData }));`);
    assert.equal(await page.settled(FOCUSED, "Image 2"), "Image 2");
    await page.press("escape");
    await page.press("escape");
    await page.click("Discard edits");
    // Files open in turn: had one of the images, it would be before this.
    await page.choose(PAGES);
    const five = Array.from({ length: 5 }, (_, index) => `Page ${index + 1}`);
    assert.deepEqual(...(await page.desk(["order.pdf", "Page 1"], ["pages.pdf", ...five])));
  });
});

it("the same image twice does not hide itself, and a copy is one step", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page, "order.pdf");
    const places = `new Set([...document.querySelectorAll("rect[data-kind=image]")].map((image) =>
  ["x", "y"].map((side) => image.getAttribute(side)).join())).size`;
    for (const count of [1, 2, 3]) {
      await chooseImage(page, "quarters.png", QUARTERS);
      assert.equal(await page.settled(places, count), count);
    }
    await page.shortcut("d");
    assert.equal(await page.settled(places, 4), 4);
    await page.shortcut("z");
    assert.equal(await page.settled(places, 3), 3);
  });
});

it("the zoom can be typed, and its keys say when it ends", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page, "order.pdf");
    // At 100%, 200 points are 200 / 72 inches of 96 pixels.
    const width = `Math.round(${BOARD}.getBoundingClientRect().width)`;
    await page.fill("Zoom", "150");
    await page.press("enter");
    assert.equal(await page.settled(width, 400), 400);
    await page.doubleClick('document.querySelector(".editor-zoom input")');
    assert.equal(await page.settled(width, 267), 267);
    for (const [typed, name] of [
      ["9999", "Zoom in"],
      ["1", "Zoom out"],
    ] as const) {
      await page.fill("Zoom", typed);
      await page.press("enter");
      const off = `document.querySelector("[role=dialog] [aria-label='${name}']").getAttribute("aria-disabled")`;
      assert.equal(await page.settled(off, "true"), "true");
    }
  });
});

it("an image at the edge is not repeated on its own page, and is in the file once", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // A4: 75 points from its right side is 520.276, which a drop rounds to more.
    const sheets = `const pdf = await Document.create();
for (let index = 0; index < 5; index += 1) {
  await pdf.insertBlankPage({ height: 841.89, index, width: 595.276 });
}`;
    await page.give("sheets.pdf", sheets);
    await open(page, "sheets.pdf");
    // Noise, which nothing makes smaller, 75 points wide.
    const noise = `const canvas = new OffscreenCanvas(100, 100);
const context = canvas.getContext("2d");
const image = context.createImageData(100, 100);
let state = 1;
for (let at = 0; at < image.data.length; at += 1) {
  state = (state * 48271) % 2147483647;
  image.data[at] = at % 4 === 3 ? 255 : state % 256;
}
context.putImageData(image, 0, 0);
return await canvas.convertToBlob({ type: "image/png" });`;
    await chooseImage(page, "noise.png", noise);
    await page.run(`await until("the image", () => ${IMAGE});`);
    await page.sweep(BOARD, { x: 0.5, y: 0.5 }, { x: 0.99, y: 0.99 });
    await page.click("Repeat on pages…");
    await page.click("Repeat");
    assert.equal(await page.settled(SAID, "Repeated on 4 pages"), "Repeated on 4 pages");
    const each = `[...document.querySelectorAll("[role=dialog] li .edit-row")].map((row) => row.firstElementChild.textContent)`;
    const five = Array.from({ length: 5 }, (_, index) => `Page ${index + 1}, image 1`);
    assert.deepEqual(await page.settled(each, five), five);
    await apply(page);
    // Its pixels are 3 bytes each.
    const pixels = 100 * 100 * 3;
    const { length } = await page.download("Download sheets.pdf");
    assert.ok(length > pixels && length < 2 * pixels, `${length} bytes`);
  });
});

it("a page that failed shows once it can be made", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(`const { prototype } = globalThis.starlightpdf.Page;
const { render } = prototype;
globalThis.failing = true;
prototype.render = function (...given) {
  if (globalThis.failing) {
    throw new Error("out of memory");
  }
  return render.apply(this, given);
};`);
    await page.choose(PAGES);
    await page.run(`await until("the page", () => ${pageOf("pages.pdf", 1)});`);
    await page.doubleClick(pageOf("pages.pdf", 1));
    const why = `${DIALOG}?.textContent.includes("Cannot show the page")`;
    assert.equal(await page.settled(why, true), true);
    await page.run("globalThis.failing = false;");
    await page.press("right");
    await page.shown(2);
    await page.press("left");
    await page.shown(1);
    assert.deepEqual(await page.settled(`[${why}, ${BOARD}.checkVisibility()]`, [false, true]), [false, true]);
  });
});

it("a page zoomed in past its sharpest image says so", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await open(page, "pages.pdf");
    const said = `${DIALOG}.textContent.includes("The preview gets no sharper than this")`;
    // 792 points are 5280 pixels at 500%, and 8448 at 800%; the largest image has 6700.
    for (const [zoom, blurred] of [
      ["500", false],
      ["800", true],
      ["100", false],
    ] as const) {
      await page.fill("Zoom", zoom);
      await page.press("enter");
      assert.equal(await page.settled(ZOOM, Number(zoom)), Number(zoom));
      assert.equal(await page.settled(said, blurred), blurred, zoom);
    }
  });
});

it("Redo of a deleted page stays in its file", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"), PAGES);
    await open(page, "pages.pdf", 3);
    await page.click("Delete page");
    const at = `document.querySelector(".editor-count").textContent + document.querySelector("[role=dialog] h2").textContent`;
    const [four, five] = ["Page 3 of 4pages.pdf", "Page 3 of 5pages.pdf"];
    assert.equal(await page.settled(at, four), four);
    await use(page, "Undo");
    assert.equal(await page.settled(at, five), five);
    await use(page, "Redo");
    assert.equal(await page.settled(at, four), four);
  });
});

it("a page that cannot be made sharper stays, and can be zoomed out again", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page, "order.pdf");
    await page.run(`const { prototype } = globalThis.starlightpdf.Page;
const { render } = prototype;
globalThis.failed = 0;
prototype.render = function (sink, job, options) {
  if (options.fit >= 1700) {
    globalThis.failed += 1;
    throw new Error("out of memory");
  }
  return render.call(this, sink, job, options);
};`);
    for (let press = 0; press < 6; press += 1) {
      await page.click("Zoom in");
    }
    await page.run('await until("a failure", () => globalThis.failed > 0);');
    const shows = `[${BOARD}.checkVisibility(), ${BOARD}.querySelector("image") !== null, ${ZOOM} > 100]`;
    await page.run("await new Promise((done) => setTimeout(done, 300));");
    assert.deepEqual(await page.settled(shows, [true, true, true]), [true, true, true]);
  });
});

for (const [width, height, least] of [
  [390, 844, 0.4],
  [844, 390, 0.6],
] as const) {
  it(`the page gets the room there is on a phone, ${width} by ${height}, and no toast covers a key`, {
    timeout: LIMIT,
  }, async () => {
    await onTool(async (page) => {
      await page.resize(width, height);
      await page.choose(PAGES);
      await open(page, "pages.pdf");
      const share = `document.querySelector(".editor-stage").getBoundingClientRect().height / innerHeight`;
      const found = (await page.run(`return ${share};`)) as number;
      assert.ok(found >= least, `${found}`);
      await chooseImage(page, "photo.gif", 'return new Blob(["GIF89a"], { type: "image/gif" });');
      await page.run('await until("a toast", () => document.querySelector("[data-slot=toast]"));');
      // Off the keys, whose tooltips cover others.
      await page.hover(BOARD);
      // It slides in.
      await page.run("await new Promise((done) => setTimeout(done, 500));");
      const keys = '[...document.querySelectorAll("[role=dialog] :is(.key, .editor-zoom input, [aria-label=Close])")]';
      const covered = `${keys}.filter((key) => {
  const { height, left, top, width } = key.getBoundingClientRect();
  const later = key.closest("[aria-label=Later]") !== null;
  return !(later || key.contains(document.elementFromPoint(left + width / 2, top + height / 2)));
}).map(nameOf)`;
      assert.deepEqual(await page.run(`return ${covered};`), []);
      const lapped = `${keys}.map((key) => [nameOf(key), key.getBoundingClientRect()]).flatMap(([name, one], index, all) =>
  all.slice(index + 1).filter(([, other]) => one.left < other.right - 1 && other.left < one.right - 1 &&
    one.top < other.bottom - 1 && other.top < one.bottom - 1).map(([other]) => [name, other].join(" over ")))`;
      assert.deepEqual(await page.run(`return ${lapped};`), []);
      const spills = `[document.querySelector(".editor-tools")].map((tools) => tools.scrollWidth - tools.clientWidth)[0]`;
      assert.equal(await page.run(`return ${spills};`), 0);
    });
  });
}

it("closing asks before it loses an image", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page, "order.pdf");
    await place(page, [200, 200], [150, 50]);
    // The first lets go of the image.
    await page.press("escape");
    await page.press("escape");
    await page.click("Keep editing");
    assert.equal(await page.settled(`${IMAGE} !== null`, true), true);
    await page.press("escape");
    await page.click("Discard edit");
    assert.equal(await page.settled(OPEN, false), false);
  });
});

/** Page script: a newer version of the site waits, as its service worker tells. */
const NEWER = `const waiting = new EventTarget();
waiting.postMessage = (_, ports) => {
  if (ports) {
    ports[0].postMessage({ kept: true, version: String(Number.MAX_SAFE_INTEGER) });
  } else {
    waiting.dispatchEvent(new Event("statechange"));
  }
};
const registration = Object.assign(new EventTarget(), { active: null, installing: null, waiting });
Object.defineProperty(navigator.serviceWorker, "ready", { value: Promise.resolve(registration) });`;

it("Reload for a new version asks before it loses an edit, which stays if the user does", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.visit("/", NEWER);
    await page.choose(corpus("blocks", "order.pdf"));
    await page.run(
      'await until("the files to be remembered", () => dispatchEvent(new Event("beforeunload", { cancelable: true })));',
    );
    await page.run('await until("the key", () => document.querySelector(".display-reload"));');
    await page.click("Redact");
    await page.shown(1);
    await use(page, "Text");
    await page.click("Add text");
    await page.fill("Text", "Not lost");
    const reload = `globalThis.asked = [];
document.querySelector(".display-reload").click();`;
    // After the page's own.
    await page.run('addEventListener("beforeunload", (event) => globalThis.asked.push(event.defaultPrevented));');
    page.leaves = false;
    await page.run(reload);
    assert.deepEqual(await page.settled("globalThis.asked", [true]), [true]);
    const rows =
      '[...document.querySelectorAll("[role=dialog] .edit-row")].map((row) => row.textContent.includes("Not lost"))';
    assert.deepEqual(await page.settled(rows, [true]), [true]);
    await page.click("Remove text 1 on page 1");
    assert.deepEqual(await page.settled(rows, []), []);
    await page.run(`globalThis.old = true;\n${reload}`);
    await page.run('await until("the new version", () => !globalThis.old);');
    assert.deepEqual(...(await page.desk(["order.pdf", "Page 1"])));
  });
});

/** The first page on the desk, its thumbnail, and its image in the editor. */
const FIRST = 'document.querySelector("[role=option]")';
const THUMBNAIL = `${FIRST}?.querySelector("img")`;
const SHARP = `${BOARD}?.querySelector("image[data-sharp]")`;

/** Of the image that page expression `found` gives: its size in pixels, its size as shown, and its colours at `places`. */
async function look(page: ToolPage, found: string, places: readonly Place[] = []) {
  return (await page.run(`const image = await until("the image", () => ${found});
const copy = new Image();
copy.src = image.getAttribute("href") ?? image.src;
await copy.decode();
const context = new OffscreenCanvas(1, 1).getContext("2d", { willReadFrequently: true });
const { height, width } = image.getBoundingClientRect();
return {
  colours: ${JSON.stringify(places)}.map(([x, y]) => {
    context.drawImage(copy, -x, -y);
    return [...context.getImageData(0, 0, 1, 1).data.subarray(0, 3)];
  }),
  shown: [width, height],
  size: [copy.naturalWidth, copy.naturalHeight],
};`)) as { readonly colours: number[][]; readonly shown: Place; readonly size: Place };
}

it("a large image shows sharp in the page editor on a page that is never idle", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(photos(1));
    await page.run(NEVER_IDLE);
    await page.run(ADD_PHOTOS);
    await page.run(`await until("the page", () => ${FIRST});`);
    await page.doubleClick(FIRST);
    await page.shown();
    const { shown, size } = await look(page, SHARP);
    assert.ok(size[0] >= shown[0] && size[1] >= shown[1], `${size} pixels shown as ${shown}`);
  });
});

it("showing a large image draws nothing that large on the page's own thread", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(photos(1));
    await page.run(`globalThis.drawn = [];
for (const { prototype } of [CanvasRenderingContext2D, OffscreenCanvasRenderingContext2D]) {
  const { drawImage } = prototype;
  prototype.drawImage = function (...given) {
    globalThis.drawn.push(this.canvas.width);
    return drawImage.apply(this, given);
  };
}`);
    await page.run(ADD_PHOTOS);
    await page.run(`await until("the page", () => ${FIRST});`);
    await page.doubleClick(FIRST);
    await page.shown();
    const href = `${SHARP}.getAttribute("href")`;
    const before = await page.run(`return ${href};`);
    // Its 4000 points are 4000 pixels at 75%.
    await page.fill("Zoom", "75");
    await page.press("enter");
    assert.equal(await page.settled(`${href} !== ${JSON.stringify(before)}`, true), true);
    await page.shown();
    const { shown, size } = await look(page, SHARP);
    assert.deepEqual(
      [shown.map(Math.round), size],
      [
        [4000, 3000],
        [4000, 3000],
      ],
    );
    assert.deepEqual(await page.run("return globalThis.drawn.filter((width) => width >= 4000);"), []);
  });
});

it("a turned image shows upright as a thumbnail and in the page editor", { timeout: LIMIT }, async () => {
  // The corners of its 6 by 4 pixels as stored (tests/corpus-generators/jpeg.py), decoded by macOS's sips.
  const corners = [
    { column: 0, colour: [2, 95, 164], row: 0 },
    { column: 5, colour: [143, 46, 55], row: 0 },
    { column: 0, colour: [85, 163, 183], row: 3 },
    { column: 5, colour: [133, 45, 119], row: 3 },
  ];
  // Orientation 6: row 0 is at the right, column 0 at the top (CIPA DC-008-2019, 4.6.4 A, tag 274).
  const places = corners.map(({ column, row }): Place => [3 - row, column]);
  await onTool(async (page) => {
    await page.choose(corpus("images", "orientation-6.jpg"));
    async function upright(found: string): Promise<void> {
      const { colours, shown, size } = await look(page, found, places);
      assert.deepEqual(size, [4, 6]);
      assert.ok(Math.abs(shown[0] / shown[1] - 4 / 6) < 0.01, `shown as ${shown}`);
      for (const [index, { colour }] of corners.entries()) {
        // Decoders differ a little.
        const off = colour.map((value, at) => Math.abs(value - (colours[index]?.[at] ?? Number.NaN)));
        assert.ok(Math.max(...off) <= 16, `${colours[index]} at ${places[index]}, not ${colour}`);
      }
    }
    await upright(THUMBNAIL);
    await page.doubleClick(FIRST);
    await page.shown();
    await upright(SHARP);
  });
});
