// What the tool looks, moves and sounds like where that could break unnoticed.
import assert from "node:assert/strict";
import { it } from "node:test";
import { corpus, inTray, LIMIT, onTool, pageOf } from "./tool.mts";

const TARGET = corpus("insert", "target.pdf");
const TWO = ["target.pdf", "Page 1", "Page 2"];
const MIDDLE = { x: 0.5, y: 0.5 };
const DOWNLOAD = 'document.querySelector("[aria-label=Download]")';
const SOUNDS = 'document.querySelector("[aria-label=Sounds]")';
const VIBRATION = 'document.querySelector("[aria-label=Vibration]")';
const PRESSED = `${SOUNDS}.ariaPressed`;
/** Of non-text parts that show a state (WCAG 2.2, 1.4.11). */
const CONTRAST = 3;
/** The contrast of two computed colours (WCAG 2.2, contrast ratio and relative luminance). */
const RATIO = `const luminance = (colour) => {
  const context = new OffscreenCanvas(1, 1).getContext("2d");
  context.fillStyle = colour;
  context.fillRect(0, 0, 1, 1);
  const [red, green, blue] = [...context.getImageData(0, 0, 1, 1).data].map((value) =>
    value / 255 <= 0.04045 ? value / 255 / 12.92 : ((value / 255 + 0.055) / 1.055) ** 2.4);
  return 0.2126 * red + 0.7152 * green + 0.0722 * blue;
};
const ratio = (...colours) => {
  const [dark, light] = colours.map(luminance).sort((one, other) => one - other);
  return (light + 0.05) / (dark + 0.05);
};`;

it("a selected page stands out from paper and desk", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    await page.pick("target.pdf", 1);
    for (const scheme of ["light", "dark"]) {
      await page.emulate("prefers-color-scheme", scheme);
      const ratios = (await page.run(`${RATIO}
const [chosen, other] = [${pageOf("target.pdf", 1)}, ${pageOf("target.pdf", 2)}]
  .map((found) => getComputedStyle(found.querySelector(".paper")));
const { backgroundColor: desk } = getComputedStyle(document.documentElement);
return [chosen.outlineStyle, other.outlineStyle, ratio(chosen.outlineColor, desk), ratio(chosen.outlineColor, chosen.backgroundColor)];`)) as [
        string,
        string,
        number,
        number,
      ];
      const [chosen, other, desk, paper] = ratios;
      assert.deepEqual(
        [chosen, other, desk >= CONTRAST, paper >= CONTRAST],
        ["solid", "none", true, true],
        `${ratios}`,
      );
    }
  });
});

it("every key has a legend that shows, on a tablet too", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    const unnamed = `const keys = [...document.querySelectorAll(".console .key")];
const boxes = (found) => found.getBoundingClientRect();
return [keys.length > 15, keys.filter((key) => {
  const [outer, legend] = [boxes(key), key.querySelector(".key-legend")];
  const inner = legend && boxes(legend);
  return !(inner && legend.checkVisibility() && inner.width > 10 && inner.height > 5 &&
    inner.left >= outer.left && inner.right <= outer.right && inner.bottom <= outer.bottom && outer.right <= innerWidth);
}).map(nameOf)];`;
    for (const width of [768, 1024, 1280, 1440]) {
      await page.resize(width);
      assert.deepEqual(await page.run(unnamed), [true, []], String(width));
    }
  });
});

it("a strip with pages out of sight has a scrollbar at once, and one that fits has none", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    // An element, as macOS hides its own until something scrolls: whether it shows, and with a thumb shorter than it.
    const bar = `[${inTray("target.pdf", "[data-slot=scroll-area-scrollbar]")}].map((found) => {
  const [track, thumb] = [found, found.firstElementChild].map((part) => part.getBoundingClientRect());
  const shows = getComputedStyle(found).visibility === "visible" && track.height >= 12 && thumb.width > 0;
  return [shows, shows && thumb.width < track.width - 2];
})[0]`;
    assert.deepEqual(await page.settled(bar, [false, false]), [false, false]);
    await page.resize(320, 700);
    assert.deepEqual(await page.settled(bar, [true, true]), [true, true]);
    const strip = inTray("target.pdf", ".strip");
    assert.equal(await page.run(`return ${strip}.scrollLeft;`), 0);
    await page.pick("target.pdf", 1);
    await page.sweep(inTray("target.pdf", "[data-slot=scroll-area-thumb]"), MIDDLE, { x: 1.5, y: 0.5 });
    assert.equal(await page.settled(`${strip}.scrollLeft > 0`, true), true);
    assert.equal(await page.run(`return ${pageOf("target.pdf", 1)}.ariaSelected;`), "true");
  });
});

it("a key has a ring for the keyboard, and none once clicked, also when the focus comes back", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    const key = 'document.querySelector(".new-file")';
    const ring = `getComputedStyle(${key}).outlineStyle`;
    // As a browser may do once a dialog closes.
    const back = `${key}.blur(); ${key}.focus({ focusVisible: true });`;
    await page.run(back);
    assert.equal(await page.settled(ring, "solid"), "solid");
    // No file picker: a headless browser never closes it.
    await page.run("HTMLInputElement.prototype.click = () => {}; HTMLInputElement.prototype.showPicker = () => {};");
    await page.sweep(key, MIDDLE, MIDDLE);
    await page.run(back);
    assert.equal(await page.run(`return ${key}.matches(":focus-visible");`), true);
    assert.equal(await page.settled(ring, "none"), "none");
    await page.press("escape");
    assert.equal(await page.settled(ring, "solid"), "solid");
  });
});

it("the console does not cover what gets the focus", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.choose(TARGET, corpus("insert", "links.pdf"), corpus("bookmarks", "read.pdf"));
    await page.run('await until("three files", () => document.querySelectorAll(".tray").length === 3);');
    const covered = `return [...document.querySelectorAll(".desk :is([data-page], button, [role=checkbox])")].flatMap((found) =>
  [0, document.documentElement.scrollHeight].flatMap((from) => {
    document.activeElement.blur();
    scrollTo(0, from);
    found.focus();
    const [{ bottom, top }, console] = [found, document.querySelector(".console")].map((box) => box.getBoundingClientRect());
    return document.activeElement === found && top < console.bottom && bottom > console.top ? [nameOf(found)] : [];
  }));`;
    // Its bar on two rows and on one, and its dock on a phone, upright and on its side (WCAG 2.2, 2.4.11).
    for (const [width, height, layout] of [
      [1024, 600, "bar"],
      [1440, 600, "bar"],
      [390, 844, "dock"],
      [844, 390, "dock"],
    ] as const) {
      await page.resize(width, height);
      assert.equal(await page.settled('document.querySelector(".console").dataset.layout', layout), layout);
      assert.deepEqual(await page.run(covered), [], `${width} by ${height}`);
    }
  });
});

it("a change of the desk moves pages, but not for those who prefer reduced motion", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const moves = `const { animate } = Element.prototype;
let moved = 0;
Element.prototype.animate = function (...how) {
  moved += 1;
  return animate.apply(this, how);
};
(await named("button", "Delete")).click();
await until("one page", () => document.querySelectorAll("[role=option]").length === 1);
await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));
Element.prototype.animate = animate;
return moved > 0;`;
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    await page.pick("target.pdf", 1);
    assert.equal(await page.run(moves), true);
    await page.click("Undo");
    assert.deepEqual(...(await page.desk(TWO)));
    // What the undoing moves, first.
    await page.run("await new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));");
    await page.emulate("prefers-reduced-motion", "reduce");
    await page.pick("target.pdf", 1);
    const durations = `return [${DOWNLOAD}, ${inTray("target.pdf", ".paper")}].map((found) => {
  const { animationDuration, transitionDuration } = getComputedStyle(found);
  return [animationDuration, transitionDuration];
});`;
    assert.deepEqual(await page.run(durations), [
      ["0s", "0s"],
      ["0s", "0s"],
    ]);
    assert.equal(await page.run(moves), false);
  });
});

it("sounds are off until switched on, and stay on", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    await page.run(`globalThis.contexts = 0;
const { AudioContext } = globalThis;
globalThis.AudioContext = class extends AudioContext {
  constructor(options) {
    super(options);
    globalThis.contexts += 1;
  }
};`);
    await page.click("Try a sample");
    await page.run(`await until("the sample", () => ${pageOf("sample.pdf", 6)});`);
    await page.sweep(inTray("sample.pdf", "[role=checkbox]"), MIDDLE, MIDDLE);
    assert.deepEqual(await page.run(`return [${PRESSED}, contexts];`), ["false", 0]);
    await page.sweep(SOUNDS, MIDDLE, MIDDLE);
    // Their first is the click that says they are on.
    assert.deepEqual([await page.settled(PRESSED, "true"), await page.run("return contexts;")], ["true", 1]);
    await page.run("location.reload();");
    assert.equal(await page.settled(`${SOUNDS}?.ariaPressed`, "true"), "true");
  });
});

it("switching sounds or vibration on gives one, and switching it off none", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // A click of a key is a tone and a burst of noise at once; letting go of it, another burst.
    await page.run(`await until("the keys", () => ${SOUNDS} && ${VIBRATION});
// It shows only where a finger is the pointer.
${VIBRATION}.style.display = "inline-flex";
globalThis.felt = { bursts: 0, pulses: 0, tones: 0 };
for (const [node, kind] of [[AudioBufferSourceNode, "bursts"], [OscillatorNode, "tones"]]) {
  const { start } = node.prototype;
  node.prototype.start = function (...when) {
    felt[kind] += 1;
    return start.apply(this, when);
  };
}
navigator.vibrate = () => {
  felt.pulses += 1;
  return true;
};`);
    /** What a press of the key gives, and what it and its tooltip then say. */
    async function press(key: string, how: "finger" | "keyboard" | "mouse"): Promise<unknown> {
      const before = await page.run(
        `Object.assign(felt, { bursts: 0, pulses: 0, tones: 0 }); return ${key}.ariaPressed;`,
      );
      if (how === "finger") {
        await page.swipe(key, { x: 0, y: 0 });
      } else if (how === "mouse") {
        await page.sweep(key, MIDDLE, MIDDLE);
      } else {
        await page.run(`${key}.focus();`);
        await page.press("enter");
      }
      const now = before === "true" ? "false" : "true";
      assert.equal(await page.settled(`${key}.ariaPressed`, now), now);
      return await page.run(`const { bursts, pulses, tones } = felt;
return { bursts, pulses, says: document.getElementById(${key}.getAttribute("aria-describedby"))?.textContent.trim(), tones };`);
    }
    const [on, off] = ["Sounds are on. Press to turn them off.", "Sounds are off. Press to turn them on."];
    for (const how of ["mouse", "keyboard"] as const) {
      assert.deepEqual(await press(SOUNDS, how), { bursts: 1, pulses: 0, says: on, tones: 1 }, how);
      assert.deepEqual(await press(SOUNDS, how), { bursts: 0, pulses: 0, says: off, tones: 0 }, how);
    }
    const [shakes, still] = ["Vibration is on. Press to turn it off.", "Vibration is off. Press to turn it on."];
    assert.deepEqual(await press(VIBRATION, "finger"), { bursts: 0, pulses: 0, says: still, tones: 0 });
    assert.deepEqual(await press(VIBRATION, "finger"), { bursts: 0, pulses: 1, says: shakes, tones: 0 });
  });
});

it("the same act sounds the same wherever it starts, and nothing done is silent", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    // Less motion is no less sound.
    await page.emulate("prefers-reduced-motion", "reduce");
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    // By the mouse, as a browser plays nothing before.
    await page.sweep(SOUNDS, MIDDLE, MIDDLE);
    await page.run(`globalThis.struck = [];
for (const node of [AudioBufferSourceNode, OscillatorNode]) {
  const { start } = node.prototype;
  node.prototype.start = function (when, offset, length) {
    struck.push(length ?? "tone");
    return start.call(this, when, offset, length);
  };
}`);
    /** What a cue is made of, bursts by their lengths, once what shows `after` it does. */
    async function strikes(act: () => Promise<unknown>, after: string): Promise<unknown[]> {
      await page.run("await new Promise((done) => setTimeout(done, 100)); struck.length = 0;");
      await act();
      assert.equal(await page.settled(after, true), true, after);
      return (await page.run("await new Promise((done) => setTimeout(done, 100)); return struck;")) as unknown[];
    }
    /** That the display says `note`. */
    function says(note: string): string {
      return `document.querySelector("[data-state=ready] .display-status")?.textContent.includes("${note}") ?? false`;
    }
    await page.click("Compress");
    const smaller = await strikes(() => page.click("Compress now"), says("Compressed 1 file"));
    const compressed = await strikes(() => page.click("Compress now"), says("not smaller"));
    // Only of the key let go, which a click by script gives too.
    const key = compressed;
    assert.equal(compressed.length, 1);
    assert.ok(smaller.length > 1);
    await page.click("Close");
    await page.pick("target.pdf", 1);
    const rotated = await strikes(() => page.click("Rotate right"), says("1 page rotated right"));
    const undone = await strikes(() => page.click("Undo"), says("Undone: 1 page rotated right"));
    const copied = await strikes(() => page.click("Duplicate"), says("1 page duplicated"));
    const refused = await strikes(
      () => page.choose(corpus("..", "corpus-generators", "insert.py")),
      says("insert.py not opened"),
    );
    assert.deepEqual(
      [rotated, undone, copied, refused].map((cue) => cue.length > key.length),
      [true, true, true, true],
    );
    // The same from its menu, and from the keyboard, which lets go of no key on the page.
    await page.click("Undo");
    await page.rightClick(pageOf("target.pdf", 1));
    const chosen = await strikes(() => page.click("Rotate right", "menuitem"), says("1 page rotated right"));
    await page.click("Undo");
    const turned = `nameOf(${pageOf("target.pdf", 1)}) === "Page 1, turned 90°"`;
    assert.equal(await page.settled(turned, false), false);
    const typed = await strikes(() => page.press("r"), turned);
    assert.deepEqual([chosen, [...key, ...typed]], [rotated, rotated]);
  });
});
