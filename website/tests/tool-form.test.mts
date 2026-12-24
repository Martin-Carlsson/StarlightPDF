// Filling in forms in the page editor. The files are described in tests/corpus-generators/forms.py.
import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, LIMIT, onTool, pageOf, type ToolPage } from "./tool.mts";

const SAID = 'document.querySelector(".editor-said").textContent';
const FOCUSED = "document.activeElement && nameOf(document.activeElement)";
const ERRORS =
  '[...document.querySelectorAll("[role=dialog] [data-slot=field-error]")].map((found) => found.textContent).join()';
const BOARD = 'document.querySelector("svg[role=group]")';
/** Page script: the name and value of each field of \`pdf\`. */
const VALUES = `const found = {};
for await (const field of pdf.fields()) {
  const { name, value } = await field.info();
  found[name] = value;
}
return found;`;

/** Opens the form of \`file\` in the editor. */
async function open(page: ToolPage, path: string, file: string, number = 1): Promise<void> {
  await page.choose(path);
  await page.run(`await until("the page", () => ${pageOf(file, number)});`);
  await page.doubleClick(pageOf(file, number));
  await page.shown(number);
  await page.run(`document.querySelector("[role=dialog] [aria-label='Fill form']").click();
await until("the fields", () => document.querySelector("[role=dialog] .fields"));`);
}

async function apply(page: ToolPage): Promise<void> {
  await page.click("Apply");
  await page.run(`await until("the end", () => ${SAID}.startsWith("Applied."));`);
  await page.click("Close");
  await page.run('await until("the files", () => !document.querySelector("[role=dialog]"));');
}

it("fills in text, a line or several as the field takes, and leaves the others", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, corpus("forms", "text.pdf"), "text.pdf");
    const kinds = `["Left", "Multi"].map((name) =>
  [...document.querySelectorAll("[role=dialog] :is(input, textarea)")].find((field) => nameOf(field) === name)?.tagName)`;
    assert.deepEqual(await page.settled(kinds, ["INPUT", "TEXTAREA"]), ["INPUT", "TEXTAREA"]);
    await page.fill("Left", "Ada");
    await page.fill("Multi", "One\nTwo");
    await apply(page);
    assert.deepEqual(await page.read("text.pdf", VALUES), {
      Auto: "Z",
      Centre: "Z",
      Left: "Ada",
      "Limited.kid": "",
      Multi: "One\nTwo",
      Right: "Z",
      Short: "",
      Two: "Z",
    });
  });
});

it("says how long a value may be and which characters its font lacks before Apply", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, corpus("forms", "text.pdf"), "text.pdf", 2);
    await page.fill("Short", "Four");
    const long = "It takes at most 3 characters";
    assert.equal(await page.settled(ERRORS, long), long);
    await page.fill("Short", "漢");
    const lacking = "Its font does not have “漢”";
    assert.equal(await page.settled(ERRORS, lacking), lacking);
    const off = 'document.querySelector(".edits-end button").ariaDisabled';
    assert.equal(await page.settled(off, "true"), "true");
    await page.fill("Short", "Ada");
    assert.equal(await page.settled(ERRORS, ""), "");
    await apply(page);
    const values = (await page.read("text.pdf", VALUES)) as { Short: string };
    assert.equal(values.Short, "Ada");
  });
});

it("chooses one or several, and types besides the choices where the form lets one", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, corpus("forms", "choices.pdf"), "choices.pdf");
    await page.select("Color", "g");
    await page.fill("Edit", "Mauve");
    await page.press("escape");
    await page.click("Banana", "checkbox");
    await page.click("Apple", "checkbox");
    await page.select("Single", "Cherry");
    await apply(page);
    assert.deepEqual(await page.read("choices.pdf", VALUES), {
      Color: "g",
      Edit: "Mauve",
      Fruits: "Apple\nBanana",
      Single: "Cherry",
    });
  });
});

it("goes to a field pressed on the page, and deletes one", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, corpus("forms", "text.pdf"), "text.pdf");
    await page.run(`await until("the outlines", () => ${BOARD}.querySelector("[aria-label=Right]"));`);
    const middle = { x: 0.5, y: 0.5 };
    await page.sweep(`${BOARD}.querySelector("[aria-label=Right]")`, middle, middle);
    assert.equal(await page.settled(FOCUSED, "Right"), "Right");
    await page.click("Delete field Right");
    assert.equal(await page.settled(`${BOARD}.querySelectorAll(".going").length`, 1), 1);
    await page.fill("Left", "Ada");
    await apply(page);
    const values = (await page.read("text.pdf", VALUES)) as Record<string, string>;
    assert.equal("Right" in values, false);
    assert.equal(values["Left"], "Ada");
    await page.click("Undo");
    const back = (await page.read("text.pdf", VALUES)) as Record<string, string>;
    assert.deepEqual([back["Left"], back["Right"]], ["Z", "Z"]);
  });
});

/** Page expression: of each field its label, its controls with their states, and why it cannot be filled. */
const FIXED = `[...document.querySelectorAll("[role=dialog] .fields > li")].map((field) => {
  const controls = [...field.querySelectorAll("[data-slot=field] :is([role=checkbox], [role=radio], [role=combobox], input:not([aria-hidden=true]), textarea:not([tabindex='-1']), button)")];
  const why = field.querySelector("[data-slot=field-description]");
  return [
    field.querySelector("[data-slot=field-label]").textContent.trim(),
    controls.map((control) => [
      control.getAttribute("role") ?? control.localName,
      control.ariaChecked ?? control.value ?? "",
      control.matches(":disabled, [aria-disabled=true]"),
    ].join()).join(),
    why.textContent,
    why.getBoundingClientRect().height > 2,
  ];
})`;
const TICKS = "Ticking boxes is not implemented yet";
const CHOOSES = "Choosing one of these is not implemented yet";
const OTHER = "Filling this kind of field is not implemented yet";

it("shows fields that cannot be filled as what they are, and why", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // What each is: tests/corpus-generators/forms.py.
    await open(page, corpus("forms", "buttons.pdf"), "buttons.pdf");
    const expected = [
      ["Agree", "checkbox,false,true", TICKS, true],
      ["Size", "radio,true,true", CHOOSES, true],
      ["Done", "checkbox,true,true", TICKS, true],
    ];
    assert.deepEqual(await page.settled(FIXED, expected), expected);
  });
  await onTool(async (page) => {
    await open(page, corpus("forms", "kinds.pdf"), "kinds.pdf");
    const kinds = [
      ["text", "input,,true", OTHER, true],
      ["check", "checkbox,false,true", TICKS, true],
      ["radio", "radio,false,true", CHOOSES, true],
      ["push", "button,,true", "A button has nothing to fill", true],
      ["combo", "combobox,,true", "It has no choices", true],
      // Not said twice in a row, but to a screen reader.
      ["list", "combobox,,true", "It has no choices", false],
      ["sig", "input,,true", "Signing is not implemented yet", true],
      ["group.a", "radio,false,true", CHOOSES, true],
      ["group.b", "checkbox,false,true", TICKS, true],
      ["chosen.c", "combobox,,true", "It has no choices", true],
      ["indirect", "combobox,,true", "It has no choices", false],
    ];
    assert.deepEqual(await page.settled(FIXED, kinds), kinds);
    assert.equal(await page.run('return document.querySelectorAll("[role=dialog] .signature").length;'), 1);
  });
});

it("says that a file has no form", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.give(
      "late.pdf",
      "const pdf = await Document.create();\nawait pdf.insertBlankPage({ height: 400, width: 300 });",
    );
    await page.run(`await until("the page", () => ${pageOf("late.pdf", 1)});`);
    await page.doubleClick(pageOf("late.pdf", 1));
    await page.shown(1);
    await page.run(`document.querySelector("[role=dialog] [aria-label='Fill form']").click();`);
    const empty = '[...document.querySelectorAll("[role=dialog] .empty")].map((found) => found.textContent).join()';
    const none = "The file has no form fields.,None yet.";
    assert.equal(await page.settled(empty, none), none);
  });
});

it("goes from the key of the files to the first field that can be filled", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("forms", "text.pdf"));
    await page.run(`await until("the page", () => ${pageOf("text.pdf", 2)});`);
    await page.pick("text.pdf", 2);
    await page.click("Fill form");
    assert.equal(await page.settled(FOCUSED, "Left"), "Left");
    const at = 'document.querySelector(".editor-count").textContent';
    assert.equal(await page.settled(at, "Page 1 of 2"), "Page 1 of 2");
  });
});

it("deletes a field and a note of its page, and no other annotation", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, corpus("forms", "text.pdf"), "text.pdf");
    await page.run(`document.querySelector("[role=dialog] [aria-label='Link']").click();`);
    await page.sweep(BOARD, { x: 0.1, y: 0.9 }, { x: 0.3, y: 0.95 });
    await page.fill("Address", "https://example.com/");
    await page.run(`document.querySelector("[role=dialog] [aria-label='Note']").click();`);
    await page.sweep(BOARD, { x: 0.8, y: 0.9 }, { x: 0.8, y: 0.9 });
    await page.fill("Note", "Goes");
    await apply(page);
    await page.doubleClick(pageOf("text.pdf", 1));
    await page.shown(1);
    await page.run(`(await until("the note", () => document.querySelector("[aria-label^='Delete note']"))).click();
document.querySelector("[role=dialog] [aria-label='Fill form']").click();`);
    await page.click("Delete field Left");
    await apply(page);
    const kinds = `const found = [];
for await (const annotation of (await pdf.page({ index: 0 })).annotations()) {
  const { contents, kind, target } = await annotation.info();
  if (kind === "Link" || kind === "Note") {
    found.push([kind, contents, target]);
  }
}
return found;`;
    assert.deepEqual(await page.read("text.pdf", kinds), [["Link", "", "https://example.com/"]]);
  });
});

it("shows a list whose choices repeat", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(`const { prototype } = globalThis.starlightpdf.Field;
const { info } = prototype;
prototype.info = async function () {
  const found = await info.call(this);
  return { ...found, choices: [...found.choices, ...found.choices] };
};`);
    await open(page, corpus("forms", "choices.pdf"), "choices.pdf");
    const boxes = '[...document.querySelectorAll("[role=dialog] .fields [role=checkbox]")].map(nameOf)';
    const expected = ["Apple", "Banana", "Cherry"];
    assert.deepEqual(await page.settled(boxes, expected), expected);
  });
});

it("a page cannot go while what is filled in would go with it, and says so once the form is lost", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await open(page, corpus("forms", "text.pdf"), "text.pdf");
    await page.fill("Left", "Ada");
    const off = `document.querySelector("[role=dialog] [aria-label='Delete page']").ariaDisabled`;
    assert.equal(await page.settled(off, "true"), "true");
    await page.click("Put back Left on page 1");
    assert.equal(await page.settled(off, null), null);
    await page.click("Delete page");
    const empty = '[...document.querySelectorAll("[role=dialog] .empty")].map((found) => found.textContent).join()';
    const lost = "Its pages have changed, so its form is lost.,None yet.";
    assert.equal(await page.settled(empty, lost), lost);
  });
});

it("says that a form cannot be read", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // No file of the corpus that opens has one.
    await page.run(`globalThis.starlightpdf.Field.prototype.info = async () => {
  throw new Error("broken");
};`);
    await page.choose(corpus("forms", "text.pdf"));
    await page.run(`await until("the page", () => ${pageOf("text.pdf", 1)});`);
    await page.doubleClick(pageOf("text.pdf", 1));
    await page.shown(1);
    await page.run(`document.querySelector("[role=dialog] [aria-label='Fill form']").click();`);
    const said =
      '[...document.querySelectorAll("[role=dialog] .empty")].some((found) => found.textContent.startsWith("The form cannot be read: "))';
    assert.equal(await page.settled(said, true), true);
  });
});
