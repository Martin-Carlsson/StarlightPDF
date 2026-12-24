// Serves website/build to headless Chrome as Cloudflare does (wrangler.jsonc): the headers of build/_headers alone, and
// 404.html for an unknown path.
import { spawn } from "node:child_process";
import { access, mkdtemp, readdir, readFile, rm } from "node:fs/promises";
import { createServer, type IncomingMessage } from "node:http";
import { tmpdir } from "node:os";
import { extname, join, resolve, sep } from "node:path";
import { chrome, SWITCHES } from "../../bindings/javascript/tests/chrome.mts";

const SITE = resolve(import.meta.dirname, "..", "build");
const REPORT_LIMIT = 30_000;
const STDERR_LIMIT = 4096;
/** Else a service worker, which shows no page, hardly runs beside other tests. */
const FAIR = "--disable-renderer-backgrounding";
const OK = 200;
const NO_CONTENT = 204;
const NOT_FOUND = 404;
const HTML = "text/html; charset=utf-8";
const HEADER = /^\s+(?<name>[^:]+):\s*(?<value>.*)$/u;
const DEVTOOLS = /DevTools listening on (?<address>ws:\/\/\S+)\s/u;

/** Page script: `until`, which waits for what `check` finds, and `started`, which waits for a frame to hydrate. */
const UNTIL = `const until = async (what, check) => {
  // By the clock too: in a page behind another, 200 turns take minutes.
  const end = performance.now() + 20_000;
  for (let i = 0; i < 200 && performance.now() < end; i += 1) {
    const found = check();
    if (found) {
      return found;
    }
    await new Promise((done) => setTimeout(done, 50));
  }
  throw new Error("timed out waiting for " + what);
};
// SvelteKit sets history.state before it hydrates, but history.scrollRestoration only once hydrated, as it starts
// its router. Until then the page's elements have no handlers.
const started = (frame, what = "SvelteKit to start") =>
  until(what, () => frame.contentWindow.history.scrollRestoration === "manual");`;

/** Page script: waits until the browser has a copy of the site, for which the tool's page asks once it is idle. */
const COPIED = `for (const end = performance.now() + 20_000; !(await caches.match("/")); ) {
  if (performance.now() > end) {
    throw new Error("timed out waiting for the copy of the site");
  }
  await new Promise((done) => setTimeout(done, 50));
}`;

/** The name of a file that has the hash of its content, of which only the last character is told apart. */
const HASHED = /(?<start>[^/]+)(?<hash>[\w-])(?<end>\.\w+)$/u;
const NAME = /[\w.-]+\.\w+/gu;
const TEXT = /\.(?:css|html|js|json)$/u;
const SCRIPT = /<script>(.*?)<\/script>/gsu;

const TYPES = new Map([
  [".html", HTML],
  [".js", "text/javascript"],
  [".css", "text/css"],
  [".wasm", "application/wasm"],
  [".json", "application/json"],
  [".ico", "image/x-icon"],
  [".png", "image/png"],
  [".webmanifest", "application/manifest+json"],
]);

/** The built file of the page at `path`: its path plus .html; the site's root is index.html. */
function builtFile(path: string): string {
  if (path === "/") {
    return "index.html";
  }
  return `${path.slice(1)}.html`;
}
/** The file of the build at `name`. */
async function readBuilt(name: string): Promise<Uint8Array> {
  return await readFile(join(SITE, name));
}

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

/** The headers of every rule matching `path`; Cloudflare joins the values of one that several set. */
function headersFor(path: string, rules: Rule[]): Record<string, string> {
  const matching = rules.filter(
    ([pattern]) => path === pattern || (pattern.endsWith("*") && path.startsWith(pattern.slice(0, -1))),
  );
  const joined = new Map<string, string>();
  for (const [name, value] of matching.flatMap(([, headers]) => headers)) {
    const before = joined.get(name);
    joined.set(name, before === undefined ? value : `${before}, ${value}`);
  }
  return Object.fromEntries(joined);
}

/** Page-side helpers; `run` is the scenario, which throws to fail. */
function harness(run: string): string {
  return `<!doctype html>
<meta charset="utf-8">
<title>site</title>
<script type="module">
${UNTIL}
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

/** What a file of the site has, by its path in the build. */
type Read = (name: string) => Promise<Uint8Array | string>;

/** The file at `path`, else its page's built file, else 404.html. */
async function file(path: string, read: Read): Promise<Reply> {
  const inside = [path.slice(1), builtFile(path)]
    .map((candidate) => resolve(SITE, candidate))
    .filter((one) => one.startsWith(SITE + sep));
  const found = await Promise.all(
    inside.map((one) =>
      read(one.slice(SITE.length + 1)).then(
        (body): Reply => ({ body, status: OK, type: TYPES.get(extname(one)) ?? "application/octet-stream" }),
        () => null,
      ),
    ),
  );
  return (
    found.find((reply) => reply !== null) ?? {
      body: await readFile(join(SITE, "404.html")),
      status: NOT_FOUND,
      type: HTML,
    }
  );
}

function pathOf(request: IncomingMessage): string {
  return decodeURIComponent(new URL(request.url ?? "/", "http://localhost").pathname);
}

async function answer(
  request: IncomingMessage,
  read: Read,
  run: string,
  report: (body: unknown) => void,
): Promise<Reply> {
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
  return file(path, read);
}

/** Serves the build, as `read` gives it, and a harness page running `run`; the browser may keep some if it `stores`; records every request. */
async function serve(run: string, read: Read = readBuilt, stores = true) {
  const served: Served[] = [];
  const reported = Promise.withResolvers<unknown>();
  const rules = await headerRules();
  const server = createServer((request, response) => {
    answer(request, read, run, reported.resolve).then(({ body, status, type }) => {
      const path = pathOf(request);
      served.push({ path, status });
      response
        .writeHead(status, {
          "cache-control": "no-store",
          "content-type": type,
          ...headersFor(path, rules),
          ...(!stores && { "cache-control": "no-store" }),
        })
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

/** The part of a CSP that allows `script`. */
async function hashOf(script: string): Promise<string> {
  const hash = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(script));
  return `sha256-${btoa(String.fromCharCode(...new Uint8Array(hash)))}`;
}

/** The site's next version: each file named by its content has another name. */
async function newer(): Promise<Read> {
  const { version } = JSON.parse(await readFile(join(SITE, "_app", "version.json"), "utf8")) as { version: string };
  const names = new Map<string, string>();
  for (const path of await readdir(join(SITE, "_app", "immutable"), { recursive: true })) {
    const { end, hash, start } = HASHED.exec(path)?.groups ?? {};
    if (start !== undefined) {
      names.set(`${start}${hash}${end}`, `${start}${hash === "x" ? "y" : "x"}${end}`);
    }
  }
  const before = new Map([...names].map(([name, next]) => [next, name]));
  function renewed(text: string): string {
    return text.replaceAll(version, `${version}1`).replace(NAME, (name) => names.get(name) ?? name);
  }
  return async (path) => {
    const start = path.lastIndexOf("/") + 1;
    const name = path.slice(start);
    if (names.has(name)) {
      throw new Error(`${path} is of the version before`);
    }
    const read = await readBuilt(`${path.slice(0, start)}${before.get(name) ?? name}`);
    if (!TEXT.test(name)) {
      return read;
    }
    const text = new TextDecoder().decode(read);
    let next = renewed(text);
    for (const [, script = ""] of text.matchAll(SCRIPT)) {
      next = next.replaceAll(await hashOf(script), await hashOf(renewed(script)));
    }
    return name.endsWith(".html") ? next.replace("<html", "<html data-newer") : next;
  };
}

/**
 * What `use` gives beside a new headless Chrome started with `arg`; `use` gets its DevTools address, if it has one. If it
 * takes too long, the error has what `stuck` gives.
 */
async function withChrome<T>(
  arg: string,
  use: (devtools: Promise<string>) => Promise<T>,
  stuck: () => Promise<string> = async () => "",
): Promise<T> {
  const profile = await mkdtemp(join(tmpdir(), "starlightpdf-site-"));
  const browser = spawn(chrome(), [...SWITCHES, FAIR, `--user-data-dir=${profile}`, arg], {
    stdio: ["ignore", "ignore", "pipe"],
  });
  const devtools = Promise.withResolvers<string>();
  const decoder = new TextDecoder();
  let stderr = "";
  browser.stderr?.on("data", (chunk) => {
    stderr = `${stderr}${decoder.decode(chunk, { stream: true })}`.slice(-STDERR_LIMIT);
    const { address } = DEVTOOLS.exec(stderr)?.groups ?? {};
    if (address !== undefined) {
      devtools.resolve(address);
    }
  });
  const exited = new Promise<never>((_, fail) => {
    browser.once("close", () => {
      fail(new Error(`Chrome exited before the page reported; the end of its stderr:\n${stderr}`));
    });
    browser.once("error", fail);
  });
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, fail) => {
    timer = setTimeout(async () => {
      const where = await stuck().catch(String);
      fail(new Error(`no report in ${REPORT_LIMIT} ms; ${where}\nthe end of Chrome's stderr:\n${stderr}`));
    }, REPORT_LIMIT);
  });
  try {
    return await Promise.race([use(devtools.promise), exited, late]);
  } finally {
    clearTimeout(timer);
    exited.catch(() => undefined);
    browser.kill();
    // What Chrome started, as its updater, may hold it open and so keep this process from ending.
    browser.stderr?.destroy();
    await rm(profile, { force: true, maxRetries: 10, recursive: true });
  }
}

/** Runs `run` (page script, inside an async function) in headless Chrome; the page's report and the requests served. */
async function browse(run: string, before?: (origin: string) => Promise<void>) {
  await access(join(SITE, "index.html")).catch(() => {
    throw new Error(`${SITE} has no index.html: build the site first`);
  });
  const site = await serve(run);
  try {
    return await withChrome(`${site.origin}/harness.html`, async () => {
      await before?.(site.origin);
      return { report: await site.reported, served: site.served };
    });
  } finally {
    await site.close();
  }
}

export { browse, builtFile, COPIED, NOT_FOUND, newer, OK, type Read, readBuilt, SITE, serve, UNTIL, withChrome };
