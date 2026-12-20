// The list of served npm packages, from a build of a project this test writes.
import assert from "node:assert/strict";
import { mkdir, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { it } from "node:test";
import { run } from "./notices.mts";

const WEBSITE = resolve(import.meta.dirname, "..");
const PROJECT = resolve(WEBSITE, "..", "target", "website", "npm-packages-test");
const LIMIT = 60_000;

it("a package stylesheet imported from JavaScript is listed as served", { timeout: LIMIT }, async () => {
  await rm(PROJECT, { force: true, maxRetries: 0, recursive: true });
  const styles = join(PROJECT, "node_modules", "styles");
  const unused = join(PROJECT, "node_modules", "unused");
  await Promise.all([mkdir(styles, { recursive: true }), mkdir(unused, { recursive: true })]);
  const main = join(PROJECT, "main.js");
  const list = join(PROJECT, "npm-packages.txt");
  const plugin = JSON.stringify(join(WEBSITE, "npm-packages.ts"));
  await Promise.all([
    writeFile(join(styles, "package.json"), '{"name":"styles","version":"1.0.0"}\n'),
    writeFile(join(styles, "styles.css"), "p { color: red; }\n"),
    writeFile(join(unused, "package.json"), '{"name":"unused","version":"1.0.0"}\n'),
    writeFile(join(unused, "unused.css"), "p { color: blue; }\n"),
    writeFile(main, 'import "styles/styles.css";\nimport "unused/unused.css?url";\n'),
    writeFile(
      join(PROJECT, "vite.config.js"),
      `import { listNpmPackages } from ${plugin};
export default {
  logLevel: "silent",
  plugins: [listNpmPackages(${JSON.stringify(list)}, [${JSON.stringify(main)}]).client],
  build: { rolldownOptions: { input: ${JSON.stringify(main)} } },
};
`,
    ),
  ]);
  await run(join(WEBSITE, "node_modules", ".bin", "vite"), ["build", PROJECT]);
  assert.equal(await readFile(list, "utf8"), `${await realpath(styles)}\n`);
});
