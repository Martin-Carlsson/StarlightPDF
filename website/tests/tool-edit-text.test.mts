// The page editor's Edit text tool, which retypes and restyles the paragraphs a page has already.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { it } from "node:test";
import { corpus, LIMIT, onTool, type Point, pageOf, raw, type ToolPage } from "./tool.mts";

type Place = readonly [x: number, y: number, width: number, height: number];

const MIDDLE: Point = { x: 0.5, y: 0.5 };
const BOARD = 'document.querySelector("svg[role=group]")';
const SHEET = `${BOARD}.querySelector("image[data-sharp]")`;
const SAID = 'document.querySelector(".editor-said").textContent';
/** What screen readers were told last. */
const HEARD = "document.querySelector(\"[data-ui-sdk-announcer='']\")?.textContent ?? ''";
const OPEN = 'document.querySelector("[role=dialog]") !== null';
const FOCUSED = "document.activeElement && nameOf(document.activeElement)";
/** Page expression: the text of each row of the edits. */
const ROWS =
  '[...document.querySelectorAll("[role=dialog] .edit-row")].map((row) => row.innerText.replace(/\\s+/gu, " "))';
/** Page expression: whether each row says that a font changed. */
const FONT_CHANGED = `[...document.querySelectorAll("[role=dialog] .edit-row")].map((row) =>
  (row.querySelector("[data-font-changed]")?.textContent.trim() ?? "") !== "")`;
/** Page expression: what the text control has. */
const TYPED = `[...document.querySelectorAll("[role=dialog] textarea")].filter((text) => nameOf(text) === "Text")
  .map(({ value }) => value)`;
const WHY = 'document.querySelector("[role=dialog] [data-slot=field-error]")?.textContent ?? ""';
/** Page expression: whether Apply is off. */
const BLOCKED = 'document.querySelector(".edits-end button").ariaDisabled === "true"';
const PARAGRAPHS = '[...document.querySelectorAll("svg[role=group] [data-paragraph]")]';
const NAMES = `${PARAGRAPHS}.map(nameOf)`;
/** Page expression: whether each paragraph has an outline that shows. */
const OUTLINED = `${PARAGRAPHS}.map((found) => getComputedStyle(found)).map(({ stroke, strokeOpacity, strokeWidth }) =>
  stroke !== "none" && Number(strokeOpacity) > 0 && Number.parseFloat(strokeWidth) > 0)`;
const PRESSED = `${PARAGRAPHS}.map(({ ariaPressed }) => ariaPressed === "true")`;
/** Page expression: what the controls of size, colour and font show. */
const LOOK = `[
  ...["Size, points", "Colour, as a code"].map((name) =>
    [...document.querySelectorAll("[role=dialog] input")].find((input) => nameOf(input) === name))
    .map((input) => input && (input.value || input.placeholder)),
  [...document.querySelectorAll("[role=dialog] [data-slot=field]")]
    .find((field) => field.querySelector("[data-slot=field-label]")?.textContent === "Font")
    ?.querySelector("[role=combobox]").textContent.trim(),
]`;
/** Page script: the paragraphs of page 1 of \`pdf\`, in whole points. */
const READ = `return (await Array.fromAsync((await pdf.page({ index: 0 })).blocks()))
  .map(({ height, text, width, x, y }) => [text, ...[x, y, width, height].map(Math.round)]);`;
/** Page script: the spans of page 1 of \`pdf\`, without the tags of subsets (ISO 32000-2:2020, 9.9.2). */
const SPANS = `return (await Array.fromAsync((await pdf.page({ index: 0 })).text({ readingOrder: true })))
  .map(({ color, font, fontSize, text }) => [text, font.replace(/^[A-Z]{6}\\+/u, ""), fontSize, color]);`;

/**
 * A page of 200 by 200 with this text twice, in blue and in red, in an embedded font of only its letters, and where
 * (tests/corpus-generators/edit.py).
 */
const FOX = corpus("edit", "fox.pdf");
const TEXT = "The quick brown fox jumps";
const SIDE = 200;
const PLACES: readonly Place[] = [
  [20, 22, 67, 22],
  [20, 72, 67, 22],
];
const FOX_FONT = corpus("edit", "fox.ttf");

/** Page expression: the bytes of the file at `path`. */
async function bytesOf(path: string): Promise<string> {
  return `new Uint8Array([${(await readFile(path)).join(",")}])`;
}

/** Page script: opens the file at `path` as `pdf`, with `first` its first page. */
async function opened(path: string): Promise<string> {
  return `const pdf = await Document.open(await Source.fromBytes(${await bytesOf(path)}));
const first = await pdf.page({ index: 0 });`;
}

/** Presses a key of the editor whose name one of the console may have too. */
async function use(page: ToolPage, name: "Edit text" | "Redact" | "Redo" | "Rotate right" | "Undo"): Promise<void> {
  const key = `document.querySelector("[role=dialog] [aria-label='${name}']:not([aria-disabled=true])")`;
  await page.run(`(await until("${name}", () => ${key})).click();`);
}

/** Opens page 1 of the file `name`, which is on the desk or on its way, with the Edit text tool. */
async function edit(page: ToolPage, name: string): Promise<void> {
  await page.run(`await until("the page", () => ${pageOf(name, 1)});`);
  await page.doubleClick(pageOf(name, 1));
  await page.shown(1);
  await use(page, "Edit text");
}

async function editFox(page: ToolPage): Promise<void> {
  await page.choose(FOX);
  await edit(page, "fox.pdf");
}

/** Page expression for a paragraph of the page shown, once it is there. */
async function paragraph(page: ToolPage, index: number): Promise<string> {
  const found = `${PARAGRAPHS}[${index}]`;
  await page.run(`await until("paragraph ${index}", () => ${found});`);
  return found;
}

/** Clicks a paragraph at a fraction `at` of its size. */
async function pick(page: ToolPage, index: number, at = MIDDLE): Promise<void> {
  await page.sweep(await paragraph(page, index), at, at);
}

/** Clicks a paragraph that has `text` and has it say `next`. */
async function retype(page: ToolPage, index: number, text: string, next: string): Promise<void> {
  await pick(page, index);
  await page.run(
    `await until("its text", () => JSON.stringify(${TYPED}) === ${JSON.stringify(JSON.stringify([text]))});`,
  );
  await page.fill("Text", next);
}

async function apply(page: ToolPage): Promise<void> {
  await page.click("Apply");
  await page.run(`await until("the end", () => ${SAID}.startsWith("Applied."));`);
}

/** Picks the font file at `path` for the paragraph selected. */
async function pickFont(page: ToolPage, path: string): Promise<void> {
  await page.run(`const input = await until("the font files", () => [...document.querySelectorAll("[role=dialog] input[type=file]")]
  .find(({ accept }) => [".ttf", ".otf"].every((type) => accept.includes(type))));
const files = new DataTransfer();
files.items.add(new File([${await bytesOf(path)}], "font${path.slice(path.lastIndexOf("."))}"));
input.files = files.files;
input.dispatchEvent(new Event("change", { bubbles: true }));`);
}

/** Whether the image of page 1 comes to be, to the pixel, what the library renders of `file`, bytes, after `script`. */
async function shows(page: ToolPage, file: string, script = ""): Promise<unknown> {
  return await page.run(`const { Document, Sink, Source } = globalThis.starlightpdf;
const pdf = await Document.open(await Source.fromBytes(${file}));
const first = await pdf.page({ index: 0 });
${script}
const pixels = async (href) => {
  const image = new Image();
  image.src = href;
  await image.decode();
  const { naturalHeight: height, naturalWidth: width } = image;
  const canvas = new OffscreenCanvas(width, height).getContext("2d");
  canvas.drawImage(image, 0, 0);
  return { data: canvas.getImageData(0, 0, width, height).data, fit: Math.max(height, width) };
};
const rendered = new Map();
const render = async (fit) => {
  if (!rendered.has(fit)) {
    const sink = await Sink.inMemory();
    await first.render(sink, null, { fit });
    const url = URL.createObjectURL(new Blob([await sink.takeBytes()], { type: "image/png" }));
    rendered.set(fit, (await pixels(url)).data);
  }
  return rendered.get(fit);
};
const compare = async (href) => {
  const { data, fit } = await pixels(href);
  const wanted = await render(fit);
  return data.length === wanted.length && data.every((value, at) => value === wanted[at]);
};
const compared = new Map();
// An image that goes meanwhile cannot be read.
const same = (href) => {
  if (!compared.has(href)) {
    compared.set(href, false);
    compare(href).then((is) => compared.set(href, is), () => compared.delete(href));
  }
  return compared.get(href);
};
return await until("the image", () => same(${SHEET}?.getAttribute("href"))).then(() => true, () => false);`);
}

/** Page script: retypes the text at `place`, in the library. */
function edited([x, y, width, height]: Place, text: string): string {
  return `await first.editText(${JSON.stringify({ height, text, width, x, y })});`;
}

it("the Edit text tool outlines a paragraph and selecting it fills the text control", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await editFox(page);
    const tools = '[...document.querySelectorAll(".editor-tools button")].map(nameOf)';
    assert.equal(await page.run(`return Math.abs(${tools}.indexOf("Edit text") - ${tools}.indexOf("Text"));`), 1);
    const second = await paragraph(page, 1);
    const none = [false, false];
    const one = [false, true];
    await page.hover(BOARD, { x: 0.8, y: 0.8 });
    assert.deepEqual(await page.settled(OUTLINED, none), none);
    await page.hover(second);
    assert.deepEqual(await page.settled(OUTLINED, one), one);
    await page.hover(BOARD, { x: 0.8, y: 0.8 });
    assert.deepEqual(await page.settled(OUTLINED, none), none);
    await pick(page, 1);
    assert.deepEqual(await page.settled(TYPED, [TEXT]), [TEXT]);
    assert.equal(await page.settled(FOCUSED, "Text"), "Text");
    await page.hover(BOARD, { x: 0.8, y: 0.8 });
    assert.deepEqual(await page.settled(PRESSED, one), one);
    assert.deepEqual(await page.settled(OUTLINED, one), one);
    // The other, by key.
    await page.run(`${BOARD}.focus();`);
    await page.press("tab");
    const other = [true, false];
    assert.deepEqual(await page.settled(`${OUTLINED}[0]`, true), true);
    await page.press("enter");
    assert.deepEqual(await page.settled(PRESSED, other), other);
    assert.deepEqual(await page.settled(OUTLINED, other), other);
    assert.equal(await page.settled(FOCUSED, "Text"), "Text");
    await page.click("Close");
    await page.run(`await until("the files", () => !(${OPEN}));`);
    // In the drawer, by a tap.
    await page.touchOnly();
    await edit(page, "fox.pdf");
    await page.touch(await paragraph(page, 0), [MIDDLE, MIDDLE]);
    const sheet = 'document.activeElement?.closest(".editor-sheet") ? document.activeElement.value : null';
    assert.equal(await page.settled(sheet, TEXT), TEXT);
  });
});

it("typing in a paragraph shows the library rendering of the edit", { timeout: LIMIT }, async () => {
  const [, place = [0, 0, 0, 0]] = PLACES;
  const file = await bytesOf(FOX);
  await onTool(async (page) => {
    await editFox(page);
    assert.equal(await shows(page, file), true);
    await retype(page, 1, TEXT, "The fox");
    assert.equal(await shows(page, file, edited(place, "The fox")), true);
    await page.type(" jumps");
    assert.equal(await shows(page, file, edited(place, "The fox jumps")), true);
    assert.equal(await page.run(`return ${BOARD}.querySelectorAll("text, foreignObject").length;`), 0);
    await apply(page);
    assert.equal(await shows(page, file, edited(place, "The fox jumps")), true);
  });
});

it("the size, color and font controls show the paragraph look and restyle it", { timeout: LIMIT }, async () => {
  // The words of style-bold.pdf differ in size, colour and font (tests/corpus-generators/edit_style.py).
  const script = `${await opened(corpus("edit", "style-bold.pdf"))}
for (const y of [20, 150]) {
  await first.drawText(null, { color: "#0000ff", font: "Times-Bold", fontSize: 20, text: "AB BA", x: 20, y });
}`;
  await onTool(async (page) => {
    await page.give("looks.pdf", script);
    await edit(page, "looks.pdf");
    await pick(page, 0);
    const plain = ["20", "#0000ff", "Times-Bold"];
    assert.deepEqual(await page.settled(LOOK, plain), plain);
    for (const family of ["Helvetica", "Times", "Courier"]) {
      await page.select("Font", family);
    }
    await pick(page, 2);
    assert.deepEqual(await page.settled(LOOK, plain), plain);
    await pickFont(page, corpus("fonts", "cff.otf"));
    const picked = ["20", "#0000ff", "SLCff-Regular"];
    assert.deepEqual(await page.settled(LOOK, picked), picked);
    await pick(page, 1);
    const mixed = ["Mixed", "Mixed", "Mixed"];
    assert.deepEqual(await page.settled(LOOK, mixed), mixed);
    await page.fill("Size, points", "15");
    await page.fill("Colour, as a code", "#00ff00");
    await page.press("enter");
    const changed = ["15", "#00ff00", "Mixed"];
    assert.deepEqual(await page.settled(LOOK, changed), changed);
    await apply(page);
    const [first = [], ...others] = (await page.read("looks.pdf", SPANS)) as unknown[][];
    // Whether it stays bold is not said.
    assert.ok(String(first[1]).startsWith("Courier"));
    assert.deepEqual(first.toSpliced(1, 1), ["AB BA", 20, "#0000ff"]);
    assert.deepEqual(others, [
      ["The ", "SLFox-Regular", 15, "#00ff00"],
      ["quick ", "SLFox-Bold", 15, "#00ff00"],
      ["brown", "SLFox-Regular", 15, "#00ff00"],
      ["AB BA", "SLCff-Regular", 20, "#0000ff"],
    ]);
  });
});

/** Fonts by their names, each with the standard one nearest (ISO 32000-1:2008, 9.6.2.2). */
const NEAREST = [
  ["TimesNewRomanPSMT", "Times-Roman"],
  ["SLSerif-BoldItalic", "Times-BoldItalic"],
  ["SLMono-Bold", "Courier-Bold"],
  ["SLSansSerif-Italic", "Helvetica-Oblique"],
  ["SLFox-Regular", "Helvetica"],
] as const;

/** Page script: a page with "The fox" 40 points apart in each of the fonts `names`, which have the letters of `TEXT`. */
async function inFonts(names: readonly string[]): Promise<string> {
  const program = await readFile(FOX_FONT);
  const [first, height] = [6, 40 * names.length + 40];
  // The advances of The quick brown fox jumps (tests/corpus-generators/edit.py).
  const advances = new Map(
    Object.entries({ 200: "ij", 300: " fr", 400: "ces", 500: "bhknopqux", 600: "T", 700: "w", 800: "m" }).flatMap(
      ([advance, letters]) => [...letters].map((letter) => [letter, advance] as const),
    ),
  );
  const widths = Array.from({ length: 95 }, (_, at) => advances.get(String.fromCharCode(32 + at)) ?? "0").join(" ");
  const fonts = names.map((_, at) => `/F${at} ${first + 2 * at} 0 R`).join(" ");
  const content = names.map((_, at) => `BT /F${at} 10 Tf 20 ${height - 40 * (at + 1)} Td (The fox) Tj ET`).join("\n");
  const hex = `${[...program].map((byte) => byte.toString(16).padStart(2, "0")).join("")}>`;
  return raw(
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    `<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 ${height}] /Resources << /Font << ${fonts} >> >> /Contents 4 0 R >>`,
    `<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
    `<< /Filter /ASCIIHexDecode /Length1 ${program.length} /Length ${hex.length} >>\nstream\n${hex}\nendstream`,
    ...names.flatMap((name, at) => [
      `<< /Type /Font /Subtype /TrueType /BaseFont /ABCDEF+${name} /FirstChar 32 /LastChar 126 /Widths [${widths}] /Encoding /WinAnsiEncoding /FontDescriptor ${first + 2 * at + 1} 0 R >>`,
      `<< /Type /FontDescriptor /FontName /ABCDEF+${name} /Flags 32 /FontBBox [0 0 700 700] /ItalicAngle 0 /Ascent 800 /Descent -200 /CapHeight 700 /StemV 80 /FontFile2 5 0 R >>`,
    ]),
  );
}

it("a character the font lacks is written in a fallback font and one no font has blocks Apply", {
  timeout: LIMIT,
}, async () => {
  const last = NEAREST.length;
  const script = await inFonts([...NEAREST.map(([name]) => name), "SLFox-Regular"]);
  await onTool(async (page) => {
    await page.give("fonts.pdf", script);
    await edit(page, "fonts.pdf");
    await retype(page, 0, "The fox", "The box");
    assert.deepEqual(await page.settled(FONT_CHANGED, [false]), [false]);
    assert.equal(await page.settled(BLOCKED, false), false);
    await page.fill("Text", "The fox z");
    for (const index of NEAREST.keys()) {
      if (index > 0) {
        await retype(page, index, "The fox", "The fox z");
      }
      const changed = Array.from({ length: index + 1 }, () => true);
      assert.deepEqual(await page.settled(FONT_CHANGED, changed), changed);
    }
    assert.equal(await page.settled(BLOCKED, false), false);
    await retype(page, last, "The fox", "The fox 中");
    assert.equal(await page.settled(BLOCKED, true), true);
    assert.equal(await page.settled(`(${WHY}).includes("中")`, true), true);
    await pickFont(page, corpus("fonts", "world.ttf"));
    assert.equal(await page.settled(BLOCKED, false), false);
    assert.equal(await page.settled(WHY, ""), "");
    assert.equal(await page.settled(`${FONT_CHANGED}[${last}]`, true), true);
    // Not in that file either.
    await page.fill("Text", "The fox 漢");
    assert.equal(await page.settled(BLOCKED, true), true);
    await page.fill("Text", "The fox 中");
    assert.equal(await page.settled(BLOCKED, false), false);
    await apply(page);
    const spans = ((await page.read("fonts.pdf", SPANS)) as string[][]).map(([text, font]) => [text, font]);
    const written = NEAREST.flatMap(([name, nearest]) => [
      ["The fox ", name],
      ["z", nearest],
    ]);
    assert.deepEqual(spans.slice(0, written.length), written);
    const rest = spans.slice(written.length);
    assert.equal(rest.map(([text]) => text).join(""), "The fox 中");
    assert.deepEqual(rest.at(-1), ["中", "SLWorld-Regular"]);
  });
});

it("a paragraph the library refuses to edit says so and lists no edit", { timeout: LIMIT }, async () => {
  // Its second and third have right-to-left letters: NotImplemented (tests/corpus-generators/edit_failures.py). Two lines of
  // the one added share a baseline, so that it cannot wrap again: Unsupported, but only for another text.
  const script = `${await opened(corpus("edit", "failures-scripts.pdf"))}
await pdf.addFont(await Source.fromBytes(${await bytesOf(FOX_FONT)}));
for (const [text, x, y] of [["The quick brown fox", 20, 140], ["fox", 20, 152], ["jumps", 79, 152]]) {
  await first.drawText(null, { font: "SLFox-Regular", fontSize: 10, text, x, y });
}`;
  await onTool(async (page) => {
    await page.give("refused.pdf", script);
    await edit(page, "refused.pdf");
    for (const index of [1, 2, 3]) {
      await pick(page, 0);
      assert.deepEqual(await page.settled(TYPED, ["The क"]), ["The क"]);
      assert.equal(await page.settled(SAID, ""), "");
      await pick(page, index);
      assert.equal(await page.settled(`${SAID} !== ""`, true), true, `paragraph ${index}`);
      assert.deepEqual(await page.settled(TYPED, []), []);
      assert.deepEqual(await page.settled(ROWS, []), []);
      assert.equal(await page.settled(BLOCKED, true), true);
    }
    await retype(page, 0, "The क", "fox क");
    assert.equal(await page.settled(`${ROWS}.length`, 1), 1);
  });
});

it("an edited paragraph is one row, undoes in groups and continues when selected again", {
  timeout: LIMIT,
}, async () => {
  const [longer, other] = [`${TEXT}box`, "fox box"];
  const file = await bytesOf(FOX);
  /** Page expression: whether each row, in order, has one of `texts`. */
  function rows(...texts: readonly string[]): string {
    return `((rows) => rows.length === ${texts.length} && ${JSON.stringify(texts)}.every((text, at) => rows[at].includes(text)))(${ROWS})`;
  }
  await onTool(async (page) => {
    await editFox(page);
    await pick(page, 0);
    assert.equal(await page.settled(FOCUSED, "Text"), "Text");
    // To look at it is no edit.
    assert.deepEqual(await page.settled(ROWS, []), []);
    // Without a rest in between, which may start another group.
    await page.run(`const field = document.activeElement;
field.setSelectionRange(field.value.length, field.value.length);
for (const letter of "box") {
  document.execCommand("insertText", false, letter);
}`);
    assert.equal(await page.settled(rows(longer), true), true);
    await page.fill("Size, points", "12");
    assert.equal(await page.settled(`${LOOK}[0]`, "12"), "12");
    assert.equal(await page.settled(rows(longer), true), true);
    await use(page, "Undo");
    await pick(page, 0);
    assert.equal(await page.settled(`${LOOK}[0]`, "10"), "10");
    assert.equal(await page.settled(rows(longer), true), true);
    await use(page, "Undo");
    assert.deepEqual(await page.settled(ROWS, []), []);
    await use(page, "Redo");
    assert.equal(await page.settled(rows(longer), true), true);
    await retype(page, 1, TEXT, other);
    assert.equal(await page.settled(rows(longer, other), true), true);
    await retype(page, 0, longer, "The box");
    assert.equal(await page.settled(rows("The box", other), true), true);
    await page.run(
      'document.querySelector("[role=dialog] .edit-row").closest("li").querySelector("[aria-label^=Remove]").click();',
    );
    assert.equal(await page.settled(rows(other), true), true);
    await pick(page, 0);
    assert.deepEqual(await page.settled(TYPED, [TEXT]), [TEXT]);
    const [, place = [0, 0, 0, 0]] = PLACES;
    assert.equal(await shows(page, file, edited(place, other)), true);
  });
});

it("Apply writes text edits before redaction marks and the saved file reads the new text", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await editFox(page);
    // The advances put jumps of the text to come from 38 to 62; it is not there yet.
    await use(page, "Redact");
    await page.sweep(BOARD, { x: 36 / SIDE, y: 20 / SIDE }, { x: 64 / SIDE, y: 34 / SIDE });
    await page.run('await until("the box", () => document.querySelector("rect[data-kind=box]"));');
    await use(page, "Edit text");
    // Beside the box.
    await pick(page, 0, { x: 0.1, y: 0.5 });
    assert.deepEqual(await page.settled(TYPED, [TEXT]), [TEXT]);
    await page.fill("Text", "The jumps");
    await retype(page, 1, TEXT, "fox box");
    await apply(page);
    const names = `${NAMES}.length === 2 && ${NAMES}[0].startsWith("The") && !${NAMES}[0].includes("jumps") && ${NAMES}[1].startsWith("fox box")`;
    assert.equal(await page.settled(names, true), true);
    const saved = await page.download("Download fox.pdf");
    assert.equal(await shows(page, `new Uint8Array([${saved.join(",")}])`), true);
    // The advances again: The is 15 wide, fox box 31.
    assert.deepEqual(await page.read("fox.pdf", READ), [
      ["The", 20, 22, 15, 10],
      ["fox box", 20, 72, 31, 10],
    ]);
  });
});

it("a text edit in a signed file counts as a change", { timeout: LIMIT }, async () => {
  const name = "approval-twice.pdf";
  const told = '[...document.querySelectorAll("[role=dialog] .signature-note")].map((note) => note.textContent.trim())';
  const breaks = [`Breaks the signatures of ${name}.`];
  await onTool(async (page) => {
    await page.choose(corpus("signatures", "approval-twice.pdf"));
    await edit(page, name);
    await pick(page, 0);
    assert.deepEqual(await page.settled(TYPED, ["Two parties"]), ["Two parties"]);
    assert.deepEqual(await page.settled(told, []), []);
    await page.fill("Text", "Ten parties");
    assert.deepEqual(await page.settled(told, breaks), breaks);
    await apply(page);
    assert.equal(await page.run(`return ${SAID}.includes("The signatures of ${name} are broken.");`), true);
    // Not added after what was signed, where the old words would stay.
    const [before, after] = [
      await readFile(corpus("signatures", "approval-twice.pdf")),
      await page.download(`Download ${name}`),
    ];
    assert.equal(
      before.every((byte, at) => byte === after[at]),
      false,
    );
  });
});

/** Page expression: where the paragraphs are on the image of the page, in whole points of its width, `wide`. */
function placesIn(wide: number): string {
  return `(() => {
  const sheet = ${SHEET}?.getBoundingClientRect();
  return sheet && ${PARAGRAPHS}.map((found) => {
    const { height, width, x, y } = found.getBBox();
    const [one, other] = [[x, y], [x + width, y + height]].map(([left, top]) => {
      const at = new DOMPoint(left, top).matrixTransform(found.getScreenCTM());
      return [at.x - sheet.x, at.y - sheet.y].map((by) => (by * ${wide}) / sheet.width);
    });
    const from = one.map((by, side) => Math.min(by, other[side]));
    return [...from, ...one.map((by, side) => Math.max(by, other[side]) - from[side])].map(Math.round);
  });
})()`;
}

it("paragraph outlines stay in place through zoom, pan and page turns", { timeout: LIMIT }, async () => {
  const script = `${await opened(FOX)}
const second = await pdf.insertBlankPage({ height: 400, width: 300 });
await second.drawText(null, { font: "Courier", fontSize: 10, text: "alpha beta", x: 40, y: 60 });`;
  const placed = placesIn(SIDE);
  const width = `${BOARD}.getBoundingClientRect().width`;
  const edge = `Math.round(${BOARD}.getBoundingClientRect().top)`;
  await onTool(async (page) => {
    await page.give("fox.pdf", script);
    await edit(page, "fox.pdf");
    assert.deepEqual(await page.settled(placed, PLACES), PLACES);
    const before = Number(await page.run(`return ${width};`));
    await page.click("Zoom in");
    await page.click("Zoom in");
    assert.equal(await page.settled(`${width} > ${before} * 1.5`, true), true);
    await page.shown(1);
    assert.deepEqual(await page.settled(placed, PLACES), PLACES);
    const from = Number(await page.run(`return ${edge};`));
    await page.wheel(BOARD, 40);
    assert.equal(await page.settled(`${edge} < ${from}`, true), true);
    assert.deepEqual(await page.settled(placed, PLACES), PLACES);
    // A quarter clockwise: what was down is now left of the right side, what was right is down.
    const turned = PLACES.map(([left, top, wide, high]) => [SIDE - top - high, left, high, wide]);
    await use(page, "Rotate right");
    await page.shown(1);
    assert.deepEqual(await page.settled(placed, turned), turned);
    await page.click("Next page");
    await page.shown(2);
    // Every glyph of Courier is 0.6 of its size wide.
    const alone = `((found) => found?.length === 1 && [found[0][0], found[0][2]])(${placesIn(300)})`;
    assert.deepEqual(await page.settled(alone, [40, 60]), [40, 60]);
    await page.click("Previous page");
    await page.shown(1);
    assert.deepEqual(await page.settled(placed, turned), turned);
    await page.click("Fit page");
    await page.shown(1);
    await retype(page, 0, TEXT, "fox box");
    await apply(page);
    const read = (await page.read("fox.pdf", READ)) as unknown[][];
    assert.equal(read.length, 2);
    assert.deepEqual(
      ["fox box", TEXT].map((text) => read.find(([found]) => found === text)?.slice(1)),
      // On its first line alone, 31 long.
      [[SIDE - 32, 20, 10, 31], turned[1]],
    );
  });
});

/** Presses Tab until the focus is on a paragraph. */
async function reachParagraph(page: ToolPage, index: number, left = 80): Promise<void> {
  if (await page.run(`return document.activeElement === ${PARAGRAPHS}[${index}];`)) {
    return;
  }
  if (left === 0) {
    throw new Error(`Tab does not reach paragraph ${index}`);
  }
  await page.press("tab");
  await reachParagraph(page, index, left - 1);
}

it("editing text works by keyboard alone and is announced", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(FOX);
    await page.run(`await until("the page", () => ${pageOf("fox.pdf", 1)});`);
    await page.reach("Page 1");
    await page.press("enter");
    await page.shown(1);
    await page.reach("Hand");
    await page.reach("Edit text", "down");
    await page.press("enter");
    await paragraph(page, 1);
    const begin = `${NAMES}.map((name) => name.startsWith(${JSON.stringify(TEXT)}))`;
    assert.deepEqual(await page.settled(begin, [true, true]), [true, true]);
    await reachParagraph(page, 1);
    assert.equal(await page.run(`return (${HEARD}).includes(${JSON.stringify(TEXT)});`), false);
    await page.press("enter");
    assert.equal(await page.settled(`(${HEARD}).includes(${JSON.stringify(TEXT)})`, true), true);
    assert.equal(await page.settled(FOCUSED, "Text"), "Text");
    await page.press("end");
    await page.type(" box");
    for (const control of ["Font", "Choose font file…", "Size, points"]) {
      await page.reach(control);
    }
    assert.equal(await page.settled(BLOCKED, false), false);
    await page.reach("Apply");
    await page.press("enter");
    await page.run(`await until("the end", () => ${SAID}.startsWith("Applied."));`);
    const texts = ((await page.read("fox.pdf", READ)) as unknown[][]).map(([text]) => text);
    assert.deepEqual(texts, [TEXT, `${TEXT} box`]);
  });
});

it("text from an input method is taken once composed", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await editFox(page);
    await pick(page, 0);
    assert.equal(await page.settled(FOCUSED, "Text"), "Text");
    // What the library is asked to write.
    await page.run(`const { prototype } = globalThis.starlightpdf.Page;
const { editText } = prototype;
globalThis.asked = [];
prototype.editText = function (options) {
  globalThis.asked.push(options?.text ?? "");
  return editText.call(this, options);
};
document.activeElement.select();`);
    for (const composed of ["ぼ", "ぼく", "ぼくす"]) {
      await page.compose(composed);
      assert.deepEqual(await page.run(`return [${TYPED}, ${ROWS}, ${WHY}];`), [[composed], [], ""]);
    }
    await page.type("box");
    assert.deepEqual(await page.settled(TYPED, ["box"]), ["box"]);
    assert.equal(await page.settled(`${ROWS}.length`, 1), 1);
    await apply(page);
    const asked = (await page.run("return globalThis.asked;")) as string[];
    assert.ok(asked.includes("box"));
    assert.deepEqual(
      asked.filter((text) => text.includes("ぼ")),
      [],
    );
    const [first] = (await page.read("fox.pdf", READ)) as unknown[][];
    assert.equal(first?.[0], "box");
  });
});

it("closing asks before it loses a text edit", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await editFox(page);
    // One only selected is no edit.
    await pick(page, 0);
    assert.deepEqual(await page.settled(TYPED, [TEXT]), [TEXT]);
    await page.click("Close");
    assert.equal(await page.settled(OPEN, false), false);
    await edit(page, "fox.pdf");
    await retype(page, 0, TEXT, "The box");
    await page.click("Close");
    await page.click("Keep editing");
    assert.equal(await page.settled(`${ROWS}.length`, 1), 1);
    await page.click("Close");
    await page.click("Discard edit");
    assert.equal(await page.settled(OPEN, false), false);
    const texts = ((await page.read("fox.pdf", READ)) as unknown[][]).map(([text]) => text);
    assert.deepEqual(texts, [TEXT, TEXT]);
  });
});

it("two text edits on a page never write each other's words", { timeout: LIMIT }, async () => {
  const script = `const pdf = await Document.create();
const first = await pdf.insertBlankPage({ height: 200, width: 300 });
await first.drawText(null, { font: "Helvetica", fontSize: 14, text: "Dear all", x: 20, y: 88 });
await first.drawText(null, { font: "Helvetica", fontSize: 14, text: "Sale", x: 20, y: 120 });`;
  await onTool(async (page) => {
    await page.give("letter.pdf", script);
    await edit(page, "letter.pdf");
    await retype(page, 0, "Dear all", "Dear everyone");
    await pick(page, 1);
    assert.deepEqual(await page.settled(TYPED, ["Sale"]), ["Sale"]);
    // Its letters then reach up, over the other's.
    await page.fill("Size, points", "90");
    assert.equal(await page.settled(BLOCKED, true), true);
    await pick(page, 0, { x: 0.9, y: 0.5 });
    assert.equal(await page.settled(`(${WHY}).includes("covers this paragraph")`, true), true);
    await pick(page, 1);
    await page.fill("Size, points", "20");
    assert.equal(await page.settled(BLOCKED, false), false);
    await apply(page);
    const texts = ((await page.read("letter.pdf", READ)) as unknown[][]).map(([text]) => text);
    assert.deepEqual(texts, ["Dear everyone", "Sale"]);
    // Of one size they are one paragraph, though neither is over the other.
    const other = `const pdf = await Document.create();
const first = await pdf.insertBlankPage({ height: 400, width: 300 });
await first.drawText(null, { font: "Helvetica", fontSize: 20, text: "Dear all", x: 50, y: 300 });
await first.drawText(null, { font: "Helvetica", fontSize: 10, text: "Sale ends soon", x: 50, y: 333 });`;
    await page.click("Close");
    await page.give("other.pdf", other);
    await edit(page, "other.pdf");
    await retype(page, 0, "Dear all", "Hi");
    await pick(page, 1);
    assert.deepEqual(await page.settled(TYPED, ["Sale ends soon"]), ["Sale ends soon"]);
    await page.fill("Size, points", "20");
    await pick(page, 0);
    assert.equal(await page.settled(`(${WHY}).includes("covers this paragraph")`, true), true);
    assert.equal(await page.settled(BLOCKED, true), true);
  });
});

it("a typed character written in a font the paragraph already had elsewhere is reported", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await editFox(page);
    // The font has no y and no z.
    for (const index of PLACES.keys()) {
      await retype(page, index, TEXT, `${TEXT} z`);
    }
    await apply(page);
    await retype(page, 0, `${TEXT} z`, `${TEXT} zz`);
    await retype(page, 1, `${TEXT} z`, "The quick brown foxy jumps z");
    // The other z is beside one in the font that has it.
    assert.deepEqual(await page.settled(FONT_CHANGED, [false, true]), [false, true]);
    await apply(page);
    const spans = ((await page.read("fox.pdf", SPANS)) as string[][]).map(([text = "", font]) => [text.trim(), font]);
    assert.deepEqual(
      spans.filter(([, font]) => font === "Helvetica"),
      [
        ["zz", "Helvetica"],
        ["y", "Helvetica"],
        ["z", "Helvetica"],
      ],
    );
  });
});

it("a paragraph over the page edge can be edited", { timeout: LIMIT }, async () => {
  const content = "BT /F 10 Tf 48 100 Td (Left) Tj ET BT /F 10 Tf 100 194 Td (Upper) Tj ET";
  const script = raw(
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 300] /CropBox [50 0 250 200] /Resources << /Font << /F 4 0 R >> >> /Contents 5 0 R >>",
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    `<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
  );
  await onTool(async (page) => {
    await page.give("edge.pdf", script);
    await edit(page, "edge.pdf");
    await retype(page, 0, "Left", "Lift");
    await retype(page, 1, "Upper", "Up");
    assert.equal(await page.settled(`${ROWS}.length`, 2), 2);
    await apply(page);
    const read = (await page.read("edge.pdf", READ)) as unknown[][];
    // Left stays 2 points before the edge, at 50.
    assert.deepEqual(
      read.map(([text, x]) => [text, x]),
      [
        ["Lift", -2],
        ["Up", 50],
      ],
    );
  });
});
