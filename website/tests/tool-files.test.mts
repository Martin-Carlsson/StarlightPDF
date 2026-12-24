// What the files on the desk are once downloaded.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { it } from "node:test";
import { corpus, inTray, LIMIT, onTool, type PdfPage, pageOf, type ToolPage, unzip } from "./tool.mts";

const TARGET = corpus("insert", "target.pdf");
const FORM = corpus("split", "form-fields.pdf");
const LINKS = corpus("insert", "links.pdf");
const SIGNED = corpus("save", "signed.pdf");
/** Opens with the password `user`. */
const ENCRYPTED = corpus("encryption", "r4-aes-128.pdf");
/** Opens with the empty password. */
const NO_PASSWORD = corpus("encryption", "r3-empty-user-password.pdf");
// What tests/corpus-generators/insert.py and split.py give the pages.
const FIRST: PdfPage = { content: "/X Do", rotation: 270, size: [100, 50] };
const SECOND: PdfPage = { ...FIRST, content: "3 w /X Do" };
const FORM_PAGE: PdfPage = { content: "0 0 m 100 100 l S", rotation: 0, size: [200, 200] };
const LINKED: PdfPage = { content: "0.4 g", rotation: 0, size: [100, 100] };

const CIPHER = "return (await pdf.encryption()).cipher;";
const TITLES = "return (await Promise.all((await Array.fromAsync(pdf.bookmarks())).map((one) => one.info()))).length;";
const MARKS = '[...document.querySelectorAll(".tray-mark")].map((mark) => mark.textContent.trim())';
const LATIN = new TextDecoder("latin1");
/** The type of an object stream, in a dictionary that is never packed (ISO 32000-2:2020, 7.5.7). */
const OBJECT_STREAM = /\/Type\s*\/ObjStm/u;
/** Points per millimetre. */
const MM = 72 / 25.4;
const MATRIX = /(?<matrix>(?:-?[\d.]+ ){6})cm/u;

function millimetres(points: number): number {
  return Math.round(points / MM);
}

it("pages keep their content, order and rotation wherever they are moved", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, FORM);
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1", "Page 2"], ["form-fields.pdf", "Page 1", "Page 2"])));
    await page.drag(pageOf("target.pdf", 1), pageOf("target.pdf", 2), { x: 0.9, y: 0.5 });
    assert.deepEqual(await page.pages("target.pdf"), [SECOND, FIRST]);
    // The page moved is still selected.
    await page.click("Rotate right");
    await page.drag(pageOf("target.pdf", 2), pageOf("form-fields.pdf", 2), { x: 0.1, y: 0.5 });
    assert.deepEqual(await page.pages("form-fields.pdf"), [FORM_PAGE, { ...FIRST, rotation: 0 }, FORM_PAGE]);
    assert.deepEqual(await page.pages("target.pdf"), [SECOND]);
  });
});

it("pages can be turned, duplicated, extracted and deleted", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1", "Page 2"])));
    await page.pick("target.pdf", 1);
    await page.click("Rotate right");
    await page.click("Duplicate");
    await page.click("Rotate left");
    await page.click("Rotate left");
    await page.click("Extract to a new file");
    // The copy is what was turned.
    assert.deepEqual(await page.pages("target (2).pdf"), [{ ...FIRST, rotation: 180 }]);
    await page.pick("target.pdf", 3);
    await page.click("Delete");
    assert.deepEqual(await page.pages("target.pdf"), [
      { ...FIRST, rotation: 0 },
      { ...FIRST, rotation: 180 },
    ]);
  });
});

it("a page between pages that link each other loses nothing", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS, TARGET);
    assert.deepEqual(
      ...(await page.desk(["links.pdf", "Page 1", "Page 2", "Page 3"], ["target.pdf", "Page 1", "Page 2"])),
    );
    await page.drag(pageOf("target.pdf", 1), pageOf("links.pdf", 2), { x: 0.1, y: 0.5 });
    assert.deepEqual(await page.pages("links.pdf"), [
      LINKED,
      FIRST,
      { ...LINKED, content: "0.5 g" },
      { ...LINKED, content: "0.6 g" },
    ]);
    assert.deepEqual(await page.settled(MARKS, []), []);
  });
});

it("a blank page is as large as the page before it shows", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, corpus("render", "output-user-unit.pdf"));
    await page.click("Add blank page to target.pdf");
    assert.deepEqual(await page.pages("target.pdf"), [FIRST, SECOND, { content: "", rotation: 0, size: [50, 100] }]);
    // 50 by 50 units of 2 points (ISO 32000-2, 7.7.3.3).
    await page.click("Add blank page to output-user-unit.pdf");
    const [, blank] = await page.pages("output-user-unit.pdf");
    assert.deepEqual(blank, { content: "", rotation: 0, size: [100, 100] });
  });
});

it("an image is a page of its size as shown, or in the middle of a sheet of paper", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Of tests/corpus-generators/jpeg.py: 13 by 9 pixels, and 6 by 4 turned a quarter by Exif.
    await page.choose(corpus("images", "baseline-rgb.jpg"), corpus("images", "orientation-6.jpg"));
    const sizes = (await page.pages("images.pdf")).map(({ size }) => size);
    assert.deepEqual(sizes, [
      [13, 9],
      [4, 6],
    ]);
    await page.click("More for images.pdf");
    await page.click("A4", "menuitem");
    await page.press("escape");
    const [wide, tall] = await page.pages("images.pdf");
    assert.deepEqual(
      [wide, tall].map((made) => made?.size.map(millimetres)),
      [
        [297, 210],
        [210, 297],
      ],
    );
    // 13 by 9 as large as 10 mm margins allow: scaled and moved by its matrix (ISO 32000-2:2020, 8.3.4).
    const [width = 0, , , height = 0, x = 0, y = 0] =
      MATRIX.exec(wide?.content ?? "")
        ?.groups?.["matrix"]?.trim()
        .split(" ")
        .map(Number) ?? [];
    assert.deepEqual([width, height, x, y].map(millimetres), [274, 190, 11, 10]);
  });
});

/** Page script: the document of `pages` pages with the bookmarks below, as `pdf`. */
const BOOK = `const pdf = await Document.create();
for (let index = 0; index < 4; index += 1) {
  await pdf.insertBlankPage({ height: 100, width: 100 });
}
const one = await pdf.addBookmark(null, { bold: true, open: true, target: "#page=1", title: "One" });
await pdf.addBookmark(one, { target: "#page=2", title: "One, a" });
await pdf.addBookmark(one, { target: "#page=3", title: "One, b" });
const two = await pdf.addBookmark(null, { target: "#page=3", title: "Two" });
await pdf.addBookmark(two, { target: "#page=4", title: "Two, a" });
await pdf.addBookmark(null, { target: "https://example.com/", title: "Site" });
const rest = await pdf.addBookmark(null, { title: "Rest" });
await pdf.addBookmark(rest, { target: "#page=4", title: "Last" });`;
/** Page script: the title and target of each bookmark of `pdf`, and those in it. */
const OUTLINE = `const listed = async (bookmarks) => {
  const found = [];
  for await (const bookmark of bookmarks) {
    const { target, title } = await bookmark.info();
    found.push([title, target, ...(await listed(bookmark.children()))]);
  }
  return found;
};
return await listed(pdf.bookmarks());`;
const SITE = ["Site", "https://example.com/"];

it("bookmarks stay with their pages: a page deleted, a file cut in two, and two merged", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.give("book.pdf", BOOK);
    const four = ["Page 1", "Page 2", "Page 3", "Page 4"];
    assert.deepEqual(...(await page.desk(["book.pdf", ...four])));
    const whole = [
      ["One", "#page=1", ["One, a", "#page=2"], ["One, b", "#page=3"]],
      ["Two", "#page=3", ["Two, a", "#page=4"]],
      SITE,
      ["Rest", "", ["Last", "#page=4"]],
    ];
    assert.deepEqual(await page.read("book.pdf", OUTLINE), whole);
    await page.pick("book.pdf", 1);
    await page.click("Delete");
    // Those in one that is gone move up.
    assert.deepEqual(await page.read("book.pdf", OUTLINE), [
      ["One, a", "#page=1"],
      ["One, b", "#page=2"],
      ["Two", "#page=2", ["Two, a", "#page=3"]],
      SITE,
      ["Rest", "", ["Last", "#page=3"]],
    ]);
    const lost = ["Loses 1 of 8 bookmarks"];
    assert.deepEqual(await page.settled(MARKS, lost), lost);
    await page.click("Undo");
    await page.pick("book.pdf", 3);
    await page.click("Cut book.pdf before page 3");
    assert.deepEqual(await page.read("book.pdf", OUTLINE), [["One", "#page=1", ["One, a", "#page=2"]], SITE]);
    assert.deepEqual(await page.read("book (2).pdf", OUTLINE), [
      ["One, b", "#page=1"],
      ["Two", "#page=1", ["Two, a", "#page=2"]],
      SITE,
      ["Rest", "", ["Last", "#page=2"]],
    ]);
    await page.click("Undo");
    await page.press("escape");
    const other = `const pdf = await Document.create();
await pdf.insertBlankPage({ height: 100, width: 100 });
await pdf.addBookmark(null, { target: "#page=1", title: "Other" });`;
    await page.give("other.pdf", other);
    assert.deepEqual(...(await page.desk(["book.pdf", ...four], ["other.pdf", "Page 1"])));
    await page.click("Merge");
    await page.run('await until("its name", () => document.activeElement.matches("input"));');
    await page.press("escape");
    assert.deepEqual(await page.read("merged.pdf", OUTLINE), [...whole, ["Other", "#page=5"]]);
    assert.deepEqual(await page.settled(MARKS, []), []);
  });
});

it("a file keeps its password until it is unlocked", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(ENCRYPTED, NO_PASSWORD, TARGET);
    await page.fill("Password", "user");
    await page.press("enter");
    assert.deepEqual(await page.settled(MARKS, ["Password", "Restricted"]), ["Password", "Restricted"]);
    assert.equal(await page.read("r4-aes-128.pdf", CIPHER, "user"), "Aes128");
    await page.click("Select r4-aes-128.pdf", "checkbox");
    await page.click("Unlock");
    const removed = ["Password removed", "Restricted"];
    assert.deepEqual(await page.settled(MARKS, removed), removed);
    assert.equal(await page.read("r4-aes-128.pdf", CIPHER), "Unencrypted");
    // Rebuilt, it has none left to lose.
    await page.click("Add blank page to r4-aes-128.pdf");
    assert.deepEqual(await page.settled(MARKS, ["Restricted"]), ["Restricted"]);
    await page.press("escape");
    await page.click("Unlock");
    assert.equal(await page.read("r3-empty-user-password.pdf", CIPHER), "Unencrypted");
    assert.deepEqual(await page.settled(MARKS, ["Restrictions removed"]), ["Restrictions removed"]);
    // Nothing is left to unlock.
    const disabled = `[...document.querySelectorAll("button")].find((key) => nameOf(key) === "Unlock").ariaDisabled`;
    assert.equal(await page.settled(disabled, "true"), "true");
  });
});

it("a signed file downloads as it was, and says when a change breaks its signature", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(SIGNED);
    assert.equal((await page.download("Download signed.pdf")).join(), (await readFile(SIGNED)).join());
    assert.deepEqual(await page.settled(MARKS, ["Signed"]), ["Signed"]);
    await page.pick("signed.pdf", 1);
    await page.click("Rotate right");
    assert.deepEqual(await page.settled(MARKS, ["Signature will break"]), ["Signature will break"]);
    const turned = await page.read("signed.pdf", "return await (await pdf.page({ index: 0 })).rotation();");
    assert.equal(turned, 90);
  });
});

it("a signature that was broken stays marked so", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(SIGNED);
    await page.click("Compress");
    // Gray files are kept even if larger.
    await page.click("Grayscale", "switch");
    await page.click("Compress now");
    assert.deepEqual(await page.settled(MARKS, ["Signature broken"]), ["Signature broken"]);
    await page.click("Close");
    await page.pick("signed.pdf", 1);
    await page.click("Rotate right");
    assert.deepEqual(await page.settled(MARKS, ["Signature broken"]), ["Signature broken"]);
    await page.click("Undo");
    await page.click("Undo");
    assert.deepEqual(await page.settled(MARKS, ["Signed"]), ["Signed"]);
  });
});

it("a file removed while a tool works on it stays removed, with nothing to undo but that", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("images", "baseline-rgb.jpg"));
    await page.run(`const held = Promise.withResolvers();
globalThis.release = held.resolve;
const { prototype } = globalThis.starlightpdf.Document;
const { save } = prototype;
prototype.save = async function (...given) {
  await held.promise;
  return save.apply(this, given);
};`);
    await page.click("Compress");
    await page.click("Grayscale", "switch");
    await page.click("Compress now");
    await page.click("More for baseline-rgb.pdf");
    await page.click("Remove", "menuitem");
    await page.run("release();");
    await page.run('await until("an error", () => document.body.textContent.includes("Compressing failed"));');
    assert.deepEqual(...(await page.desk()));
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(["baseline-rgb.pdf", "Page 1, baseline-rgb.jpg"])));
  });
});

/** Adds a bookmark to page 2 of the only file. */
async function addBookmark(page: ToolPage): Promise<void> {
  await page.click("Details");
  await page.fill("New bookmark", "Chapter");
  await page.reach("Page");
  await page.type("2");
  await page.press("enter");
  await page.click("Close");
}

it("a page extracted takes the bookmark added to it along", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await page.pick("target.pdf", 2);
    await addBookmark(page);
    await page.click("Extract to a new file");
    assert.equal(await page.read("target (2).pdf", TITLES), 1);
  });
});

it("a bookmark added follows its page into other files: moved, pasted, appended and merged", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1", "Page 2"])));
    await addBookmark(page);
    await page.choose(FORM);
    assert.deepEqual(...(await page.desk(["target.pdf", "Page 1", "Page 2"], ["form-fields.pdf", "Page 1", "Page 2"])));
    await page.pick("target.pdf", 2);
    await page.click("Move to");
    await page.click("End of form-fields.pdf", "menuitem");
    assert.equal(await page.read("form-fields.pdf", TITLES), 1);
    assert.equal(await page.read("target.pdf", TITLES), 0);
    await page.shortcut("x");
    await page.pick("target.pdf", 1);
    await page.shortcut("v");
    assert.equal(await page.read("target.pdf", TITLES), 1);
    assert.equal(await page.read("form-fields.pdf", TITLES), 0);
    await page.click("More for target.pdf");
    await page.click("Append to…", "menuitem");
    await page.click("form-fields.pdf", "menuitem");
    assert.equal(await page.read("form-fields.pdf", TITLES), 1);
    await page.click("Undo");
    await page.press("escape");
    await page.click("Merge");
    assert.equal(await page.read("merged.pdf", TITLES), 1);
  });
});

it("merging joins the files the keys act on, in the order of the desk, as one step, into one to name", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, FORM, LINKS);
    const files = [
      ["target.pdf", "Page 1", "Page 2"],
      ["form-fields.pdf", "Page 1", "Page 2"],
      ["links.pdf", "Page 1", "Page 2", "Page 3"],
    ];
    assert.deepEqual(...(await page.desk(...files)));
    // Of the files with a selected page, whole.
    await page.pick("links.pdf", 1);
    await page.pick("target.pdf", 2, "ctrlKey");
    await page.click("Merge");
    await page.run('await until("its name", () => document.activeElement.matches("input"));');
    assert.equal(await page.run("return getSelection().toString();"), "merged");
    await page.type("both");
    await page.press("enter");
    assert.deepEqual(await page.pages("both.pdf"), [
      FIRST,
      SECOND,
      LINKED,
      { ...LINKED, content: "0.5 g" },
      { ...LINKED, content: "0.6 g" },
    ]);
    await page.click("Undo");
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(...files)));
    await page.press("escape");
    await page.click("Merge");
    const merged = "Merged 3 files into merged.pdf";
    assert.deepEqual(...(await page.display("merged.pdf", merged)));
    // Given up on, the name stays, with nothing to undo but the merge.
    await page.run('await until("its name", () => document.activeElement.matches("input"));');
    await page.press("escape");
    assert.equal((await page.pages("merged.pdf")).length, 7);
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(...files)));
    await page.click("Redo");
    assert.equal(await page.settled('document.querySelectorAll(".tray").length', 1), 1);
    await page.click("Undo");
    // From the drawer too, which has the focus until it is closed.
    await page.resize(390, 844);
    await page.click("More");
    // The console has a key of that name too.
    await page.run(`const key = () => document.querySelector("[role=dialog] [aria-label=Merge]");
await until("the drawer", key);
key().click();`);
    await page.run('await until("its name", () => document.activeElement.matches(".tray-name input"));');
    assert.equal(await page.run("return getSelection().toString();"), "merged");
  });
});

it("a compressed file stays packed when it changes, and shows a size only while that is what it downloads", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.give(
      "blank.pdf",
      `const pdf = await Document.create();
for (let index = 0; index < 30; index += 1) {
  await pdf.insertBlankPage({ height: 100, width: 100 });
}`,
    );
    await page.click("Compress");
    await page.click("Compress now");
    const size = `${inTray("blank.pdf", ".tray-size")}?.textContent.includes("→") ?? null`;
    assert.equal(await page.settled(size, true), true);
    await page.click("Close");
    await page.pick("blank.pdf", 1);
    await page.click("Rotate right");
    assert.equal(await page.settled(size, null), null);
    assert.equal(OBJECT_STREAM.test(LATIN.decode(await page.download("Download blank.pdf"))), true);
    // All of its pages make another file.
    await page.shortcut("a");
    await page.shortcut("x");
    assert.deepEqual(...(await page.desk()));
    await page.shortcut("v");
    assert.equal(OBJECT_STREAM.test(LATIN.decode(await page.download("Download blank.pdf"))), true);
  });
});

it("a file whose own pages are gone keeps its information, not that of the pages it took in", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    const [own, other] = ["Own", "Other"].map(
      (title) => `const pdf = await Document.create();
await pdf.insertBlankPage({ height: 100, width: 100 });
await pdf.setInfoDictionary({ title: "${title}" });`,
    ) as [string, string];
    await page.give("own.pdf", own);
    await page.give("other.pdf", other);
    assert.deepEqual(...(await page.desk(["own.pdf", "Page 1"], ["other.pdf", "Page 1"])));
    await page.drag(inTray("other.pdf", ".tray-grip"), pageOf("own.pdf", 1));
    assert.deepEqual(...(await page.desk(["own.pdf", "Page 1", "Page 2, page 1 of other.pdf"])));
    await page.press("escape");
    await page.pick("own.pdf", 1);
    await page.click("Delete");
    assert.deepEqual(...(await page.desk(["own.pdf", "Page 1, page 1 of other.pdf"])));
    assert.equal(await page.read("own.pdf", "return (await pdf.infoDictionary()).title;"), "Own");
  });
});

it("the parts of a cut file keep its information dictionary", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("info", "full.pdf"));
    const read = "return (await pdf.infoDictionary()).title;";
    const title = await page.read("full.pdf", read);
    assert.ok(title);
    await page.click("Select full.pdf", "checkbox");
    await page.click("Extract to a new file");
    await page.click("Add blank page to full (2).pdf");
    assert.equal(await page.read("full (2).pdf", read), title);
  });
});

/** Adds the bookmark `title` to page `number` of the file that Details shows, under the one called `parent`. */
async function addUnder(page: ToolPage, title: string, number: number, parent: string | null): Promise<void> {
  if (parent !== null) {
    await page.run(`(await until("the parent", () => [...document.querySelectorAll("[role=dialog] [role=treeitem] .hint")]
  .map((target) => target.previousElementSibling).find((found) => found.textContent === ${JSON.stringify(parent)}))).click();`);
  }
  await page.fill("New bookmark", title);
  await page.fill("Page", String(number));
  await page.press("enter");
}

it("a bookmark added under another is never under one of another PDF, and is under its own wherever both go", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    for (const name of ["a", "b"]) {
      await page.give(
        `${name}.pdf`,
        `const pdf = await Document.create();
await pdf.insertBlankPage({ height: 100, width: 100 });
await pdf.insertBlankPage({ height: 100, width: 100 });
await pdf.addBookmark(null, { target: "#page=1", title: "Of ${name}" });`,
      );
    }
    const [a, b] = ["a.pdf", "b.pdf"].map((name) => [name, "Page 1", "Page 2"]) as [string[], string[]];
    assert.deepEqual(...(await page.desk(a, b)));
    await page.click("Merge");
    await page.press("escape");
    await page.click("Details");
    await addUnder(page, "Note", 2, "Of b");
    await page.click("Close");
    await page.pick("merged.pdf", 3);
    await page.pick("merged.pdf", 4, "shiftKey");
    await page.click("Delete");
    // Its parent is gone; at the same place in the PDF left is another.
    assert.deepEqual(await page.read("merged.pdf", OUTLINE), [
      ["Of a", "#page=1"],
      ["Note", "#page=2"],
    ]);
    await page.click("Remove all files");
    await page.click("Remove all");
    await page.choose(LINKS, TARGET);
    assert.deepEqual(
      ...(await page.desk(["links.pdf", "Page 1", "Page 2", "Page 3"], ["target.pdf", "Page 1", "Page 2"])),
    );
    await page.pick("links.pdf", 1);
    await page.click("Details");
    await addUnder(page, "Parent", 1, null);
    await addUnder(page, "Child", 2, "Parent");
    await page.click("Close");
    // The child first.
    for (const left of [2, 1]) {
      await page.pick("links.pdf", left);
      await page.click("Move to");
      await page.click("End of target.pdf", "menuitem");
    }
    assert.deepEqual(await page.read("target.pdf", OUTLINE), [["Parent", "#page=4", ["Child", "#page=3"]]]);
  });
});

it("a file that nothing changed downloads as it was, byte for byte", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const files = [
      LINKS,
      SIGNED,
      NO_PASSWORD,
      corpus("repair", "two-faults.pdf"),
      corpus("optimize", "room-pages.pdf"),
    ];
    await page.choose(...files);
    await page.run(`await until("all", () => document.querySelectorAll(".tray").length === ${files.length});`);
    for (const file of files) {
      const name = file.slice(file.lastIndexOf("/") + 1);
      const bytes = new Uint8Array(await readFile(file));
      assert.deepEqual(new Uint8Array(await page.download(`Download ${name}`)), bytes, name);
      // The size shown is of that.
      const size = `${inTray(name, ".tray-size")}?.textContent.replace("·", "").trim() ?? null`;
      const text = bytes.length < 1000 ? `${bytes.length} bytes` : `${Number((bytes.length / 1000).toPrecision(2))} kB`;
      assert.equal(await page.settled(size, text), text);
    }
    await page.pick("links.pdf", 1);
    await page.click("Rotate right");
    assert.equal(await page.settled(`${inTray("links.pdf", ".tray-size")} === null`, true), true);
  });
});

it("names that differ by case alone are numbered, and a number that is part of a name stays", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    const make = "const pdf = await Document.create();\nawait pdf.insertBlankPage({ height: 100, width: 100 });";
    const given = ["report.pdf", "Report.pdf", "Budget (2024).pdf", "Budget (2024).pdf", "report (2).pdf"];
    for (const [index, name] of given.entries()) {
      await page.give(name, make);
      await page.run(`await until("it", () => document.querySelectorAll(".tray").length === ${index + 1});`);
    }
    const names = ["report.pdf", "Report (2).pdf", "Budget (2024).pdf", "Budget (2024) (2).pdf", "report (3).pdf"];
    assert.deepEqual(...(await page.desk(...names.map((name) => [name, "Page 1"]))));
    assert.deepEqual([...unzip(await page.download("Download all")).keys()], names);
  });
});

it("a file is downloaded by the name it was given, and several as one ZIP", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(`globalThis.names = [];
const { click } = HTMLAnchorElement.prototype;
HTMLAnchorElement.prototype.click = function () {
  globalThis.names.push(this.download);
  click.call(this);
};`);
    await page.choose(TARGET, LINKS);
    assert.deepEqual(
      ...(await page.desk(["target.pdf", "Page 1", "Page 2"], ["links.pdf", "Page 1", "Page 2", "Page 3"])),
    );
    await page.reach("Rename target.pdf");
    await page.press("enter");
    await page.type("links");
    await page.press("enter");
    // A name that another file has is numbered.
    const single = [await page.pages("links (2).pdf"), await page.pages("links.pdf")];
    assert.deepEqual(single[0], [FIRST, SECOND]);
    // Of all, whatever is selected.
    await page.pick("links.pdf", 1);
    const files = unzip(await page.download("Download all"));
    assert.deepEqual([...files.keys()], ["links (2).pdf", "links.pdf"]);
    const zipped: PdfPage[][] = [];
    for (const file of files.values()) {
      zipped.push(await page.pagesIn(file));
    }
    assert.deepEqual(zipped, single);
    await page.click("More for links.pdf");
    await page.click("Remove", "menuitem");
    assert.deepEqual(await page.pagesIn(await page.download("Download")), single[0]);
    assert.deepEqual(await page.run("return globalThis.names;"), [
      "links (2).pdf",
      "links.pdf",
      "starlightpdf.zip",
      "links (2).pdf",
    ]);
    const saved = `document.querySelector(".display-status").textContent.startsWith("Saved links (2).pdf")`;
    assert.equal(await page.settled(saved, true), true);
  });
});

it("a file that cannot be saved is named, and does not stop the others", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("pages", "page-stream.pdf"));
    await page.click("Add blank page to page-stream.pdf");
    await page.click("Download page-stream.pdf");
    const said = `document.querySelector("[data-slot=toast]")?.innerText.replaceAll("\\n", " ") ?? ""`;
    const why = "This is not a PDF, or it is damaged.";
    assert.equal(await page.settled(`(${said}).startsWith("Cannot download page-stream.pdf ${why}")`, true), true);
    await page.choose(TARGET, LINKS);
    await page.run('await until("all", () => document.querySelectorAll(".tray").length === 3);');
    const files = unzip(await page.download("Download all"));
    assert.deepEqual([...files.keys()], ["target.pdf", "links.pdf"]);
    const status = `document.querySelector(".display-status").textContent.includes("without page-stream.pdf: ")`;
    assert.equal(await page.settled(status, true), true);
  });
});

it("a file with problems says so until it is made anew", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Of its two faults opening it finds one (tests/repair).
    await page.choose(corpus("repair", "two-faults.pdf"));
    assert.deepEqual(await page.settled(MARKS, ["1 problem found"]), ["1 problem found"]);
    await page.click("Repair");
    await page.click("Repair now");
    assert.deepEqual(await page.settled(MARKS, ["Repaired"]), ["Repaired"]);
    // Reading all of it, the panel found the other.
    await page.click("Undo");
    assert.deepEqual(await page.settled(MARKS, ["2 problems found"]), ["2 problems found"]);
  });
});

it("pages of an encrypted file bring no mark of its password along", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(NO_PASSWORD, TARGET);
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    await page.drag(pageOf("r3-empty-user-password.pdf", 1), pageOf("target.pdf", 2), { x: 0.1, y: 0.5 });
    await page.run('await until("one", () => document.querySelectorAll(".tray").length === 1);');
    assert.deepEqual(await page.run(`return ${MARKS};`), []);
  });
});

it("cancelling a download saves nothing", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, LINKS);
    assert.deepEqual(
      ...(await page.desk(["target.pdf", "Page 1", "Page 2"], ["links.pdf", "Page 1", "Page 2", "Page 3"])),
    );
    // Holds the ZIP at its first entry until released.
    await page.run(`const held = Promise.withResolvers();
globalThis.release = held.resolve;
globalThis.links = 0;
HTMLAnchorElement.prototype.click = () => { globalThis.links += 1; };
const { stream } = Blob.prototype;
Blob.prototype.stream = function () {
  return stream.call(this).pipeThrough(new TransformStream({ start: () => held.promise }));
};`);
    await page.click("Download all");
    await page.run('(await named("button", "Cancel")).focus();');
    await page.press("enter");
    await page.run("release();");
    assert.deepEqual(...(await page.display("All 2 files", "Cancelled")));
    assert.equal(await page.run("return globalThis.links;"), 0);
    // The key had the focus.
    assert.equal(await page.settled("nameOf(document.activeElement)", "Add files"), "Add files");
  });
});
