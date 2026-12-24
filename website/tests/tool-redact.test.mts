// The page editor's boxes, which remove what is under them.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { it } from "node:test";
import { corpus, LIMIT, onTool, type Point, type ToolPage } from "./tool.mts";

type Place = readonly [x: number, y: number];

const MIDDLE: Point = { x: 0.5, y: 0.5 };

/** What screen readers were last told. */
const ANNOUNCED = "document.querySelector(\"[data-ui-sdk-announcer='']\")?.textContent ?? null";
const BOARD = 'document.querySelector("svg[role=group]")';
const OPEN = 'document.querySelector("[role=dialog]") !== null';
const SAID = 'document.querySelector(".editor-said")?.textContent';
/** The boxes on the page shown: the place and size of each, in whole points. */
const BOXES = `[...document.querySelectorAll("rect[data-kind=box]")].map((box) =>
  ["x", "y", "width", "height"].map((side) => Math.round(Number(box.getAttribute(side)))))`;
const FOCUSED = "document.activeElement && nameOf(document.activeElement)";
/** The top of the 9 characters of each page of redact/pages.pdf that no mark covers. */
const UNMARKED = 150;

/** The characters of blocks/order.pdf: the first is 5 by 10. */
const ORDER: readonly Place[] = [
  [20, 92],
  [25, 92],
  [40, 146],
  [20, 172],
  [36, 172],
];

const DIALOG = '(document.querySelector("[role=dialog]")?.textContent ?? "")';

/** Page script: has the library's `Document.prototype[name]` wait for `go()`, and counts its calls in `calls`. */
function hold(name: string): string {
  return `const { prototype } = globalThis.starlightpdf.Document;
const held = prototype.${name};
const gate = Promise.withResolvers();
globalThis.go = gate.resolve;
globalThis.calls = 0;
prototype.${name} = async function (...given) {
  globalThis.calls += 1;
  await gate.promise;
  return await held.apply(this, given);
};`;
}

/** The top-left corners, in whole points, of `count` characters 10 points apart from `x`, `y`. */
function row(count: number, [x, y]: Place): Place[] {
  return Array.from({ length: count }, (_, index) => [x + index * 10, y]);
}

/** The bytes of a PDF with `objects`, numbered from 1; the first is its catalog (ISO 32000-2:2020, 7.5). */
function pdfOf(...objects: readonly string[]): string {
  let text = "%PDF-1.7\n";
  const offsets = objects.map((object, index) => {
    const at = text.length;
    text += `${index + 1} 0 obj\n${object}\nendobj\n`;
    return `${String(at).padStart(10, "0")} 00000 n \n`;
  });
  const start = text.length;
  text += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${offsets.join("")}`;
  text += `trailer\n<< /Root 1 0 R /Size ${objects.length + 1} >>\nstartxref\n${start}\n%%EOF\n`;
  return new TextEncoder().encode(text).join(",");
}

/** What a mark by `author` has besides its place and colour (Tables 166, 172 and 195). */
function noted(author: string): string[] {
  return [`/T (${author})`, `/Contents (Asked by ${author})`, `/OverlayText (Exempt ${author})`];
}

const [RED, GREEN, BLUE] = [
  [255, 0, 0],
  [0, 255, 0],
  [0, 0, 255],
];

/** Page 1 has a red and a green square, 40 points wide from 20, 20 and 140, 20; page 2 a red one. A mark is on each. */
const REVIEWED = (() => {
  const page = "/Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << >>";
  const [red, green] = ["[20 140 60 180]", "[140 140 180 180]"];
  function mark(author: string, rect: string): string {
    return `<< /Type /Annot /Subtype /Redact /Rect ${rect} /IC [0 0 1] /DA (/Helv 8 Tf) ${noted(author).join(" ")} >>`;
  }
  function content(text: string): string {
    return `<< /Length ${text.length} >>\nstream\n${text}\nendstream`;
  }
  return pdfOf(
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
    `<< ${page} /Contents 5 0 R /Annots [7 0 R 8 0 R] >>`,
    `<< ${page} /Contents 6 0 R /Annots [9 0 R] >>`,
    content("1 0 0 rg 20 140 40 40 re f 0 1 0 rg 140 140 40 40 re f"),
    content("1 0 0 rg 20 140 40 40 re f"),
    mark("Ann", red),
    mark("Bob", green),
    mark("Cy", red),
  );
})();

/** The colours of page 1 of the file in the middle of its squares. */
async function squares(page: ToolPage, name: string): Promise<unknown> {
  return await page.colours(name, [
    [40, 40],
    [160, 40],
  ]);
}

/** Per page of the file: the place of each mark, and which of what `noted` gives for `authors` it has. */
async function marksIn(page: ToolPage, name: string, ...authors: readonly string[]): Promise<unknown> {
  return await page.read(
    name,
    `const entries = ${JSON.stringify(authors.flatMap(noted))};
const at = async (number) => await pdf.object({ id: { generation: 0, number: Number(number) } });
const pages = [];
for (let index = 0; index < (await pdf.pageCount()); index += 1) {
  const page = await pdf.page({ index });
  let list = /\\/Annots\\s*(\\[[^\\]]*\\]|\\d+)/u.exec(await pdf.object({ id: await page.id() }))?.[1] ?? "";
  list = list.startsWith("[") || list === "" ? list : await at(list);
  const texts = await Promise.all([...list.matchAll(/(\\d+) 0 R/gu)].map(([, number]) => at(number)));
  const places = (await Array.fromAsync(page.annotations(), async (mark) => await mark.info())).map(
    ({ height, width, x, y }) => [x, y, width, height].map(Math.round),
  );
  pages.push(places.map((place, number) => [place, entries.filter((entry) => texts[number].includes(entry))]));
}
return pages;`,
  );
}

const GIVEN = `const pdf = await Document.open(await Source.fromBytes(new Uint8Array([${REVIEWED}])));`;
/** The left and the right square. */
const [LEFT, RIGHT] = [
  [20, 20, 40, 40],
  [140, 20, 40, 40],
];
/** The rows of marks, by the text of each. */
const ROWS = `[...document.querySelectorAll("[role=dialog] li .edit-row")].map((row) =>
  [...row.children].map((part) => part.textContent.trim()).join(": ")).filter((text) => text.includes("mark"))`;

/** Shows page `number` in the editor by its filmstrip. */
async function turnTo(page: ToolPage, number: number): Promise<void> {
  await page.run(`document.querySelector("[role=dialog] [role=option]:nth-child(${number})").click();`);
  await page.shown(number);
}

/** Opens the editor, on a small screen from its drawer, and waits for the image of page `number`. */
async function open(page: ToolPage, number = 1): Promise<void> {
  await page.run(`await until("the desk", () => document.querySelector("[role=option]"));
if (innerWidth < 768) {
  (await named("button", "More")).click();
}`);
  await page.click("Redact");
  await page.shown(number);
}

/** Drags over the page shown, `size` points wide and high, between two of its points. */
async function drag(page: ToolPage, [width, height]: Place, from: Place, to: Place): Promise<void> {
  const [start, end] = [from, to].map(([x, y]) => ({ x: x / width, y: y / height })) as [Point, Point];
  await page.sweep(BOARD, start, end);
}

/** Waits until `count` boxes are listed, then applies them with the key `name`. */
async function applyOnly(page: ToolPage, count: number, name = "Apply"): Promise<void> {
  await page.run(`if (innerWidth < 768) {
  (await named("button", "Edits, ${count}")).click();
}`);
  await page.run(
    `await until("${count} boxes", () => document.querySelectorAll("[aria-label^='Remove box']").length === ${count});`,
  );
  await page.click(name);
}

/** As `applyOnly`, until that is done; the editor stays open. */
async function applyHere(page: ToolPage, count: number, name?: string): Promise<void> {
  await applyOnly(page, count, name);
  await page.run(`await until("the end", () => ${SAID}?.startsWith("Applied."));`);
}

/** As `applyHere`, then closes the editor. */
async function apply(page: ToolPage, count: number, name?: string): Promise<void> {
  await applyHere(page, count, name);
  await page.click("Close");
  await page.run('await until("the files", () => document.querySelector("[role=dialog]") === null);');
}

/** Shows the first page of the file `name` in the editor. */
async function pickFile(page: ToolPage, name: string): Promise<void> {
  await page.reach("File");
  await page.press("enter");
  await page.click(name, "option");
  await page.run(`await until("${name}", () =>
  document.querySelector("[role=dialog] h2").textContent.trim() === "${name}");`);
}

/** Per page of the file: how many annotations it has and the corners of its characters, in whole points. */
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
  await onTool(async (page) => {
    // CropBox [50 20 250 180] turned 90 degrees clockwise shows the point x, y at y - 20, x - 50.
    // The lines start at 100, 100 and 100, 140, so they run down from 80, 50 and 120, 50.
    await page.choose(corpus("redact", "rotated.pdf"));
    await open(page);
    await drag(page, [160, 200], [77, 46], [93, 77]);
    await apply(page, 1);
    const kept = [80, 90, 100, 110, 120, 130].map((y) => [80, y]);
    const line = [50, 60, 70, 80, 90, 100, 110].map((y) => [120, y]);
    assert.deepEqual(await left(page, "rotated.pdf"), [{ annotations: 0, characters: [...kept, ...line] }]);
  });
});

for (const width of [1360, 390]) {
  it(`a box removes what is under it on a page with a crop box, in a window ${width} pixels wide`, {
    timeout: LIMIT,
  }, async () => {
    await onTool(async (page) => {
      await page.resize(width);
      // CropBox [10 20 600 780]; A and B, 7.2 wide, start at 72, 720 and rise 9.6: at 62 and 69.2, 50.4.
      await page.choose(corpus("blocks", "ab-crop.pdf"));
      await open(page);
      await drag(page, [590, 760], [55, 44], [67, 68]);
      await apply(page, 1);
      assert.deepEqual(await left(page, "ab-crop.pdf"), [{ annotations: 0, characters: [[69, 50]] }]);
    });
  });
}

it("the page fits beside the edits at every width", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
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
      await open(page);
      const fits = `[document.querySelector("[role=dialog]")].map((dialog) => {
  const board = ${BOARD}.getBoundingClientRect();
  const stage = dialog.querySelector(".editor-stage").getBoundingClientRect();
  const right = dialog.querySelector(".editor-side")?.getBoundingClientRect().left ?? innerWidth;
  return [
    dialog.scrollWidth <= dialog.clientWidth,
    board.left >= stage.left && board.right <= stage.right && board.top >= stage.top && board.bottom <= stage.bottom,
    stage.right <= right,
    board.width > stage.width - 25 || board.height > stage.height - 25,
  ];
})[0]`;
      const all = [true, true, true, true];
      for (const window of [390, 768, 1280]) {
        await page.resize(window);
        assert.deepEqual(await page.settled(fits, all), all, `${width} at ${window}`);
      }
      await page.click("Close");
      await page.click("Undo");
      assert.deepEqual(...(await page.desk()));
    }
  });
});

it("a box is where it is drawn on a page with a UserUnit", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // 50 by 50 units of 2 points, the left half red.
    await page.choose(corpus("render", "output-user-unit.pdf"));
    await open(page);
    await drag(page, [100, 100], [10, 60], [40, 90]);
    await apply(page, 1);
    const places: Place[] = [
      [25, 75],
      [25, 35],
      [45, 75],
    ];
    assert.deepEqual(await page.colours("output-user-unit.pdf", places), [
      [0, 0, 0],
      [255, 0, 0],
      [255, 0, 0],
    ]);
  });
});

it("a box covers all that was drawn over, between points too, on a page turned 270 degrees", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    // MediaBox [0 0 100 60] turned 90 degrees anticlockwise shows the point x, y at 60 - y, 100 - x.
    // So the blue square from 80, 40 to 100, 60 is at the top left, 20 wide.
    await page.choose(corpus("render", "output-rotate-270.pdf"));
    await open(page);
    await drag(page, [60, 100], [3.1, 3.1], [16.3, 16.3]);
    await apply(page, 1);
    const places: Place[] = [
      [16, 16],
      [2, 2],
      [17, 17],
    ];
    assert.deepEqual(await page.colours("output-rotate-270.pdf", places), [
      [0, 0, 0],
      [0, 0, 255],
      [0, 0, 255],
    ]);
  });
});

it("a box ends under the pointer though the page is zoomed and panned meanwhile", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Its first character is 5 by 10 at 20, 92, its second beside it.
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    await page.click("Zoom in");
    await page.sweepScrolled(BOARD, { x: 15 / 200, y: 50 / 200 }, { x: 23 / 200, y: 97 / 200 }, 60);
    await apply(page, 1);
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: ORDER.slice(1) }]);
  });
});

it("a box is added to the page shown when its key was pressed", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("redact", "pages.pdf"));
    await open(page);
    await page.run(`const keys = [await named("button", "Add box"), await document.querySelector("[role=dialog] [role=option]:nth-child(3)")];
for (const key of keys) {
  key.click();
}`);
    const listed = `[...document.querySelectorAll("[aria-label^='Remove box']")].map(nameOf)`;
    assert.deepEqual(await page.settled(listed, ["Remove box 1 on page 1"]), ["Remove box 1 on page 1"]);
  });
});

it("boxes stay on their pages, and marks the file has are applied too", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("redact", "pages.pdf"));
    await open(page);
    await drag(page, [200, 200], [15, 145], [37, 165]);
    await turnTo(page, 3);
    await drag(page, [200, 200], [15, 145], [47, 165]);
    await apply(page, 2);
    assert.deepEqual(await left(page, "pages.pdf"), [
      { annotations: 0, characters: row(7, [40, UNMARKED]) },
      { annotations: 0, characters: row(9, [20, UNMARKED]) },
      { annotations: 0, characters: row(6, [50, UNMARKED]) },
    ]);
  });
});

it("marks the file already has show, locked, and are applied without a box", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Quadrilaterals over the first 7 characters of a line and the last 7 of another, not all their Rect.
    await page.choose(corpus("redact", "mark-quads.pdf"));
    await open(page);
    const marks = `[...document.querySelectorAll("svg[role=group] path")].map((mark) => {
  const { height, width, x, y } = mark.getBBox();
  return [nameOf(mark), x, y, width, height];
})`;
    const expected = [["Mark 1, already in file", 8, 88, 154, 54]];
    assert.deepEqual(await page.settled(marks, expected), expected);
    await page.run(`(await until("the mark", () => [...document.querySelectorAll("[role=dialog] li button")].find((row) =>
  row.textContent.includes("Page 1, mark 1") && row.textContent.includes("Already in file")))).click();`);
    assert.equal(await page.settled(ANNOUNCED, "Page 1, mark 1"), "Page 1, mark 1");
    const outlined = 'document.querySelectorAll("path[data-pointed]").length';
    assert.equal(await page.settled(outlined, 1), 1);
    await apply(page, 0);
    const [{ annotations, characters }] = (await left(page, "mark-quads.pdf")) as [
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
  await onTool(async (page) => {
    await page.give(
      "broken.pdf",
      `const pdf = await Document.open(await Source.fromBytes(new Uint8Array([${file.join(",")}])));`,
    );
    await open(page);
    await page.run(
      'await until("a hint", () => document.body.textContent.includes("Some annotations cannot be read"));',
    );
    await apply(page, 0);
    const [{ annotations, characters }] = (await left(page, "broken.pdf")) as [
      { annotations: number; characters: unknown[] },
    ];
    assert.deepEqual([annotations, characters.length], [0, 7]);
  });
});

it("a box can be moved and resized by pointer", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Characters 5 by 10 at 20, 92 and 25, 92, a smaller one at 40, 146, and two at 20, 172 and 36, 172.
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    await drag(page, [200, 200], [60, 10], [80, 20]);
    await drag(page, [200, 200], [70, 15], [28, 97]);
    // By its corner at 38, 102, from just inside.
    await drag(page, [200, 200], [37, 101], [22, 103]);
    await apply(page, 1);
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: ORDER.slice(1) }]);
  });
});

it("boxes can be added, moved, resized and removed by keyboard alone", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    // Without boxes left, the focus goes to the key that adds one.
    for (const remove of ["Box 1", "Remove box 1 on page 1"]) {
      await page.reach("Add box");
      await page.press("enter");
      assert.equal(await page.settled(FOCUSED, "Box 1"), "Box 1");
      await page.reach(remove);
      await page.press(remove === "Box 1" ? "delete" : "enter");
      assert.equal(await page.settled(FOCUSED, "Add box"), "Add box");
    }
    await page.reach("Add box");
    await page.press("enter");
    assert.equal(await page.settled(FOCUSED, "Box 1"), "Box 1");
    // From 40, 88, 120 by 24, to 28, 88, 120 by 64: over the second and third characters.
    for (let press = 0; press < 12; press += 1) {
      await page.press("left");
    }
    for (let press = 0; press < 40; press += 1) {
      await page.pressShifted("down");
    }
    await page.reach("Add box");
    await page.press("enter");
    assert.equal(await page.settled(FOCUSED, "Box 2"), "Box 2");
    // Over the first too.
    for (let press = 0; press < 25; press += 1) {
      await page.press("left");
    }
    await page.press("delete");
    assert.equal(await page.settled(FOCUSED, "Box 1"), "Box 1");
    await page.reach("Apply");
    await page.press("enter");
    await page.run(`await until("the end", () => ${SAID}?.startsWith("Applied."));`);
    await page.click("Close");
    const characters = [
      [20, 92],
      [20, 172],
      [36, 172],
    ];
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters }]);
  });
});

it("a page that cannot be shown says why", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // It declares an image larger than the library decodes (tests/conformance/render.tsv).
    await page.choose(corpus("render", "image-decoded-limit-jpx-declared.pdf"));
    await page.click("Redact");
    const why =
      'document.querySelector("[role=dialog]")?.textContent.includes("Cannot show the page: It is too large or too complex.")';
    assert.equal(await page.settled(why, true), true);
  });
});

it("content that cannot be redacted shows an error and changes nothing", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Its composite font is not embedded.
    await page.choose(corpus("redact", "composite-not-embedded.pdf"));
    await open(page);
    await drag(page, [200, 200], [15, 88], [27, 104]);
    await applyOnly(page, 1);
    const toast = `[...document.querySelectorAll("[data-slot=toast-content], [data-slot=toast]")].map((found) =>
  /^Redacting failed.*It uses something that is not supported yet\\. \\(composite-not-embedded\\.pdf, page 1: unsupported feature/u.test(found.textContent.trim()))[0]`;
    assert.equal(await page.settled(toast, true), true);
    // The mouse reaches it over the dialog.
    const dismiss = '[...document.querySelectorAll("button")].find((key) => nameOf(key) === "Dismiss")';
    await page.sweep(dismiss, MIDDLE, MIDDLE);
    assert.equal(await page.settled(`${dismiss} ?? null`, null), null);
    assert.equal(await page.settled(OPEN, true), true);
    await page.click("Remove box 1 on page 1");
    await page.click("Close");
    // Opening the file is still the only step.
    await page.click("Undo");
    assert.deepEqual(...(await page.desk()));
  });
});

it("a box on a page moved from another file removes what is there, from that page", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"), corpus("blocks", "ab-crop.pdf"));
    assert.deepEqual(...(await page.desk(["order.pdf", "Page 1"], ["ab-crop.pdf", "Page 1"])));
    await page.pick("ab-crop.pdf", 1);
    await page.shortcut("x");
    await page.pick("order.pdf", 1);
    await page.shortcut("v");
    const both = ["order.pdf", "Page 1", "Page 2, page 1 of ab-crop.pdf"];
    assert.deepEqual(...(await page.desk(both)));
    await page.pick("order.pdf", 2);
    // On the page selected.
    await open(page, 2);
    await drag(page, [590, 760], [55, 44], [67, 68]);
    await apply(page, 1);
    assert.deepEqual(...(await page.desk(["order.pdf", "Page 1", "Page 2"])));
    assert.deepEqual(await left(page, "order.pdf"), [
      { annotations: 0, characters: ORDER },
      { annotations: 0, characters: [[69, 50]] },
    ]);
  });
});

it("a box on a page turned on the desk removes what it shows there, and Undo brings that back", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    assert.deepEqual(...(await page.desk(["order.pdf", "Page 1"])));
    await page.pick("order.pdf", 1);
    await page.click("Rotate right");
    assert.deepEqual(...(await page.desk(["order.pdf", "Page 1, turned 90°"])));
    await open(page);
    // Turned clockwise, the point x, y of 200 by 200 is at 200 - y, x: the first character from 98, 20 to 108, 25.
    await drag(page, [200, 200], [95, 15], [111, 23]);
    await apply(page, 1);
    // Turned back, to compare with the page as it was.
    await page.click("Rotate left");
    assert.deepEqual(...(await page.desk(["order.pdf", "Page 1, turned 270°"])));
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: ORDER.slice(1) }]);
    await page.click("Undo");
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(["order.pdf", "Page 1, turned 90°"])));
    await page.click("Undo");
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: ORDER }]);
  });
});

it("boxes on several files are applied together, as one step", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"), corpus("blocks", "ab-crop.pdf"));
    assert.deepEqual(...(await page.desk(["order.pdf", "Page 1"], ["ab-crop.pdf", "Page 1"])));
    await open(page);
    await drag(page, [200, 200], [15, 88], [23, 104]);
    await page.reach("File");
    await page.press("enter");
    await page.click("ab-crop.pdf", "option");
    assert.equal(await page.settled(`document.querySelector("svg[role=group] rect[role=button]")`, null), null);
    await page.run(`await until("the other page", () => {
  const { height, width } = ${BOARD}?.viewBox.baseVal ?? {};
  return width === 590 && height === 760;
});`);
    await drag(page, [590, 760], [55, 44], [67, 68]);
    await apply(page, 2, "Apply to 2 files");
    assert.deepEqual(...(await page.display("All 2 files", "2 files redacted")));
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: ORDER.slice(1) }]);
    assert.deepEqual(await left(page, "ab-crop.pdf"), [{ annotations: 0, characters: [[69, 50]] }]);
    await page.click("Undo");
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: ORDER }]);
  });
});

it("closing asks before it loses boxes", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    await page.press("escape");
    assert.equal(await page.settled(OPEN, false), false);
    await open(page);
    await drag(page, [200, 200], [15, 88], [23, 104]);
    // First what is selected is let go of.
    await page.press("escape");
    const selected = 'document.querySelectorAll("rect[data-selected]").length';
    assert.equal(await page.settled(selected, 0), 0);
    assert.equal(await page.run('return document.querySelector("[role=alertdialog]");'), null);
    await page.press("escape");
    await page.click("Keep editing");
    const boxes = `document.querySelectorAll("svg[role=group] rect[role=button]").length`;
    assert.equal(await page.settled(boxes, 1), 1);
    await page.click("Close");
    await page.click("Discard edit");
    assert.equal(await page.settled(OPEN, false), false);
    await page.click("Undo");
    assert.deepEqual(...(await page.desk()));
  });
});

it("closing while boxes are applied asks nothing and lets that end", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    await drag(page, [200, 200], [15, 88], [23, 104]);
    await page.run(hold("applyRedactions"));
    await applyOnly(page, 1);
    assert.equal(await page.settled(`${DIALOG}.includes("Redacting")`, true), true);
    const asked = 'document.querySelector("[role=alertdialog]") !== null';
    await page.click("Close");
    // A question would take a moment to show.
    await page.run("await new Promise((done) => setTimeout(done, 300));");
    assert.deepEqual(await page.settled(`[${OPEN}, ${asked}]`, [true, false]), [true, false]);
    const still = "Still applying. Cancel stops it.";
    assert.equal(await page.settled(SAID, still), still);
    // Nothing can be added that Apply would not see.
    const image = 'document.querySelector("[role=dialog] [aria-label=\'Add image\']").getAttribute("aria-disabled")';
    assert.equal(await page.run(`return ${image};`), "true");
    await page.run("globalThis.go();");
    await page.run(`await until("the end", () => ${SAID}?.startsWith("Applied."));`);
    await page.click("Close");
    assert.equal(await page.settled(OPEN, false), false);
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: ORDER.slice(1) }]);
  });
});

it("of several files, the one that cannot be redacted is named, and none changes", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"), corpus("redact", "composite-not-embedded.pdf"));
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    await open(page);
    await drag(page, [200, 200], [15, 88], [23, 104]);
    await page.reach("File");
    await page.press("enter");
    await page.click("composite-not-embedded.pdf", "option");
    const boxes = 'document.querySelectorAll("[role=dialog] rect[role=button]").length';
    assert.equal(await page.settled(boxes, 0), 0);
    await page.shown();
    await drag(page, [200, 200], [15, 88], [27, 104]);
    await applyOnly(page, 2, "Apply to 2 files");
    const named = `[...document.querySelectorAll("[data-slot=toast]")].some((toast) =>
  /^Redacting failed.*It uses something that is not supported yet\\. \\(composite-not-embedded\\.pdf, page 1: unsupported feature/u.test(toast.textContent.trim()))`;
    assert.equal(await page.settled(named, true), true);
    await page.click("Close");
    await page.click("Discard edits");
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: ORDER }]);
  });
});

it("the desk stays as it is behind the editor", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    await page.shortcut("z");
    await drag(page, [200, 200], [15, 88], [23, 104]);
    await apply(page, 1);
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: ORDER.slice(1) }]);
  });
});

it("a box beside another is a new one, and a corner never passes the one across", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give(
      "letter.pdf",
      `const pdf = await Document.create();
await pdf.insertBlankPage({ height: 792, width: 612 });`,
    );
    await open(page);
    const letter: Place = [612, 792];
    // Two lines of text.
    await drag(page, letter, [70, 80], [250, 95]);
    await drag(page, letter, [70, 100], [250, 115]);
    const both = [
      [70, 80, 180, 15],
      [70, 100, 180, 15],
    ];
    assert.deepEqual(await page.settled(BOXES, both), both);
    const heard = "document.querySelector('[data-ui-sdk-announcer=assertive]')?.textContent ?? null";
    assert.equal(await page.settled(heard, "Box 2 drawn."), "Box 2 drawn.");
    // Chrome's outline would scale with the page.
    assert.equal(await page.run("return getComputedStyle(document.activeElement).outlineStyle;"), "none");
    await drag(page, letter, [249, 114], [20, 20]);
    const least = [both[0], [70, 100, 1, 1]];
    assert.deepEqual(await page.settled(BOXES, least), least);
  });
});

it("a key pressed while a box is drawn leaves it on its page", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("redact", "pages.pdf"));
    await open(page);
    // Pressed at 0.5, 0.5 and carried on.
    const end = await page.carry(BOARD, BOARD, { x: 0.7, y: 0.7 });
    await page.press("pageDown");
    await page.release(end);
    const removes = "[...document.querySelectorAll(\"[aria-label^='Remove box']\")].map(nameOf)";
    assert.deepEqual(await page.settled(removes, ["Remove box 1 on page 1"]), ["Remove box 1 on page 1"]);
  });
});

it("Apply shows its result, and Undo and Redo in the editor take it back and again", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    await drag(page, [200, 200], [15, 88], [23, 104]);
    await applyHere(page, 1);
    await page.shown();
    assert.deepEqual(await page.settled(BOXES, []), []);
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: ORDER.slice(1) }]);
    await page.shortcut("z");
    assert.equal(await page.settled(`${BOXES}.length`, 1), 1);
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: ORDER }]);
    await page.shortcut("Z");
    assert.deepEqual(await page.settled(BOXES, []), []);
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: ORDER.slice(1) }]);
  });
});

it("marks of each file that Apply covers are listed, and one can be left out", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("redact", "pages.pdf"), corpus("blocks", "order.pdf"));
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    await page.run(hold("pageCount"));
    await open(page);
    await drag(page, [200, 200], [15, 145], [37, 165]);
    const key = '[...document.querySelectorAll("[role=dialog] button")].find((found) => nameOf(found) === "Apply")';
    const waiting = `[${key}?.getAttribute("aria-disabled"), ${DIALOG}.includes("Reading the marks")]`;
    assert.deepEqual(await page.settled(waiting, ["true", true]), ["true", true]);
    await page.run("globalThis.go();");
    await pickFile(page, "order.pdf");
    const marks = `[...document.querySelectorAll("[role=dialog] li button")].map(nameOf).filter((name) => /^(Leave|Include)/u.test(name))`;
    const all = [1, 2, 3].map((number) => `Leave out mark 1 on page ${number} of pages.pdf`);
    assert.deepEqual(await page.settled(marks, all), all);
    await page.click(all[1] ?? "");
    const some = [all[0], "Include mark 1 on page 2 of pages.pdf", all[2]];
    assert.deepEqual(await page.settled(marks, some), some);
    // Undo shows the page of the mark.
    await page.shortcut("z");
    const shown = [1, 2, 3].map((number) => `Leave out mark 1 on page ${number}`);
    assert.deepEqual(await page.settled(marks, shown), shown);
    await page.shown(2);
    await page.click(shown[1] ?? "");
    // Another box on that page: its mark still stays.
    await drag(page, [200, 200], [15, 145], [37, 165]);
    await apply(page, 2);
    const [, two] = (await left(page, "pages.pdf")) as { annotations: number; characters: Place[] }[];
    // Its Rect is [10 90 140 120] on a page 200 high.
    assert.deepEqual(await marksIn(page, "pages.pdf"), [[], [[[10, 80, 130, 30], []]], []]);
    assert.deepEqual(
      two?.characters.filter(([, y]) => y === UNMARKED),
      row(7, [40, UNMARKED]),
    );
    // What the mark is over is still there.
    assert.ok((two?.characters.length ?? 0) > 7);
  });
});

it("a mark left out is the same one after an Apply that leaves the marks", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("reviewed.pdf", GIVEN);
    await open(page);
    await page.click("Leave out mark 2 on page 1");
    await page.click("Hand");
    await page.drop([corpus("images", "c2-b8.png")], BOARD);
    await page.click("Remove image 1 on page 1");
    await page.shortcut("z");
    await applyHere(page, 0);
    await page.run(
      "(await until('Redact', () => document.querySelector('[role=dialog] [aria-label=Redact]'))).click();",
    );
    const rows = [
      "Page 1, mark 1: Already in file",
      "Page 1, mark 2: Keeps only its place, colour, author and comment",
    ];
    const all = [...rows, "Page 2, mark 1: Already in file"];
    assert.deepEqual(await page.settled(ROWS, all), all);
    await apply(page, 0);
    // What a mark was over has its colour; the green square is still there.
    assert.deepEqual(await squares(page, "reviewed.pdf"), [BLUE, GREEN]);
    assert.deepEqual(await marksIn(page, "reviewed.pdf"), [[[RIGHT, []]], []]);
  });
});

it("a mark left out stays whole, or is said to lose what is not its place, colour, author or comment", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.give("reviewed.pdf", GIVEN);
    await open(page);
    await page.click("Leave out mark 1 on page 1");
    await page.click("Leave out mark 1 on page 2");
    const rows = [
      "Page 1, mark 1: Keeps only its place, colour, author and comment",
      "Page 1, mark 2: Already in file",
      "Page 2, mark 1: Stays as it is",
    ];
    assert.deepEqual(await page.settled(ROWS, rows), rows);
    await apply(page, 0);
    assert.deepEqual(await squares(page, "reviewed.pdf"), [RED, BLUE]);
    assert.deepEqual(await marksIn(page, "reviewed.pdf", "Ann", "Bob", "Cy"), [
      // The library writes no overlay text.
      [[LEFT, noted("Ann").slice(0, 2)]],
      [[LEFT, noted("Cy")]],
    ]);
  });
});

it("a mark with a popup can be left out", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const [mark] = noted("Ann");
    const bytes = pdfOf(
      "<< /Type /Catalog /Pages 2 0 R >>",
      "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
      "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Resources << >> /Annots [4 0 R 5 0 R 6 0 R] >>",
      `<< /Type /Annot /Subtype /Redact /Rect [20 140 60 180] /Popup 5 0 R ${mark} >>`,
      "<< /Type /Annot /Subtype /Popup /Rect [70 100 130 180] /Parent 4 0 R >>",
      "<< /Type /Annot /Subtype /Redact /Rect [140 140 180 180] >>",
    );
    await page.give(
      "popup.pdf",
      `const pdf = await Document.open(await Source.fromBytes(new Uint8Array([${bytes}])));`,
    );
    await open(page);
    await page.click("Leave out mark 1 on page 1");
    await apply(page, 0);
    assert.deepEqual(await marksIn(page, "popup.pdf", "Ann"), [[[LEFT, [mark]]]]);
  });
});

it("Apply shows with many edits, and each says in full what becomes of it", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(1280, 720);
    await page.choose(corpus("redact", "pages.pdf"), corpus("blocks", "order.pdf"));
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    await open(page);
    await page.click("Leave out mark 1 on page 1");
    for (let box = 0; box < 5; box += 1) {
      await page.click("Add box");
    }
    await pickFile(page, "order.pdf");
    const cut = `[...document.querySelectorAll("[role=dialog] .edit-row > *")]
  .filter((part) => part.scrollWidth > part.clientWidth).map((part) => part.textContent)`;
    const kept = "Page 1, mark 1: Keeps only its place, colour, author and comment · pages.pdf";
    assert.equal(await page.settled(`${ROWS}[0]`, kept), kept);
    assert.deepEqual(await page.run(`return ${cut};`), []);
    const shows = `[...document.querySelectorAll("[role=dialog] button")].filter((key) => key.textContent.trim() === "Apply")
  .map((key) => [key, key.getBoundingClientRect()])
  .map(([key, { bottom, left, top, width }]) => bottom <= innerHeight &&
    key.contains(document.elementFromPoint(left + width / 2, top + 2)) &&
    key.contains(document.elementFromPoint(left + width / 2, bottom - 2)))`;
    assert.deepEqual(await page.settled(shows, [true]), [true]);
    await page.resize(390, 844);
    await page.click("Edits, 5");
    assert.deepEqual(await page.settled(shows, [true]), [true]);
  });
});

it("a mark whose quadrilaterals cover nothing can be left out", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("redact", "mark-quads-flat.pdf"));
    await open(page);
    await page.click("Leave out mark 1 on page 1");
    await drag(page, [200, 200], [10, 10], [40, 40]);
    await apply(page, 1);
    // Its Rect is [8 90 162 120] on a page 200 high.
    assert.deepEqual(await marksIn(page, "mark-quads-flat.pdf"), [[[[8, 80, 154, 30], []]]]);
    const [{ characters }] = (await left(page, "mark-quads-flat.pdf")) as [{ characters: unknown[] }];
    assert.equal(characters.length, "FLATSECRET".length);
  });
});

it("a protected file keeps its password, and loses it only with a word before and after", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    const name = "r4-aes-128.pdf";
    const cipher = "return (await pdf.encryption()).cipher;";
    await page.choose(corpus("encryption", "r4-aes-128.pdf"));
    await page.fill("Password", "user");
    await page.press("enter");
    await open(page);
    await drag(page, [200, 200], [10, 10], [40, 40]);
    const told = `[...document.querySelectorAll("[role=dialog] .loses")].map((note) => note.textContent.trim())`;
    assert.deepEqual(await page.settled(told, []), []);
    await apply(page, 1);
    assert.equal(await page.read(name, cipher, "user"), "Aes128");
    await page.pick(name, 1);
    await page.click("Duplicate");
    // The copy is selected.
    await open(page, 2);
    await drag(page, [200, 200], [50, 50], [80, 80]);
    const expected = [`${name} loses its password, as its pages have changed.`];
    assert.deepEqual(await page.settled(told, expected), expected);
    await applyHere(page, 1);
    const said = `Applied. ${name} lost its password. Undo brings the original back.`;
    assert.equal(await page.settled(SAID, said), said);
    await page.click("Close");
    assert.equal(await page.settled(OPEN, false), false);
    assert.deepEqual(...(await page.display(`1 page in ${name}`, `${name} redacted, without password`)));
    assert.equal(await page.read(name, cipher), "Unencrypted");
  });
});

it("Cancel stops Apply and changes nothing, and it can run again", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    await open(page);
    await drag(page, [200, 200], [15, 88], [23, 104]);
    const drawn = await page.settled(BOXES, [[15, 88, 8, 16]]);
    await page.run(hold("applyRedactions"));
    await applyOnly(page, 1);
    await page.click("Cancel");
    await page.run("globalThis.go();");
    const stopped = "Cancelled. Nothing was changed.";
    assert.equal(await page.settled(SAID, stopped), stopped);
    assert.deepEqual(await page.run(`return ${BOXES};`), drawn);
    // The key pressed is gone: the focus is still in the editor.
    assert.equal(await page.settled(FOCUSED, "Page 1"), "Page 1");
    await apply(page, 1);
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: ORDER.slice(1) }]);
    await page.click("Undo");
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: ORDER }]);
    // Opening the file is the only step left.
    await page.click("Undo");
    assert.deepEqual(...(await page.desk()));
  });
});

it("the question on closing applies too, also once a file's last page is deleted", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"), corpus("blocks", "ab-crop.pdf"));
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    const answer = `(await until("the question", () => [...document.querySelectorAll("[role=alertdialog] button")]
  .find((key) => key.textContent.trim() === "Apply"))).click();`;
    await open(page);
    await drag(page, [200, 200], [15, 88], [23, 104]);
    await page.click("Close");
    await page.run(answer);
    assert.equal(await page.settled(OPEN, false), false);
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: ORDER.slice(1) }]);
    await open(page);
    await drag(page, [200, 200], [38, 142], [43, 160]);
    await pickFile(page, "ab-crop.pdf");
    await page.click("Delete page");
    await page.run(answer);
    assert.equal(await page.settled(OPEN, false), false);
    assert.deepEqual(...(await page.desk(["order.pdf", "Page 1"])));
    assert.deepEqual(await left(page, "order.pdf"), [{ annotations: 0, characters: [ORDER[1], ...ORDER.slice(3)] }]);
  });
});

it("closing the page asks while a box is not applied", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"));
    const asks = `(() => {
  const event = new Event("beforeunload", { cancelable: true });
  window.dispatchEvent(event);
  return event.defaultPrevented;
})()`;
    await open(page);
    // The file itself is remembered.
    assert.equal(await page.settled(asks, false), false);
    await drag(page, [200, 200], [15, 88], [23, 104]);
    assert.equal(await page.settled(asks, true), true);
    await page.shortcut("z");
    assert.equal(await page.settled(asks, false), false);
  });
});

it("a box is repeated on other pages, as one step", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("redact", "pages.pdf"));
    await open(page);
    await drag(page, [200, 200], [15, 145], [37, 165]);
    const listed = "document.querySelectorAll(\"[aria-label^='Remove box']\").length";
    await page.click("Repeat on pages…");
    await page.check("Some pages");
    await page.fill("Repeat on", "1, 3");
    await page.click("Repeat");
    assert.equal(await page.settled(listed, 2), 2);
    await page.shortcut("z");
    assert.equal(await page.settled(listed, 1), 1);
    await page.click("Page 1, box 1");
    await page.click("Repeat on pages…");
    await page.click("Repeat");
    await apply(page, 3);
    const found = (await left(page, "pages.pdf")) as { characters: Place[] }[];
    const kept = row(7, [40, UNMARKED]);
    assert.deepEqual(
      found.map(({ characters }) => characters.filter(([, y]) => y === UNMARKED)),
      [kept, kept, kept],
    );
  });
});

it("a locked file is not offered, and asks for its password when opened", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("encryption", "r4-aes-128.pdf"), corpus("blocks", "order.pdf"));
    await page.fill("Password", "user");
    await page.press("enter");
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    // Both, as each is written once it is there.
    await page.run(`const written = async () => {
  const folder = await (await navigator.storage.getDirectory()).getDirectoryHandle("desk");
  const text = await (await (await folder.getFileHandle("desk.json")).getFile()).text();
  return ["r4-aes-128.pdf", "order.pdf"].every((name) => text.includes(name));
};
for (let left = 200; !(await written().catch(() => false)); left -= 1) {
  if (left === 0) {
    throw new Error("timed out waiting for the write of both");
  }
  await new Promise((done) => setTimeout(done, 50));
}`);
    await page.reload();
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    await page.click("Redact");
    await page.shown();
    const title = 'document.querySelector("[role=dialog] h2")?.textContent.trim() ?? null';
    // Nothing to choose from.
    assert.equal(await page.settled(title, "order.pdf"), "order.pdf");
    assert.equal(await page.run('return document.querySelector("[role=dialog] [role=combobox]");'), null);
    await page.click("Close");
    assert.equal(await page.settled(OPEN, false), false);
    await page.doubleClick('document.querySelector(".tray [data-page]")');
    await page.fill("Password", "user");
    await page.press("enter");
    assert.equal(await page.settled(title, "r4-aes-128.pdf"), "r4-aes-128.pdf");
    await page.shown();
  });
});
