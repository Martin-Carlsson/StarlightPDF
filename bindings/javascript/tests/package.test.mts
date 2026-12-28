// The npm package: installing, declarations, its two modules, loading WebAssembly.
import { deepEqual, equal, ok } from "node:assert/strict";
import { existsSync } from "node:fs";
import { readdir, readFile, writeFile } from "node:fs/promises";
import { join, sep } from "node:path";
import { test } from "node:test";
import { browse, corpus, exec, installed, NESTED, npm, ROOT, scenario, withoutRendering } from "./harness.mts";

/** A strict caller of every export; `Runtime` is the names the package exports at run time. */
const CALLER = `import * as api from "starlightpdf";
import { Document, PdfError, Sink, Source, capabilities, headerVersion, libraryVersion } from "starlightpdf";

const bytes = new Uint8Array([]);
const source: Source = await Source.fromBytes(bytes);
const fromBlob: Promise<Source> = Source.fromBlob(new Blob([bytes]));
const document: Document = await Document.open(source);
const pages: number = await document.pageCount();
const version: [number, number] = await headerVersion(bytes);
const library: string = await libraryVersion();
const parts: readonly string[] = await capabilities();
const options = { colorSpace: "Gray", fit: 64, format: "Jpeg", quality: 85, resolution: 72, usage: "Print" } as const;
await (await document.page({ index: 0 })).render(await Sink.inMemory(), () => true, options);
const failure: unknown = await Document.open(source).catch((error: unknown) => error);

export function details(
  error: PdfError,
): [Error, string, number, string, string, number | null, number | null, string | null] {
  return [error, error.code, error.number, error.message, error.operation, error.offset, error.objectNumber, error.ioCause];
}

type Declared = keyof typeof api;
const exact: [Runtime, Declared] extends [Declared, Runtime] ? true : false = true;

export const used: unknown[] = [fromBlob, pages, version, library, parts, failure instanceof PdfError, exact];
`;

test("installs from its tarball without Rust or a build step", async () => {
  const { api, pkg } = await installed();
  const manifest: { readonly scripts?: Record<string, string> } = JSON.parse(
    await readFile(join(pkg, "package.json"), "utf8"),
  );
  // npm's install lifecycle scripts (docs.npmjs.com, "Scripts"), and node-gyp's implicit one.
  const lifecycle = Object.keys(manifest.scripts ?? {}).filter((name) =>
    /^(?:pre|post)?(?:install|prepare)$/u.test(name),
  );
  deepEqual(lifecycle, []);
  const files = await readdir(pkg, { recursive: true });
  ok(!files.some((file) => file.endsWith("binding.gyp")), "ships binding.gyp");
  ok(
    files.some((file) => file.endsWith(".wasm")),
    "ships no .wasm",
  );
  const document = await api.Document.open(await api.Source.fromBytes(await corpus(NESTED)));
  equal(await document.pageCount(), 3);
});

test("the manifest states the workspace's metadata, Node.js 24 and each entry point's types", async () => {
  const { pkg } = await installed();
  const manifest: {
    readonly description?: string;
    readonly engines?: Record<string, string>;
    readonly exports?: Record<string, Record<string, string>>;
    readonly homepage?: string;
    readonly keywords?: string[];
    readonly license?: string;
    readonly repository?: Record<string, string>;
    readonly types?: string;
    readonly version?: string;
  } = JSON.parse(await readFile(join(pkg, "package.json"), "utf8"));
  // The core, which inherits the root Cargo.toml's [workspace.package].
  const metadata: {
    readonly packages: readonly {
      readonly description: string;
      readonly keywords: string[];
      readonly name: string;
      readonly repository: string;
      readonly version: string;
    }[];
  } = JSON.parse(await exec("cargo", ["metadata", "--locked", "--no-deps", "--format-version", "1"], ROOT));
  const core = metadata.packages.find(({ name }) => name === "starlightpdf");
  ok(core !== undefined, "no core crate");
  deepEqual(
    [manifest.version, manifest.description, manifest.keywords, manifest.license],
    [
      core.version,
      core.description,
      core.keywords,
      "Apache-2.0 AND Apache-2.0 WITH LLVM-exception AND Unicode-3.0 AND BSD-3-Clause",
    ],
  );
  // npm's normalized form (docs.npmjs.com, "package.json", repository); the website, website/wrangler.jsonc.
  deepEqual(manifest.repository, { type: "git", url: `git+${core.repository}.git` });
  equal(manifest.homepage, "https://starlightpdf.com");
  // ci/lib.sh's need_node_24.
  deepEqual(manifest.engines, { node: ">=24" });
  // Node.js "Modules: Packages", conditional exports: TypeScript's "types" first.
  for (const [entry, types] of [
    [".", "./index.d.ts"],
    ["./without-rendering", "./without-rendering/index.d.ts"],
  ] as const) {
    const conditions = manifest.exports?.[entry] ?? {};
    deepEqual([Object.keys(conditions)[0], conditions["types"]], ["types", types], entry);
    ok(existsSync(join(pkg, types)), types);
  }
  equal(manifest.types, "./index.d.ts");
  deepEqual(await readFile(join(pkg, "LICENSE")), await readFile(join(ROOT, "LICENSE")));
});

test("declarations cover every export and type-check a strict caller", async () => {
  const { api, dir } = await installed();
  const names = Object.keys(api);
  ok(names.length > 0, "no exports");
  const runtime = names.map((name) => JSON.stringify(name)).join(" | ");
  await writeFile(join(dir, "caller.mts"), `${CALLER}\ntype Runtime = ${runtime};\n`);
  const config = {
    compilerOptions: { noEmit: true, rootDir: dir },
    extends: join(ROOT, "bindings", "javascript", "tsconfig.json"),
    files: ["caller.mts"],
    include: [],
  };
  await writeFile(join(dir, "tsconfig.json"), JSON.stringify(config));
  await exec(
    process.execPath,
    [npm("npx-cli.js"), "--offline", "--yes", "--package", "typescript@7.1.2", "tsc", "--project", dir],
    dir,
  );
});

test("the package holds a module with rendering and one without", async () => {
  // .architecture-decisions/packaging-capabilities-and-versions.md: the caller loads one of two prebuilt modules.
  const package_ = await installed();
  const full = package_.api;
  const without = await withoutRendering(package_);
  deepEqual(Object.keys(without.api).sort(), Object.keys(full).sort(), "the same API");
  ok((await full.capabilities()).includes("Rendering"), "Rendering is built in");
  ok(!(await without.api.capabilities()).includes("Rendering"), "Rendering is left out");
  ok((await full.capabilities()).includes("Signing"), "Signing is built in");
  ok(!(await without.api.capabilities()).includes("Signing"), "Signing is left out");

  const bytes = await corpus("tests/corpus/render/output-colours.pdf");
  const shown = await (await without.api.Document.open(await without.api.Source.fromBytes(bytes))).page({ index: 0 });
  for (const options of [{}, { quality: 0 }, { format: "Tiff" }] as const) {
    const error: unknown = await shown.render(await without.api.Sink.inMemory(), null, options).then(
      () => undefined,
      (reason: unknown) => reason,
    );
    ok(error instanceof without.api.PdfError, String(error));
    deepEqual([error.code, error.number, error.operation], ["CapabilityMissing", 4, "Page.render"]);
  }

  /** The module a page loading `html` downloads, by its size. */
  const downloaded = async (html: string): Promise<number> => {
    const { requests } = await browse(package_, html);
    const found = [...new Set(requests.filter((path) => path.endsWith(".wasm")))];
    equal(found.length, 1, `one module: ${found.join(", ")}`);
    return (await readFile(join(package_.dir, found[0] ?? ""))).length;
  };
  const [whole, less] = [await downloaded(scenario("lazy")), await downloaded(scenario("lazy", null, without.url))];
  ok(less < whole, `${less} bytes without rendering, ${whole} with it`);
});

/** The bundled data preparing a password reads (RFC 4013), which needs no rendering. */
const PASSWORDS = new Set(
  ["bidi-class", "combining-class", "composites", "decomposition-mappings", "decompositions"].map((name) =>
    join("unicode", `${name}.bin`),
  ),
);

test("only the module with rendering holds the bundled data but passwords', of at most 2,000,000 bytes", async () => {
  const { pkg } = await installed();
  const wasm = async (...dir: string[]): Promise<Uint8Array> =>
    readFile(join(pkg, ...dir, "wasm", "starlightpdf_javascript_bg.wasm"));
  const [whole, less] = [await wasm(), await wasm("without-rendering")];
  /** Whether `bytes` holds `part`. */
  const holds = (bytes: Uint8Array, part: Uint8Array): boolean => {
    for (let at = bytes.indexOf(part[0] ?? 0); at >= 0; at = bytes.indexOf(part[0] ?? 0, at + 1)) {
      if (part.every((byte, offset) => bytes[at + offset] === byte)) {
        return true;
      }
    }
    return false;
  };
  const data = join(ROOT, "core", "data");
  const names = await readdir(data, { recursive: true });
  let size = 0;
  for (const name of names.filter((path) => !names.some((other) => other.startsWith(`${path}${sep}`)))) {
    const bytes = await readFile(join(data, name));
    size += bytes.length;
    // Each file is in the module whole: 32 of its bytes stand for it.
    const sample = bytes.subarray(64, 96);
    ok(sample.length === 32 && holds(whole, sample) && holds(less, sample) === PASSWORDS.has(name), name);
  }
  ok(size > 0 && size <= 2_000_000, `${size} bytes`);
});

test("importing fetches no WebAssembly until the first call", async () => {
  const { requests } = await browse(await installed(), scenario("lazy"));
  const mark = requests.indexOf("/mark");
  const wasm = requests.flatMap((path, at) => (path.endsWith(".wasm") ? [at] : []));
  ok(mark >= 0 && wasm.length > 0 && wasm.every((at) => at > mark), requests.join("\n"));
});

test("the package holds third-party notices for every crate and the bundled data", async () => {
  const notices = await readFile(join((await installed()).pkg, "THIRD-PARTY-NOTICES.txt"), "utf8");
  const metadata: { readonly packages: readonly { readonly name: string }[] } = JSON.parse(
    await exec("cargo", ["metadata", "--locked", "--no-deps", "--format-version", "1"], ROOT),
  );
  const own = new Set(metadata.packages.map(({ name }) => name));
  const entries = new Set<string>();
  // The default features, a superset of the module without rendering's.
  const tree = await exec(
    "cargo",
    [
      "tree",
      "--locked",
      "-e",
      "normal,no-proc-macro",
      "--prefix",
      "none",
      "-p",
      "starlightpdf-javascript",
      "--target",
      "wasm32-unknown-unknown",
    ],
    ROOT,
  );
  // Each line: `name vversion`, then the source if not crates.io.
  for (const [name = "", version = ""] of tree.split("\n").map((line) => line.split(" "))) {
    if (name !== "" && !own.has(name)) {
      entries.add(`${name} ${version.replace(/^v/u, "")}`);
    }
  }
  ok(entries.size > 0, "cargo tree lists no crate");
  entries.add(`Rust standard library ${(await exec("rustc", ["--version"], ROOT)).split(" ")[1] ?? ""}`);
  const lines = notices.split("\n");
  const missing = [...entries].filter((entry) => !lines.some((line) => line.startsWith(`${entry}: `)));
  deepEqual(missing.sort(), []);
  ok(notices.includes(await readFile(join(ROOT, "core", "THIRD-PARTY-NOTICES.txt"), "utf8")), "no data notices");
});
