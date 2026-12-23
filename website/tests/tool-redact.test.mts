import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { it } from "node:test";
import { corpus, LIMIT, onTool, type Point, type ToolPage } from "./tool.mts";

type Place = readonly [x: number, y: number];

/** What screen readers were last told. */
const ANNOUNCED = "document.querySelector(\"[data-ui-sdk-announcer='']\")?.textContent ?? null";
const BOARD = 'document.querySelector("svg[role=group]")';
/** The top of the 9 characters of each page of redact/pages.pdf that no mark covers. */
const UNMARKED = 150;

/** The top-left corners, in whole points, of `count` characters 10 points apart from `x`, `y`. */
function row(count: number, [x, y]: Place): Place[] {
  return Array.from({ length: count }, (_, index) => [x + index * 10, y]);
}

/** Waits for the image of page `number` of the PDF. */
async function shown(page: ToolPage, number = 1): Promise<void> {
  await page.run(`const image = await until("page ${number}", () =>
  document.querySelector("svg[aria-label='Page ${number}'] image"));
const copy = new Image();
copy.src = image.getAttribute("href");
await copy.decode();`);
}

/** Drags over the page shown, `size` points wide and high, between two of its points. */
async function drag(page: ToolPage, [width, height]: Place, from: Place, to: Place): Promise<void> {
  const [start, end] = [from, to].map(([x, y]) => ({ x: x / width, y: y / height })) as [Point, Point];
  await page.sweep(BOARD, start, end);
}

/** Applies the boxes, once `count` are listed. */
async function apply(page: ToolPage, count: number): Promise<void> {
  await page.run(
    `await until("${count} boxes", () => document.querySelectorAll("[aria-label^='Remove box']").length === ${count});`,
  );
  await page.click("Apply");
  await page.run(`const agree = await until("a question", () =>
  [...document.querySelectorAll("[role=alertdialog] button")].find((key) => nameOf(key) === "Redact"));
agree.click();`);
}

/** The colours of page 1 of the result at places in points, sampled at 10 pixels per point. */
async function colours(page: ToolPage, name: string, places: readonly Place[]): Promise<unknown> {
  return await page.read(
    name,
    `const sink = await Sink.inMemory();
await (await pdf.page({ index: 0 })).render(sink, null, { resolution: 720 });
const image = await createImageBitmap(new Blob([await sink.takeBytes()], { type: "image/png" }));
const canvas = new OffscreenCanvas(image.width, image.height).getContext("2d");
canvas.drawImage(image, 0, 0);
return ${JSON.stringify(places)}.map(([x, y]) => [...canvas.getImageData(10 * x, 10 * y, 1, 1).data.subarray(0, 3)]);`,
  );
}

/** Per page of the result: how many annotations it has and the corners of its characters, in whole points. */
async function left(page: ToolPage, name: string): Promise<unknown> {
  return await page.read(
    name,
    `const count = await pdf.pageCount();
const pages = [];
for (let index = 0; index < count; index += 1) {
  const page = await pdf.page({ index });
  const characters = [];
  for await (const { x, y } of page.blocks({ unit: "Character" })) {
    characters.push([Math.round(x), Math.round(y)]);
  }
  pages.push({ annotations: (await Array.fromAsync(page.annotations())).length, characters });
}
return pages;`,
  );
}

it("a box removes what is under it on a turned page with a crop box", { timeout: LIMIT }, async () => {
  await onTool("#redact", async (page) => {
    // CropBox [50 20 250 180] turned 90 degrees clockwise shows the point x, y at y - 20, x - 50.
    // The lines start at 100, 100 and 100, 140, so they run down from 80, 50 and 120, 50.
    await page.choose(corpus("redact", "rotated.pdf"));
    await shown(page);
    await drag(page, [160, 200], [77, 46], [93, 77]);
    await apply(page, 1);
    const kept = [80, 90, 100, 110, 120, 130].map((y) => [80, y]);
    const line = [50, 60, 70, 80, 90, 100, 110].map((y) => [120, y]);
    assert.deepEqual(await left(page, "rotated-redacted.pdf"), [{ annotations: 0, characters: [...kept, ...line] }]);
  });
});

for (const width of [1360, 390]) {
  it(`a box removes what is under it on a page with a crop box, in a window ${width} pixels wide`, {
    timeout: LIMIT,
  }, async () => {
    await onTool("#redact", async (page) => {
      await page.resize(width);
      // CropBox [10 20 600 780]; A and B, 7.2 wide, start at 72, 720 and rise 9.6: at 62 and 69.2, 50.4.
      await page.choose(corpus("blocks", "ab-crop.pdf"));
      await shown(page);
      await drag(page, [590, 760], [55, 44], [67, 68]);
      await apply(page, 1);
      assert.deepEqual(await left(page, "ab-crop-redacted.pdf"), [{ annotations: 0, characters: [[69, 50]] }]);
    });
  });
}

it("the page fits beside or above its boxes", { timeout: LIMIT }, async () => {
  await onTool("#redact", async (page) => {
    // US Letter, upright and lying.
    for (const [width, height] of [
      [612, 792],
      [792, 612],
    ]) {
      await page.give(
        `${width}.pdf`,
        `const pdf = await Document.create();
await pdf.insertBlankPage({ height: ${height}, width: ${width} });`,
      );
      await shown(page);
      const fits = `[document.querySelector("main h3")].map((boxes) => {
  const board = ${BOARD}.getBoundingClientRect();
  const { left, top } = boxes.getBoundingClientRect();
  const { clientWidth, scrollWidth } = document.documentElement;
  return [scrollWidth <= clientWidth, board.right <= Math.min(left, clientWidth) || board.bottom <= top];
})[0]`;
      for (const window of [390, 768, 1280]) {
        await page.resize(window);
        assert.deepEqual(await page.settled(fits, [true, true]), [true, true], `${width} at ${window}`);
      }
      await page.click(`Remove ${width}.pdf`);
      await page.tray("input", []);
    }
  });
});

it("a box is where it is drawn on a page with a UserUnit", { timeout: LIMIT }, async () => {
  await onTool("#redact", async (page) => {
    // 50 by 50 units of 2 points, the left half red.
    await page.choose(corpus("render", "output-user-unit.pdf"));
    await shown(page);
    await drag(page, [100, 100], [10, 60], [40, 90]);
    await apply(page, 1);
    const places: Place[] = [
      [25, 75],
      [25, 35],
      [45, 75],
    ];
    assert.deepEqual(await colours(page, "output-user-unit-redacted.pdf", places), [
      [0, 0, 0],
      [255, 0, 0],
      [255, 0, 0],
    ]);
  });
});

it("a box covers all that was drawn over, between points too, on a page turned 270 degrees", {
  timeout: LIMIT,
}, async () => {
  await onTool("#redact", async (page) => {
    // MediaBox [0 0 100 60] turned 90 degrees anticlockwise shows the point x, y at 60 - y, 100 - x.
    // So the blue square from 80, 40 to 100, 60 is at the top left, 20 wide.
    await page.choose(corpus("render", "output-rotate-270.pdf"));
    await shown(page);
    await drag(page, [60, 100], [3.1, 3.1], [16.3, 16.3]);
    await apply(page, 1);
    const places: Place[] = [
      [16, 16],
      [2, 2],
      [17, 17],
    ];
    assert.deepEqual(await colours(page, "output-rotate-270-redacted.pdf", places), [
      [0, 0, 0],
      [0, 0, 255],
      [0, 0, 255],
    ]);
  });
});

it("a box ends under the pointer though the page scrolls", { timeout: LIMIT }, async () => {
  await onTool("#redact", async (page) => {
    // Its first character is 5 by 10 at 20, 92, its second beside it.
    await page.choose(corpus("blocks", "order.pdf"));
    await shown(page);
    await page.sweepScrolled(BOARD, { x: 15 / 200, y: 50 / 200 }, { x: 23 / 200, y: 97 / 200 }, 100);
    await apply(page, 1);
    const characters = [
      [25, 92],
      [40, 146],
      [20, 172],
      [36, 172],
    ];
    assert.deepEqual(await left(page, "order-redacted.pdf"), [{ annotations: 0, characters }]);
  });
});

it("a box is added to the page shown when its key was pressed", { timeout: LIMIT }, async () => {
  await onTool("#redact", async (page) => {
    await page.choose(corpus("redact", "pages.pdf"));
    await shown(page);
    await page.run(`const keys = [await named("button", "Add box"), await named("button", "Page 3")];
for (const key of keys) {
  key.click();
}`);
    const listed = `[...document.querySelectorAll("[aria-label^='Remove box']")].map(nameOf)`;
    assert.deepEqual(await page.settled(listed, ["Remove box 1 on page 1"]), ["Remove box 1 on page 1"]);
  });
});

it("boxes stay on their pages, and marks the file has are applied too", { timeout: LIMIT }, async () => {
  await onTool("#redact", async (page) => {
    await page.choose(corpus("redact", "pages.pdf"));
    await shown(page);
    await drag(page, [200, 200], [15, 145], [37, 165]);
    await page.click("Page 3");
    await shown(page, 3);
    await drag(page, [200, 200], [15, 145], [47, 165]);
    await apply(page, 2);
    assert.deepEqual(await left(page, "pages-redacted.pdf"), [
      { annotations: 0, characters: row(7, [40, UNMARKED]) },
      { annotations: 0, characters: row(9, [20, UNMARKED]) },
      { annotations: 0, characters: row(6, [50, UNMARKED]) },
    ]);
  });
});

it("marks the file already has show, locked, and are applied without a box", { timeout: LIMIT }, async () => {
  await onTool("#redact", async (page) => {
    // Quadrilaterals over the first 7 characters of a line and the last 7 of another, not all their Rect.
    await page.choose(corpus("redact", "mark-quads.pdf"));
    await shown(page);
    const marks = `[...document.querySelectorAll("svg[role=group] path")].map((mark) => {
  const { height, width, x, y } = mark.getBBox();
  return [nameOf(mark), x, y, width, height];
})`;
    const expected = [["Mark 1, already in file", 8, 88, 154, 54]];
    assert.deepEqual(await page.settled(marks, expected), expected);
    const listed = `[...document.querySelectorAll("main li")]
  .filter((item) => item.textContent.includes("Already in file"))
  .map((item) => [item.querySelector(".entry-name").textContent, item.querySelectorAll("[aria-label^=Remove]").length])`;
    assert.deepEqual(await page.settled(listed, [["Page 1, mark 1", 0]]), [["Page 1, mark 1", 0]]);
    await page.click("Show mark 1 on page 1");
    assert.equal(await page.settled(ANNOUNCED, "Page 1, mark 1"), "Page 1, mark 1");
    await apply(page, 0);
    const [{ annotations, characters }] = (await left(page, "mark-quads-redacted.pdf")) as [
      { annotations: number; characters: unknown[] },
    ];
    assert.deepEqual([annotations, characters.length], [0, 7]);
  });
});

it("marks that cannot be read can be applied without a box", { timeout: LIMIT }, async () => {
  const file = await readFile(corpus("redact", "mark-quads.pdf"));
  const rect = "[8 58 162 112]";
  const at = new TextDecoder("latin1").decode(file).indexOf(rect);
  assert.ok(at > 0);
  // Its Rect becomes a string; its quadrilaterals still count.
  file.set(new TextEncoder().encode(rect.replace("[", "(").replace("]", ")")), at);
  await onTool("#redact", async (page) => {
    await page.give(
      "broken.pdf",
      `const pdf = await Document.open(await Source.fromBytes(new Uint8Array([${file.join(",")}])));`,
    );
    await shown(page);
    await page.run(
      'await until("a hint", () => document.body.textContent.includes("Some annotations cannot be read"));',
    );
    await apply(page, 0);
    const [{ annotations, characters }] = (await left(page, "broken-redacted.pdf")) as [
      { annotations: number; characters: unknown[] },
    ];
    assert.deepEqual([annotations, characters.length], [0, 7]);
  });
});

it("a box can be moved and resized by pointer", { timeout: LIMIT }, async () => {
  await onTool("#redact", async (page) => {
    // Characters 5 by 10 at 20, 92 and 25, 92, a smaller one at 40, 146, and two at 20, 172 and 36, 172.
    await page.choose(corpus("blocks", "order.pdf"));
    await shown(page);
    await drag(page, [200, 200], [60, 10], [80, 20]);
    await drag(page, [200, 200], [70, 15], [28, 97]);
    // From 12 pixels outside its corner, which is still its handle.
    await drag(page, [200, 200], [42, 106], [27, 108]);
    await apply(page, 1);
    const characters = [
      [25, 92],
      [40, 146],
      [20, 172],
      [36, 172],
    ];
    assert.deepEqual(await left(page, "order-redacted.pdf"), [{ annotations: 0, characters }]);
  });
});

it("boxes can be added, moved, resized and removed by keyboard alone", { timeout: LIMIT }, async () => {
  await onTool("#redact", async (page) => {
    const focused = "document.activeElement && nameOf(document.activeElement)";
    await page.choose(corpus("blocks", "order.pdf"));
    await shown(page);
    // Without boxes left, the focus goes to the key that adds one.
    for (const remove of ["Box 1", "Remove box 1 on page 1"]) {
      await page.reach("Add box");
      await page.press("enter");
      assert.equal(await page.settled(focused, "Box 1"), "Box 1");
      await page.reach(remove);
      await page.press(remove === "Box 1" ? "delete" : "enter");
      assert.equal(await page.settled(focused, "Add box"), "Add box");
    }
    await page.reach("Add box");
    await page.press("enter");
    assert.equal(await page.settled(focused, "Box 1"), "Box 1");
    // From 40, 88, 120 by 24, to 28, 88, 120 by 64: over the second and third characters.
    for (let press = 0; press < 12; press += 1) {
      await page.press("left");
    }
    for (let press = 0; press < 40; press += 1) {
      await page.pressShifted("down");
    }
    await page.reach("Add box");
    await page.press("enter");
    assert.equal(await page.settled(focused, "Box 2"), "Box 2");
    // Over the first too.
    for (let press = 0; press < 25; press += 1) {
      await page.press("left");
    }
    await page.press("delete");
    assert.equal(await page.settled(focused, "Box 1"), "Box 1");
    await page.reach("Apply");
    await page.press("enter");
    assert.equal(await page.settled('document.activeElement?.closest("[role=alertdialog]") !== null', true), true);
    await page.reach("Redact");
    await page.press("enter");
    const characters = [
      [20, 92],
      [20, 172],
      [36, 172],
    ];
    assert.deepEqual(await left(page, "order-redacted.pdf"), [{ annotations: 0, characters }]);
  });
});

it("a page that cannot be shown says why", { timeout: LIMIT }, async () => {
  await onTool("#redact", async (page) => {
    // Its font has no Widths.
    await page.choose(corpus("redact", "text-widths-absent.pdf"));
    const why = 'document.querySelector("main").textContent.includes("Cannot show the page: unsupported feature")';
    assert.equal(await page.settled(why, true), true);
  });
});

it("content that cannot be redacted shows an error and no result", { timeout: LIMIT }, async () => {
  await onTool("#redact", async (page) => {
    // Its composite font is not embedded.
    await page.choose(corpus("redact", "composite-not-embedded.pdf"));
    await shown(page);
    await drag(page, [200, 200], [15, 88], [27, 104]);
    await apply(page, 1);
    await page.run('await until("an error", () => document.body.textContent.includes("Apply failed"));');
    assert.deepEqual(await page.tray("output", []), []);
  });
});
