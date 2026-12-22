// The star count of the docs header: PUBLIC_STARS read, shown compactly and named in full, and rendered in the GitHub link.
import assert from "node:assert/strict";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { it } from "node:test";
import { variables } from "../src/env.ts";
import { stars } from "../src/stars.ts";
import { builtFile, SITE } from "./browser.mts";
import { run } from "./notices.mts";

const WEBSITE = resolve(import.meta.dirname, "..");
const LIMIT = 30_000;
const INVALID = ["", " 1", "-1", "01", "1.5", "1e3", "0x10", "9007199254740993"];
const LABEL = /\saria-label="(?<label>[^"]*)"/u;
const TAG = /<[^>]*>/gu;
const DIGIT = /\d/u;

// Renders GitHub.svelte with each of the JSON array argv[2] as its count, null as none; prints the HTML of each.
const RENDER = `import { svelte } from "@sveltejs/vite-plugin-svelte";
import { createServer } from "vite";
const vite = await createServer({
  appType: "custom",
  cacheDir: process.argv[1],
  configFile: false,
  logLevel: "silent",
  plugins: [svelte()],
  server: { hmr: false, middlewareMode: true, ws: false },
});
try {
  const { render } = await vite.ssrLoadModule("svelte/server");
  const { default: github } = await vite.ssrLoadModule("/src/routes/(docs)/GitHub.svelte");
  const cases = JSON.parse(process.argv[2]);
  process.stdout.write(JSON.stringify(cases.map((count) => render(github, { props: { count: count ?? undefined } }).body)));
} finally {
  await vite.close();
}
`;

const { PUBLIC_STARS: config } = variables;

/** The value of PUBLIC_STARS as the build reads it through src/env.ts's schema; "rejected" for an issue. */
function read(value: string | undefined): unknown {
  const result = config.schema["~standard"].validate(value);
  return "issues" in result ? "rejected" : result.value;
}

it("PUBLIC_STARS is a build-time public non-negative integer, or unset", { timeout: LIMIT }, () => {
  // Inlined at build, and readable by the layout: a mis-keyed config would make it read at run time or private.
  assert.deepEqual([config.public, config.static], [true, true]);
  assert.deepEqual([undefined, "0", "1234"].map(read), [undefined, 0, 1234]);
  assert.deepEqual(
    INVALID.map(read),
    INVALID.map(() => "rejected"),
  );
  return Promise.resolve();
});

it("the count shows in a few characters, and in full in the link's name", { timeout: LIMIT }, () => {
  const cases: [number, string, string][] = [
    [0, "0", "0"],
    [987, "987", "987"],
    [1000, "1k", "1,000"],
    [1234, "1.2k", "1,234"],
    [12_345, "12k", "12,345"],
    [999_999, "1M", "999,999"],
    [1_234_567, "1.2M", "1,234,567"],
  ];
  assert.deepEqual(
    cases.map(([count, compact, full]) => [count, stars(count).text === compact, stars(count).label.includes(full)]),
    cases.map(([count]) => [count, true, true]),
  );
  return Promise.resolve();
});

// Vite with the Svelte plugin alone renders it, in a cache of its own: no SvelteKit output or dependency cache is touched.
it("the GitHub link shows a count and names it, and shows and names none without one", { timeout: LIMIT }, async () => {
  const cache = await mkdtemp(join(tmpdir(), "starlightpdf-stars-"));
  try {
    const cases = [1234, null];
    const bodies = JSON.parse(
      await run(process.execPath, ["--input-type=module", "-e", RENDER, cache, JSON.stringify(cases)], WEBSITE),
    ) as string[];
    const [counted, plain] = bodies.map((body) => ({
      label: LABEL.exec(body)?.groups?.["label"] ?? "",
      text: body.replace(TAG, ""),
    }));
    assert.deepEqual(
      [counted?.text.includes("1.2k"), counted?.label.includes("1,234"), DIGIT.test(`${plain?.text}${plain?.label}`)],
      [true, true, false],
    );
  } finally {
    await rm(cache, { force: true, maxRetries: 10, recursive: true });
  }
});

// The deploy job builds with PUBLIC_STARS set; other builds have it unset.
it("the built docs header shows a star count exactly when the build had PUBLIC_STARS", { timeout: LIMIT }, async () => {
  const html = await readFile(join(SITE, builtFile("/docs")), "utf8");
  assert.equal(html.includes('<span class="stars">'), process.env["PUBLIC_STARS"] !== undefined);
});
