import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, LIMIT, onTool, type ToolPage } from "./tool.mts";

// Of tests/corpus-generators/jpeg.py and png.py: 13 by 9 pixels; 6 by 4 turned a quarter by Exif; 9 by 6.
const WIDE = corpus("images", "baseline-rgb.jpg");
const TURNED = corpus("images", "orientation-6.jpg");
const PNG = corpus("images", "c2-b8.png");

/** The operands of a content stream's first `cm`. */
const MATRIX = /[-\d. ]+(?= cm)/u;

function rounded(value: number): number {
  return Math.round(value * 10) / 10;
}

/** `points` to a tenth of a millimetre. */
function millimetres(points: number): number {
  return rounded((points / 72) * 25.4);
}

async function images(page: ToolPage, names: readonly string[]): Promise<unknown> {
  return await page.settled(
    `[...document.querySelectorAll("[role=option]")].map((image) =>
  image.querySelector("img")?.naturalWidth > 0 ? nameOf(image) : null)`,
    names,
  );
}

it("each image becomes a page of its size as shown, in the order arranged", { timeout: LIMIT }, async () => {
  await onTool("#from-images", async (page) => {
    await page.choose(WIDE, TURNED);
    assert.deepEqual(await images(page, ["baseline-rgb.jpg", "orientation-6.jpg"]), [
      "baseline-rgb.jpg",
      "orientation-6.jpg",
    ]);
    await page.reach("baseline-rgb.jpg");
    await page.press("enter");
    await page.press("down");
    await page.press("enter");
    // An image added later goes last.
    await page.choose(PNG);
    const names = ["orientation-6.jpg", "baseline-rgb.jpg", "c2-b8.png"];
    assert.deepEqual(await images(page, names), names);
    await page.click("Make PDF");
    const sizes = (await page.pages("images.pdf")).map(({ size }) => size);
    assert.deepEqual(sizes, [
      [4, 6],
      [13, 9],
      [9, 6],
    ]);
  });
});

it("on paper, an image fills the middle of a page turned as it is, inside the margin", { timeout: LIMIT }, async () => {
  await onTool("#from-images", async (page) => {
    await page.choose(WIDE, TURNED);
    await page.check("A4");
    await page.fill("Margin in millimetres", "10");
    await page.click("Make PDF");
    const [wide, tall] = await page.pages("images.pdf");
    assert.deepEqual(wide?.size.map(millimetres), [297, 210]);
    assert.deepEqual(tall?.size.map(millimetres), [210, 297]);
    // As high as the page without its margins, and 13 by 9: scaled and moved by its matrix (ISO 32000-2:2020, 8.3.4).
    const width = (190 * 13) / 9;
    const [matrix = ""] = MATRIX.exec(wide?.content ?? "") ?? [];
    assert.deepEqual(
      matrix.trim().split(" ").map(Number).map(millimetres),
      [width, 0, 0, 190, (297 - width) / 2, 10].map(rounded),
    );
  });
});
