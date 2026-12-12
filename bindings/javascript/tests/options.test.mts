// Option records: the binding's one table per record against the core's fields.
import { deepEqual, ok } from "node:assert/strict";
import { readdir, readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { ROOT } from "./harness.mts";

/** Core fields the binding does not take, by record. */
const NOT_TAKEN = new Map([
  ["AddAnnotationOptions", ["author", "contents", "icon", "line_ending", "name", "opacity", "path", "popup", "target"]],
  ["OpenOptions", ["private_key"]],
  ["ReadAtSourceOptions", ["forward_only"]],
  [
    "ResourcePolicyOptions",
    ["cache_limit", "concurrency", "memory_budget", "temporary_directory", "temporary_quota", "work_limit"],
  ],
  ["SplitOptions", ["level", "max_bytes"]],
]);

/** The index of the bracket closing the one at `start` of `text`. */
function closing(text: string, start: number): number {
  let depth = 0;
  for (let at = start; at < text.length; at += 1) {
    const character = text[at] ?? "";
    if ("([{".includes(character)) {
      depth += 1;
    } else if (")]}".includes(character)) {
      depth -= 1;
      if (depth === 0) {
        return at;
      }
    }
  }
  throw new Error(`no bracket closes the one at ${start}`);
}

/** The field names of the table `body`, its braces' inside: each entry's `name:` before its value. */
function fields(body: string): string[] {
  const entries = [""];
  let depth = 0;
  for (const character of body) {
    if ("([{".includes(character)) {
      depth += 1;
    } else if (")]}".includes(character)) {
      depth -= 1;
    }
    if (character === "," && depth === 0) {
      entries.push("");
    } else {
      entries[entries.length - 1] += character;
    }
  }
  return entries.flatMap((entry) => /^(\w+):(?!:)/u.exec(entry.trim())?.[1] ?? []);
}

/** Each core option record's fields. */
async function core(): Promise<Map<string, string[]>> {
  const dir = join(ROOT, "core", "src");
  const records = new Map<string, string[]>();
  for (const file of (await readdir(dir, { recursive: true })).filter((name) => name.endsWith(".rs")).sort()) {
    const text = await readFile(join(dir, file), "utf8");
    for (const found of text.matchAll(/^pub struct (\w+Options)\s*([;{])/gmu)) {
      const end = found.index + found[0].length;
      const body = found[2] === "{" ? text.slice(end, closing(text, end - 1)) : "";
      records.set(
        found[1] ?? "",
        [...body.matchAll(/^\s*pub (\w+):/gmu)].map(([, name = ""]) => name),
      );
    }
  }
  return records;
}

/** Each record the binding builds and the fields its table sets: none for one built at its defaults. */
async function built(): Promise<Map<string, string[]>> {
  const text = await readFile(join(ROOT, "bindings", "javascript", "src", "lib.rs"), "utf8");
  ok(!/let mut \w+ = [\w:]*Options::default\(\)/u.test(text), "a record set by hand, not by table");
  const records = new Map<string, string[]>();
  for (const found of text.matchAll(/\b(?:record|options)!\([^{;]*?\b(\w+Options) \{/gu)) {
    const opened = found.index + found[0].length - 1;
    ok(!records.has(found[1] ?? ""), `${found[1]} has two tables`);
    records.set(found[1] ?? "", fields(text.slice(opened + 1, closing(text, opened))));
  }
  for (const [, name = ""] of text.matchAll(/\b(\w+Options)::default\(\)/gu)) {
    if (!records.has(name)) {
      records.set(name, []);
    }
  }
  return records;
}

/** `name` in camel case. */
function camel(name: string): string {
  return name.replace(/_(\w)/gu, (_match, letter: string) => letter.toUpperCase());
}

test("each record takes every core field or names it, so a field the core adds fails here until it does", async () => {
  const fieldsOf = await core();
  const records = await built();
  ok(records.size > 0);
  for (const [record, taken] of records) {
    const expected = fieldsOf.get(record);
    ok(expected !== undefined, `${record} is no core record`);
    deepEqual([record, [...taken, ...(NOT_TAKEN.get(record) ?? [])].sort()], [record, [...expected].sort()]);
  }
  for (const record of NOT_TAKEN.keys()) {
    ok(records.has(record), record);
  }
});

test("each options interface the package declares lists its table's fields in camel case", async () => {
  const declared = await readFile(join(ROOT, "bindings", "javascript", "lib", "index.ts"), "utf8");
  const records = await built();
  let compared = 0;
  for (const found of declared.matchAll(/^export interface (\w+Options) \{([^}]*)\}/gmu)) {
    const [, name = "", body = ""] = found;
    const listed = [...body.matchAll(/^\s*readonly (\w+)\?:/gmu)].map(([, key = ""]) => key).sort();
    deepEqual([name, listed], [name, (records.get(name) ?? []).map(camel).sort()]);
    compared += 1;
  }
  ok(compared > 0);
});
