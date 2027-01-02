// Runs `fields_*` cases: form fields listed, read, filled, deleted, inserted, split, saved and read back (ISO 32000-2:2020, 12.7).
import { add } from "./insert.mjs";
import { decode } from "./decode.mjs";
import { foundText, listing } from "./redact.mjs";
import { PIXELS, matched, missing } from "./render.mjs";
import {
  U32,
  decimal,
  entry,
  integer,
  open,
  parse,
  picked,
  reopen,
  resolve,
  rounded,
  sourceOf,
  stringBytes,
  twice,
} from "../runner.mjs";

/**
 * @import { Api, Document, Field, FieldInfo } from "../api.mts"
 * @import { Environment, Obj } from "../runner.mjs"
 * @typedef {{ annotations: number } | { count: true } | { from: true } | { holds: string } | { names: true } | { object: string } | { render: number } | { show: string[] } | { warnings: true }} Read
 * @typedef {{ delete: string } | { insert: Map<string, string> } | { part: Map<string, string> } | { saved: true } | { set: [string, string] } | { stale: "delete" | "info" }} Step
 */

/** Most fields a case lists: past them the library missed a cycle. */
const MOST = 10_000;

/** Deepest chain of references an object read follows. */
const NESTING = 8;

/** What follows a `from=`, up to its `=`. */
const INSERTING = ["allow_loss", "index=", "pages="];

/** What follows a `by=`, up to its `=`. */
const SPLITTING = ["allow_loss", "count=", "part=", "starts="];

/** Each `show=` property. */
const PROPERTIES = [
  "kind",
  "value",
  "choices",
  "read_only",
  "required",
  "tooltip",
  "calculation_script",
  "format_script",
  "validation_script",
  "page",
  "rect",
];

/** A text string's bytes after a UTF-16BE or UTF-8 byte order mark (ISO 32000-2:2020, 7.9.2.2). */
const MARKS = /** @type {const} */ ([
  [[0xfe, 0xff], "utf-16be"],
  [[0xef, 0xbb, 0xbf], "utf-8"],
]);

/** `value` with `\n` as a line feed, `\r` a carriage return and `\\` a backslash; another escape fails. @type {(value: string) => string} */
function unescaped(value) {
  return value.replace(/\\(.?)/gsu, (_match, /** @type {string} */ escape) => {
    if (escape === "n") {
      return "\n";
    }
    if (escape === "r") {
      return "\r";
    }
    if (escape === "\\") {
      return "\\";
    }
    throw new Error(`bad escape in '${value}'`);
  });
}

/** `text` with each backslash doubled and each line feed as `\n`. @type {(text: string) => string} */
function escaped(text) {
  return text.replaceAll("\\", "\\\\").replaceAll("\n", "\\n");
}

/**
 * `bytes` as a text string: UTF-16BE or UTF-8 after its byte order mark, else `PDFDocEncoding` as far as it matches
 * ISO Latin-1 (ISO 32000-2:2020, 7.9.2.2); bytes that do not decode fail.
 * @type {(bytes: Uint8Array) => string}
 */
function decodedText(bytes) {
  for (const [mark, encoding] of MARKS) {
    if (mark.every((byte, at) => bytes[at] === byte)) {
      return new TextDecoder(encoding, { fatal: true, ignoreBOM: true }).decode(bytes.subarray(mark.length));
    }
  }
  return Array.from(bytes, (byte) => {
    if (![0x09, 0x0a, 0x0d].includes(byte) && !(byte >= 0x20 && byte <= 0x7e) && !(byte >= 0xa1 && byte !== 0xad)) {
      throw new Error(`cannot decode the text string ${Array.from(bytes).join(",")}`);
    }
    return String.fromCharCode(byte);
  }).join("");
}

/** The keys and values of the `from=` or `by=` at `at` in `args` and what follows it, and where that ends. @type {(args: string[], at: number) => [Map<string, string>, number]} */
function grouped(args, at) {
  const inserting = args[at]?.startsWith("from=") === true;
  const keys = inserting ? INSERTING : SPLITTING;
  let end = at + 1;
  while (keys.includes(/^[^=]*=?/u.exec(args[end] ?? "")?.[0] ?? "")) {
    end += 1;
  }
  const first = inserting ? "from" : "by";
  const takes = new Set([first, ...keys.map((key) => key.replace("=", ""))]);
  return [parse(args.slice(at, end), takes, inserting ? [first] : [first, "part"]), end];
}

/** The steps and read `args` give, the open options going to `given`. @type {(args: string[], given: Map<string, string>) => [Step[], Read]} */
function parsed(args, given) {
  /** @type {Step[]} */
  const steps = [];
  /** @type {Read | undefined} */
  let read;
  let next = 0;
  while (next < args.length) {
    const arg = args[next] ?? "";
    const bad = new Error(`bad argument '${arg}'`);
    if (read !== undefined) {
      throw bad;
    }
    const at = arg.indexOf("=");
    const [key, value] = at === -1 ? [arg, undefined] : [arg.slice(0, at), arg.slice(at + 1)];
    if ((key === "from" || key === "by") && value !== undefined) {
      const [given, end] = grouped(args, next);
      steps.push(key === "from" ? { insert: given } : { part: given });
      next = end;
      continue;
    }
    next += 1;
    if (key === "strict" && value === undefined && !given.has("strict")) {
      given.set("strict", "");
    } else if (key === "depth_limit" && value !== undefined) {
      given.set(key, String(integer(value, U32)));
    } else if (key === "set" && value?.includes("=") === true) {
      const split = value.indexOf("=");
      steps.push({ set: [value.slice(0, split), unescaped(value.slice(split + 1))] });
    } else if (key === "delete" && value !== undefined) {
      steps.push({ delete: value });
    } else if (key === "stale" && (value === "info" || value === "delete")) {
      steps.push({ stale: value });
    } else if (key === "saved" && value === undefined) {
      steps.push({ saved: true });
    } else if (key === "count" && value === undefined) {
      read = { count: true };
    } else if (key === "warnings" && value === undefined) {
      read = { warnings: true };
    } else if (key === "warnings" && value === "from") {
      read = { from: true };
    } else if (key === "holds" && value !== undefined && value !== "") {
      read = { holds: value };
    } else if (key === "show" && value !== undefined && value.split(",").every((name) => PROPERTIES.includes(name))) {
      read = { show: value.split(",") };
    } else if (key === "object" && value !== undefined && value !== "") {
      read = { object: value };
    } else if (key === "annotations" && value !== undefined) {
      read = { annotations: integer(value, U32) };
    } else if (key === "render" && value !== undefined) {
      read = { render: integer(value, U32) };
    } else {
      throw bad;
    }
  }
  return [steps, read ?? { names: true }];
}

/**
 * Runs the steps after the path first in `args` on its file and gives the read they end with. A failed `set=` gives its
 * code, followed by ` changed` when it changed `hasChanges` or the field's info. Without rendering, a `set=` on a text,
 * dropdown or list field and a `render=` must fail `CapabilityMissing`, and then give `expected`.
 * @param {Api} api
 * @param {Environment} environment
 * @param {boolean} file
 * @param {string[]} args
 * @param {string} expected
 * @returns {Promise<string>}
 */
export async function fields(api, environment, file, args, expected) {
  const [path, ...rest] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  /** @type {Map<string, string>} */
  const given = new Map();
  const [steps, read] = parsed(rest, given);
  const made = await sourceOf(api, environment, file, path);
  if (typeof made === "string") {
    return made;
  }
  const capable = (await api.capabilities()).includes("Rendering");
  let document = await open(api, made, given);
  /** @type {Field | undefined} */
  let deleted;
  /** @type {Document | undefined} */
  let inserted;
  for (const step of steps) {
    if ("set" in step) {
      const [name, value] = step.set;
      const field = await find(document, name);
      const before = await field.info();
      const changed = await document.hasChanges();
      const attempt = field.setValue({ value });
      if (["Text", "Dropdown", "List"].includes(before.kind) && !capable) {
        return missing(api, attempt, expected);
      }
      try {
        await attempt;
      } catch (error) {
        if (
          error instanceof api.PdfError &&
          ((await document.hasChanges()) !== changed || !same(await field.info(), before))
        ) {
          return `${error.code} changed`;
        }
        throw error;
      }
    } else if ("delete" in step) {
      const field = await find(document, step.delete);
      await field.delete();
      deleted = field;
    } else if ("stale" in step) {
      if (deleted === undefined) {
        throw new Error("stale= before any delete=");
      }
      await (step.stale === "delete" ? deleted.delete() : deleted.info());
    } else if ("insert" in step) {
      const origin = step.insert.get("from") ?? "";
      if (origin === "itself") {
        inserted = undefined;
      } else {
        const other = await sourceOf(api, environment, file, origin);
        if (typeof other === "string") {
          return other;
        }
        inserted = await open(api, other, given);
      }
      await add(api, document, inserted ?? document, step.insert);
    } else if ("part" in step) {
      document = await picked(document, step.part);
    } else {
      document = await reopen(api, await twice(api, document, new Map(), given), given);
    }
  }
  if ("annotations" in read) {
    return (await listing(document, read.annotations))[0];
  }
  if ("from" in read) {
    if (inserted === undefined) {
      throw new Error("warnings=from without a from= but itself");
    }
    return warned(inserted);
  }
  if ("holds" in read) {
    return foundText(await twice(api, document, new Map(), given), new TextEncoder().encode(read.holds));
  }
  if ("object" in read) {
    return object(document, read.object);
  }
  if ("render" in read) {
    return rendered(api, document, read.render, expected, capable);
  }
  return listed(document, read);
}

/** Whether `first` and `second` hold the same properties. @type {(first: FieldInfo, second: FieldInfo) => boolean} */
function same(first, second) {
  const keys = /** @type {(keyof FieldInfo)[]} */ (Object.keys(first));
  return (
    keys.length === Object.keys(second).length &&
    keys.every((key) => JSON.stringify(first[key]) === JSON.stringify(second[key]))
  );
}

/** The first field of `document` named `name`. @type {(document: Document, name: string) => Promise<Field>} */
async function find(document, name) {
  let count = 0;
  for await (const field of document.fields()) {
    if ((await field.info()).name === name) {
      return field;
    }
    count += 1;
    if (count >= MOST) {
      break;
    }
  }
  throw new Error(`no field ${name}`);
}

/** Each field of `document` by name, or as `show=` says, ` | `-joined, `-` for none; with `count`, how many; with `warnings`, the clauses of the warnings reading them gives. @type {(document: Document, read: Read) => Promise<string>} */
async function listed(document, read) {
  /** @type {string[]} */
  const found = [];
  let count = 0;
  for await (const field of document.fields()) {
    count += 1;
    if (count > MOST) {
      throw new Error(`more than ${MOST} fields`);
    }
    if ("names" in read) {
      found.push((await field.info()).name);
    } else if ("show" in read) {
      found.push(properties(await field.info(), read.show));
    } else if ("warnings" in read) {
      await field.info();
    }
  }
  if ("warnings" in read) {
    return warned(document);
  }
  return "count" in read ? String(count) : found.join(" | ") || "-";
}

/** The clauses of the warnings of `document`, `;`-joined; `none` for none. @type {(document: Document) => Promise<string>} */
async function warned(document) {
  const clauses = [];
  for await (const warning of document.warnings()) {
    clauses.push(warning.clause);
  }
  return clauses.join(";") || "none";
}

/** `info`'s name, then ` <property>=<value>` for each of `shown`. @type {(info: FieldInfo, shown: string[]) => string} */
function properties(info, shown) {
  /** @type {Record<string, string>} */
  const values = {
    calculation_script: escaped(info.calculationScript),
    choices: info.choices.map(escaped).join(";"),
    format_script: escaped(info.formatScript),
    kind: info.kind,
    page: info.page === null ? "-" : String(info.page),
    read_only: String(info.readOnly),
    rect: [info.x, info.y, info.width, info.height].map(rounded).join(","),
    required: String(info.required),
    tooltip: escaped(info.tooltip),
    validation_script: escaped(info.validationScript),
    value: escaped(info.value),
  };
  return [info.name, ...shown.map((property) => `${property}=${values[property] ?? ""}`)].join(" ");
}

/**
 * What `path`, `/`-separated keys and indices, reaches from the catalog of `document`, as `displayed` shows it; `null`
 * past a missing last key (ISO 32000-2:2020, 7.3.9).
 * @type {(document: Document, path: string) => Promise<string>}
 */
async function object(document, path) {
  /** @type {Obj | undefined} */
  let value = { ref: await document.catalog() };
  const steps = path.split("/");
  for (const [at, step] of steps.entries()) {
    const held = await resolve(document, value);
    value = "array" in held ? (/^\d+$/u.test(step) ? held.array[Number(step)] : undefined) : entry(held, step);
    if (value === undefined) {
      if (at < steps.length - 1) {
        throw new Error(`path ${path} misses ${step}`);
      }
      return "null";
    }
  }
  return displayed(document, value, 0);
}

/**
 * `value` as an `object=` read shows it: a reference as what it refers to, `[item …]`, `<<T>>` with a dictionary's `T`
 * as text if any, `/Name`, a string as `(text)`, a number's shortest decimal, else its token.
 * @type {(document: Document, value: Obj, depth: number) => Promise<string>}
 */
async function displayed(document, value, depth) {
  if (depth > NESTING) {
    throw new Error("objects nest too deep");
  }
  if ("ref" in value) {
    return displayed(document, await resolve(document, value), depth + 1);
  }
  if ("array" in value) {
    const shown = [];
    for (const item of value.array) {
      shown.push(await displayed(document, item, depth + 1));
    }
    return `[${shown.join(" ")}]`;
  }
  if ("dict" in value) {
    const title = entry(value, "T");
    return `<<${title === undefined ? "" : await textOf(document, title)}>>`;
  }
  if ("name" in value) {
    return `/${value.name}`;
  }
  if (/^[(<]/u.test(value.other)) {
    return `(${escaped(decodedText(stringBytes(value.other)))})`;
  }
  return /^[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)$/u.test(value.other) ? decimal(Number(value.other)) : value.other;
}

/** The text string `value` is, resolved. @type {(document: Document, value: Obj) => Promise<string>} */
async function textOf(document, value) {
  const held = await resolve(document, value);
  if (!("other" in held) || !/^[(<]/u.test(held.other)) {
    throw new Error("a T that is no string");
  }
  return decodedText(stringBytes(held.other));
}

/**
 * Page `index` of `document` rendered, its size and, of the pixels `expected` names, each one's token or true colour;
 * without rendering, `expected` once the render fails `CapabilityMissing`.
 * @type {(api: Api, document: Document, index: number, expected: string, capable: boolean) => Promise<string>}
 */
async function rendered(api, document, index, expected, capable) {
  const code = /^[A-Za-z]+$/u.test(expected);
  if (!code && !PIXELS.test(expected)) {
    throw new Error(`bad expected value '${expected}'`);
  }
  const shown = await document.page({ index });
  const sink = await api.Sink.inMemory();
  const drawing = shown.render(sink, null, {});
  if (!capable) {
    return missing(api, drawing, expected);
  }
  await drawing;
  const image = await decode(await sink.takeBytes());
  const tokens = code ? [] : expected.split(" ").slice(1);
  return [`${image.width}x${image.height}`, ...tokens.map((token) => matched(image, token))].join(" ");
}
