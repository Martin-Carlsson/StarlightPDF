import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, inTray, LIMIT, onTool, type ToolPage } from "./tool.mts";

const PAGE = { content: "", rotation: 0, size: [100, 100] };
/** The side in pixels at 150 DPI, the default, of an image 100 points wide, rounded up. */
const DOWNSAMPLED = 209;
const PRESSES = 40;
/** The type of an object stream, in a dictionary that is never compressed or packed (ISO 32000-2:2020, 7.5.7). */
const OBJECT_STREAM = /\/Type\s*\/ObjStm/u;
const PACK = "Pack the file's structure";
const OPTIMIZATIONS = [
  "Drop unused letters from fonts",
  "Store repeated parts once",
  "Compress text and drawings",
  PACK,
];
const ARROWS = '[...document.querySelectorAll(".tray-size")].map((size) => size.textContent.includes("→"))';
const NOISE = ["noise.pdf", "Page 1", "Page 2"];
/** Page script: a page without content. */
const PLAIN = "const pdf = await Document.create();\nawait pdf.insertBlankPage({ height: 100, width: 100 });";
/** Page script: saves wait until `release()`. */
const HOLD = `const held = Promise.withResolvers();
globalThis.release = held.resolve;
const { prototype } = globalThis.starlightpdf.Document;
const { save } = prototype;
prototype.save = async function (...given) {
  await held.promise;
  return await save.apply(this, given);
};`;
/** Whether the panel says that what the focused input holds is wrong, and refuses to compress. */
const REFUSED = `[
  document.activeElement.getAttribute("aria-invalid") === "true",
  Boolean(document.querySelector("[data-slot=field-error]")?.checkVisibility()),
  [...document.querySelectorAll("button")].find((key) => nameOf(key) === "Compress now").matches("[aria-disabled=true]"),
]`;

/** Opens `name`: two pages 100 points wide, each a reddish noise image of 400 by 400 pixels, 288 DPI; gives its size in bytes. */
async function addNoise(page: ToolPage, name = "noise.pdf"): Promise<number> {
  return await page.give(
    name,
    `const canvas = new OffscreenCanvas(400, 400);
const context = canvas.getContext("2d");
const image = context.createImageData(400, 400);
let state = 1;
for (let at = 0; at < image.data.length; at += 4) {
  state = (state * 48271) % 2147483647;
  image.data.set([128 + (state % 128), (state >> 8) % 128, (state >> 16) % 64, 255], at);
}
context.putImageData(image, 0, 0);
const png = new Uint8Array(await (await canvas.convertToBlob()).arrayBuffer());
const pdf = await Document.create();
for (let index = 0; index < 2; index += 1) {
  const page = await pdf.insertBlankPage({ height: 100, width: 100 });
  await page.drawImage(await Source.fromBytes(png), null, null, { height: 100, width: 100 });
}`,
  );
}

/** Page script: the largest difference between the red, green and blue of a pixel of `pdf`'s page 1. */
const COLOURFULNESS = `const rendered = await Sink.inMemory();
await (await pdf.page({ index: 0 })).render(rendered);
const bitmap = await createImageBitmap(new Blob([await rendered.takeBytes()]));
const context = new OffscreenCanvas(bitmap.width, bitmap.height).getContext("2d");
context.drawImage(bitmap, 0, 0);
const { data } = context.getImageData(0, 0, bitmap.width, bitmap.height);
let most = 0;
for (let at = 0; at < data.length; at += 4) {
  const pixel = data.subarray(at, at + 3);
  most = Math.max(most, Math.max(...pixel) - Math.min(...pixel));
}
return most;`;

/** Page script: the widths of the images of `pdf`. */
const WIDTHS = `const widths = [];
for (let number = 1; number < 50; number += 1) {
  const object = await pdf.object({ id: { generation: 0, number } });
  if (object.includes("/Subtype /Image")) {
    widths.push(Number(/\\/Width (?<width>\\d+)/u.exec(object).groups.width));
  }
}
return widths;`;

async function size(page: ToolPage, name: string): Promise<number> {
  return (await page.download(`Download ${name}`)).length;
}

async function packed(page: ToolPage, name: string): Promise<boolean> {
  return OBJECT_STREAM.test(new TextDecoder("latin1").decode(await page.download(`Download ${name}`)));
}

it("images shrink with the quality and the resolution, and the pages stay", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const before = await addNoise(page);
    await page.click("Compress");
    await page.check("Custom");
    await page.click("Compress now");
    const first = await size(page, "noise.pdf");
    assert.ok(first < before, `${first} bytes of ${before}`);
    const pages = (await page.pages("noise.pdf")).map((found) => ({ ...found, content: "" }));
    assert.deepEqual(pages, [PAGE, PAGE]);

    await page.click("Undo");
    await page.reach("Image quality");
    for (let press = 0; press < PRESSES; press += 1) {
      await page.press("left");
    }
    await page.click("Compress now");
    const second = await size(page, "noise.pdf");
    assert.ok(second < first, `${second} bytes of ${first}`);

    await page.click("Undo");
    await page.reach("Reduce image resolution");
    await page.press("space");
    await page.click("Compress now");
    const widths = (await page.read("noise.pdf", WIDTHS)) as number[];
    assert.ok(widths.length > 0 && widths.every((width) => width <= DOWNSAMPLED), `${widths}`);
  });
});

it("with nothing selected every file is compressed, and one undo brings all back", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const names = ["noise.pdf", "more.pdf"];
    for (const name of names) {
      await addNoise(page, name);
      assert.ok((await size(page, name)) > 0);
    }
    const before = [await page.download("Download noise.pdf"), await page.download("Download more.pdf")];
    await page.click("Compress");
    await page.click("Compress now");
    assert.deepEqual(await page.settled(ARROWS, [true, true]), [true, true]);
    for (const [index, name] of names.entries()) {
      assert.ok((await size(page, name)) < (before[index]?.length ?? 0), name);
    }
    await page.click("Undo");
    assert.deepEqual(await page.settled(ARROWS, [false, false]), [false, false]);
    const after = [await page.download("Download noise.pdf"), await page.download("Download more.pdf")];
    assert.deepEqual(after.map(String), before.map(String));
  });
});

it("a file that would not get smaller is left alone and named", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await addNoise(page);
    // Saved by the library, it has no image, and with every optimization off nothing makes it smaller.
    await page.give("plain.pdf", PLAIN);
    assert.deepEqual(...(await page.desk(NOISE, ["plain.pdf", "Page 1"])));
    await page.click("Compress");
    await page.check("Custom");
    for (const name of OPTIMIZATIONS) {
      await page.click(name, "checkbox");
    }
    await page.click("Compress now");
    const told = `["noise.pdf", "plain.pdf"].map((name) =>
  document.querySelector("[role=dialog] .panel-missed")?.textContent.includes(name) ?? null)`;
    assert.deepEqual(await page.settled(told, [false, true]), [false, true]);
    assert.deepEqual(await page.settled(ARROWS, [true, false]), [true, false]);
  });
});

it("what did not get smaller is told of the files it is about, also once the panel is closed", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    for (const name of ["plain.pdf", "other.pdf"]) {
      await page.give(name, PLAIN);
    }
    assert.deepEqual(...(await page.desk(["plain.pdf", "Page 1"], ["other.pdf", "Page 1"])));
    await page.click("Select plain.pdf", "checkbox");
    await page.click("Compress");
    await page.check("Custom");
    for (const name of OPTIMIZATIONS) {
      await page.click(name, "checkbox");
    }
    await page.click("Compress now");
    const told = 'document.querySelector("[role=dialog] .panel-missed")?.textContent.includes("plain.pdf") ?? null';
    assert.equal(await page.settled(told, true), true);
    await page.click("Select plain.pdf", "checkbox");
    await page.click("Select other.pdf", "checkbox");
    assert.equal(await page.settled(told, null), null);

    // Holds the save until the panel is closed.
    await page.run(HOLD);
    await page.click("Compress now");
    await page.click("Close");
    await page.run("release();");
    assert.deepEqual(...(await page.display("other.pdf", "Left alone, not smaller: other.pdf")));
  });
});

it("one file that fails is named, and the others are compressed", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await addNoise(page);
    await page.choose(corpus("pages", "page-stream.pdf"));
    // Its page cannot be copied, as it is once the file is rebuilt.
    await page.click("Add blank page to page-stream.pdf");
    await page.click("Clear selection");
    const desk = [NOISE, ["page-stream.pdf", "Page 1", "Page 2, blank"]];
    assert.deepEqual(...(await page.desk(...desk)));
    await page.click("Compress");
    await page.click("Compress now");
    const failed =
      'document.querySelector("[role=dialog] .panel-missed")?.textContent.includes("page-stream.pdf") ?? null';
    assert.equal(await page.settled(failed, true), true);
    assert.deepEqual(...(await page.desk(...desk)));
    const smaller = `${inTray("noise.pdf", ".tray-size")}?.textContent.includes("→") ?? null`;
    assert.equal(await page.settled(smaller, true), true);
    // Alone, it is all that fails.
    await page.click("Select page-stream.pdf", "checkbox");
    await page.click("Compress now");
    const toast = 'document.querySelector("[data-slot=toast]")?.textContent.includes("page-stream.pdf") ?? null';
    assert.equal(await page.settled(toast, true), true);
  });
});

it("once compressed, a file is left alone, and shows its first size", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await addNoise(page);
    const first = await page.download("Download noise.pdf");
    const shown = 'document.querySelector(".tray-size").textContent.split("→")[0].replace(/\\s+/gu, " ").trim()';
    const before = await page.run(`return ${shown};`);
    await page.click("Compress");
    await page.click("Greyscale", "switch");
    await page.click("Compress now");
    assert.deepEqual(await page.settled(ARROWS, [true]), [true]);
    const once = await page.download("Download noise.pdf");
    await page.click("Compress now");
    const left = 'document.querySelector("[role=dialog] .panel-missed")?.textContent.includes("noise.pdf") ?? null';
    assert.equal(await page.settled(left, true), true);
    assert.equal(String(await page.download("Download noise.pdf")), String(once));
    // With less, it is compressed again.
    await page.check("Smaller");
    await page.click("Compress now");
    const smaller = 'document.querySelector("[role=dialog] .panel-told")?.textContent.includes("→") ?? null';
    assert.equal(await page.settled(smaller, true), true);
    assert.ok((await size(page, "noise.pdf")) < once.length);
    assert.equal(await page.settled(shown, before), before);
    await page.click("Undo");
    await page.click("Undo");
    assert.equal(String(await page.download("Download noise.pdf")), String(first));
  });
});

it("sizes before and after are both shown only if they do not read the same", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const pages = `const pdf = await Document.create();
for (let index = 0; index < 4; index += 1) {
  await pdf.insertBlankPage({ height: 100, width: 100 });
}`;
    // A JPEG image stays as it is: with a comment that makes it 9700 bytes, what is saved is lost in the rounding.
    const noise = `const canvas = new OffscreenCanvas(8, 8);
canvas.getContext("2d").fillRect(0, 0, 8, 8);
const plain = new Uint8Array(await (await canvas.convertToBlob({ type: "image/jpeg" })).arrayBuffer());
const jpeg = new Uint8Array(9700);
const length = jpeg.length - plain.length;
let state = 1;
jpeg.set(plain.subarray(0, 2));
for (let at = 2; at < length + 2; at += 1) {
  state = (state * 48271) % 2147483647;
  jpeg[at] = state % 256;
}
jpeg.set([0xff, 0xfe, (length - 2) >> 8, (length - 2) % 256], 2);
jpeg.set(plain.subarray(2), length + 2);
await (await pdf.page({ index: 0 })).drawImage(await Source.fromBytes(jpeg), null, null, { height: 100, width: 100 });`;
    const names = ["noise.pdf", "plain.pdf"];
    const before = [await page.give("noise.pdf", `${pages}\n${noise}`), await page.give("plain.pdf", pages)];
    assert.deepEqual(await page.settled(ARROWS, [false, false]), [false, false]);
    await page.click("Compress");
    await page.check("Keep images");
    await page.click("Compress now");
    assert.deepEqual(await page.settled(ARROWS, [false, true]), [false, true]);
    const told = `[...document.querySelectorAll("[role=dialog] .panel-told p")].slice(0, 2).map((line) =>
  [line.textContent.split(":")[0], line.textContent.includes("→")])`;
    const lines = [
      ["noise.pdf", false],
      ["plain.pdf", true],
    ];
    assert.deepEqual(await page.settled(told, lines), lines);
    for (const [index, name] of names.entries()) {
      const after = await size(page, name);
      assert.ok(after < (before[index] ?? 0), `${name}: ${after} bytes of ${before[index]}`);
    }
  });
});

it("images can stay as they are", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await addNoise(page);
    const images = `const found = [];
for (let number = 1; number < 50; number += 1) {
  const id = { generation: 0, number };
  if ((await pdf.object({ id })).includes("/Subtype /Image")) {
    const sink = await Sink.inMemory();
    await pdf.streamData(sink, { decode: true, id });
    const hash = await crypto.subtle.digest("SHA-256", (await sink.takeBytes()).slice());
    found.push(new Uint8Array(hash).toHex());
  }
}
return [...new Set(found)];`;
    const before = await page.read("noise.pdf", images);
    await page.click("Compress");
    await page.check("Keep images");
    await page.click("Compress now");
    assert.deepEqual(await page.settled(ARROWS, [true]), [true]);
    assert.deepEqual(await page.read("noise.pdf", images), before);
    await page.click("Undo");
    await page.check("Custom");
    await page.click("Recompress images", "switch");
    await page.click("Compress now");
    assert.deepEqual(await page.settled(ARROWS, [true]), [true]);
    assert.deepEqual(await page.read("noise.pdf", images), before);
  });
});

it("a compressed file keeps its password, and shows its page without asking for it", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("encryption", "r4-aes-128.pdf"));
    await page.fill("Password", "user");
    await page.press("enter");
    await page.click("Compress");
    // Gray files are kept even if larger.
    await page.click("Greyscale", "switch");
    await page.click("Compress now");
    const remade = `${inTray("r4-aes-128.pdf", ".tray-size")}?.textContent.includes("→")`;
    assert.equal(await page.settled(remade, true), true);
    const shown = `[Boolean(${inTray("r4-aes-128.pdf", ".paper img")}?.naturalWidth), document.querySelector("[type=password]")]`;
    assert.deepEqual(await page.settled(shown, [true, null]), [true, null]);
    assert.equal(await page.read("r4-aes-128.pdf", "return (await pdf.encryption()).cipher;", "user"), "Aes128");
  });
});

it("a resolution out of range is refused, and any other is used", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await addNoise(page);
    await page.click("Compress");
    await page.check("Custom");
    await page.click("Reduce image resolution", "switch");
    for (const wrong of ["601", "0", "", "1.5"]) {
      await page.fill("Resolution (DPI)", wrong);
      assert.deepEqual(await page.settled(REFUSED, [true, true, true]), [true, true, true], wrong);
      await page.fill("Resolution (DPI)", "90");
      assert.deepEqual(await page.settled(REFUSED, [false, false, false]), [false, false, false]);
    }
    await page.click("Compress now");
    const widths = (await page.read("noise.pdf", WIDTHS)) as number[];
    // 100 points at 90 pixels per inch.
    assert.ok(widths.length > 0 && widths.every((width) => width <= 125), `${widths}`);
  });
});

it("grayscale leaves no colour", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await addNoise(page);
    assert.ok(((await page.read("noise.pdf", COLOURFULNESS)) as number) > 0);
    await page.click("Compress");
    await page.reach("Greyscale");
    await page.press("space");
    await page.click("Compress now");
    assert.equal(await page.read("noise.pdf", COLOURFULNESS), 0);
  });
});

it("objects are packed into streams unless that is off", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await addNoise(page);
    await page.click("Compress");
    await page.click("Compress now");
    assert.equal(await packed(page, "noise.pdf"), true);
    await page.click("Undo");
    await page.check("Custom");
    await page.click(PACK, "checkbox");
    await page.click("Compress now");
    assert.equal(await packed(page, "noise.pdf"), false);
  });
});

it("a file is made gray once, also one whose gray saves as other bytes each time", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(corpus("optimize", "gray-shared-indexed.pdf"));
    await page.click("Compress");
    await page.click("Greyscale", "switch");
    await page.click("Compress now");
    assert.deepEqual(await page.settled(ARROWS, [true]), [true]);
    const once = await page.download("Download gray-shared-indexed.pdf");
    await page.click("Compress now");
    const left =
      'document.querySelector("[role=dialog] .panel-missed")?.textContent.includes("gray-shared-indexed.pdf")';
    assert.equal(await page.settled(`${left} ?? null`, true), true);
    assert.equal(String(await page.download("Download gray-shared-indexed.pdf")), String(once));
  });
});

it("what came of a job stays with its files when others are selected meanwhile", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    for (const name of ["plain.pdf", "other.pdf"]) {
      await page.give(name, PLAIN);
    }
    assert.deepEqual(...(await page.desk(["plain.pdf", "Page 1"], ["other.pdf", "Page 1"])));
    await page.click("Select plain.pdf", "checkbox");
    await page.click("Compress");
    await page.check("Keep images");
    await page.click("Compress now");
    const missed = 'document.querySelector("[role=dialog] .panel-missed")?.textContent.includes("plain.pdf") ?? null';
    const saved = 'document.querySelector("[role=dialog] :is(.panel-told, .panel-missed)") !== null';
    assert.equal(await page.settled(saved, true), true);
    // Now nothing makes it smaller.
    await page.run(HOLD);
    await page.click("Compress now");
    await page.click("Select plain.pdf", "checkbox");
    await page.click("Select other.pdf", "checkbox");
    await page.run("release();");
    assert.equal(await page.settled('document.querySelector(".panel-cancel")', null), null);
    assert.equal(await page.run(`return ${missed};`), null);
    await page.click("Select other.pdf", "checkbox");
    await page.click("Select plain.pdf", "checkbox");
    assert.equal(await page.settled(missed, true), true);
  });
});
