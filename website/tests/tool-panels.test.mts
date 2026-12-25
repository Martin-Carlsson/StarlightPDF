// What the panels of the tools have in common: focus, jobs, results, and what they keep.
import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, LIMIT, onTool } from "./tool.mts";

const SIGNED = corpus("save", "signed.pdf");
const TARGET = corpus("insert", "target.pdf");
/** Whether the element with the focus is a field of the panel, and is not a key that closes it. */
const IN_FIELD = `document.activeElement?.closest("[role=dialog] form, [role=dialog] .panel-body") !== null
  && document.activeElement !== document.body`;
const FOCUSED = "document.activeElement && nameOf(document.activeElement)";
/** Page script: saves wait until \`release()\`. */
const HOLD = `const held = Promise.withResolvers();
globalThis.release = held.resolve;
const { prototype } = globalThis.starlightpdf.Document;
const { save } = prototype;
prototype.save = async function (...given) {
  await held.promise;
  return await save.apply(this, given);
};`;
/** Whether the panel's bar of progress and its Cancel are there, with nothing over them. */
const BUSY = `["[role=progressbar]", ".panel-cancel"].map((selector) => {
  const found = document.querySelector("[role=dialog] " + selector);
  found?.scrollIntoView({ behavior: "instant", block: "nearest" });
  const { height, width, x, y } = found?.getBoundingClientRect() ?? {};
  return Boolean(found?.contains(document.elementFromPoint(x + width / 2, y + height / 2)));
})`;
/** Page expression for whether the panel says each of \`parts\`. */
function says(...parts: readonly string[]): string {
  return `${JSON.stringify(parts)}.map((part) => document.querySelector("[role=dialog]")?.textContent.includes(part))`;
}

it("a panel starts in its first field, also where another was open", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    for (const tool of [
      "Split",
      "Pages per sheet",
      "Resize",
      "Compress",
      "Images",
      "Details",
      "Repair",
      "Protect",
      "Watermark",
      "Page numbers",
      "Comments",
    ]) {
      await page.click(tool);
      const title = 'document.querySelector("[role=dialog] h2")?.textContent ?? ""';
      assert.equal(await page.settled(`(${title}).startsWith("${tool} ")`, true), true, tool);
      assert.equal(await page.settled(IN_FIELD, true), true, tool);
    }
  });
});

it("Enter in a field applies", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await page.click("Images");
    await page.fill("Resolution (DPI)", "72");
    await page.press("enter");
    const saved = '[...document.querySelectorAll(".display-text > span")].at(-1)?.textContent.startsWith("Saved ")';
    assert.equal(await page.settled(saved, true), true);
  });
});

it("a panel over the console has its job, and keeps the focus once that is cancelled", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await page.resize(390, 844);
    await page.click("More");
    await page.click("Compress");
    await page.run(HOLD);
    await page.reach("Compress now");
    await page.press("enter");
    assert.deepEqual(await page.settled(BUSY, [true, true]), [true, true]);
    await page.reach("Cancel compressing");
    await page.press("enter");
    await page.run("release();");
    assert.equal(await page.settled(FOCUSED, "Compress now"), "Compress now");
    assert.deepEqual(await page.settled(BUSY, [false, false]), [false, false]);
    assert.deepEqual(...(await page.display("target.pdf", "Cancelled")));
    assert.equal(await page.run('return document.querySelector(".tray-size").textContent.includes("→");'), false);
  });
});

it("a panel opens as it was left", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await page.click("Images");
    await page.check("JPEG");
    await page.fill("Resolution (DPI)", "90");
    await page.click("Compress");
    await page.click("Greyscale", "switch");
    await page.click("Split");
    await page.check("Ranges");
    await page.fill("Page ranges", "2");
    await page.click("Close");

    const value = `(name) => [...document.querySelectorAll("[role=dialog] input")].find((found) =>
  nameOf(found) === name)?.value`;
    await page.click("Images");
    assert.equal(await page.settled(`(${value})("Resolution (DPI)")`, "90"), "90");
    const checked = '[...document.querySelectorAll("[role=radio][aria-checked=true]")].map(nameOf)';
    assert.deepEqual(await page.settled(checked, ["JPEG"]), ["JPEG"]);
    await page.click("Compress");
    const gray = 'document.querySelector("[role=dialog] [role=switch][aria-checked=true]") !== null';
    assert.equal(await page.settled(gray, true), true);
    await page.click("Split");
    assert.equal(await page.settled(`(${value})("Page ranges")`, "2"), "2");
  });
});

it("a long list of names ends", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const names = ["a.pdf", "b.pdf", "c.pdf", "d.pdf", "e.pdf"];
    for (const name of names) {
      await page.give(
        name,
        "const pdf = await Document.create();\nawait pdf.insertBlankPage({ height: 9, width: 9 });",
      );
    }
    assert.deepEqual(...(await page.desk(...names.map((name) => [name, "Page 1"]))));
    await page.click("Split");
    const listed = says("a.pdf", "c.pdf", "d.pdf", "e.pdf", "2 more");
    assert.deepEqual(await page.settled(listed, [true, true, false, false, true]), [true, true, false, false, true]);
  });
});

it("each tool that would break a signature says so before", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(SIGNED);
    await page.click("Add blank page to signed.pdf");
    const note =
      '[...document.querySelectorAll("[role=dialog] .signature-note")].map((found) => found.textContent.trim())';
    const said: unknown[] = [];
    for (const tool of ["Split", "Resize", "Compress", "Details", "Protect", "Watermark", "Page numbers"]) {
      await page.click(tool);
      // Until its panel is there, the note is that of the one before.
      said.push(
        await page.run(`return await until("the note of ${tool}", () => {
  const found = ${note};
  return document.querySelector("[role=dialog] h2").textContent.startsWith("${tool}") && found.length === 1 && found;
});`),
      );
    }
    assert.equal(new Set(said.map(String)).size, 1, said.join());
    // They change nothing of the file.
    for (const tool of ["Images", "Pages per sheet"]) {
      await page.click(tool);
      assert.deepEqual(await page.settled(note, []), []);
    }
  });
});

it("a password that goes as its pages have changed is said before and after", { timeout: LIMIT }, async () => {
  for (const [tool, key] of [
    ["Resize", "Resize now"],
    ["Compress", "Compress now"],
  ] as const) {
    await onTool(async (page) => {
      await page.choose(corpus("encryption", "r4-aes-128.pdf"));
      await page.fill("Password", "user");
      await page.press("enter");
      await page.pick("r4-aes-128.pdf", 1);
      await page.click("Duplicate");
      await page.click(tool);
      if (tool === "Compress") {
        await page.click("Greyscale", "switch");
      }
      const before = 'document.querySelector("[role=dialog] .loss-note")?.textContent.includes("password")';
      assert.equal(await page.settled(before, true), true, tool);
      await page.click(key);
      const after =
        'document.querySelector(".panel-cancel") === null && document.querySelector(".display-text").textContent.includes("without password")';
      assert.equal(await page.settled(after, true), true, tool);
      assert.equal(await page.settled('document.querySelector("[role=dialog] .loss-note")', null), null, tool);
    });
  }
});

it("a file that fails leaves the others done", { timeout: LIMIT }, async () => {
  const blank = "const pdf = await Document.create();\nawait pdf.insertBlankPage({ height: 90, width: 90 });";
  for (const [tool, key, trays] of [
    ["Resize", "Resize now", ["a.pdf", "b.pdf"]],
    ["Pages per sheet", "Make sheets", ["a.pdf", "b.pdf", "b (2 per sheet).pdf"]],
  ] as const) {
    await onTool(async (page) => {
      await page.give("a.pdf", blank);
      await page.give("b.pdf", blank);
      assert.deepEqual(...(await page.desk(["a.pdf", "Page 1"], ["b.pdf", "Page 1"])));
      await page.click(tool);
      await page.run(`const { prototype } = globalThis.starlightpdf.Document;
const { save } = prototype;
prototype.save = async function () {
  prototype.save = save;
  throw new Error("full");
};`);
      await page.click(key);
      const toast = 'document.querySelector("[data-slot=toast]")?.textContent.includes("a.pdf") ?? false';
      assert.equal(await page.settled(toast, true), true, tool);
      assert.deepEqual(...(await page.desk(...trays.map((name) => [name, "Page 1"]))));
      const [[{ size: a } = { size: null }], [{ size: b } = { size: null }]] = [
        await page.pages("a.pdf"),
        await page.pages("b.pdf"),
      ];
      assert.deepEqual(a, [90, 90]);
      // Inside A4 a square is 210 mm wide, an inch being 25.4 mm or 72 points.
      const side = tool === "Resize" ? Math.round((210 / 25.4) * 72) : 90;
      assert.deepEqual(b?.map(Math.round), [side, side]);
    });
  }
});

it("every control of a panel fits its width", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await page.pick("target.pdf", 1);
    const [dialog, right] = ['document.querySelector(".panel")', "getBoundingClientRect().right"];
    const wide = `[...${dialog}.querySelectorAll("button, input, output")].filter((found) =>
  found.checkVisibility() && found.${right} > ${dialog}.${right}).map(nameOf)`;
    for (const width of [1360, 320]) {
      await page.resize(width);
      for (const [tool, mode] of [
        ["Compress", "Custom"],
        ["Split", "Selected"],
        ["Images", "JPEG"],
        ["Details", null],
        ["Repair", null],
        ["Find", null],
        ["Resize", "Percent"],
        ["Pages per sheet", "Custom"],
        ["Protect", "Older readers"],
        ["Watermark", null],
        ["Page numbers", "Custom"],
        ["Comments", null],
      ] as const) {
        if (width === 320) {
          await page.click("More");
        }
        await page.click(tool);
        await page.run(`await until("${tool}", () => ${dialog}?.querySelector("button[data-variant=solid], input"));`);
        if (mode !== null) {
          await page.check(mode);
        }
        assert.deepEqual(await page.run(`return ${wide};`), [], `${tool} at ${width}`);
        await page.click("Close");
        // While it goes, it would be taken for the next.
        await page.run(`await until("${tool} to go", () => !${dialog});`);
      }
    }
  });
});

it("a panel closes at once, not after what else the page does, which would close one opened since", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    await page.click("Compress");
    const open = `(document.querySelector('[role=dialog][data-tool="compress"][data-open]') !== null)`;
    assert.equal(await page.settled(open, true), true);
    assert.equal(await page.run(`(await named("button", "Close")).click();\nreturn ${open};`), false);
  });
});

it("a job cancelled at its very end changes nothing", { timeout: LIMIT }, async () => {
  for (const [tool, key, file, tray] of [
    ["Compress", "Compress now", corpus("bookmarks", "read.pdf"), ["read.pdf", "Page 1", "Page 2", "Page 3", "Page 4"]],
    ["Repair", "Repair now", corpus("repair", "two-faults.pdf"), ["two-faults.pdf", "Page 1"]],
    ["Resize", "Resize now", TARGET, ["target.pdf", "Page 1", "Page 2"]],
    ["Pages per sheet", "Make sheets", TARGET, ["target.pdf", "Page 1", "Page 2"]],
  ] as const) {
    await onTool(async (page) => {
      await page.choose(file);
      assert.deepEqual(...(await page.desk(tray)));
      await page.click(tool);
      await page.run(`(await named("button", "${key}")).ariaDisabled;`);
      const size = 'document.querySelector(".tray-size").textContent';
      const before = await page.run(`return ${size};`);
      // Once the result is saved, reading it waits until `release()`.
      await page.run(`const held = Promise.withResolvers();
globalThis.release = held.resolve;
const { Document } = globalThis.starlightpdf;
const { open } = Document;
const { save } = Document.prototype;
let saved = false;
Document.prototype.save = async function (...given) {
  const result = await save.apply(this, given);
  saved = true;
  return result;
};
Document.open = async (...given) => {
  if (saved) {
    globalThis.waits = true;
    await held.promise;
  }
  return await open.apply(Document, given);
};`);
      await page.click(key);
      await page.run('await until("the end", () => globalThis.waits);');
      await page.run('document.querySelector(".panel-cancel").click(); release();');
      assert.equal(await page.settled('document.querySelector(".panel-cancel")', null), null, tool);
      assert.equal(
        await page.settled('document.querySelector(".display-text").textContent.includes("Cancelled")', true),
        true,
      );
      assert.equal(await page.run(`return ${size};`), before);
      const told = 'document.querySelector("[role=dialog] .panel-told")';
      assert.equal(await page.run(`return ${told};`), null);
      assert.deepEqual(...(await page.desk(tray)));
    });
  }
});

it("each key that closes has a tooltip", { timeout: LIMIT }, async () => {
  const told =
    '[...document.querySelectorAll("[role=tooltip]")].find((tip) => tip.checkVisibility())?.textContent.trim() ?? null';
  await onTool(async (page) => {
    await page.choose(TARGET);
    for (const [opens, width] of [
      ["Split", 1280],
      ["Keyboard shortcuts", 1280],
      ["More", 390],
    ] as const) {
      await page.resize(width, 844);
      await page.click(opens);
      const close = `[...document.querySelectorAll("[role=dialog] button")].find((key) => nameOf(key) === "Close")`;
      await page.rested(close);
      await page.hover(close);
      assert.equal(await page.settled(told, "Close"), "Close", opens);
      await page.click("Close");
      assert.equal(await page.settled('document.querySelector("[role=dialog]")', null), null, opens);
    }
  });
});
