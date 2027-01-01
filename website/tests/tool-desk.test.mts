// The files on the desk: opening, selecting, moving and changing their pages, and undoing it.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { it } from "node:test";
import { corpus, inTray, LIMIT, onTool, pageOf } from "./tool.mts";

const TARGET = corpus("insert", "target.pdf");
const LINKS = corpus("insert", "links.pdf");
const FORM = corpus("split", "form-fields.pdf");
/** Opens with the password `user`. */
const ENCRYPTED = corpus("encryption", "r4-aes-128.pdf");
const ALSO_ENCRYPTED = corpus("encryption", "r4-rc4-128.pdf");
const JPEG = corpus("images", "baseline-rgb.jpg");
const PNG = corpus("images", "c2-b8.png");
const NO_PDF = corpus("..", "corpus-generators", "insert.py");

const TWO = ["target.pdf", "Page 1", "Page 2"];
const THREE = ["links.pdf", "Page 1", "Page 2", "Page 3"];
const FORMS = ["form-fields.pdf", "Page 1", "Page 2"];

const CHOSEN = `[...document.querySelectorAll("[role=option][aria-selected=true]")].map((page) =>
  nameOf(page.closest(".tray")) + " " + nameOf(page))`;
const FOCUSED = "nameOf(document.activeElement)";
const DIALOG = 'document.querySelector("[role=dialog]") !== null';
const ASKED = 'document.querySelector("[role=dialog] p")?.textContent ?? null';
const FAILED = `[...document.querySelectorAll("[data-slot=toast-title]")].map((title) => title.textContent.trim())`;
const NEW_FILE = 'document.querySelector(".new-file")';

it("PDFs open as a file each, and images picked together as one", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const images = ["images.pdf", "Page 1, baseline-rgb.jpg", "Page 2, c2-b8.png"];
    await page.choose(TARGET, JPEG, LINKS, PNG);
    assert.deepEqual(...(await page.desk(TWO, images, THREE)));
    // All as one step.
    await page.click("Undo");
    assert.deepEqual(...(await page.desk()));
  });
});

it("dropped on a file's pages, images join it and PDFs do not; its end takes both", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.drop([TARGET]);
    assert.deepEqual(...(await page.desk(TWO)));
    await page.drop([PNG, LINKS], pageOf("target.pdf", 1));
    const joined = ["target.pdf", "Page 1", "Page 2, c2-b8.png", "Page 3, page 2 of target.pdf"];
    assert.deepEqual(...(await page.desk(joined, THREE)));
    // As one step.
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(TWO)));
    await page.click("Redo");
    assert.deepEqual(...(await page.desk(joined, THREE)));
    await page.drop([FORM], inTray("target.pdf", "[data-end] button"));
    assert.deepEqual(
      ...(await page.desk(
        [...joined, "Page 4, page 1 of form-fields.pdf", "Page 5, page 2 of form-fields.pdf"],
        THREE,
      )),
    );
  });
});

it("files let go of as something else comes under them are taken, not opened by the browser", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    // Chrome then tells the page of no dragover there, only of a dragenter.
    await page.dragOver([LINKS], pageOf("target.pdf", 1));
    await page.letGo([LINKS], pageOf("target.pdf", 2));
    assert.deepEqual(...(await page.desk(TWO, THREE)));
  });
});

it("clicks select a page, a range or one more, over files too", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, LINKS);
    assert.deepEqual(...(await page.desk(TWO, THREE)));
    await page.pick("target.pdf", 1);
    await page.pick("target.pdf", 2);
    assert.deepEqual(await page.settled(CHOSEN, ["target.pdf Page 2"]), ["target.pdf Page 2"]);
    await page.pick("links.pdf", 2, "shiftKey");
    const range = ["target.pdf Page 2", "links.pdf Page 1", "links.pdf Page 2"];
    assert.deepEqual(await page.settled(CHOSEN, range), range);
    await page.pick("links.pdf", 1, "ctrlKey");
    const rest = ["target.pdf Page 2", "links.pdf Page 2"];
    assert.deepEqual(await page.settled(CHOSEN, rest), rest);
    await page.press("escape");
    assert.deepEqual(await page.settled(CHOSEN, []), []);
    await page.click("Select target.pdf", "checkbox");
    const file = ["target.pdf Page 1", "target.pdf Page 2"];
    assert.deepEqual(await page.settled(CHOSEN, file), file);
  });
});

it("a page drags to another place in its file", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    assert.deepEqual(...(await page.desk(THREE)));
    await page.drag(pageOf("links.pdf", 1), pageOf("links.pdf", 2), { x: 0.9, y: 0.5 });
    assert.deepEqual(
      ...(await page.desk(["links.pdf", "Page 1, page 2 of links.pdf", "Page 2, page 1 of links.pdf", "Page 3"])),
    );
    // It keeps the focus, also once it is back.
    assert.equal(await page.settled(FOCUSED, "Page 2, page 1 of links.pdf"), "Page 2, page 1 of links.pdf");
    await page.shortcut("z");
    assert.equal(await page.settled(FOCUSED, "Page 1"), "Page 1");
    await page.shortcut("Z");
    // Let go where it is, or given up on, it stays.
    await page.drag(pageOf("links.pdf", 1), pageOf("links.pdf", 1), { x: 0.9, y: 0.9 });
    await page.carry(pageOf("links.pdf", 1), pageOf("links.pdf", 3), { x: 0.9, y: 0.5 });
    await page.press("escape");
    assert.equal(await page.settled('document.querySelector("[data-drag-preview]")', null), null);
    assert.deepEqual(
      ...(await page.desk(["links.pdf", "Page 1, page 2 of links.pdf", "Page 2, page 1 of links.pdf", "Page 3"])),
    );
  });
});

it("selected pages drag together, from several files, into another", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, LINKS, FORM);
    assert.deepEqual(...(await page.desk(TWO, THREE, FORMS)));
    await page.pick("target.pdf", 2);
    await page.pick("links.pdf", 1, "ctrlKey");
    await page.drag(pageOf("links.pdf", 1), pageOf("form-fields.pdf", 2), { x: 0.1, y: 0.5 });
    assert.deepEqual(
      ...(await page.desk(
        ["target.pdf", "Page 1"],
        ["links.pdf", "Page 1, page 2 of links.pdf", "Page 2, page 3 of links.pdf"],
        [
          "form-fields.pdf",
          "Page 1",
          "Page 2, page 2 of target.pdf",
          "Page 3, page 1 of links.pdf",
          "Page 4, page 2 of form-fields.pdf",
        ],
      )),
    );
    // Onto the end; the file left empty goes.
    await page.pick("target.pdf", 1);
    await page.drag(pageOf("target.pdf", 1), inTray("links.pdf", "[data-end]"));
    await page.click("Undo");
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(TWO, THREE, FORMS)));
  });
});

it("pages dropped below the files become a new one", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    assert.deepEqual(...(await page.desk(THREE)));
    await page.drag(pageOf("links.pdf", 2), NEW_FILE);
    assert.deepEqual(
      ...(await page.desk(
        ["links.pdf", "Page 1", "Page 2, page 3 of links.pdf"],
        ["links (2).pdf", "Page 1, page 2 of links.pdf"],
      )),
    );
  });
});

it("the area for a new file picks files too, by mouse and by keyboard", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    assert.deepEqual(...(await page.desk(THREE)));
    // Instead of the browser's own window, which a test cannot use.
    await page.run(`globalThis.asked = 0;
document.addEventListener("click", (event) => {
  if (event.target.matches("input[type=file]")) {
    event.preventDefault();
    globalThis.asked += 1;
  }
}, true);`);
    // Asked for the end of a file before, it is for a new one now.
    await page.click("Add files to links.pdf");
    assert.equal(await page.settled("globalThis.asked", 1), 1);
    await page.sweep(NEW_FILE, { x: 0.1, y: 0.5 }, { x: 0.1, y: 0.5 });
    assert.equal(await page.settled("globalThis.asked", 2), 2);
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(THREE, TWO)));
    await page.reach("Drop pages here to make a new file, or click to add files");
    await page.press("enter");
    await page.press("space");
    assert.equal(await page.settled("globalThis.asked", 4), 4);
    assert.equal(await page.run('return document.querySelectorAll("input[type=file]").length;'), 1);
  });
});

it("a drag scrolls a long strip, and the page under it", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give(
      "long.pdf",
      `const pdf = await Document.create();
for (let index = 0; index < 30; index += 1) {
  await pdf.insertBlankPage({ height: 100, width: 100 });
}`,
    );
    await page.run('await until("the pages", () => document.querySelectorAll("[role=option]").length === 30);');
    const strip = inTray("long.pdf", ".strip");
    await page.carry(pageOf("long.pdf", 1), strip, { x: 0.99, y: 0.5 });
    const ended = `[${strip}].map((strip) => strip.scrollLeft + strip.clientWidth >= strip.scrollWidth - 1)[0]`;
    assert.equal(await page.settled(ended, true), true);
    await page.press("escape");
  });
});

it("a file drags before another, or onto it to append its pages", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, LINKS, FORM);
    assert.deepEqual(...(await page.desk(TWO, THREE, FORMS)));
    await page.drag(inTray("form-fields.pdf", ".tray-grip"), inTray("target.pdf", ".tray-header"), { x: 0.5, y: 0.2 });
    assert.deepEqual(...(await page.desk(FORMS, TWO, THREE)));
    await page.drag(inTray("target.pdf", ".tray-grip"), pageOf("links.pdf", 3));
    const appended = [...THREE, "Page 4, page 1 of target.pdf", "Page 5, page 2 of target.pdf"];
    assert.deepEqual(...(await page.desk(FORMS, appended)));
    await page.click("More for links.pdf");
    await page.click("Move up", "menuitem");
    assert.deepEqual(...(await page.desk(appended, FORMS)));
  });
});

it("pages move between files by keyboard alone", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS, TARGET);
    assert.deepEqual(...(await page.desk(THREE, TWO)));
    await page.reach("Page 1");
    await page.pressShifted("right");
    assert.deepEqual(await page.settled(CHOSEN, ["links.pdf Page 1", "links.pdf Page 2"]), [
      "links.pdf Page 1",
      "links.pdf Page 2",
    ]);
    await page.shortcut("x");
    assert.deepEqual(...(await page.desk(["links.pdf", "Page 1, page 3 of links.pdf"], TWO)));
    // The focus is on the page after those cut.
    assert.equal(await page.settled(FOCUSED, "Page 1, page 3 of links.pdf"), "Page 1, page 3 of links.pdf");
    await page.press("down");
    await page.shortcut("v");
    const pasted = [
      "target.pdf",
      "Page 1",
      "Page 2, page 1 of links.pdf",
      "Page 3, page 2 of links.pdf",
      "Page 4, page 2 of target.pdf",
    ];
    assert.deepEqual(...(await page.desk(["links.pdf", "Page 1, page 3 of links.pdf"], pasted)));
    // Pasted pages are selected, and copies: pasting again goes after them.
    await page.reach("Add files");
    await page.reach("Move to", "right");
    await page.press("enter");
    await page.reach("End of links.pdf", "down");
    await page.press("enter");
    assert.deepEqual(
      ...(await page.desk(
        ["links.pdf", "Page 1, page 3 of links.pdf", "Page 2, page 1 of links.pdf", "Page 3, page 2 of links.pdf"],
        TWO,
      )),
    );
    await page.shortcut("c");
    await page.press("escape");
    await page.shortcut("a");
    await page.press("delete");
    assert.deepEqual(...(await page.desk()));
    await page.shortcut("v");
    assert.deepEqual(...(await page.desk(["links.pdf", "Page 1", "Page 2"])));
  });
});

it("the move menu moves pages one place, and to a new file", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    assert.deepEqual(...(await page.desk(THREE)));
    await page.pick("links.pdf", 1);
    await page.click("Move to");
    await page.click("One place later", "menuitem");
    assert.deepEqual(
      ...(await page.desk(["links.pdf", "Page 1, page 2 of links.pdf", "Page 2, page 1 of links.pdf", "Page 3"])),
    );
    await page.click("Move to");
    await page.click("New file", "menuitem");
    assert.deepEqual(
      ...(await page.desk(
        ["links.pdf", "Page 1, page 2 of links.pdf", "Page 2, page 3 of links.pdf"],
        ["links (2).pdf", "Page 1"],
      )),
    );
  });
});

it("the last page of a file and the first of the next move together to the end of the first", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, LINKS);
    assert.deepEqual(...(await page.desk(TWO, THREE)));
    await page.pick("target.pdf", 2);
    await page.pick("links.pdf", 1, "ctrlKey");
    await page.click("Move to");
    await page.click("End of target.pdf", "menuitem");
    assert.deepEqual(
      ...(await page.desk(
        [...TWO, "Page 3, page 1 of links.pdf"],
        ["links.pdf", "Page 1, page 2 of links.pdf", "Page 2, page 3 of links.pdf"],
      )),
    );
  });
});

it("pages cut and pasted at once are back where they were", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    assert.deepEqual(...(await page.desk(THREE)));
    for (const number of [2, 3]) {
      await page.pick("links.pdf", number);
      await page.shortcut("x");
      assert.equal(await page.settled('document.querySelectorAll("[role=option]").length', 2), 2);
      await page.shortcut("v");
      assert.deepEqual(...(await page.desk(THREE)));
    }
    // Once the focus is moved, they go after it.
    await page.pick("links.pdf", 1);
    await page.shortcut("x");
    assert.equal(await page.settled(FOCUSED, "Page 1, page 2 of links.pdf"), "Page 1, page 2 of links.pdf");
    await page.press("right");
    await page.shortcut("v");
    assert.deepEqual(
      ...(await page.desk([
        "links.pdf",
        "Page 1, page 2 of links.pdf",
        "Page 2, page 3 of links.pdf",
        "Page 3, page 1 of links.pdf",
      ])),
    );
  });
});

it("keys pressed in a menu, and copying text, leave the pages alone", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    assert.deepEqual(...(await page.desk(THREE)));
    await page.pick("links.pdf", 1);
    await page.click("Move to");
    assert.equal(await page.settled(FOCUSED, "One place earlier"), "One place earlier");
    await page.type("r");
    await page.press("delete");
    await page.press("escape");
    assert.equal(await page.settled('document.querySelector("[role=menu]")', null), null);
    assert.deepEqual(...(await page.desk(THREE)));
    assert.deepEqual(...(await page.display("1 page in links.pdf", "Ready")));
    await page.run('getSelection().selectAllChildren(document.querySelector("h1"));');
    await page.shortcut("c");
    assert.deepEqual(...(await page.display("1 page in links.pdf", "Ready")));
    await page.run("getSelection().empty();");
    await page.shortcut("c");
    assert.deepEqual(...(await page.display("1 page in links.pdf", "1 page copied")));
  });
});

it("a finger scrolls a strip by its pages, all selected or none, and drags selected ones out of it", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.resize(390, 844);
    await page.choose(LINKS, TARGET);
    assert.deepEqual(...(await page.desk(THREE, TWO)));
    const scrolled = `[${inTray("links.pdf", ".strip")}].map((strip) => strip.scrollLeft > 0)[0]`;
    for (const selected of [false, true]) {
      if (selected) {
        await page.click("Select links.pdf", "checkbox");
      }
      await page.run(`${inTray("links.pdf", ".strip")}.scrollLeft = 0;`);
      await page.swipe(pageOf("links.pdf", 2), { x: -150, y: 0 });
      assert.equal(await page.settled(scrolled, true), true);
      assert.deepEqual(...(await page.desk(THREE, TWO)));
    }
    const [from, to] = (await page.run(`return [${pageOf("links.pdf", 3)}, ${pageOf("target.pdf", 1)}]
  .map((found) => found.getBoundingClientRect().y);`)) as [number, number];
    await page.swipe(pageOf("links.pdf", 3), { x: 0, y: to - from });
    assert.equal(await page.settled('document.querySelectorAll(".tray").length', 1), 1);
  });
});

it("the scissors cut a file in two between pages, by mouse and by keyboard", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    assert.deepEqual(...(await page.desk(THREE)));
    await page.hover(pageOf("links.pdf", 2), { x: 0.9, y: 0.5 });
    await page.hover('await named("button", "Cut links.pdf before page 3")');
    await page.click("Cut links.pdf before page 3");
    assert.deepEqual(
      ...(await page.desk(["links.pdf", "Page 1", "Page 2"], ["links (2).pdf", "Page 1, page 3 of links.pdf"])),
    );
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(THREE)));
    // Tab stops at the page focused last.
    await page.reach("Page 3");
    await page.press("left");
    await page.reach("Cut links.pdf before page 2");
    await page.press("enter");
    const cut = [
      ["links.pdf", "Page 1"],
      ["links (2).pdf", "Page 1, page 2 of links.pdf", "Page 2, page 3 of links.pdf"],
    ];
    assert.deepEqual(...(await page.desk(...cut)));
    assert.equal(await page.settled(FOCUSED, "Page 1, page 2 of links.pdf"), "Page 1, page 2 of links.pdf");
  });
});

it("the scissors come in the gap itself, entered from above or below, and a click there cuts", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    assert.deepEqual(...(await page.desk(THREE)));
    const width = Number(await page.run(`return ${pageOf("links.pdf", 3)}.offsetWidth;`));
    const gap = { x: -12 / width, y: 0.5 };
    await page.hover(inTray("links.pdf", ".tray-readout"));
    await page.hover(pageOf("links.pdf", 3), gap);
    await page.run('await named("button", "Cut links.pdf before page 3");');
    await page.hover(inTray("links.pdf", ".tray-readout"));
    await page.sweep(pageOf("links.pdf", 3), gap, gap);
    assert.deepEqual(
      ...(await page.desk(["links.pdf", "Page 1", "Page 2"], ["links (2).pdf", "Page 1, page 3 of links.pdf"])),
    );
  });
});

it("a key or a menu that goes with the focus leaves the page where it is scrolled to", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(1360, 500);
    await page.choose(LINKS, TARGET, FORM);
    await page.run('await until("all", () => document.querySelectorAll(".tray").length === 3);');
    /** The scroll position once `act`, from 200, has had its effects. */
    async function after(act: () => Promise<void>): Promise<unknown> {
      await page.run("scrollTo(0, 200);");
      await act();
      return await page.run("await new Promise((done) => setTimeout(done, 300)); return scrollY;");
    }
    async function press(selector: string): Promise<void> {
      await page.run(`await until("the key", () => document.querySelector("${selector}"));`);
      await page.sweep(`document.querySelector("${selector}")`, { x: 0.5, y: 0.5 }, { x: 0.5, y: 0.5 });
    }
    await page.pick("target.pdf", 1);
    assert.equal(await after(async () => press(".display-clear")), 200);
    const outside = { x: 0.98, y: 0.5 };
    assert.equal(
      await after(async () => {
        await page.click("Later");
        await page.run(
          'await until("the menu", () => document.querySelector("[role=menu]")?.contains(document.activeElement));',
        );
        await page.sweep('document.querySelector("body")', outside, outside);
      }),
      200,
    );
    // While a file opens that never does.
    await page.run("globalThis.starlightpdf.Source.fromBlob = () => new Promise(() => {});");
    await page.choose(TARGET);
    assert.equal(await after(async () => press(".display-cancel")), 200);
  });
});

it("the scissors are never over a page: a click on its edge selects it", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    assert.deepEqual(...(await page.desk(THREE)));
    const over = `[...document.querySelectorAll(".cut-key")].flatMap((key) => {
  const cut = key.getBoundingClientRect();
  return [...document.querySelectorAll("[role=option]")].filter((found) => {
    const { left, right } = found.getBoundingClientRect();
    return cut.left < right - 0.5 && cut.right > left + 0.5;
  });
}).length`;
    for (const x of [0.03, 0.97]) {
      await page.hover(pageOf("links.pdf", 2), { x, y: 0.5 });
      const cutter = `Cut links.pdf before page ${x < 0.5 ? 2 : 3}`;
      await page.run(`await named("button", "${cutter}");`);
      assert.equal(await page.run(`return ${over};`), 0);
      await page.sweep(pageOf("links.pdf", 2), { x, y: 0.5 }, { x, y: 0.5 });
      assert.deepEqual(await page.settled(CHOSEN, ["links.pdf Page 2"]), ["links.pdf Page 2"]);
      await page.press("escape");
    }
    assert.deepEqual(...(await page.desk(THREE)));
    // By touch there is no hover: they are beside the page tapped.
    await page.swipe(pageOf("links.pdf", 3), { x: 0, y: 0 });
    await page.run('await named("button", "Cut links.pdf before page 3");');
    assert.equal(await page.run(`return ${over};`), 0);
  });
});

it("renaming a file keeps the focus on its name", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, LINKS);
    assert.deepEqual(...(await page.desk(TWO, THREE)));
    for (const key of ["enter", "escape"] as const) {
      await page.reach("Rename links.pdf");
      await page.press("enter");
      await page.run('await until("the input", () => document.activeElement.matches("input"));');
      await page.press(key);
      assert.equal(await page.settled(FOCUSED, "Rename links.pdf"), "Rename links.pdf");
    }
  });
});

it("the focus goes on to the console once the first file is added", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.reach("Try a sample");
    await page.press("enter");
    assert.equal(await page.settled('document.querySelectorAll("[role=option]").length', 7), 7);
    assert.equal(await page.settled(FOCUSED, "Add files"), "Add files");
  });
});

it("a drop that changes nothing leaves the next move its own animation", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    assert.deepEqual(...(await page.desk(THREE)));
    await page.drag(pageOf("links.pdf", 1), pageOf("links.pdf", 1), { x: 0.9, y: 0.9 });
    await page.run(`globalThis.played = [];
const { animate } = Element.prototype;
Element.prototype.animate = function (frames, ...timing) {
  if (this.matches(".page-frame")) {
    globalThis.played.push(Object.keys(frames[0]).join());
  }
  return animate.call(this, frames, ...timing);
};`);
    await page.click("Move to");
    await page.click("One place later", "menuitem");
    // Both pages slide.
    assert.deepEqual(await page.settled("globalThis.played", ["translate", "translate"]), ["translate", "translate"]);
  });
});

it("a file is appended to another from its menu", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS, TARGET, FORM);
    assert.deepEqual(...(await page.desk(THREE, TWO, FORMS)));
    await page.reach("More for target.pdf");
    await page.press("enter");
    await page.reach("Append to…", "down");
    await page.press("right");
    await page.reach("form-fields.pdf", "down");
    await page.press("enter");
    const appended = [...FORMS, "Page 3, page 1 of target.pdf", "Page 4, page 2 of target.pdf"];
    assert.deepEqual(...(await page.desk(THREE, appended)));
    const first = "Page 3, page 1 of target.pdf";
    assert.equal(await page.settled(FOCUSED, first), first);
  });
});

it("undo and redo step through every kind of change", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    assert.deepEqual(...(await page.desk(THREE)));
    const steps: (readonly (readonly string[])[])[] = [[THREE]];
    async function step(...after: readonly (readonly string[])[]): Promise<void> {
      assert.deepEqual(...(await page.desk(...after)));
      steps.push(after);
    }
    await page.pick("links.pdf", 1);
    await page.click("Rotate right");
    await step(["links.pdf", "Page 1, turned 90°", "Page 2", "Page 3"]);
    await page.click("Duplicate");
    const doubled = [
      "Page 1, turned 90°",
      "Page 2, page 1 of links.pdf, turned 90°",
      "Page 3, page 2 of links.pdf",
      "Page 4, page 3 of links.pdf",
    ];
    await step(["links.pdf", ...doubled]);
    await page.click("Extract to a new file");
    await step(["links.pdf", ...doubled], ["links (2).pdf", "Page 1, turned 90°"]);
    await page.click("Rename links.pdf");
    await page.type("all");
    await page.press("enter");
    await step(["all.pdf", ...doubled], ["links (2).pdf", "Page 1, turned 90°"]);
    await page.click("More for all.pdf");
    await page.click("Remove", "menuitem");
    await step(["links (2).pdf", "Page 1, turned 90°"]);
    for (const before of steps.slice(0, -1).toReversed()) {
      await page.shortcut("z");
      assert.deepEqual(...(await page.desk(...before)));
    }
    for (const after of steps.slice(1)) {
      await page.shortcut("Z");
      assert.deepEqual(...(await page.desk(...after)));
    }
  });
});

it("the focus stays on the desk when what had it goes", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, LINKS);
    assert.deepEqual(...(await page.desk(TWO, THREE)));
    await page.pick("target.pdf", 2);
    await page.press("delete");
    assert.equal(await page.settled(FOCUSED, "Page 1"), "Page 1");
    for (const left of ["More for links.pdf", "Add files"]) {
      await page.reach(left === "Add files" ? "More for links.pdf" : "More for target.pdf");
      await page.press("enter");
      await page.reach("Remove", "up");
      await page.press("enter");
      assert.equal(await page.settled(FOCUSED, left), left);
    }
  });
});

it("the focus goes to the key that adds files once the desk is empty", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    await page.reach("Page 1");
    await page.shortcut("z");
    assert.equal(await page.settled(FOCUSED, "Add files"), "Add files");
    await page.shortcut("Z");
    assert.deepEqual(...(await page.desk(TWO)));
    await page.pick("target.pdf", 1);
    await page.shortcut("a");
    await page.press("delete");
    assert.deepEqual(...(await page.desk()));
    assert.equal(await page.settled(FOCUSED, "Add files"), "Add files");
    await page.shortcut("z");
    assert.deepEqual(...(await page.desk(TWO)));
    await page.shortcut("Z");
    await page.shortcut("z");
    // From a key of the tray too.
    await page.reach("Download target.pdf");
    await page.shortcut("Z");
    assert.equal(await page.settled(FOCUSED, "Add files"), "Add files");
  });
});

it("a password is not offered to the next file", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(ENCRYPTED, ALSO_ENCRYPTED);
    await page.fill("Password", "user");
    await page.press("enter");
    assert.equal(await page.settled(ASKED, "r4-rc4-128.pdf is encrypted."), "r4-rc4-128.pdf is encrypted.");
    assert.equal(await page.settled('document.querySelector("[role=dialog] input").value', ""), "");
  });
});

it("an encrypted PDF asks for its password until it is right, or is not opened", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(ENCRYPTED, ALSO_ENCRYPTED);
    assert.equal(await page.settled(ASKED, "r4-aes-128.pdf is encrypted."), "r4-aes-128.pdf is encrypted.");
    await page.click("Cancel");
    assert.equal(await page.settled(ASKED, "r4-rc4-128.pdf is encrypted."), "r4-rc4-128.pdf is encrypted.");
    await page.type("wrong");
    await page.press("enter");
    await page.run('await until("the error", () => document.body.textContent.includes("Wrong password"));');
    await page.run("document.activeElement.select();");
    await page.type("user");
    await page.press("enter");
    assert.deepEqual(...(await page.desk(["r4-rc4-128.pdf", "Page 1"])));
    assert.equal(await page.settled(DIALOG, false), false);
    await page.run('await until("its page", () => document.querySelector("[role=option] img")?.naturalWidth > 0);');
  });
});

it("a PDF damaged past its password shows an error naming it", { timeout: LIMIT }, async () => {
  // Its /UE, 32 bytes long (ISO 32000-2, 7.6.4.4.7), loses two.
  const bytes = await readFile(corpus("encryption", "r6-aes-256.pdf"));
  const at = new TextDecoder("latin1").decode(bytes).indexOf("/UE <") + "/UE <".length;
  bytes.fill(" ".charCodeAt(0), at, at + 4);
  await onTool(async (page) => {
    await page.run(`const input = await until("a file input", () => document.querySelector("input[type=file]"));
const files = new DataTransfer();
files.items.add(new File([new Uint8Array([${bytes.join(",")}])], "damaged.pdf"));
input.files = files.files;
input.dispatchEvent(new Event("change", { bubbles: true }));`);
    assert.equal(await page.settled(DIALOG, true), true);
    await page.type("user");
    await page.press("enter");
    assert.deepEqual(await page.settled(FAILED, ["Cannot open damaged.pdf"]), ["Cannot open damaged.pdf"]);
    assert.equal(await page.settled(DIALOG, false), false);
  });
});

it("files that cannot be opened, or have no pages, are named in one message that says why", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("encryption", "unknown-handler.pdf"), corpus("page-count", "empty-tree.pdf"), TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    const told = "2 files could not be opened";
    assert.deepEqual(await page.settled(FAILED, [told]), [told]);
    // In brackets is what the library says.
    const why = `document.querySelector("[data-slot=toast-description]").textContent.replace(" (unsupported feature)", "")`;
    const both = "unknown-handler.pdf: It uses something that is not supported yet. empty-tree.pdf: It has no pages.";
    assert.equal(await page.settled(why, both), both);
    // One that is no PDF is refused the same way.
    await page.choose(NO_PDF);
    const refused = [told, "Cannot open insert.py"];
    assert.deepEqual(...(await page.display("target.pdf", "insert.py not opened")));
    assert.deepEqual(await page.settled(`${FAILED}.sort()`, refused), refused);
    assert.equal(await page.settled(`document.querySelectorAll("[data-slot=toast] button").length`, 2), 2);
  });
});

it("a file shows while it opens", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Holds the file until released.
    await page.run(`const held = Promise.withResolvers();
globalThis.release = held.resolve;
const { Source } = globalThis.starlightpdf;
const { fromBlob } = Source;
Source.fromBlob = async (...given) => {
  await held.promise;
  return fromBlob.apply(Source, given);
};`);
    await page.choose(TARGET);
    const opening = '[...document.querySelectorAll(".opening")].map((waiting) => waiting.textContent)';
    assert.deepEqual(await page.settled(opening, ["Opening target.pdf"]), ["Opening target.pdf"]);
    assert.deepEqual(...(await page.display("No files", "Opening target.pdf")));
    await page.run("release();");
    assert.deepEqual(...(await page.desk(TWO)));
    assert.deepEqual(await page.settled(opening, []), []);
  });
});

it("the display does not go on about opening the sample once it is there", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Within the moment for which the display holds what came of a job, as drawing the sample is one.
    const status = await page.run(`(await named("button", "Try a sample")).click();
await until("the sample", () => document.querySelectorAll("[role=option]").length === 7);
await new Promise((done) => setTimeout(done, 200));
return document.querySelector(".display-status").textContent;`);
    assert.equal(status, "sample.pdf added");
  });
});

it("the sample is drawn in a browser that is never idle", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Chrome makes these images only once the page is idle, or seconds later.
    await page.run(`OffscreenCanvas.prototype.convertToBlob = () => new Promise(() => undefined);
HTMLCanvasElement.prototype.toBlob = () => undefined;`);
    await page.click("Try a sample");
    assert.equal(await page.settled('document.querySelectorAll("[role=option]").length', 7), 7);
  });
});

it("the display says what was added, by the names the files got", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, LINKS, FORM);
    assert.deepEqual(...(await page.display("All 3 files", "3 files added")));
    await page.click("Undo");
    assert.deepEqual(...(await page.display("No files", "Undone: 3 files added")));
    await page.choose(TARGET);
    assert.deepEqual(...(await page.display("target.pdf", "target.pdf added")));
    await page.choose(TARGET);
    assert.deepEqual(...(await page.display("All 2 files", "target (2).pdf added")));
    await page.drop([FORM, PNG, LINKS], inTray("target.pdf", "[data-end] button"));
    assert.deepEqual(...(await page.display("All 2 files", "6 pages added to target.pdf")));
    await page.drop([PNG, LINKS], pageOf("target.pdf", 2));
    assert.deepEqual(...(await page.display("All 3 files", "1 page added to target.pdf, 1 file added")));
    await page.choose(JPEG, PNG);
    assert.deepEqual(...(await page.display("All 4 files", "2 images made into images.pdf")));
  });
});

it("after undo, the display says only what was added since", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Holds the second file until released.
    await page.run(`const held = Promise.withResolvers();
globalThis.release = held.resolve;
const { Source } = globalThis.starlightpdf;
const { fromBlob } = Source;
Source.fromBlob = async (blob, ...given) => {
  if (blob.name === "links.pdf") {
    await held.promise;
  }
  return fromBlob.call(Source, blob, ...given);
};`);
    await page.choose(TARGET, LINKS);
    assert.deepEqual(...(await page.desk(TWO)));
    await page.click("Undo");
    assert.deepEqual(...(await page.desk()));
    await page.run("release();");
    assert.deepEqual(...(await page.display("links.pdf", "links.pdf added")));
  });
});

it("a file that is made or added comes into view", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(1360, 600);
    const inside = `(({ bottom, top }) => bottom <= innerHeight + 1 && top >= 0)(
  [...document.querySelectorAll(".tray")].at(-1).getBoundingClientRect())`;
    await page.choose(TARGET, FORM, LINKS);
    assert.deepEqual(...(await page.desk(TWO, FORMS, THREE)));
    await page.choose(TARGET);
    await page.run('await until("the fourth", () => document.querySelectorAll(".tray").length === 4);');
    assert.equal(await page.settled(inside, true), true);
    await page.run("scrollTo(0, 0);");
    await page.pick("target.pdf", 1);
    await page.click("Move to");
    await page.click("New file", "menuitem");
    assert.equal(await page.settled("document.querySelectorAll('.tray').length", 5), 5);
    assert.equal(await page.settled(inside, true), true);
  });
});

it("what an action made or brought back is selected and has the focus", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    assert.deepEqual(...(await page.desk(THREE)));
    /** Asserts that pages `names` of links.pdf, or of `file`, are selected, the first with the focus. */
    async function made(names: readonly string[], file = "links.pdf"): Promise<void> {
      const chosen = names.map((name) => `${file} ${name}`);
      assert.deepEqual(await page.settled(CHOSEN, chosen), chosen);
      assert.equal(await page.settled(FOCUSED, names[0]), names[0]);
    }
    await page.pick("links.pdf", 1);
    await page.click("Duplicate");
    await made(["Page 2, page 1 of links.pdf"]);
    await page.press("delete");
    await page.shortcut("z");
    await made(["Page 2, page 1 of links.pdf"]);
    await page.shortcut("z");
    await page.pick("links.pdf", 2);
    await page.shortcut("c");
    await page.shortcut("v");
    await made(["Page 3, page 2 of links.pdf"]);
    await page.click("Move to");
    await page.click("New file", "menuitem");
    await made(["Page 1, page 2 of links.pdf"], "links (2).pdf");
    await page.shortcut("a");
    await page.shortcut("a");
    assert.equal(await page.settled(`${CHOSEN}.length`, 4), 4);
    await page.pick("links.pdf", 3);
    await page.click("Extract to a new file");
    await made(["Page 1, page 3 of links.pdf"], "links (3).pdf");
  });
});

it("a name is what every system takes, and an empty one is none", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, LINKS);
    assert.deepEqual(...(await page.desk(TWO, THREE)));
    for (const [given, got] of [
      ["../../x", "_x.pdf"],
      ['2026/03: "a"?', "2026_03_ _a_.pdf"],
      ["links", "links (2).pdf"],
    ] as const) {
      await page.run('document.querySelector(".tray-name button").click();');
      await page.fill("File name", given);
      await page.press("enter");
      assert.deepEqual(...(await page.desk([got, "Page 1", "Page 2"], THREE)));
      assert.deepEqual(...(await page.display("All 2 files", `Renamed to ${got}`)));
    }
    // Given up on, or confirmed, empty: the same.
    for (const leave of ["enter", "tab"] as const) {
      await page.click("Rename links.pdf");
      await page.fill("File name", " ");
      await page.press(leave);
      assert.equal(await page.settled('document.querySelector(".tray-name input")', null), null);
      assert.deepEqual(...(await page.display("All 2 files", "A file needs a name: links.pdf keeps its own")));
    }
  });
});

it("files dragged over the page are shown where they would go", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, LINKS);
    assert.deepEqual(...(await page.desk(TWO, THREE)));
    const told = 'document.querySelector(".drop-overlay").innerText.trim()';
    const marked = `[...document.querySelectorAll("[role=option][data-drop]")].map((found) => [nameOf(found), found.dataset.drop])`;
    // Over something new, a browser sends no dragover before the next move.
    await page.dragOver([PNG], pageOf("links.pdf", 2), { x: 0.2, y: 0.5 }, ["dragEnter"]);
    assert.deepEqual(await page.settled(marked, [["Page 2", "before"]]), [["Page 2", "before"]]);
    assert.equal(await page.settled(told, "Add to links.pdf"), "Add to links.pdf");
    // The page under it can be seen.
    const ground = 'getComputedStyle(document.querySelector(".drop-overlay")).backgroundColor';
    assert.equal(await page.settled(ground, "rgba(0, 0, 0, 0)"), "rgba(0, 0, 0, 0)");
    await page.dragOver([FORM], pageOf("links.pdf", 2), { x: 0.2, y: 0.5 });
    assert.deepEqual(await page.settled(marked, []), []);
    assert.equal(await page.settled(told, "Add as a new file"), "Add as a new file");
    await page.dragOver([FORM], inTray("links.pdf", "[data-end]"));
    assert.equal(await page.settled(told, "Add to the end of links.pdf"), "Add to the end of links.pdf");
    await page.dragOver([NO_PDF], pageOf("links.pdf", 2));
    assert.equal(await page.settled(told, "Not a PDF, JPEG or PNG"), "Not a PDF, JPEG or PNG");
  });
});

it("a grip has room for a finger, and nothing over it", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(390, 844);
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    // WCAG 2.2, 2.5.8: 24 by 24 pixels.
    const room = `(({ height, width, x, y }) => [-11, 0, 11].flatMap((right) => [-11, 0, 11].map((down) =>
  document.elementFromPoint(x + width / 2 + right, y + height / 2 + down)?.closest(".tray-grip") !== null)).every(Boolean))(
  document.querySelector(".tray-grip").getBoundingClientRect())`;
    assert.equal(await page.settled(room, true), true);
  });
});

it("files can be given up on while they open", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(`const held = Promise.withResolvers();
globalThis.release = held.resolve;
const { Source } = globalThis.starlightpdf;
const { fromBlob } = Source;
Source.fromBlob = async (...given) => {
  await held.promise;
  return fromBlob.apply(Source, given);
};`);
    await page.choose(TARGET, LINKS);
    assert.deepEqual(...(await page.display("No files", "Opening target.pdf")));
    await page.click("Cancel");
    assert.deepEqual(...(await page.display("No files", "Cancelled: 2 files not added")));
    await page.run("release();");
    await page.choose(FORM);
    assert.deepEqual(...(await page.desk(FORMS)));
  });
});

it("one place earlier or later is only for pages that can go there", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    assert.deepEqual(...(await page.desk(THREE)));
    const items = `[...document.querySelectorAll("[role=menuitem]")].slice(0, 2).map((item) =>
  [item.innerText.replaceAll("\\n", " ").trim(), item.ariaDisabled === "true"])`;
    for (const [number, expected] of [
      [
        1,
        [
          ["One place earlier Already first", true],
          ["One place later", false],
        ],
      ],
      [
        3,
        [
          ["One place earlier", false],
          ["One place later Already last", true],
        ],
      ],
    ] as const) {
      await page.pick("links.pdf", number);
      await page.click("Move to");
      assert.deepEqual(await page.settled(items, expected), expected);
      await page.press("escape");
      await page.run('await until("no menu", () => !document.querySelector("[role=menu]"));');
    }
  });
});
