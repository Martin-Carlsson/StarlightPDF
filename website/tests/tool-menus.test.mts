// The menus of pages and files, the clipboard, and selecting with a box.
import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, inTray, LIMIT, onTool, pageOf } from "./tool.mts";

const TARGET = corpus("insert", "target.pdf");
const LINKS = corpus("insert", "links.pdf");
const FORM = corpus("split", "form-fields.pdf");
const TWO = ["target.pdf", "Page 1", "Page 2"];
const THREE = ["links.pdf", "Page 1", "Page 2", "Page 3"];
const FORMS = ["form-fields.pdf", "Page 1", "Page 2"];
const CHOSEN = `[...document.querySelectorAll("[role=option][aria-selected=true]")].map((page) =>
  nameOf(page.closest(".tray")) + " " + nameOf(page))`;
const FOCUSED = "nameOf(document.activeElement)";
/** Page expression: the items of the open menu, and whether each can be chosen. */
const ITEMS = `[...document.querySelectorAll("[role=menu] [role^=menuitem]")].filter((item) => item.checkVisibility())
  .map((item) => [item.querySelector(".item-label").innerText, item.ariaDisabled !== "true"])`;
/** A PNG of one pixel, in Base64. */
const DOT = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAAAAAA6fptVAAAACklEQVR4nGNgAAAAAgABSK+kcQAAAABJRU5ErkJggg==";

it("a right-click on a page has a menu for it, or for the selection it is in", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS, TARGET);
    assert.deepEqual(...(await page.desk(THREE, TWO)));
    await page.pick("links.pdf", 1);
    await page.rightClick(pageOf("target.pdf", 2));
    const items = [
      "Open",
      "Rotate left",
      "Rotate right",
      "Duplicate",
      "Cut",
      "Copy",
      "Paste",
      "Delete",
      "Extract",
      "Move to",
    ];
    const expected = items.map((name) => [name, name !== "Paste"]);
    assert.deepEqual(await page.settled(ITEMS, expected), expected);
    // It is on that page, and so are its actions.
    assert.deepEqual(await page.settled(CHOSEN, ["target.pdf Page 2"]), ["target.pdf Page 2"]);
    await page.click("Rotate right", "menuitem");
    assert.deepEqual(...(await page.desk(THREE, ["target.pdf", "Page 1", "Page 2, turned 90°"])));
    await page.pick("links.pdf", 1);
    await page.pick("links.pdf", 2, "ctrlKey");
    await page.rightClick(pageOf("links.pdf", 1));
    await page.click("Delete", "menuitem");
    const left = [
      ["links.pdf", "Page 1, page 3 of links.pdf"],
      ["target.pdf", "Page 1", "Page 2, turned 90°"],
    ] as const;
    assert.deepEqual(...(await page.desk(...left)));
    // The same by keyboard.
    await page.reach("Page 1, page 3 of links.pdf");
    // What the menu key does, which a Mac has not.
    await page.run(`document.activeElement.dispatchEvent(
  new PointerEvent("contextmenu", { bubbles: true, cancelable: true }),
);`);
    await page.press("down");
    await page.reach("Move to", "down");
    await page.press("right");
    await page.reach("End of target.pdf", "down");
    await page.press("enter");
    assert.deepEqual(
      ...(await page.desk(["target.pdf", "Page 1", "Page 2, turned 90°", "Page 3, page 3 of links.pdf"])),
    );
    assert.equal(await page.settled(FOCUSED, "Page 3, page 3 of links.pdf"), "Page 3, page 3 of links.pdf");
  });
});

it("a right-click on a file's header has its menu, from which it is renamed too", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS, TARGET);
    assert.deepEqual(...(await page.desk(THREE, TWO)));
    await page.click("More for target.pdf");
    const own = (await page.run(
      `await until("the menu", () => document.querySelector("[role=menu]"));\nreturn ${ITEMS};`,
    )) as unknown[];
    await page.press("escape");
    assert.equal(await page.settled('document.querySelector("[role=menu]")', null), null);
    await page.rightClick(inTray("target.pdf", ".tray-readout"));
    assert.deepEqual(await page.settled(ITEMS, own), own);
    await page.click("Rename", "menuitem");
    await page.run('await until("the input", () => document.activeElement.matches("input"));');
    await page.type("other");
    await page.press("enter");
    assert.deepEqual(...(await page.desk(THREE, ["other.pdf", "Page 1", "Page 2"])));
    await page.click("More for other.pdf");
    await page.run('(await named("menuitem", "Download")).focus();');
    const status = `document.querySelector(".display-status").textContent.includes("Saved other.pdf")`;
    await page.press("enter");
    assert.equal(await page.settled(status, true), true);
  });
});

it("a box dragged over empty space selects the pages it touches, with Shift more", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS, TARGET);
    assert.deepEqual(...(await page.desk(THREE, TWO)));
    const strip = inTray("links.pdf", ".strip");
    // From right of its pages, over the third to the middle of the second.
    const to = (await page.run(`const strip = ${strip}.getBoundingClientRect();
const second = ${pageOf("links.pdf", 2)}.getBoundingClientRect();
return (second.x + second.width / 2 - strip.x) / strip.width;`)) as number;
    await page.sweep(strip, { x: 0.9, y: 0.9 }, { x: to, y: 0.3 });
    const two = ["links.pdf Page 2", "links.pdf Page 3"];
    assert.deepEqual(await page.settled(CHOSEN, two), two);
    // A click on empty space, in a tray or below them, selects none.
    for (const [place, at] of [
      [strip, { x: 0.9, y: 0.9 }],
      ["document.documentElement", { x: 0.5, y: 0.99 }],
    ] as const) {
      await page.pick("links.pdf", 1);
      await page.sweep(place, at, at);
      assert.deepEqual(await page.settled(CHOSEN, []), [], place);
    }
  });
});

it("a phone has cut, copy and paste among all keys", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(390, 844);
    await page.choose(LINKS, TARGET);
    assert.deepEqual(...(await page.desk(THREE, TWO)));
    await page.pick("links.pdf", 1);
    await page.click("More");
    await page.click("Cut");
    const cut = ["links.pdf", "Page 1, page 2 of links.pdf", "Page 2, page 3 of links.pdf"];
    assert.deepEqual(...(await page.desk(cut, TWO)));
    await page.pick("target.pdf", 1);
    await page.click("More");
    await page.click("Paste");
    const pasted = ["target.pdf", "Page 1", "Page 2, page 1 of links.pdf", "Page 3, page 2 of target.pdf"];
    assert.deepEqual(...(await page.desk(cut, pasted)));
    const chosen = ["target.pdf Page 2, page 1 of links.pdf"];
    assert.deepEqual(await page.settled(CHOSEN, chosen), chosen);
  });
});

it("a picture pasted from elsewhere is added, beside the page with the focus", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const paste = `const data = new DataTransfer();
data.items.add(new File([Uint8Array.fromBase64("${DOT}")], "image.png", { type: "image/png" }));
document.activeElement.dispatchEvent(new ClipboardEvent("paste", { bubbles: true, cancelable: true, clipboardData: data }));`;
    await page.run(paste);
    const image = ["image.pdf", "Page 1, image.png"];
    assert.deepEqual(...(await page.desk(image)));
    await page.choose(FORM);
    assert.deepEqual(...(await page.desk(image, FORMS)));
    await page.pick("form-fields.pdf", 1);
    // Newer than the pages copied here.
    await page.shortcut("c");
    await page.run(paste);
    const joined = ["form-fields.pdf", "Page 1", "Page 2, image.png", "Page 3, page 2 of form-fields.pdf"];
    assert.deepEqual(...(await page.desk(image, joined)));
  });
});
