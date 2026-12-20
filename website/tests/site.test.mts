// Serves website/build to headless Chrome as Cloudflare does (wrangler.jsonc): the headers of build/_headers, no COOP
// or COEP, and 404.html for an unknown path.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { access, mkdtemp, readFile, rm } from "node:fs/promises";
import { createServer, type IncomingMessage } from "node:http";
import { tmpdir } from "node:os";
import { extname, join, resolve, sep } from "node:path";
import { it } from "node:test";
import { chrome, SWITCHES } from "../../bindings/javascript/tests/chrome.mts";
import { absent, bannered, components, noticesAt, npmPackages, servedCrates } from "./notices.mts";

const SITE = resolve(import.meta.dirname, "..", "build");
const CARGO = resolve(import.meta.dirname, "..", "..", "Cargo.toml");
const LICENSE = resolve(import.meta.dirname, "..", "..", "LICENSE");
const STD = /^Rust standard library /mu;
const LIMIT = 60_000;
const REPORT_LIMIT = 30_000;
const STDERR_LIMIT = 4096;
const OK = 200;
const NO_CONTENT = 204;
const NOT_FOUND = 404;
const HTML = "text/html; charset=utf-8";
const HEADER = /^\s+(?<name>[^:]+):\s*(?<value>.*)$/u;
const VERSION = /^\[workspace\.package\]\n(?:[^[\n][^\n]*\n)*?version\s*=\s*"(?<version>[^"]+)"/mu;

const TYPES = new Map([
  [".html", HTML],
  [".js", "text/javascript"],
  [".css", "text/css"],
  [".wasm", "application/wasm"],
  [".json", "application/json"],
  [".ico", "image/x-icon"],
]);

const ROUTES = new Map([
  ["/", "index.html"],
  ["/docs", "docs.html"],
]);

interface Served {
  readonly path: string;
  readonly status: number;
}

interface Reply {
  readonly body: Uint8Array | string;
  readonly status: number;
  readonly type: string;
}

const MISSING: Reply = { body: "", status: NOT_FOUND, type: "text/plain" };

/** A path pattern of build/_headers, a trailing `*` matching any rest, and its headers. */
type Rule = readonly [pattern: string, headers: [string, string][]];

async function headerRules(): Promise<Rule[]> {
  const rules: Rule[] = [];
  const lines = (await readFile(join(SITE, "_headers"), "utf8")).split("\n");
  for (const line of lines) {
    const { name, value } = HEADER.exec(line)?.groups ?? {};
    if (name !== undefined && value !== undefined) {
      rules.at(-1)?.[1].push([name.toLowerCase(), value]);
    } else if (line.trim() !== "") {
      rules.push([line.trim(), []]);
    }
  }
  return rules;
}

function headersFor(path: string, rules: Rule[]): Record<string, string> {
  const matching = rules.filter(
    ([pattern]) => path === pattern || (pattern.endsWith("*") && path.startsWith(pattern.slice(0, -1))),
  );
  return Object.fromEntries(matching.flatMap(([, headers]) => headers));
}

/** Page-side helpers; `run` is the scenario, which throws to fail. */
function harness(run: string): string {
  return `<!doctype html>
<meta charset="utf-8">
<title>site</title>
<script type="module">
const until = async (what, check) => {
  for (let i = 0; i < 200; i += 1) {
    const found = check();
    if (found) {
      return found;
    }
    await new Promise((done) => setTimeout(done, 50));
  }
  throw new Error("timed out waiting for " + what);
};
const open = (path) =>
  new Promise((done) => {
    const frame = document.createElement("iframe");
    frame.style.cssText = "width:1024px;height:768px";
    frame.addEventListener("load", () => done(frame), { once: true });
    frame.src = path;
    document.body.append(frame);
  });
// Whether the page has a title, its icon's status and the CSP violations it reported. A blocked eval proves a CSP
// is in force, and its report, delivered after those buffered before it, that all have arrived.
const inspect = async (frame) => {
  const win = frame.contentWindow;
  const reports = [];
  const observer = new win.ReportingObserver((found) => reports.push(...found), {
    buffered: true,
    types: ["csp-violation"],
  });
  observer.observe();
  let evaluated = true;
  try {
    win.eval("0");
  } catch {
    evaluated = false;
  }
  if (evaluated) {
    throw new Error(win.location.pathname + " allows eval: no CSP in force");
  }
  await until("the report of the blocked eval", () => reports.some(({ body }) => body.blockedURL === "eval"));
  observer.disconnect();
  const icon = win.document.querySelector('link[rel="icon"]');
  return {
    icon: icon && (await fetch(icon.href)).status,
    titled: win.document.title.trim() !== "",
    violations: reports
      .filter(({ body }) => body.blockedURL !== "eval")
      .map(({ body }) => body.effectiveDirective + " " + body.blockedURL),
  };
};
const run = async () => {
${run}
};
let report;
try {
  report = { ok: true, text: await run() };
} catch (error) {
  report = { error: String(error) };
}
await fetch("/result", { method: "POST", body: JSON.stringify(report) });
</script>
`;
}

async function workspaceVersion(): Promise<string> {
  const { version } = VERSION.exec(await readFile(CARGO, "utf8"))?.groups ?? { version: undefined };
  if (version === undefined) {
    throw new Error(`${CARGO}: no [workspace.package] version`);
  }
  return version;
}

async function file(path: string): Promise<Reply> {
  const found = resolve(SITE, ROUTES.get(path) ?? path.slice(1));
  if (!found.startsWith(SITE + sep)) {
    return MISSING;
  }
  try {
    return { body: await readFile(found), status: OK, type: TYPES.get(extname(found)) ?? "application/octet-stream" };
  } catch {
    return { body: await readFile(join(SITE, "404.html")), status: NOT_FOUND, type: HTML };
  }
}

function pathOf(request: IncomingMessage): string {
  return decodeURIComponent(new URL(request.url ?? "/", "http://localhost").pathname);
}

async function answer(request: IncomingMessage, run: string, report: (body: unknown) => void): Promise<Reply> {
  const path = pathOf(request);
  if (request.method === "POST" && path === "/result") {
    const decoder = new TextDecoder();
    const parts = await Array.fromAsync(request, (chunk) => decoder.decode(chunk, { stream: true }));
    report(JSON.parse(parts.join("") + decoder.decode()));
    return { ...MISSING, status: NO_CONTENT };
  }
  if (request.method !== "GET") {
    return MISSING;
  }
  if (path === "/harness.html") {
    return { body: harness(run), status: OK, type: HTML };
  }
  return file(path);
}

/** Serves the build and a harness page running `run`; records every request. */
async function serve(run: string) {
  const served: Served[] = [];
  const reported = Promise.withResolvers<unknown>();
  const rules = await headerRules();
  const server = createServer((request, response) => {
    answer(request, run, reported.resolve).then(({ body, status, type }) => {
      const path = pathOf(request);
      served.push({ path, status });
      response
        .writeHead(status, { "cache-control": "no-store", "content-type": type, ...headersFor(path, rules) })
        .end(body);
    }, reported.reject);
  });
  await new Promise<void>((done) => {
    server.listen(0, "127.0.0.1", done);
  });
  const address = server.address();
  if (typeof address !== "object" || address === null) {
    throw new Error("the server has no port");
  }
  return {
    origin: `http://127.0.0.1:${address.port}`,
    reported: reported.promise,
    served,
    async close() {
      server.closeAllConnections();
      await new Promise<void>((done) => {
        server.close(done);
      });
    },
  };
}

/** Runs `run` (page script, inside an async function) in headless Chrome; the page's report and the requests served. */
async function browse(run: string, before?: (origin: string) => Promise<void>) {
  await access(join(SITE, "index.html")).catch(() => {
    throw new Error(`${SITE} has no index.html: build the site first`);
  });
  const site = await serve(run);
  const profile = await mkdtemp(join(tmpdir(), "starlightpdf-site-"));
  const browser = spawn(chrome(), [...SWITCHES, `--user-data-dir=${profile}`, `${site.origin}/harness.html`], {
    stdio: ["ignore", "ignore", "pipe"],
  });
  const decoder = new TextDecoder();
  let stderr = "";
  browser.stderr?.on("data", (chunk) => {
    stderr = `${stderr}${decoder.decode(chunk, { stream: true })}`.slice(-STDERR_LIMIT);
  });
  const exited = new Promise<never>((_, fail) => {
    browser.once("close", () => {
      fail(new Error(`Chrome exited before the page reported; the end of its stderr:\n${stderr}`));
    });
    browser.once("error", fail);
  });
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, fail) => {
    timer = setTimeout(() => {
      fail(new Error(`no report in ${REPORT_LIMIT} ms; the end of Chrome's stderr:\n${stderr}`));
    }, REPORT_LIMIT);
  });
  try {
    await before?.(site.origin);
    return { report: await Promise.race([site.reported, exited, late]), served: site.served };
  } finally {
    clearTimeout(timer);
    exited.catch(() => undefined);
    browser.kill();
    await site.close();
    await rm(profile, { force: true, maxRetries: 10, recursive: true });
  }
}

it("the tool page shows the version reported by the WebAssembly module", { timeout: LIMIT }, async () => {
  const version = await workspaceVersion();
  const { report, served } = await browse(
    `const frame = await open("/");
const text = await until("a version number in the page text", () => {
  const found = frame.contentDocument?.body?.innerText ?? "";
  return /\\d+\\.\\d+\\.\\d+/u.test(found) && found;
});
return { ...(await inspect(frame)), text };`,
    async (origin) => {
      const html = await (await fetch(`${origin}/`)).text();
      assert.ok(html.length > 0, "index.html is empty");
      assert.ok(!html.includes(version), `the prerendered index.html holds ${version}`);
    },
  );
  const { text: page, ...rest } = report as { text?: { text?: string } };
  const { text, ...inspected } = page ?? {};
  assert.deepEqual(rest, { ok: true });
  assert.deepEqual(inspected, { icon: OK, titled: true, violations: [] });
  assert.ok(text?.includes(version), `expected version ${version} in the page text; found ${JSON.stringify(text)}`);
  assert.ok(
    served.some(({ path, status }) => path.endsWith(".wasm") && status === OK),
    `no .wasm answered ${OK}; requested: ${served.map(({ path, status }) => `${status} ${path}`).join(", ")}`,
  );
});

// SvelteKit's client has started once it has stored its index in `history.state` (key `sveltekit:history`).
it("the links between the tool and the documentation load a full page", { timeout: LIMIT }, async () => {
  const { report } = await browse(`for (const [from, to] of [["/", "/docs"], ["/docs", "/"]]) {
  const frame = await open(from);
  const win = frame.contentWindow;
  await until("SvelteKit to start on " + from, () =>
    Object.keys(win.history.state ?? {}).some((key) => key.startsWith("sveltekit:")),
  );
  win.fullPageMarker = true;
  const links = [...win.document.links].filter((a) => a.origin === win.location.origin && a.pathname === to);
  if (links.length !== 1) {
    throw new Error(from + " has " + links.length + " links to " + to + ", expected 1");
  }
  links[0].click();
  await until("the location " + to + " after the click on " + from, () => win.location.pathname === to);
  if (win.fullPageMarker !== undefined) {
    throw new Error("the link from " + from + " to " + to + " navigated client-side, not as a full page load");
  }
}`);
  assert.deepEqual(report, { ok: true });
});

it("the documentation and an unknown path have a title and an icon, and break no CSP rule", {
  timeout: LIMIT,
}, async () => {
  const { report, served } = await browse(`const pages = {};
for (const path of ["/docs", "/missing"]) {
  const frame = await open(path);
  await until("a heading on " + path, () => frame.contentDocument.querySelector("h1"));
  pages[path] = await inspect(frame);
}
return pages;`);
  assert.deepEqual(report, {
    ok: true,
    text: {
      "/docs": { icon: OK, titled: true, violations: [] },
      "/missing": { icon: OK, titled: true, violations: [] },
    },
  });
  assert.ok(
    served.some(({ path, status }) => path === "/missing" && status === NOT_FOUND),
    `/missing did not answer ${NOT_FOUND}`,
  );
});

it("the site serves StarlightPDF's licence and the third-party notices", { timeout: LIMIT }, async () => {
  const site = await serve("");
  try {
    const notices = await fetch(`${site.origin}/THIRD-PARTY-NOTICES.txt`);
    assert.equal(notices.status, OK, "/THIRD-PARTY-NOTICES.txt");
    const license = await fetch(`${site.origin}/LICENSE`);
    assert.equal(license.status, OK, "/LICENSE");
    assert.equal(await license.text(), await readFile(LICENSE, "utf8"));
  } finally {
    await site.close();
  }
});

/** The served /THIRD-PARTY-NOTICES.txt, normalised. */
async function servedNotices(): Promise<string> {
  const site = await serve("");
  try {
    return await noticesAt(site.origin);
  } finally {
    await site.close();
  }
}

it("site notices give the version, licence text and NOTICE of each served npm package", {
  timeout: LIMIT,
}, async () => {
  const [notices, packages, banners] = await Promise.all([servedNotices(), npmPackages(), bannered()]);
  // Found in the served files, not from the build's list.
  const named = components(notices);
  assert.ok(banners.length > 0, "no served file carries a licence banner");
  assert.deepEqual(absent(banners, named), []);
  // Vite's module preload helper and Rolldown's runtime, in the site's JavaScript, are of no package file.
  for (const name of ["rolldown", "vite"]) {
    assert.ok(
      named.some((id) => id.startsWith(`${name} `)),
      `the notices do not name ${name}`,
    );
  }
  for (const { directory, id, licences, texts } of packages) {
    assert.ok(
      notices.split("\n").some((line) => line.startsWith(`${id}: `)),
      `the notices have no line "${id}: "`,
    );
    assert.ok(licences > 0, `${directory} has no licence file`);
    for (const { name, text } of texts) {
      assert.ok(notices.includes(text), `the notices lack the text of ${id}'s ${name}`);
    }
  }
});

it("site notices name the standard library and nothing of the rendering feature", { timeout: LIMIT }, async () => {
  const notices = await servedNotices();
  assert.ok(STD.test(notices), "the notices have no line starting `Rust standard library `");
  for (const left of ["hayro-ccitt", "hayro-jbig2", "hayro-jpeg2000", "Foxit"]) {
    assert.ok(!notices.includes(left), `the notices name ${left}`);
  }
});

it("site notices name exactly what the site serves", { timeout: LIMIT }, async () => {
  const [notices, crates, packages] = await Promise.all([servedNotices(), servedCrates(), npmPackages()]);
  const named = components(notices);
  const served = [...crates, ...packages.map(({ id }) => id)];
  // The documentation's Markdown, rendered by +page.server.ts as the site is built.
  for (const server of ["@mdsvex/parse", "@mdsvex/render"]) {
    assert.ok(
      !named.some((id) => id.startsWith(`${server} `)),
      `the notices name ${server}, which runs only in the build`,
    );
  }
  assert.deepEqual({ extra: absent(named, served), missing: absent(served, named) }, { extra: [], missing: [] });
});
