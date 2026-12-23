import assert from "node:assert/strict";
import { it } from "node:test";
import { LIMIT, onTool, type ToolPage } from "./tool.mts";

const PAGE = { content: "", rotation: 0, size: [100, 100] };
/** The side in pixels at 150 DPI, the default, of an image 100 points wide, rounded up. */
const DOWNSAMPLED = 209;
const PRESSES = 40;
/** The type of an object stream, in a dictionary that is never compressed or packed (ISO 32000-2:2020, 7.5.7). */
const OBJECT_STREAM = /\/Type\s*\/ObjStm/u;

/** Opens noise.pdf: two pages 100 points wide, each a reddish noise image of 400 by 400 pixels, 288 DPI; gives its size in bytes. */
async function addNoise(page: ToolPage): Promise<number> {
  return await page.give(
    "noise.pdf",
    `const canvas = new OffscreenCanvas(400, 400);
const context = canvas.getContext("2d");
const image = context.createImageData(400, 400);
let state = 1;
for (let at = 0; at < image.data.length; at += 4) {
  state = (state * 48271) % 2147483647;
  image.data.set([128 + (state % 128), (state >> 8) % 128, (state >> 16) % 64, 255], at);
}
context.putImageData(image, 0, 0);
const png = new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer());
const pdf = await Document.create();
for (let index = 0; index < 2; index += 1) {
  const page = await pdf.insertBlankPage({ height: 100, width: 100 });
  await page.drawImage(await Source.fromBytes(png), null, null, { height: 100, width: 100 });
}`,
  );
}

/** Page script: the largest difference between the red, green and blue of a pixel of `pdf`'s page 1. */
const COLOURFULNESS = `const rendered = await Sink.inMemory();
await (await pdf.page({ index: 0 })).render(rendered);
const bitmap = await createImageBitmap(new Blob([await rendered.takeBytes()]));
const context = new OffscreenCanvas(bitmap.width, bitmap.height).getContext("2d");
context.drawImage(bitmap, 0, 0);
const { data } = context.getImageData(0, 0, bitmap.width, bitmap.height);
let most = 0;
for (let at = 0; at < data.length; at += 4) {
  const pixel = data.subarray(at, at + 3);
  most = Math.max(most, Math.max(...pixel) - Math.min(...pixel));
}
return most;`;

/** Page script: the widths of the images of `pdf`. */
const WIDTHS = `const widths = [];
for (let number = 1; number < 50; number += 1) {
  const object = await pdf.object({ id: { generation: 0, number } });
  if (object.includes("/Subtype /Image")) {
    widths.push(Number(/\\/Width (?<width>\\d+)/u.exec(object).groups.width));
  }
}
return widths;`;

async function size(page: ToolPage, name: string): Promise<number> {
  return (await page.download(`Download ${name}`)).length;
}

async function packed(page: ToolPage, name: string): Promise<boolean> {
  return OBJECT_STREAM.test(new TextDecoder("latin1").decode(await page.download(`Download ${name}`)));
}

it("images shrink with the quality and the resolution, and the pages stay", { timeout: LIMIT }, async () => {
  await onTool("#compress", async (page) => {
    const before = await addNoise(page);
    await page.click("Compress");
    const first = await size(page, "noise-compressed.pdf");
    assert.ok(first < before, `${first} bytes of ${before}`);
    const pages = (await page.pages("noise-compressed.pdf")).map((found) => ({ ...found, content: "" }));
    assert.deepEqual(pages, [PAGE, PAGE]);

    await page.reach("Image quality");
    for (let press = 0; press < PRESSES; press += 1) {
      await page.press("left");
    }
    await page.click("Compress");
    const second = await size(page, "noise-compressed (2).pdf");
    assert.ok(second < first, `${second} bytes of ${first}`);

    await page.reach("Downsample images");
    await page.press("space");
    await page.click("Compress");
    const widths = (await page.read("noise-compressed (3).pdf", WIDTHS)) as number[];
    assert.ok(widths.length > 0 && widths.every((width) => width <= DOWNSAMPLED), `${widths}`);
  });
});

it("grayscale leaves no colour", { timeout: LIMIT }, async () => {
  await onTool("#compress", async (page) => {
    await addNoise(page);
    await page.click("Compress");
    assert.ok(((await page.read("noise-compressed.pdf", COLOURFULNESS)) as number) > 0);
    await page.reach("Grayscale");
    await page.press("space");
    await page.click("Compress");
    assert.equal(await page.read("noise-compressed (2).pdf", COLOURFULNESS), 0);
  });
});

it("objects are packed into streams unless that is off", { timeout: LIMIT }, async () => {
  await onTool("#compress", async (page) => {
    await addNoise(page);
    await page.click("Compress");
    assert.equal(await packed(page, "noise-compressed.pdf"), true);
    await page.reach("Pack objects into streams");
    await page.press("space");
    await page.click("Compress");
    assert.equal(await packed(page, "noise-compressed (2).pdf"), false);
  });
});
