// Serves website/build to headless Chrome, as the deployed site is: no COOP or COEP headers.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { access, mkdtemp, readFile, rm } from "node:fs/promises";
import { createServer, type IncomingMessage } from "node:http";
import { tmpdir } from "node:os";
import { extname, join, resolve, sep } from "node:path";
import { it } from "node:test";
import { chrome, SWITCHES } from "../../bindings/javascript/tests/harness.mts";

const SITE = resolve(import.meta.dirname, "..", "build");
const CARGO = resolve(import.meta.dirname, "..", "..", "Cargo.toml");
const LIMIT = 60_000;
const REPORT_LIMIT = 30_000;
const OK = 200;
const NO_CONTENT = 204;
const NOT_FOUND = 404;
const HTML = "text/html; charset=utf-8";
const VERSION = /^\[workspace\.package\]\n(?:[^[\n][^\n]*\n)*?version\s*=\s*"(?<version>[^"]+)"/mu;

const TYPES = new Map([
  [".html", HTML],
  [".js", "text/javascript"],
  [".css", "text/css"],
  [".wasm", "application/wasm"],
  [".json", "application/json"],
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
    return MISSING;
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
  const server = createServer((request, response) => {
    answer(request, run, reported.resolve).then(({ body, status, type }) => {
      served.push({ path: pathOf(request), status });
      response.writeHead(status, { "cache-control": "no-store", "content-type": type }).end(body);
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
    stdio: "ignore",
  });
  const exited = new Promise<never>((_, fail) => {
    browser.once("exit", () => {
      fail(new Error("Chrome exited before the page reported"));
    });
    browser.once("error", fail);
  });
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, fail) => {
    timer = setTimeout(() => {
      fail(new Error(`no report in ${REPORT_LIMIT} ms`));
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
return until("a version number in the page text", () => {
  const text = frame.contentDocument?.body?.innerText ?? "";
  return /\\d+\\.\\d+\\.\\d+/u.test(text) && text;
});`,
    async (origin) => {
      const html = await (await fetch(`${origin}/`)).text();
      assert.ok(html.length > 0, "index.html is empty");
      assert.ok(!html.includes(version), `the prerendered index.html holds ${version}`);
    },
  );
  const { text, ...rest } = report as { text?: string };
  assert.deepEqual(rest, { ok: true });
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
