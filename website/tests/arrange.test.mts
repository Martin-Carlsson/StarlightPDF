// Arranging and merging PDFs on the root page, in headless Chrome driven through DevTools; downloads are the browser's.
import assert from "node:assert/strict";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { it } from "node:test";
import { browse, serve, UNTIL } from "./browser.mts";
import { evaluate, type Send, withPage } from "./library.mts";

const CORPUS = resolve(import.meta.dirname, "..", "..", "tests", "corpus");
const TARGET = join(CORPUS, "insert", "target.pdf");
const FORM = join(CORPUS, "split", "form-fields.pdf");
const LINKS = join(CORPUS, "insert", "links.pdf");
const UNMERGEABLE = join(CORPUS, "pages", "page-stream.pdf");
const ENCRYPTED = join(CORPUS, "encryption", "r4-aes-128.pdf");
const LIMIT = 60_000;
const TAB_LIMIT = 60;
const SHIFT = 8;

const PAGE_1 = "target.pdf page 1";
const PAGE_2 = "target.pdf page 2";
const BOTH = [PAGE_1, PAGE_2];
const SWAPPED = [PAGE_2, PAGE_1];
const MERGED = [...BOTH, "form-fields.pdf page 1", "form-fields.pdf page 2"];
// The content streams tests/corpus-generators/insert.py and split.py give the pages.
const CONTENT_1 = "/X Do";
const CONTENT_2 = "3 w /X Do";
const FORM_CONTENT = "0 0 m 100 100 l S";

const KEYS = {
  enter: { code: "Enter", key: "Enter", text: "\r", windowsVirtualKeyCode: 13 },
  space: { code: "Space", key: " ", text: " ", windowsVirtualKeyCode: 32 },
  tab: { code: "Tab", key: "Tab", windowsVirtualKeyCode: 9 },
};

/** Page script: the accessible name of a button named by its label or text, and the enabled button of a name. */
const BUTTONS = `const nameOf = (element) => (element.getAttribute("aria-label") ?? element.textContent).trim();
const button = (name) =>
  until("an enabled button " + name, () =>
    [...document.querySelectorAll("button")].find((found) => nameOf(found) === name && !found.disabled),
  );`;

interface Page {
  readonly content: string;
  readonly rotation: number;
}

/** The root page and the downloads it makes. */
class Arranger {
  readonly #begun: readonly string[];
  readonly #completed: Promise<string>;
  readonly #directory: string;
  readonly #send: Send;

  constructor(send: Send, directory: string, begun: readonly string[], completed: Promise<string>) {
    this.#send = send;
    this.#directory = directory;
    this.#begun = begun;
    this.#completed = completed;
  }

  /** How many downloads have begun. */
  get begun(): number {
    return this.#begun.length;
  }

  async run(script: string): Promise<unknown> {
    return await evaluate(this.#send, `(async () => {\n${UNTIL}\n${BUTTONS}\n${script}\n})()`);
  }

  /** Chooses `paths` in the page's file input. */
  async choose(...paths: string[]): Promise<void> {
    await this.run('await until("a file input", () => document.querySelector("input[type=file]"));');
    const { result: input } = await this.#send("Runtime.evaluate", {
      expression: 'document.querySelector("input[type=file]")',
    });
    await this.#send("DOM.setFileInputFiles", { files: paths, objectId: input?.objectId });
  }

  /** Drops the file at `path` on the middle of `main`, as a user does: only where a dragover accepts it. */
  async drop(path: string): Promise<void> {
    const at = (await this.run(`const box = document.querySelector("main").getBoundingClientRect();
return { x: box.x + box.width / 2, y: box.y + box.height / 2 };`)) as Record<string, number>;
    const data = { dragOperationsMask: 1, files: [path], items: [] };
    await this.#send("Input.dispatchDragEvent", { ...at, data, type: "dragEnter" });
    await this.#send("Input.dispatchDragEvent", { ...at, data, type: "dragOver" });
    await this.#send("Input.dispatchDragEvent", { ...at, data, type: "drop" });
  }

  /** The names of the thumbnails, each null until its image is decoded, once they are `names` or time runs out. */
  async thumbnails(names: readonly string[]): Promise<unknown> {
    return await this.run(`let found;
await until("the thumbnails", () => {
  found = [...document.querySelectorAll("main ol > li")]
    .map((item) => item.querySelector("img"))
    .map((image) => image?.naturalWidth > 0 ? image.alt : null);
  return JSON.stringify(found) === ${JSON.stringify(JSON.stringify(names))};
}).catch(() => undefined);
return found;`);
  }

  async click(name: string): Promise<void> {
    await this.run(`(await button(${JSON.stringify(name)})).click();`);
  }

  async press(key: keyof typeof KEYS, modifiers = 0): Promise<void> {
    await this.#send("Input.dispatchKeyEvent", { ...KEYS[key], modifiers, type: "keyDown" });
    await this.#send("Input.dispatchKeyEvent", { ...KEYS[key], modifiers, type: "keyUp" });
  }

  /** Moves the focus to the button `name` by Tab, or Shift+Tab with `modifiers` SHIFT, in at most `left` presses. */
  async reach(name: string, modifiers = 0, left = TAB_LIMIT): Promise<void> {
    const focused = await this.run("return document.activeElement && nameOf(document.activeElement);");
    if (focused === name) {
      return;
    }
    if (left === 0) {
      throw new Error(`${TAB_LIMIT} presses of Tab do not reach the button ${name}`);
    }
    await this.press("tab", modifiers);
    await this.reach(name, modifiers, left - 1);
  }

  /** The pages of the download, once complete, read by the library. */
  async downloaded(): Promise<Page[]> {
    const bytes = (await readFile(join(this.#directory, await this.#completed))).join(",");
    return (await this.run(`const { Document, Sink, Source } = globalThis.starlightpdf;
const pdf = await Document.open(await Source.fromBytes(new Uint8Array([${bytes}])));
const count = await pdf.pageCount();
const pages = [];
for (let index = 0; index < count; index += 1) {
  const page = await pdf.page({ index });
  const { number, generation } = /\\/Contents (?<number>\\d+) (?<generation>\\d+) R/u.exec(
    await pdf.object({ id: await page.id() }),
  ).groups;
  const sink = await Sink.inMemory();
  await pdf.streamData(sink, { decode: true, id: { generation: Number(generation), number: Number(number) } });
  pages.push({ content: new TextDecoder().decode(await sink.takeBytes()).trim(), rotation: await page.rotation() });
}
return pages;`)) as Page[];
  }
}

/** Runs `use` on the root page, hydrated and its library loaded. */
async function arrange(use: (page: Arranger) => Promise<void>): Promise<void> {
  const site = await serve("");
  const directory = await mkdtemp(join(tmpdir(), "starlightpdf-downloads-"));
  const begun: string[] = [];
  const completed = Promise.withResolvers<string>();
  try {
    await withPage(
      `${site.origin}/`,
      async (send, browser) => {
        // Names each download by its guid.
        await browser("Browser.setDownloadBehavior", {
          behavior: "allowAndName",
          downloadPath: directory,
          eventsEnabled: true,
        });
        const page = new Arranger(send, directory, begun, completed.promise);
        await page.run(`await started({ contentWindow: window });
await until("globalThis.starlightpdf", () => globalThis.starlightpdf);`);
        await use(page);
      },
      ({ method, params }) => {
        const { guid, state } = params ?? {};
        if (method === "Browser.downloadWillBegin") {
          begun.push(String(guid));
        } else if (method === "Browser.downloadProgress" && state === "completed") {
          completed.resolve(String(guid));
        }
      },
    );
  } finally {
    await site.close();
    await rm(directory, { force: true, maxRetries: 10, recursive: true });
  }
}

it("the root page has the GitHub link and theme toggle of the docs and shares the theme", {
  timeout: LIMIT,
}, async () => {
  const { report } = await browse(`const visible = (element) => element.checkVisibility({ visibilityProperty: true });
const toggleOf = (frame) => frame.contentDocument.querySelector('button[aria-label="Toggle theme"]');
const header = (frame) => {
  const link = frame.contentDocument.querySelector('a[href="https://github.com/Martin-Carlsson/StarlightPDF"]');
  const toggle = toggleOf(frame);
  return {
    // The toggle's style sheet shows one of its two icons.
    icons: toggle && [...toggle.querySelectorAll("svg")].filter(visible).length,
    link: link && visible(link) && link.innerText.trim(),
    toggle: toggle && visible(toggle),
  };
};
const scheme = (frame) => frame.contentWindow.getComputedStyle(frame.contentDocument.documentElement).colorScheme;
const tool = await open("/");
await started(tool);
const docs = await open("/docs");
const headers = { docs: header(docs), tool: header(tool) };
if (!headers.tool.toggle) {
  return { headers };
}
const system = matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
toggleOf(tool).click();
const chosen = await open("/docs");
const onDocs = scheme(chosen);
await started(chosen);
toggleOf(chosen).click();
const onTool = scheme(await open("/"));
return { headers, themes: { onDocs: onDocs !== system && onDocs, onTool: onTool === system && onTool }, system };`);
  const { text } = report as { text?: { headers?: { docs?: { link?: string } }; system?: string } };
  const header = { icons: 1, link: text?.headers?.docs?.link, toggle: true };
  assert.ok(header.link?.startsWith("GitHub"), JSON.stringify(report));
  const system = text?.system;
  assert.deepEqual(report, {
    ok: true,
    text: {
      headers: { docs: header, tool: header },
      system,
      themes: { onDocs: system === "dark" ? "light" : "dark", onTool: system },
    },
  });
});

it("opening a PDF by picker or by drop shows a thumbnail per page", { timeout: LIMIT }, async () => {
  await arrange(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(await page.thumbnails(BOTH), BOTH);
  });
  await arrange(async (page) => {
    await page.drop(TARGET);
    assert.deepEqual(await page.thumbnails(BOTH), BOTH);
  });
});

it("moving page 2 before page 1 downloads the pages swapped", { timeout: LIMIT }, async () => {
  await arrange(async (page) => {
    await page.choose(TARGET);
    await page.click(`Move ${PAGE_2} earlier`);
    assert.deepEqual(await page.thumbnails(SWAPPED), SWAPPED);
    await page.click("Download");
    assert.deepEqual(await page.downloaded(), [
      { content: CONTENT_2, rotation: 270 },
      { content: CONTENT_1, rotation: 270 },
    ]);
  });
});

it("turning page 1 clockwise downloads rotations 0 and 270", { timeout: LIMIT }, async () => {
  await arrange(async (page) => {
    await page.choose(TARGET);
    await page.click(`Turn ${PAGE_1} clockwise`);
    await page.click("Download");
    assert.deepEqual(await page.downloaded(), [
      { content: CONTENT_1, rotation: 0 },
      { content: CONTENT_2, rotation: 270 },
    ]);
  });
});

it("deleting page 1 downloads the original page 2 alone", { timeout: LIMIT }, async () => {
  await arrange(async (page) => {
    await page.choose(TARGET);
    await page.click(`Delete ${PAGE_1}`);
    assert.deepEqual(await page.thumbnails([PAGE_2]), [PAGE_2]);
    await page.click("Download");
    assert.deepEqual(await page.downloaded(), [{ content: CONTENT_2, rotation: 270 }]);
  });
});

it("the thumbnails of a second PDF follow those of the first", { timeout: LIMIT }, async () => {
  await arrange(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(await page.thumbnails(BOTH), BOTH);
    await page.choose(FORM);
    assert.deepEqual(await page.thumbnails(MERGED), MERGED);
  });
});

it("downloading asks before dropping content", { timeout: LIMIT }, async () => {
  await arrange(async (page) => {
    const asked = 'await until("the question", () => document.querySelector("[role=alertdialog]"));';
    await page.choose(TARGET);
    assert.deepEqual(await page.thumbnails(BOTH), BOTH);
    await page.choose(FORM);
    assert.deepEqual(await page.thumbnails(MERGED), MERGED);
    await page.click("Download");
    await page.run(asked);
    await page.click("Cancel");
    await page.run('await until("no question", () => !document.querySelector("[role=alertdialog]"));');
    // Asking again takes as long as a download that Cancel had wrongly started.
    await page.click("Download");
    await page.run(asked);
    assert.equal(page.begun, 0);
    await page.click("Download anyway");
    assert.deepEqual(await page.downloaded(), [
      { content: CONTENT_1, rotation: 270 },
      { content: CONTENT_2, rotation: 270 },
      { content: FORM_CONTENT, rotation: 0 },
      { content: FORM_CONTENT, rotation: 0 },
    ]);
    assert.equal(page.begun, 1);
  });
});

it("a page between pages that link each other loses nothing", { timeout: LIMIT }, async () => {
  await arrange(async (page) => {
    const [first, ...rest] = ["links.pdf page 1", "links.pdf page 2", "links.pdf page 3"];
    await page.choose(LINKS, TARGET);
    assert.deepEqual(await page.thumbnails([first, ...rest, ...BOTH]), [first, ...rest, ...BOTH]);
    await page.click(`Move ${PAGE_1} earlier`);
    await page.click(`Move ${PAGE_1} earlier`);
    const mixed = [first, PAGE_1, ...rest, PAGE_2];
    assert.deepEqual(await page.thumbnails(mixed), mixed);
    await page.click("Download");
    // Completes only if no question is asked.
    assert.deepEqual(await page.downloaded(), [
      { content: "0.4 g", rotation: 0 },
      { content: CONTENT_1, rotation: 270 },
      { content: "0.5 g", rotation: 0 },
      { content: "0.6 g", rotation: 0 },
      { content: CONTENT_2, rotation: 270 },
    ]);
  });
});

it("a failed download shows an error", { timeout: LIMIT }, async () => {
  await arrange(async (page) => {
    const names = [...BOTH, "page-stream.pdf page 1"];
    await page.choose(TARGET, UNMERGEABLE);
    assert.deepEqual(await page.thumbnails(names), names);
    await page.click("Download");
    await page.run('await until("an error", () => document.querySelector("[role=alert]"));');
    assert.equal(page.begun, 0);
  });
});

it("move, turn and delete work by keyboard alone", { timeout: LIMIT }, async () => {
  await arrange(async (page) => {
    await page.choose(TARGET);
    assert.deepEqual(await page.thumbnails(BOTH), BOTH);
    await page.reach(`Move ${PAGE_2} earlier`);
    await page.press("enter");
    assert.deepEqual(await page.thumbnails(SWAPPED), SWAPPED);
    await page.reach(`Turn ${PAGE_2} clockwise`, SHIFT);
    await page.press("space");
    await page.reach(`Delete ${PAGE_1}`);
    await page.press("enter");
    assert.deepEqual(await page.thumbnails([PAGE_2]), [PAGE_2]);
    await page.reach("Download");
    await page.press("enter");
    assert.deepEqual(await page.downloaded(), [{ content: CONTENT_2, rotation: 0 }]);
  });
});

it("an encrypted PDF shows an error naming the file and no thumbnail", { timeout: LIMIT }, async () => {
  await arrange(async (page) => {
    await page.choose(ENCRYPTED);
    const thumbnails = await page.run(`await until("an error naming the file", () =>
  [...document.querySelectorAll("[role=alert]")].some((alert) => alert.textContent.includes("r4-aes-128.pdf")),
);
return document.querySelectorAll("main ol > li").length;`);
    assert.equal(thumbnails, 0);
  });
});
