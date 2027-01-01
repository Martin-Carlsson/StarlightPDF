// That Find never says that text is gone, or not there, when it is not known to be.
import assert from "node:assert/strict";
import { it } from "node:test";
import { add, FIND, FOUND, find, type Line, pdfOf, WORDS, wordsIn } from "./text-pdf.mts";
import { corpus, inTray, LIMIT, onTool, type ToolPage } from "./tool.mts";

const NONE = "No matches";
const ONE = "1 match on 1 page in 1 file";
const DIALOG = '(document.querySelector("[role=alertdialog]")?.innerText.replace(/\\s+/gu, " ") ?? "")';
const HINTS = '[...document.querySelectorAll("[role=dialog] .hint")].map((hint) => hint.textContent.trim())';
const STATUS = '[...document.querySelectorAll(".display-text > span")].at(-1)?.textContent.trim()';
const TOAST = '(document.querySelector("[data-slot=toast]")?.innerText.replace(/\\s+/gu, " ") ?? "")';
const TITLE = 'document.querySelector("[role=dialog] h2")?.textContent.trim() ?? null';
const REDACTED = /redacted/u;
/** Lines of 10 points, 12 apart, over a page of 300 by 400. */
const LINES: readonly Line[] = Array.from({ length: 28 }, (_, row) => [
  "and so on and on it goes over the page",
  40,
  40 + 12 * row,
]);
const HEBREW = "\u05E9\u05DC\u05D5\u05DD";

/** Asks to redact the matches, and agrees. */
async function redact(page: ToolPage, matches: string): Promise<void> {
  await page.click("Redact matches");
  await page.click(`Redact ${matches}`);
  await page.run(`await until("the end", () => !document.querySelector("[role=alertdialog], .display-cancel"));`);
}

/** Has the redactions of the library do nothing, or what `instead` says. */
async function sabotage(page: ToolPage, instead: string): Promise<void> {
  await page.run(`const { prototype } = globalThis.starlightpdf.Document;
const { applyRedactions } = prototype;
prototype.applyRedactions = async function (...given) { ${instead} };`);
}

it("slanted text goes whole, whatever lines it lies over", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const angles = [10, 30, 40, 44, 75];
    await add(page, {
      "stamp.pdf": angles.map((angle) => [...LINES, ["CONFIDENTIAL", angle > 60 ? 120 : 50, 60, angle, 36]]),
    });
    assert.equal(...(await find(page, "confidential", "5 matches on 5 pages in 1 file")));
    await redact(page, "5 matches");
    assert.equal(await page.settled(FOUND, NONE), NONE);
    // The letters of the stamp are more than 20 points high.
    const left = `const left = [];
for (let index = 0; index < await pdf.pageCount(); index += 1) {
  for await (const { height, text } of (await pdf.page({ index })).blocks({ unit: "Character" })) {
    if (height > 20) {
      left.push([index, text]);
    }
  }
}
return left;`;
    assert.deepEqual(await page.read("stamp.pdf", left), []);
  });
});

it("a match whose letters are still there is not said to be gone, and the file stays as it was", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await add(page, { "stays.pdf": [[["nothing", 50, 300]], [["a secret", 50, 300]]] });
    assert.equal(...(await find(page, "secret", ONE)));
    await sabotage(page, "");
    await redact(page, "1 match");
    const told = `${TOAST}.includes("stays.pdf") && ${TOAST}.includes("page 2")`;
    assert.equal(await page.settled(told, true), true);
    assert.equal(REDACTED.test(String(await page.run(`return ${STATUS};`))), false);
    assert.equal(await page.settled(FOUND, ONE), ONE);
    assert.deepEqual(await page.read("stays.pdf", WORDS), [["nothing"], ["a", "secret"]]);
  });
});

it("a match that shows only once others are gone is told of, with its page, and can go too", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await add(page, { "nested.pdf": [[["go go on on", 50, 300]]] });
    assert.equal(...(await find(page, "go on", ONE)));
    await redact(page, "1 match");
    const told = `${TOAST}.includes("nested.pdf, page 1, still has 1 match")`;
    assert.equal(await page.settled(told, true), true);
    assert.equal(REDACTED.test(String(await page.run(`return ${STATUS};`))), false);
    assert.equal(await page.settled(FOUND, ONE), ONE);
    await redact(page, "1 match");
    assert.equal(await page.settled(FOUND, NONE), NONE);
    assert.deepEqual(await page.read("nested.pdf", WORDS), [[]]);
  });
});

it("text that cannot be read is told of: in the panel, before redacting, and with what is copied and saved", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await add(page, {
      "odd.pdf": [
        [["plain words", 50, 300]],
        [
          ["plain", 50, 300],
          ["^00410042", 50, 200],
        ],
        [["&82605345", 50, 300]],
      ],
    });
    assert.equal(...(await find(page, "plain", "2 matches on 2 pages in 1 file")));
    const told = "Text on 2 pages cannot be read, so it was not searched: odd.pdf, pages 2 and 3";
    const said = `${HINTS}.some((hint) => hint.startsWith(${JSON.stringify(told)}))`;
    assert.equal(await page.settled(said, true), true);
    // What the library says of it.
    assert.equal(await page.settled(`${HINTS}.some((hint) => hint.includes("CMap"))`, true), true);
    await page.click("Redact matches");
    const warned = `${DIALOG}.includes("Text on 2 pages cannot be read: matches in it stay.")`;
    assert.equal(await page.settled(warned, true), true);
    await page.click("Cancel");
    await page.run('navigator.clipboard.write = async ([item]) => { await item.getType("text/plain"); };');
    await page.click("Copy text");
    const copied = "Text of 1 file copied, without all text of odd.pdf, with unreadable characters in odd.pdf";
    assert.equal(await page.settled(STATUS, copied), copied);
    const text = new TextDecoder().decode(await page.download("Save text"));
    assert.equal(text, "plain words\n\nplain\n\uFFFD\uFFFD\n");
    const saved = `${STATUS}.startsWith("Saved without all text of odd.pdf, with unreadable characters in odd.pdf: odd.txt")`;
    assert.equal(await page.settled(saved, true), true);
  });
});

it("vertical text and text in a Type 3 font without widths are told of as missing, but not a malformed DW2", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    // Each of the first two has such a string between fox and quick (tests/corpus-generators/lost.py); "%" has the DW2.
    await page.choose(corpus("blocks", "vertical-lost.pdf"), corpus("blocks", "type3-widths-lost.pdf"));
    await page.run('await until("the files", () => document.querySelectorAll(".tray").length === 2);');
    await add(page, { "whole.pdf": [[["%0066006F0078", 50, 300]]] });
    assert.equal(...(await find(page, "fox", "3 matches on 3 pages in 3 files")));
    const told =
      "Text on 2 pages cannot be read, so it was not searched: vertical-lost.pdf, page 1; type3-widths-lost.pdf, page 1 (";
    const said = `${HINTS}.some((hint) => hint.startsWith(${JSON.stringify(told)}))`;
    assert.equal(await page.settled(said, true), true);
    await page.click("Redact matches");
    const warned = `${DIALOG}.includes("Text on 2 pages cannot be read: matches in it stay.")`;
    assert.equal(await page.settled(warned, true), true);
    await page.click("Cancel");
    await page.run('navigator.clipboard.write = async ([item]) => { await item.getType("text/plain"); };');
    await page.click("Copy text");
    const copied = "Text of 3 files copied, without all text of vertical-lost.pdf and type3-widths-lost.pdf";
    assert.equal(await page.settled(STATUS, copied), copied);
  });
});

it("matches go though another page of the file has text in a Type 3 font without widths, which is told of", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await add(page, {
      "mixed.pdf": [
        [["a secret", 50, 300]],
        [
          ["a secret", 50, 300],
          ["!41", 50, 200],
        ],
      ],
    });
    await page.click("Find");
    await page.fill(FIND, "secret");
    await page.click("Redact matches");
    await page.run(`(await until("the key", () => document.querySelector("[role=alertdialog] [data-variant=destructive]"))).click();
await until("the end", () => !document.querySelector("[role=alertdialog], .display-cancel"));`);
    // The library redacts nothing on the second page. Not strictly, as that refuses its font.
    const bytes = (await page.download("Download mixed.pdf")).join(",");
    const left = await page.run(`const { Document, Source } = globalThis.starlightpdf;
const pdf = await Document.open(await Source.fromBytes(new Uint8Array([${bytes}])));
${WORDS}`);
    assert.deepEqual(left, [["a"], ["a", "secret"]]);
    assert.equal(await page.settled(`(${TOAST} + ${HINTS}.join()).includes("mixed.pdf, page 2")`, true), true);
  });
});

it("a page that only selects a Type 3 font without widths has no text missing, and its match goes", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await add(page, {
      "selects.pdf": [
        [
          ["a secret", 50, 300],
          ["!", 50, 200],
        ],
      ],
    });
    assert.equal(...(await find(page, "secret", ONE)));
    assert.equal(await page.settled(`${HINTS}.some((hint) => hint.includes("selects.pdf"))`, false), false);
    await redact(page, "1 match");
    assert.equal(await page.settled(FOUND, NONE), NONE);
    assert.deepEqual(await wordsIn(page, "selects.pdf"), [["a"]]);
  });
});

it("text that reads from right to left is found, shown and saved as it reads, with numbers and other letters", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    // As it shows from left to right: the number, then the word; two Latin letters, then the word.
    await add(page, {
      "hebrew.pdf": [
        [
          ["~123 ABCD", 50, 300],
          ["~GH ABCD", 50, 250],
        ],
      ],
    });
    const marked = '[...document.querySelectorAll("[role=dialog] mark")].map((mark) => mark.textContent)';
    for (const phrase of [`${HEBREW} 123`, `${HEBREW} nd`]) {
      assert.equal(...(await find(page, phrase, ONE)));
      assert.deepEqual(await page.settled(marked, [phrase]), [phrase]);
    }
    // What cannot be told from how it shows is said.
    assert.equal(await page.settled(`${HINTS}.some((hint) => hint.includes("right-to-left"))`, true), true);
    const text = new TextDecoder().decode(await page.download("Save text"));
    assert.equal(text, `${HEBREW} 123\n${HEBREW} nd\n`);
    assert.equal(...(await find(page, `${HEBREW} 123`, ONE)));
    await redact(page, "1 match");
    assert.equal(await page.settled(FOUND, NONE), NONE);
    assert.deepEqual(await page.read("hebrew.pdf", WORDS), [["nd", HEBREW]]);
  });
});

it("brackets beside text that reads from right to left are found as they are typed, and a match goes alone", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    // The first line reads to the left, the second to the right.
    await add(page, {
      "hebrew.pdf": [
        [
          ["~123 (ABCD)", 50, 300],
          ["~GHGHGH (ABCD)", 50, 250],
        ],
      ],
    });
    assert.equal(...(await find(page, `(${HEBREW})`, "2 matches on 1 page in 1 file")));
    const text = new TextDecoder().decode(await page.download("Save text"));
    assert.equal(text, `(${HEBREW}) 123\nndndnd (${HEBREW})\n`);
    assert.equal(...(await find(page, "123", ONE)));
    await redact(page, "1 match");
    // The library gives brackets as they show.
    assert.deepEqual(await page.read("hebrew.pdf", WORDS), [[`(${HEBREW})`, `)${HEBREW}(`, "ndndnd"]]);
  });
});

it("a word is found though a mark goes on its last letter", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await add(page, { "hindi.pdf": [[["~IJKL", 50, 300]]] });
    assert.equal(...(await find(page, "\u0932\u0921\u093C\u0915", ONE)));
  });
});

it("marks that cannot be read are told of before redacting", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Its Rect is a string; what it covers is not on the page.
    const mark = "<< /Type /Annot /Subtype /Redact /Rect (none) /QuadPoints [1 9 9 9 1 1 9 1] >>";
    await add(page, {
      "marked.pdf": [{ entries: `/MediaBox [0 0 300 400] /Annots [${mark}]`, lines: [["a secret", 50, 300]] }],
    });
    assert.equal(...(await find(page, "secret", ONE)));
    await page.click("Redact matches");
    const told = `${DIALOG}.includes("any that are redaction marks may still be applied")`;
    assert.equal(await page.settled(told, true), true);
  });
});

it("on cropped, scaled and turned pages the words go that match", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const lines: readonly Line[] = [
      ["one secret here", 120, 300],
      ["two lines", 120, 250],
    ];
    await add(page, {
      "odd.pdf": [
        { entries: "/MediaBox [0 0 300 400] /CropBox [100 200 280 350]", lines },
        { entries: "/MediaBox [0 0 300 400] /UserUnit 2.5", lines },
        { entries: "/MediaBox [0 0 300 400] /CropBox [100 200 280 350] /UserUnit 2.5 /Rotate 90", lines },
      ],
    });
    await page.pick("odd.pdf", 2);
    await page.pick("odd.pdf", 3, "ctrlKey");
    await page.click("Rotate right");
    assert.equal(...(await find(page, "secret", "3 matches on 3 pages in 1 file")));
    await redact(page, "3 matches");
    assert.equal(await page.settled(FOUND, NONE), NONE);
    const words = ["here", "lines", "one", "two"];
    assert.deepEqual(await page.read("odd.pdf", WORDS), [words, words, words]);
  });
});

it("a signed file is redacted once it is said that its signatures break", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const signature =
      "<< /Type /Sig /Filter /Test /SubFilter /adbe.pkcs7.detached /ByteRange [0 0 0 0] /Contents <00> >>";
    const form = `/AcroForm << /SigFlags 3 /Fields [<< /FT /Sig /T (S) /V ${signature} >>] >> `;
    await add(page, { "signed.pdf": pdfOf([[["a secret", 50, 300]]], form) });
    assert.equal(...(await find(page, "secret", ONE)));
    await page.click("Redact matches");
    const told = `${DIALOG}.includes("Breaks the signatures of signed.pdf.")`;
    assert.equal(await page.settled(told, true), true);
    await page.click("Redact 1 match");
    assert.equal(await page.settled(FOUND, NONE), NONE);
    assert.deepEqual(await page.read("signed.pdf", WORDS), [["a"]]);
  });
});

it("an encrypted file is redacted and keeps its password; one that fails is named, and the others are done", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    const pages: readonly (readonly Line[])[] = [[["a secret", 50, 300]]];
    await add(page, { "shut.pdf": pages });
    await page.click("Protect");
    await page.fill("Password to open", "key");
    await page.click("Protect now");
    await page.run(`await until("the panel to close", () => !document.querySelector("[role=dialog]"));`);
    await add(page, { "fails.pdf": [...pages, ...pages], "other.pdf": pages });
    assert.equal(...(await find(page, "secret", "4 matches on 4 pages in 3 files")));
    await sabotage(
      page,
      'if ((await this.pageCount()) === 2) { throw new Error("no luck"); } return applyRedactions.apply(this, given);',
    );
    await redact(page, "4 matches");
    assert.equal(await page.settled(`${TOAST}.includes("fails.pdf") && ${TOAST}.includes("no luck")`, true), true);
    const left = "2 matches on 2 pages in 1 file";
    assert.equal(await page.settled(FOUND, left), left);
    assert.deepEqual(await page.read("shut.pdf", WORDS, "key"), [["a"]]);
    assert.deepEqual(await page.read("other.pdf", WORDS), [["a"]]);
    assert.deepEqual(await page.read("fails.pdf", WORDS), [
      ["a", "secret"],
      ["a", "secret"],
    ]);
  });
});

it("a browser that does not let text be copied is told of", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await add(page, { "fox.pdf": [[["words", 50, 300]]] });
    await page.click("Find");
    await page.run(
      `navigator.clipboard.write = async () => { throw new DOMException("Not now", "NotAllowedError"); };`,
    );
    await page.click("Copy text");
    const told = `${TOAST}.includes("Copying text failed") && ${TOAST}.includes("Not now")`;
    assert.equal(await page.settled(told, true), true);
    assert.equal(await page.settled(`${STATUS}.includes("copied")`, false), false);
  });
});

it("the shortcut leaves a field to the browser, and nothing takes the place of typed passwords unasked", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.run(`globalThis.kept = [];
addEventListener("keydown", (event) => event.key === "f" && globalThis.kept.push(event.defaultPrevented));`);
    await add(page, { "fox.pdf": [[["words", 50, 300]]] });
    await page.click("Protect");
    await page.fill("Password to open", "key");
    await page.shortcut("f");
    assert.deepEqual(await page.settled("globalThis.kept", [false]), [false]);
    assert.equal(await page.run(`return ${TITLE};`), "Protect fox.pdf");
    const typed = `document.querySelector("[role=dialog] input")?.value ?? null`;
    const asked = `${DIALOG}.startsWith("Leave Protect?")`;
    // By the shortcut, and by a key.
    await page.run(`(${inTray("fox.pdf", "[role=option]")}).focus();`);
    await page.shortcut("f");
    assert.equal(await page.settled(asked, true), true);
    await page.click("Stay");
    assert.equal(await page.settled(asked, false), false);
    assert.equal(await page.run(`return ${typed};`), "key");
    await page.click("Compress");
    assert.equal(await page.settled(asked, true), true);
    await page.click("Open Compress");
    assert.equal(await page.settled(TITLE, "Compress fox.pdf"), "Compress fox.pdf");
    // Nothing is lost there.
    await page.click("Find");
    assert.equal(await page.settled("nameOf(document.activeElement)", FIND), FIND);
    await page.click("Details");
    await page.fill("New bookmark", "Start");
    await page.click("Compress");
    assert.equal(await page.settled(`${DIALOG}.startsWith("Leave Details?")`, true), true);
  });
});

it("a line of very many characters that reads to the left is searched", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await add(page, { "long.pdf": [[[`~${"ABCD ".repeat(40_000)}123`, 50, 300]]] });
    assert.equal(...(await find(page, "123", ONE)));
  });
});
