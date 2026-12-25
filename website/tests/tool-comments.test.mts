// The panel that lists and removes comments.
import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, fileName, LIMIT, onTool, raw, type ToolPage } from "./tool.mts";

const FORM = corpus("split", "form-fields.pdf");
/** A note by Zoë, two lines, one of them Ada's, a polyline, a polygon and ink (tests/corpus/annotate/markup.pdf). */
const MARKUP = corpus("annotate", "markup.pdf");
const REFUSED = `[...document.querySelectorAll("[role=dialog] button")].find((key) => nameOf(key) === "Remove all")?.ariaDisabled === "true"`;
/** Page expression: the comments listed, each by the name of the key that removes it. */
const LISTED = `[...document.querySelectorAll("[role=dialog] li button")].map(nameOf).filter((name) => name.startsWith("Remove "))`;
const ANNOTATIONS = `const pages = [];
for (let index = 0; index < (await pdf.pageCount()); index += 1) {
  const kinds = [];
  for await (const annotation of (await pdf.page({ index })).annotations()) {
    kinds.push((await annotation.info()).kind);
  }
  pages.push(kinds);
}
return pages;`;
/** Page script: two pages with text, a note and its popup, a link, a highlight and a rectangle. */
const COMMENTED = `const pdf = await Document.create();
const one = await pdf.insertBlankPage({ height: 200, width: 200 });
await one.drawText(null, { text: "One", x: 10, y: 10 });
await one.addAnnotation(null, { author: "Ada", contents: "First thought", kind: "Note", popup: true, x: 50, y: 50 });
await one.addAnnotation(null, { height: 20, kind: "Link", target: "https://example.com/", width: 50, x: 100, y: 100 });
const two = await pdf.insertBlankPage({ height: 200, width: 200 });
await two.drawText(null, { text: "Two", x: 10, y: 10 });
await two.addAnnotation(null, { kind: "Highlight", quads: [10, 10, 40, 10, 10, 25, 40, 25] });
await two.addAnnotation(null, { contents: "Second", height: 30, kind: "Rectangle", width: 30, x: 100, y: 100 });`;

async function annotations(page: ToolPage, name: string): Promise<unknown> {
  return await page.read(name, ANNOTATIONS);
}

it("one comment goes, or all, and nothing else with them", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("notes.pdf", COMMENTED);
    const before = (await page.pages("notes.pdf")).map(({ content }) => content);
    const first = [
      ["Note", "Popup", "Link"],
      ["Highlight", "Rectangle"],
    ];
    assert.deepEqual(await annotations(page, "notes.pdf"), first);
    await page.click("Comments");
    const all = ["Remove note on page 1", "Remove highlight on page 2", "Remove rectangle on page 2"];
    assert.deepEqual(await page.settled(LISTED, all), all);
    const said = `["Ada", "First thought", "Second"].every((text) => document.querySelector("[role=dialog]").innerText.includes(text))`;
    assert.equal(await page.settled(said, true), true);
    await page.run('(await named("button", "Remove highlight on page 2")).focus();');
    await page.press("enter");
    const left = ["Remove note on page 1", "Remove rectangle on page 2"];
    assert.deepEqual(await page.settled(LISTED, left), left);
    // The next takes its place.
    const focused = "nameOf(document.activeElement)";
    assert.equal(await page.settled(focused, "Remove rectangle on page 2"), "Remove rectangle on page 2");
    assert.deepEqual(await annotations(page, "notes.pdf"), [["Note", "Popup", "Link"], ["Rectangle"]]);
    await page.click("Remove all");
    assert.deepEqual(await page.settled(LISTED, []), []);
    assert.deepEqual(await annotations(page, "notes.pdf"), [["Link"], []]);
    assert.deepEqual(
      (await page.pages("notes.pdf")).map(({ content }) => content),
      before,
    );
    await page.click("Undo");
    await page.click("Undo");
    assert.deepEqual(await annotations(page, "notes.pdf"), first);
  });
});

it("only comments of the pages selected are listed and removed", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("notes.pdf", COMMENTED);
    await page.choose(MARKUP);
    await page.run(`await until("the trays", () => document.querySelectorAll(".tray").length === 2);`);
    await page.pick("notes.pdf", 1);
    await page.pick("markup.pdf", 1, "ctrlKey");
    await page.click("Comments");
    const all = ["note", "note", "line", "connected lines", "polygon", "drawing", "line"].map(
      (kind) => `Remove ${kind} on page 1`,
    );
    assert.deepEqual(await page.settled(LISTED, all), all);
    await page.click("Remove all");
    assert.deepEqual(await page.settled(LISTED, []), []);
    assert.deepEqual(await annotations(page, "notes.pdf"), [["Link"], ["Highlight", "Rectangle"]]);
    assert.deepEqual(await annotations(page, "markup.pdf"), [[]]);
  });
});

it("form fields are no comments", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(FORM);
    await page.click("Comments");
    assert.equal(await page.settled(`${REFUSED} && !document.querySelector("[role=dialog] li")`, true), true);
  });
});

const PAGE = "/Type /Page /Parent 2 0 R /MediaBox [0 0 200 200]";
const PLACE = "/Type /Annot /Rect [10 10 30 30]";
/** Page script: which of these texts are in any object of `pdf`. */
const TEXTS = `let all = "";
for (let number = 1; number < 60; number += 1) {
  all += await pdf.object({ id: { generation: 0, number } });
}
return ["Asked", "Answered", "Agreed", "Apart"].filter((text) => all.includes(text));`;

it("a comment takes its replies with it, and none of their text stays in the file", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // A reply names what it is to (ISO 32000-2:2020, 12.5.6.2); the tags name the note too (14.7.5.3).
    await page.give(
      "thread.pdf",
      raw(
        "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 8 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        `<< ${PAGE} /Annots [4 0 R 5 0 R 6 0 R 7 0 R] >>`,
        `<< ${PLACE} /Subtype /Text /Contents (Asked) /StructParent 0 >>`,
        `<< ${PLACE} /Subtype /Text /Contents (Answered) /IRT 4 0 R >>`,
        `<< ${PLACE} /Subtype /Text /Contents (Agreed) /IRT 5 0 R >>`,
        `<< ${PLACE} /Subtype /Text /Contents (Apart) >>`,
        "<< /Type /StructTreeRoot /K 9 0 R >>",
        "<< /Type /StructElem /S /Annot /P 8 0 R /Pg 3 0 R /K << /Type /OBJR /Obj 4 0 R >> >>",
      ),
    );
    assert.deepEqual(await page.read("thread.pdf", TEXTS), ["Asked", "Answered", "Agreed", "Apart"]);
    await page.click("Comments");
    const count = `${LISTED}.length`;
    assert.equal(await page.settled(count, 4), 4);
    await page.run('document.querySelector("[role=dialog] li .remove").click();');
    assert.equal(await page.settled(count, 1), 1);
    assert.deepEqual(await page.read("thread.pdf", TEXTS), ["Apart"]);
    await page.click("Undo");
    assert.equal(await page.settled(count, 4), 4);
  });
});

it("a comment that may leave a reply says so, before it is removed and after", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Its reply is a stream; or on another page (tests/corpus-generators/annotate.py).
    for (const path of [corpus("annotate", "thread-stream.pdf"), corpus("annotate", "thread-page.pdf")]) {
      const name = fileName(path);
      await page.choose(path);
      await page.pick(name, 1);
      await page.click("Comments");
      const says = 'document.querySelector("[role=dialog]")?.innerText';
      const before = `${says}.includes("Removing it may leave replies to it in the file.") ?? false`;
      assert.equal(await page.settled(before, true), true, name);
      await page.click("Remove all");
      const after = `${says}.includes("may still be in ${name}.") ?? false`;
      assert.equal(await page.settled(after, true), true, name);
      assert.ok(String(await page.read(name, TEXTS)).includes("Answered"), name);
      await page.press("escape");
    }
  });
});

it("comments of a file made of pages are removed without a doubt", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const name = "thread-name.pdf";
    await page.choose(corpus("annotate", "thread-name.pdf"));
    await page.pick(name, 1);
    await page.click("Duplicate");
    // Of both pages.
    await page.press("escape");
    await page.click("Comments");
    await page.click("Remove all");
    const says = 'document.querySelector("[role=dialog]")?.innerText ?? ""';
    assert.equal(await page.settled(`(${says}).includes("Removed 4 comments")`, true), true);
    assert.equal(await page.run(`return (${says}).includes("may still be in");`), false);
    assert.deepEqual(await page.read(name, TEXTS), []);
  });
});

it("a comment is removed at once where all replies are to one object that takes long to read", {
  timeout: LIMIT,
}, async () => {
  const replies = 250;
  await onTool(async (page) => {
    const mark = "/Type /Annot /Subtype /PrinterMark /Rect [0 0 9 9] /IRT 5 0 R";
    await page.give(
      "long.pdf",
      raw(
        `<< /Type /Catalog /Pages 2 0 R /Replies [${"<< /IRT 5 0 R >> ".repeat(replies)}] >>`,
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        `<< ${PAGE} /Annots [4 0 R ${`<< ${mark} >> `.repeat(replies)}] >>`,
        `<< ${PLACE} /Subtype /Text /Contents (Asked) >>`,
        `<< /Long [${"0 ".repeat(500_000)}] >>`,
      ),
    );
    await page.click("Comments");
    assert.equal(await page.settled(`${LISTED}.length`, 1), 1);
    await page.click("Remove all");
    // Waits for 10 seconds at most.
    assert.deepEqual(await page.settled(LISTED, []), []);
    assert.equal(
      await page.run('return document.querySelector("[role=dialog]").innerText.includes("may still");'),
      false,
    );
  });
});

it("Cancel stops the search for what may still keep a comment", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("annotate", "thread-name.pdf"));
    await page.click("Comments");
    const count = `${LISTED}.length`;
    assert.equal(await page.settled(count, 2), 2);
    // Holds the first object that is read once the comments are deleted.
    await page.run(`const { Annotation, Document } = globalThis.starlightpdf;
const { delete: gone } = Annotation.prototype;
const { object } = Document.prototype;
const gate = Promise.withResolvers();
globalThis.go = gate.resolve;
globalThis.reads = 0;
Annotation.prototype.delete = async function (...given) {
  await gone.apply(this, given);
  Document.prototype.object = async function (...asked) {
    globalThis.reads += 1;
    await gate.promise;
    return await object.apply(this, asked);
  };
};`);
    await page.click("Remove all");
    assert.equal(await page.settled("globalThis.reads", 1), 1);
    await page.click("Cancel");
    await page.run("globalThis.go();");
    const says = 'document.querySelector("[role=dialog]")?.innerText ?? ""';
    assert.equal(await page.settled(`(${says}).includes("Cancelled. Nothing was changed")`, true), true);
    assert.deepEqual(await page.run(`return [globalThis.reads, ${count}];`), [1, 2]);
  });
});

it("all comments are listed, also one that cannot be read, and marks for redaction stay", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.give(
      "kinds.pdf",
      raw(
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        `<< ${PAGE} /Annots [4 0 R 5 0 R 6 0 R 7 0 R 8 0 R] >>`,
        `<< ${PLACE} /Subtype /Caret /Contents (Asked) >>`,
        `<< ${PLACE} /Subtype /Sound /Contents (Answered) /Sound 9 0 R >>`,
        // A rectangle is four numbers (7.9.5).
        "<< /Type /Annot /Subtype /Text /Rect (none) /Contents (Agreed) >>",
        `<< ${PLACE} /Subtype /Redact /Contents (Apart) >>`,
        `<< ${PLACE} /Subtype /Link >>`,
        "<< /Type /Sound /R 8000 /Length 2 >> stream\nab\nendstream",
      ),
    );
    await page.click("Comments");
    const all = ["inserted text", "sound", "annotation"].map((kind) => `Remove ${kind} on page 1`);
    assert.deepEqual(await page.settled(LISTED, all), all);
    await page.click("Remove all");
    assert.deepEqual(await page.settled(LISTED, []), []);
    assert.deepEqual(await annotations(page, "kinds.pdf"), [["Redact", "Link"]]);
    assert.deepEqual(await page.read("kinds.pdf", TEXTS), ["Apart"]);
  });
});

it("a comment that cannot be removed stays listed", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give("notes.pdf", COMMENTED);
    await page.click("Comments");
    assert.equal(await page.settled(`${LISTED}.length`, 3), 3);
    await page.run(`const { Annotation, Document } = globalThis.starlightpdf;
const blank = await Document.create();
// A document that is closed gives an error of the library.
await blank.close();
const { delete: gone } = Annotation.prototype;
Annotation.prototype.delete = async function () {
  if ((await this.info()).kind === "Note") {
    await blank.pageCount();
  }
  await gone.call(this);
};`);
    await page.click("Remove all");
    const left = ["Remove note on page 1"];
    assert.deepEqual(await page.settled(LISTED, left), left);
    assert.deepEqual(await annotations(page, "notes.pdf"), [["Note", "Popup", "Link"], []]);
  });
});

it("a comment is shown outlined on its page, with the focus on its row", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give(
      "notes.pdf",
      `const pdf = await Document.create();
const one = await pdf.insertBlankPage({ height: 300, width: 200 });
await one.addAnnotation(null, { contents: "First", kind: "Note", x: 10, y: 10 });
await one.addAnnotation(null, { contents: "Second", height: 30, kind: "Rectangle", width: 40, x: 100, y: 120 });
await one.addAnnotation(null, { contents: "Third", height: 30, kind: "Rectangle", width: 40, x: 20, y: 200 });`,
    );
    await page.pick("notes.pdf", 1);
    await page.click("Rotate right");
    await page.click("Comments");
    assert.equal(await page.settled(`${LISTED}.length`, 3), 3);
    await page.run(
      '[...document.querySelectorAll("[role=dialog] li button")].filter((key) => nameOf(key).startsWith("Show "))[1].click();',
    );
    // What is 120 points from the top and 30 high is, turned right, that far from the right of 300 and 30 wide.
    const outlined = `[...document.querySelectorAll("rect.pointed")].map((place) =>
  ["x", "y", "width", "height"].map((side) => Math.round(Number(place.getAttribute(side)))))`;
    assert.deepEqual(await page.settled(outlined, [[150, 100, 30, 40]]), [[150, 100, 30, 40]]);
    const row = `(({ activeElement }) => activeElement?.ariaCurrent === "true" && activeElement.textContent.includes("Second"))(document)`;
    assert.equal(await page.settled(row, true), true);
    await page.press("escape");
    // Where the list is in a sheet, that would hide the page.
    await page.resize(390, 844);
    await page.click("More");
    await page.click("Comments");
    await page.click("Show note on page 1");
    const shown =
      '[document.querySelectorAll("rect.pointed").length, document.querySelectorAll("rect[data-slot=board-box]").length]';
    assert.deepEqual(await page.settled(shown, [1, 3]), [1, 3]);
    await page.run("await new Promise((done) => setTimeout(done, 300));");
    // The panel may still be closing.
    assert.equal(await page.settled('document.querySelectorAll("[role=dialog]").length', 1), 1);
  });
});
