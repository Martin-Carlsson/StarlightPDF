// Thumbnails and the viewer they open.
import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, LIMIT, onTool } from "./tool.mts";

/** Five pages (tests/corpus-generators/split.py), told apart by their shape as displayed. */
const PAGES = corpus("split", "pages.pdf");
const SHAPES = [792 / 612, 590 / 770, 380 / 280, 420 / 595, 650 / 450].map(rounded);
/** Opens with the password `user`; its page is 612 by 792 points. */
const ENCRYPTED = corpus("encryption", "r4-aes-128.pdf");
const LONG = 500;
/** More than the window has room for, far fewer than there are. */
const FEW = 60;
const DIALOG = 'document.querySelector("[role=dialog]") !== null';
const FOCUSED = "nameOf(document.activeElement)";
const VIEWED = "[role=dialog] img";

function rounded(ratio: number): number {
  return Math.round(ratio * 10) / 10;
}

/** Page expression: the shape of the image `selector` finds, once loaded, if it is `least` pixels long. */
function shape(selector: string, least = 1): string {
  return `[document.querySelector(${JSON.stringify(selector)})].map((image) =>
  Math.max(image?.naturalWidth ?? 0, image?.naturalHeight ?? 0) >= ${least}
    ? Math.round((image.naturalWidth / image.naturalHeight) * 10) / 10 : null)[0]`;
}

it("inputs and results show their first page until removed", { timeout: LIMIT }, async () => {
  await onTool("#split", async (page) => {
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
    assert.equal(await page.settled(shape("[aria-label='View pages.pdf'] img"), SHAPES[0]), SHAPES[0]);
    await page.fill("Pages per file", "2");
    await page.click("Split");
    assert.equal(await page.settled(shape("[aria-label='View pages-2.pdf'] img"), SHAPES[2]), SHAPES[2]);
    assert.equal(await page.run("return globalThis.kept.size > 0;"), true);
    for (const key of ["Remove pages", "Discard pages-1", "Discard pages-2", "Discard pages-3"]) {
      await page.click(`${key}.pdf`);
    }
    assert.equal(await page.settled("globalThis.kept.size", 0), 0);
  });
});

it("a file without pages offers no view", { timeout: LIMIT }, async () => {
  await onTool("#compress", async (page) => {
    await page.choose(corpus("page-count", "empty-tree.pdf"));
    assert.deepEqual(await page.tray("input", ["empty-tree.pdf"]), ["empty-tree.pdf"]);
    const views = `document.querySelectorAll("[aria-label^='View ']").length`;
    assert.equal(await page.settled(views, 0), 0);
  });
});

it("the viewer turns pages by keyboard, sharper than a thumbnail, and gives the focus back", {
  timeout: LIMIT,
}, async () => {
  await onTool("#split", async (page) => {
    await page.choose(PAGES);
    await page.reach("View pages.pdf");
    await page.press("enter");
    const large = shape(VIEWED, 500);
    assert.equal(await page.settled(large, SHAPES[0]), SHAPES[0]);
    await page.press("right");
    assert.equal(await page.settled(large, SHAPES[1]), SHAPES[1]);
    await page.reach("Next page");
    await page.press("enter");
    assert.equal(await page.settled(large, SHAPES[2]), SHAPES[2]);
    await page.press("end");
    assert.equal(await page.settled(large, SHAPES[4]), SHAPES[4]);
    await page.press("escape");
    assert.equal(await page.settled(DIALOG, false), false);
    assert.equal(await page.settled(FOCUSED, "View pages.pdf"), "View pages.pdf");
  });
});

it("the viewer shows all of a page turned", { timeout: LIMIT }, async () => {
  await onTool("#organize", async (page) => {
    await page.choose(PAGES);
    await page.click("pages.pdf page 1", "option");
    await page.click("Rotate right");
    await page.click("View");
    assert.equal(await page.settled(shape(VIEWED, 500), SHAPES[0]), SHAPES[0]);
    const inside = `[document.querySelector(${JSON.stringify(VIEWED)})].map((image) => {
  const inner = image.getBoundingClientRect();
  const outer = image.parentElement.getBoundingClientRect();
  return [inner.left - outer.left, inner.top - outer.top, outer.right - inner.right, outer.bottom - inner.bottom]
    .every((room) => room > -1);
})[0]`;
    assert.equal(await page.settled(inside, true), true);
    await page.press("escape");
    assert.equal(await page.settled(DIALOG, false), false);
    await page.doubleClick("pages.pdf page 4");
    assert.equal(await page.settled(shape(VIEWED, 500), SHAPES[3]), SHAPES[3]);
  });
});

it("a result that keeps its password shows its page without asking", { timeout: LIMIT }, async () => {
  await onTool("#compress", async (page) => {
    await page.choose(ENCRYPTED);
    await page.fill("Password", "user");
    await page.press("enter");
    await page.click("Compress");
    const upright = rounded(612 / 792);
    const image = "[aria-label='View r4-aes-128-compressed.pdf'] img";
    assert.equal(await page.settled(shape(image), upright), upright);
    assert.equal(await page.run(`return ${DIALOG};`), false);
  });
});

const REDACT = `(await named("button", "Add box")).click();
await until("a box", () => document.querySelector("[aria-label^='Remove box']"));
(await named("button", "Apply")).click();
(await until("a question", () => document.querySelector("[role=alertdialog] button:last-of-type"))).click();`;

for (const [tool, made, start] of [
  ["metadata", "edited", '(await named("button", "Save")).click();'],
  ["redact", "redacted", REDACT],
] as const) {
  it(`what ${tool} makes shows its page though another file was picked meanwhile`, { timeout: LIMIT }, async () => {
    await onTool(`#${tool}`, async (page) => {
      await page.choose(ENCRYPTED, PAGES);
      await page.fill("Password", "user");
      await page.press("enter");
      assert.deepEqual(await page.tray("input", ["r4-aes-128.pdf", "pages.pdf"]), ["r4-aes-128.pdf", "pages.pdf"]);
      // Holds the result until released.
      await page.run(`const held = Promise.withResolvers();
globalThis.release = held.resolve;
const { prototype } = globalThis.starlightpdf.Document;
const { save } = prototype;
prototype.save = async function (...given) {
  globalThis.saving = true;
  await held.promise;
  return save.apply(this, given);
};
${start}
await until("a save", () => globalThis.saving);
const picker = "[role=tabpanel]:not([hidden]) [role=combobox]";
document.querySelector(picker).click();
(await named("option", "pages.pdf")).click();
await until("the other file", () => document.querySelector(picker).textContent.includes("pages.pdf"));
globalThis.release();`);
      const upright = rounded(612 / 792);
      const image = `[aria-label='View r4-aes-128-${made}.pdf'] img`;
      assert.equal(await page.settled(shape(image), upright), upright);
    });
  });
}

it("of a long file only the pages near the screen are rendered", { timeout: LIMIT }, async () => {
  await onTool("#split", async (page) => {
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
    for (const tool of ["Split", "Organize"]) {
      await page.click(tool, "tab");
      await page.run(`await until("a page", () =>
  [...document.querySelectorAll("main [role=tabpanel] img")].some((image) => image.checkVisibility()));`);
    }
    await page.click("Split", "tab");
    await page.reach("Page 1, File 1 starts");
    await page.press("end");
    assert.equal(await page.settled(shape(`[data-index="${LONG - 1}"] img`), 2), 2);
    const renders = (await page.run("return globalThis.renders;")) as number;
    assert.ok(renders < FEW, `${renders} renders`);
  });
});
