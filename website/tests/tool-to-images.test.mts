import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, LIMIT, onTool } from "./tool.mts";

/** Five pages (tests/corpus-generators/split.py); page 1 shows 792 by 612 points, page 3 380 by 280. */
const PAGES = corpus("split", "pages.pdf");

/** The width and height in a PNG's IHDR (W3C PNG, 11.2.1). */
function pngSize(bytes: Uint8Array): number[] {
  const view = new DataView(bytes.buffer, bytes.byteOffset);
  return [view.getUint32(16), view.getUint32(20)];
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

it("each page becomes a PNG of the resolution typed", { timeout: LIMIT }, async () => {
  await onTool("#to-images", async (page) => {
    await page.choose(PAGES);
    await page.fill("Pixels per inch", "144");
    await page.click("Make images");
    const names = ["pages-1.png", "pages-2.png", "pages-3.png", "pages-4.png", "pages-5.png"];
    assert.deepEqual(await page.tray("output", names), names);
    assert.deepEqual(pngSize(await page.download("Download pages-1.png")), [1584, 1224]);
    assert.deepEqual(pngSize(await page.download("Download pages-3.png")), [760, 560]);
  });
});

it("the pages chosen become JPEGs, smaller at a lower quality", { timeout: LIMIT }, async () => {
  await onTool("#to-images", async (page) => {
    await page.choose(PAGES);
    await page.check("JPEG");
    await page.check("300");
    await page.fill("Pages", "3, 1-1, 3");
    const picked =
      '[...document.querySelectorAll("[data-picked]")].map((page) => page.querySelector("button + *").textContent)';
    assert.deepEqual(await page.settled(picked, ["1", "3"]), ["1", "3"]);
    await page.click("Make images");
    assert.deepEqual(await page.tray("output", ["pages-3.jpg", "pages-1.jpg"]), ["pages-3.jpg", "pages-1.jpg"]);
    const fine = await page.download("Download pages-1.jpg");
    assert.deepEqual(jpegSize(fine), [3300, 2550]);
    await page.reach("Quality");
    for (let quality = 85; quality > 15; quality -= 1) {
      await page.press("left");
    }
    await page.click("Make images");
    const names = ["pages-3.jpg", "pages-1.jpg", "pages-3 (2).jpg", "pages-1 (2).jpg"];
    assert.deepEqual(await page.tray("output", names), names);
    const coarse = await page.download("Download pages-1 (2).jpg");
    assert.deepEqual(jpegSize(coarse), [3300, 2550]);
    assert.ok(coarse.length < fine.length);
  });
});
