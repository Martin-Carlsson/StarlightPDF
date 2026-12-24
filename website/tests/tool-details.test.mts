// The panel for a file's information dictionary and bookmarks.
import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, inTray, LIMIT, onTool, pageOf, type ToolPage } from "./tool.mts";

const INFO = corpus("info", "full.pdf");
const BOOKMARKS = corpus("bookmarks", "read.pdf");
// What tests/conformance/info.tsv lists of full.pdf.
const BEFORE = {
  author: "日本語",
  creator: "Hand (written)",
  keywords: "PDF, 😀",
  producer: "StarlightPDF tests",
  subject: "Ελληνικά",
  title: "Café — € 5",
};
/** What screen readers were last told. */
const ANNOUNCED = "document.querySelector(\"[data-ui-sdk-announcer='']\")?.textContent ?? null";
const FIELDS = `Object.fromEntries(["Author", "Creator", "Keywords", "Producer", "Subject", "Title"].map((label) =>
  [label.toLowerCase(), [...document.querySelectorAll("[role=dialog] input")].find((input) =>
    nameOf(input) === label)?.value]))`;
const ROWS = `[...document.querySelectorAll("[role=dialog] [role=treeitem] .hint")]
  .map((target) => target.previousElementSibling.textContent)`;
/** The title of the bookmark with the focus, and whether it is open. */
const FOCUSED = `[
  document.activeElement?.querySelector(".hint")?.previousElementSibling.textContent,
  document.activeElement?.ariaExpanded,
]`;
const IN_TREE = 'document.activeElement?.getAttribute("role") === "treeitem"';
const LOSS = 'document.querySelector("[role=dialog] .left-out") !== null';
const TITLE = 'document.querySelector("[role=dialog] h2")?.textContent';
// The top level of read.pdf, whose first bookmark alone is open.
const SHOWN = ["Part — Løn", "Ωmega 𝄞", "Café ✓", "Named GoTo", "GoTo", "Web"];

/** The information dictionary of the file `name` as it downloads. */
async function infoOf(page: ToolPage, name: string): Promise<unknown> {
  return await page.read(
    name,
    `const { author, creator, keywords, producer, subject, title } = await pdf.infoDictionary();
return { author, creator, keywords, producer, subject, title };`,
  );
}

/** The titles and targets of the top bookmarks of the file `name` as it downloads. */
async function bookmarksOf(page: ToolPage, name: string): Promise<unknown> {
  return await page.read(
    name,
    `const found = [];
for await (const bookmark of pdf.bookmarks()) {
  const { target, title } = await bookmark.info();
  found.push([title, target]);
}
return found;`,
  );
}

/** Selects the bookmark `title` of the tree. */
async function pickBookmark(page: ToolPage, title: string): Promise<void> {
  await page.run(`(await until("the bookmark", () => [...document.querySelectorAll("[role=dialog] [role=treeitem] .hint")]
  .map((target) => target.previousElementSibling).find((found) => found.textContent === ${JSON.stringify(title)}))).click();`);
}

/** The titles, targets and children of all bookmarks of the file `name` as it downloads. */
async function treeOf(page: ToolPage, name: string): Promise<unknown> {
  return await page.read(
    name,
    `const read = async (bookmarks) => {
  const found = [];
  for await (const bookmark of bookmarks) {
    const { target, title } = await bookmark.info();
    found.push([title, target, await read(bookmark.children())]);
  }
  return found;
};
return await read(pdf.bookmarks());`,
  );
}

async function addBookmark(page: ToolPage, title: string, number: number): Promise<void> {
  await page.fill("New bookmark", title);
  await page.fill("Page", String(number));
  await page.press("enter");
}

it("the info dictionary is shown, only what is typed changes, and typing is one step", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(INFO);
    await page.click("Details");
    assert.deepEqual(await page.settled(FIELDS, BEFORE), BEFORE);
    // Reaching a field by Tab selects its text.
    await page.reach("Subject");
    await page.press("delete");
    await page.reach("Title");
    await page.type("Naïve");
    await page.type(" 名");
    const typed = { ...BEFORE, subject: "", title: "Naïve 名" };
    assert.deepEqual(await page.settled(FIELDS, typed), typed);
    assert.deepEqual(await infoOf(page, "full.pdf"), typed);
    await page.click("Undo");
    const undone = { ...BEFORE, subject: "" };
    assert.deepEqual(await page.settled(FIELDS, undone), undone);
    await page.click("Undo");
    assert.deepEqual(await page.settled(FIELDS, BEFORE), BEFORE);
  });
});

it("bookmarks are shown, and one is added after them", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(BOOKMARKS);
    await page.click("Details");
    assert.deepEqual(await page.settled(ROWS, SHOWN), SHOWN);
    assert.equal(await page.settled(LOSS, false), false);
    await page.reach("New bookmark");
    await page.type("Chapter");
    await page.reach("Page");
    await page.type("4");
    await page.press("enter");
    assert.deepEqual(await page.settled(ROWS, [...SHOWN, "Chapter"]), [...SHOWN, "Chapter"]);
    assert.equal(await page.settled(`(${ANNOUNCED}).includes("Chapter")`, true), true);
    // The targets of read.pdf as 12.3.2 of ISO 32000-2:2020 and RFC 8118 have them.
    assert.deepEqual(await bookmarksOf(page, "read.pdf"), [
      ["Part — Løn", "#page=2&view=Fit"],
      ["GoTo", "#page=4&zoom=200,20,20"],
      ["Web", "https://example.com/a"],
      ["Chapter", "#page=4"],
    ]);
    await pickBookmark(page, "Chapter");
    await page.click("Remove bookmark");
    assert.deepEqual(await page.settled(ROWS, SHOWN), SHOWN);
  });
});

it("a rearranged file says which bookmarks it loses, and keeps the others and those added, at their pages", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(BOOKMARKS);
    await page.click("Details");
    assert.deepEqual(await page.settled(ROWS, SHOWN), SHOWN);
    await addBookmark(page, "Chapter", 4);
    assert.deepEqual(await page.settled(ROWS, [...SHOWN, "Chapter"]), [...SHOWN, "Chapter"]);
    // The desk stays live beside the panel.
    await page.pick("read.pdf", 1);
    await page.click("Delete");
    assert.equal(await page.settled(LOSS, true), true);
    // The names inside "Part" go with the names of the file.
    const left = ["Part — Løn", "GoTo", "Web", "Chapter"];
    assert.deepEqual(await page.settled(ROWS, left), left);
    assert.deepEqual(await bookmarksOf(page, "read.pdf"), [
      ["Part — Løn", "#page=1&view=Fit"],
      ["GoTo", "#page=3&zoom=200,20,20"],
      ["Web", "https://example.com/a"],
      ["Chapter", "#page=3"],
    ]);
  });
});

it("of several files, one is picked; a merged one has the details of its first", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("blocks", "order.pdf"), INFO);
    const empty = Object.fromEntries(Object.keys(BEFORE).map((key) => [key, ""]));
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    await page.click("Details");
    assert.deepEqual(await page.settled(FIELDS, empty), empty);
    await page.reach("File");
    await page.press("enter");
    await page.click("full.pdf", "option");
    assert.deepEqual(await page.settled(FIELDS, BEFORE), BEFORE);
    assert.equal(await page.settled(TITLE, "Details of full.pdf"), "Details of full.pdf");
    await page.pick("order.pdf", 1);
    await page.shortcut("x");
    await page.pick("full.pdf", 1);
    await page.shortcut("v");
    assert.deepEqual(...(await page.desk(["full.pdf", "Page 1", "Page 2, page 1 of order.pdf"])));
    assert.deepEqual(await page.settled(FIELDS, BEFORE), BEFORE);
    await page.fill("Title", "Merged");
    assert.deepEqual(await infoOf(page, "full.pdf"), { ...BEFORE, title: "Merged" });
  });
});

it("untouched fields keep their line breaks", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const kept = { subject: "s\r\nt", title: "one\ntwo" };
    await page.give(
      "lines.pdf",
      `const pdf = await Document.create();
await pdf.insertBlankPage();
await pdf.setInfoDictionary(${JSON.stringify(kept)});`,
    );
    await page.click("Details");
    await page.fill("Author", "Ada");
    // Typed and taken back, it is as it was.
    await page.fill("Subject", "other");
    await page.fill("Subject", "st");
    const info = await page.read(
      "lines.pdf",
      `const { author, subject, title } = await pdf.infoDictionary();
return { author, subject, title };`,
    );
    assert.deepEqual(info, { author: "Ada", ...kept });
  });
});

it("redacting a file keeps the details changed before", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("redact", "mark-quads.pdf"));
    await page.click("Details");
    await page.fill("Title", "Kept");
    await page.fill("New bookmark", "Start");
    await page.press("enter");
    assert.deepEqual(await page.settled(ROWS, ["Start"]), ["Start"]);
    await page.click("Close");
    await page.click("Redact");
    // Its mark is enough.
    await page.click("Apply");
    assert.deepEqual(...(await page.display("mark-quads.pdf", "mark-quads.pdf redacted")));
    assert.equal(await page.read("mark-quads.pdf", "return (await pdf.infoDictionary()).title;"), "Kept");
    assert.deepEqual(await bookmarksOf(page, "mark-quads.pdf"), [["Start", "#page=1"]]);
  });
});

it("the bookmarks work by keyboard, as the tree view pattern of the ARIA APG has it", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(BOOKMARKS);
    await page.click("Details");
    assert.deepEqual(await page.settled(ROWS, SHOWN), SHOWN);
    await page.reach("Producer");
    for (let left = 40; left > 0 && !(await page.run(`return ${IN_TREE};`)); left -= 1) {
      await page.press("tab");
    }
    const [part, first, second, last] = ["Part — Løn", "Ωmega 𝄞", "Café ✓", "Web"];
    const steps = [
      ["right", first, null],
      ["down", second, null],
      ["up", first, null],
      ["left", part, "true"],
      ["left", part, "false"],
      ["right", part, "true"],
      ["end", last, null],
    ] as const;
    assert.deepEqual(await page.settled(FOCUSED, [part, "true"]), [part, "true"]);
    for (const [key, title, open] of steps) {
      await page.press(key);
      assert.deepEqual(await page.settled(FOCUSED, [title, open]), [title, open], key);
    }
  });
});

it("any bookmark added can be removed, and one whose page is gone is not lost unseen", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("insert", "target.pdf"));
    await page.click("Details");
    await addBookmark(page, "One", 1);
    await addBookmark(page, "Two", 2);
    assert.deepEqual(await page.settled(ROWS, ["One", "Two"]), ["One", "Two"]);
    await page.pick("target.pdf", 2);
    await page.click("Delete");
    assert.deepEqual(await page.settled(ROWS, ["One"]), ["One"]);
    assert.equal(await page.settled(LOSS, true), true);
    await page.click("Undo");
    assert.deepEqual(await page.settled(ROWS, ["One", "Two"]), ["One", "Two"]);
    await pickBookmark(page, "One");
    await page.click("Remove bookmark");
    assert.deepEqual(await page.settled(ROWS, ["Two"]), ["Two"]);
    assert.equal(await page.settled(`(${ANNOUNCED}).includes("One")`, true), true);
    assert.deepEqual(await bookmarksOf(page, "target.pdf"), [["Two", "#page=2"]]);
  });
});

it("a bookmark goes under the one selected, of the file or added, and with it when that is removed", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(BOOKMARKS);
    await page.click("Details");
    await pickBookmark(page, "Web");
    await addBookmark(page, "Under", 1);
    await pickBookmark(page, "Under");
    await addBookmark(page, "Deeper", 2);
    await page.click("Under Under", "checkbox");
    await addBookmark(page, "Last", 3);
    // Part, GoTo and Web as 12.3.2 of ISO 32000-2:2020 has them (tests/conformance/bookmarks.tsv).
    const [, , web, last] = (await treeOf(page, "read.pdf")) as unknown[];
    assert.deepEqual(web, ["Web", "https://example.com/a", [["Under", "#page=1", [["Deeper", "#page=2", []]]]]]);
    assert.deepEqual(last, ["Last", "#page=3", []]);
    await pickBookmark(page, "Under");
    await page.click("Remove bookmark");
    const [, , alone, still] = (await treeOf(page, "read.pdf")) as unknown[];
    assert.deepEqual([alone, still], [["Web", "https://example.com/a", []], last]);
  });
});

it("a bookmark to no page of the file, or without a title, is refused", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("insert", "target.pdf"));
    await page.click("Details");
    const invalid = `Object.fromEntries(["New bookmark", "Page"].map((name) => [name,
  [...document.querySelectorAll("[role=dialog] input")].find((input) => nameOf(input) === name)?.ariaInvalid]))`;
    for (const wrong of ["9", "0", "1.4"]) {
      await page.fill("New bookmark", "One");
      await page.fill("Page", wrong);
      await page.press("enter");
      const refused = { "New bookmark": null, Page: "true" };
      assert.equal(await page.settled(`(${invalid})["Page"]`, refused.Page), refused.Page, wrong);
      assert.deepEqual(await page.run(`return ${ROWS};`), [], wrong);
    }
    await page.fill("Page", "2");
    await page.fill("New bookmark", "  ");
    await page.press("enter");
    assert.equal(await page.settled(`(${invalid})["New bookmark"]`, "true"), "true");
    assert.deepEqual(await page.run(`return ${ROWS};`), []);
    await page.fill("New bookmark", " One ");
    await page.press("enter");
    assert.deepEqual(await page.settled(ROWS, ["One"]), ["One"]);
    assert.deepEqual(await bookmarksOf(page, "target.pdf"), [["One", "#page=2"]]);
  });
});

it("a field is set on all files in one step", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("insert", "target.pdf"), INFO);
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    await page.click("Details");
    assert.equal(await page.settled(TITLE, "Details of target.pdf"), "Details of target.pdf");
    await page.check("All 2 files");
    assert.equal(await page.settled(TITLE, "Details of all 2 files"), "Details of all 2 files");
    const author = '[...document.querySelectorAll("[role=dialog] input")].find((input) => nameOf(input) === "Author")';
    const differ = `[${author}?.value, ${author}?.placeholder !== ""]`;
    assert.deepEqual(await page.settled(differ, ["", true]), ["", true]);
    await page.fill("Author", "Ada");
    await page.type(" L.");
    assert.equal(((await infoOf(page, "target.pdf")) as typeof BEFORE).author, "Ada L.");
    assert.deepEqual(await infoOf(page, "full.pdf"), { ...BEFORE, author: "Ada L." });
    assert.deepEqual(await page.settled(differ, ["Ada L.", false]), ["Ada L.", false]);
    await page.click("Undo");
    assert.deepEqual(await infoOf(page, "full.pdf"), BEFORE);
    assert.equal(((await infoOf(page, "target.pdf")) as typeof BEFORE).author, "");
  });
});

it("the dates are shown and set, in the time zone they have", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(INFO);
    await page.click("Details");
    const year = `[...document.querySelectorAll("[data-slot=date-input-segment][data-type=year]")]`;
    const years = `${year}.map((segment) => segment.value ?? segment.textContent)`;
    assert.deepEqual(await page.settled(years, ["1998", "2024"]), ["1998", "2024"]);
    await page.run(`${year}[0].focus();`);
    await page.press("up");
    assert.deepEqual(await page.settled(years, ["1999", "2024"]), ["1999", "2024"]);
    // What tests/conformance/info.tsv lists of full.pdf, a year later.
    assert.deepEqual(
      await page.read(
        "full.pdf",
        "const { created, modified } = await pdf.infoDictionary();\nreturn [created, modified];",
      ),
      ["1999-12-23T19:52:00-08:00", "2024-02-29T12:34:56Z"],
    );
  });
});

it("notes on where the details are from are there only while they are true", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("images", "c2-b8.png"), corpus("bookmarks", "read.pdf"));
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    await page.click("Details");
    const note = 'document.querySelector("[role=dialog] .origin")?.textContent.trim() ?? ""';
    assert.equal(await page.settled(`(${note}) !== ""`, true), true);
    await page.fill("Title", "New");
    assert.equal(await page.settled(note, ""), "");
    // Of its own details there is nothing to say.
    await page.pick("read.pdf", 1);
    await page.click("Delete");
    await page.pick("read.pdf", 1);
    await page.fill("Title", "New");
    assert.equal(await page.settled(note, ""), "");
    // Renamed, they are from a file of another name.
    await page.click("Extract to a new file");
    await page.pick("read (2).pdf", 1);
    assert.equal(await page.settled(`(${note}).includes("read.pdf")`, true), true);
  });
});

it("the panel follows when its file leaves the desk", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(`globalThis.thrown = [];
for (const kind of ["error", "unhandledrejection"]) {
  addEventListener(kind, (event) => globalThis.thrown.push(String(event.message ?? event.reason)));
}`);
    await page.choose(corpus("insert", "target.pdf"), INFO);
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    await page.click("Select full.pdf", "checkbox");
    await page.click("Details");
    assert.deepEqual(await page.settled(FIELDS, BEFORE), BEFORE);
    await page.reach("Title");
    await page.click("More for full.pdf");
    await page.click("Remove", "menuitem");
    const empty = Object.fromEntries(Object.keys(BEFORE).map((key) => [key, ""]));
    assert.deepEqual(await page.settled(FIELDS, empty), empty);
    await page.click("More for target.pdf");
    await page.click("Remove", "menuitem");
    const none = 'document.querySelector("[role=dialog] .panel-body")?.textContent.trim()';
    assert.equal(await page.settled(none, "No files."), "No files.");
    await page.click("Undo");
    assert.deepEqual(await page.settled(FIELDS, empty), empty);
    assert.deepEqual(await page.run("return globalThis.thrown;"), []);
  });
});

/** Page script: a page, titled `title`, with `dates`. */
function titled(title: string, dates: object = {}): string {
  return `const pdf = await Document.create();
await pdf.insertBlankPage();
await pdf.setInfoDictionary(${JSON.stringify({ title, ...dates })});`;
}

/** Opens a.pdf, titled A, and b.pdf, titled B, with these dates, and the details of both. */
async function openBoth(page: ToolPage, first: object = {}, second: object = {}): Promise<void> {
  await page.give("a.pdf", titled("A", first));
  await page.give("b.pdf", titled("B", second));
  await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
  await page.click("Details");
  await page.check("All 2 files");
  await page.run(`await until("both titles", () => ${TITLE} === "Details of all 2 files");`);
}

async function titlesOf(page: ToolPage): Promise<unknown[]> {
  const title = "return (await pdf.infoDictionary()).title;";
  return [await page.read("a.pdf", title), await page.read("b.pdf", title)];
}

it("of all files but one gone, the bookmarks of that one are there", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await openBoth(page);
    await page.click("Select a.pdf", "checkbox");
    assert.equal(await page.settled(TITLE, "Details of a.pdf"), "Details of a.pdf");
    await addBookmark(page, "One", 1);
    assert.deepEqual(await page.settled(ROWS, ["One"]), ["One"]);
  });
});

it("a field that differs is emptied in all files only once asked for", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await openBoth(page);
    await page.fill("Title", "x");
    assert.deepEqual(await titlesOf(page), ["x", "x"]);
    await page.press("left");
    await page.press("delete");
    assert.deepEqual(await titlesOf(page), ["A", "B"]);
    await page.click("Clear in all 2 files");
    assert.equal(await page.settled("nameOf(document.activeElement)", "Title"), "Title");
    assert.deepEqual(await titlesOf(page), ["", ""]);
    // One step, and none for what was typed and erased.
    await page.click("Undo");
    assert.deepEqual(await titlesOf(page), ["A", "B"]);
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(["a.pdf", "Page 1"])));
  });
});

it("typing that comes to nothing is no step", { timeout: LIMIT }, async () => {
  /** Whether there is nothing to undo, and nothing to redo. */
  const none = `["Undo", "Redo"].map((name) =>
  [...document.querySelectorAll("button")].find((key) => nameOf(key) === name)?.ariaDisabled === "true")`;
  await onTool(async (page) => {
    await openBoth(page);
    await page.fill("Title", "x");
    await page.press("left");
    await page.press("delete");
    assert.deepEqual(await titlesOf(page), ["A", "B"]);
    assert.deepEqual(await page.settled(none, [false, true]), [false, true]);
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(["a.pdf", "Page 1"])));
    // What was undone before stays to be done again.
    assert.deepEqual(await page.settled(none, [false, false]), [false, false]);
    await page.click("Redo");
    assert.deepEqual(...(await page.desk(["a.pdf", "Page 1"], ["b.pdf", "Page 1"])));
    assert.deepEqual(await page.settled(none, [false, true]), [false, true]);
  });
  await onTool(async (page) => {
    await page.choose(INFO);
    await page.click("Details");
    await page.fill("Title", "x");
    assert.equal(((await infoOf(page, "full.pdf")) as typeof BEFORE).title, "x");
    await page.fill("Title", BEFORE.title);
    assert.deepEqual(await infoOf(page, "full.pdf"), BEFORE);
    assert.deepEqual(await page.settled(none, [false, true]), [false, true]);
    await page.click("Undo");
    assert.deepEqual(...(await page.desk()));
  });
});

it("a date is one value for all files in whatever zone, and is set as one", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Modified at the same moment.
    await openBoth(
      page,
      { created: "2024-01-05T10:00:00+01:00", modified: "2024-07-01T10:00:00+01:00" },
      { created: "2024-07-05T10:00:00+02:00", modified: "2024-07-01T11:00:00+02:00" },
    );
    const years = `[...document.querySelectorAll("[data-slot=date-input-segment][data-type=year]")]
  .map((year) => year.value ?? year.textContent)`;
    assert.deepEqual(await page.settled(years, ["", "2024"]), ["", "2024"]);
    await page.run('document.querySelector("[data-slot=date-input-segment]").focus();');
    for (const text of ["02", "03", "2020", "04", "05", "06", "a"]) {
      await page.type(text);
    }
    const created = "return (await pdf.infoDictionary()).created;";
    const [first, second] = [await page.read("a.pdf", created), await page.read("b.pdf", created)];
    assert.equal(String(first).slice(0, 19), "2020-02-03T04:05:06");
    assert.equal(first, second);
    assert.deepEqual(await page.settled(years, ["2020", "2024"]), ["2020", "2024"]);
    await page.click("Undo");
    assert.deepEqual(await page.settled(years, ["", "2024"]), ["", "2024"]);
  });
});

/** Page script: two pages and a bookmark to the first. */
function chapter(title: string): string {
  return `const pdf = await Document.create();
await pdf.insertBlankPage();
await pdf.insertBlankPage();
await pdf.addBookmark(null, { target: "#page=1", title: "${title}" });`;
}

it("a bookmark added is saved where the panel shows it, once pages have gone and come back", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.give("a.pdf", chapter("Chapter of A"));
    await page.give("b.pdf", chapter("Chapter of B"));
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    await page.click("Merge");
    await page.click("Details");
    const name = (await page.run('return nameOf(document.querySelector(".tray"));')) as string;
    await pickBookmark(page, "Chapter of B");
    await addBookmark(page, "Mine", 2);
    await page.pick(name, 3);
    await page.pick(name, 4, "ctrlKey");
    await page.click("Delete");
    assert.deepEqual(await page.settled(ROWS, ["Chapter of A", "Mine"]), ["Chapter of A", "Mine"]);
    assert.deepEqual(await treeOf(page, name), [
      ["Chapter of A", "#page=1", []],
      ["Mine", "#page=2", []],
    ]);
  });
  await onTool(async (page) => {
    await page.choose(corpus("insert", "target.pdf"), corpus("blocks", "order.pdf"));
    await page.run('await until("both", () => document.querySelectorAll(".tray").length === 2);');
    await page.click("Details");
    await addBookmark(page, "Parent", 1);
    await pickBookmark(page, "Parent");
    await addBookmark(page, "Child", 2);
    await page.click("Close");
    const counts = `[...document.querySelectorAll(".tray")].map((tray) => tray.querySelectorAll("[role=option]").length)`;
    await page.drag(pageOf("target.pdf", 1), inTray("order.pdf", "[data-end]"));
    assert.deepEqual(await page.settled(counts, [1, 2]), [1, 2]);
    await page.drag(pageOf("order.pdf", 2), inTray("target.pdf", "[data-end]"));
    assert.deepEqual(await page.settled(counts, [2, 1]), [2, 1]);
    await page.pick("target.pdf", 1);
    await page.click("Details");
    assert.deepEqual(await page.settled(ROWS, ["Parent"]), ["Parent"]);
    await page.run('document.querySelector("[role=treeitem]").focus();');
    await page.press("right");
    assert.deepEqual(await page.settled(ROWS, ["Parent", "Child"]), ["Parent", "Child"]);
    assert.deepEqual(await treeOf(page, "target.pdf"), [["Parent", "#page=2", [["Child", "#page=1", []]]]]);
  });
});
