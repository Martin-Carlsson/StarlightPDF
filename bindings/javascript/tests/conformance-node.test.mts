// The conformance suite in Node.js, and its runner.
import { deepEqual, ok } from "node:assert/strict";
import { appendFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";
import { FAILING, FAILURES, inParts, node, suites } from "./conformance.mts";
import { installed, withoutRendering } from "./harness.mts";
import { run } from "./runner.mjs";

// With STARLIGHTPDF_DIGESTS, the SHA-256 of each save.tsv save unencrypted or by cipher=Rc4 is appended to the file it names.
test("conformance passes in Node.js", async () => {
  const { api } = await installed();
  const digests = process.env["STARLIGHTPDF_DIGESTS"];
  const environment =
    digests === undefined ? node(api) : { ...node(api), digest: async (line: string) => appendFile(digests, line) };
  deepEqual(await run(api, environment, await suites(), process.env["STARLIGHTPDF_CASE"]), []);
});

// Save, render and redact cases that need rendering pass on CapabilityMissing with the document unchanged.
test("conformance passes in Node.js without rendering", async () => {
  const { api } = await withoutRendering(await installed());
  deepEqual(await run(api, node(api), await suites(), process.env["STARLIGHTPDF_CASE"]), []);
});

test("the conformance runner reports as the other runners do", async (context) => {
  const { api } = await installed();
  const check = async (...given: (readonly [string, string])[]): Promise<string[]> => run(api, node(api), given);
  await context.test("an unknown operation fails", async () => {
    deepEqual(await check(["s.tsv", "nope\tx\ty\n"]), ["s.tsv:1: unknown operation 'nope'"]);
  });
  await context.test("an unknown argument fails", async () => {
    deepEqual(await check(["s.tsv", "open_bytes\ttests/corpus/header/version-1.7.pdf\tnope\tok\n"]), [
      "s.tsv:1: open_bytes: bad argument 'nope'",
    ]);
  });
  await context.test("a bad value fails before the file is read", async () => {
    const missing = "tests/corpus/missing.pdf";
    const cases = [
      `save_file\t${missing}\tmode=Bogus\tIo`,
      `page_file\t${missing}\tindex=-1\tIo`,
      `page_count_file\t${missing}\tsaved\trecipients=abc\tIo`,
      `redact_file\t${missing}\tpages=0,,1\tread=ok\tIo`,
      // Past the core's u32, u16 and u64 within 2^53 - 1; at their ends they pass.
      `page_file\t${missing}\tindex=4294967296\tIo`,
      `object_file\t${missing}\tid=4 65536\tIo`,
      `open_file\t${missing}\tdecoded_limit=9007199254740992\tIo`,
      `page_file\t${missing}\tindex=4294967295\tIo`,
      `object_file\t${missing}\tid=4 65535\tIo`,
      `open_file\t${missing}\tdecoded_limit=9007199254740991\tIo`,
      "",
    ].join("\n");
    deepEqual(await check(["s.tsv", cases]), [
      "s.tsv:1: save_file: bad argument 'mode=Bogus'",
      "s.tsv:2: page_file: bad argument 'index=-1'",
      "s.tsv:3: page_count_file: bad argument 'recipients=abc'",
      "s.tsv:4: redact_file: bad argument 'pages=0,,1'",
      "s.tsv:5: page_file: bad argument 'index=4294967296'",
      "s.tsv:6: object_file: bad argument 'id=4 65536'",
      "s.tsv:7: open_file: bad argument 'decoded_limit=9007199254740992'",
    ]);
  });
  // Rust's {:.4} and Python's :.4f round an exact tie to even.
  await context.test("a number on a tie rounds to even", async () => {
    const mark =
      "annotate_bytes\ttests/corpus/redact/no-marks.pdf\tindex=0\tkind=Redact\tx=1.03125\ty=0\twidth=1\theight=1";
    deepEqual(await check(["s.tsv", `${mark}\tRedact 1.0312,0,1,1\n`]), []);
  });
  await context.test("a suite without cases fails", async () => {
    deepEqual(await check(["s.tsv", "# operation\targuments\texpected\n"]), ["no cases"]);
  });
  await context.test("a filter runs only its case or its path's; one matching none fails", async () => {
    const suite = [
      "s.tsv",
      "# c\nheader_version\ttests/corpus/header/version-2.9.pdf\t1.7\nheader_version\ttests/corpus/header/version-1.7.pdf\t1.7\n",
    ] as const;
    deepEqual(await run(api, node(api), [suite], "s.tsv:3"), []);
    deepEqual(await run(api, node(api), [suite], "s.tsv:1"), ["no case matches s.tsv:1"]);
    const path = "tests/corpus/header/version-1.7.pdf";
    const paths = [
      "p.tsv",
      [
        "header_version\ttests/corpus/header/version-2.9.pdf\t1.7",
        `open_bytes\t${path}\tok`,
        `header_version\t${path}\t1.7`,
        `draw_image\ttests/corpus/images/baseline-rgb.jpg\ton=${path}\tread=size\tNope`,
        "",
      ].join("\n"),
    ] as const;
    const announced: string[] = [];
    const recording = {
      ...node(api),
      announce: async (position: string) => {
        announced.push(position);
      },
    };
    deepEqual(await run(api, recording, [paths], path), []);
    deepEqual(announced, ["p.tsv:2", "p.tsv:3"]);
    const none = "tests/corpus/header/empty.pdf";
    deepEqual(await run(api, node(api), [paths], none), [`no case matches ${none}`]);
  });
  await context.test("a run names every failing case", async () => {
    const a = [
      "# c",
      "header_version\ttests/corpus/header/version-1.7.pdf\t1.7",
      "header_version\ttests/corpus/header/version-2.9.pdf\t1.7",
      "",
    ].join("\n");
    deepEqual(await check(["a.tsv", a], ["b.tsv", "open_bytes\ttests/corpus/header/empty.pdf\tok\n"]), [
      "a.tsv:3: header_version: expected '1.7', got '2.9'",
      "b.tsv:1: open_bytes: expected 'ok', got 'InvalidHeader'",
    ]);
  });
  await context.test("bytes and file expectations for one corpus file must agree", async () => {
    const opened = [
      "open_bytes\ttests/corpus/header/version-1.7.pdf\tok",
      "open_file\ttests/corpus/header/version-1.7.pdf\tInvalidHeader",
      "",
    ].join("\n");
    const counted = [
      "page_count_bytes\ttests/corpus/page-count/one-page.pdf\t1",
      "page_count_file\ttests/corpus/page-count/one-page.pdf\t2",
      "",
    ].join("\n");
    deepEqual(await check(["open.tsv", opened], ["page_count.tsv", counted]), [
      "open.tsv:2: expects 'InvalidHeader', open.tsv:1 expects 'ok'",
      "open.tsv:2: open_file: expected 'InvalidHeader', got 'ok'",
      "page_count.tsv:2: expects '2', page_count.tsv:1 expects '1'",
      "page_count.tsv:2: page_count_file: expected '2', got '1'",
    ]);
  });
  await context.test("a CR LF suite passes as its LF form does", async () => {
    deepEqual(await check(["s.tsv", "# c\r\nheader_version\ttests/corpus/header/version-1.7.pdf\t1.7\r\n"]), []);
  });
  const saved = "render_bytes\ttests/corpus/optimize/objects.pdf\tsaved\toptimizations=ObjectStreams";
  await context.test("a saved render case expecting an error code fails when the save succeeds", async () => {
    deepEqual(await check(["s.tsv", `${saved}\tLimitExceeded\n`]), [
      "s.tsv:1: render_bytes: expected 'LimitExceeded', got 'same'",
    ]);
  });
  await context.test("a saved render case with a malformed expected value fails", async () => {
    deepEqual(await check(["s.tsv", `${saved}\tsmae\n`]), ["s.tsv:1: render_bytes: bad expected value 'smae'"]);
  });
  // ISO 32000-2:2020, 12.5.6.23.
  await context.test("a redaction case leaving SECRET outside its marks fails", async () => {
    const redact = "redact_bytes\ttests/corpus/redact/text-embedded.pdf\tmarks=0@10,10,20,20";
    const failed = await check(["s.tsv", `${redact}\tread=text\tbytes=53454352455442\tpresent\n`]);
    deepEqual(
      failed.map((failure) => failure.split(": ")[0]),
      ["s.tsv:1"],
    );
  });
});

test("failures and disagreements come once and in suite order in Node.js", async () => {
  const { loader } = await installed();
  deepEqual(await inParts(loader, FAILING), FAILURES);
});

test("failures and disagreements come once and in suite order in Node.js without rendering", async () => {
  const { loader } = await withoutRendering(await installed());
  deepEqual(await inParts(loader, FAILING), FAILURES);
});

test("a filter no case has fails once in Node.js", async () => {
  const { loader } = await installed();
  deepEqual(await inParts(loader, FAILING, "a.tsv:1"), ["no case matches a.tsv:1"]);
});

test("a filter no case has fails once in Node.js without rendering", async () => {
  const { loader } = await withoutRendering(await installed());
  deepEqual(await inParts(loader, FAILING, "a.tsv:1"), ["no case matches a.tsv:1"]);
});

test("a part that ends without its result fails the run", async () => {
  const { dir } = await installed();
  const file = join(dir, "load-exiting.mjs");
  // In a worker thread process.exit ends only that thread, here with code 0.
  await writeFile(
    file,
    [
      'import * as real from "starlightpdf";',
      "export const api = { ...real, headerVersion: () => process.exit(0) };",
      "",
    ].join("\n"),
  );
  const open = "open_bytes\ttests/corpus/header/version-1.7.pdf\tok\n";
  const exit = "header_version\ttests/corpus/header/version-1.7.pdf\t1.7\n";
  const suite = ["s.tsv", `${open}${exit}${open}${open}`] as const;
  const outcome = await inParts(pathToFileURL(file).href, [suite]).then(() => "passed", String);
  ok(/ended without its result/u.test(outcome), outcome);
});
