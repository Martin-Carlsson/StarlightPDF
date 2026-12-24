// The panel that puts several pages on each sheet.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { it } from "node:test";
import { corpus, inTray, LIMIT, onTool, type ToolPage } from "./tool.mts";

const LINKS = corpus("insert", "links.pdf");
const LINKS_TRAY = ["links.pdf", "Page 1", "Page 2", "Page 3"];
const FORM = corpus("split", "form-fields.pdf");
const PROTECTED = corpus("encryption", "r4-aes-128.pdf");
/** Points per millimetre: an inch is 72 of the one and 25.4 of the other. */
const MM = 72 / 25.4;
/** ISO 216 A4 and A3, upright, in points. */
const [A4, A3] = [
  [210 * MM, 297 * MM],
  [297 * MM, 420 * MM],
];
const LEFT_OUT = 'document.querySelector("[role=dialog] .left-out")?.textContent ?? null';
const ANNOTATIONS = `let count = 0;
for (let index = 0; index < await pdf.pageCount(); index += 1) {
  count += (await Array.fromAsync((await pdf.page({ index })).annotations())).length;
}
return count;`;
/** Whether the key that makes the sheets is disabled. */
const REFUSED =
  '[...document.querySelectorAll("[role=dialog] button")].find((key) => nameOf(key) === "Make sheets")?.ariaDisabled === "true"';

/** Page script: a document of `count` pages of `size` points. */
function blankPages(count: number, [width, height]: readonly number[] = [612, 792]): string {
  return `const pdf = await Document.create();
for (let index = 0; index < ${count}; index += 1) {
  await pdf.insertBlankPage({ height: ${height}, width: ${width} });
}`;
}

/** The sizes of the pages of the file `name` as it downloads, in points. */
async function sizesOf(page: ToolPage, name: string): Promise<(readonly number[])[]> {
  return (await page.pages(name)).map(({ size }) => size);
}

/** `sizes` in tenths of a point, as the library writes numbers to a few digits. */
function near(sizes: readonly (readonly number[])[]): number[][] {
  return sizes.map((sides) => sides.map((side) => Math.round(side * 10)));
}

function sheets(count: number, size: readonly number[] = []): number[][] {
  return near(Array.from({ length: count }, () => size));
}

/** What each sheet draws: the scale and place of each page on it, as its operators have them (ISO 32000-2:2020, 8.3.4). */
function placesOf(content: string): number[][] {
  return [...content.matchAll(/q (?<matrix>[-\d. ]+) cm/gu)].map(({ groups }) =>
    (groups?.["matrix"] ?? "").split(" ").map((number) => Number(number)),
  );
}

it("five pages, two on each, make three sheets in a new file beside theirs, as one step", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.give("five.pdf", blankPages(5));
    const five = ["five.pdf", ...[1, 2, 3, 4, 5].map((number) => `Page ${number}`)];
    assert.deepEqual(...(await page.desk(five)));
    await page.click("Pages per sheet");
    await page.check("2");
    await page.fill("Margin in mm", "10");
    const makes = 'document.querySelector("[role=dialog] .makes")?.textContent.includes("3 sheets")';
    assert.equal(await page.settled(makes, true), true);
    await page.click("Make sheets");
    const made = "five (2 per sheet).pdf";
    assert.deepEqual(...(await page.desk(five, [made, "Page 1", "Page 2", "Page 3"])));
    const pages = await page.pages(made);
    // Upright pages are largest side by side on a sheet on its side.
    assert.deepEqual(near(pages.map(({ size }) => size)), sheets(3, A4.toReversed()));
    assert.deepEqual(
      pages.map(({ content }) => placesOf(content).length),
      [2, 2, 1],
    );
    // Three margins across and two down leave each page 133.5 by 190 mm: the width is what limits 612 by 792 points.
    const scale = (133.5 * MM) / 612;
    const [bottom, left] = [(210 * MM - 792 * scale) / 2, 10 * MM];
    assert.deepEqual(
      near(placesOf(pages[0]?.content ?? "")),
      near([
        [scale, 0, 0, scale, left, bottom],
        [scale, 0, 0, scale, left + 143.5 * MM, bottom],
      ]),
    );
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(five)));
  });
});

it("the layout follows the pages, unless the user chooses", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("wide.pdf", blankPages(7, [842, 595]));
    await page.click("Pages per sheet");
    // Wide pages go one above the other.
    await page.check("2");
    await page.click("Make sheets");
    assert.deepEqual(near(await sizesOf(page, "wide (2 per sheet).pdf")), sheets(4, A4));
    await page.click("Undo");
    await page.click("Pages per sheet");
    await page.check("Custom");
    await page.fill("Columns", "3");
    await page.fill("Rows", "1");
    await page.check("A3");
    await page.check("Portrait");
    await page.click("Make sheets");
    assert.deepEqual(near(await sizesOf(page, "wide (3 per sheet).pdf")), sheets(3, A3));
  });
});

it("numbers that leave the pages no room are refused", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(LINKS);
    await page.click("Pages per sheet");
    await page.check("Custom");
    await page.fill("Columns", "0");
    assert.equal(await page.settled(REFUSED, true), true);
    await page.fill("Columns", "9");
    assert.equal(await page.settled(REFUSED, false), false);
    // Ten margins of 30 mm are more than either side of A4.
    await page.fill("Margin in mm", "30");
    assert.equal(await page.settled(REFUSED, true), true);
    await page.check("A3");
    assert.equal(await page.settled(REFUSED, false), false);
  });
});

it("what the sheets leave out is said before, and stays in the original", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("plain.pdf", blankPages(2));
    await page.click("Pages per sheet");
    assert.equal(await page.settled(REFUSED, false), false);
    assert.equal(await page.settled(LEFT_OUT, null), null);
    for (const [file, tray, lost] of [
      [LINKS, LINKS_TRAY, ["links"]],
      [FORM, ["form-fields.pdf", "Page 1", "Page 2"], ["form fields"]],
      [corpus("bookmarks", "read.pdf"), ["read.pdf", ...[1, 2, 3, 4].map((number) => `Page ${number}`)], ["bookmarks"]],
      [corpus("split", "labels-wide.pdf"), ["labels-wide.pdf", "Page 1", "Page 2"], ["page labels"]],
    ] as const) {
      await page.choose(file);
      assert.deepEqual(...(await page.desk(["plain.pdf", "Page 1", "Page 2"], tray)));
      const [name = ""] = tray;
      await page.click(`Select ${name}`, "checkbox");
      const told = `${JSON.stringify(lost)}.every((one) => (${LEFT_OUT})?.includes(one))`;
      assert.equal(await page.settled(told, true), true, name);
      await page.click("Undo");
    }
    await page.choose(LINKS);
    assert.deepEqual(...(await page.desk(["plain.pdf", "Page 1", "Page 2"], LINKS_TRAY)));
    const before = await page.read("links.pdf", ANNOTATIONS);
    assert.equal(Number(before) > 0, true);
    await page.click("Select links.pdf", "checkbox");
    await page.check("4");
    await page.click("Make sheets");
    assert.equal(await page.read("links (4 per sheet).pdf", ANNOTATIONS), 0);
    assert.equal(await page.read("links.pdf", ANNOTATIONS), before);
  });
});

it("a loss without a name is said beside others, and none that another page has", { timeout: LIMIT }, async () => {
  // Its article threads (ISO 32000-2:2020, 12.4.3) have no name of their own.
  const threads = (await readFile(corpus("split", "threads.pdf"))).join(",");
  await onTool(async (page) => {
    await page.give(
      "threads.pdf",
      `const pdf = await Document.open(await Source.fromBytes(new Uint8Array([${threads}])));
await pdf.addBookmark(null, { target: "#page=1", title: "Start" });`,
    );
    await page.click("Pages per sheet");
    const both = `["bookmarks", "document settings"].every((one) => (${LEFT_OUT})?.includes(one))`;
    assert.equal(await page.settled(both, true), true);
  });
  await onTool(async (page) => {
    await page.give(
      "marked.pdf",
      `${blankPages(2)}
await (await pdf.page({ index: 0 })).addAnnotation(null, { height: 9, kind: "Redact", width: 9, x: 9, y: 9 });`,
    );
    await page.pick("marked.pdf", 2);
    await page.click("Pages per sheet");
    assert.equal(await page.settled(REFUSED, false), false);
    assert.equal(await page.settled(LEFT_OUT, null), null);
  });
});

it("a file whose password was removed goes onto sheets", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PROTECTED);
    await page.fill("Password", "user");
    await page.press("enter");
    await page.click("Unlock");
    await page.click("Pages per sheet");
    await page.check("4");
    await page.click("Make sheets");
    assert.equal(
      await page.read("r4-aes-128 (4 per sheet).pdf", "return (await pdf.encryption()).cipher;"),
      "Unencrypted",
    );
  });
});

it("of several files it is said which loses what, once if all lose the same", { timeout: LIMIT }, async () => {
  const marked = `${blankPages(1)}
await (await pdf.page({ index: 0 })).addAnnotation(null, { height: 9, kind: "Redact", width: 9, x: 9, y: 9 });`;
  const booked = `${blankPages(1)}
await pdf.addBookmark(null, { target: "#page=1", title: "Start" });`;
  /** Of each line, the files and losses it names. */
  const named = `[...document.querySelectorAll("[role=dialog] .left-out p")].map((line) =>
  ["a.pdf", "b.pdf", "c.pdf", "bookmarks", "comments"].filter((name) => line.textContent.includes(name))).filter(({ length }) => length > 0)`;
  await onTool(async (page) => {
    await page.give("a.pdf", marked);
    await page.give("b.pdf", booked);
    await page.give("c.pdf", blankPages(1));
    assert.deepEqual(...(await page.desk(["a.pdf", "Page 1"], ["b.pdf", "Page 1"], ["c.pdf", "Page 1"])));
    await page.click("Pages per sheet");
    const each = [
      ["a.pdf", "comments"],
      ["b.pdf", "bookmarks"],
    ];
    assert.deepEqual(await page.settled(named, each), each);
  });
  await onTool(async (page) => {
    await page.give("a.pdf", booked);
    await page.give("b.pdf", booked);
    assert.deepEqual(...(await page.desk(["a.pdf", "Page 1"], ["b.pdf", "Page 1"])));
    await page.click("Pages per sheet");
    assert.deepEqual(await page.settled(named, [["bookmarks"]]), [["bookmarks"]]);
  });
});

it("the sheets of a protected file have no password, which is said before", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(PROTECTED);
    await page.fill("Password", "user");
    await page.press("enter");
    await page.run('await until("it", () => document.querySelector(".tray"));');
    await page.click("Pages per sheet");
    assert.equal(await page.settled(`(${LEFT_OUT})?.includes("password")`, true), true);
    await page.check("4");
    await page.click("Make sheets");
    const made = "r4-aes-128 (4 per sheet).pdf";
    const said = 'document.querySelector(".display-text").textContent.includes("without password")';
    assert.equal(await page.settled(said, true), true);
    // Without one it opens.
    assert.equal(await page.read(made, "return (await pdf.encryption()).cipher;"), "Unencrypted");
    assert.equal(await page.settled(`${inTray(made, "[data-mark=password]")}`, null), null);
    assert.equal(await page.settled(`${inTray("r4-aes-128.pdf", "[data-mark=password]")} !== null`, true), true);
  });
});

it("with nothing selected another try leaves out the sheets there are", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("two.pdf", blankPages(2));
    const [two, four, nine] = [
      ["two.pdf", "Page 1", "Page 2"],
      ["two (4 per sheet).pdf", "Page 1"],
      ["two (9 per sheet).pdf", "Page 1"],
    ];
    await page.click("Pages per sheet");
    await page.check("4");
    await page.click("Make sheets");
    assert.deepEqual(...(await page.desk(two, four)));
    await page.click("Pages per sheet");
    await page.check("9");
    await page.click("Make sheets");
    assert.deepEqual(...(await page.desk(two, nine, four)));
    // Selected they are pages like others.
    await page.click("Select two (4 per sheet).pdf", "checkbox");
    await page.click("Pages per sheet");
    await page.click("Make sheets");
    assert.deepEqual(...(await page.desk(two, nine, four, ["two (4 per sheet) (9 per sheet).pdf", "Page 1"])));
  });
});

it("sheets that were changed since are still sheets", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("two.pdf", blankPages(2));
    const two = ["two.pdf", "Page 1", "Page 2"];
    await page.click("Pages per sheet");
    await page.check("4");
    await page.click("Make sheets");
    assert.deepEqual(...(await page.desk(two, ["two (4 per sheet).pdf", "Page 1"])));
    await page.click("Resize");
    await page.check("A3");
    await page.click("Resize now");
    await page.run(`await until("the new size", () => [...document.querySelectorAll("[role=dialog] button")]
  .find((key) => nameOf(key) === "Resize now")?.ariaDisabled === "true" && !document.querySelector(".panel-cancel"));`);
    await page.click("Pages per sheet");
    await page.check("9");
    await page.click("Make sheets");
    assert.deepEqual(
      ...(await page.desk(two, ["two (9 per sheet).pdf", "Page 1"], ["two (4 per sheet).pdf", "Page 1"])),
    );
  });
});

it("what a panel says of its work never covers the field that has the focus", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(1360, 720);
    await page.choose(LINKS, FORM, corpus("bookmarks", "read.pdf"), corpus("split", "labels-wide.pdf"));
    await page.run('await until("all", () => document.querySelectorAll(".tray").length === 4);');
    await page.click("Pages per sheet");
    const told = 'document.querySelectorAll("[role=dialog] .left-out p").length > 3';
    assert.equal(await page.settled(told, true), true);
    /** The name of the field with the focus if it is in view. */
    const inView = `(() => {
  const field = document.activeElement;
  const { height, width, x, y } = field.getBoundingClientRect();
  return [y + 1, y + height - 1].every((at) => document.elementFromPoint(x + width / 2, at)?.closest(".fields"))
    ? nameOf(field) : null;
})()`;
    for (const least of ["0", "20rem", "60rem"]) {
      await page.run(`document.querySelector("[role=dialog] .left-out").style.minHeight = "${least}";
document.querySelector("[role=dialog] .fields :is(button, input):not([tabindex='-1'])").focus();`);
      await page.reach("Margin in mm");
      assert.equal(await page.settled(inView, "Margin in mm"), "Margin in mm", least);
      // Nor if it grows then.
      await page.run('document.querySelector("[role=dialog] .left-out").style.minHeight = "24rem";');
      assert.equal(await page.settled(inView, "Margin in mm"), "Margin in mm", `${least}, then more`);
    }
  });
});

it("in a low window what is made and its key stay in view, then the new file does", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.resize(1500, 720);
    for (const name of ["a.pdf", "b.pdf", "c.pdf"]) {
      await page.give(name, blankPages(2));
    }
    assert.deepEqual(...(await page.desk(...["a.pdf", "b.pdf", "c.pdf"].map((name) => [name, "Page 1", "Page 2"]))));
    await page.click("Select c.pdf", "checkbox");
    await page.click("Pages per sheet");
    await page.check("Custom");
    const hit = `["[role=dialog] .makes", "[role=dialog] [type=submit]"].map((selector) => {
  const found = document.querySelector(selector);
  const { height, width, x, y } = found?.getBoundingClientRect() ?? {};
  return [y + 1, y + height - 1].every((at) => found?.contains(document.elementFromPoint(x + width / 2, at)) ?? false);
})`;
    assert.deepEqual(await page.settled(hit, [true, true]), [true, true]);
    // Nor do they cover a field that gets the focus.
    await page.reach("Margin in mm");
    const clear = `(() => {
  const { height, width, x, y } = document.activeElement.getBoundingClientRect();
  return nameOf(document.activeElement) === "Margin in mm" && document.activeElement.contains(document.elementFromPoint(x + width / 2, y + height / 2));
})()`;
    assert.equal(await page.settled(clear, true), true);
    await page.click("Make sheets");
    const shown = `(() => {
  const { bottom, top } = [...document.querySelectorAll(".tray")].at(-1)?.getBoundingClientRect() ?? {};
  return document.querySelectorAll(".tray").length === 4 && top >= 0 && bottom <= innerHeight;
})()`;
    assert.equal(await page.settled(shown, true), true);
  });
});

it("only the selected pages go onto sheets, those of each file onto their own", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("one.pdf", blankPages(5));
    await page.give("two.pdf", blankPages(2));
    const [one, two] = [
      ["one.pdf", ...[1, 2, 3, 4, 5].map((number) => `Page ${number}`)],
      ["two.pdf", "Page 1", "Page 2"],
    ];
    assert.deepEqual(...(await page.desk(one, two)));
    await page.pick("one.pdf", 1);
    for (const number of [3, 5]) {
      await page.pick("one.pdf", number, "ctrlKey");
    }
    await page.pick("two.pdf", 2, "ctrlKey");
    await page.click("Pages per sheet");
    await page.check("2");
    await page.click("Make sheets");
    assert.deepEqual(
      ...(await page.desk(one, ["one (2 per sheet).pdf", "Page 1", "Page 2"], two, [
        "two (2 per sheet).pdf",
        "Page 1",
      ])),
    );
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(one, two)));
  });
});
