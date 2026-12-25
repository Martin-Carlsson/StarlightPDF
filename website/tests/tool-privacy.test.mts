// What the page says of the user's files (desk/Privacy.svelte), and that it keeps to it.
import assert from "node:assert/strict";
import { access } from "node:fs/promises";
import { join } from "node:path";
import { it } from "node:test";
import { builtFile, COPIED, newer, OK, type Read, readBuilt, SITE, serve } from "./browser.mts";
import { type Asked, corpus, LIMIT, launching, onTool, onToolAt, pageOf, type ToolPage } from "./tool.mts";

const TARGET = corpus("insert", "target.pdf");
const LINKS = corpus("insert", "links.pdf");
/** Opens with the password `user`. */
const ENCRYPTED = corpus("encryption", "r4-aes-128.pdf");
const TWO = ["target.pdf", "Page 1", "Page 2"];
const THREE = ["links.pdf", "Page 1", "Page 2", "Page 3"];
/** What stays in the browser. */
const LOCAL = new Set(["blob:", "data:"]);
/** The page, its library and the worker of that. */
const OWN = [/^\/$/u, /\.wasm$/u, /worker.*\.js$/iu];
/** The one that keeps a copy of the site, and what it alone asks for. */
const [SERVICE, KEPT] = ["/service-worker.js", "/docs/llms-full.txt"];
const PANEL = 'document.querySelector("[role=dialog]")';
const CLOSED = `await until("the panel to close", () => !${PANEL});`;

/** Whether the site has a file at `path`. */
async function isOfSite(path: string): Promise<boolean> {
  const found = await Promise.all(
    [path.slice(1), builtFile(path)].map((file) =>
      access(join(SITE, file)).then(
        () => file !== "",
        () => false,
      ),
    ),
  );
  return found.includes(true);
}

/**
 * Those of `asked` that could take anything out of the browser: all but a plain GET of a file of the site at `origin`, and
 * its service worker, which is listened to. `isKnown` tells the paths of the site, if that is not the build.
 */
async function leaks(
  asked: readonly Asked[],
  origin: string,
  isKnown: (path: string) => boolean | Promise<boolean> = isOfSite,
): Promise<Asked[]> {
  const found: Asked[] = [];
  for (const one of asked) {
    const { hash, origin: to, pathname, protocol, search } = new URL(one.url);
    const plain = one.method === "GET" && !one.body && to === origin && hash === "" && search === "";
    const isService = one.method === "service_worker" && one.url === `${origin}${SERVICE}`;
    if (!(LOCAL.has(protocol) || isService || (plain && (await isKnown(pathname))))) {
      found.push(one);
    }
  }
  return found;
}

/** What the page asks for with `CONTROL`, as `leaks` finds it; the service worker passes one on. */
const CONTROLS = [
  "GET /favicon.ico?a",
  "Network.webSocketCreated /",
  "POST /favicon.ico",
  "POST /favicon.ico",
  "refused /",
  "service: GET /favicon.ico?a",
  "shared_worker /favicon.ico",
];
/** Page script: asks in each way that could send something, and waits for no answer, as one may never come. */
const CONTROL = `fetch("/favicon.ico", { method: "POST", body: "a" }).catch(() => undefined);
fetch("/favicon.ico?a").catch(() => undefined);
fetch("https://example.invalid/").catch(() => undefined);
navigator.sendBeacon("/favicon.ico", "a");
globalThis.controls = [new WebSocket("ws://" + location.host), new SharedWorker("/favicon.ico")];`;
/** What the service worker asks for with `SERVICE_CONTROL`, as `leaks` finds it. */
const SERVICE_CONTROLS = ["service: GET /favicon.ico?a", "service: POST /favicon.ico", "service: refused /"];
/** As `CONTROL`, in the service worker. */
const SERVICE_CONTROL = `fetch("/favicon.ico", { method: "POST", body: "a" }).catch(() => undefined);
fetch("/favicon.ico?a").catch(() => undefined);
fetch("https://example.invalid/").catch(() => undefined);`;
/** Page script: waits for the service worker. */
const READY = "await navigator.serviceWorker.ready;";
/** In milliseconds: how long what was asked may take to be told of, and how often to look. */
const [HEARD, LOOK] = [10_000, 50];

/** The leaks of `asked`, in a fixed order, once there are `count` or time runs out. */
async function heard(asked: readonly Asked[], origin: string, count: number): Promise<string[]> {
  const end = performance.now() + HEARD;
  while (true) {
    const found = (await leaks(asked, origin)).map(
      ({ byService, method, url }) =>
        `${byService === true ? "service: " : ""}${method} ${url.slice(url.lastIndexOf("/"))}`,
    );
    if (found.length >= count || performance.now() > end) {
      return found.toSorted((one, other) => one.localeCompare(other));
    }
    await new Promise((done) => {
      setTimeout(done, LOOK);
    });
  }
}

async function unlock(page: ToolPage): Promise<void> {
  await page.fill("Password", "user");
  await page.press("enter");
}

/** Uses the panels for comments, signatures, watermarks, page numbers and passwords. */
async function mark(page: ToolPage): Promise<void> {
  await page.choose(corpus("signatures", "approval.pdf"), corpus("annotate", "markup.pdf"));
  await page.run(`await until("markup.pdf", () => document.querySelector(".tray[aria-label='markup.pdf']"));`);
  await page.click("Comments");
  await page.click("Remove all");
  await page.run(`await until("no comments", () => ${PANEL} && !${PANEL}.querySelector("li"));`);
  await page.click("Signatures");
  await page.run(`await until("the signature", () => ${PANEL}?.querySelector("[data-state=unchanged]"));`);
  await page.click("Watermark");
  await page.fill("Text", "Draft");
  await page.click("Add watermark");
  await page.run(CLOSED);
  await page.click("Page numbers");
  await page.click("Add numbers");
  await page.run(CLOSED);
  await page.click("Protect");
  await page.fill("Password to open", "secret");
  await page.click("Protect now");
  await page.run(CLOSED);
}

/** Writes, draws, marks and links on a page, and fills in a form. */
async function write(page: ToolPage): Promise<void> {
  const applied = `await until("the end", () =>
  document.querySelector(".editor-said")?.textContent.startsWith("Applied."));`;
  await page.choose(corpus("forms", "text.pdf"), corpus("blocks", "order.pdf"));
  await page.run(`await until("the files", () => ${pageOf("text.pdf", 1)} && ${pageOf("order.pdf", 1)});`);
  await page.pick("order.pdf", 1);
  await page.click("View");
  await page.shown();
  await page.click("Text");
  await page.click("Add text");
  await page.fill("Text", "Some text");
  await page.click("Draw");
  await page.click("Add shape");
  await page.click("Highlight");
  await page.click("Mark a word");
  await page.click("Note");
  await page.click("Add note");
  await page.fill("Note", "A note");
  await page.click("Link");
  await page.click("Add link");
  await page.fill("Address", "https://example.com/");
  await page.run(`await until("all five", () => document.querySelectorAll("[role=dialog] .edit-row").length === 5);`);
  await page.click("Apply");
  await page.run(applied);
  await page.click("Close");
  await page.pick("text.pdf", 1);
  await page.click("Fill form");
  await page.fill("Left", "Ada");
  await page.click("Apply");
  await page.run(applied);
  await page.click("Close");
}

/** Finds text in two files, opens a match, selects and redacts the matches, and saves and copies what is left. */
async function find(page: ToolPage): Promise<void> {
  await page.choose(corpus("blocks", "paragraph.pdf"), corpus("blocks", "order.pdf"));
  await page.run(`await until("both files", () => document.querySelectorAll(".tray").length === 2);`);
  await page.click("Find");
  await page.fill("Find in all files", "c");
  // The first file shows (CD) four times, the other (C) once.
  await page.run(`await until("the matches", () => ${PANEL}?.innerText.includes("5 matches on 2 pages in 2 files"));`);
  await page.press("enter");
  await page.shown();
  await page.press("escape");
  await page.run(`await until("the editor to close", () => !document.querySelector(".editor"));`);
  await page.click("Select pages with matches");
  await page.click("Redact matches");
  await page.click("Redact 5 matches");
  await page.run(`await until("no matches", () => ${PANEL}?.innerText.includes("No matches"));`);
  await page.download("Save text");
  // The headless browser does not let a page write to the clipboard.
  await page.run(
    "navigator.clipboard.write = async ([item]) => { globalThis.copied = await item.getType('text/plain'); };",
  );
  await page.click("Copy text");
  await page.run(`await until("the copy", () => globalThis.copied);`);
}

/** Has the system open a file with the app while that shows the documentation. */
async function launch(page: ToolPage): Promise<void> {
  await page.visit("/docs", await launching(TARGET));
  await page.run('globalThis.launch("target.pdf");');
  await page.run(`await until("the file", () => ${pageOf("target.pdf", 2)});`);
}

/** Tools beside those of the whole session, each group used in a session of its own. */
const USES = {
  Find: find,
  "a file that the system opens": launch,
  "comments, signatures, stamps and passwords": mark,
  "what is written on a page, a link too": write,
};

for (const [what, use] of Object.entries(USES)) {
  it(`with ${what}, the page only gets files of the site, and sends nothing`, { timeout: LIMIT }, async () => {
    const asked: Asked[] = [];
    await onTool(
      async (page) => {
        await use(page);
        const origin = String(await page.run("return location.origin;"));
        // It was heard.
        assert.ok(asked.some(({ url }) => url.endsWith(".wasm")));
        assert.deepEqual(await leaks(asked, origin), []);
      },
      { asked },
    );
  });
}

it("while a newer version takes over, the page only gets files of the site, and sends nothing", {
  timeout: LIMIT,
}, async () => {
  const next = await newer();
  let read: Read = readBuilt;
  const site = await serve("", async (name) => read(name));
  const asked: Asked[] = [];
  try {
    await onToolAt(
      `${site.origin}/`,
      async (page) => {
        await page.run(COPIED);
        await page.choose(TARGET);
        assert.deepEqual(...(await page.desk(TWO)));
        read = next;
        await page.run("await (await navigator.serviceWorker.ready).update();");
        await page.click("Reload for the new version");
        await page.run('await until("the new version", () => "newer" in (document.documentElement?.dataset ?? {}));');
        assert.deepEqual(...(await page.desk(TWO)));
        // It was heard from the worker of each.
        function copies(): number {
          return asked.filter(({ byService, url }) => byService === true && url.endsWith(KEPT)).length;
        }
        for (const end = performance.now() + HEARD; copies() < 2 && performance.now() < end; ) {
          await new Promise((done) => {
            setTimeout(done, LOOK);
          });
        }
        assert.equal(copies(), 2);
        function isServed(path: string): boolean {
          return site.served.some((one) => one.path === path && one.status === OK);
        }
        assert.deepEqual(await leaks(asked, site.origin, isServed), []);
      },
      asked,
    );
  } finally {
    await site.close();
  }
});

it("through a whole session, the page only gets files of the site, and sends nothing", { timeout: LIMIT }, async () => {
  const asked: Asked[] = [];
  await onTool(
    async (page) => {
      const origin = String(await page.run("return location.origin;"));
      // From the start, with its worker.
      await page.reload();
      await page.choose(TARGET, LINKS);
      assert.deepEqual(...(await page.desk(TWO, THREE)));
      await page.click("Compress");
      await page.click("Compress now");
      await page.run(
        'await until("smaller files", () => document.querySelector(".tray-size")?.textContent.includes("→"));',
      );
      await page.click("Close");
      await page.pick("target.pdf", 1);
      await page.click("Redact");
      await page.shown();
      await page.sweep('document.querySelector("svg[role=group]")', { x: 0.2, y: 0.2 }, { x: 0.6, y: 0.6 });
      await page.run(`await until("the box", () => document.querySelector("[aria-label^='Remove box']"));`);
      await page.click("Apply");
      await page.run(
        'await until("the end", () => document.querySelector(".editor-said")?.textContent.startsWith("Applied."));',
      );
      await page.click("Close");
      await page.choose(ENCRYPTED);
      await unlock(page);
      assert.deepEqual(...(await page.desk(TWO, THREE, ["r4-aes-128.pdf", "Page 1"])));
      await page.download("Download all");
      await page.run(
        'await until("all to be remembered", () => dispatchEvent(new Event("beforeunload", { cancelable: true })));',
      );
      await page.reload();
      assert.deepEqual(...(await page.desk(TWO, THREE, ["r4-aes-128.pdf", "Page 1, locked"])));
      await page.click("Enter password for r4-aes-128.pdf");
      await unlock(page);
      assert.deepEqual(...(await page.desk(TWO, THREE, ["r4-aes-128.pdf", "Page 1"])));
      await page.run(`await until("the page", () => ${pageOf("r4-aes-128.pdf", 1)}).then((found) => found.focus());`);
      await page.click("Select r4-aes-128.pdf", "checkbox");
      await page.click("Unlock");
      assert.equal(await page.read("r4-aes-128.pdf", "return await pdf.pageCount();"), 1);
      // It was heard.
      const paths = asked.map(({ url }) => new URL(url).pathname);
      for (const known of OWN) {
        assert.ok(
          paths.some((path) => known.test(path)),
          String(known),
        );
      }
      await page.run(COPIED);
      assert.ok(asked.some(({ byService, url }) => byService === true && url === `${origin}${KEPT}`));
      assert.deepEqual(await leaks(asked, origin), []);
      const services =
        "return (await navigator.serviceWorker.getRegistrations()).map(({ active }) => active?.scriptURL);";
      assert.deepEqual(await page.run(services), [`${origin}${SERVICE}`]);
      // What would send something is heard too.
      asked.length = 0;
      await page.run(CONTROL);
      assert.deepEqual(await heard(asked, origin, CONTROLS.length), CONTROLS);
      asked.length = 0;
      await page.runInWorker(SERVICE_CONTROL, "service_worker");
      assert.deepEqual(await heard(asked, origin, SERVICE_CONTROLS.length), SERVICE_CONTROLS);
    },
    { asked },
  );
});

it("the browser lets the library's worker and the service worker reach the site only", { timeout: LIMIT }, async () => {
  await onTool(
    async (page) => {
      await page.choose(TARGET);
      await page.click("Compress");
      await page.click("Compress now");
      await page.run('await until("the end", () => document.querySelector(".tray-size")?.textContent.includes("→"));');
      await page.run(READY);
      for (const type of ["worker", "service_worker"] as const) {
        const blocked = await page.runInWorker(
          `const said = new Promise((done) => {
  addEventListener("securitypolicyviolation", ({ effectiveDirective }) => done(effectiveDirective));
});
// Not waited for: let through, it may never end.
fetch("https://example.invalid/").catch(() => undefined);
return await Promise.race([said, new Promise((done) => setTimeout(done, ${HEARD}, "nothing"))]);`,
          type,
        );
        assert.equal(blocked, "connect-src", type);
      }
    },
    { asked: [] },
  );
});

const PROMISE = "Your files stay on your device";

it("the top row says at any width that files stay on the device, in the middle, and opens more to read", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    const key = "document.querySelector('header .promise-key')";
    const shown = `[${key}, document.querySelector("header .keep-key")].map((found) => {
  const { bottom, left, right, top } = found?.getBoundingClientRect() ?? { right: Infinity };
  return left >= 0 && right <= innerWidth && top >= 0 && bottom <= innerHeight && found.checkVisibility() &&
    found.scrollWidth <= found.clientWidth && found.innerText.trim();
})`;
    for (const width of [1360, 1000, 844, 390, 320]) {
      await page.resize(width, 640);
      assert.deepEqual(await page.settled(shown, [PROMISE, ""]), [PROMISE, ""], String(width));
      const off = `(({ left, right }) => Math.abs(left + right - document.documentElement.clientWidth) < 4)(${key}.getBoundingClientRect())`;
      assert.equal(await page.settled(off, true), true, String(width));
      await page.click(PROMISE);
      const text = "Your PDFs are never sent to us or to anyone else.";
      assert.equal(await page.settled(`${PANEL}?.innerText.includes("${text}")`, true), true);
      await page.press("escape");
      assert.equal(await page.settled(`${PANEL} === null`, true), true);
      assert.equal(await page.settled("nameOf(document.activeElement)", PROMISE), PROMISE);
    }
    // By the keyboard alone, with a ring.
    await page.reload();
    await page.reach(PROMISE);
    const ring = `(({ outlineStyle, outlineWidth }) => outlineStyle !== "none" && parseFloat(outlineWidth) >= 2)(getComputedStyle(${key}))`;
    assert.equal(await page.settled(ring, true), true);
    await page.press("enter");
    assert.equal(await page.settled(`${PANEL} !== null`, true), true);
    await page.press("escape");
    await page.touchOnly();
    await page.click(PROMISE);
    assert.equal(await page.settled(`${PANEL}?.dataset.presentation`, "sheet"), "sheet");
  });
});

it("all files can be removed from where it says how they are kept", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const key = `[...(${PANEL}?.querySelectorAll("button") ?? [])].filter((found) => nameOf(found) === "Remove all files")`;
    await page.click("Your files stay on your device");
    await page.run(`await until("the panel", () => ${PANEL});`);
    assert.equal(await page.run(`return ${key}.length;`), 0);
    await page.press("escape");
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    await page.click("Your files stay on your device");
    await page.run(`(await until("the key", () => ${key}[0])).click();`);
    await page.click("Remove all");
    assert.deepEqual(...(await page.desk()));
    assert.equal(await page.settled(`${PANEL} === null`, true), true);
  });
});
