import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { it } from "node:test";
import { corpus, LIMIT, onTool, unzip } from "./tool.mts";

/** Five pages (tests/corpus-generators/split.py); page 1 shows 792 by 612 points, page 3 380 by 280. */
const PAGES = corpus("split", "pages.pdf");
const TARGET = corpus("insert", "target.pdf");
const PAGES_TRAY = ["pages.pdf", "Page 1", "Page 2", "Page 3", "Page 4", "Page 5"];
const DESK = [PAGES_TRAY, ["target.pdf", "Page 1", "Page 2"]];
/** What the resolution's thumb says. */
const RESOLUTION = `[...document.querySelectorAll("input[type=range]")].find((input) => nameOf(input) === "Resolution")
  ?.getAttribute("aria-valuetext")`;
const MIDDLE = { x: 0.5, y: 0.5 };

const TOLD = 'document.querySelector("[role=dialog] .panel-told")?.textContent ?? ""';
const MAKES = 'document.querySelector("[role=dialog] .makes")?.textContent ?? ""';

/** The width and height in a PNG's IHDR (W3C PNG, 11.2.1). */
function pngSize(bytes: Uint8Array): number[] {
  const view = new DataView(bytes.buffer, bytes.byteOffset);
  return [view.getUint32(16), view.getUint32(20)];
}

function sizeIn(images: ReadonlyMap<string, Uint8Array>, name: string): number[] {
  return pngSize(images.get(name) ?? new Uint8Array());
}

/** Page expression for a stop of the resolution. */
function stop(resolution: number): string {
  return `[...document.querySelectorAll("[role=dialog] span")].find((found) => found.textContent === "${resolution}")`;
}

/** The width and height in a JPEG's frame header (ITU-T T.81, B.2.2). */
function jpegSize(bytes: Uint8Array): number[] {
  const view = new DataView(bytes.buffer, bytes.byteOffset);
  let at = 2;
  while (view.getUint16(at) !== 0xff_c0 && view.getUint16(at) !== 0xff_c2) {
    at += 2 + view.getUint16(at + 2);
  }
  return [view.getUint16(at + 7), view.getUint16(at + 5)];
}

it("with nothing selected every page becomes a PNG of the resolution", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES, TARGET);
    assert.deepEqual(...(await page.desk(...DESK)));
    await page.click("Images");
    await page.reach("Resolution");
    await page.press("left");
    assert.equal(await page.settled(RESOLUTION, "72 DPI"), "72 DPI");
    const images = unzip(await page.download("Download images"));
    assert.deepEqual(
      [...images.keys()],
      [1, 2, 3, 4, 5].map((number) => `pages-${number}.png`).concat("target-1.png", "target-2.png"),
    );
    assert.deepEqual(sizeIn(images, "pages-1.png"), [792, 612]);
    assert.deepEqual(sizeIn(images, "pages-3.png"), [380, 280]);
    // It changed nothing, so the last step is the files' opening.
    await page.click("Undo");
    assert.deepEqual(...(await page.desk()));
  });
});

it("a resolution typed is the one used, and the slider shows it", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await page.click("Images");
    await page.fill("Resolution (DPI)", "601");
    const refused = `[document.activeElement.ariaInvalid ?? document.activeElement.getAttribute("aria-invalid"),
  [...document.querySelectorAll("button")].find((key) => nameOf(key) === "Download images").ariaDisabled]`;
    assert.deepEqual(await page.settled(refused, ["true", "true"]), ["true", "true"]);
    await page.fill("Resolution (DPI)", "144");
    assert.equal(await page.settled(RESOLUTION, "144 DPI"), "144 DPI");
    const images = unzip(await page.download("Download images"));
    assert.deepEqual(sizeIn(images, "pages-1.png"), [1584, 1224]);
    assert.deepEqual(sizeIn(images, "pages-3.png"), [760, 560]);
    // From between two stops an arrow goes to the next, and a value below the first can go up to it.
    await page.reach("Resolution");
    await page.press("right");
    assert.equal(await page.settled(RESOLUTION, "150 DPI"), "150 DPI");
    await page.fill("Resolution (DPI)", "50");
    assert.equal(await page.settled(RESOLUTION, "50 DPI"), "50 DPI");
    await page.sweep(stop(72), MIDDLE, MIDDLE);
    const typed =
      '[...document.querySelectorAll("input")].find((input) => nameOf(input) === "Resolution (DPI)")?.value';
    assert.equal(await page.settled(typed, "72"), "72");
  });
});

it("turned, blank and image pages are as large as they show", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const image = corpus("images", "c2-b8.png");
    await page.choose(PAGES, image);
    assert.deepEqual(...(await page.desk(PAGES_TRAY, ["c2-b8.pdf", "Page 1, c2-b8.png"])));
    await page.pick("pages.pdf", 1);
    await page.click("Rotate right");
    await page.press("escape");
    // As large as page 5, which shows 650 by 450 points.
    await page.click("Add blank page to pages.pdf");
    await page.click("Clear selection");
    await page.click("Images");
    await page.fill("Resolution (DPI)", "72");
    const images = unzip(await page.download("Download images"));
    assert.deepEqual(sizeIn(images, "pages-1.png"), [612, 792]);
    assert.deepEqual(sizeIn(images, "pages-6.png"), [650, 450]);
    // A pixel is a point.
    assert.deepEqual(sizeIn(images, "c2-b8-1.png"), pngSize(await readFile(image)));
  });
});

it("images of files whose names differ in case alone have names of their own", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    for (const name of ["a.pdf", "A.pdf"]) {
      await page.give(
        name,
        "const pdf = await Document.create();\nawait pdf.insertBlankPage({ height: 9, width: 9 });",
      );
    }
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    await page.click("Images");
    const names = [...unzip(await page.download("Download images")).keys()];
    // Some file systems hold but one of names that differ in case alone.
    assert.equal(new Set(names.map((name) => name.toLowerCase())).size, 2, names.join());
  });
});

it("only the selected pages become JPEGs, smaller at a lower quality", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES, TARGET);
    assert.deepEqual(...(await page.desk(...DESK)));
    await page.pick("pages.pdf", 1);
    await page.click("Images");
    await page.check("JPEG");
    await page.run(`await until("the stop", () => ${stop(300)});`);
    await page.sweep(stop(300), MIDDLE, MIDDLE);
    assert.equal(await page.settled(RESOLUTION, "300 DPI"), "300 DPI");
    const fine = await page.download("Download images");
    assert.deepEqual(jpegSize(fine), [3300, 2550]);
    await page.reach("Quality");
    for (let quality = 85; quality > 15; quality -= 1) {
      await page.press("left");
    }
    const coarse = await page.download("Download images");
    assert.deepEqual(jpegSize(coarse), [3300, 2550]);
    assert.ok(coarse.length < fine.length);

    await page.pick("pages.pdf", 3, "ctrlKey");
    await page.pick("target.pdf", 2, "ctrlKey");
    const images = unzip(await page.download("Download images"));
    assert.deepEqual([...images.keys()], ["pages-1.jpg", "pages-3.jpg", "target-2.jpg"]);
  });
});

it("images are named so that they sort, and their ZIP after its file", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give(
      "ten.pdf",
      `const pdf = await Document.create();
for (let index = 0; index < 10; index += 1) {
  await pdf.insertBlankPage({ height: 9, width: 9 });
}`,
    );
    await page.click("Images");
    const names = [...unzip(await page.download("Download images")).keys()];
    assert.deepEqual([names[0], names[9]], ["ten-01.png", "ten-10.png"]);
    assert.equal(await page.settled(`(${TOLD}).includes("ten-images.zip")`, true), true);
  });
});

it("one file that fails is named, and the images of the others are saved", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("pages", "page-stream.pdf"), TARGET);
    assert.deepEqual(...(await page.desk(["page-stream.pdf", "Page 1"], ["target.pdf", "Page 1", "Page 2"])));
    // Its page cannot be copied, as it is once the file is rebuilt.
    await page.click("Add blank page to page-stream.pdf");
    await page.click("Clear selection");
    await page.click("Images");
    const images = unzip(await page.download("Download images"));
    assert.deepEqual([...images.keys()], ["target-1.png", "target-2.png"]);
    const failed =
      'document.querySelector("[role=dialog] .panel-missed")?.textContent.includes("page-stream.pdf") ?? null';
    assert.equal(await page.settled(failed, true), true);
  });
});

it("the size of the images is said before, and one too large is refused", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await page.pick("pages.pdf", 1);
    await page.click("Images");
    // 792 by 612 points at 150 pixels per inch.
    assert.equal(await page.settled(`(${MAKES}).includes("1650 × 1275 pixels")`, true), true);
    await page.give(
      "huge.pdf",
      "const pdf = await Document.create();\nawait pdf.insertBlankPage({ height: 14400, width: 14400 });",
    );
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    await page.pick("huge.pdf", 1);
    await page.fill("Resolution (DPI)", "600");
    const refused = `(() => {
  const key = [...document.querySelectorAll("button")].find((found) => nameOf(found) === "Download images");
  return [key.ariaDisabled, document.getElementById(key.getAttribute("aria-describedby"))?.textContent.includes("huge.pdf")];
})()`;
    assert.deepEqual(await page.settled(refused, ["true", true]), ["true", true]);
    await page.fill("Resolution (DPI)", "10");
    assert.deepEqual(pngSize(await page.download("Download images")), [2000, 2000]);
  });
});

it("an image comes out in its own size, unless that is off", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const image = corpus("images", "c2-b8.png");
    await page.choose(image);
    await page.click("Images");
    assert.deepEqual(pngSize(await page.download("Download images")), pngSize(await readFile(image)));
    await page.click("Original image size", "switch");
    await page.fill("Resolution (DPI)", "144");
    const twice = pngSize(await readFile(image)).map((side) => 2 * side);
    assert.deepEqual(pngSize(await page.download("Download images")), twice);
  });
});
