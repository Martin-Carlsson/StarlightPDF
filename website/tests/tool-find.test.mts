// Find: text in all files, what can be done with the matches, and the text of pages as a file.
import assert from "node:assert/strict";
import { it } from "node:test";
import { add, FIND, FOUND, find, type Line, pdfOf, WORDS } from "./text-pdf.mts";
import { corpus, inTray, LIMIT, onTool, unzip } from "./tool.mts";

/** The results: what is marked in each, and its page. */
const RESULTS = `[...document.querySelectorAll("[role=dialog] [role=option]")].map((option) =>
  [option.querySelector("mark").textContent, option.querySelector(".find-page").textContent].join(", "))`;
const HINTS = '[...document.querySelectorAll("[role=dialog] .hint")].map((hint) => hint.textContent.trim())';
const ASKED = /on 2 pages in 1 file\. Every word with a match goes whole/u;
const UNSUPPORTED = /^text-type0-identity-vertical\.pdf, page 1: It uses something that is not supported yet\./u;
const VERTICAL = corpus("render", "text-type0-identity-vertical.pdf");
const ENCRYPTED = corpus("encryption", "r4-aes-128.pdf");

const FOX: readonly (readonly Line[])[] = [
  [
    ["The Quick brown", 50, 300],
    ["fox jumps", 50, 280],
  ],
  [["nothing here", 50, 300]],
  [["a QUICK  BROWN and quick brown", 50, 300]],
];
const OTHER: readonly (readonly Line[])[] = [[["more quick brown bread", 50, 300]]];

it("a phrase is found in all files, in capitals or not, listed, and marked on the pages", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await add(page, { "fox.pdf": FOX, "other.pdf": OTHER });
    assert.deepEqual(...(await page.desk(["fox.pdf", "Page 1", "Page 2", "Page 3"], ["other.pdf", "Page 1"])));
    assert.equal(...(await find(page, "quick brown", "4 matches on 3 pages in 2 files")));
    const results = ["Quick brown, Page 1", "QUICK BROWN, Page 3", "quick brown, Page 3", "quick brown, Page 1"];
    assert.deepEqual(await page.settled(RESULTS, results), results);
    assert.deepEqual(
      ...(await page.desk(
        ["fox.pdf", "Page 1, 1 match", "Page 2", "Page 3, 2 matches"],
        ["other.pdf", "Page 1, 1 match"],
      )),
    );
    // It is right as the files change, and once they are back.
    await page.pick("fox.pdf", 3);
    await page.click("Delete");
    assert.equal(await page.settled(FOUND, "2 matches on 2 pages in 2 files"), "2 matches on 2 pages in 2 files");
    await page.click("Undo");
    assert.equal(await page.settled(FOUND, "4 matches on 3 pages in 2 files"), "4 matches on 3 pages in 2 files");
    await page.click("Clear selection");
    await page.click("Select pages with matches");
    assert.deepEqual(...(await page.display("3 pages in 2 files", "Ready")));
    // Not over two pages.
    assert.equal(...(await find(page, "here a", "No matches")));
    assert.deepEqual(...(await page.desk(["fox.pdf", "Page 1", "Page 2", "Page 3"], ["other.pdf", "Page 1"])));
  });
});

it("a result opens its page with the words that match outlined", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await add(page, { "fox.pdf": FOX, "other.pdf": OTHER });
    await page.pick("other.pdf", 1);
    await page.click("Rotate right");
    assert.equal(...(await find(page, "ck brown", "4 matches on 3 pages in 2 files")));
    for (const _ of [1, 2, 3]) {
      await page.press("down");
    }
    await page.press("enter");
    await page.shown();
    const shown = '[...document.querySelectorAll("[role=dialog] h2")].at(-1).textContent.trim()';
    assert.equal(await page.settled(shown, "other.pdf"), "other.pdf");
    // Down the turned page, by the widths of Helvetica: "more " takes 25.56 points, "quick" 23.34 and "brown" 27.23.
    const outlined = `[...document.querySelectorAll("rect.pointed")].map((place) =>
  ["y", "height"].map((side) => Math.round(Number(place.getAttribute(side)))))`;
    const words = [
      [76, 23],
      [102, 27],
    ];
    assert.deepEqual(await page.settled(outlined, words), words);
    // The line is 300 points from the side that is on the left now, and its letters are less than 10 high.
    const across = `[...document.querySelectorAll("rect.pointed")].every((place) => {
  const [from, width] = ["x", "width"].map((side) => Number(place.getAttribute(side)));
  return from < 300 && from + width > 307 && width < 14;
})`;
    assert.equal(await page.run(`return ${across};`), true);
    await page.press("escape");
    assert.equal(await page.settled("nameOf(document.activeElement)", FIND), FIND);
  });
});

it("text that reads from right to left is found as it is typed, on two lines too", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await add(page, {
      "hebrew.pdf": [
        [
          ["~ABCD", 50, 300],
          ["~BC", 50, 288],
        ],
      ],
    });
    const word = "\u05E9\u05DC\u05D5\u05DD";
    assert.equal(...(await find(page, word, "1 match on 1 page in 1 file")));
    assert.equal(...(await find(page, "\u05DC\u05D5", "2 matches on 1 page in 1 file")));
    assert.equal(...(await find(page, `${word} \u05DC\u05D5`, "1 match on 1 page in 1 file")));
  });
});

it("a phrase that goes on on the next line is found, outlined and redacted whole", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await add(page, {
      "wrapped.pdf": [
        [
          ["we met John", 50, 300],
          ["Smith at noon", 50, 288],
          // So far apart, a line this short is a block of its own.
          ["and then came some more of JOHN", 50, 200],
          ["SMITH", 50, 170],
        ],
        [["John Doe, Ann Smith", 50, 300]],
      ],
    });
    assert.equal(...(await find(page, "john smith", "2 matches on 1 page in 1 file")));
    const results = ["John Smith, Page 1", "JOHN SMITH, Page 1"];
    assert.deepEqual(await page.settled(RESULTS, results), results);
    await page.press("enter");
    await page.shown();
    // By the widths of Helvetica: "we met " takes 35.01 points, "John" 21.68 and "Smith" 25.56.
    const outlined = `[...document.querySelectorAll("rect.pointed")].map((place) =>
  ["x", "width"].map((side) => Math.round(Number(place.getAttribute(side)))))`;
    const words = [
      [85, 22],
      [50, 26],
    ];
    assert.deepEqual(await page.settled(outlined, words), words);
    await page.press("escape");
    await page.click("Redact matches");
    await page.click("Redact 2 matches");
    assert.equal(await page.settled(FOUND, "No matches"), "No matches");
    assert.deepEqual(await page.read("wrapped.pdf", WORDS), [
      ["and", "at", "came", "met", "more", "noon", "of", "some", "then", "we"],
      ["Ann", "Doe,", "John", "Smith"],
    ]);
  });
});

it("spaces of any kind and number are one, and ligatures and soft hyphens are as they read", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    // In WinAnsiEncoding 240 (octal) is a no-break space; the last line reads fi, a ligature, a soft hyphen, n and d.
    await add(page, {
      "odd.pdf": [
        [
          ["John   Smith", 50, 300],
          ["John\\240\\240Smith", 50, 250],
          ["~EFGH", 50, 200],
        ],
      ],
    });
    assert.equal(...(await find(page, " JOHN \u00A0 smith ", "2 matches on 1 page in 1 file")));
    assert.equal(...(await find(page, "find", "1 match on 1 page in 1 file")));
  });
});

it("redacting the matches removes their words alone, once it is agreed to, in one step", {
  timeout: LIMIT,
}, async () => {
  // The lines are so close that the boxes of their letters overlap.
  const text = pdfOf([
    [
      ["over the line", 50, 309.5],
      ["Agent Smithson, came", 50, 300],
      ["under the line", 50, 290.5],
    ],
    [["no name", 50, 300]],
    [["smith and Smith", 50, 300]],
  ]);
  await onTool(async (page) => {
    // Someone asks for the first line to go; that is not what is asked for here.
    await page.give(
      "secret.pdf",
      `const pdf = await Document.open(await Source.fromBytes(new TextEncoder().encode(${JSON.stringify(text)})));
const first = await pdf.page({ index: 0 });
await first.addAnnotation(null, { author: "Ann", height: 5, kind: "Redact", width: 60, x: 50, y: 84 });`,
    );
    assert.deepEqual(...(await page.desk(["secret.pdf", "Page 1", "Page 2", "Page 3"])));
    await page.pick("secret.pdf", 3);
    await page.click("Rotate right");
    await page.click("Clear selection");
    assert.equal(...(await find(page, "smith", "3 matches on 2 pages in 1 file")));
    await page.click("Redact matches");
    const title = 'document.querySelector("[role=alertdialog] h2")?.textContent ?? null';
    assert.equal(await page.settled(title, "Remove 3 matches?"), "Remove 3 matches?");
    const told = 'document.querySelector("[role=alertdialog]").innerText';
    assert.ok(ASKED.test(String(await page.run(`return ${told};`))));
    await page.click("Cancel");
    assert.equal(await page.settled(title, null), null);
    assert.deepEqual(
      ...(await page.desk(["secret.pdf", "Page 1, 1 match", "Page 2", "Page 3, turned 90°, 2 matches"])),
    );
    await page.click("Redact matches");
    await page.click("Redact 3 matches");
    // What is searched then is the file without them.
    assert.equal(await page.settled(FOUND, "No matches"), "No matches");
    assert.deepEqual(...(await page.display("secret.pdf", "3 matches redacted in secret.pdf")));
    assert.deepEqual(await page.read("secret.pdf", WORDS), [
      ["Agent", "came", "line", "line", "over", "the", "the", "under"],
      ["name", "no"],
      ["and"],
    ]);
    const marks = `const found = [];
for await (const mark of (await pdf.page({ index: 0 })).annotations()) {
  const { author, kind } = await mark.info();
  found.push([kind, author]);
}
return found;`;
    assert.deepEqual(await page.read("secret.pdf", marks), [["Redact", "Ann"]]);
    await page.click("Undo");
    assert.equal(await page.settled(FOUND, "3 matches on 2 pages in 1 file"), "3 matches on 2 pages in 1 file");
  });
});

it("what is not searched is named, with why", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(ENCRYPTED);
    await page.fill("Password", "user");
    await page.press("enter");
    await page.run('await until("it is remembered", () => document.querySelector(".kept"));');
    await page.reload();
    await add(page, { "fox.pdf": [...FOX, []] });
    await page.choose(VERTICAL);
    assert.equal(...(await find(page, "quick", "3 matches on 2 pages in 1 file")));
    const hints = (await page.run(`return ${HINTS};`)) as string[];
    assert.equal(hints[0], "r4-aes-128.pdf: Enter the file's password first.");
    assert.ok(UNSUPPORTED.test(hints[1] ?? ""), hints[1]);
    assert.equal(hints[2], "1 page without text in fox.pdf.");
  });
});

it("reading shows on the display, stops when cancelled, and goes on when asked", { timeout: LIMIT }, async () => {
  const pages = Array.from({ length: 40 }, () => [["a quick word", 50, 300]] as const);
  await onTool(async (page) => {
    await add(page, { "long.pdf": pages });
    await page.click("Find");
    // From page 11 on it waits.
    await page.run(`const { prototype } = globalThis.starlightpdf.Page;
const { blocks } = prototype;
const gate = Promise.withResolvers();
globalThis.go = gate.resolve;
let asked = 0;
prototype.blocks = async function* (...given) {
  asked += 1;
  if (asked > 10) {
    await gate.promise;
  }
  yield* blocks.apply(this, given);
};`);
    await page.fill(FIND, "quick");
    assert.deepEqual(...(await page.display("long.pdf", "Reading text 11/40")));
    await page.click("Cancel reading text");
    await page.run("go();");
    const rest = "29 pages not read yet.";
    assert.deepEqual(await page.settled(`${HINTS}.slice(0, 1)`, [rest]), [rest]);
    await page.click("Read the rest");
    assert.equal(await page.settled(FOUND, "40 matches on 40 pages in 1 file"), "40 matches on 40 pages in 1 file");
  });
});

it("the text of the selection is saved, a file each, and copied", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await add(page, { "fox.pdf": FOX, "other.pdf": OTHER });
    assert.deepEqual(...(await page.desk(["fox.pdf", "Page 1", "Page 2", "Page 3"], ["other.pdf", "Page 1"])));
    await page.click("Find");
    const archive = unzip(await page.download("Save text"));
    assert.deepEqual(
      [...archive].map(([name, bytes]) => [name, new TextDecoder().decode(bytes)]),
      [
        ["fox.txt", "The Quick brown\nfox jumps\n\nnothing here\n\na QUICK BROWN and quick brown\n"],
        ["other.txt", "more quick brown bread\n"],
      ],
    );
    await page.pick("fox.pdf", 1);
    assert.equal(new TextDecoder().decode(await page.download("Save text")), "The Quick brown\nfox jumps\n");
    await page.run(`navigator.clipboard.write = async ([item]) => {
  globalThis.copied = await (await item.getType("text/plain")).text();
};`);
    assert.equal(await page.settled('document.querySelector(".display-cancel")', null), null);
    await page.click("Copy text");
    assert.equal(await page.settled("globalThis.copied", "The Quick brown\nfox jumps"), "The Quick brown\nfox jumps");
    assert.deepEqual(...(await page.display("1 page in fox.pdf", "Text of 1 file copied")));
  });
});

it("the shortcut opens Find from the tool, and the browser's own from there", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(`globalThis.kept = [];
addEventListener("keydown", (event) => event.key === "f" && globalThis.kept.push(event.defaultPrevented));`);
    await add(page, { "fox.pdf": FOX });
    assert.deepEqual(...(await page.desk(["fox.pdf", "Page 1", "Page 2", "Page 3"])));
    await page.run("document.activeElement.blur();");
    await page.shortcut("f");
    await page.run(`(${inTray("fox.pdf", "[role=option]")}).focus();`);
    await page.shortcut("f");
    assert.equal(await page.settled("nameOf(document.activeElement)", FIND), FIND);
    await page.shortcut("f");
    assert.deepEqual(await page.settled("globalThis.kept", [false, true, false]), [false, true, false]);
  });
});

/** The last page of the sample, by William Shakespeare. */
const ROMEO = [
  "O Romeo, Romeo, wherefore art thou Romeo?",
  "Deny thy father and refuse thy name.",
  "Or if thou wilt not, be but sworn my love",
  "And I’ll no longer be a Capulet.",
  "‘Tis but thy name that is my enemy:",
  "Thou art thyself, though not a Montague.",
  "What’s Montague? It is nor hand nor foot",
  "Nor arm nor face nor any other part",
  "Belonging to a man. O be some other name.",
  "What’s in a name? That which we call a rose",
  "By any other name would smell as sweet;",
  "So Romeo would, were he not Romeo call’d,",
  "Retain that dear perfection which he owes",
  "Without that title. Romeo, doff thy name,",
  "And for that name, which is no part of thee,",
  "Take all myself.",
];

it("the sample ends with a page of text, to find things in", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.click("Try a sample");
    const lines = `const lines = await Array.fromAsync((await pdf.page({ index: 6 })).blocks({ unit: "Line" }));
const { width } = await (await pdf.page({ index: 6 })).boundary();
const right = width - Math.max(...lines.map((line) => line.x + line.width));
return { lines: lines.map(({ text }) => text), margins: [lines[0].x, lines[0].y, right].map(Math.round) };`;
    await page.run('await until("the sample", () => document.querySelectorAll("[role=option]").length === 7);');
    // A line that wraps would be two; the longest leaves a margin at its right.
    assert.deepEqual(await page.read("sample.pdf", lines), { lines: ROMEO, margins: [48, 88, 54] });
    // Thrice in the first line, twice in the twelfth and once in the fourteenth.
    assert.equal(...(await find(page, "Romeo", "6 matches on 1 page in 1 file")));
  });
});
