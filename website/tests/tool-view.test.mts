// Thumbnails.
import assert from "node:assert/strict";
import { it } from "node:test";
import { ADD_PHOTOS, corpus, inTray, LIMIT, NEVER_IDLE, onTool, photos } from "./tool.mts";

/** Five pages (tests/corpus-generators/split.py), told apart by their shape as displayed. */
const PAGES = corpus("split", "pages.pdf");
const FIVE = ["pages.pdf", "Page 1", "Page 2", "Page 3", "Page 4", "Page 5"];
const SHAPES = [792 / 612, 590 / 770, 380 / 280, 420 / 595, 650 / 450].map(rounded);
const LONG = 500;
/** More than the window has room for, far fewer than there are. */
const FEW = 60;

function rounded(ratio: number): number {
  return Math.round(ratio * 10) / 10;
}

/** Page expression: the shape of the image `found` gives, once loaded, if it is `least` pixels long. */
function shape(found: string, least = 1): string {
  return `[${found}].map((image) =>
  Math.max(image?.naturalWidth ?? 0, image?.naturalHeight ?? 0) >= ${least}
    ? Math.round((image.naturalWidth / image.naturalHeight) * 10) / 10 : null)[0]`;
}

/** Page expression: whether all of the image `found` gives is on its paper. */
function inside(found: string): string {
  return `[${found}].map((image) => {
  const inner = image.getBoundingClientRect();
  const outer = image.closest(".paper").getBoundingClientRect();
  return inner.width > 0 &&
    [inner.left - outer.left, inner.top - outer.top, outer.right - inner.right, outer.bottom - inner.bottom]
      .every((room) => room > -1);
})[0]`;
}

it("the images of a file go once no undo or redo leads back to it", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(`globalThis.kept = new Set();
const { createObjectURL, revokeObjectURL } = URL;
URL.createObjectURL = (blob) => {
  const url = createObjectURL.call(URL, blob);
  globalThis.kept.add(url);
  return url;
};
URL.revokeObjectURL = (url) => {
  globalThis.kept.delete(url);
  revokeObjectURL.call(URL, url);
};`);
    await page.choose(PAGES);
    assert.deepEqual(...(await page.desk(FIVE)));
    assert.equal(await page.settled("globalThis.kept.size", 5), 5);
    await page.click("Undo");
    assert.deepEqual(...(await page.desk()));
    await page.choose(corpus("insert", "target.pdf"));
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1", "Page 2"])));
    assert.equal(await page.settled("globalThis.kept.size", 2), 2);
  });
});

it("a page turned shows whole on the desk", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PAGES);
    await page.pick("pages.pdf", 1);
    await page.click("Rotate right");
    const small = inTray("pages.pdf", "[role=option]:first-child img");
    assert.equal(await page.settled(shape(small), SHAPES[0]), SHAPES[0]);
    assert.equal(await page.settled(inside(small), true), true);
  });
});

it("of a long file only the pages near the screen are rendered", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(`const { prototype } = globalThis.starlightpdf.Page;
const { render } = prototype;
globalThis.renders = 0;
prototype.render = function (...options) {
  globalThis.renders += 1;
  return render.apply(this, options);
};`);
    await page.give(
      "long.pdf",
      `const pdf = await Document.create();
for (let index = 0; index < ${LONG}; index += 1) {
  await pdf.insertBlankPage({ height: 100, width: index === ${LONG - 1} ? 200 : 100 });
}`,
    );
    await page.run(`await until("a page", () => ${inTray("long.pdf", "img")});`);
    await page.reach("Page 1");
    await page.press("end");
    const last = inTray("long.pdf", "[role=option]:last-child img");
    assert.equal(await page.settled(shape(last), 2), 2);
    const renders = (await page.run("return globalThis.renders;")) as number;
    assert.ok(renders < FEW, `${renders} renders`);
  });
});

it("six large images show their thumbnails on a page that is never idle", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(photos(6));
    await page.run(NEVER_IDLE);
    await page.run(ADD_PHOTOS);
    // 4 to 3, as the files.
    const shown = `[...document.querySelectorAll("[role=option]")].map((found) => found.querySelector("img")).map((image) =>
  image?.complete && image.checkVisibility() ? Math.round((300 * image.naturalWidth) / image.naturalHeight) : null)`;
    const all = Array.from({ length: 6 }, () => 400);
    assert.deepEqual(await page.settled(shown, all), all);
    await page.run(
      'await Promise.all([...document.querySelectorAll("[role=option] img")].map((image) => image.decode()));',
    );
  });
});
