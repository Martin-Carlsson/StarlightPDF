// What the site serves, found without ci/notices.py, and the components its notices name.
import { spawn } from "node:child_process";
import { readdir, readFile } from "node:fs/promises";
import { join, resolve } from "node:path";

const ROOT = resolve(import.meta.dirname, "..", "..");
/** One npm package directory per line: each package with code in the site's JavaScript or CSS. */
const NPM_PACKAGES = resolve(ROOT, "target", "website", "npm-packages.txt");
const SITE = resolve(ROOT, "website", "build");
const CODE_FILE = /\.(?:css|js)$/u;
/** A licence banner, `/*! <name> v<version> | <licence>`, which a package puts in code of its own. */
const BANNER = /\/\*! (?<name>\S+) v(?<version>\S+) \|/gu;
const LICENCE_FILE = /^licen[cs]e/iu;
const NOTICE_FILE = /^notice/iu;
const RULE_WIDTH = 72;
/** The row above each licence text in the notices. */
const RULE = `\n${"=".repeat(RULE_WIDTH)}\n`;
/** A `cargo tree --prefix none` line of a registry crate; a member's or a repeat's has a third part. */
const CRATE = /^(?<name>\S+) v(?<version>\S+)$/u;
/** A component line of the notices: name and version, then each licence and its text's number. */
const COMPONENT =
  /^(?<component>\S.* \S+): \S+ \[\d+\](?: WITH \S+ \[\d+\])?(?: AND \S+ \[\d+\](?: WITH \S+ \[\d+\])?)*$/u;

interface NpmPackage {
  readonly directory: string;
  /** Name and version. */
  readonly id: string;
  /** The number of its licence files. */
  readonly licences: number;
  /** Each licence and notice file and its normalised text. */
  readonly texts: readonly { readonly name: string; readonly text: string }[];
}

/** `text` with LF line ends, no trailing spaces and no blank lines around it. */
function normal(text: string): string {
  return text
    .replaceAll("\r\n", "\n")
    .split("\n")
    .map((line) => line.trimEnd())
    .join("\n")
    .trim();
}

async function npmPackage(line: string): Promise<NpmPackage> {
  const directory = resolve(ROOT, line.trim());
  const manifest = join(directory, "package.json");
  const { name, version } = JSON.parse(await readFile(manifest, "utf8")) as { name?: unknown; version?: unknown };
  if (typeof name !== "string" || typeof version !== "string") {
    throw new Error(`${manifest}: no name or version`);
  }
  const files = await readdir(directory);
  const licences = files.filter((file) => LICENCE_FILE.test(file));
  const named = [...licences, ...files.filter((file) => NOTICE_FILE.test(file))];
  const texts = await Promise.all(
    named.map(async (file) => ({ name: file, text: normal(await readFile(join(directory, file), "utf8")) })),
  );
  return { directory, id: `${name} ${version}`, licences: licences.length, texts };
}

/** The standard output of `command` run in `cwd`, by default the repository root; a rejection with its standard error unless it exits 0. */
export async function run(command: string, args: readonly string[], cwd = ROOT): Promise<string> {
  const child = spawn(command, args, { cwd, stdio: ["ignore", "pipe", "pipe"] });
  const [stdout, stderr] = [child.stdout, child.stderr].map((stream) => {
    const decoder = new TextDecoder();
    const chunks: string[] = [];
    stream?.on("data", (chunk) => {
      chunks.push(decoder.decode(chunk, { stream: true }));
    });
    return chunks;
  });
  const code = await new Promise<number | null>((done, fail) => {
    child.once("error", fail);
    child.once("close", done);
  });
  if (code !== 0) {
    throw new Error(`${[command, ...args].join(" ")} exited with ${code}:\n${stderr?.join("")}`);
  }
  return stdout?.join("") ?? "";
}

/** The notices served at `origin`, normalised. */
export async function noticesAt(origin: string): Promise<string> {
  const notices = await fetch(`${origin}/THIRD-PARTY-NOTICES.txt`);
  if (!notices.ok) {
    throw new Error(`/THIRD-PARTY-NOTICES.txt answered ${notices.status}`);
  }
  return normal(await notices.text());
}

/** The npm packages the build lists as served. */
export async function npmPackages(): Promise<NpmPackage[]> {
  const lines = (await readFile(NPM_PACKAGES, "utf8")).split("\n").filter((line) => line.trim() !== "");
  if (lines.length === 0) {
    throw new Error(`${NPM_PACKAGES} lists no package`);
  }
  return await Promise.all(lines.map(npmPackage));
}

/** The name and version of each package a licence banner in the site's JavaScript or CSS names. */
export async function bannered(): Promise<string[]> {
  const files = (await readdir(SITE, { recursive: true })).filter((file) => CODE_FILE.test(file));
  const code = await Promise.all(files.map((file) => readFile(join(SITE, file), "utf8")));
  return code.flatMap((text) =>
    [...text.matchAll(BANNER)].map(({ groups }) => `${groups?.["name"]} ${groups?.["version"]}`),
  );
}

/** Each of `items` not in `among`, sorted. */
export function absent(items: readonly string[], among: readonly string[]): string[] {
  const found = new Set(among);
  return [...new Set(items)].filter((item) => !found.has(item)).toSorted((a, b) => a.localeCompare(b, "en"));
}

/** Each crate in the site's WebAssembly module but workspace members, and the standard library, with versions. */
export async function servedCrates(): Promise<string[]> {
  const [tree, rustc] = await Promise.all([
    run("cargo", [
      "tree",
      "--locked",
      "--offline",
      "-e",
      "normal,no-proc-macro",
      "--prefix",
      "none",
      "-p",
      "starlightpdf-javascript",
      "--target",
      "wasm32-unknown-unknown",
      "--no-default-features",
    ]),
    run("rustc", ["--version"]),
  ]);
  const crates = new Set(
    tree.split("\n").flatMap((line) => {
      const { name, version } = CRATE.exec(line)?.groups ?? {};
      if (name === undefined || version === undefined) {
        return [];
      }
      return [`${name} ${version}`];
    }),
  );
  return [...crates, `Rust standard library ${rustc.split(" ")[1] ?? ""}`];
}

/** The name and version of each component normalised `notices` lists, before the licence texts. */
export function components(notices: string): string[] {
  const end = notices.indexOf(RULE);
  if (end < 0) {
    throw new Error("the notices have no licence texts");
  }
  return notices
    .slice(0, end)
    .split("\n")
    .flatMap((line) => {
      const { component } = COMPONENT.exec(line)?.groups ?? {};
      return component ?? [];
    });
}
