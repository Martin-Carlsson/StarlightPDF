// The documentation, prerendered and in headless Chrome.
import assert from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";
import { join, resolve, sep } from "node:path";
import { it } from "node:test";
import { browse, builtFile, OK, SITE } from "./browser.mts";

const DOCS = resolve(import.meta.dirname, "..", "src", "docs");
const APP = resolve(import.meta.dirname, "..", "src", "app.html");
const LIMIT = 60_000;
const INDEX = /\/index$/u;
const OPPOSITE = new Map([
  ["light", "dark"],
  ["dark", "light"],
]);

/** The path of each Markdown file in src/docs: `index.md` is /docs, `a/b.md` /docs/a/b. */
async function docPaths(): Promise<string[]> {
  const found = await readdir(DOCS, { recursive: true });
  return found
    .filter((name) => name.endsWith(".md"))
    .map((name) => `/docs/${name.slice(0, -".md".length).replaceAll(sep, "/")}`.replace(INDEX, ""))
    .sort();
}

const ORIGIN = "http://site";
const HREF = /\shref="(?<href>[^"]*)"/gu;
const ID = /\sid="(?<id>[^"]*)"/gu;
const STYLE_ATTRIBUTE = /<[a-z][^>]*\sstyle=/iu;
const TAB = /\srole="tab"/gu;
const PANEL = /\srole="tabpanel"/gu;
const UNSELECTED = /\srole="tab"[^>]*\saria-selected="false"/gu;
/** A hidden panel that find in page still reaches. */
const FINDABLE = /\srole="tabpanel"[^>]*\shidden="until-found"/gu;

function isDocs(url: URL): boolean {
  return url.origin === ORIGIN && (url.pathname === "/docs" || url.pathname.startsWith("/docs/"));
}

/** The links of the page at `path` to a documentation page or fragment that does not exist. */
function broken(path: string, html: string, pages: ReadonlyMap<string, string>): string[] {
  return [...html.matchAll(HREF)]
    .map(({ groups }) => {
      const { href = "" } = groups ?? {};
      return { href, target: new URL(href.replaceAll("&amp;", "&"), `${ORIGIN}${path}`) };
    })
    .filter(({ target }) => isDocs(target))
    .filter(({ target }) => {
      const page = pages.get(target.pathname);
      const ids = [...(page ?? "").matchAll(ID)].map(({ groups }) => groups ?? {}).map(({ id }) => id);
      return page === undefined || (target.hash !== "" && !ids.includes(decodeURIComponent(target.hash.slice(1))));
    })
    .map(({ href }) => `${path}: ${href}`);
}

// Every panel of a tab group is in the page, for readers without JavaScript and for find in page.
it("every documentation page is prerendered with every tab panel and no inline style, and its links resolve", {
  timeout: LIMIT,
}, async () => {
  const paths = await docPaths();
  assert.ok(paths.includes("/docs"), "src/docs has no index.md");
  const pages = new Map(
    await Promise.all(paths.map(async (path) => [path, await readFile(join(SITE, builtFile(path)), "utf8")] as const)),
  );
  for (const [path, html] of pages) {
    assert.ok(!STYLE_ATTRIBUTE.test(html), `${path} has a style attribute`);
    assert.equal(html.match(PANEL)?.length ?? 0, html.match(TAB)?.length ?? 0, `${path}: tabs and panels`);
    assert.equal(
      html.match(FINDABLE)?.length ?? 0,
      html.match(UNSELECTED)?.length ?? 0,
      `${path}: hidden panels stay findable`,
    );
  }
  assert.deepEqual(
    [...pages].flatMap(([path, html]) => broken(path, html, pages)),
    [],
  );
});

it("the documentation's search finds a page and opens it, breaking no CSP rule", { timeout: LIMIT }, async () => {
  const { report } = await browse(`const frame = await open("/docs");
const win = frame.contentWindow;
await until("SvelteKit to start", () => Object.keys(win.history.state ?? {}).some((key) => key.startsWith("sveltekit:")));
const doc = frame.contentDocument;
doc.querySelector('button[aria-keyshortcuts]').click();
const input = await until("the search field", () => doc.querySelector('[data-slot="command-input"]'));
input.value = "quick start";
input.dispatchEvent(new win.Event("input", { bubbles: true }));
await until("a result named Quick start", () =>
  [...doc.querySelectorAll('[data-slot="command-item"]')].some((option) => option.textContent.trim() === "Quick start"),
);
input.dispatchEvent(new win.KeyboardEvent("keydown", { bubbles: true, key: "Enter" }));
await until("the Quick start page", () => win.location.pathname === "/docs/quick-start");
return { ...(await inspect(frame)), open: doc.querySelector('[data-slot="dialog-content"]') !== null };`);
  assert.deepEqual(report, { ok: true, text: { icon: OK, open: false, titled: true, violations: [] } });
});

// `pressed` dispatches a keydown and returns whether a handler claimed it (called preventDefault).
it("/ and Cmd or Ctrl+K open the search, but not while typing in a field or with the menu open", {
  timeout: LIMIT,
}, async () => {
  const { report } = await browse(`const frame = await open("/docs");
frame.style.width = "600px";
const win = frame.contentWindow;
await until("SvelteKit to start", () => Object.keys(win.history.state ?? {}).some((key) => key.startsWith("sveltekit:")));
const doc = frame.contentDocument;
const trigger = await until("the search trigger's hint", () =>
  doc.querySelector('[data-slot="dialog-shortcut"]')?.textContent ? doc.querySelector(".search-trigger") : null,
);
const apple = trigger.getAttribute("aria-keyshortcuts").startsWith("Meta");
const pressed = (target, init) =>
  !target.dispatchEvent(new win.KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init }));
const slash = { code: "Slash", key: "/" };
const shown = () => doc.querySelector('[data-slot="dialog-content"]') !== null;
const opens = async (init) => {
  const claimed = pressed(doc.body, init);
  await until("the search to open", shown);
  pressed(doc.activeElement, { key: "Escape" });
  await until("the search to close", () => !shown());
  return claimed;
};
const result = {
  hint: trigger.querySelector('[data-slot="dialog-shortcut"]').textContent.replace(/[\\u2066\\u2069]/gu, ""),
  mod: await opens({ code: "KeyK", ctrlKey: !apple, key: "k", metaKey: apple }),
  slash: await opens(slash),
};
const field = doc.createElement("input");
doc.body.append(field);
field.focus();
result.field = pressed(field, slash);
field.remove();
doc.querySelector('[data-slot="drawer-trigger"]').click();
await until("the menu to open", () => doc.querySelector('[data-slot="drawer-content"]'));
result.menu = pressed(doc.activeElement, slash);
await new Promise((done) => setTimeout(done, 200));
return { ...result, apple, open: shown() };`);
  const { text } = report as { text?: { apple?: boolean } };
  assert.equal(typeof text?.apple, "boolean", `no platform in ${JSON.stringify(report)}`);
  assert.deepEqual(report, {
    ok: true,
    text: {
      apple: text?.apple,
      field: false,
      hint: text?.apple ? "⌘K" : "Ctrl+K",
      menu: false,
      mod: true,
      open: false,
      slash: true,
    },
  });
});

const TAB_GROUP = /data-slot="tabs"/u;
const TAB_GROUPS = /data-slot="tabs"/gu;

it("a language chosen in one tab group is chosen in every group, and still after a reload, which names it in no URL until a tab is pressed", {
  timeout: LIMIT,
}, async () => {
  const paths = await docPaths();
  const htmls = await Promise.all(paths.map((each) => readFile(join(SITE, builtFile(each)), "utf8")));
  const path = paths.find((_, index) => TAB_GROUP.test(htmls[index] ?? ""));
  assert.ok(path !== undefined, "no documentation page has a tab group");
  const { report } = await browse(`const chosen = (doc, label) =>
  [...doc.querySelectorAll('[role="tablist"]')]
    .filter((list) => [...list.querySelectorAll('[role="tab"]')].some((tab) => tab.textContent.trim() === label))
    .map((list) => list.querySelector('[aria-selected="true"]').textContent.trim());
const first = await open(${JSON.stringify(path)});
const win = first.contentWindow;
await until("SvelteKit to start", () => Object.keys(win.history.state ?? {}).some((key) => key.startsWith("sveltekit:")));
const tabs = [...first.contentDocument.querySelector('[role="tablist"]').querySelectorAll('[role="tab"]')];
const last = tabs.at(-1);
const label = last.textContent.trim();
last.focus();
last.click();
await until("every group with " + label + " to show it", () => {
  const shown = chosen(first.contentDocument, label);
  return shown.length > 0 && shown.every((one) => one === label);
});
const again = await open(${JSON.stringify(path)});
await until("SvelteKit to start again", () =>
  Object.keys(again.contentWindow.history.state ?? {}).some((key) => key.startsWith("sveltekit:")),
);
await until("the reloaded page to show " + label, () => {
  const shown = chosen(again.contentDocument, label);
  return shown.length > 0 && shown.every((one) => one === label);
});
const restored = again.contentWindow.location.search;
again.contentDocument.querySelector('[role="tab"][aria-selected="true"]').click();
await until("the pressed tab to name its language", () => again.contentWindow.location.search !== "");
return { first: label === tabs[0].textContent.trim(), restored };`);
  assert.deepEqual(report, { ok: true, text: { first: false, restored: "" } });
});

// HTML, 6.6.2: find in page fires beforematch on a hidden="until-found" element before it reveals it.
it("find in page reveals a panel in its group only, and stores no language until a tab is clicked", {
  timeout: LIMIT,
}, async () => {
  const paths = await docPaths();
  const htmls = await Promise.all(paths.map((each) => readFile(join(SITE, builtFile(each)), "utf8")));
  const path = paths.find((_, index) => (htmls[index]?.match(TAB_GROUPS)?.length ?? 0) > 1);
  assert.ok(path !== undefined, "no documentation page has two tab groups");
  const { report } = await browse(`const frame = await open(${JSON.stringify(path)});
const win = frame.contentWindow;
await until("SvelteKit to start", () => Object.keys(win.history.state ?? {}).some((key) => key.startsWith("sveltekit:")));
const doc = frame.contentDocument;
const selected = (group) => group.querySelector('[role="tab"][aria-selected="true"]').textContent.trim();
const labels = (group) => [...group.querySelectorAll('[role="tab"]')].map((tab) => tab.textContent.trim());
const [group, ...rest] = doc.querySelectorAll('[data-slot="tabs"]');
const panel = group.querySelector('[role="tabpanel"][hidden="until-found"]');
const label = doc.getElementById(panel.getAttribute("aria-labelledby")).textContent.trim();
const others = rest.filter((other) => labels(other).includes(label));
const before = others.map(selected);
panel.dispatchEvent(new win.Event("beforematch", { bubbles: true }));
await until("the found panel to show", () => selected(group) === label);
const after = others.map(selected);
const stored = () => win.localStorage.getItem("starlightpdf:language");
const found = stored();
const search = win.location.search;
const tab = [...group.querySelectorAll('[role="tab"]')].find((each) => each.textContent.trim() !== label);
tab.click();
await until("the clicked tab to show", () => selected(group) === tab.textContent.trim());
return { others: others.length, kept: after.every((one, index) => one === before[index]), found, search, clicked: stored() !== null };`);
  const { text } = report as { text?: { others?: number } };
  assert.ok((text?.others ?? 0) > 0, `no other group shares the found language: ${JSON.stringify(report)}`);
  assert.deepEqual(report, {
    ok: true,
    text: { clicked: true, found: null, kept: true, others: text?.others, search: "" },
  });
});

it("?lang= chooses its language in every group over the stored one, and the next page's URL keeps it", {
  timeout: LIMIT,
}, async () => {
  const paths = await docPaths();
  const htmls = await Promise.all(paths.map((each) => readFile(join(SITE, builtFile(each)), "utf8")));
  const path = paths.find((_, index) => (htmls[index]?.match(TAB_GROUPS)?.length ?? 0) > 1);
  assert.ok(path !== undefined, "no documentation page has two tab groups");
  const { report } = await browse(`localStorage.setItem("starlightpdf:language", "rust");
const frame = await open(${JSON.stringify(`${path}?lang=python`)});
const win = frame.contentWindow;
const doc = frame.contentDocument;
const selected = () =>
  [...doc.querySelectorAll('[role="tablist"]')]
    .filter((list) => [...list.querySelectorAll('[role="tab"]')].some((tab) => tab.textContent.trim() === "Python"))
    .map((list) => list.querySelector('[aria-selected="true"]').textContent.trim());
await until("every group with Python to show it", () => selected().length > 0 && selected().every((one) => one === "Python"));
const shown = selected();
const stored = win.localStorage.getItem("starlightpdf:language");
const link = doc.querySelector('.sidebar .nav-link:not([aria-current])');
link.click();
await until("the next page", () => win.location.pathname === link.pathname);
await until("its URL to name the language", () => win.location.search !== "");
return { groups: shown.length > 1, search: win.location.search, shown: [...new Set(shown)], stored };`);
  assert.deepEqual(report, {
    ok: true,
    text: { groups: true, search: "?lang=python", shown: ["Python"], stored: "python" },
  });
});

it("hovering a sidebar link loads its page's data, which the click then shows without a reload or a CSP breach", {
  timeout: LIMIT,
}, async () => {
  const { report } = await browse(`const frame = await open("/docs?lang=python");
const win = frame.contentWindow;
await until("SvelteKit to start", () => Object.keys(win.history.state ?? {}).some((key) => key.startsWith("sveltekit:")));
const doc = frame.contentDocument;
const link = await until("a sidebar link naming the language", () =>
  doc.querySelector('.sidebar .nav-link:not([aria-current])[href*="?lang="]'),
);
const { pathname, search } = link;
const fetched = () =>
  win.performance
    .getEntriesByType("resource")
    .filter(({ name }) => new URL(name).pathname === pathname + "/__data.json").length;
link.dispatchEvent(new win.MouseEvent("mouseover", { bubbles: true }));
await until("the hovered page's data", () => fetched() > 0);
link.click();
await until("the hovered page", () => win.location.pathname === pathname);
return { ...(await inspect(frame)), fetched: fetched(), kept: frame.contentDocument === doc, search: win.location.search, linked: search };`);
  assert.deepEqual(report, {
    ok: true,
    text: {
      fetched: 1,
      icon: OK,
      kept: true,
      linked: "?lang=python",
      search: "?lang=python",
      titled: true,
      violations: [],
    },
  });
});

const JAVASCRIPT = "?lang=javascript";

it("a chosen tab names its language in the URL, keeping the fragment, focus and history, through Back and Forward", {
  timeout: LIMIT,
}, async () => {
  const { report } = await browse(`const frame = await open("/docs/quick-start");
const win = frame.contentWindow;
await until("SvelteKit to start", () => Object.keys(win.history.state ?? {}).some((key) => key.startsWith("sveltekit:")));
const doc = frame.contentDocument;
const anchor = doc.querySelector("#content a.anchor");
anchor.click();
await until("the fragment", () => win.location.hash === anchor.hash);
const entries = win.history.length;
const tab = [...doc.querySelectorAll('[role="tab"]')].find((each) => each.textContent.trim() === "JavaScript");
tab.focus();
tab.click();
await until("the URL to name the language", () => win.location.search !== "");
const chosen = {
  entries: win.history.length - entries,
  focused: doc.activeElement === tab,
  kept: win.location.hash === anchor.hash,
  search: win.location.search,
};
const at = win.location.href;
const next = doc.querySelector('a[rel="next"]');
// The pager's link is kept and points on once the next page shows.
const { pathname, search: linked } = next;
next.click();
await until("the next page", () => win.location.pathname === pathname);
const there = win.location.href;
win.history.back();
await until("Back", () => win.location.href === at);
win.history.forward();
await until("Forward", () => win.location.href === there);
await new Promise((done) => setTimeout(done, 300));
return { ...chosen, linked, settled: win.location.href === there && win.history.length - entries === 1 };`);
  assert.deepEqual(report, {
    ok: true,
    text: {
      entries: 0,
      focused: true,
      kept: true,
      linked: JAVASCRIPT,
      search: JAVASCRIPT,
      settled: true,
    },
  });
});

it("a copy button tells screen readers the code was copied", { timeout: LIMIT }, async () => {
  const { report } = await browse(`const frame = await open("/docs/quick-start");
const win = frame.contentWindow;
await until("SvelteKit to start", () => Object.keys(win.history.state ?? {}).some((key) => key.startsWith("sveltekit:")));
Object.defineProperty(win.navigator.clipboard, "writeText", { value: async () => undefined });
win.document.querySelector("button[data-copy]").click();
await until("the announcement", () =>
  [...win.document.querySelectorAll('[aria-live="polite"]')].some((region) => region.textContent.trim() !== ""),
);
return true;`);
  assert.deepEqual(report, { ok: true, text: true });
});

// A subsection close below a heading sits in the top third of the viewport once the heading is jumped to.
it("the table of contents marks the heading jumped to until the reader scrolls", { timeout: LIMIT }, async () => {
  const { report } = await browse(`const frames = (win) =>
  new Promise((done) => win.requestAnimationFrame(() => win.requestAnimationFrame(done)));
const marked = (doc) => doc.querySelector('.toc-link[aria-current="location"]')?.hash;
const frame = await open("/docs/features/sources");
const win = frame.contentWindow;
await until("SvelteKit to start", () => Object.keys(win.history.state ?? {}).some((key) => key.startsWith("sveltekit:")));
const doc = frame.contentDocument;
const links = [...doc.querySelectorAll(".toc-link")];
const missed = [];
for (const link of links) {
  link.click();
  await frames(win);
  if (marked(doc) !== link.hash) {
    missed.push(link.hash);
  }
}
win.scrollTo(0, 0);
await until("the first heading to be marked after scrolling", () => marked(doc) === links[0].hash);
const line = win.innerHeight / 3 - Number.parseFloat(win.getComputedStyle(doc.documentElement).scrollPaddingTop);
const headings = links.map((link) => doc.getElementById(link.hash.slice(1)));
const close = headings.find((heading, index) =>
  headings[index + 1] && headings[index + 1].getBoundingClientRect().top - heading.getBoundingClientRect().top < line,
);
if (close === undefined) {
  throw new Error("/docs/features/sources has no heading with the next one in the top third below it");
}
const loaded = await open("/docs/features/sources#" + close.id);
await until("SvelteKit to start again", () =>
  Object.keys(loaded.contentWindow.history.state ?? {}).some((key) => key.startsWith("sveltekit:")),
);
await frames(loaded.contentWindow);
return { loaded: marked(loaded.contentDocument) === "#" + close.id, missed };`);
  assert.deepEqual(report, { ok: true, text: { loaded: true, missed: [] } });
});

// A probe's `Canvas` system colour and the page's background are dark exactly when the used scheme is dark.
it("a chosen theme is the colour scheme of every page, the opposite of the system's, and still after a reload", {
  timeout: LIMIT,
}, async () => {
  const { report } = await browse(`const dark = (win, color) => {
  const context = win.document.createElement("canvas").getContext("2d");
  context.fillStyle = color;
  context.fillRect(0, 0, 1, 1);
  const [r, g, b] = context.getImageData(0, 0, 1, 1).data;
  return r + g + b < 384;
};
const shown = (frame) => {
  const win = frame.contentWindow;
  const probe = win.document.createElement("div");
  probe.style.color = "Canvas";
  win.document.body.append(probe);
  const used = dark(win, win.getComputedStyle(probe).color);
  probe.remove();
  const page = dark(win, win.getComputedStyle(win.document.body).backgroundColor);
  return { page: page ? "dark" : "light", used: used ? "dark" : "light" };
};
const first = await open("/docs");
const win = first.contentWindow;
await until("SvelteKit to start", () => Object.keys(win.history.state ?? {}).some((key) => key.startsWith("sveltekit:")));
const system = win.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
const before = shown(first);
first.contentDocument.querySelector('button[aria-label="Toggle theme"]').click();
const chosen = shown(first);
const again = await open("/docs");
const reloaded = shown(again);
// The tool has no toggle: only the inline script of app.html applies the choice there.
const home = await open("/");
const { used: tool } = shown(home);
const violations = [];
for (const frame of [first, again, home]) {
  violations.push(...(await inspect(frame)).violations);
}
return { before, chosen, reloaded, system, tool, violations };`);
  const { text } = report as { text?: { system?: string } };
  const system = text?.system;
  assert.ok(system === "light" || system === "dark", `no system scheme in ${JSON.stringify(report)}`);
  const other = OPPOSITE.get(system);
  assert.deepEqual(report, {
    ok: true,
    text: {
      before: { page: system, used: system },
      chosen: { page: other, used: other },
      reloaded: { page: other, used: other },
      system,
      tool: other,
      violations: [],
    },
  });
});

const INLINE_SCRIPT = /<script(?<attributes>[^>]*)>(?<body>[^<]*)<\/script>/gu;
const CSP = /<meta http-equiv="content-security-policy" content="(?<policy>[^"]*)"/u;
const SCHEME_KEY = "starlightpdf:color-scheme";

/** The CSP source that allows an inline script of `body`. */
async function hashSource(body: string): Promise<string> {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(body)));
  return `'sha256-${btoa(String.fromCharCode(...digest))}'`;
}

function inlineScripts(html: string): string[] {
  return [...html.matchAll(INLINE_SCRIPT)]
    .map(({ groups }) => groups ?? {})
    .filter(({ attributes = "" }) => !attributes.includes("src="))
    .map(({ body = "" }) => body);
}

// CSP Level 3, 8.4: an inline script runs when the policy lists the sha256 of its text, base64-encoded.
it("each prerendered page's CSP lists the hash of each of its inline scripts, app.html's unchanged among them", {
  timeout: LIMIT,
}, async () => {
  const [source = ""] = inlineScripts(await readFile(APP, "utf8"));
  assert.ok(source.includes(SCHEME_KEY), "app.html has no inline colour scheme script");
  const files = ["index.html", "docs.html", "docs/concepts/errors.html", "404.html"];
  const found = await Promise.all(
    files.map(async (file) => {
      const html = await readFile(join(SITE, file), "utf8");
      const { policy = "" } = CSP.exec(html)?.groups ?? {};
      const scripts = inlineScripts(html);
      const sources = await Promise.all(scripts.map(hashSource));
      // Byte for byte as in app.html, and SvelteKit's own inline scripts beside it.
      return {
        file,
        others: scripts.some((body) => body !== source),
        own: scripts.includes(source),
        unlisted: scripts.filter((_, index) => !policy.includes(sources[index] ?? "")),
      };
    }),
  );
  assert.deepEqual(
    found,
    files.map((file) => ({ file, others: true, own: true, unlisted: [] })),
  );
});

const LLMS_LINK = /^- \[[^\]]+\]\((?<url>[^)\s]+)\)/gmu;
const LLMS_TITLE = /^# \S/u;
const LLMS_SUMMARY = /^> \S/u;
/** An opening fence's words after its language that only ci/docs.py reads. */
const FENCE_MARKERS = /^(?<open>```[a-z]+)(?: (?:alone|no_run))+$/gmu;

// llmstxt.org, "Format": an H1, a blockquote, then lists of links; "Proposal": a page's Markdown is at its URL plus
// .md, and a directory's at index.md.
it("/docs/llms.txt links each page's Markdown once, and /docs/llms-full.txt holds them all in its order", {
  timeout: LIMIT,
}, async () => {
  const text = await readFile(join(SITE, "docs", "llms.txt"), "utf8");
  const [title = "", , summary = ""] = text.split("\n");
  assert.ok(LLMS_TITLE.test(title), `llms.txt starts with ${title}, not its H1`);
  assert.ok(LLMS_SUMMARY.test(summary), `llms.txt has ${summary}, not its blockquote, after its H1`);
  const urls = [...text.matchAll(LLMS_LINK)].map(({ groups }) => groups ?? {}).map(({ url = "" }) => url);
  const files = (await readdir(DOCS, { recursive: true })).filter((name) => name.endsWith(".md"));
  assert.equal(new Set(urls).size, urls.length, `a page linked twice in ${JSON.stringify(urls)}`);
  assert.deepEqual(new Set(urls), new Set(files.map((name) => `/docs/${name.replaceAll(sep, "/")}`)));
  const markdown = await Promise.all(urls.map((url) => readFile(join(SITE, url), "utf8")));
  const sources = await Promise.all(urls.map((url) => readFile(join(DOCS, url.slice("/docs/".length)), "utf8")));
  assert.deepEqual(
    markdown,
    sources.map((source) => source.replaceAll(FENCE_MARKERS, "$<open>")),
  );
  assert.equal(await readFile(join(SITE, "docs", "llms-full.txt"), "utf8"), markdown.join("\n"));
  assert.deepEqual(
    (await readdir(SITE)).filter((name) => name.startsWith("llms")),
    [],
  );
});
