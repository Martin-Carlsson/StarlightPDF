// The test reporter: one line per test on standard output.
import { deepEqual, ok } from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { ROOT } from "./harness.mts";

/** Subtests made in another file than their parent's. */
const HELPER = `export default (context) => context.test("H", () => {});
`;

/** Tests of every kind the reporter names. */
const FIXTURE = `import { describe, test } from "node:test";
import helper from "./helper.mjs";
test("passes", () => {
  process.stdout.write("out");
  process.stderr.write("err\\n");
});
test("fails", () => {
  throw new Error("fails");
});
test("parent", async (context) => {
  await context.test("child", () => {});
});
test("helped", (context) => helper(context));
describe("suite", () => {
  test("inside", () => {});
});
test("skipped", { skip: true }, () => {});
test("planned", { todo: true }, () => {});
`;

test("the reporter prints one line per test", async () => {
  const dir = await mkdtemp(join(tmpdir(), "starlightpdf-"));
  try {
    const fixture = join(dir, "fixture.test.mjs");
    await writeFile(fixture, FIXTURE);
    await writeFile(join(dir, "helper.mjs"), HELPER);
    // As ci/check/javascript.sh runs it; outside this test runner, which marks its children with NODE_TEST_CONTEXT.
    const child = spawn(
      process.execPath,
      [
        "--test",
        "--test-reporter=./bindings/javascript/tests/reporter.mts",
        "--test-reporter-destination=stdout",
        "--test-reporter=spec",
        "--test-reporter-destination=stderr",
        fixture,
      ],
      { cwd: ROOT, env: { ...process.env, NODE_TEST_CONTEXT: undefined }, stdio: ["ignore", "pipe", "pipe"] },
    );
    let stdout = "";
    let stderr = "";
    const [out, err] = [new TextDecoder(), new TextDecoder()];
    child.stdout?.on("data", (chunk) => {
      stdout += out.decode(chunk, { stream: true });
    });
    child.stderr?.on("data", (chunk) => {
      stderr += err.decode(chunk, { stream: true });
    });
    const code = await new Promise<number | null>((done, fail) => {
      child.once("error", fail);
      child.once("close", done);
    });
    const expected = [
      "test passes ... ok",
      "test fails ... FAILED",
      "test parent ... ok",
      "test parent > child ... ok",
      "test helped ... ok",
      "test helped > H ... ok",
      "test suite > inside ... ok",
      "test skipped ... ignored",
      "test planned ... ignored",
    ];
    deepEqual(stdout.split(/(?<=\n)/u).sort(), expected.map((line) => `${line}\n`).sort(), stderr);
    ok(typeof code === "number" && code !== 0, `exit ${code}`);
  } finally {
    await rm(dir, { force: true, maxRetries: 10, recursive: true });
  }
});
