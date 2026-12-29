// The site in headless Chrome, served as Cloudflare serves it (browser.mts).
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { it } from "node:test";
import { browse, NOT_FOUND, OK, serve } from "./browser.mts";
import { render, SAVED, save } from "./library.mts";
import { absent, bannered, components, noticesAt, npmPackages, servedCrates } from "./notices.mts";

const CARGO = resolve(import.meta.dirname, "..", "..", "Cargo.toml");
const LICENSE = resolve(import.meta.dirname, "..", "..", "LICENSE");
const STD = /^Rust standard library /mu;
/** ISO/IEC 15948, 5.2. */
const PNG_SIGNATURE = [137, 80, 78, 71, 13, 10, 26, 10];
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

it("the links between the tool and the documentation load a full page", { timeout: LIMIT }, async () => {
  const { report } = await browse(`for (const [from, to] of [["/", "/docs"], ["/docs", "/"]]) {
  const frame = await open(from);
  const win = frame.contentWindow;
  await started(frame, "SvelteKit to start on " + from);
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

it("the root page renders page 1 of a document to PNG", { timeout: LIMIT }, async () => {
  const site = await serve("");
  try {
    // Its CropBox, 100 by 50, turned by its Rotate, 270 (ISO 32000-2, 7.7.3.3), at the default 72 pixels per inch.
    assert.deepEqual(await render(`${site.origin}/`), { height: 100, signature: PNG_SIGNATURE, width: 50 });
  } finally {
    await site.close();
  }
});

it("the root page shows a blob image without a CSP violation", { timeout: LIMIT }, async () => {
  const { report } = await browse(`const frame = await open("/");
const canvas = new OffscreenCanvas(3, 2);
canvas.getContext("2d");
const image = frame.contentDocument.createElement("img");
const settled = new Promise((done) => {
  image.addEventListener("load", () => done("load"));
  image.addEventListener("error", () => done("error"));
});
image.src = frame.contentWindow.URL.createObjectURL(await canvas.convertToBlob());
frame.contentDocument.body.append(image);
const event = await settled;
const { violations } = await inspect(frame);
return { event, violations, width: image.naturalWidth };`);
  assert.deepEqual(report, { ok: true, text: { event: "load", violations: [], width: 3 } });
});

it("the root page saves with a progress callback on the main thread", { timeout: LIMIT }, async () => {
  const site = await serve("");
  try {
    assert.deepEqual(await save(`${site.origin}/`), SAVED);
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

it("the notices list the rendering decoders and the fallback fonts", { timeout: LIMIT }, async () => {
  const notices = await servedNotices();
  assert.ok(STD.test(notices), "the notices have no line starting `Rust standard library `");
  const lines = notices.split("\n");
  for (const start of ["hayro-ccitt ", "hayro-jbig2 ", "hayro-jpeg2000 ", "Fallback fonts, "]) {
    assert.ok(
      lines.some((line) => line.startsWith(start)),
      `the notices have no line starting "${start}"`,
    );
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
