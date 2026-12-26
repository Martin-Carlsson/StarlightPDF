// Runs `add_font` cases, and reads the fonts of a saved file.
import { missing } from "./render.mjs";
import {
  entry,
  find,
  hexBytes,
  kid,
  latin1,
  objectAt,
  parse,
  policyOf,
  resolve,
  same,
  streamBytes,
  text,
} from "../runner.mjs";

/**
 * @import { Environment, Obj } from "../runner.mjs"
 * @import { Api, Document, Font } from "../api.mts"
 */

/** The last object a file's fonts are looked for among. */
const LAST = 255;
/** How an OpenType file begins. */
const SFNT = ["\0\u{1}\0\0", "OTTO"].map(latin1);

/** `font`'s info as `BASE_FONT KIND embedded|external subset|whole`. @type {(font: Font) => Promise<string>} */
async function info(font) {
  const { baseFont, embedded, kind, subset } = await font.info();
  return `${baseFont} ${kind} ${embedded ? "embedded" : "external"} ${subset ? "subset" : "whole"}`;
}

/**
 * Adds the font file first in `args` and after each `then` to a new document, and gives each font's info, `;`-separated,
 * once all are added; without rendering every case passes when the first fails `CapabilityMissing`.
 * @type {(api: Api, environment: Environment, args: string[], expected: string) => Promise<string>}
 */
export async function addFont(api, environment, args, expected) {
  /** @type {string[][]} */
  const added = [[]];
  for (const arg of args) {
    if (arg === "then") {
      added.push([]);
    } else {
      added.at(-1)?.push(arg);
    }
  }
  const limits = ["decoded_limit", "memory_budget"];
  const options = added.map(([, ...rest]) => parse(rest, new Set([...limits, "whole"]), []));
  const policy = parse(
    added.flatMap(([, ...rest]) => rest.filter((arg) => arg !== "whole")),
    new Set(limits),
    [],
  );
  /** @type {Document} */
  let document;
  try {
    document = await api.Document.create(await policyOf(api, policy));
  } catch (error) {
    throw new Error(`${error instanceof api.PdfError ? error.code : String(error)} before the font`);
  }
  const adding = async () => {
    const fonts = [];
    for (const [at, [path]] of added.entries()) {
      if (path === undefined) {
        throw new Error("takes a path");
      }
      const source = await api.Source.fromBytes(await environment.bytes(path));
      fonts.push(await document.addFont(source, { whole: options[at]?.has("whole") ?? false }));
    }
    return Promise.all(fonts.map(info));
  };
  if (!(await api.capabilities()).includes("Rendering")) {
    return missing(api, adding(), expected);
  }
  return (await adding()).join(";");
}

/** The one font the resources of page `index` name. @type {(document: Document, index: number) => Promise<Obj>} */
async function named(document, index) {
  const resources = await resolve(document, entry(await kid(document, index), "Resources"));
  const fonts = await resolve(document, entry(resources, "Font"));
  if (!("dict" in fonts) || fonts.dict.size !== 1) {
    throw new Error("not one font");
  }
  return resolve(document, [...fonts.dict.values()][0]);
}

/** What `path`, keys and indices, reaches from `start`, if anything. @type {(document: Document, start: Obj, path: string) => Promise<Obj | undefined>} */
async function walked(document, start, path) {
  let value = start;
  for (const step of path.split("/")) {
    const found = "array" in value ? (/^\d+$/u.test(step) ? value.array[Number(step)] : undefined) : entry(value, step);
    if (found === undefined) {
      return undefined;
    }
    value = await resolve(document, found);
  }
  return value;
}

/** The `values` at `paths` of the one font page `index` names. @type {(document: Document, index: number, paths: string) => Promise<string>} */
export async function entries(document, index, paths) {
  return values(document, await named(document, index), paths);
}

/**
 * The values at `paths`, a comma list, from `start`, space-separated: `none` where nothing is, `dictionary` for one or a
 * stream, else the syntax, a subset tag (ISO 32000-2:2020, 9.9.2) as `TAG+`; two tags that differ are a fault.
 * @type {(document: Document, start: Obj, paths: string) => Promise<string>}
 */
export async function values(document, start, paths) {
  const tags = new Set();
  const shown = [];
  for (const path of paths.split(",")) {
    const value = await walked(document, start, path);
    if (value === undefined) {
      shown.push("none");
    } else if ("dict" in value) {
      shown.push("dictionary");
    } else if ("array" in value) {
      shown.push(`[${value.array.map(text).join(" ")}]`);
    } else {
      const token = text(value);
      const [, tag, name] = /^([A-Z]{6})\+(.*)$/su.exec(token) ?? [];
      if (tag !== undefined) {
        tags.add(tag);
      }
      shown.push(tag === undefined ? token : `TAG+${name}`);
    }
  }
  if (tags.size > 1) {
    throw new Error(`subset tags differ: ${[...tags].join(" ")}`);
  }
  return shown.join(" ");
}

/**
 * The fonts of `document` but CIDFonts, which may be direct, the font descriptors and the programs, as `sfnt`, sorted,
 * or `none`.
 * @type {(api: Api, document: Document) => Promise<string>}
 */
export async function held(api, document) {
  const found = [];
  for (let number = 1; number <= LAST; number += 1) {
    const id = { generation: 0, number };
    const value = await objectAt(document, id);
    const type = entry(value, "Type");
    const name = type === undefined ? "" : text(type);
    if (name === "Font") {
      const subtype = text(entry(value, "Subtype"));
      if (!subtype.startsWith("CIDFont")) {
        found.push(subtype);
      }
    } else if (name === "FontDescriptor") {
      found.push(name);
    } else {
      try {
        const data = await streamBytes(api, document, id, true);
        if (SFNT.some((start) => same(data.subarray(0, start.length), start))) {
          found.push("sfnt");
        }
      } catch (error) {
        // No stream.
        if (!(error instanceof api.PdfError && error.code === "InvalidArgument")) {
          throw error;
        }
      }
    }
  }
  return found.length === 0 ? "none" : found.sort().join(" ");
}

/** The byte strings of the comma list `value`, in hexadecimal. @type {(value: string) => Uint8Array[]} */
export function finds(value) {
  return value.split(",").map((part) => hexBytes(part, false));
}

/**
 * Whether the program of the one font page `index` names, a Type 0 font, holds each of `wanted`: `present` or `absent`,
 * space-separated.
 * @type {(api: Api, document: Document, index: number, wanted: Uint8Array[]) => Promise<string>}
 */
export async function program(api, document, index, wanted) {
  const path = "DescendantFonts/0/FontDescriptor";
  const descriptor = await resolve(document, await walked(document, await named(document, index), path));
  const file = entry(descriptor, "FontFile2") ?? entry(descriptor, "FontFile3");
  if (file === undefined || !("ref" in file)) {
    throw new Error("the font has no program");
  }
  const data = await streamBytes(api, document, file.ref, true);
  return wanted.map((bytes) => (find(data, bytes, 0) >= 0 ? "present" : "absent")).join(" ");
}
