// The site in headless Chrome, served as Cloudflare serves it (browser.mts).
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { it } from "node:test";
import { browse, NOT_FOUND, OK, serve } from "./browser.mts";
import { absent, bannered, components, noticesAt, npmPackages, servedCrates } from "./notices.mts";

const CARGO = resolve(import.meta.dirname, "..", "..", "Cargo.toml");
const LICENSE = resolve(import.meta.dirname, "..", "..", "LICENSE");
const STD = /^Rust standard library /mu;
const LIMIT = 60_000;
const VERSION = /^\[workspace\.package\]\n(?:[^[\n][^\n]*\n)*?version\s*=\s*"(?<version>[^"]+)"/mu;

async function workspaceVersion(): Promise<string> {
  const { version } = VERSION.exec(await readFile(CARGO, "utf8"))?.groups ?? { version: undefined };
  if (version === undefined) {
    throw new Error(`${CARGO}: no [workspace.package] version`);
  }
  return version;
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
for (const path of ["/docs", "/docs/quick-start", "/docs/missing", "/missing"]) {
  const frame = await open(path);
  await until("a heading on " + path, () => frame.contentDocument.querySelector("h1"));
  pages[path] = await inspect(frame);
}
return pages;`);
  assert.deepEqual(report, {
    ok: true,
    text: {
      "/docs": { icon: OK, titled: true, violations: [] },
      "/docs/quick-start": { icon: OK, titled: true, violations: [] },
      "/docs/missing": { icon: OK, titled: true, violations: [] },
      "/missing": { icon: OK, titled: true, violations: [] },
    },
  });
  for (const missing of ["/docs/missing", "/missing"]) {
    assert.ok(
      served.some(({ path, status }) => path === missing && status === NOT_FOUND),
      `${missing} did not answer ${NOT_FOUND}`,
    );
  }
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
  // The documentation's Markdown, rendered and highlighted by +page.server.ts as the site is built.
  for (const server of ["@mdsvex/parse", "@mdsvex/render", "@speed-highlight/core"]) {
    assert.ok(
      !named.some((id) => id.startsWith(`${server} `)),
      `the notices name ${server}, which runs only in the build`,
    );
  }
  assert.deepEqual({ extra: absent(named, served), missing: absent(served, named) }, { extra: [], missing: [] });
});
