// Filling in forms in the page editor. The files are described in tests/corpus-generators/forms.py.
import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, fileName, LIMIT, onTool, pageOf, type ToolPage } from "./tool.mts";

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
/** Page script: the state each widget of page 1 of \`pdf\` shows, in the order of the page (12.5.5). */
const STATES = `const { number } = await (await pdf.page({ index: 0 })).id();
const read = async (of) => await pdf.object({ id: { generation: 0, number: of } });
const [, listed] = /\\/Annots ?\\[(.*?)\\]/su.exec(await read(number));
const found = [];
for (const [, widget] of listed.matchAll(/(\\d+) 0 R/gu)) {
  found.push(/\\/AS ?\\/([^\\s/<>[\\]()]*)/u.exec(await read(Number(widget)))?.[1]);
}
return found;`;
/** Page expression: what the entries under Changes say. */
const CHANGES =
  '[...document.querySelectorAll("[role=dialog] .edits .edit-row")].map((row) => [...row.children].map((part) => part.textContent).join(": "))';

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
    why && why.textContent,
    why && why.getBoundingClientRect().height > 2,
  ];
})`;
/** Of one whose appearance cannot be read, and of one that has no state but Off, or of a name that cannot be read. */
const UNSEEN = "How it looks when on cannot be read";
const NONE = "It has no way to be on that can be read";
const OTHER = "Filling this kind of field is not implemented yet";

/** What the library cannot draw, as an appearance of it leads to itself (12.5.5). */
const UNDRAWN: ReadonlySet<string> = new Set(["on-states.pdf"]);

/** Opens the form of `file` in the editor. */
async function open(page: ToolPage, path: string, file: string, number = 1): Promise<void> {
  await page.choose(path);
  await page.run(`await until("the page", () => ${pageOf(file, number)});`);
  await page.doubleClick(pageOf(file, number));
  if (!UNDRAWN.has(file)) {
    await page.shown(number);
  }
  await page.run(`(await until("the tool", () => document.querySelector("[role=dialog] [aria-label='Fill form']"))).click();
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

it("ticks, unticks and chooses as one step", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, corpus("forms", "buttons.pdf"), "buttons.pdf");
    await page.run(`await until("the outlines", () => ${BOARD}.querySelector("[aria-label=Size]"));`);
    const middle = { x: 0.5, y: 0.5 };
    await page.sweep(`${BOARD}.querySelector("[aria-label=Size]")`, middle, middle);
    assert.equal(await page.settled(FOCUSED, "M"), "M");
    await page.click("Agree", "checkbox");
    await page.check("S");
    await page.click("Done", "checkbox");
    const changes = ["Page 1, Agree: Ticked", "Page 1, Size: S", "Page 1, Done: Unticked"];
    assert.deepEqual(await page.settled(CHANGES, changes), changes);
    // An entry leads to the button that is on.
    await page.run('document.querySelectorAll("[role=dialog] .edits .edit-row")[1].click();');
    assert.equal(await page.settled(FOCUSED, "S"), "S");
    await apply(page);
    assert.deepEqual(await page.read("buttons.pdf", VALUES), { Agree: "Agreed", Done: "Off", Size: "S" });
    // Both boxes of Agree, the buttons S, M and L, then Done.
    assert.deepEqual(await page.read("buttons.pdf", STATES), ["Agreed", "Agreed", "S", "Off", "Off", "Off"]);
    await page.click("Undo");
    assert.deepEqual(await page.read("buttons.pdf", STATES), ["Off", "Off", "Off", "M", "Off", "Yes"]);
  });
});

it("ticks with Space and chooses with the arrows, buttons of one state together", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, corpus("forms", "on-states.pdf"), "on-states.pdf");
    await page.reach("1");
    await page.press("down");
    const [zero, one] = [["Page 1, Plan: 0"], ["Page 1, Plan: 1"]];
    assert.deepEqual(await page.settled(CHANGES, zero), zero);
    await page.press("down");
    assert.deepEqual(await page.settled(CHANGES, one), one);
    // One stop of Tab each.
    await page.press("tab");
    await page.reach("Escaped");
    await page.press("space");
    const both = [...one, "Page 1, Escaped: Ticked"];
    assert.deepEqual(await page.settled(CHANGES, both), both);
    await page.press("space");
    assert.deepEqual(await page.settled(CHANGES, one), one);
    await page.press("space");
    // Its appearance leads to itself, which a strict reader refuses.
    await page.click("Delete field Loop");
    await apply(page);
    const values = (await page.read("on-states.pdf", VALUES)) as Record<string, string>;
    assert.deepEqual([values["Plan"], values["Escaped"]], ["1", "Café (#)"]);
    // Café (#) as a name (7.3.5), in upper or lower case.
    const [first, second, third, escaped] = (await page.read("on-states.pdf", STATES)) as string[];
    assert.deepEqual(
      [first, second, third, decodeURIComponent(escaped?.replaceAll("#", "%") ?? "")],
      ["1", "Off", "1", "Café (#)"],
    );
  });
});

it("ticks one of the boxes of a field that are on in ways of their own", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, corpus("forms", "ticks.pdf"), "ticks.pdf");
    await page.click("Yes", "checkbox");
    await page.click("No", "checkbox");
    const no = ["Page 1, Answer: Ticked No"];
    assert.deepEqual(await page.settled(CHANGES, no), no);
    await page.click("No", "checkbox");
    assert.deepEqual(await page.settled(CHANGES, []), []);
    await page.click("No", "checkbox");
    await apply(page);
    assert.deepEqual(await page.read("ticks.pdf", STATES), ["Off", "No", "Off"]);
  });
});

it("shows a value that is none of a field's boxes until one press replaces it", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, corpus("forms", "odd-states.pdf"), "odd-states.pdf");
    const [on, off] = ["checkbox,true,false", "checkbox,false,false"];
    const before = [
      ["Answer", `${on},${off},${off}`, "“Weird” is none of its choices", true],
      ["Sole", `${on},${off}`, "“Odd” is none of its choices", true],
      ["Blank", off, null, null],
      ["Bare", "radio,false,true", NONE, true],
    ];
    assert.deepEqual(await page.settled(FIXED, before), before);
    await page.click("Weird", "checkbox");
    const cleared = ["Page 1, Answer: Unticked"];
    assert.deepEqual(await page.settled(CHANGES, cleared), cleared);
    await page.click("Weird", "checkbox");
    assert.deepEqual(await page.settled(CHANGES, []), []);
    await page.click("Yes", "checkbox");
    await page.click("On", "checkbox");
    // Its state is of the empty name.
    await page.click("Blank", "checkbox");
    const changes = ["Page 1, Answer: Ticked Yes", "Page 1, Sole: Ticked", "Page 1, Blank: Ticked"];
    assert.deepEqual(await page.settled(CHANGES, changes), changes);
    const after = [
      ["Answer", `${off},${on},${off}`, null, null],
      ["Sole", `${off},${on}`, null, null],
      ["Blank", on, null, null],
      ["Bare", "radio,false,true", NONE, true],
    ];
    assert.deepEqual(await page.settled(FIXED, after), after);
    await apply(page);
    // Both boxes of Answer, then Sole, Blank and Bare.
    assert.deepEqual(await page.read("odd-states.pdf", STATES), ["Yes", "Off", "On", "", "Off"]);
  });
});

it("focuses what is drawn after a field that cannot be filled is pressed", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, corpus("forms", "odd-states.pdf"), "odd-states.pdf");
    const bare = `${BOARD}.querySelector("[aria-label=Bare]")`;
    await page.run(`await until("the outlines", () => ${bare});`);
    const middle = { x: 0.5, y: 0.5 };
    await page.sweep(bare, middle, middle);
    const row = 'document.querySelector("[role=dialog] .fields > [data-current] [data-slot=field-label]")?.textContent';
    assert.equal(await page.settled(row, "Bare"), "Bare");
    await page.click("Draw");
    await page.sweep(BOARD, { x: 0.1, y: 0.8 }, { x: 0.4, y: 0.9 });
    assert.equal(await page.settled(FOCUSED, "Rectangle 1"), "Rectangle 1");
  });
});

it("chooses for all buttons that share appearances, and puts back a group that was to go", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await open(page, corpus("forms", "shared-appearances.pdf"), "shared-appearances.pdf");
    await page.click("Delete field Size");
    const deleted = ["Page 1, Size: Deleted"];
    assert.deepEqual(await page.settled(CHANGES, deleted), deleted);
    assert.equal(await page.settled(`${BOARD}.querySelectorAll(".going").length`, 1), 1);
    await page.click("Put back Size on page 1");
    await page.check("S");
    await apply(page);
    assert.deepEqual(await page.read("shared-appearances.pdf", VALUES), { Size: "S" });
    assert.deepEqual(await page.read("shared-appearances.pdf", STATES), ["S", "S", "Off", "Off"]);
  });
});

it("goes to a field pressed on the page, and deletes one", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await open(page, corpus("forms", "text.pdf"), "text.pdf");
    await page.run(`await until("the outlines", () => ${BOARD}.querySelector("[aria-label=Right]"));`);
    const middle = { x: 0.5, y: 0.5 };
    await page.sweep(`${BOARD}.querySelector("[aria-label=Right]")`, middle, middle);
    const typed = `document.activeElement.localName + " " + (${FOCUSED})`;
    assert.equal(await page.settled(typed, "input Right"), "input Right");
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

it("shows fields as what they are, and why some cannot be filled", { timeout: LIMIT }, async () => {
  // What each is: tests/corpus-generators/forms.py. Those that can be filled have no reason.
  const can = [null, null] as const;
  for (const [path, expected] of [
    [
      corpus("forms", "buttons.pdf"),
      [
        ["Agree", "checkbox,false,false", ...can],
        ["Size", "radio,false,false,radio,true,false,radio,false,false", ...can],
        ["Done", "checkbox,true,false", ...can],
      ],
    ],
    [
      corpus("forms", "on-states.pdf"),
      [
        // Its first and last buttons share a state.
        ["Plan", "radio,false,false,radio,false,false", ...can],
        ["Escaped", "checkbox,false,false", ...can],
        ["Latin", "checkbox,false,true", NONE, true],
        ["Bare", "checkbox,false,true", NONE, false],
        ["Loop", "checkbox,false,true", UNSEEN, true],
      ],
    ],
    [
      corpus("forms", "ticks.pdf"),
      [
        ["Answer", "checkbox,false,false,checkbox,false,false", ...can],
        ["Fixed", "checkbox,false,true", "The form keeps it as it is", true],
      ],
    ],
    [
      corpus("forms", "xfa-field.pdf"),
      [
        ["Name", "input,Z,true", OTHER, true],
        ["Check", "checkbox,false,true", "Filling an XFA form is not implemented yet", true],
      ],
    ],
  ] as const) {
    await onTool(async (page) => {
      await open(page, path, fileName(path));
      assert.deepEqual(await page.settled(FIXED, expected), expected);
    });
  }
  await onTool(async (page) => {
    await open(page, corpus("forms", "kinds.pdf"), "kinds.pdf");
    const kinds = [
      ["text", "input,,true", OTHER, true],
      ["check", "checkbox,false,true", NONE, true],
      // Not said twice in a row, but to a screen reader.
      ["radio", "radio,false,true", NONE, false],
      ["push", "button,,true", "A button has nothing to fill", true],
      ["combo", "combobox,,true", "It has no choices", true],
      ["list", "combobox,,true", "It has no choices", false],
      ["sig", "input,,true", "Signing is not implemented yet", true],
      ["group.a", "radio,false,true", NONE, true],
      ["group.b", "checkbox,false,true", NONE, false],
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

it("a page cannot go while what is filled in would go with it, and says so once the form cannot be filled", {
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
    const shut = "Its pages have changed, so its form cannot be filled here.,None yet.";
    assert.equal(await page.settled(empty, shut), shut);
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
