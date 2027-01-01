// What the page editor puts on a page besides boxes and images: text, drawings, highlights, notes and links; and the
// annotations a file has already.
import assert from "node:assert/strict";
import { it } from "node:test";
import { add, type Line, wordsIn } from "./text-pdf.mts";
import { corpus, fileName, LIMIT, onTool, type Point, pageOf, raw, type ToolPage } from "./tool.mts";

type Tool = "Draw" | "Edit text" | "Hand" | "Highlight" | "Link" | "Note" | "Redact" | "Rotate right" | "Text" | "Undo";

const BOARD = 'document.querySelector("svg[role=group]")';
const SAID = 'document.querySelector(".editor-said").textContent';
const FOCUSED = "document.activeElement && nameOf(document.activeElement)";
/** Page expression: the text of each row of the edits. */
const ROWS =
  '[...document.querySelectorAll("[role=dialog] .edit-row")].map((row) => row.innerText.replace(/\\s+/gu, " "))';
/** Page expression: the fields of the text of an edit. */
const TEXTS = '[...document.querySelectorAll("[role=dialog] textarea")].filter((text) => nameOf(text) === "Text")';
/** Page expression: whether Apply is off, and why. */
const APPLY = '[...document.querySelectorAll(".edits-end button")].map((key) => key.ariaDisabled).join()';
const [WIDTH, HEIGHT] = [300, 400];
const [RED, WHITE] = [
  [255, 0, 0],
  [255, 255, 255],
];
/** Every glyph of Courier is this wide, in font sizes (its AFM file: 600 of 1000). */
const COURIER = 0.6;

/** Page script: a page with words in Courier at 10 points: "alpha" starts at 40, and each letter is 6 wide. */
const WORDS = `const pdf = await Document.create();
const made = await pdf.insertBlankPage({ height: ${HEIGHT}, width: ${WIDTH} });
await made.drawText(null, { font: "Courier", fontSize: 10, text: "alpha beta gamma\\ndelta", x: 40, y: 40 });`;
/** Page script: the annotations of page 1 of \`pdf\`. */
const ANNOTATIONS = `const found = [];
for await (const annotation of (await pdf.page({ index: 0 })).annotations()) {
  const { author, color, contents, height, kind, quads, target, width, x, y } = await annotation.info();
  if (kind !== "Popup") {
    found.push({ author, box: [x, y, width, height].map(Math.round), color, contents, kind, quads, target });
  }
}
return found;`;
/** Page script: the words of page 1 of \`pdf\`, with their places to a tenth of a point. */
const READ = `return (await Array.fromAsync((await pdf.page({ index: 0 })).blocks({ unit: "Word" })))
  .map(({ height, text, width, x, y }) => ({ height, text, width, x: Math.round(10 * x) / 10, y: Math.round(10 * y) / 10 }));`;

interface Read {
  readonly author: string;
  readonly box: readonly number[];
  readonly color: string;
  readonly contents: string;
  readonly kind: string;
  readonly quads: readonly number[];
  readonly target: string;
}

interface Word {
  readonly height: number;
  readonly text: string;
  readonly width: number;
  readonly x: number;
  readonly y: number;
}

/** Opens the file that page script makes, on its first page. */
async function open(page: ToolPage, script: string): Promise<void> {
  await page.give("letter.pdf", script);
  await page.run(`await until("the page", () => ${pageOf("letter.pdf", 1)});`);
  await page.doubleClick(pageOf("letter.pdf", 1));
  await page.shown(1);
}

/** Presses a key of the editor whose name one of the console may have too. */
async function use(page: ToolPage, name: Tool): Promise<void> {
  const key = `document.querySelector("[role=dialog] [aria-label='${name}']:not([aria-disabled=true])")`;
  await page.run(`(await until("${name}", () => ${key})).click();`);
}

/** Drags on the page from `from` to `to`, in points of a page of `size`. */
async function drag(
  page: ToolPage,
  from: readonly [x: number, y: number],
  to: readonly [x: number, y: number],
  [width, height]: readonly [width: number, height: number] = [WIDTH, HEIGHT],
): Promise<void> {
  const [start, end] = [from, to].map(([x, y]): Point => ({ x: x / width, y: y / height }));
  await page.sweep(BOARD, start ?? { x: 0, y: 0 }, end ?? { x: 0, y: 0 });
}

async function apply(page: ToolPage): Promise<void> {
  await page.click("Apply");
  await page.run(`await until("the end", () => ${SAID}.startsWith("Applied."));`);
  await page.click("Close");
  await page.run('await until("the files", () => !document.querySelector("[role=dialog]"));');
}

const BLANK = `const pdf = await Document.create();
await pdf.insertBlankPage({ height: ${HEIGHT}, width: ${WIDTH} });`;

it("draws text where its box is, wrapped in it, in its colour", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, BLANK);
    await use(page, "Text");
    await drag(page, [30, 200], [150, 230]);
    assert.equal(await page.settled(FOCUSED, "Text"), "Text");
    await page.type("Hello wide world of words");
    // An I of 100 points beside it, whose stem is all of its middle.
    await drag(page, [200, 250], [290, 280]);
    await page.type("I");
    await page.fill("Size, points", "100");
    await page.fill("Colour, as a code", "#ff0000");
    await page.press("enter");
    await apply(page);
    const words = (await page.read("letter.pdf", READ)) as Word[];
    assert.deepEqual(
      words.map(({ text }) => text),
      ["Hello", "wide", "world", "of", "words", "I"],
    );
    assert.deepEqual([words[0]?.x, words[0]?.y], [30, 200]);
    assert.ok(words.slice(0, 5).every(({ width, x }) => x >= 30 && x + width <= 150));
    assert.ok(words.some(({ x, y }) => x === 30 && y > 200));
    // Helvetica's I is 278 of 1000 wide with its stem in the middle, and its capitals are 718 high (its AFM file).
    assert.deepEqual(
      await page.colours("letter.pdf", [
        [213.9, 310],
        [203, 310],
      ]),
      [RED, WHITE],
    );
  });
});

it("turns text with its page", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, BLANK);
    await use(page, "Text");
    await drag(page, [30, 200], [230, 220]);
    await page.type("Turned");
    await use(page, "Rotate right");
    await page.shown(1);
    await apply(page);
    const [word] = (await page.read("letter.pdf", READ)) as Word[];
    assert.ok(word);
    // Its first line hung from 200 and started at 30: it now hangs leftwards from 400 - 200 and starts 30 down.
    assert.equal(word.y, 30);
    assert.equal(Math.round(word.x + word.width), HEIGHT - 200);
    assert.ok(word.height > word.width);
  });
});

it("names the characters that the fonts lack, and applies none of it until they are gone", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await open(page, BLANK);
    await use(page, "Text");
    await drag(page, [30, 200], [230, 220]);
    await page.type("One 漢 two");
    const why = 'document.querySelector("[role=dialog] [data-slot=field-error]")?.textContent';
    const lacking = "The fonts do not have “漢”";
    assert.equal(await page.settled(why, lacking), lacking);
    assert.equal(await page.settled(APPLY, "true"), "true");
    await page.fill("Text", "One two");
    await apply(page);
    const words = (await page.read("letter.pdf", READ)) as Word[];
    assert.deepEqual(
      words.map(({ text }) => text),
      ["One", "two"],
    );
  });
});

it("draws rectangles, ellipses, lines and by hand", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, BLANK);
    await use(page, "Draw");
    await page.fill("Line, as a code", "#ff0000");
    await page.press("enter");
    await page.fill("Line width, points", "4");
    await drag(page, [60, 100], [120, 160]);
    await page.check("Ellipse");
    await drag(page, [180, 100], [240, 160]);
    await page.check("Line");
    await drag(page, [60, 200], [240, 260]);
    await page.check("Pen");
    await drag(page, [60, 300], [240, 300]);
    const rows = ["Page 1, rectangle 1", "Page 1, ellipse 1", "Page 1, line 1", "Page 1, pen line 1"];
    assert.deepEqual(await page.settled(ROWS, rows), rows);
    await apply(page);
    assert.deepEqual(
      await page.colours("letter.pdf", [
        // The side of the rectangle, its corner and its middle.
        [60, 130],
        [61, 101],
        [90, 130],
        // The same of the ellipse, which does not reach its corner.
        [180, 130],
        [181, 101],
        [210, 130],
        // The middle of the line, and beside it.
        [150, 230],
        [150, 245],
        [150, 300],
        [150, 310],
      ]),
      [RED, RED, WHITE, RED, WHITE, WHITE, RED, WHITE, RED, WHITE],
    );
  });
});

it("highlights the words dragged over, and by key the next one too", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, WORDS);
    await use(page, "Highlight");
    await page.run(
      'await until("the words", () => [...document.querySelectorAll("button")].some((key) => key.textContent.trim() === "Mark a word" && !key.ariaDisabled));',
    );
    // From within "beta" to within "gamma".
    const [beta, gamma] = [40 + 6 * 10 * COURIER, 40 + 11 * 10 * COURIER];
    await drag(page, [beta + 10, 45], [gamma + 10, 45]);
    const both = ["Page 1, highlight 1 beta gamma"];
    assert.deepEqual(await page.settled(ROWS, both), both);
    await page.fill("Comment, if any", "Check this");
    await apply(page);
    const [found] = (await page.read("letter.pdf", ANNOTATIONS)) as Read[];
    assert.equal(found?.kind, "Highlight");
    assert.equal(found.contents, "Check this");
    assert.equal(found.quads.length, 8);
    const [left, top, right, , low, bottom] = found.quads.map(Math.round);
    // The baseline is on 48, as Courier's is 0.8 below the top of its line.
    assert.deepEqual([left, right, low], [beta, gamma + 5 * 10 * COURIER, beta]);
    assert.ok(Number(top) <= 42 && Number(bottom) >= 48 && Number(bottom) < 56);
  });
});

it("extends a highlight by words with Shift and an arrow, over two lines", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, WORDS);
    await use(page, "Highlight");
    await page.run(
      'await until("the words", () => [...document.querySelectorAll("button")].some((key) => key.textContent.trim() === "Mark a word" && !key.ariaDisabled));',
    );
    const gamma = 40 + 11 * 10 * COURIER;
    await drag(page, [gamma + 2, 45], [gamma + 20, 45]);
    assert.equal(await page.settled(FOCUSED, "Highlight 1"), "Highlight 1");
    await page.pressShifted("right");
    const rows = ["Page 1, highlight 1 gamma delta"];
    assert.deepEqual(await page.settled(ROWS, rows), rows);
    await apply(page);
    const [found] = (await page.read("letter.pdf", ANNOTATIONS)) as Read[];
    assert.equal(found?.quads.length, 16);
    assert.deepEqual(
      [found?.quads[0], found?.quads[8]].map((x) => Math.round(Number(x))),
      [gamma, 40],
    );
  });
});

it("marks words on a cropped page that is turned as its text runs", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // The crop leaves 20 of the left and 30 of the top out.
    await open(page, `${WORDS}\nawait made.setBoundary({ height: 300, width: 280, x: 20, y: 70 });`);
    await use(page, "Rotate right");
    await page.shown(1);
    await use(page, "Highlight");
    await page.check("Underline");
    await page.run(
      'await until("the words", () => [...document.querySelectorAll("button")].some((key) => key.textContent.trim() === "Mark a word" && !key.ariaDisabled));',
    );
    // "alpha" was from 20 to 50 across and about 15 down; it now runs down from 20 to 50, 300 - 15 across.
    await drag(page, [285, 25], [285, 40], [300, 280]);
    const rows = ["Page 1, underline 1 alpha"];
    assert.deepEqual(await page.settled(ROWS, rows), rows);
    await apply(page);
    const [found] = (await page.read("letter.pdf", ANNOTATIONS)) as Read[];
    assert.equal(found?.kind, "Underline");
    const [topX, topY, , endY, lowX, lowY] = found.quads.map(Math.round);
    assert.deepEqual([topY, endY, lowY], [20, 50, 20]);
    // Its top is to the right of its bottom.
    assert.ok(Number(topX) > Number(lowX));
    assert.ok(Number(topX) <= 290 && Number(topX) >= 288);
  });
});

it("puts a note where the page is pressed, and by key", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, BLANK);
    await use(page, "Note");
    await drag(page, [200, 100], [200, 100]);
    assert.equal(await page.settled(FOCUSED, "Note"), "Note");
    assert.equal(await page.settled(APPLY, "true"), "true");
    await page.type("Two\nlines");
    await page.click("Add note");
    assert.equal(await page.settled("document.activeElement?.tagName", "TEXTAREA"), "TEXTAREA");
    await page.type("Middle");
    await apply(page);
    const found = (await page.read("letter.pdf", ANNOTATIONS)) as Read[];
    assert.deepEqual(
      found.map(({ box, contents, kind }) => [kind, contents, box]),
      [
        ["Note", "Two\nlines", [190, 90, 20, 20]],
        ["Note", "Middle", [WIDTH / 2 - 10, HEIGHT / 2 - 10, 20, 20]],
      ],
    );
  });
});

it("links to an address or a page, but runs no script", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, `${BLANK}\nawait pdf.insertBlankPage({ height: ${HEIGHT}, width: ${WIDTH} });`);
    await use(page, "Link");
    await drag(page, [50, 100], [150, 120]);
    await page.type(" JavaScript:alert(1)");
    const why = 'document.querySelector("[role=dialog] [data-slot=field-error]")?.textContent';
    assert.equal(await page.settled(why, "A link cannot run a script"), "A link cannot run a script");
    assert.equal(await page.settled(APPLY, "true"), "true");
    await page.fill("Address", "example.com/a b");
    await drag(page, [50, 200], [150, 220]);
    await page.check("Page of this file");
    await page.select("Page", "Page 2");
    await apply(page);
    const found = (await page.read("letter.pdf", ANNOTATIONS)) as Read[];
    assert.deepEqual(
      found.map(({ box, kind, target }) => [kind, target, box]),
      [
        ["Link", "https://example.com/a%20b", [50, 100, 100, 20]],
        ["Link", "#page=2", [50, 200, 100, 20]],
      ],
    );
  });
});

/** Page script: a page with a note, a highlight and a link. */
const NOTED = `${BLANK}
const made = await pdf.page({ index: 0 });
await made.addAnnotation(null, { author: "Ada", contents: "Old", kind: "Note", popup: true, x: 20, y: 20 });
await made.addAnnotation(null, { contents: "Goes", height: 20, kind: "Highlight", width: 100, x: 50, y: 50 });
await made.addAnnotation(null, { height: 20, kind: "Link", target: "https://example.org/", width: 100, x: 50, y: 90 });`;

it("changes and deletes the annotations that a file has already, in one step", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, NOTED);
    const there = ["Note Ada: Old", "Highlight Goes"];
    assert.deepEqual(await page.settled(ROWS, there), there);
    await page.click("Note Ada: Old");
    await page.fill("Text of note", "New");
    await page.click("Delete highlight 2");
    const rows = ["Note Ada: New", "Page 1, note New", "Page 1, highlight Deleted"];
    assert.deepEqual(await page.settled(ROWS, rows), rows);
    await use(page, "Link");
    await page.click("Link https://example.org/");
    await page.fill("Leads to", "https://example.net/");
    await apply(page);
    const said = (await page.read("letter.pdf", ANNOTATIONS)) as Read[];
    assert.deepEqual(
      said.map(({ author, box, contents, kind, target }) => [kind, author, contents, target, box]),
      [
        ["Note", "Ada", "New", "", [20, 20, 20, 20]],
        ["Link", "", "", "https://example.net/", [50, 90, 100, 20]],
      ],
    );
    await page.click("Undo");
    const back = (await page.read("letter.pdf", ANNOTATIONS)) as Read[];
    assert.deepEqual(
      back.map(({ contents, kind }) => [kind, contents]),
      [
        ["Note", "Old"],
        ["Highlight", "Goes"],
        ["Link", ""],
      ],
    );
  });
});

it("removes text put under a box of the same Apply", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, BLANK);
    await use(page, "Text");
    await drag(page, [30, 200], [230, 220]);
    await page.type("Secret");
    await use(page, "Redact");
    // Beside the text, so that it is not moved.
    await drag(page, [20, 190], [250, 240]);
    await apply(page);
    assert.deepEqual(await page.read("letter.pdf", READ), []);
  });
});

it("types text in the sheet on a phone, put there by a finger", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.touchOnly();
    await open(page, BLANK);
    await use(page, "Text");
    await page.touch(BOARD, [
      { x: 0.1, y: 0.5 },
      { x: 0.7, y: 0.6 },
    ]);
    assert.equal(await page.settled(FOCUSED, "Text"), "Text");
    await page.type("Phone");
    await apply(page);
    const [word] = (await page.read("letter.pdf", READ)) as Word[];
    assert.equal(word?.text, "Phone");
    assert.deepEqual([Math.round(word.x), Math.round(word.y)], [30, 200]);
  });
});

it("shows how the next edit looks once another tool is taken up", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, BLANK);
    await use(page, "Text");
    await drag(page, [30, 200], [230, 220]);
    await page.type("Before");
    await use(page, "Draw");
    await page.click("Fill", "checkbox");
    await drag(page, [100, 300], [200, 350]);
    await apply(page);
    const [word] = (await page.read("letter.pdf", READ)) as Word[];
    assert.equal(word?.text, "Before");
    // The left side of the shape, in the red that it has until another is chosen.
    const [[red = 0, green = 0] = []] = (await page.colours("letter.pdf", [[100, 325]])) as number[][];
    assert.ok(red > 2 * green);
  });
});

it("a drag with the note tool puts a note where it started, and redacts nothing", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, WORDS);
    await use(page, "Note");
    // Over "alpha".
    await drag(page, [45, 45], [65, 55]);
    assert.equal(await page.settled(FOCUSED, "Note"), "Note");
    await page.type("Here");
    const rows = ["Page 1, note 1 Here"];
    assert.deepEqual(await page.settled(ROWS, rows), rows);
    await apply(page);
    const [found] = (await page.read("letter.pdf", ANNOTATIONS)) as Read[];
    assert.deepEqual([found?.kind, found?.box], ["Note", [35, 35, 20, 20]]);
    const [word] = (await page.read("letter.pdf", READ)) as Word[];
    assert.equal(word?.text, "alpha");
  });
});

it("types what are shortcuts elsewhere, and moves in the text", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, `${BLANK}\nawait pdf.insertBlankPage({ height: ${HEIGHT}, width: ${WIDTH} });`);
    await use(page, "Text");
    await drag(page, [30, 200], [230, 220]);
    await page.type("12");
    for (const key of ["zero", "left", "zero", "home", "zero", "pageDown"] as const) {
      await page.press(key);
    }
    const text = `${TEXTS}.map(({ value }) => value).join()`;
    // One at the end, one before that and one before all.
    assert.equal(await page.settled(text, "01200"), "01200");
    const at = 'document.querySelector(".editor-count").textContent';
    assert.equal(await page.run(`return ${at};`), "Page 1 of 2");
  });
});

it("takes no text while it applies", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, BLANK);
    await use(page, "Text");
    await drag(page, [30, 200], [230, 220]);
    await page.type("Before");
    await page.run(`const { prototype } = globalThis.starlightpdf.Page;
const { drawText } = prototype;
const held = new Promise((done) => { globalThis.release = done; });
prototype.drawText = async function (...given) { await held; return drawText.apply(this, given); };`);
    await page.click("Apply");
    const takes = `${TEXTS}.map((text) => {
  text.focus();
  return document.activeElement === text;
})`;
    assert.deepEqual(await page.settled(takes, [false]), [false]);
    await page.run("globalThis.release();");
    await page.run(`await until("the end", () => ${SAID}.startsWith("Applied."));`);
  });
});

it("a highlight stays on its words: no shortcut copies it", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, WORDS);
    await use(page, "Highlight");
    await page.run(
      'await until("the words", () => [...document.querySelectorAll("button")].some((key) => key.textContent.trim() === "Mark a word" && !key.ariaDisabled));',
    );
    await drag(page, [45, 45], [60, 45]);
    assert.equal(await page.settled(FOCUSED, "Highlight 1"), "Highlight 1");
    await page.shortcut("d");
    await page.pressShifted("right");
    const rows = ["Page 1, highlight 1 alpha beta"];
    assert.deepEqual(await page.settled(ROWS, rows), rows);
  });
});

it("says that annotations cannot be read", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(`globalThis.starlightpdf.Page.prototype.annotations = async function* () {
  yield await Promise.reject(new Error("broken"));
};`);
    await open(page, NOTED);
    const said =
      'document.querySelector(".editor-side")?.textContent.includes("Some annotations in the file cannot be read")';
    assert.equal(await page.settled(said, true), true);
  });
});

it("changes the text of a note in the sheet on a phone", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.touchOnly();
    await open(page, NOTED);
    await page.run(
      `(await until("the edits", () => document.querySelector("[role=dialog] [aria-label^='Edits']"))).click();`,
    );
    await page.click("Note Ada: Old");
    assert.equal(await page.settled(FOCUSED, "Text of note"), "Text of note");
    const [least, most] = [200, 390];
    const wide = `((width) => width > ${least} && width < ${most})(document.activeElement.getBoundingClientRect().width)`;
    assert.equal(await page.settled(wide, true), true);
    await page.fill("Text of note", "New");
    await apply(page);
    const [found] = (await page.read("letter.pdf", ANNOTATIONS)) as Read[];
    assert.equal(found?.contents, "New");
  });
});

/** Page expression: whether the words of the page shown can be marked. */
const READY =
  '[...document.querySelectorAll("button")].some((key) => key.textContent.trim() === "Mark a word" && !key.ariaDisabled)';
/** Page expression: the errors of what is typed. */
const WHY = '[...document.querySelectorAll("[role=dialog] [data-slot=field-error]")].map((why) => why.textContent)';

it("links to email and phone addresses and hosts with a port, but nowhere else", { timeout: LIMIT }, async () => {
  const other = "Only web, email and phone addresses work, like https://example.com";
  await onTool(async (page) => {
    await open(page, BLANK);
    await use(page, "Link");
    // An address of email may start with a digit, and one of phone need not start with + (RFC 6068, RFC 3966).
    const links = [
      ["mailto:1@b.example", "mailto:1@b.example"],
      ["1@b.example", "mailto:1@b.example"],
      ["tel:5551234", "tel:5551234"],
      ["tel:+4687654321", "tel:+4687654321"],
      ["example.com:8080/a", "https://example.com:8080/a"],
      ["localhost:3000", "https://localhost:3000/"],
    ] as const;
    for (const [index, [typed]] of links.entries()) {
      await drag(page, [50, 40 * index + 20], [150, 40 * index + 40]);
      await page.fill("Address", typed);
      assert.deepEqual(await page.settled(WHY, []), []);
    }
    await drag(page, [50, 300], [150, 320]);
    for (const [typed, why] of [
      ["ftp:21", other],
      ["file:///etc/hosts", other],
      ["javascript:1", "A link cannot run a script"],
      ["1@b.example?subject=a", "This is not a web address"],
    ] as const) {
      await page.fill("Address", typed);
      assert.deepEqual(await page.settled(WHY, [why]), [why]);
    }
    await page.fill("Address", "example.com");
    await apply(page);
    const found = (await page.read("letter.pdf", ANNOTATIONS)) as Read[];
    assert.deepEqual(
      found.map(({ target }) => target),
      [...links.map(([, target]) => target), "https://example.com/"],
    );
  });
});

it("says which text runs off its page, on every page", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, `${BLANK}\nawait pdf.insertBlankPage({ height: ${HEIGHT}, width: ${WIDTH} });`);
    await use(page, "Text");
    await drag(page, [270, 100], [270, 100]);
    await page.type("Wednesday");
    // Below the page, once wrapped.
    await drag(page, [30, 370], [80, 390]);
    await page.type("some words on lines");
    // To the edge, not over it.
    await drag(page, [150, 200], [300, 220]);
    await page.type("fits");
    await page.check("Right");
    const rows = [
      "Page 1, text 1 Wednesday · Runs off the page",
      "Page 1, text 2 some words on lines · Runs off the page",
      "Page 1, text 3 fits",
    ];
    assert.deepEqual(await page.settled(ROWS, rows), rows);
    await page.click("Next page");
    await page.shown(2);
    assert.deepEqual(await page.settled(ROWS, rows), rows);
    await apply(page);
    const words = (await page.read("letter.pdf", READ)) as Word[];
    // By more than places are rounded.
    assert.deepEqual(
      words
        .filter(({ height, width, x, y }) => x + width > WIDTH + 1 || y + height > HEIGHT + 1)
        .map(({ text }) => text)
        .toSorted((one, other) => one.localeCompare(other)),
      ["lines", "Wednesday"],
    );
  });
});

it("underlines short words on the side that is below them, whichever way they run", { timeout: LIMIT }, async () => {
  // Each starts at a place in user space and runs at an angle: right, up, left and down.
  const lines: readonly Line[] = [
    ["of", 100, 300],
    ["of", 50, 100, 90],
    ["of", 200, 200, 180],
    ["of I", 250, 300, 270],
  ];
  await onTool(async (page) => {
    await add(page, { "letter.pdf": [lines] });
    await page.run(`await until("the page", () => ${pageOf("letter.pdf", 1)});`);
    await page.doubleClick(pageOf("letter.pdf", 1));
    await page.shown(1);
    await use(page, "Highlight");
    await page.check("Underline");
    assert.equal(await page.settled(READY, true), true);
    const middles = [
      [104, 96],
      [46, 296],
      [196, 204],
      [254, 104],
      // Helvetica's o, f, space and I are 556, 278, 278 and 278 of 1000 wide (its AFM file).
      [254, 112.5],
    ] as const;
    for (const at of middles) {
      await drag(page, at, at);
    }
    const rows = ["of", "of", "of", "of", "I"].map((text, index) => `Page 1, underline ${index + 1} ${text}`);
    assert.deepEqual(await page.settled(ROWS, rows), rows);
    await apply(page);
    const found = (await page.read("letter.pdf", ANNOTATIONS)) as Read[];
    // Which way each runs, and which way is up in it.
    const ways = found.map(({ quads: [x0 = 0, y0 = 0, x1 = 0, y1 = 0, x2 = 0, y2 = 0] }) =>
      [x1 - x0, y1 - y0, x0 - x2, y0 - y2].map((by) => Math.sign(Math.round(by))),
    );
    const down = [0, 1, 1, 0];
    assert.deepEqual(ways, [[1, 0, 0, -1], [0, -1, -1, 0], [-1, 0, 0, 1], down, down]);
  });
});

it("says that an image has no text to mark", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(`const canvas = new OffscreenCanvas(30, 40);
canvas.getContext("2d").fillRect(0, 0, 30, 40);
const files = new DataTransfer();
files.items.add(new File([await canvas.convertToBlob({ type: "image/png" })], "photo.png", { type: "image/png" }));
const input = await until("a file input", () => document.querySelector("input[type=file]"));
input.files = files.files;
input.dispatchEvent(new Event("change", { bubbles: true }));
await until("the page", () => document.querySelector(".tray [role=option]"));`);
    const first = 'document.querySelector(".tray [role=option]")';
    await page.doubleClick(first);
    await page.shown(1);
    await use(page, "Highlight");
    await page.sweep(BOARD, { x: 0.2, y: 0.2 }, { x: 0.8, y: 0.8 });
    assert.equal(await page.settled(SAID, "The page has no text to mark."), "The page has no text to mark.");
  });
});

it("says that the text of a page with vertical text, or in a Type 3 font without widths, cannot be read", {
  timeout: LIMIT,
}, async () => {
  const unread = '"The text of the page cannot be read: "';
  const hinted = `[...document.querySelectorAll("[role=dialog] .hint")].some((hint) => hint.textContent.startsWith(${unread}))`;
  const key = '[...document.querySelectorAll("button")].find((found) => nameOf(found) === "Mark a word")';
  const told = `document.getElementById(${key}?.getAttribute("aria-describedby"))?.textContent.trim().startsWith(${unread})`;
  await onTool(async (page) => {
    for (const path of [corpus("blocks", "vertical-lost.pdf"), corpus("blocks", "type3-widths-lost.pdf")]) {
      const name = fileName(path);
      await page.choose(path);
      await page.run(`await until("the page", () => ${pageOf(name, 1)});`);
      await page.doubleClick(pageOf(name, 1));
      await use(page, "Edit text");
      assert.equal(await page.settled(hinted, true), true, name);
      await use(page, "Highlight");
      assert.equal(await page.settled(told, true), true, name);
      await page.click("Close");
      await page.run('await until("the files", () => !document.querySelector("[role=dialog]"));');
    }
  });
});

it("edits and marks the text of a page that only selects a Type 3 font without widths", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await add(page, {
      "letter.pdf": [
        [
          ["alpha", 50, 300],
          ["!", 50, 200],
          ["beta", 50, 150],
        ],
      ],
    });
    await page.run(`await until("the page", () => ${pageOf("letter.pdf", 1)});`);
    await page.doubleClick(pageOf("letter.pdf", 1));
    await page.shown(1);
    await use(page, "Highlight");
    await page.click("Mark a word");
    const marked = ["Page 1, highlight 1 beta"];
    assert.deepEqual(await page.settled(ROWS, marked), marked);
    await use(page, "Edit text");
    const alpha = 'document.querySelector("svg[role=group] [data-paragraph]")';
    await page.run(`await until("the text", () => ${alpha});`);
    await page.sweep(alpha, { x: 0.5, y: 0.5 }, { x: 0.5, y: 0.5 });
    await page.run(`await until("its text", () => ${TEXTS}.some(({ value }) => value === "alpha"));`);
    await page.fill("Text", "gamma");
    await apply(page);
    assert.deepEqual(await wordsIn(page, "letter.pdf"), [["beta", "gamma"]]);
  });
});

it("shows links to pages as they are now", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give(
      "letter.pdf",
      `const pdf = await Document.create();
for (let count = 0; count < 3; count += 1) {
  await pdf.insertBlankPage({ height: ${HEIGHT}, width: ${WIDTH} });
}
const first = await pdf.page({ index: 0 });
for (const [index, target] of ["#page=3", "#page=2"].entries()) {
  await first.addAnnotation(null, { height: 20, kind: "Link", target, width: 100, x: 50, y: 50 * index + 50 });
}`,
    );
    await page.run(`await until("the page", () => ${pageOf("letter.pdf", 2)});`);
    await page.pick("letter.pdf", 2);
    await page.press("delete");
    await page.run(`await until("two pages", () => !${pageOf("letter.pdf", 3)});`);
    await page.doubleClick(pageOf("letter.pdf", 1));
    await page.shown(1);
    await use(page, "Link");
    const rows = ["Link #page=2", "Link Its page is not in the file"];
    assert.deepEqual(await page.settled(ROWS, rows), rows);
    // What it says already is no change.
    await page.click("Link #page=2");
    await page.fill("Leads to", "#page=1");
    await page.fill("Leads to", "#page=2");
    assert.deepEqual(await page.settled(ROWS, rows), rows);
    await page.fill("Leads to", "#page=1");
    await apply(page);
    const found = (await page.read("letter.pdf", ANNOTATIONS)) as Read[];
    assert.deepEqual(
      found.map(({ target }) => target),
      ["#page=1", ""],
    );
  });
});

const PLACE = "/Type /Annot /Rect [10 10 30 30]";
/** Page script: which of these texts are in any object of `pdf`. */
const KEPT = `let all = "";
for (let number = 1; number < 60; number += 1) {
  all += await pdf.object({ id: { generation: 0, number } });
}
return ["Asked", "Answered", "Agreed", "Apart"].filter((text) => all.includes(text));`;

/** Page script: a page with these annotations, the first of which is object 4. */
function annotated(...annotations: readonly string[]): string {
  return raw(
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [${annotations.map((_, index) => `${index + 4} 0 R`).join(" ")}] >>`,
    ...annotations.map((entries) => `<< ${PLACE} ${entries} >>`),
  );
}

it("deletes a note with its replies, says so, and leaves none of their text", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // A reply names what it is to (ISO 32000-2:2020, 12.5.6.2).
    await open(
      page,
      annotated(
        "/Subtype /Text /Contents (Asked)",
        "/Subtype /Text /Contents (Answered) /IRT 4 0 R",
        "/Subtype /Text /Contents (Agreed) /IRT 5 0 R",
        "/Subtype /Text /Contents (Apart)",
      ),
    );
    const there = ["Note Asked · 2 replies", "Note Answered · 1 reply", "Note Agreed", "Note Apart"];
    assert.deepEqual(await page.settled(ROWS, there), there);
    // What is typed in one that goes along goes too.
    await page.click("Note Agreed");
    await page.fill("Text of note", "Agreed again");
    await page.click("Delete note 1");
    const rows = ["Note Apart", "Page 1, note Deleted with its 2 replies"];
    assert.deepEqual(await page.settled(ROWS, rows), rows);
    await apply(page);
    assert.deepEqual(await page.read("letter.pdf", KEPT), ["Apart"]);
    await page.click("Undo");
    assert.deepEqual(await page.read("letter.pdf", KEPT), ["Asked", "Answered", "Agreed", "Apart"]);
  });
});

it("says that tags may keep traces of a note that is deleted", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // The tags name the note too (ISO 32000-2:2020, 14.7.5.3).
    await open(
      page,
      raw(
        "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 5 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Annots [4 0 R] >>",
        `<< ${PLACE} /Subtype /Text /Contents (Asked) /StructParent 0 >>`,
        "<< /Type /StructTreeRoot /K 6 0 R >>",
        "<< /Type /StructElem /S /Annot /P 5 0 R /Pg 3 0 R /K << /Type /OBJR /Obj 4 0 R >> >>",
      ),
    );
    await page.click("Delete note 1");
    await page.click("Apply");
    const said =
      "Applied. Replies to the annotations deleted, or their text, may still be in letter.pdf. Undo brings the original back.";
    assert.equal(await page.settled(SAID, said), said);
    assert.deepEqual(await page.read("letter.pdf", KEPT), []);
  });
});

it("does not edit a note with formatted text, or one that may have some, but deletes it", {
  timeout: LIMIT,
}, async () => {
  const fixed = `[...document.querySelectorAll("[role=dialog] textarea")].filter((text) => nameOf(text) === "Text of note")
  .map((text) => [text.disabled, text.closest("[data-slot=field]").querySelector("[data-slot=field-description]")?.textContent])`;
  // The same words, formatted (ISO 32000-2:2020, 12.5.6.2 and Annex K).
  const note = annotated(
    '/Subtype /Text /Contents (Asked) /RC (<body xmlns="http://www.w3.org/1999/xhtml"><p>Asked</p></body>)',
    "/Subtype /Text /Contents (Apart)",
  );
  await onTool(async (page) => {
    await open(page, note);
    await page.click("Note Asked");
    const rich = [[true, "Has formatted text, which cannot be edited here"]];
    assert.deepEqual(await page.settled(fixed, rich), rich);
    await page.click("Note Apart");
    await page.fill("Text of note", "Agreed");
    await page.click("Delete note 1");
    await apply(page);
    assert.deepEqual(await page.read("letter.pdf", KEPT), ["Agreed"]);
  });
  await onTool(async (page) => {
    await page.give("letter.pdf", note);
    await page.run(`await until("the page", () => ${pageOf("letter.pdf", 1)});
globalThis.starlightpdf.Document.prototype.object = async () => {
  throw new Error("broken");
};`);
    await page.doubleClick(pageOf("letter.pdf", 1));
    await page.shown(1);
    await page.click("Note Apart · Maybe replies");
    const unsure = [[true, "Cannot tell whether it has formatted text"]];
    assert.deepEqual(await page.settled(fixed, unsure), unsure);
    await page.click("Delete note 2");
    const rows = ["Note Asked · Maybe replies", "Page 1, note Deleted. Replies to it, if any, stay"];
    assert.deepEqual(await page.settled(ROWS, rows), rows);
  });
});

async function openFile(page: ToolPage, path: string): Promise<void> {
  const name = fileName(path);
  await page.choose(path);
  await page.run(`await until("the page", () => ${pageOf(name, 1)});`);
  await page.doubleClick(pageOf(name, 1));
  await page.shown(1);
}

/** Of each file (tests/corpus-generators/annotate.py), what is said of the replies of its first note, and which texts stay. */
const THREADS: readonly (readonly [path: string, row: string, fate: string, told: boolean, left: readonly string[]])[] =
  [
    [corpus("annotate", "thread-chain.pdf"), " · 1 reply", " with its reply", false, []],
    // The link that hides it still names it, and so keeps it.
    [corpus("annotate", "thread-hide.pdf"), "", "", true, ["Asked"]],
    [corpus("annotate", "thread-name.pdf"), " · 1 reply", " with its reply", false, []],
    [
      corpus("annotate", "thread-page.pdf"),
      " · Maybe replies",
      ". Replies to it, if any, stay",
      true,
      ["Asked", "Answered"],
    ],
    // Only the information of the file keeps them (ISO 32000-2:2020, 14.3.3).
    // Another note has the same text, or the same appearance.
    [corpus("annotate", "thread-text.pdf"), "", "", true, ["Asked"]],
    [corpus("annotate", "thread-look.pdf"), "", "", true, ["Answered"]],
    [corpus("annotate", "thread-info.pdf"), " · 1 reply", " with its reply", true, ["Asked"]],
    [corpus("annotate", "thread-info-reply.pdf"), "", "", true, ["Asked", "Answered"]],
    [corpus("annotate", "thread-string.pdf"), " · Maybe replies", ". Replies to it, if any, stay", true, ["Answered"]],
    // The library takes the last of a repeated key, here null, so nothing keeps the note.
    [
      corpus("annotate", "thread-repeated.pdf"),
      " · Maybe replies",
      ". Replies to it, if any, stay",
      true,
      ["Answered"],
    ],
    [
      corpus("annotate", "thread-stream.pdf"),
      " · Maybe replies",
      ". Replies to it, if any, stay",
      true,
      ["Asked", "Answered"],
    ],
  ];
for (const [path, row, fate, told, left] of THREADS) {
  const name = fileName(path);
  it(`deletes a note with what is surely a reply, and says if more may stay: ${name}`, { timeout: LIMIT }, async () => {
    await onTool(async (page) => {
      await openFile(page, path);
      assert.equal(await page.settled(`${ROWS}[0]`, `Note Asked${row}`), `Note Asked${row}`);
      await page.click("Delete note 1");
      const last = `Page 1, note Deleted${fate}`;
      assert.equal(await page.settled(`${ROWS}.at(-1)`, last), last);
      await page.click("Apply");
      await page.run(`await until("the end", () => ${SAID}.startsWith("Applied."));`);
      assert.equal(await page.settled(`${SAID}.includes("may still be in ${name}")`, told), told);
      assert.deepEqual(await page.read(name, KEPT), left);
    });
  });
}

it("does not edit a note whose formatted text is easily missed", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await openFile(page, corpus("annotate", "thread-rich.pdf"));
    await page.run('(await until("the note", () => document.querySelector("[role=dialog] .edit-row"))).click();');
    const fixed = `[...document.querySelectorAll("[role=dialog] textarea")].find((text) => nameOf(text) === "Text of note")?.disabled`;
    assert.equal(await page.settled(fixed, true), true);
  });
});

/** Selects what is named so on the page, to press keys on it. */
async function hold(page: ToolPage, name: string): Promise<void> {
  await page.run(`(await until("${name}", () =>
  [...document.querySelectorAll("[role=dialog] [data-slot=board-box]")].find((box) => nameOf(box) === "${name}"))).focus();`);
}

it("puts text, shapes, notes and links on a page that is turned, cropped and in units of 2 points", {
  timeout: LIMIT,
}, async () => {
  // 150 by 200 units of 2 points are left of it: 400 wide and 300 high once turned a quarter clockwise.
  const size = [400, 300] as const;
  await onTool(async (page) => {
    await open(
      page,
      raw(
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 300] /CropBox [20 30 170 230] /Rotate 90 /UserUnit 2 >>",
      ),
    );
    await use(page, "Text");
    await drag(page, [30, 200], [130, 220], size);
    await page.type("Placed");
    await use(page, "Draw");
    await page.fill("Line, as a code", "#ff0000");
    await page.press("enter");
    await page.fill("Line width, points", "4");
    await drag(page, [200, 200], [300, 260], size);
    await use(page, "Note");
    await drag(page, [200, 100], [200, 100], size);
    await page.type("Here");
    await use(page, "Link");
    await drag(page, [50, 100], [150, 120], size);
    await page.type("example.com");
    await apply(page);
    const found = (await page.read("letter.pdf", ANNOTATIONS)) as Read[];
    assert.deepEqual(
      found.map(({ box, kind }) => [kind, box]),
      [
        ["Note", [190, 90, 20, 20]],
        ["Link", [50, 100, 100, 20]],
      ],
    );
    const [word] = (await page.read("letter.pdf", READ)) as Word[];
    assert.deepEqual([word?.text, word?.x, word?.y], ["Placed", 30, 200]);
    // Its left side, beside it and its middle.
    const places = [
      [200, 230],
      [194, 230],
      [250, 230],
    ] as const;
    assert.deepEqual(await page.colours("letter.pdf", places), [RED, WHITE, WHITE]);
    // In user space x is 20 and half of what is down, y 30 and half of what is from the left (8.3.2.3, Table 31).
    const rect = `for (let number = 1; number < 60; number += 1) {
  const object = await pdf.object({ id: { generation: 0, number } });
  if (/\\/Subtype *\\/Link/u.test(object)) {
    return /\\/Rect *\\[(.*?)\\]/u.exec(object)[1].trim().split(/\\s+/u).map(Number);
  }
}
return null;`;
    assert.deepEqual(await page.read("letter.pdf", rect), [70, 55, 80, 105]);
  });
});

/** The words of `found` with where they start and the number of their line, by its height. */
function linesOf(found: readonly (readonly [word: string, x: number, y: number])[]): unknown[] {
  const tops = [...new Set(found.map(([, , y]) => Math.round(y)))];
  return found.map(([word, x, y]) => [word, x, tops.indexOf(Math.round(y))]);
}

it("wraps text on the page as it did before Apply", { timeout: LIMIT }, async () => {
  const text = "The quick brown fox jumps over the lazy dog, twice a day.";
  await onTool(async (page) => {
    await open(page, BLANK);
    await use(page, "Text");
    await drag(page, [30, 100], [130, 130]);
    await page.type(text);
    const words = '[...document.querySelectorAll("svg[role=group] text")]';
    const all = text.split(" ").length;
    assert.equal(await page.settled(`${words}.length`, all), all);
    const before = await page.run(`return ${words}.map((word) =>
  [word.textContent.trim(), Math.round(10 * Number(word.getAttribute("x"))) / 10, Number(word.getAttribute("y"))]);`);
    await apply(page);
    const after = (await page.read("letter.pdf", READ)) as Word[];
    assert.deepEqual(
      linesOf(after.map(({ text: word, x, y }) => [word, x, y] as const)),
      linesOf(before as [string, number, number][]),
    );
  });
});

/** Has the box `name` go by 3 and 2 points and grow by 2 and 3. */
async function moveAndResize(page: ToolPage, name: string): Promise<void> {
  await hold(page, name);
  for (const key of ["right", "right", "right", "down", "down"] as const) {
    await page.press(key);
  }
  for (const key of ["right", "right", "down", "down", "down"] as const) {
    await page.pressShifted(key);
  }
}

it("moves and resizes each kind by keyboard, a note only moves", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, BLANK);
    await use(page, "Text");
    await drag(page, [30, 40], [130, 60]);
    await page.type("Moved");
    await moveAndResize(page, "Text 1");
    await use(page, "Draw");
    await page.fill("Line, as a code", "#ff0000");
    await page.press("enter");
    await page.fill("Line width, points", "2");
    await drag(page, [60, 100], [120, 160]);
    await moveAndResize(page, "Rectangle 1");
    await use(page, "Note");
    await drag(page, [200, 100], [200, 100]);
    await page.type("Here");
    await moveAndResize(page, "Note 1");
    await use(page, "Link");
    await drag(page, [50, 300], [150, 320]);
    await page.type("example.com");
    await moveAndResize(page, "Link 1");
    await apply(page);
    const found = (await page.read("letter.pdf", ANNOTATIONS)) as Read[];
    assert.deepEqual(
      found.map(({ box, kind }) => [kind, box]),
      [
        ["Note", [193, 92, 20, 20]],
        ["Link", [53, 302, 102, 23]],
      ],
    );
    const [word] = (await page.read("letter.pdf", READ)) as Word[];
    assert.deepEqual([word?.x, word?.y], [33, 42]);
    // From 63 to 125 and from 102 to 165: each side, and beside it.
    const places = [
      [63, 130],
      [61, 130],
      [125, 130],
      [127, 130],
      [90, 102],
      [90, 165],
      [90, 167],
    ] as const;
    assert.deepEqual(await page.colours("letter.pdf", places), [RED, WHITE, RED, WHITE, RED, RED, WHITE]);
  });
});

/** Page expression: the places on the page of what is to go, in whole points, in the order drawn. */
const GOING = `[...${BOARD}.querySelectorAll(".going")].map((mark) => {
  const { height, width, x, y } = mark.getBBox();
  return [x, y, width, height].map(Math.round).join(" ");
})`;

it("strikes out on the page what is to be deleted, whatever it is and whichever tool is in hand", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await open(page, NOTED);
    assert.deepEqual(await page.settled(`${ROWS}.length`, 2), 2);
    await page.click("Delete note 1");
    await page.click("Delete highlight 2");
    await use(page, "Link");
    await page.click("Delete link 1");
    // Where NOTED has them.
    const all = ["20 20 20 20", "50 50 100 20", "50 90 100 20"];
    assert.deepEqual(await page.settled(GOING, all), all);
    await use(page, "Text");
    assert.deepEqual(await page.settled(GOING, all), all);
    await page.click("Put back highlight on page 1");
    const left = [all[0], all[2]];
    assert.deepEqual(await page.settled(GOING, left), left);
    await page.click("Apply");
    await page.run(`await until("the end", () => ${SAID}.startsWith("Applied."));`);
    assert.deepEqual(await page.settled(GOING, []), []);
  });
});

it("strikes out the replies that go with a note too", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, annotated("/Subtype /Text /Contents (Asked)", "/Subtype /Text /Contents (Answered) /IRT 4 0 R"));
    await page.click("Delete note 1");
    assert.equal(await page.settled(`${GOING}.length`, 2), 2);
  });
});

it("says on a small screen what each tool does on the page, until it did", { timeout: LIMIT }, async () => {
  const hint = 'document.querySelector(".editor-hint")?.textContent ?? null';
  await onTool(async (page) => {
    await page.touchOnly();
    await open(page, WORDS);
    assert.equal(await page.settled(hint, null), null);
    for (const [tool, said] of [
      ["Text", "Tap the page to place text"],
      ["Draw", "Drag on the page to draw"],
      ["Highlight", "Drag over text to mark it"],
      ["Note", "Tap the page to place a note"],
      ["Link", "Drag a box where the link goes"],
    ] as const) {
      await use(page, tool);
      assert.equal(await page.settled(hint, said), said);
    }
    await page.touch(BOARD, [
      { x: 0.2, y: 0.5 },
      { x: 0.6, y: 0.6 },
    ]);
    assert.equal(await page.settled(FOCUSED, "Address"), "Address");
    assert.equal(await page.settled(hint, null), null);
    // Of another tool it still shows.
    await page.touchOnly();
    await use(page, "Note");
    assert.equal(await page.settled(hint, "Tap the page to place a note"), "Tap the page to place a note");
  });
});
