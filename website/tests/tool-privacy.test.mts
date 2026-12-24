// What the page says of the user's files (desk/Privacy.svelte), and that it keeps to it.
import assert from "node:assert/strict";
import { access } from "node:fs/promises";
import { join } from "node:path";
import { it } from "node:test";
import { builtFile, SITE } from "./browser.mts";
import { type Asked, corpus, LIMIT, onTool, pageOf, type ToolPage } from "./tool.mts";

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
const PANEL = 'document.querySelector("[role=dialog]")';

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

/** Those of `asked` that could take anything out of the browser: all but a plain GET of a file of the site at `origin`. */
async function leaks(asked: readonly Asked[], origin: string): Promise<Asked[]> {
  const found: Asked[] = [];
  for (const one of asked) {
    const { hash, origin: to, pathname, protocol, search } = new URL(one.url);
    const plain = one.method === "GET" && !one.body && to === origin && hash === "" && search === "";
    if (!(LOCAL.has(protocol) || (plain && (await isOfSite(pathname))))) {
      found.push(one);
    }
  }
  return found;
}

/** What the page asks for with `CONTROL`, as `leaks` finds it. */
const CONTROLS = [
  "GET /favicon.ico?a",
  "Network.webSocketCreated /",
  "POST /favicon.ico",
  "POST /favicon.ico",
  "shared_worker /favicon.ico",
];
/** Page script: asks in each way that could send something, and waits for no answer, as one may never come. */
const CONTROL = `fetch("/favicon.ico", { method: "POST", body: "a" }).catch(() => undefined);
fetch("/favicon.ico?a").catch(() => undefined);
navigator.sendBeacon("/favicon.ico", "a");
globalThis.controls = [new WebSocket("ws://" + location.host), new SharedWorker("/favicon.ico")];`;
/** In milliseconds: how long what was asked may take to be told of, and how often to look. */
const [HEARD, LOOK] = [10_000, 50];

/** The leaks of `asked`, in a fixed order, once there are `count` or time runs out. */
async function heard(asked: readonly Asked[], origin: string, count: number): Promise<string[]> {
  const end = performance.now() + HEARD;
  while (true) {
    const found = (await leaks(asked, origin)).map(({ method, url }) => `${method} ${url.slice(url.lastIndexOf("/"))}`);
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
      assert.deepEqual(await leaks(asked, origin), []);
      assert.equal(await page.run("return (await navigator.serviceWorker.getRegistrations()).length;"), 0);
      // What would send something is heard too.
      asked.length = 0;
      await page.run(CONTROL);
      assert.deepEqual(await heard(asked, origin, CONTROLS.length), CONTROLS);
    },
    { asked },
  );
});

it("the browser lets the library's worker reach the site only", { timeout: LIMIT }, async () => {
  await onTool(
    async (page) => {
      await page.choose(TARGET);
      await page.click("Compress");
      await page.click("Compress now");
      await page.run('await until("the end", () => document.querySelector(".tray-size")?.textContent.includes("→"));');
      const blocked = await page.runInWorker(`const said = new Promise((done) => {
  addEventListener("securitypolicyviolation", ({ effectiveDirective }) => done(effectiveDirective));
});
// Not waited for: let through, it may never end.
fetch("https://example.invalid/").catch(() => undefined);
return await Promise.race([said, new Promise((done) => setTimeout(done, ${HEARD}, "nothing"))]);`);
      assert.equal(blocked, "connect-src");
    },
    { asked: [] },
  );
});

it("the top row says at any width that files stay on the device, with more to read and the switch", {
  timeout: LIMIT,
}, async () => {
  await onTool(async (page) => {
    const shown = `[
  ["statement", document.querySelector("header .promise")],
  ["button", [...document.querySelectorAll("header button")].find((key) => nameOf(key) === "Read more")],
  ["switch", document.querySelector("header [role=switch]")],
  ["label", document.querySelector("header label")],
].filter(([, found]) => {
  const { bottom, left, right, top } = found?.getBoundingClientRect() ?? { right: Infinity };
  return left >= 0 && right <= innerWidth && top >= 0 && bottom <= innerHeight && found.checkVisibility();
}).map(([name, found]) => name === "statement" || name === "label" ? found.innerText.trim() : name)`;
    const all = ["Your files stay on your device", "button", "switch", "Remember my files in this browser"];
    for (const width of [1360, 1000, 390, 320]) {
      await page.resize(width, 640);
      assert.deepEqual(await page.settled(shown, all), all, String(width));
      await page.click("Read more");
      const text = "Your PDFs are never sent to us or to anyone else.";
      assert.equal(await page.settled(`${PANEL}?.innerText.includes("${text}")`, true), true);
      await page.press("escape");
      assert.equal(await page.settled(`${PANEL} === null`, true), true);
      assert.equal(await page.settled("nameOf(document.activeElement)", "Read more"), "Read more");
    }
    await page.touchOnly();
    await page.click("Read more");
    assert.equal(await page.settled(`${PANEL}?.dataset.presentation`, "sheet"), "sheet");
  });
});

it("all files can be removed from where it says how they are kept", { timeout: LIMIT }, async () => {
  await onTool(async (page) => {
    const key = `[...(${PANEL}?.querySelectorAll("button") ?? [])].filter((found) => nameOf(found) === "Remove all files")`;
    await page.click("Read more");
    await page.run(`await until("the panel", () => ${PANEL});`);
    assert.equal(await page.run(`return ${key}.length;`), 0);
    await page.press("escape");
    await page.choose(TARGET);
    assert.deepEqual(...(await page.desk(TWO)));
    await page.click("Read more");
    await page.run(`(await until("the key", () => ${key}[0])).click();`);
    await page.click("Remove all");
    assert.deepEqual(...(await page.desk()));
    assert.equal(await page.settled(`${PANEL} === null`, true), true);
  });
});
