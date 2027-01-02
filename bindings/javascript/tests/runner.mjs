// Runs the conformance suite (tests/conformance/*.tsv) through the package, in Node.js or a browser.
import { inflate } from "./conformance/decode.mjs";
import { unlzw } from "./conformance/lzw.mjs";
import { sfntChecksums } from "./conformance/sfnt.mjs";
import { layout, needsRendering, size, update, withoutRendering } from "./conformance/optimize.mjs";
import { rendered, withinRender } from "./conformance/render.mjs";
import { annotate, redact } from "./conformance/redact.mjs";
import { annotation } from "./conformance/annotation.mjs";
import { insertPages } from "./conformance/insert.mjs";
import { blocks } from "./conformance/blocks.mjs";
import { convertTo } from "./conformance/convert.mjs";
import { bookmarks } from "./conformance/bookmarks.mjs";
import { addFont } from "./conformance/fonts.mjs";
import { fields } from "./conformance/forms.mjs";
import { form, frames } from "./conformance/images.mjs";
import { attempt, draw, number, read as readDrawn, stamp } from "./conformance/draw.mjs";
import { editText } from "./conformance/edit.mjs";
import { replaceText } from "./conformance/replace.mjs";
import { search } from "./conformance/search.mjs";
import { sign } from "./conformance/sign.mjs";
import { signatures } from "./conformance/signatures.mjs";
import { spans } from "./conformance/text.mjs";

/**
 * @import { Api, Boundary, Deviation, Document, DrawImageOptions, ImposeOptions, InfoDictionary, ObjectId, Page, PdfError, Progress, ResourcePolicy, SaveOptions, SaveReport, Sink, Source, SplitOptions } from "./api.mts"
 * @typedef {object} Environment Where case files come from and case positions go.
 * @property {(path: string) => Promise<Uint8Array>} bytes The bytes of the file at `path`.
 * @property {(path: string) => Promise<Source | string>} file A source over the file at `path`, or the outcome.
 * @property {(position: string) => Promise<void>} announce Prints `position` before its case runs.
 * @property {(line: string) => Promise<void>} [digest] Takes each line of a `save.tsv` save's SHA-256; without it none is made.
 * @typedef {{ fields?: [operation: string, args: string[], expected: string], index: number, position: string }} Case A case, by its index among those chosen; malformed without `fields`.
 * @typedef {[index: number, line: string]} Failure A line on the case at `index`.
 * @typedef {(api: Api, document: Document, given: Map<string, string>, close: () => Promise<void>) => Promise<string>} Read
 * @typedef {{ needs: string[], read: Read, takes: string[] }} Family
 * @typedef {{ high: number, left: number, low: number, right: number }} Area An axis-aligned area between two x and two y.
 * @typedef {{ name: string } | { ref: ObjectId } | { dict: Map<string, Obj> } | { array: Obj[] } | { other: string }} Obj
 */

/** Each limit's argument and option name. @type {[string, string][]} */
const LIMITS = [
  ["cache_limit", "cacheLimit"],
  ["decoded_limit", "decodedLimit"],
  ["depth_limit", "depthLimit"],
  ["memory_budget", "memoryBudget"],
  ["object_limit", "objectLimit"],
  ["warning_limit", "warningLimit"],
];
/** The keys every operation that opens a file takes. */
export const OPEN = new Set(["cmaps", "password", "strict", ...LIMITS.map(([key]) => key)]);
/** Where `open` reads `cmaps=` files: the environment `run` runs in. @type {Environment | undefined} */
let files;
/** The keys without a value. */
const FLAGS = new Set([
  "allow_loss",
  "break_signatures",
  "cancel",
  "case_sensitive",
  "closed",
  "counted",
  "decode",
  "details",
  "filter",
  "ignore_orientation",
  "imposed",
  "inflate",
  "popup",
  "reading_order",
  "regex",
  "saved",
  "sfnt_checksums",
  "sha256",
  "strict",
  "unlzw",
  "whole",
  "whole_words",
]);
/** Each `box=` value. */
const BOXES = ["Art", "Bleed", "Crop", "Media", "Trim"];
/** Each `by=` value. */
const SPLITS = ["Bookmarks", "Pages", "Ranges", "Size"];
/** Each `kind=` value of the impose options. */
const IMPOSITIONS = ["Booklet", "NUp", "Poster", "Tile"];
/** Each `cipher=` value. */
const CIPHERS = ["Aes128", "Aes256", "Rc4", "Unencrypted"];
/** Each `color_space=` value. */
const COLOR_SPACES = ["Cmyk", "Gray", "Rgb"];
/** Each `format=` value of `draw_image`. */
const FORMATS = ["Gif", "Jpeg", "Png", "Tiff"];
/** Each `mode=` value. */
const MODES = ["InPlace", "Incremental", "Rewrite"];
/** Each `optimizations=` item. */
const OPTIMIZATIONS = ["CompressStreams", "Deduplicate", "Linearize", "ObjectStreams", "SubsetFonts"];
/** Each `restrictions=` item. */
const PERMISSIONS = ["Annotate", "Assemble", "Copy", "Edit", "FillForms", "Print", "PrintHighQuality"];
/** Each `standards=` item. */
const STANDARDS = ["PdfA2B"];
/** Each `usage=` value. */
const USAGES = ["Display", "Print"];
/** The save options' keys, and `saved_password=`, which opens what was saved instead of `password=`. */
export const SAVE = [
  "allow_loss",
  "break_signatures",
  "cancel",
  "cipher",
  "color_space",
  "image_quality",
  "image_resolution",
  "mode",
  "optimizations",
  "owner_password",
  "recipients",
  "restrictions",
  "saved_password",
  "standards",
  "user_password",
  "version",
];
/** The split options' keys. */
export const SPLIT = ["allow_loss", "by", "count", "starts"];
/** The impose options' keys. */
export const IMPOSE = ["allow_loss", "columns", "kind", "margin", "rows", "sheet_height", "sheet_width"];
/** The grammar of the impose options' `kind=`, which `annotate` reads otherwise. @type {[string, (text: string) => unknown][]} */
export const IMPOSING = [["kind", oneOf(IMPOSITIONS)]];
/** The page edit keys: `rotate_by=I@D`, `scale_by=I@S`, `set_boundary=I@Kind@x,y,w,h`, `set_rotation=I@D`. */
export const EDITS = ["rotate_by", "scale_by", "set_boundary", "set_rotation"];
/** Where `parse` keeps the page edits, `key=value` in order, tab-separated; a key no case can give. */
const EDITED = "\tedits";
/** The keys `draw_image` takes. */
const DRAW = [
  ...EDITS,
  "decoded_limit",
  "draws",
  "format",
  "frame",
  "height",
  "ignore_orientation",
  "index",
  "mask",
  "on",
  "opacity",
  "page_height",
  "page_width",
  "read",
  "strict",
  "width",
  "x",
  "y",
];
/** Each `key=` of `info`. @type {(keyof InfoDictionary)[]} */
const INFO = ["author", "created", "creator", "keywords", "modified", "producer", "subject", "title"];
/** Each `read=` of `draw_image` and `image`. */
const IMAGE_READS = new Set([
  "bits",
  "color_space",
  "decode",
  "filter",
  "icc_sha256",
  "mask_raw_sha256",
  "mask_samples_sha256",
  "mask_size",
  "matrix",
  "raw_sha256",
  "samples_sha256",
  "size",
]);
/** The CTM relative to default user space where no `cm` is in effect. */
export const IDENTITY = [1, 0, 0, 1, 0, 0];
/** White-space and delimiter characters (ISO 32000-2:2020, 7.2.3). */
const [WHITE, DELIMITERS] = ["\0\t\n\f\r ", "()<>[]{}/%"];

/** The largest values of the core's `u8`, `u16` and `u32`. */
export const [U8, U16, U32] = [0xff, 0xffff, 0xffff_ffff];
/** The largest of the core's i32. */
const I32 = 0x7fff_ffff;

/**
 * An integer case value, `[0-9]+`, at most `most`: the largest the core's type for it holds, and 2^53 - 1, so that no
 * runner passes the core a value it cannot hold.
 * @type {(text: string | undefined, most?: number) => number}
 */
export function integer(text, most = Number.MAX_SAFE_INTEGER) {
  if (text === undefined || !/^[0-9]+$/u.test(text) || Number(text) > most) {
    throw new Error(`bad number '${text}'`);
  }
  return Number(text);
}

/** `integer` at most `most`. @type {(most: number) => (text: string) => number} */
function upTo(most) {
  return (text) => integer(text, most);
}

/**
 * A page edit's number: a decimal, optionally followed by `e` and an exponent `-?[0-9]+` within the core's i32, or
 * `inf`, `-inf` or `nan`.
 * @type {(text: string) => number}
 */
function editNumber(text) {
  const named = new Map([
    ["inf", Infinity],
    ["-inf", -Infinity],
    ["nan", NaN],
  ]).get(text);
  if (named !== undefined) {
    return named;
  }
  const match = /^-?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:e(-?)([0-9]+))?$/u.exec(text);
  if (match === null || Number(match[2] ?? "0") > I32 + (match[1] === "-" ? 1 : 0)) {
    throw new Error(`bad number '${text}'`);
  }
  return Number(text);
}

/**
 * The page edit `key=text`: its page index and the call making it. Degrees are `-?[0-9]+` within the core's i32 for
 * `rotate_by`, up to U16 for `set_rotation`; numbers are `editNumber`s.
 * @type {(key: string, text: string) => [number, (shown: Page) => Promise<void>]}
 */
function turn(key, text) {
  const at = text.indexOf("@");
  if (at < 0) {
    throw new Error(`bad page edit '${text}'`);
  }
  const index = integer(text.slice(0, at), U32);
  const rest = text.slice(at + 1);
  if (key === "set_rotation") {
    const degrees = integer(rest, U16);
    return [index, async (shown) => shown.setRotation({ degrees })];
  }
  if (key === "scale_by") {
    const scale = editNumber(rest);
    return [index, async (shown) => shown.scaleBy({ scale })];
  }
  if (key === "set_boundary") {
    const split = rest.indexOf("@");
    const values = rest
      .slice(split + 1)
      .split(",")
      .map(editNumber);
    if (split < 0 || values.length !== 4) {
      throw new Error(`bad page edit '${text}'`);
    }
    const kind = /** @type {Boundary} */ (oneOf(BOXES)(rest.slice(0, split)));
    const [x = 0, y = 0, width = 0, height = 0] = values;
    return [index, async (shown) => shown.setBoundary({ height, kind, width, x, y })];
  }
  const magnitude = rest.startsWith("-") ? rest.slice(1) : rest;
  const negative = magnitude !== rest;
  const value = integer(magnitude, negative ? I32 + 1 : I32);
  const degrees = negative ? -value : value;
  return [index, async (shown) => shown.rotateBy({ degrees })];
}

/**
 * Applies the page edits `given` holds in order; a failed one must change nothing, and after one that succeeds the
 * handle that made it must give the id a new handle of its page gives.
 * @type {(api: Api, document: Document, given: Map<string, string>) => Promise<void>}
 */
export async function turned(api, document, given) {
  for (const edit of given.get(EDITED)?.split("\t") ?? []) {
    const equals = edit.indexOf("=");
    const [index, make] = turn(edit.slice(0, equals), edit.slice(equals + 1));
    const before = await document.hasChanges();
    const shown = await document.page({ index });
    try {
      await make(shown);
    } catch (error) {
      if (error instanceof api.PdfError && (await document.hasChanges()) !== before) {
        throw new Error(`failing with ${error.code}, the edit changed the document`);
      }
      throw error;
    }
    const [made, again] = [await shown.id(), await (await document.page({ index })).id()];
    if (made.number !== again.number || made.generation !== again.generation) {
      throw new Error("the edit left its page another object");
    }
  }
}

/** A real case value, `-?([0-9]+(\.[0-9]*)?|\.[0-9]+)`. @type {(text: string | undefined) => number} */
export function real(text) {
  if (text === undefined || !/^-?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)$/u.test(text) || !Number.isFinite(Number(text))) {
    throw new Error(`bad number '${text}'`);
  }
  return Number(text);
}

/** A real case value as `real` reads it, or `inf`, `-inf` or `nan`. @type {(text: string | undefined) => number} */
function extended(text) {
  const named = new Map([
    ["inf", Infinity],
    ["-inf", -Infinity],
    ["nan", Number.NaN],
  ]);
  return named.get(text ?? "") ?? real(text);
}

/**
 * The items of `text` split at `separator`, each read by `item`; none for empty text when `empty`.
 * @template T
 * @param {(text: string) => T} item
 * @param {string} separator
 * @param {boolean} empty
 * @returns {(text: string) => T[]}
 */
export function listOf(item, separator, empty) {
  return (text) => (empty && text === "" ? [] : text.split(separator).map((part) => item(part)));
}

/** The name and path of `NAME@path`. @type {(text: string) => [string, string]} */
function supplied(text) {
  const at = text.indexOf("@");
  if (at < 0) {
    throw new Error(`bad pair '${text}'`);
  }
  return [text.slice(0, at), text.slice(at + 1)];
}

/** `text`, failing unless `names` holds it. @type {(names: readonly string[]) => (text: string) => string} */
export function oneOf(names) {
  return (text) => {
    if (!names.includes(text)) {
      throw new Error(`bad name '${text}'`);
    }
    return text;
  };
}

/** `[WxH][@I]`: a blank page's options (`insert_blank_page`, `create`). @type {(text: string) => { height?: number, index?: number, width?: number }} */
function sheet(text) {
  const match = /^(?:([^x@]+)x([^@]+))?(?:@(.*))?$/u.exec(text);
  if (match === null) {
    throw new Error(`bad page '${text}'`);
  }
  const [, width, height, index] = match;
  return {
    ...(width === undefined ? {} : { height: real(height), width: real(width) }),
    ...(index === undefined ? {} : { index: integer(index, U32) }),
  };
}

/** `M.m`. @type {(text: string) => [number, number]} */
function version(text) {
  const [major, minor, ...rest] = text.split(".");
  if (rest.length > 0) {
    throw new Error(`bad version '${text}'`);
  }
  return [integer(major, U8), integer(minor, U8)];
}

/** `value` as the shortest decimal that round-trips, without exponent; `-0` keeps its sign. @type {(value: number) => string} */
export function decimal(value) {
  const text = Object.is(value, -0) ? "-0" : String(value);
  const match = /^(-?)(\d)(?:\.(\d+))?e([+-]\d+)$/u.exec(text);
  if (match === null) {
    return text;
  }
  const [, sign = "", lead = "", rest = "", exponent = ""] = match;
  const point = 1 + Number(exponent);
  return point > 0 ? sign + (lead + rest).padEnd(point, "0") : `${sign}0.${"0".repeat(-point)}${lead}${rest}`;
}

/**
 * `value` rounded to 4 fraction digits, an exact tie to even as Rust's `{:.4}` and Python's `:.4f` do, trailing zeros
 * and point dropped, -0 as 0.
 * @type {(value: number) => string}
 */
export function rounded(value) {
  if (!Number.isFinite(value)) {
    return Number.isNaN(value) ? "NaN" : `${value < 0 ? "-" : ""}inf`;
  }
  // |value| is mantissa * 2^shift exactly (IEEE 754 binary64).
  const view = new DataView(new ArrayBuffer(8));
  view.setFloat64(0, Math.abs(value));
  const bits = view.getBigUint64(0);
  const exponent = Number(bits >> 52n);
  const fraction = bits & ((1n << 52n) - 1n);
  const mantissa = exponent === 0 ? fraction : fraction | (1n << 52n);
  const shift = Math.max(exponent, 1) - 1075;
  const scaled = mantissa * 10_000n;
  let whole = scaled << BigInt(Math.max(shift, 0));
  if (shift < 0) {
    const denominator = 1n << BigInt(-shift);
    whole = scaled / denominator;
    const rest = 2n * (scaled % denominator);
    if (rest > denominator || (rest === denominator && whole % 2n === 1n)) {
      whole += 1n;
    }
  }
  const digits = whole.toString().padStart(5, "0");
  const text = `${value < 0 ? "-" : ""}${digits.slice(0, -4)}.${digits.slice(-4)}`.replace(/\.?0+$/u, "");
  return text === "-0" ? "0" : text;
}

/** @type {(bytes: Uint8Array) => string} */
export function hex(bytes) {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** SHA-256 (FIPS 180-4) of `bytes` as lowercase hex. @type {(bytes: Uint8Array) => Promise<string>} */
export async function sha256(bytes) {
  return hex(new Uint8Array(await crypto.subtle.digest("SHA-256", new Uint8Array(bytes))));
}

/** The one object `id=` names. @type {(given: Map<string, string>) => ObjectId} */
function objectId(given) {
  const [id, ...rest] = objectIds(given);
  if (id === undefined || rest.length > 0) {
    throw new Error("takes one id=");
  }
  return id;
}

/** Each object of `id=`, a comma list, in order. @type {(given: Map<string, string>) => ObjectId[]} */
function objectIds(given) {
  return listOf(idOf, ",", false)(given.get("id") ?? "");
}

/** The object `id=` names or `path=` reaches. @type {Read} */
async function readObject(_api, document, given, close) {
  const path = given.get("path");
  if (given.has("id") === (path !== undefined)) {
    throw new Error("object takes id= or path=");
  }
  const id = path === undefined ? objectId(given) : await reached(document, path);
  await close();
  return document.object({ id });
}

/** The reference `path`, keys and indices from the catalog, reaches, through references to references (7.3.10) eight at most. @type {(document: Document, path: string) => Promise<ObjectId>} */
async function reached(document, path) {
  /** @type {Obj | undefined} */
  let value = { ref: await document.catalog() };
  for (const step of path.split("/")) {
    const held = await resolve(document, value);
    value = "array" in held ? (/^\d+$/u.test(step) ? held.array[Number(step)] : undefined) : entry(held, step);
    if (value === undefined) {
      throw new Error(`path ${path}: no ${step}`);
    }
  }
  if (!("ref" in value)) {
    throw new Error(`path ${path}: no reference at its end`);
  }
  let { ref } = value;
  for (let hop = 0; hop < 8; hop += 1) {
    const held = await objectAt(document, ref);
    if (!("ref" in held)) {
      break;
    }
    ref = held.ref;
  }
  return ref;
}

/** @type {(document: Document, given: Map<string, string>) => Promise<Page>} */
async function page(document, given) {
  if (given.has("counted")) {
    await document.pageCount();
  }
  return document.page({ index: integer(given.get("index")) });
}

/** The data of the stream `id`, through an in-memory sink. @type {(api: Api, document: Document, id: ObjectId, decode: boolean) => Promise<Uint8Array>} */
export async function streamBytes(api, document, id, decode) {
  const sink = await api.Sink.inMemory();
  await document.streamData(sink, { decode, id });
  return sink.takeBytes();
}

/** `rect` as `x y width height`. @type {(rect: { x: number, y: number, width: number, height: number }) => string} */
function rect(rect) {
  return [rect.x, rect.y, rect.width, rect.height].map(decimal).join(" ");
}

/**
 * What `stream_data` gives of the stream `id=` names or `path=` reaches: its `Filter` names with `filter`; else its
 * stored data, decoded by the library with `decode`, inflated by the runner with `inflate` (RFC 1950, RFC 1951) or
 * LZW-decoded by it with `unlzw` (ISO 32000-2:2020, 7.4.4.2), as hex, with `sha256` its SHA-256 as hex, with
 * `sfnt_checksums` whether its checksums balance, or with `find=` `present` or `absent` as it holds those bytes or not,
 * with `prefix=` as it begins with them.
 * @type {Read}
 */
async function streamed(api, document, given, close) {
  const path = given.get("path");
  if (given.has("id") === (path !== undefined)) {
    throw new Error("stream_data takes id= or path=");
  }
  const id = path === undefined ? objectId(given) : await reached(document, path);
  await close();
  const [decoding, inflating] = [given.has("decode"), given.has("inflate")];
  const ways = ["decode", "inflate", "unlzw"].filter((way) => given.has(way)).length;
  const reads = ["find", "prefix", "sha256"].filter((read) => given.has(read));
  if (given.has("filter")) {
    if (ways > 0 || reads.length > 0 || given.has("sfnt_checksums")) {
      throw new Error("filter reads no data");
    }
    return filters(entry(await objectAt(document, id), "Filter"));
  }
  if (ways > 1) {
    throw new Error("one of decode, inflate and unlzw");
  }
  const stored = await streamBytes(api, document, id, decoding);
  const data = inflating ? inflate([stored]) : given.has("unlzw") ? unlzw(stored) : stored;
  if (given.has("sfnt_checksums")) {
    if (reads.length > 0) {
      throw new Error("sfnt_checksums reads no other way");
    }
    return sfntChecksums(data);
  }
  if (reads.length > 1) {
    throw new Error("one of find, prefix and sha256");
  }
  if (given.has("sha256")) {
    return sha256(data);
  }
  const [read] = reads;
  if (read !== undefined) {
    const bytes = hexBytes(given.get(read) ?? "", false);
    const found =
      read === "find"
        ? find(data, bytes, 0) >= 0
        : data.length >= bytes.length && bytes.every((byte, index) => data[index] === byte);
    return found ? "present" : "absent";
  }
  return data.length === 0 ? "empty" : hex(data);
}

/** What `read=` gives of the image `name=` names on kid `index=` or `path=` reaches. @type {(api: Api, document: Document, given: Map<string, string>) => Promise<string>} */
export async function image(api, document, given) {
  const [read = "", name, path] = [given.get("read"), given.get("name"), given.get("path")];
  if (!IMAGE_READS.has(read)) {
    throw new Error(`image cannot read ${read}`);
  }
  if ((name === undefined) === (path === undefined)) {
    throw new Error("image takes name= or path=");
  }
  const id =
    path === undefined
      ? await xobject(document, await kid(document, integer(given.get("index") ?? "0")), name ?? "")
      : await reached(document, path);
  return imageValue(api, document, id, read, undefined);
}

/** Counts the pages and reads each object of `id=` and any stream data, in order, decoded with `decode`. @type {(api: Api, document: Document, given: Map<string, string>) => Promise<void>} */
async function touch(api, document, given) {
  await document.pageCount();
  for (const id of given.has("id") ? objectIds(given) : []) {
    await document.object({ id });
    try {
      await streamBytes(api, document, id, given.has("decode"));
    } catch (error) {
      if (!(error instanceof api.PdfError && error.code === "InvalidArgument")) {
        throw error;
      }
    }
  }
}

/** Per operation: the keys it takes, those it needs, and what it reads after open, calling `close` right before its read call. */
export const FAMILIES = new Map(
  /** @type {[string, Family][]} */ ([
    ["open", { needs: [], read: async () => "ok", takes: [] }],
    [
      "page_count",
      {
        needs: [],
        read: async (_api, document, _given, close) => {
          await close();
          return String(await document.pageCount());
        },
        takes: ["closed"],
      },
    ],
    [
      "catalog",
      {
        needs: [],
        read: async (_api, document, _given, close) => {
          await close();
          const id = await document.catalog();
          return `${id.number} ${id.generation}`;
        },
        takes: ["closed"],
      },
    ],
    [
      "version",
      {
        needs: [],
        read: async (_api, document, _given, close) => {
          await close();
          return (await document.version()).join(".");
        },
        takes: ["closed"],
      },
    ],
    [
      "has_changes",
      {
        needs: [],
        read: async (_api, document, _given, close) => {
          await close();
          return String(await document.hasChanges());
        },
        takes: ["closed", ...INFO.map((key) => `set_${key}`)],
      },
    ],
    [
      "close",
      {
        needs: [],
        read: async (_api, document, _given, close) => {
          await close();
          await document.close();
          return "ok";
        },
        takes: ["closed"],
      },
    ],
    ["object", { needs: [], read: readObject, takes: ["closed", "id", "path", ...EDITS] }],
    [
      "stream_data",
      {
        needs: [],
        read: streamed,
        takes: [
          "closed",
          "decode",
          "filter",
          "find",
          "id",
          "inflate",
          "path",
          "prefix",
          "sfnt_checksums",
          "sha256",
          "unlzw",
        ],
      },
    ],
    ["image", { needs: ["read"], read: image, takes: ["index", "name", "path", "read"] }],
    [
      "page",
      {
        needs: ["index"],
        read: async (_api, document, given, close) => {
          await close();
          await page(document, given);
          return "ok";
        },
        takes: ["closed", "counted", "index"],
      },
    ],
    [
      "boundary",
      {
        needs: ["box", "index"],
        read: async (_api, document, given, close) => {
          const shown = await page(document, given);
          await close();
          return rect(await shown.boundary({ kind: /** @type {Boundary} */ (given.get("box")) }));
        },
        takes: ["box", "closed", "counted", "index", ...EDITS],
      },
    ],
    [
      "rotation",
      {
        needs: ["index"],
        read: async (_api, document, given, close) => {
          const shown = await page(document, given);
          await close();
          return String(await shown.rotation());
        },
        takes: ["closed", "counted", "index", ...EDITS],
      },
    ],
    [
      "size",
      {
        needs: ["index"],
        read: async (_api, document, given, close) => {
          const read = given.get("read");
          if (read === undefined ? given.has("details") : read !== "warnings") {
            throw new Error("size takes read=warnings, and details only with it");
          }
          const shown = await page(document, given);
          await close();
          const { height, width } = await shown.size();
          return read === undefined ? `${decimal(width)} ${decimal(height)}` : warnings(document, given);
        },
        takes: ["closed", "counted", "details", "index", "read", ...EDITS],
      },
    ],
    [
      "user_space_matrix",
      {
        needs: ["index"],
        read: async (_api, document, given, close) => {
          const shown = await page(document, given);
          await close();
          const { dx, dy, m11, m12, m21, m22 } = await shown.userSpaceMatrix();
          return [m11, m12, m21, m22, dx, dy].map(rounded).join(" ");
        },
        takes: ["closed", "counted", "index", ...EDITS],
      },
    ],
    [
      "page_id",
      {
        needs: ["index"],
        read: async (_api, document, given, close) => {
          const shown = await page(document, given);
          await close();
          const id = await shown.id();
          return `${id.number} ${id.generation}`;
        },
        takes: ["closed", "counted", "index"],
      },
    ],
    [
      "encryption",
      {
        needs: [],
        read: async (_api, document, _given, close) => {
          await close();
          const { certificate, cipher, restrictions } = await document.encryption();
          return `${cipher} ${certificate} ${restrictions.join(",") || "none"}`;
        },
        takes: ["closed"],
      },
    ],
    [
      "warnings",
      {
        needs: [],
        read: async (api, document, given, close) => {
          await touch(api, document, given);
          await close();
          return warnings(document, given);
        },
        takes: ["closed", "decode", "details", "id", ...EDITS],
      },
    ],
    [
      "info",
      {
        needs: ["key"],
        read: async (_api, document, given, close) => {
          await close();
          return (await document.infoDictionary())[/** @type {keyof InfoDictionary} */ (given.get("key"))] || "none";
        },
        takes: ["closed", "key", ...INFO.map((key) => `set_${key}`)],
      },
    ],
    [
      "dropped_warnings",
      {
        needs: [],
        read: async (api, document, given, close) => {
          await touch(api, document, given);
          await close();
          return String(await document.droppedWarnings());
        },
        takes: ["closed", "id"],
      },
    ],
  ]),
);

/** The clauses of `document`'s warnings, each `detailed` with `details`, or `none`. @type {(document: Document, given: Map<string, string>) => Promise<string>} */
async function warnings(document, given) {
  const found = [];
  for await (const deviation of document.warnings()) {
    found.push(given.has("details") ? detailed(deviation) : deviation.clause);
  }
  return found.join(";") || "none";
}

/** `deviation`'s clause, then its ` object=N`, ` offset=O` and ` page=P`, each where known. @type {(deviation: Deviation) => string} */
function detailed(deviation) {
  const details = /** @type {const} */ ([
    ["object", deviation.objectNumber],
    ["offset", deviation.offset],
    ["page", deviation.page],
  ]);
  return deviation.clause + details.map(([key, value]) => (value === null ? "" : ` ${key}=${value}`)).join("");
}

/** Each key's value grammar, read by a function that fails on a bad value; `format=` and `read=` per operation. */
const VALUES = new Map(
  /** @type {[string, (text: string) => unknown][]} */ ([
    ["box", oneOf(BOXES)],
    ["by", oneOf(SPLITS)],
    ["bytes", (text) => hexBytes(text, false)],
    ["cipher", oneOf(CIPHERS)],
    ["cmaps", listOf(supplied, ";", false)],
    ["color_space", oneOf(COLOR_SPACES)],
    ["delete", listOf(integer, ",", false)],
    ["except", listOf(places, ";", false)],
    ["find", (text) => hexBytes(text, false)],
    ["id", listOf(idOf, ",", false)],
    ["key", oneOf(INFO)],
    ["marks", listOf(mark, ";", false)],
    ["mode", oneOf(MODES)],
    ["optimizations", listOf(oneOf(OPTIMIZATIONS), ",", true)],
    ["page", sheet],
    ["pages", listOf(upTo(U32), ",", true)],
    ["prefix", (text) => hexBytes(text, false)],
    ["quads", listOf(real, ",", false)],
    ["recipients", (text) => hexBytes(text, true)],
    ["restrictions", listOf(oneOf(PERMISSIONS), ",", true)],
    ...EDITS.map((key) => /** @type {[string, (text: string) => unknown]} */ ([key, (text) => turn(key, text)])),
    ["standards", listOf(oneOf(STANDARDS), ",", true)],
    ["starts", listOf(upTo(U32), ",", true)],
    ["usage", oneOf(USAGES)],
    ["version", version],
    ...["cache_limit", "decoded_limit", "do", "memory_budget", "object_limit"].map(
      (key) => /** @type {[string, (text: string) => unknown]} */ ([key, integer]),
    ),
    ...["image_quality", "quality"].map((key) => /** @type {[string, (text: string) => unknown]} */ ([key, upTo(U8)])),
    ...[
      "columns",
      "count",
      "depth_limit",
      "draws",
      "fit",
      "frame",
      "image_resolution",
      "index",
      "part",
      "resolution",
      "rows",
      "warning_limit",
    ].map((key) => /** @type {[string, (text: string) => unknown]} */ ([key, upTo(U32)])),
    ...["height", "opacity", "page_height", "page_width", "width", "x", "y"].map(
      (key) => /** @type {[string, (text: string) => unknown]} */ ([key, real]),
    ),
    ...["margin", "sheet_height", "sheet_width"].map(
      (key) => /** @type {[string, (text: string) => unknown]} */ ([key, extended]),
    ),
  ]),
);

/** The bytes of whole hex pairs `text`, which may be empty when `empty`. @type {(text: string, empty: boolean) => Uint8Array} */
export function hexBytes(text, empty) {
  if (!(empty && text === "") && !HEX.test(text)) {
    throw new Error(`bad hex '${text}'`);
  }
  return stringBytes(`<${text}>`);
}

/** `N G`. @type {(text: string) => ObjectId} */
function idOf(text) {
  const [number, generation, ...rest] = text.split(" ");
  if (rest.length > 0) {
    throw new Error(`bad id '${text}'`);
  }
  return { generation: integer(generation, U16), number: integer(number, U32) };
}

/**
 * The keys and values of `options`, each of `takes` once but the page edits, kept in order under `EDITED`, each value
 * of the grammar `VALUES` or `values` gives it; fails unless `needs` are among them.
 * @param {string[]} options
 * @param {Set<string>} takes
 * @param {string[]} needs
 * @param {[string, (text: string) => unknown][]} [values] Those that differ by operation.
 * @returns {Map<string, string>}
 */
export function parse(options, takes, needs, values = []) {
  const grammar = new Map([...VALUES, ...values]);
  /** @type {Map<string, string>} */
  const given = new Map();
  for (const arg of options) {
    const equals = arg.indexOf("=");
    const key = equals < 0 ? arg : arg.slice(0, equals);
    const value = arg.slice(equals + 1);
    // `cancel=N` is `cancel` letting N progress calls through.
    const counted = key === "cancel" && equals >= 0 && /^[0-9]+$/u.test(value);
    if (!takes.has(key) || (FLAGS.has(key) && !counted) !== equals < 0 || given.has(key)) {
      throw new Error(`bad argument '${arg}'`);
    }
    try {
      grammar.get(key)?.(value);
    } catch {
      throw new Error(`bad argument '${arg}'`);
    }
    if (EDITS.includes(key)) {
      const earlier = given.get(EDITED);
      given.set(EDITED, earlier === undefined ? arg : `${earlier}\t${arg}`);
    } else {
      given.set(key, value);
    }
  }
  const missing = needs.filter((key) => !given.has(key));
  if (missing.length > 0) {
    throw new Error(`needs ${missing.join(", ")}`);
  }
  return given;
}

/**
 * Fails unless save options come with `saved` or `part=`, split options with `part=`, impose options with `imposed`,
 * and at most one of `saved`, `part=` and `imposed`.
 * @type {(given: Map<string, string>) => void}
 */
export function combine(given) {
  const [saved, part, imposing] = [given.has("saved"), given.has("part"), given.has("imposed")];
  /** @type {(keys: string[]) => boolean} */
  const lone = (keys) => keys.some((key) => key !== "allow_loss" && given.has(key));
  if (
    [saved, part, imposing].filter(Boolean).length > 1 ||
    (lone(SAVE) && !saved && !part) ||
    (lone(SPLIT) && !part) ||
    (lone(IMPOSE) && !imposing) ||
    (given.has("allow_loss") && !saved && !part && !imposing)
  ) {
    throw new Error(
      "save options need saved or part=, split options part=, impose options imposed, and one of them at most",
    );
  }
}

/** The comma-separated names of `text`; none for empty text. @type {(text: string | undefined) => string[]} */
export function names(text) {
  return text === undefined || text === "" ? [] : text.split(",");
}

/** A progress callback that returns false after `allowed` calls, or on more done than a known total. @type {(allowed: number) => (done: number, total: number) => boolean} */
export function bounded(allowed) {
  let calls = 0;
  return (done, total) => {
    calls += 1;
    return calls <= allowed && (total === 0 || done <= total);
  };
}

/** `bounded(allowed)` that also returns false on less done than a call before. @type {(allowed: number) => (done: number, total: number) => boolean} */
function onward(allowed) {
  const calls = bounded(allowed);
  let most = 0;
  return (done, total) => {
    const fell = done < most;
    most = Math.max(most, done);
    return calls(done, total) && !fell;
  };
}

/** Saves `document` to `sink` with the save options `given`. @type {(document: Document, sink: Sink, given: Map<string, string>) => Promise<SaveReport>} */
export async function save(document, sink, given) {
  /** @type {[string, unknown][]} */
  const entries = [];
  /** @type {(key: string, name: string, convert: (text: string) => unknown) => void} */
  const option = (key, name, convert) => {
    const value = given.get(key);
    if (value !== undefined) {
      entries.push([name, convert(value)]);
    }
  };
  option("allow_loss", "allowLoss", () => true);
  option("break_signatures", "breakSignatures", () => true);
  option("cipher", "cipher", String);
  option("color_space", "colorSpace", String);
  option("image_quality", "imageQuality", integer);
  option("image_resolution", "imageResolution", integer);
  option("mode", "mode", String);
  option("optimizations", "optimizations", names);
  option("owner_password", "ownerPassword", String);
  option("recipients", "recipients", (text) => hexBytes(text, true));
  option("restrictions", "restrictions", names);
  option("standards", "standards", names);
  option("user_password", "userPassword", String);
  option("version", "version", version);
  const count = given.get("cancel");
  const progress = count === undefined ? null : onward(count === "cancel" ? 0 : integer(count));
  return document.save(sink, progress, /** @type {SaveOptions} */ (Object.fromEntries(entries)));
}

/** The `save.tsv` case running while its digests are wanted: its position, arguments, saves and where they go. @type {{ position: string, args: string, count: number, digest: (line: string) => Promise<void> } | undefined} */
let digesting;

/** Gives a line of the SHA-256 of `bytes`, `position[#N]\targuments\tdigest` with N counting the saves from the second, for the `save.tsv` case running, unless `document` saved `bytes` with `given` options encrypted by AES or as its source was. @type {(document: Document, given: Map<string, string>, bytes: Uint8Array) => Promise<void>} */
export async function digest(document, given, bytes) {
  if (digesting === undefined) {
    return;
  }
  const cipher = given.get("cipher");
  if (
    cipher === undefined
      ? (await document.encryption()).cipher !== "Unencrypted"
      : !["Rc4", "Unencrypted"].includes(cipher)
  ) {
    return;
  }
  digesting.count += 1;
  const at = digesting.count === 1 ? "" : `#${digesting.count}`;
  await digesting.digest(`${digesting.position}${at}\t${digesting.args}\t${await sha256(bytes)}\n`);
}

/** Saves `document` twice to memory; the bytes, failing unless both are the same, or, as AES output differs by its random initialization vectors (ISO 32000-2:2020, 7.6.3), the same once reopened with the open options `opening` and saved unencrypted. @type {(api: Api, document: Document, given: Map<string, string>, opening?: Map<string, string>) => Promise<Uint8Array>} */
export async function twice(api, document, given, opening = given) {
  const saved = [];
  for (let round = 0; round < 2; round += 1) {
    const sink = await api.Sink.inMemory();
    await save(document, sink, given);
    saved.push(await sink.takeBytes());
  }
  const [first = new Uint8Array(), second = new Uint8Array()] = saved;
  await digest(document, given, first);
  await digest(document, given, second);
  if (!same(first, second)) {
    const [plain, again] = [await decrypted(api, first, opening), await decrypted(api, second, opening)];
    if (plain === null || again === null || !same(plain, again)) {
      throw new Error("two saves give different bytes");
    }
  }
  return first;
}

/** Whether `first` and `second` hold the same bytes. @type {(first: Uint8Array, second: Uint8Array) => boolean} */
export function same(first, second) {
  return first.length === second.length && first.every((byte, at) => byte === second[at]);
}

/** `bytes` reopened with the open options `given` and saved unencrypted, or null unless AES encrypts them. @type {(api: Api, bytes: Uint8Array, given: Map<string, string>) => Promise<Uint8Array | null>} */
async function decrypted(api, bytes, given) {
  const document = await reopen(api, bytes, given);
  if (!["Aes128", "Aes256"].includes((await document.encryption()).cipher)) {
    return null;
  }
  const sink = await api.Sink.inMemory();
  await document.save(sink, null, { cipher: "Unencrypted" });
  return sink.takeBytes();
}

/** The resource policy of the limits `given`, or null. @type {(api: Api, given: Map<string, string>) => Promise<ResourcePolicy | null>} */
export async function policyOf(api, given) {
  const limits = Object.fromEntries(
    LIMITS.filter(([key]) => given.has(key)).map(([key, name]) => [name, integer(given.get(key))]),
  );
  return Object.keys(limits).length === 0 ? null : api.ResourcePolicy.create(limits);
}

/** Opens `made` with the open options `given`. @type {(api: Api, made: Source, given: Map<string, string>) => Promise<Document>} */
export async function open(api, made, given) {
  const policy = await policyOf(api, given);
  const password = given.get("password");
  const pairs = listOf(supplied, ";", true)(given.get("cmaps") ?? "");
  const cmaps = [];
  for (const [, path] of pairs) {
    if (files === undefined) {
      throw new Error("cmaps= outside run");
    }
    cmaps.push(await api.Source.fromBytes(await files.bytes(path)));
  }
  const options = {
    ...(pairs.length === 0 ? {} : { cmapNames: pairs.map(([name]) => name), cmaps }),
    ...(password === undefined ? {} : { password }),
    ...(given.has("strict") ? { strict: true } : {}),
  };
  if (Object.keys(options).length > 0) {
    return api.Document.open(made, policy, options);
  }
  return policy === null ? api.Document.open(made) : api.Document.open(made, policy);
}

/** Opens the saved `bytes` with the open options `given`, `saved_password=` for `password=`; empty: without a password. @type {(api: Api, bytes: Uint8Array, given: Map<string, string>) => Promise<Document>} */
export async function reopen(api, bytes, given) {
  const password = given.get("saved_password");
  const opening = password === undefined ? given : new Map([...given, ["password", password]]);
  return open(api, await api.Source.fromBytes(bytes), opening);
}

/** The parts of `document` split by the split options `given`. @type {(document: Document, given: Map<string, string>) => Promise<Document[]>} */
async function split(document, given) {
  const [by, count, starts] = [given.get("by"), given.get("count"), given.get("starts")];
  /** @type {SplitOptions} */
  const options = {
    ...(given.has("allow_loss") ? { allowLoss: true } : {}),
    ...(by === undefined ? {} : { by: /** @type {NonNullable<SplitOptions["by"]>} */ (by) }),
    ...(count === undefined ? {} : { count: integer(count) }),
    ...(starts === undefined ? {} : { starts: listOf(integer, ",", true)(starts) }),
  };
  const parts = [];
  for await (const part of document.split(options)) {
    parts.push(part);
  }
  return parts;
}

/** Part `part=` of `document` split as `given` says. @type {(document: Document, given: Map<string, string>) => Promise<Document>} */
export async function picked(document, given) {
  const index = integer(given.get("part"));
  const part = (await split(document, given))[index];
  if (part === undefined) {
    throw new Error(`no part ${index}`);
  }
  return part;
}

/** The impose options `given`. @type {(given: Map<string, string>) => ImposeOptions} */
function imposing(given) {
  const [columns, kind, margin, rows] = [
    given.get("columns"),
    given.get("kind"),
    given.get("margin"),
    given.get("rows"),
  ];
  const [height, width] = [given.get("sheet_height"), given.get("sheet_width")];
  return {
    ...(given.has("allow_loss") ? { allowLoss: true } : {}),
    ...(columns === undefined ? {} : { columns: integer(columns) }),
    ...(kind === undefined ? {} : { kind: /** @type {NonNullable<ImposeOptions["kind"]>} */ (kind) }),
    ...(margin === undefined ? {} : { margin: extended(margin) }),
    ...(rows === undefined ? {} : { rows: integer(rows) }),
    ...(height === undefined ? {} : { sheetHeight: extended(height) }),
    ...(width === undefined ? {} : { sheetWidth: extended(width) }),
  };
}

/**
 * `document` imposed as the impose options `given` say with `progress`, saved twice with the default options, alike,
 * and opened again strict, its sheets read without a warning; fails if imposing changed `document`.
 * @type {(api: Api, document: Document, given: Map<string, string>, progress?: Progress | null) => Promise<Document>}
 */
export async function imposed(api, document, given, progress = null) {
  const state = async () => `${await document.hasChanges()} ${await document.pageCount()}`;
  const before = await state();
  const outcome = await document.impose(progress, imposing(given)).then(
    (made) => ({ made }),
    (/** @type {unknown} */ error) => ({ error }),
  );
  if ((await state()) !== before) {
    throw new Error("imposing changed the source");
  }
  if ("error" in outcome) {
    throw outcome.error;
  }
  const bytes = await twice(api, outcome.made, new Map(), given);
  const sheets = await reopen(api, bytes, new Map([...given, ["strict", ""]]));
  await boxes(sheets);
  for await (const deviation of sheets.warnings()) {
    throw new Error(`the imposed document warns: ${deviation.clause}`);
  }
  return sheets;
}

/**
 * Opens the file at the first of `args` with the options after it, then performs `name`.
 * @param {Api} api
 * @param {Environment} environment
 * @param {boolean} file
 * @param {string} name
 * @param {string[]} args
 * @param {string} expected
 * @returns {Promise<string>}
 */
async function perform(api, environment, file, name, args, expected) {
  const [path, ...options] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const family = FAMILIES.get(name);
  /** @type {[string, (text: string) => unknown][]} */
  const reads = [["read", oneOf([...IMAGE_READS, "layout", "size", "update", "warnings"])]];
  /** @type {Map<string, string>} */
  let given;
  if (name === "save") {
    const edits = [...EDITS, ...INFO.map((key) => `set_${key}`)];
    given = parse(options, new Set([...OPEN, ...SAVE, ...edits, "closed", "read"]), [], reads);
  } else if (name === "split") {
    given = parse(options, new Set([...OPEN, ...SPLIT, "closed"]), []);
  } else if (name === "impose") {
    given = parse(options, new Set([...OPEN, ...IMPOSE, "cancel"]), [], IMPOSING);
  } else if (family === undefined) {
    throw new Error(`unknown family '${name}'`);
  } else {
    const takes = new Set([...OPEN, ...family.takes, "saved", "part", "imposed", ...SAVE, ...SPLIT, ...IMPOSE]);
    given = parse(options, takes, family.needs, [...reads, ...IMPOSING]);
    combine(given);
  }
  const made = await sourceOf(api, environment, file, path);
  if (typeof made === "string") {
    return made;
  }
  let document = await open(api, made, given);
  if (INFO.some((key) => given.has(`set_${key}`))) {
    await document.setInfoDictionary(
      Object.fromEntries(
        INFO.filter((key) => given.has(`set_${key}`)).map((key) => [key, given.get(`set_${key}`) ?? ""]),
      ),
    );
  }
  await turned(api, document, given);
  if ((name === "save" || given.has("saved") || given.has("part")) && (await needsRendering(api, given))) {
    return withoutRendering(api, document, given, expected);
  }
  if ((name === "save" || name === "split") && given.has("closed")) {
    await document.close();
  }
  if (name === "save" && given.has("read")) {
    const read = given.get("read");
    if (read === "size") {
      return size(api, document, given, expected);
    }
    if (read === "layout") {
      return layout(await twice(api, document, given));
    }
    if (read === "update") {
      return update(await environment.bytes(path), await twice(api, document, given));
    }
    if (read === "warnings") {
      return withinRender(api, document, await open(api, made, given), given, expected);
    }
    throw new Error(`save cannot read ${read}`);
  }
  if (name === "save") {
    const sink = await api.Sink.inMemory();
    const report = await save(document, sink, given);
    await digest(document, given, await sink.takeBytes());
    return report.brokenSignatures.join(",") || "ok";
  }
  if (name === "split") {
    const counts = await Promise.all(
      (await split(document, given)).map(async (part) => String(await part.pageCount())),
    );
    return counts.join(" ") || "none";
  }
  if (name === "impose") {
    const count = given.get("cancel");
    const progress = count === undefined ? null : bounded(count === "cancel" ? 0 : integer(count));
    return boxes(await imposed(api, document, given, progress));
  }
  if (given.has("saved")) {
    document = await reopen(api, await twice(api, document, given), given);
  } else if (given.has("part")) {
    // There allow_loss is the split's.
    const saving = new Map([...given].filter(([key]) => key !== "allow_loss"));
    document = await reopen(api, await twice(api, await picked(document, given), saving), given);
  } else if (given.has("imposed")) {
    document = await imposed(api, document, given);
  }
  if (family === undefined) {
    throw new Error(`unknown family '${name}'`);
  }
  const opened = document;
  return family.read(api, opened, given, async () => {
    if (given.has("closed")) {
      await opened.close();
    }
  });
}

/** Whether `byte` is white space (ISO 32000-2:2020, 7.2.3), or with `ascii` the white space Rust trims. @type {(byte: number | undefined, ascii?: boolean) => boolean} */
export function white(byte, ascii = false) {
  return byte !== undefined && (ascii ? " \t\n\f\r" : WHITE).includes(String.fromCharCode(byte));
}

/** The blank pages `page=[WxH][@I]` of `options` in order, and the other keys, each of `takes` once. @type {(options: string[], takes: string[]) => [ReturnType<typeof sheet>[], Map<string, string>]} */
function sheets(options, takes) {
  const pages = options
    .filter((arg) => arg.startsWith("page="))
    .map((arg) => {
      try {
        return sheet(arg.slice("page=".length));
      } catch {
        throw new Error(`bad argument '${arg}'`);
      }
    });
  return [
    pages,
    parse(
      options.filter((arg) => !arg.startsWith("page=")),
      new Set(takes),
      [],
    ),
  ];
}

/** Creates a document, inserts each `page=[WxH][@I]`, saves, reopens: each MediaBox. @type {(api: Api, args: string[]) => Promise<string>} */
async function inserted(api, args) {
  const [path, ...options] = args;
  if (path !== "-") {
    throw new Error("takes the path -");
  }
  const [pages] = sheets(options, []);
  const document = await api.Document.create();
  for (const blank of pages) {
    await document.insertBlankPage(blank);
  }
  return boxes(await reopen(api, await twice(api, document, new Map()), new Map()));
}

/** Each page's MediaBox of `document`, `;`-separated. @type {(document: Document) => Promise<string>} */
async function boxes(document) {
  const found = [];
  for (let index = 0; index < (await document.pageCount()); index += 1) {
    found.push(rect(await (await document.page({ index })).boundary({ kind: "Media" })));
  }
  return found.join(";");
}

/** Creates a document of `version=`, inserts each `page=[WxH][@I]`, with `saved` saves with its `mode=` and reopens: its version. @type {(api: Api, args: string[]) => Promise<string>} */
async function created(api, args) {
  const [path, ...options] = args;
  if (path !== "-") {
    throw new Error("takes the path -");
  }
  const [pages, given] = sheets(options, ["mode", "saved", "version"]);
  if (given.has("mode") && !given.has("saved")) {
    throw new Error("mode= needs saved");
  }
  const wanted = given.get("version");
  const document = await (wanted === undefined
    ? api.Document.create()
    : api.Document.create(null, { version: version(wanted) }));
  for (const blank of pages) {
    await document.insertBlankPage(blank);
  }
  const saving = new Map([...given].filter(([key]) => key === "mode"));
  const result = given.has("saved") ? await reopen(api, await twice(api, document, saving), new Map()) : document;
  return (await result.version()).join(".");
}

/** PDF syntax split into tokens (ISO 32000-2:2020, 7.2): strings whole, comments dropped. @type {(syntax: string) => string[]} */
export function tokens(syntax) {
  const found = [];
  let at = 0;
  while (at < syntax.length) {
    const character = syntax.charAt(at);
    let end = at + 1;
    if (character === "(") {
      let depth = 0;
      end = at;
      while (end < syntax.length) {
        const next = syntax.charAt(end);
        if (next === "\\") {
          end += 2;
          continue;
        }
        depth += next === "(" ? 1 : next === ")" ? -1 : 0;
        end += 1;
        if (depth === 0) {
          break;
        }
      }
    } else if (syntax.startsWith("<<", at) || syntax.startsWith(">>", at)) {
      end = at + 2;
    } else if (character === "<") {
      end = syntax.indexOf(">", at) + 1 || syntax.length;
    } else if (character === "%" || WHITE.includes(character)) {
      while (character === "%" && end < syntax.length && !"\r\n".includes(syntax.charAt(end))) {
        end += 1;
      }
      at = end;
      continue;
    } else if (!DELIMITERS.includes(character) || character === "/") {
      while (end < syntax.length && !(WHITE + DELIMITERS).includes(syntax.charAt(end))) {
        end += 1;
      }
    }
    found.push(syntax.slice(at, end));
    at = end;
  }
  return found;
}

/** The object at `words[at]` and the index after it. @type {(words: string[], at: number) => [Obj, number]} */
export function parseObject(words, at) {
  const first = words[at];
  if (first === undefined) {
    throw new Error("unexpected end of object");
  }
  if (first === "<<") {
    /** @type {Map<string, Obj>} */
    const dict = new Map();
    let next = at + 1;
    while (words[next] !== ">>") {
      const key = words[next] ?? "";
      if (!key.startsWith("/")) {
        throw new Error(`a dictionary key without /: ${key}`);
      }
      const [value, after] = parseObject(words, next + 1);
      // A key given twice: the first counts.
      if (!dict.has(key.slice(1))) {
        dict.set(key.slice(1), value);
      }
      next = after;
    }
    return [{ dict }, next + 1];
  }
  if (first === "[") {
    /** @type {Obj[]} */
    const array = [];
    let next = at + 1;
    while (words[next] !== "]") {
      const [value, after] = parseObject(words, next);
      array.push(value);
      next = after;
    }
    return [{ array }, next + 1];
  }
  if (first.startsWith("/")) {
    return [{ name: first.slice(1) }, at + 1];
  }
  const generation = words[at + 1];
  if (/^\d+$/u.test(first) && generation !== undefined && /^\d+$/u.test(generation) && words[at + 2] === "R") {
    return [{ ref: { generation: Number(generation), number: Number(first) } }, at + 3];
  }
  return [{ other: first }, at + 1];
}

/** The object `id`, parsed. @type {(document: Document, id: ObjectId) => Promise<Obj>} */
export async function objectAt(document, id) {
  return parseObject(tokens(await document.object({ id })), 0)[0];
}

/** The object `value` is, read when it is a reference. @type {(document: Document, value: Obj | undefined) => Promise<Obj>} */
export async function resolve(document, value) {
  if (value === undefined) {
    throw new Error("a needed entry is missing");
  }
  return "ref" in value ? objectAt(document, value.ref) : value;
}

/** The value of `key` in `dictionary`, if it is a dictionary holding it. @type {(dictionary: Obj, key: string) => Obj | undefined} */
export function entry(dictionary, key) {
  return "dict" in dictionary ? dictionary.dict.get(key) : undefined;
}

/** The token `value` is: a name without its slash, or a number or string. @type {(value: Obj | undefined) => string} */
export function text(value) {
  if (value !== undefined && "name" in value) {
    return value.name;
  }
  if (value !== undefined && "other" in value) {
    return value.other;
  }
  throw new Error("a needed name or number is missing");
}

/** The bytes of a string token, hexadecimal or literal (ISO 32000-2:2020, 7.3.4). @type {(token: string) => Uint8Array} */
export function stringBytes(token) {
  if (token.startsWith("<")) {
    const digits = token.slice(1, -1).replace(/[\s\0]/gu, "");
    return Uint8Array.from((digits.length % 2 === 0 ? digits : `${digits}0`).match(/../gu) ?? [], (pair) =>
      Number.parseInt(pair, 16),
    );
  }
  /** @type {Record<string, number>} */
  const escapes = { b: 8, f: 12, n: 10, r: 13, t: 9 };
  const bytes = [];
  for (const [part] of token.slice(1, -1).matchAll(/\\(?:[0-7]{1,3}|\r\n|[^])|[^\\]/gu)) {
    if (!part.startsWith("\\")) {
      bytes.push(part.charCodeAt(0) & 0xff);
    } else if (/^\\[0-7]/u.test(part)) {
      bytes.push(Number.parseInt(part.slice(1), 8) & 0xff);
    } else if (!["\r", "\n", "\r\n"].includes(part.slice(1))) {
      bytes.push(escapes[part.slice(1)] ?? part.charCodeAt(1));
    }
  }
  return Uint8Array.from(bytes);
}

/** `DeviceGray`, `DeviceRGB`, `DeviceCMYK`, `ICCBased N`, or `Indexed <base> <hival> <hex>` (ISO 32000-2:2020, 8.6). @type {(api: Api, document: Document, value: Obj | undefined) => Promise<string>} */
async function colorSpace(api, document, value) {
  const resolved = await resolve(document, value);
  if (!("array" in resolved)) {
    return text(resolved);
  }
  const [head, ...rest] = resolved.array;
  const family = text(head);
  if (family === "ICCBased") {
    return `ICCBased ${decimal(Number(text(entry(await resolve(document, rest[0]), "N"))))}`;
  }
  if (family === "Indexed") {
    const [base, high, lookup] = rest;
    const table =
      lookup !== undefined && "ref" in lookup
        ? await streamBytes(api, document, lookup.ref, true)
        : stringBytes(text(lookup));
    return `Indexed ${await colorSpace(api, document, base)} ${decimal(Number(text(high)))} ${hex(table)}`;
  }
  return family;
}

/** The ICC profile of the color space `value`, directly or as an `Indexed` base. @type {(document: Document, value: Obj | undefined) => Promise<ObjectId | undefined>} */
async function icc(document, value) {
  const resolved = await resolve(document, value);
  if (!("array" in resolved)) {
    return undefined;
  }
  const [head, second] = resolved.array;
  const family = text(head);
  if (family === "ICCBased" && second !== undefined && "ref" in second) {
    return second.ref;
  }
  return family === "Indexed" ? icc(document, second) : undefined;
}

/** The content of `pageObject`. @type {(api: Api, document: Document, pageObject: Obj) => Promise<string>} */
async function contentOf(api, document, pageObject) {
  const contents = entry(pageObject, "Contents");
  const items = contents !== undefined && "array" in contents ? contents.array : [contents];
  const decoder = new TextDecoder("latin1");
  let content = "";
  for (const item of items) {
    if (item !== undefined && "ref" in item) {
      content += `${decoder.decode(await streamBytes(api, document, item.ref, true))}\n`;
    }
  }
  return content;
}

/** The name each `Do` in `content` paints and the CTM at it, from `current` on: the product of every `cm` in effect (ISO 32000-2:2020, 8.3.4, 8.4.4). @type {(content: string, current: number[]) => [string, number[]][]} */
export function painted(content, current) {
  /** @type {number[][]} */
  const states = [];
  /** @type {string[]} */
  const operands = [];
  /** @type {[string, number[]][]} */
  const found = [];
  for (const word of tokens(content)) {
    if (word === "q") {
      states.push(current);
    } else if (word === "Q") {
      current = states.pop() ?? current;
    } else if (word === "cm") {
      current = product(numbers(operands, 6), current);
    } else if (word === "Do") {
      const label = operands.at(-1);
      if (label === undefined || !label.startsWith("/")) {
        throw new Error("Do takes a name");
      }
      found.push([label.slice(1), current]);
    }
    if (/^[A-Za-z'"]/u.test(word)) {
      operands.length = 0;
    } else {
      operands.push(word);
    }
  }
  if (found.length === 0) {
    throw new Error("no Do in the content");
  }
  return found;
}

/** `ctm` as its six numbers, each `rounded`. @type {(ctm: number[]) => string} */
export function shownMatrix(ctm) {
  return ctm.map(rounded).join(" ");
}

/** The `Decode` numbers space-separated, or `none` (ISO 32000-2:2020, 8.9.5.2). @type {(value: Obj | undefined) => string} */
function decodeArray(value) {
  if (value === undefined) {
    return "none";
  }
  if (!("array" in value)) {
    throw new Error("Decode is not an array");
  }
  return value.array.map((item) => decimal(Number(text(item)))).join(" ");
}

/** The `Filter` names space-separated, or `none` (ISO 32000-2:2020, 7.4). @type {(value: Obj | undefined) => string} */
export function filters(value) {
  if (value === undefined) {
    return "none";
  }
  return ("array" in value ? value.array : [value]).map(text).join(" ");
}

/** What `read` gives of the image the last `Do` paints on kid `index` of the root page tree node; `form_` and a read, what `form` gives of the form it paints. @type {(api: Api, document: Document, index: number, read: string) => Promise<string>} */
export async function imageRead(api, document, index, read) {
  const pageObject = await kid(document, index);
  const paints = painted(await contentOf(api, document, pageObject), IDENTITY);
  const [label, ctm] = paints.at(-1) ?? ["", IDENTITY];
  const id = await xobject(document, pageObject, label);
  return read.startsWith("form_")
    ? form(api, document, id, read.slice("form_".length), ctm)
    : imageValue(api, document, id, read, paints.map(([, at]) => shownMatrix(at)).join(";"));
}

/** The `XObject` `label` names in the resources of `holder`, a page or form. @type {(document: Document, holder: Obj, label: string) => Promise<ObjectId>} */
export async function xobject(document, holder, label) {
  const resources = await resolve(document, entry(holder, "Resources"));
  const found = entry(await resolve(document, entry(resources, "XObject")), label);
  if (found === undefined || !("ref" in found)) {
    throw new Error(`no XObject /${label} in the resources`);
  }
  return found.ref;
}

/** What `read` gives of the image `id`; `matrix` is `ctm`, which only a drawn image has. @type {(api: Api, document: Document, id: ObjectId, read: string, ctm: string | undefined) => Promise<string>} */
export async function imageValue(api, document, id, read, ctm) {
  const image = await objectAt(document, id);
  const subtype = entry(image, "Subtype");
  if (subtype === undefined || !("name" in subtype) || subtype.name !== "Image") {
    throw new Error(`${id.number} ${id.generation} is not an image XObject`);
  }
  /** @type {(found: ObjectId | undefined, decode?: boolean) => Promise<string>} */
  const digest = async (found, decode = true) =>
    found === undefined ? "none" : sha256(await streamBytes(api, document, found, decode));
  /** @type {(key: string, of?: Obj) => string} */
  const number = (key, of = image) => decimal(Number(text(entry(of, key))));
  const smask = entry(image, "SMask");
  const mask = smask !== undefined && "ref" in smask ? smask.ref : undefined;
  switch (read) {
    case "matrix":
      if (ctm === undefined) {
        throw new Error("only a drawn image reads matrix");
      }
      return ctm;
    case "decode":
      return decodeArray(entry(image, "Decode"));
    case "size":
      return `${number("Width")} ${number("Height")}`;
    case "bits":
      return number("BitsPerComponent");
    case "color_space":
      return colorSpace(api, document, entry(image, "ColorSpace"));
    case "filter":
      return filters(entry(image, "Filter"));
    case "raw_sha256":
      return digest(id, false);
    case "samples_sha256":
      return digest(id);
    case "mask_samples_sha256":
      return digest(mask);
    case "mask_raw_sha256":
      return digest(mask, false);
    case "mask_size": {
      if (mask === undefined) {
        return "none";
      }
      const found = await objectAt(document, mask);
      return `${number("Width", found)} ${number("Height", found)}`;
    }
    default:
      return digest(await icc(document, entry(image, "ColorSpace")));
  }
}

/** Creates a page, draws the image first in `args` as the options after it say, saves, reopens and reads. @type {(api: Api, environment: Environment, args: string[], expected: string) => Promise<string>} */
async function drawn(api, environment, args, expected) {
  const [path, ...options] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const given = parse(
    options,
    new Set(DRAW),
    ["read"],
    [
      ["format", oneOf(FORMATS)],
      ["opacity", number],
      ["read", oneOf([...[...IMAGE_READS].flatMap((key) => [key, `form_${key}`]), "render"])],
    ],
  );
  const read = given.get("read") ?? "";
  const [pageWidth, pageHeight] = ["page_width", "page_height"].map((key) =>
    given.has(key) ? real(given.get(key)) : undefined,
  );
  const on = given.get("on");
  const index = given.has("index") ? integer(given.get("index")) : 0;
  const document =
    on === undefined
      ? await api.Document.create(await policyOf(api, given))
      : await open(api, await api.Source.fromBytes(await environment.bytes(on)), given);
  const blank =
    on === undefined
      ? await document.insertBlankPage({
          ...(pageHeight === undefined ? {} : { height: pageHeight }),
          ...(pageWidth === undefined ? {} : { width: pageWidth }),
        })
      : undefined;
  await turned(api, document, given);
  const created = blank ?? (await document.page({ index }));
  const mask = given.has("mask") ? await api.Source.fromBytes(await environment.bytes(given.get("mask") ?? "")) : null;
  /** @type {(key: string) => number | undefined} */
  const optional = (key) => (given.has(key) ? real(given.get(key)) : undefined);
  const [x, y, width, height] = ["x", "y", "width", "height"].map(optional);
  const opacity = given.get("opacity");
  const frame = given.has("frame") ? integer(given.get("frame")) : undefined;
  const format = given.get("format");
  const drawing = /** @type {DrawImageOptions} */ ({
    ...(given.has("ignore_orientation") ? { ignoreOrientation: true } : {}),
    ...(format === undefined ? {} : { format }),
    ...(frame === undefined ? {} : { frame }),
    ...(height === undefined ? {} : { height }),
    ...(opacity === undefined ? {} : { opacity: number(opacity) }),
    ...(width === undefined ? {} : { width }),
    ...(x === undefined ? {} : { x }),
    ...(y === undefined ? {} : { y }),
  });
  const image = await api.Source.fromBytes(await environment.bytes(path));
  for (let draw = 0; draw < Math.max(given.has("draws") ? integer(given.get("draws")) : 1, 1); draw += 1) {
    await attempt(api, document, expected, async () => created.drawImage(image, mask, null, drawing));
  }
  if (read === "render") {
    return readDrawn(api, document, index, new Map([["read", read]]), expected);
  }
  return imageRead(api, await reopen(api, await twice(api, document, new Map()), given), index, read);
}

/** A number (ISO 32000-2:2020, 7.3.3). */
const NUMBER = /^[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)$/u;
/** Whole bytes in hexadecimal. */
const HEX = /^(?:[0-9A-Fa-f]{2})+$/u;

/** The numbers of `x,y,w,h`. @type {(text: string) => number[]} */
export function places(text) {
  const values = text.split(",").map(real);
  if (values.length !== 4) {
    throw new Error(`bad area '${text}'`);
  }
  return values;
}

/** The area `x,y,w,h`. @type {(place: number[]) => Area} */
export function area(place) {
  const [x = 0, y = 0, width = 0, height = 0] = place;
  return { high: y + height, left: x, low: y, right: x + width };
}

/** The page, area and colour, `#rrggbb` or empty, of `page@x,y,w,h[@rrggbb]`. @type {(text: string) => { colour: string, page: number, place: number[] }} */
export function mark(text) {
  const [page = "", place = "", ...colour] = text.split("@");
  if (colour.length > 1 || (colour[0] !== undefined && !/^[0-9a-f]{6}$/u.test(colour[0]))) {
    throw new Error(`bad mark '${text}'`);
  }
  return { colour: colour[0] === undefined ? "" : `#${colour[0]}`, page: integer(page, U32), place: places(place) };
}

/** The source of the file at `path`, or the outcome when there is none. @type {(api: Api, environment: Environment, file: boolean, path: string) => Promise<Source | string>} */
export async function sourceOf(api, environment, file, path) {
  return file ? environment.file(path) : api.Source.fromBytes(await environment.bytes(path));
}

/** `raw` decoded through the filters `names`: none or FlateDecode (RFC 1950). @type {(names: string, raw: Uint8Array) => Uint8Array} */
export function unfiltered(names, raw) {
  if (names === "none") {
    return raw;
  }
  if (names === "FlateDecode") {
    return inflate([raw]);
  }
  throw new Error(`a stream filtered by ${names}`);
}

/** The data of the stream `id`, inflated by the runner. @type {(api: Api, document: Document, id: ObjectId) => Promise<Uint8Array>} */
export async function decoded(api, document, id) {
  const dictionary = await objectAt(document, id);
  if (entry(dictionary, "DecodeParms") !== undefined) {
    throw new Error("a stream with DecodeParms");
  }
  return unfiltered(filters(entry(dictionary, "Filter")), await streamBytes(api, document, id, false));
}

/** The index of `needle` in `haystack` from `from` on, or -1. @type {(haystack: Uint8Array, needle: Uint8Array, from: number) => number} */
export function find(haystack, needle, from) {
  for (let at = from; at + needle.length <= haystack.length; at += 1) {
    if (needle.every((byte, offset) => haystack[at + offset] === byte)) {
      return at;
    }
  }
  return -1;
}

/** The bytes of `text`, a character each. @type {(text: string) => Uint8Array} */
export function latin1(text) {
  return Uint8Array.from(text, (character) => character.charCodeAt(0) & 0xff);
}

/** The number `token` (ISO 32000-2:2020, 7.3.3). @type {(token: string) => number} */
export function pdfNumber(token) {
  if (!NUMBER.test(token)) {
    throw new Error(`not a number: ${token}`);
  }
  return Number(token);
}

/** The page object of kid `index` of the root page tree node. @type {(document: Document, index: number) => Promise<Obj>} */
export async function kid(document, index) {
  const root = await objectAt(document, await document.catalog());
  const kids = await resolve(document, entry(await resolve(document, entry(root, "Pages")), "Kids"));
  return resolve(document, "array" in kids ? kids.array[index] : undefined);
}

/** The contents `value` names, decoded, each followed by a newline. @type {(api: Api, document: Document, value: Obj | undefined) => Promise<Uint8Array>} */
export async function contents(api, document, value) {
  const items = value !== undefined && "array" in value ? value.array : [value];
  /** @type {number[]} */
  const parts = [];
  for (const item of items) {
    if (item !== undefined && "ref" in item) {
      // Byte by byte: spread, a long stream overflows a worker's stack.
      for (const byte of await decoded(api, document, item.ref)) {
        parts.push(byte);
      }
      parts.push(10);
    }
  }
  return Uint8Array.from(parts);
}

/** The value `key` names in `category` of `resources`, if any. @type {(document: Document, resources: Obj | undefined, category: string, key: string) => Promise<Obj | undefined>} */
export async function named(document, resources, category, key) {
  if (resources === undefined) {
    return undefined;
  }
  const items = entry(await resolve(document, resources), category);
  return items === undefined ? undefined : entry(await resolve(document, items), key);
}

/** The last `count` of `operands` as numbers. @type {(operands: string[], count: number) => number[]} */
export function numbers(operands, count) {
  if (operands.length < count) {
    throw new Error(`an operator takes ${count} numbers`);
  }
  return operands.slice(operands.length - count).map(pdfNumber);
}

/** The product of `first` and `second` (ISO 32000-2:2020, 8.3.4). @type {(first: number[], second: number[]) => number[]} */
export function product(first, second) {
  const [ma = 0, mb = 0, mc = 0, md = 0, me = 0, mf = 0] = first;
  const [ca = 0, cb = 0, cc = 0, cd = 0, ce = 0, cf = 0] = second;
  return [
    ma * ca + mb * cc,
    ma * cb + mb * cd,
    mc * ca + md * cc,
    mc * cb + md * cd,
    me * ca + mf * cc + ce,
    me * cb + mf * cd + cf,
  ];
}

/** The bytes `document` saves to with `given` options. @type {(api: Api, document: Document, given?: Map<string, string>) => Promise<Uint8Array>} */
export async function snapshot(api, document, given = new Map()) {
  const sink = await api.Sink.inMemory();
  await save(document, sink, given);
  return sink.takeBytes();
}

/** `error`'s code, then its known object number and offset if `expected` gives either. @type {(error: PdfError, expected: string) => string} */
export function failed(error, expected) {
  if (!/^\S+ (?:object|offset)=/u.test(expected)) {
    return error.code;
  }
  const details = /** @type {const} */ ([
    ["object", error.objectNumber],
    ["offset", error.offset],
  ]);
  return error.code + details.map(([key, value]) => (value === null ? "" : ` ${key}=${value}`)).join("");
}

/**
 * Why `operation` on `args` does not give `expected`, or undefined.
 * @param {Api} api
 * @param {Environment} environment
 * @param {string} operation
 * @param {string[]} args
 * @param {string} expected
 * @returns {Promise<string | undefined>}
 */
async function check(api, environment, operation, args, expected) {
  const [, name, kind] = /^(.+)_(bytes|file)$/u.exec(operation) ?? [];
  const known =
    name !== undefined &&
    (FAMILIES.has(name) ||
      [
        "annotate",
        "annotation",
        "blocks",
        "bookmarks",
        "convert_to",
        "fields",
        "impose",
        "insert_pages",
        "redact",
        "render",
        "save",
        "search",
        "sign",
        "signatures",
        "split",
        "text",
      ].includes(name));
  if (
    !known &&
    ![
      "add_font",
      "create",
      "draw_image",
      "draw_path",
      "draw_text",
      "edit_text",
      "header_version",
      "image_frames",
      "insert_blank_page",
      "replace_text",
      "stamp",
    ].includes(operation)
  ) {
    return `unknown operation '${operation}'`;
  }
  let actual;
  try {
    if (known && name === "render") {
      actual = await rendered(api, environment, kind === "file", args, expected);
    } else if (known && name === "redact") {
      actual = await redact(api, environment, kind === "file", args, expected);
    } else if (known && name === "blocks") {
      actual = await blocks(api, environment, kind === "file", args, expected);
    } else if (known && name === "convert_to") {
      actual = await convertTo(api, environment, kind === "file", args, expected);
    } else if (known && name === "bookmarks") {
      actual = await bookmarks(api, environment, kind === "file", args);
    } else if (known && name === "fields") {
      actual = await fields(api, environment, kind === "file", args, expected);
    } else if (known && name === "search") {
      actual = await search(api, environment, kind === "file", args, expected);
    } else if (known && name === "sign") {
      actual = await sign(api, environment, kind === "file", args, expected);
    } else if (known && name === "signatures") {
      actual = await signatures(api, environment, kind === "file", args, expected);
    } else if (known && name === "text") {
      actual = await spans(api, environment, kind === "file", args, expected);
    } else if (known && name === "insert_pages") {
      actual = await insertPages(api, environment, kind === "file", args);
    } else if (known && name === "annotation") {
      actual = await annotation(api, environment, kind === "file", args, expected);
    } else if (known && name === "annotate") {
      actual = await annotate(api, environment, kind === "file", args);
    } else if (known) {
      actual = await perform(api, environment, kind === "file", name, args, expected);
    } else if (operation === "insert_blank_page") {
      actual = await inserted(api, args);
    } else if (operation === "create") {
      actual = await created(api, args);
    } else if (operation === "add_font") {
      actual = await addFont(api, environment, args, expected);
    } else if (operation === "draw_image") {
      actual = await drawn(api, environment, args, expected);
    } else if (operation === "draw_path" || operation === "draw_text") {
      actual = await draw(api, environment, operation, args, expected);
    } else if (operation === "edit_text") {
      actual = await editText(api, environment, args, expected);
    } else if (operation === "replace_text") {
      actual = await replaceText(api, environment, args, expected);
    } else if (operation === "image_frames") {
      actual = await frames(api, environment, args, expected);
    } else if (operation === "stamp") {
      actual = await stamp(api, environment, args, expected);
    } else if (args.length === 1 && args[0] !== undefined) {
      actual = (await api.headerVersion(await environment.bytes(args[0]))).join(".");
    } else {
      throw new Error(`takes 1 argument, got ${args.length}`);
    }
  } catch (error) {
    if (!(error instanceof api.PdfError)) {
      return `${operation}: ${error instanceof Error ? error.message : String(error)}`;
    }
    actual = failed(error, expected);
  }
  return actual === expected ? undefined : `${operation}: expected '${expected}', got '${actual}'`;
}

/** How many parts the whole suite runs in at once. */
export const PARTS = 4;

/**
 * The cases of `suites`, or only those `only` names by file, `file:line` or path, and the lines on those malformed or
 * disagreeing with an earlier one.
 * @param {readonly (readonly [string, string])[]} suites
 * @param {string} [only]
 */
function choose(suites, only) {
  /** @type {Case[]} */
  const cases = [];
  /** @type {Failure[]} */
  const failures = [];
  /** @type {Map<string, readonly [string, string]>} */
  const first = new Map();
  for (const [name, text] of suites) {
    const lines = text.split("\n");
    if (lines.at(-1) === "") {
      lines.pop();
    }
    for (const [number, raw] of lines.entries()) {
      const line = raw.endsWith("\r") ? raw.slice(0, -1) : raw;
      const position = `${name}:${number + 1}`;
      if (line.startsWith("#") || (only !== undefined && ![name, position, line.split("\t")[1]].includes(only))) {
        continue;
      }
      const index = cases.length;
      const [operation, ...args] = line.split("\t");
      const expected = args.pop();
      if (operation === undefined || expected === undefined) {
        cases.push({ index, position });
        failures.push([index, `${position}: malformed line '${line}'`]);
        continue;
      }
      cases.push({ fields: [operation, args, expected], index, position });
      const key = [operation.replace(/_(?:bytes|file)$/u, ""), ...args].join("\t");
      const earlier = first.get(key);
      if (earlier === undefined) {
        first.set(key, [position, expected]);
      } else if (earlier[1] !== expected) {
        failures.push([index, `${position}: expects '${expected}', ${earlier[0]} expects '${earlier[1]}'`]);
      }
    }
  }
  return { cases, failures };
}

/**
 * Deals the cases of `suites`, or only those `only` names by file, `file:line` or path, in turn to `count` parts, which
 * `start` runs at once, none without a case; one line per bad case or disagreeing pair, by `file:line`.
 * @param {number} count
 * @param {readonly (readonly [string, string])[]} suites
 * @param {string | undefined} only
 * @param {(cases: Case[], part: number) => Promise<Failure[]>} start
 * @returns {Promise<string[]>}
 */
export async function deal(count, suites, only, start) {
  const { cases, failures } = choose(suites, only);
  if (cases.length === 0) {
    return [only === undefined ? "no cases" : `no case matches ${only}`];
  }
  const parts = Array.from({ length: Math.min(count, cases.length) }, (_, part) =>
    cases.filter(({ index }) => index % count === part),
  );
  const found = await Promise.all(parts.map(start));
  // The sort is stable: a case's disagreement stays before its failure.
  return [...failures, ...found.flat()].sort(([a], [b]) => a - b).map(([, line]) => line);
}

/**
 * Runs `cases` in order, announcing each position first; a line per failing case.
 * @param {Api} api
 * @param {Environment} environment
 * @param {readonly Case[]} cases
 * @returns {Promise<Failure[]>}
 */
export async function runPart(api, environment, cases) {
  files = environment;
  /** @type {Failure[]} */
  const failures = [];
  for (const { fields, index, position } of cases) {
    await environment.announce(position);
    if (fields === undefined) {
      continue;
    }
    const [operation, args, expected] = fields;
    digesting =
      environment.digest === undefined || !position.startsWith("save.tsv:")
        ? undefined
        : { position, args: args.join("\t"), count: 0, digest: environment.digest };
    const failure = await check(api, environment, operation, args, expected);
    if (failure !== undefined) {
      failures.push([index, `${position}: ${failure}`]);
    }
  }
  return failures;
}

/**
 * Runs the cases of `suites`, or only those `only` names, in one part; its lines are {@link deal}'s.
 * @param {Api} api
 * @param {Environment} environment
 * @param {readonly (readonly [string, string])[]} suites
 * @param {string} [only]
 * @returns {Promise<string[]>}
 */
export async function run(api, environment, suites, only) {
  return deal(1, suites, only, async (cases) => runPart(api, environment, cases));
}
