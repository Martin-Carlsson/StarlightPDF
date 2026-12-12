// Runs the conformance suite (tests/conformance/*.tsv) through the package, in Node.js or a browser.
import { decode, inflate, pixel, unlzw } from "./decode.mjs";

/**
 * @import { Api, Boundary, Deviation, Document, DrawImageOptions, InfoDictionary, ObjectId, Page, PdfError, RenderOptions, ResourcePolicy, SaveOptions, SaveReport, Sink, Source, SplitOptions } from "./api.mts"
 * @typedef {object} Environment Where case files come from and case positions go.
 * @property {(path: string) => Promise<Uint8Array>} bytes The bytes of the file at `path`.
 * @property {(path: string) => Promise<Source | string>} file A source over the file at `path`, or the outcome.
 * @property {(position: string) => Promise<void>} announce Prints `position` before its case runs.
 * @typedef {(api: Api, document: Document, given: Map<string, string>, close: () => Promise<void>) => Promise<string>} Read
 * @typedef {{ needs: string[], read: Read, takes: string[] }} Family
 * @typedef {{ name: string } | { ref: ObjectId } | { dict: Map<string, Obj> } | { array: Obj[] } | { other: string }} Obj
 */

/** Each limit's argument and option name. @type {[string, string][]} */
const LIMITS = [
  ["decoded_limit", "decodedLimit"],
  ["depth_limit", "depthLimit"],
  ["object_limit", "objectLimit"],
  ["warning_limit", "warningLimit"],
];
/** The expected value of a save no larger than one with the same options but `color_space`. */
const PLAIN = "no-larger-than-plain";
/** The expected value of a save whose warnings a render records too. */
const WITHIN = "within-render";
/** The keys every operation that opens a file takes. */
const OPEN = new Set(["password", "strict", ...LIMITS.map(([key]) => key)]);
/** The keys without a value. */
const FLAGS = new Set([
  "allow_loss",
  "break_signatures",
  "cancel",
  "closed",
  "counted",
  "decode",
  "details",
  "filter",
  "ignore_orientation",
  "inflate",
  "saved",
  "sfnt_checksums",
  "sha256",
  "strict",
  "unlzw",
]);
/** Each `box=` value. */
const BOXES = ["Art", "Bleed", "Crop", "Media", "Trim"];
/** Each `by=` value. */
const SPLITS = ["Bookmarks", "Pages", "Ranges", "Size"];
/** Each `cipher=` value. */
const CIPHERS = ["Aes128", "Aes256", "Rc4", "Unencrypted"];
/** Each `color_space=` value. */
const COLOR_SPACES = ["Cmyk", "Gray", "Rgb"];
/** Each `format=` value of `draw_image`. */
const FORMATS = ["Gif", "Jpeg", "Png"];
/** Each `format=` value of `render`. */
const RASTERS = ["Heif", "Jpeg", "Png", "Tiff"];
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
/** The save options' keys. */
const SAVE = [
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
  "standards",
  "user_password",
  "version",
];
/** The split options' keys. */
const SPLIT = ["allow_loss", "by", "count", "starts"];
/** The keys `draw_image` takes. */
const DRAW = [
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
/** The keys `render` takes besides those of open. */
const RENDER = [
  "cancel",
  "closed",
  "color_space",
  "counted",
  "fit",
  "format",
  "index",
  "quality",
  "read",
  "resolution",
  "usage",
];
/** An expected render: its size, then each pixel named and its colour. */
const PIXELS = /^\d+x\d+(?: \d+,\d+=(?:[0-9a-f]{2}|[0-9a-f]{6})(?:~\d+)?)+$/u;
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
/** White-space and delimiter characters (ISO 32000-2:2020, 7.2.3). */
const [WHITE, DELIMITERS] = ["\0\t\n\f\r ", "()<>[]{}/%"];

/** The largest values of the core's `u8`, `u16` and `u32`. */
const [U8, U16, U32] = [0xff, 0xffff, 0xffff_ffff];

/**
 * An integer case value, `[0-9]+`, at most `most`: the largest the core's type for it holds, and 2^53 - 1, so that no
 * runner passes the core a value it cannot hold.
 * @type {(text: string | undefined, most?: number) => number}
 */
function integer(text, most = Number.MAX_SAFE_INTEGER) {
  if (text === undefined || !/^[0-9]+$/u.test(text) || Number(text) > most) {
    throw new Error(`bad number '${text}'`);
  }
  return Number(text);
}

/** `integer` at most `most`. @type {(most: number) => (text: string) => number} */
function upTo(most) {
  return (text) => integer(text, most);
}

/** A real case value, `-?([0-9]+(\.[0-9]*)?|\.[0-9]+)`. @type {(text: string | undefined) => number} */
function real(text) {
  if (text === undefined || !/^-?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)$/u.test(text) || !Number.isFinite(Number(text))) {
    throw new Error(`bad number '${text}'`);
  }
  return Number(text);
}

/**
 * The items of `text` split at `separator`, each read by `item`; none for empty text when `empty`.
 * @template T
 * @param {(text: string) => T} item
 * @param {string} separator
 * @param {boolean} empty
 * @returns {(text: string) => T[]}
 */
function listOf(item, separator, empty) {
  return (text) => (empty && text === "" ? [] : text.split(separator).map((part) => item(part)));
}

/** `text`, failing unless `names` holds it. @type {(names: readonly string[]) => (text: string) => string} */
function oneOf(names) {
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
function decimal(value) {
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
function rounded(value) {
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
function hex(bytes) {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** SHA-256 (FIPS 180-4) of `bytes` as lowercase hex. @type {(bytes: Uint8Array) => Promise<string>} */
async function sha256(bytes) {
  return hex(new Uint8Array(await crypto.subtle.digest("SHA-256", new Uint8Array(bytes))));
}

/** The object `id=` names. @type {(given: Map<string, string>) => ObjectId} */
function objectId(given) {
  return idOf(given.get("id") ?? "");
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
async function streamBytes(api, document, id, decode) {
  const sink = await api.Sink.inMemory();
  await document.streamData(sink, { decode, id });
  return sink.takeBytes();
}

/** The data of the stream `id=` names. @type {(api: Api, document: Document, given: Map<string, string>, decode: boolean) => Promise<Uint8Array>} */
async function streamData(api, document, given, decode) {
  return streamBytes(api, document, objectId(given), decode);
}

/** `rect` as `x y width height`. @type {(rect: { x: number, y: number, width: number, height: number }) => string} */
function rect(rect) {
  return [rect.x, rect.y, rect.width, rect.height].map(decimal).join(" ");
}

/** The sum of `data` as big-endian 32-bit words, zero-padded to a multiple of 4 bytes. @type {(data: Uint8Array) => number} */
function wordSum(data) {
  let total = 0;
  for (let at = 0; at < data.length; at += 4) {
    const word = [0, 1, 2, 3].reduce((value, place) => value * 256 + (data[at + place] ?? 0), 0);
    total = (total + word) % 0x100000000;
  }
  return total;
}

/**
 * Whether the checksums of the sfnt `font` balance (ISO/IEC 14496-22, the table directory and head): `balanced` when
 * each table's recorded checksum is its data's, head's counted with checkSumAdjustment 0, and the whole font adds to
 * 0xB1B0AFBA; else `unbalanced` and the tags that do not, `whole` for the font; `malformed` where the directory does
 * not fit.
 * @type {(font: Uint8Array) => string}
 */
function sfntChecksums(font) {
  const view = new DataView(font.buffer, font.byteOffset, font.byteLength);
  /** @type {string[]} */
  const wrong = [];
  let head = false;
  try {
    for (let index = 0, count = view.getUint16(4); index < count; index++) {
      const record = 12 + 16 * index;
      const [recorded, offset, length] = [
        view.getUint32(record + 4),
        view.getUint32(record + 8),
        view.getUint32(record + 12),
      ];
      const tag = String.fromCharCode(...font.subarray(record, record + 4));
      const data = font.slice(offset, offset + length);
      if (data.length !== length) {
        throw new RangeError("a table past the end");
      }
      if (tag === "head") {
        head = true;
        new DataView(data.buffer).setUint32(8, 0);
      }
      if (wordSum(data) !== recorded) {
        wrong.push(tag);
      }
    }
  } catch (error) {
    if (error instanceof RangeError) {
      return "malformed";
    }
    throw error;
  }
  if (!head || wordSum(font) !== 0xb1b0afba) {
    wrong.push("whole");
  }
  return wrong.length === 0 ? "balanced" : `unbalanced ${wrong.join(" ")}`;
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
async function image(api, document, given) {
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

/** Counts the pages and, with `id=`, reads that object and any stored stream data. @type {(api: Api, document: Document, given: Map<string, string>) => Promise<void>} */
async function touch(api, document, given) {
  await document.pageCount();
  if (given.has("id")) {
    await document.object({ id: objectId(given) });
    try {
      await streamData(api, document, given, false);
    } catch (error) {
      if (!(error instanceof api.PdfError && error.code === "InvalidArgument")) {
        throw error;
      }
    }
  }
}

/** Per operation: the keys it takes, those it needs, and what it reads after open, calling `close` right before its read call. */
const FAMILIES = new Map(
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
    ["object", { needs: [], read: readObject, takes: ["closed", "id", "path"] }],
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
        takes: ["box", "closed", "counted", "index"],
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
        takes: ["closed", "counted", "index"],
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
          const found = [];
          for await (const deviation of document.warnings()) {
            found.push(given.has("details") ? detailed(deviation) : deviation.clause);
          }
          return found.join(";") || "none";
        },
        takes: ["closed", "details", "id"],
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
    ["color_space", oneOf(COLOR_SPACES)],
    ["delete", listOf(integer, ",", false)],
    ["except", listOf(places, ";", false)],
    ["find", (text) => hexBytes(text, false)],
    ["id", idOf],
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
    ["standards", listOf(oneOf(STANDARDS), ",", true)],
    ["starts", listOf(upTo(U32), ",", true)],
    ["usage", oneOf(USAGES)],
    ["version", version],
    ...["decoded_limit", "do", "object_limit"].map(
      (key) => /** @type {[string, (text: string) => unknown]} */ ([key, integer]),
    ),
    ...["image_quality", "quality"].map((key) => /** @type {[string, (text: string) => unknown]} */ ([key, upTo(U8)])),
    ...[
      "count",
      "depth_limit",
      "draws",
      "fit",
      "frame",
      "image_resolution",
      "index",
      "part",
      "resolution",
      "warning_limit",
    ].map((key) => /** @type {[string, (text: string) => unknown]} */ ([key, upTo(U32)])),
    ...["height", "opacity", "page_height", "page_width", "width", "x", "y"].map(
      (key) => /** @type {[string, (text: string) => unknown]} */ ([key, real]),
    ),
  ]),
);

/** The bytes of whole hex pairs `text`, which may be empty when `empty`. @type {(text: string, empty: boolean) => Uint8Array} */
function hexBytes(text, empty) {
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
 * The keys and values of `options`, each of `takes` once, each value of the grammar `VALUES` or `values` gives it;
 * fails unless `needs` are among them.
 * @param {string[]} options
 * @param {Set<string>} takes
 * @param {string[]} needs
 * @param {[string, (text: string) => unknown][]} [values] `format=` and `read=`.
 * @returns {Map<string, string>}
 */
function parse(options, takes, needs, values = []) {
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
    given.set(key, value);
  }
  const missing = needs.filter((key) => !given.has(key));
  if (missing.length > 0) {
    throw new Error(`needs ${missing.join(", ")}`);
  }
  return given;
}

/** Fails unless save options come with `saved` or `part=`, split options with `part=`, not both. @type {(given: Map<string, string>) => void} */
function combine(given) {
  const saved = given.has("saved");
  const part = given.has("part");
  /** @type {(keys: string[]) => boolean} */
  const lone = (keys) => keys.some((key) => key !== "allow_loss" && given.has(key));
  if (
    (saved && part) ||
    (lone(SAVE) && !saved && !part) ||
    (lone(SPLIT) && !part) ||
    (given.has("allow_loss") && !saved && !part)
  ) {
    throw new Error("save options need saved or part=, split options part=, and not both");
  }
}

/** The comma-separated names of `text`; none for empty text. @type {(text: string | undefined) => string[]} */
function names(text) {
  return text === undefined || text === "" ? [] : text.split(",");
}

/** A progress callback that returns false after `allowed` calls, or on more done than a known total. @type {(allowed: number) => (done: number, total: number) => boolean} */
function bounded(allowed) {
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
async function save(document, sink, given) {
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

/** Saves `document` twice to memory; the bytes, failing unless both are the same. @type {(api: Api, document: Document, given: Map<string, string>) => Promise<Uint8Array>} */
async function twice(api, document, given) {
  const saved = [];
  for (let round = 0; round < 2; round += 1) {
    const sink = await api.Sink.inMemory();
    await save(document, sink, given);
    saved.push(await sink.takeBytes());
  }
  const [first = new Uint8Array(), second = new Uint8Array()] = saved;
  if (first.length !== second.length || first.some((byte, at) => byte !== second[at])) {
    throw new Error("two saves give different bytes");
  }
  return first;
}

/** The resource policy of the limits `given`, or null. @type {(api: Api, given: Map<string, string>) => Promise<ResourcePolicy | null>} */
async function policyOf(api, given) {
  const limits = Object.fromEntries(
    LIMITS.filter(([key]) => given.has(key)).map(([key, name]) => [name, integer(given.get(key))]),
  );
  return Object.keys(limits).length === 0 ? null : api.ResourcePolicy.create(limits);
}

/** Opens `made` with the open options `given`. @type {(api: Api, made: Source, given: Map<string, string>) => Promise<Document>} */
async function open(api, made, given) {
  const policy = await policyOf(api, given);
  const password = given.get("password");
  const options = {
    ...(password === undefined ? {} : { password }),
    ...(given.has("strict") ? { strict: true } : {}),
  };
  if (Object.keys(options).length > 0) {
    return api.Document.open(made, policy, options);
  }
  return policy === null ? api.Document.open(made) : api.Document.open(made, policy);
}

/** Opens `bytes` with the open options `given`. @type {(api: Api, bytes: Uint8Array, given: Map<string, string>) => Promise<Document>} */
async function reopen(api, bytes, given) {
  return open(api, await api.Source.fromBytes(bytes), given);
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
async function picked(document, given) {
  const index = integer(given.get("part"));
  const part = (await split(document, given))[index];
  if (part === undefined) {
    throw new Error(`no part ${index}`);
  }
  return part;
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
  const reads = [["read", oneOf([...IMAGE_READS, "layout", "size", "warnings"])]];
  /** @type {Map<string, string>} */
  let given;
  if (name === "save") {
    given = parse(options, new Set([...OPEN, ...SAVE, "closed", "read"]), [], reads);
  } else if (name === "split") {
    given = parse(options, new Set([...OPEN, ...SPLIT, "closed"]), []);
  } else if (family === undefined) {
    throw new Error(`unknown family '${name}'`);
  } else {
    const takes = new Set([...OPEN, ...family.takes, "saved", "part", ...SAVE, ...SPLIT]);
    given = parse(options, takes, family.needs, reads);
    combine(given);
  }
  const made = await sourceOf(api, environment, file, path);
  if (typeof made === "string") {
    return made;
  }
  let document = await open(api, made, given);
  if ([...given.keys()].some((key) => key.startsWith("set_"))) {
    await document.setInfoDictionary(
      Object.fromEntries(
        INFO.filter((key) => given.has(`set_${key}`)).map((key) => [key, given.get(`set_${key}`) ?? ""]),
      ),
    );
  }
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
    if (read === "warnings") {
      return withinRender(api, document, await open(api, made, given), given, expected);
    }
    throw new Error(`save cannot read ${read}`);
  }
  if (name === "save") {
    const report = await save(document, await api.Sink.inMemory(), given);
    return report.brokenSignatures.join(",") || "ok";
  }
  if (name === "split") {
    const counts = await Promise.all(
      (await split(document, given)).map(async (part) => String(await part.pageCount())),
    );
    return counts.join(" ") || "none";
  }
  if (given.has("saved")) {
    document = await reopen(api, await twice(api, document, given), given);
  } else if (given.has("part")) {
    // There allow_loss is the split's.
    const saving = new Map([...given].filter(([key]) => key !== "allow_loss"));
    document = await reopen(api, await twice(api, await picked(document, given), saving), given);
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

/** Whether the module lacks rendering and `given` save options need it: subsetting fonts, or changing images or colours. @type {(api: Api, given: Map<string, string>) => Promise<boolean>} */
async function needsRendering(api, given) {
  const needs =
    names(given.get("optimizations")).includes("SubsetFonts") ||
    ["color_space", "image_quality", "image_resolution"].some((key) => given.has(key));
  return needs && !(await api.capabilities()).includes("Rendering");
}

/**
 * A save with `given` options, which need rendering, in a module without it: `expected` when it fails
 * `CapabilityMissing` and leaves `document` as before, the code when it fails otherwise.
 * @type {(api: Api, document: Document, given: Map<string, string>, expected: string) => Promise<string>}
 */
async function withoutRendering(api, document, given, expected) {
  // One that no signature or encryption of the source stops, as neither comes before `CapabilityMissing`.
  const plain = new Map([
    ["break_signatures", ""],
    ["cipher", "Unencrypted"],
  ]);
  const before = await snapshot(api, document, plain);
  try {
    await save(document, await api.Sink.inMemory(), given);
  } catch (error) {
    if (!(error instanceof api.PdfError)) {
      throw error;
    }
    if (error.code !== "CapabilityMissing") {
      return error.code;
    }
    const after = await snapshot(api, document, plain);
    if (after.length !== before.length || after.some((byte, at) => byte !== before[at])) {
      throw new Error("CapabilityMissing with the document changed");
    }
    return expected;
  }
  throw new Error("saved without rendering");
}

/** How many bytes a save with `given` options writes; fails unless its report counts them. @type {(api: Api, document: Document, given: Map<string, string>) => Promise<number>} */
async function written(api, document, given) {
  const sink = await api.Sink.inMemory();
  const report = await save(document, sink, given);
  const count = (await sink.takeBytes()).length;
  if (report.length !== count) {
    throw new Error(`a report of ${report.length} bytes for ${count} written`);
  }
  return count;
}

/**
 * `no-larger` when a save with `given` options writes no more bytes than one with the defaults, else
 * `larger by N`; where `expected` is `no-larger-than-plain`, that when it writes no more than one with `given` but
 * `color_space`, else `larger than plain by N`.
 * @type {(api: Api, document: Document, given: Map<string, string>, expected: string) => Promise<string>}
 */
async function size(api, document, given, expected) {
  if (expected === PLAIN) {
    const plain = new Map([...given].filter(([key]) => key !== "color_space"));
    const more = (await written(api, document, given)) - (await written(api, document, plain));
    return more > 0 ? `larger than plain by ${more}` : PLAIN;
  }
  const more = (await written(api, document, given)) - (await written(api, document, new Map()));
  return more > 0 ? `larger by ${more}` : "no-larger";
}

/**
 * The clause and message of each warning `document` holds.
 * @type {(document: Document) => Promise<[string, string][]>}
 */
async function recorded(document) {
  /** @type {[string, string][]} */
  const found = [];
  for await (const deviation of document.warnings()) {
    found.push([deviation.clause, deviation.message]);
  }
  return found;
}

/**
 * `within-render` when each warning a save of `document` with `given` options records is one, of its clause and
 * message, that a render of every page of `fresh`, the same file opened again, records; else the clauses of those it
 * does not.
 * @type {(api: Api, document: Document, fresh: Document, given: Map<string, string>, expected: string) => Promise<string>}
 */
async function withinRender(api, document, fresh, given, expected) {
  if (expected !== WITHIN) {
    throw new Error(`bad expected value '${expected}'`);
  }
  await save(document, await api.Sink.inMemory(), given);
  const saved = await recorded(document);
  await everyPage(api, fresh, {});
  const drawn = await recorded(fresh);
  const missing = saved
    .filter(([clause, message]) => !drawn.some((other) => other[0] === clause && other[1] === message))
    .map(([clause]) => clause);
  return missing.length > 0 ? `not in a render: ${missing.join(";")}` : WITHIN;
}

/** Whether `byte` is white space (ISO 32000-2:2020, 7.2.3), or with `ascii` the white space Rust trims. @type {(byte: number | undefined, ascii?: boolean) => boolean} */
function white(byte, ascii = false) {
  return byte !== undefined && (ascii ? " \t\n\f\r" : WHITE).includes(String.fromCharCode(byte));
}

/** Whether `byte` is a decimal digit. @type {(byte: number | undefined) => boolean} */
function digit(byte) {
  return byte !== undefined && byte >= 0x30 && byte <= 0x39;
}

/** Where the next `N G obj` at or after `from` starts, and where its body starts after `obj` (ISO 32000-2:2020, 7.3.10). @type {(saved: Uint8Array, from: number) => [number, number] | undefined} */
function header(saved, from) {
  for (let search = from; ;) {
    const at = find(saved, latin1("obj"), search);
    if (at < 0) {
      return undefined;
    }
    search = at + "obj".length;
    const after = saved[search];
    if (after !== undefined && !white(after) && !"<[(/".includes(String.fromCharCode(after))) {
      continue;
    }
    /** The index after the run of bytes before `end` that `kind` holds. @type {(end: number, kind: (byte: number | undefined) => boolean) => number} */
    const back = (end, kind) => {
      let start = end;
      while (start > 0 && kind(saved[start - 1])) {
        start -= 1;
      }
      return start;
    };
    const generation = back(at, (byte) => white(byte, true));
    const spaced = back(generation, digit);
    const number = back(spaced, (byte) => white(byte, true));
    const start = back(number, digit);
    if (spaced < generation && number < spaced && start < number && (start === 0 || white(saved[start - 1]))) {
      return [start, search];
    }
  }
}

/**
 * The object whose body starts at `body`, after its `obj`, and where the bytes after its `endobj` start; a stream's data
 * ends where its direct `Length` says (ISO 32000-2:2020, 7.3.8.1, 7.3.10).
 * @type {(saved: Uint8Array, body: number) => [number, { data: Uint8Array | undefined, value: Obj }]}
 */
function topObject(saved, body) {
  const where = `an object at ${body}`;
  const end = find(saved, latin1("endobj"), body);
  if (end < 0) {
    throw new Error(`${where}: no endobj`);
  }
  const keyword = find(saved, latin1("stream"), body);
  /** @type {(until: number) => Obj} */
  const parsed = (until) => parseObject(tokens(new TextDecoder("latin1").decode(saved.subarray(body, until))), 0)[0];
  if (keyword < 0 || keyword >= end) {
    return [end + "endobj".length, { data: undefined, value: parsed(end) }];
  }
  const value = parsed(keyword);
  const after = keyword + "stream".length;
  const eol = saved[after] === 13 && saved[after + 1] === 10 ? 2 : saved[after] === 10 ? 1 : 0;
  const length = entry(value, "Length");
  if (eol === 0 || length === undefined || !("other" in length) || !/^\d+$/u.test(length.other)) {
    throw new Error(`${where}: no end of line after stream, or no direct Length`);
  }
  const begin = after + eol;
  const stop = begin + Number(length.other);
  let rest = stop;
  while (white(saved[rest])) {
    rest += 1;
  }
  if (stop > saved.length || find(saved.subarray(rest, rest + "endstream".length), latin1("endstream"), 0) !== 0) {
    throw new Error(`${where}: no endstream where Length ends`);
  }
  const close = find(saved, latin1("endobj"), stop);
  if (close < 0) {
    throw new Error(`${where}: no endobj`);
  }
  return [close + "endobj".length, { data: saved.subarray(begin, stop), value }];
}

/** The objects the object stream `top` holds: its `N`, once its data, inflated by the runner, starts with `N` pairs of numbers before `First` (ISO 32000-2:2020, 7.5.7). @type {(top: { data: Uint8Array | undefined, value: Obj }) => number} */
function members(top) {
  /** @type {(key: string) => number | undefined} */
  const whole = (key) => {
    const found = entry(top.value, key);
    return found !== undefined && "other" in found && /^\d+$/u.test(found.other) ? Number(found.other) : undefined;
  };
  const [count, first] = [whole("N"), whole("First")];
  if (count === undefined || first === undefined) {
    throw new Error("an object stream without a direct N and First");
  }
  if (entry(top.value, "DecodeParms") !== undefined) {
    throw new Error("an object stream with DecodeParms");
  }
  const stored = top.data ?? new Uint8Array();
  const filter = filters(entry(top.value, "Filter"));
  if (filter !== "none" && filter !== "FlateDecode") {
    throw new Error(`an object stream filtered by ${filter}`);
  }
  const data = filter === "none" ? stored : inflate([stored]);
  if (first > data.length) {
    throw new Error("an object stream shorter than First");
  }
  const pairs = tokens(new TextDecoder("latin1").decode(data.subarray(0, first)));
  if (pairs.length !== 2 * count || !pairs.every((word) => /^\d+$/u.test(word))) {
    throw new Error("an object stream whose pairs before First are not N");
  }
  return count;
}

/** `table` or `stream`: what the cross-reference section `startxref` names is (ISO 32000-2:2020, 7.5.4, 7.5.5, 7.5.8). @type {(saved: Uint8Array) => string} */
function crossReference(saved) {
  const bad = "no cross-reference section at startxref";
  const text = new TextDecoder("latin1").decode(saved);
  const digits = /^[\0\t\n\f\r ]*([0-9]+)/u.exec(text.slice(text.lastIndexOf("startxref") + "startxref".length));
  if (!text.includes("startxref") || digits?.[1] === undefined || Number(digits[1]) > saved.length) {
    throw new Error(bad);
  }
  const offset = Number(digits[1]);
  if (text.startsWith("xref", offset)) {
    return "table";
  }
  const found = header(saved, offset);
  if (found === undefined || found[0] !== offset) {
    throw new Error(bad);
  }
  const { data, value } = topObject(saved, found[1])[1];
  const kind = entry(value, "Type");
  if (kind === undefined || !("name" in kind) || kind.name !== "XRef" || data === undefined) {
    throw new Error(bad);
  }
  return "stream";
}

/** `top=K packed=M xref=table|stream`: the objects `saved` holds at its top level, those its object streams hold, inflated by the runner, and the kind of its last cross-reference section (ISO 32000-2:2020, 7.5.7, 7.5.8). @type {(saved: Uint8Array) => string} */
function layout(saved) {
  const objects = [];
  for (let found = header(saved, 0); found !== undefined;) {
    const [next, top] = topObject(saved, found[1]);
    objects.push(top);
    found = header(saved, next);
  }
  let packed = 0;
  for (const top of objects) {
    const kind = entry(top.value, "Type");
    if (kind !== undefined && "name" in kind && kind.name === "ObjStm") {
      packed += members(top);
    }
  }
  return `top=${objects.length} packed=${packed} xref=${crossReference(saved)}`;
}

/** `token` where `image` has its colour within its tolerance, else the colour it has. @type {(image: import("./decode.mjs").Image, token: string) => string} */
function matched(image, token) {
  const [place = "", value = ""] = token.split("=");
  const [colour = "", allowed = "0"] = value.split("~");
  const [column, row] = place.split(",");
  const found = pixel(image, integer(column), integer(row));
  if (found === undefined) {
    return `${place}=none`;
  }
  const wanted = stringBytes(`<${colour}>`);
  const tolerance = integer(allowed, U8);
  const close =
    found.length === wanted.length && found.every((have, at) => Math.abs(have - (wanted[at] ?? Infinity)) <= tolerance);
  return close ? token : `${place}=${hex(found)}`;
}

/**
 * Renders the page as `args` say, `counted` counting the pages first, `closed` closing after getting it; its size and,
 * of the pixels `expected` names, each one's token or true colour.
 * @param {Api} api
 * @param {Environment} environment
 * @param {boolean} file
 * @param {string[]} args
 * @param {string} expected
 * @returns {Promise<string>}
 */
async function rendered(api, environment, file, args, expected) {
  const [path, ...options] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  if (options.includes("saved")) {
    return compared(api, environment, file, path, options, expected);
  }
  // `cancel=N` is `cancel` letting N progress calls through.
  const counts = options.filter((arg) => arg.startsWith("cancel=")).map((arg) => arg.slice("cancel=".length));
  if (!counts.every((count) => /^[0-9]+$/u.test(count))) {
    throw new Error(`bad cancel '${counts.join(" ")}'`);
  }
  const allowed = counts.map((count) => integer(count));
  const named = options.map((arg) => (arg.startsWith("cancel=") ? "cancel" : arg));
  const given = parse(named, new Set([...OPEN, ...RENDER, "part", ...SPLIT]), [], [["format", oneOf(RASTERS)]]);
  if (!given.has("part") && SPLIT.some((key) => given.has(key))) {
    throw new Error("split options need part=");
  }
  const reads = given.get("read");
  if (reads !== undefined && reads !== "warnings") {
    throw new Error(`bad read '${reads}'`);
  }
  const code = /^[A-Za-z]+$/u.test(expected);
  if (reads === undefined && !code && !PIXELS.test(expected)) {
    throw new Error(`bad expected value '${expected}'`);
  }
  // Names checked by parse.
  const rendering = /** @type {RenderOptions} */ ({
    ...(given.has("color_space") ? { colorSpace: given.get("color_space") ?? "" } : {}),
    ...(given.has("fit") ? { fit: integer(given.get("fit")) } : {}),
    ...(given.has("format") ? { format: given.get("format") ?? "" } : {}),
    ...(given.has("quality") ? { quality: integer(given.get("quality")) } : {}),
    ...(given.has("resolution") ? { resolution: integer(given.get("resolution")) } : {}),
    ...(given.has("usage") ? { usage: given.get("usage") ?? "" } : {}),
  });
  const capable = (await api.capabilities()).includes("Rendering");
  /** @type {Document} */
  let document;
  /** @type {Page} */
  let shown;
  try {
    const made = await sourceOf(api, environment, file, path);
    if (typeof made === "string") {
      if (!capable) {
        throw new Error(`${made} before the render`);
      }
      return made;
    }
    const opened = await open(api, made, given);
    document = given.has("part") ? await picked(opened, given) : opened;
    if (given.has("counted")) {
      await document.pageCount();
    }
    shown = await document.page({ index: integer(given.get("index") ?? "0") });
    if (given.has("closed")) {
      await document.close();
    }
  } catch (error) {
    // The render never ran: without rendering the case cannot pass.
    if (!capable && error instanceof api.PdfError) {
      throw new Error(`${error.code} before the render`);
    }
    throw error;
  }
  const sink = await api.Sink.inMemory();
  let calls = 0;
  const stop = () => {
    calls += 1;
    return calls <= (allowed[0] ?? 0);
  };
  const drawing = shown.render(sink, given.has("cancel") ? stop : null, rendering);
  // A closed document fails before the capability is checked.
  if (!capable && !given.has("closed")) {
    return missing(api, drawing, expected);
  }
  await drawing;
  const image = await decode(await sink.takeBytes());
  if (image.jpeg !== (given.get("format") === "Jpeg")) {
    throw new Error("the file is of another format");
  }
  if (reads !== undefined) {
    const warnings = FAMILIES.get("warnings");
    if (warnings === undefined) {
      throw new Error("no warnings family");
    }
    return warnings.read(api, document, given, async () => {});
  }
  const tokens = code ? [] : expected.split(" ").slice(1);
  return [`${image.width}x${image.height}`, ...tokens.map((token) => matched(image, token))].join(" ");
}

/** `expected` when `attempt`, which needs rendering, fails `CapabilityMissing` in a module without it. @type {(api: Api, attempt: Promise<unknown>, expected: string) => Promise<string>} */
async function missing(api, attempt, expected) {
  try {
    await attempt;
  } catch (error) {
    if (!(error instanceof api.PdfError)) {
      throw error;
    }
    if (error.code === "CapabilityMissing") {
      return expected;
    }
    throw new Error(`${error.code} without rendering, not CapabilityMissing`);
  }
  throw new Error("ok without rendering, not CapabilityMissing");
}

/**
 * Every page rendered as `options` say, before and after a save with the save options among them, compared as `expected`
 * says: `same` or `same~T`, every channel of every pixel within T (default 0) of the source's; `grey~T`, every pixel grey
 * and within T of the source's rendered grey (ISO 32000-2:2020, 10.4.2.2); an error code's name, as `same`. Gives
 * `expected`, `same` for a code, when it holds, else what differs.
 * @param {Api} api
 * @param {Environment} environment
 * @param {boolean} file
 * @param {string} path
 * @param {string[]} options
 * @param {string} expected
 * @returns {Promise<string>}
 */
async function compared(api, environment, file, path, options, expected) {
  const code = /^[A-Z][A-Za-z]*$/u.test(expected);
  if (!code && !/^(?:same(?:~[0-9]+)?|grey~[0-9]+)$/u.test(expected)) {
    throw new Error(`bad expected value '${expected}'`);
  }
  const holds = code ? "same" : expected;
  const own = new Set(["resolution", "saved", "usage"]);
  /** @type {(arg: string) => boolean} */
  const ours = (arg) => own.has(arg.split("=")[0] ?? "");
  const chosen = parse(options.filter(ours), own, []);
  const given = parse(
    options.filter((arg) => !ours(arg)),
    new Set([...OPEN, ...SAVE, "set_title"]),
    [],
  );
  const tilde = holds.indexOf("~");
  const tolerance = tilde < 0 ? 0 : integer(holds.slice(tilde + 1), U8);
  const grey = holds.startsWith("grey");
  const rendering = /** @type {RenderOptions} */ ({
    ...(chosen.has("resolution") ? { resolution: integer(chosen.get("resolution")) } : {}),
    ...(chosen.has("usage") ? { usage: chosen.get("usage") ?? "" } : {}),
  });
  const made = await sourceOf(api, environment, file, path);
  if (typeof made === "string") {
    return made;
  }
  const document = await open(api, made, given);
  if (given.has("set_title")) {
    await document.setInfoDictionary({ title: given.get("set_title") ?? "" });
  }
  if (!(await api.capabilities()).includes("Rendering")) {
    if (await needsRendering(api, given)) {
      return withoutRendering(api, document, given, expected);
    }
    const saved = await reopen(api, await twice(api, document, given), given);
    try {
      await everyPage(api, saved, rendering);
    } catch (error) {
      if (error instanceof api.PdfError && error.code === "CapabilityMissing") {
        return expected;
      }
      throw error;
    }
    throw new Error("rendered without rendering");
  }
  const before = await everyPage(api, document, { ...rendering, colorSpace: grey ? "Gray" : "Rgb" });
  const saved = await reopen(api, await twice(api, document, given), given);
  const after = await everyPage(api, saved, { ...rendering, colorSpace: "Rgb" });
  if (before.length !== after.length) {
    return `${after.length} pages, not ${before.length}`;
  }
  const faults = [];
  for (const [index, earlier] of before.entries()) {
    const later = after[index] ?? earlier;
    if (earlier.width !== later.width || earlier.height !== later.height) {
      faults.push(`page ${index}: ${later.width}x${later.height}, not ${earlier.width}x${earlier.height}`);
      continue;
    }
    let [coloured, differ, most] = [0, 0, 0];
    for (let at = 0; at < later.width * later.height; at += 1) {
      const was = earlier.samples.subarray(at * earlier.channels, (at + 1) * earlier.channels);
      const now = later.samples.subarray(at * later.channels, (at + 1) * later.channels);
      if (grey && now.some((channel) => channel !== now[0])) {
        coloured += 1;
        continue;
      }
      const worst = Math.max(...Array.from(was, (old, channel) => Math.abs(old - (now[channel] ?? old))));
      if (worst > tolerance) {
        differ += 1;
        most = Math.max(most, worst);
      }
    }
    if (coloured > 0) {
      faults.push(`page ${index}: ${coloured} not grey`);
    }
    if (differ > 0) {
      faults.push(`page ${index}: ${differ} differ by up to ${most}`);
    }
  }
  return faults.join("; ") || holds;
}

/** Each page of `document` rendered with `options` and read back. @type {(api: Api, document: Document, options: RenderOptions) => Promise<import("./decode.mjs").Image[]>} */
async function everyPage(api, document, options) {
  const images = [];
  for (let index = 0; index < (await document.pageCount()); index += 1) {
    const sink = await api.Sink.inMemory();
    await (await document.page({ index })).render(sink, null, options);
    images.push(await decode(await sink.takeBytes()));
  }
  return images;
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
  const saved = await reopen(api, await twice(api, document, new Map()), new Map());
  const boxes = [];
  for (let index = 0; index < (await saved.pageCount()); index += 1) {
    boxes.push(rect(await (await saved.page({ index })).boundary({ kind: "Media" })));
  }
  return boxes.join(";");
}

/** Creates a document of `version=`, inserts each `page=[WxH][@I]`, with `saved` saves and reopens: its version. @type {(api: Api, args: string[]) => Promise<string>} */
async function created(api, args) {
  const [path, ...options] = args;
  if (path !== "-") {
    throw new Error("takes the path -");
  }
  const [pages, given] = sheets(options, ["saved", "version"]);
  const wanted = given.get("version");
  const document = await (wanted === undefined
    ? api.Document.create()
    : api.Document.create(null, { version: version(wanted) }));
  for (const blank of pages) {
    await document.insertBlankPage(blank);
  }
  const result = given.has("saved") ? await reopen(api, await twice(api, document, new Map()), new Map()) : document;
  return (await result.version()).join(".");
}

/** PDF syntax split into tokens (ISO 32000-2:2020, 7.2): strings whole, comments dropped. @type {(syntax: string) => string[]} */
function tokens(syntax) {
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
function parseObject(words, at) {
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
async function objectAt(document, id) {
  return parseObject(tokens(await document.object({ id })), 0)[0];
}

/** The object `value` is, read when it is a reference. @type {(document: Document, value: Obj | undefined) => Promise<Obj>} */
async function resolve(document, value) {
  if (value === undefined) {
    throw new Error("a needed entry is missing");
  }
  return "ref" in value ? objectAt(document, value.ref) : value;
}

/** The value of `key` in `dictionary`, if it is a dictionary holding it. @type {(dictionary: Obj, key: string) => Obj | undefined} */
function entry(dictionary, key) {
  return "dict" in dictionary ? dictionary.dict.get(key) : undefined;
}

/** The token `value` is: a name without its slash, or a number or string. @type {(value: Obj | undefined) => string} */
function text(value) {
  if (value !== undefined && "name" in value) {
    return value.name;
  }
  if (value !== undefined && "other" in value) {
    return value.other;
  }
  throw new Error("a needed name or number is missing");
}

/** The bytes of a string token, hexadecimal or literal (ISO 32000-2:2020, 7.3.4). @type {(token: string) => Uint8Array} */
function stringBytes(token) {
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

/** The name the last `Do` paints and the CTM at each `Do`, `;`-separated: the product of every `cm` in effect (ISO 32000-2:2020, 8.3.4, 8.4.4). @type {(api: Api, document: Document, pageObject: Obj) => Promise<[string, string]>} */
async function painted(api, document, pageObject) {
  const contents = entry(pageObject, "Contents");
  const items = contents !== undefined && "array" in contents ? contents.array : [contents];
  const decoder = new TextDecoder("latin1");
  let content = "";
  for (const item of items) {
    if (item !== undefined && "ref" in item) {
      content += `${decoder.decode(await streamBytes(api, document, item.ref, true))}\n`;
    }
  }
  /** @type {number[][]} */
  const states = [];
  let current = [1, 0, 0, 1, 0, 0];
  /** @type {string[]} */
  const operands = [];
  /** @type {string | undefined} */
  let last;
  /** @type {string[]} */
  const ctms = [];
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
      last = label.slice(1);
      ctms.push(current.map(rounded).join(" "));
    }
    if (/^[A-Za-z'"]/u.test(word)) {
      operands.length = 0;
    } else {
      operands.push(word);
    }
  }
  if (last === undefined) {
    throw new Error("no Do in the page's content");
  }
  return [last, ctms.join(";")];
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
function filters(value) {
  if (value === undefined) {
    return "none";
  }
  return ("array" in value ? value.array : [value]).map(text).join(" ");
}

/** What `read` gives of the image the last `Do` paints on kid `index` of the root page tree node. @type {(api: Api, document: Document, index: number, read: string) => Promise<string>} */
async function imageRead(api, document, index, read) {
  const pageObject = await kid(document, index);
  const [label, ctm] = await painted(api, document, pageObject);
  return imageValue(api, document, await xobject(document, pageObject, label), read, ctm);
}

/** The `XObject` `label` names in `pageObject`'s resources. @type {(document: Document, pageObject: Obj, label: string) => Promise<ObjectId>} */
async function xobject(document, pageObject, label) {
  const resources = await resolve(document, entry(pageObject, "Resources"));
  const found = entry(await resolve(document, entry(resources, "XObject")), label);
  if (found === undefined || !("ref" in found)) {
    throw new Error(`no XObject /${label} on the page`);
  }
  return found.ref;
}

/** What `read` gives of the image `id`; `matrix` is `ctm`, which only a drawn image has. @type {(api: Api, document: Document, id: ObjectId, read: string, ctm: string | undefined) => Promise<string>} */
async function imageValue(api, document, id, read, ctm) {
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

/** Creates a page, draws the image first in `args` as the options after it say, saves, reopens and reads. @type {(api: Api, environment: Environment, args: string[]) => Promise<string>} */
async function drawn(api, environment, args) {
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
      ["read", oneOf([...IMAGE_READS])],
    ],
  );
  const read = given.get("read") ?? "";
  if (!IMAGE_READS.has(read)) {
    throw new Error(`bad read '${read}'`);
  }
  const [pageWidth, pageHeight] = ["page_width", "page_height"].map((key) =>
    given.has(key) ? real(given.get(key)) : undefined,
  );
  const on = given.get("on");
  const index = given.has("index") ? integer(given.get("index")) : 0;
  const document =
    on === undefined
      ? await api.Document.create(await policyOf(api, given))
      : await open(api, await api.Source.fromBytes(await environment.bytes(on)), given);
  const created =
    on === undefined
      ? await document.insertBlankPage({
          ...(pageHeight === undefined ? {} : { height: pageHeight }),
          ...(pageWidth === undefined ? {} : { width: pageWidth }),
        })
      : await document.page({ index });
  const mask = given.has("mask") ? await api.Source.fromBytes(await environment.bytes(given.get("mask") ?? "")) : null;
  /** @type {(key: string) => number | undefined} */
  const optional = (key) => (given.has(key) ? real(given.get(key)) : undefined);
  const [x, y, width, height, opacity] = ["x", "y", "width", "height", "opacity"].map(optional);
  const frame = given.has("frame") ? integer(given.get("frame")) : undefined;
  const format = given.get("format");
  const drawing = /** @type {DrawImageOptions} */ ({
    ...(given.has("ignore_orientation") ? { ignoreOrientation: true } : {}),
    ...(format === undefined ? {} : { format }),
    ...(frame === undefined ? {} : { frame }),
    ...(height === undefined ? {} : { height }),
    ...(opacity === undefined ? {} : { opacity }),
    ...(width === undefined ? {} : { width }),
    ...(x === undefined ? {} : { x }),
    ...(y === undefined ? {} : { y }),
  });
  const image = await api.Source.fromBytes(await environment.bytes(path));
  for (let draw = 0; draw < Math.max(given.has("draws") ? integer(given.get("draws")) : 1, 1); draw += 1) {
    await created.drawImage(image, mask, null, drawing);
  }
  return imageRead(api, await reopen(api, await twice(api, document, new Map()), given), index, read);
}

/** The keys `annotate` takes besides those of open. */
const ANNOTATE = ["closed", "color", "delete", "height", "index", "kind", "quads", "saved", "width", "x", "y"];
/** The keys `redact` takes besides those of open. */
const REDACT = ["bytes", "cancel", "cipher", "closed", "do", "except", "index", "marks", "mode", "pages", "read"];
/** Each `read=` of `redact`, and whether it takes `index=`. */
const REDACT_READS = new Map([
  ["annotations", true],
  ["image_raw", false],
  ["image_samples", false],
  ["mask_samples", false],
  ["ok", false],
  ["painted", true],
  ["pixels", true],
  ["points", true],
  ["render", true],
  ["text", false],
  ["thumb", true],
]);
/** The reads of the `do=`-th image. */
const IMAGE_SAMPLES = new Set(["image_raw", "image_samples", "mask_samples"]);
/** Deepest nesting of forms whose points are counted. */
const DEPTH = 16;
/** The numbers each path operator takes (ISO 32000-2:2020, 8.5.2.1). */
const COORDINATES = new Map([
  ["c", 6],
  ["l", 2],
  ["m", 2],
  ["v", 4],
  ["y", 4],
]);
/** An inline image's data, from ID to EI (ISO 32000-2:2020, 8.9.7). */
const INLINE = /(?:(?<=[\0\t\n\f\r ])|^)ID[\0\t\n\f\r ][^]*?(?<=[\0\t\n\f\r ])EI(?=[\0\t\n\f\r ]|$)/gu;
/** A number (ISO 32000-2:2020, 7.3.3). */
const NUMBER = /^[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)$/u;
/** Whole bytes in hexadecimal. */
const HEX = /^(?:[0-9A-Fa-f]{2})+$/u;
/** A whole string token: literal, or hexadecimal (ISO 32000-2:2020, 7.3.4). */
const STRING = /^(?:\([^]*\)|<[0-9A-Fa-f\0\t\n\f\r ]*>)$/u;

/**
 * @typedef {{ high: number, left: number, low: number, right: number }} Area An axis-aligned area between two x and two y.
 * @typedef {{ api: Api, document: Document, marks: Area[] }} Scene A document and its marks in default user space.
 * @typedef {{ before: import("./decode.mjs").Image | undefined, document: Document, marks: Area[], saved: Uint8Array }} Applied
 */

/** Whether `x`, `y` is inside `area`, not on its edge. @type {(area: Area, x: number, y: number) => boolean} */
function holds(area, x, y) {
  return area.left < x && x < area.right && area.low < y && y < area.high;
}

/** Whether the unit square from `column`, `row` overlaps `area`. @type {(area: Area, column: number, row: number) => boolean} */
function overlaps(area, column, row) {
  return column + 1 > area.left && column < area.right && row + 1 > area.low && row < area.high;
}

/** The numbers of `x,y,w,h`. @type {(text: string) => number[]} */
function places(text) {
  const values = text.split(",").map(real);
  if (values.length !== 4) {
    throw new Error(`bad area '${text}'`);
  }
  return values;
}

/** The area `x,y,w,h`. @type {(place: number[]) => Area} */
function area(place) {
  const [x = 0, y = 0, width = 0, height = 0] = place;
  return { high: y + height, left: x, low: y, right: x + width };
}

/** The page, area and colour, `#rrggbb` or empty, of `page@x,y,w,h[@rrggbb]`. @type {(text: string) => { colour: string, page: number, place: number[] }} */
function mark(text) {
  const [page = "", place = "", ...colour] = text.split("@");
  if (colour.length > 1 || (colour[0] !== undefined && !/^[0-9a-f]{6}$/u.test(colour[0]))) {
    throw new Error(`bad mark '${text}'`);
  }
  return { colour: colour[0] === undefined ? "" : `#${colour[0]}`, page: integer(page, U32), place: places(place) };
}

/** `values` rounded and comma-separated. @type {(values: readonly number[]) => string} */
function joined(values) {
  return values.map(rounded).join(",");
}

/** Page `index`'s annotations as a case gives them, and its marks' areas (ISO 32000-2:2020, 12.5.6.23). @type {(document: Document, index: number) => Promise<[string, Area[]]>} */
async function listing(document, index) {
  const items = [];
  /** @type {Area[]} */
  const marks = [];
  for await (const annotation of (await document.page({ index })).annotations()) {
    const info = await annotation.info();
    const place = [info.x, info.y, info.width, info.height];
    const quads = [...info.quads];
    let item = `${info.kind} ${joined(place)}`;
    if (quads.length > 0) {
      item += ` q=${joined(quads)}`;
    }
    if (info.color !== "") {
      item += ` c=${info.color.replace(/^#/u, "")}`;
    }
    items.push(item);
    if (info.kind !== "Redact") {
      continue;
    }
    if (quads.length === 0) {
      marks.push(area(place));
    }
    for (let start = 0; start < quads.length; start += 8) {
      const quad = quads.slice(start, start + 8);
      const xs = quad.filter((_value, at) => at % 2 === 0);
      const ys = quad.filter((_value, at) => at % 2 === 1);
      marks.push({ high: Math.max(...ys), left: Math.min(...xs), low: Math.min(...ys), right: Math.max(...xs) });
    }
  }
  return [items.join(";") || "none", marks];
}

/** Every page's annotations and marks. @type {(document: Document) => Promise<[string, Area[][]]>} */
async function survey(document) {
  const shown = [];
  const marks = [];
  for (let index = 0; index < (await document.pageCount()); index += 1) {
    const [listed, areas] = await listing(document, index);
    shown.push(listed);
    marks.push(areas);
  }
  return [shown.join("|"), marks];
}

/** The source of the file at `path`, or the outcome when there is none. @type {(api: Api, environment: Environment, file: boolean, path: string) => Promise<Source | string>} */
async function sourceOf(api, environment, file, path) {
  return file ? environment.file(path) : api.Source.fromBytes(await environment.bytes(path));
}

/** Adds and deletes as `args` say, saving if `saved`; page `index=`'s annotations; `closed` closes after getting the page. @type {(api: Api, environment: Environment, file: boolean, args: string[]) => Promise<string>} */
async function annotate(api, environment, file, args) {
  const [path, ...options] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const given = parse(options, new Set([...OPEN, ...ANNOTATE]), ["index"]);
  const adding = ["x", "y", "width", "height", "quads", "color"].some((key) => given.has(key));
  if ((adding && !given.has("kind")) || (given.get("kind") ?? "Redact") !== "Redact") {
    throw new Error("a mark needs kind=Redact");
  }
  const made = await sourceOf(api, environment, file, path);
  if (typeof made === "string") {
    return made;
  }
  let document = await open(api, made, given);
  const index = integer(given.get("index"));
  const shown = await document.page({ index });
  if (given.has("closed")) {
    await document.close();
  }
  if (given.has("kind")) {
    /** @type {(key: string) => number} */
    const value = (key) => (given.has(key) ? real(given.get(key)) : 0);
    const quads = given.get("quads");
    await shown.addAnnotation(null, {
      color: given.get("color") ?? "",
      height: value("height"),
      kind: "Redact",
      quads: quads === undefined ? [] : quads.split(",").map(real),
      width: value("width"),
      x: value("x"),
      y: value("y"),
    });
  }
  if (given.has("delete")) {
    const listed = [];
    for await (const annotation of shown.annotations()) {
      listed.push(annotation);
    }
    for (const nth of (given.get("delete") ?? "").split(",").map((text) => integer(text))) {
      const annotation = listed[nth];
      if (annotation === undefined) {
        throw new Error(`no annotation ${nth}`);
      }
      await annotation.delete();
    }
  }
  if (given.has("saved")) {
    document = await reopen(api, await twice(api, document, new Map()), given);
  }
  return (await listing(document, index))[0];
}

/** `raw` decoded through the filters `names`: none or FlateDecode (RFC 1950). @type {(names: string, raw: Uint8Array) => Uint8Array} */
function unfiltered(names, raw) {
  if (names === "none") {
    return raw;
  }
  if (names === "FlateDecode") {
    return inflate([raw]);
  }
  throw new Error(`a stream filtered by ${names}`);
}

/** The data of the stream `id`, inflated by the runner. @type {(api: Api, document: Document, id: ObjectId) => Promise<Uint8Array>} */
async function decoded(api, document, id) {
  const dictionary = await objectAt(document, id);
  if (entry(dictionary, "DecodeParms") !== undefined) {
    throw new Error("a stream with DecodeParms");
  }
  return unfiltered(filters(entry(dictionary, "Filter")), await streamBytes(api, document, id, false));
}

/** The index of `needle` in `haystack` from `from` on, or -1. @type {(haystack: Uint8Array, needle: Uint8Array, from: number) => number} */
function find(haystack, needle, from) {
  for (let at = from; at + needle.length <= haystack.length; at += 1) {
    if (needle.every((byte, offset) => haystack[at + offset] === byte)) {
      return at;
    }
  }
  return -1;
}

/** The bytes of `text`, a character each. @type {(text: string) => Uint8Array} */
function latin1(text) {
  return Uint8Array.from(text, (character) => character.charCodeAt(0) & 0xff);
}

/** Fails when SECRET is in `saved`, a stream of it once inflated (others as stored) or a string either holds (ISO 32000-2:2020, 7.3.4, 7.3.8, 12.5.6.23). @type {(saved: Uint8Array) => void} */
function keptSecret(saved) {
  const [found, outside] = stored(saved);
  const streamed = found.map(([names, data]) => (names === "FlateDecode" ? unfiltered(names, data) : data));
  const words = [tokens(outside), ...streamed.map(contentTokens)].flat();
  const places = [saved, ...streamed, ...words.filter((word) => STRING.test(word)).map(stringBytes)];
  if (places.some((place) => find(place, latin1("SECRET"), 0) >= 0)) {
    throw new Error("SECRET in the saved file");
  }
}

/** The data of each stream of the file `saved`, decoded by the runner (ISO 32000-2:2020, 7.3.8). @type {(saved: Uint8Array) => Uint8Array[]} */
function streams(saved) {
  return stored(saved)[0].map(([names, data]) => unfiltered(names, data));
}

/** Each stream of the file `saved`, its filters and data as stored, and the file's text without that data (ISO 32000-2:2020, 7.3.8). @type {(saved: Uint8Array) => [[string, Uint8Array][], string]} */
function stored(saved) {
  const decoder = new TextDecoder("latin1");
  /** @type {[string, Uint8Array][]} */
  const found = [];
  /** @type {string[]} */
  const outside = [];
  let kept = 0;
  let from = 0;
  for (let at = find(saved, latin1("stream"), from); at >= 0; at = find(saved, latin1("stream"), from)) {
    const after = at + "stream".length;
    from = after;
    let headEnd = at;
    while (headEnd > 0 && white(saved[headEnd - 1], true)) {
      headEnd -= 1;
    }
    if (headEnd < 2 || saved[headEnd - 2] !== 62 || saved[headEnd - 1] !== 62) {
      continue;
    }
    const eol = saved[after] === 13 && saved[after + 1] === 10 ? 2 : saved[after] === 10 ? 1 : 0;
    if (eol === 0) {
      continue;
    }
    const end = find(saved, latin1("endstream"), after + eol);
    if (end < 0) {
      throw new Error("a stream without endstream");
    }
    from = end + "endstream".length;
    let data = saved.subarray(after + eol, end);
    let opened = headEnd - "obj".length;
    while (opened >= 0 && !(saved[opened] === 111 && saved[opened + 1] === 98 && saved[opened + 2] === 106)) {
      opened -= 1;
    }
    const head = decoder.decode(saved.subarray(opened < 0 ? 0 : opened + "obj".length, headEnd));
    const dictionary = parseObject(tokens(head), 0)[0];
    // A direct Length ends the data, which may itself end in an end-of-line byte (7.3.8.1).
    const length = entry(dictionary, "Length");
    if (length !== undefined && "other" in length && /^\d+$/u.test(length.other)) {
      data = data.subarray(0, Number(length.other));
    } else {
      const tail = data.length >= 2 && data[data.length - 2] === 13 && data[data.length - 1] === 10 ? 2 : 0;
      data = data.subarray(
        0,
        data.length - (tail || (data[data.length - 1] === 10 || data[data.length - 1] === 13 ? 1 : 0)),
      );
    }
    outside.push(decoder.decode(saved.subarray(kept, after + eol)));
    kept = end;
    found.push([filters(entry(dictionary, "Filter")), data]);
  }
  outside.push(decoder.decode(saved.subarray(kept)));
  return [found, outside.join("")];
}

/** `present` when `needle` or its hex is in `saved`, a stream of it decoded or what it shows, else `absent`. @type {(saved: Uint8Array, needle: Uint8Array) => string} */
function foundText(saved, needle) {
  const lower = hex(needle);
  const forms = [needle, latin1(lower), latin1(lower.toUpperCase())];
  const placesFound = [saved, ...streams(saved).flatMap((stream) => [shownText(stream), stream])];
  return placesFound.some((place) => forms.some((form) => find(place, form, 0) >= 0)) ? "present" : "absent";
}

/** The tokens of `content`, inline images' data left out (ISO 32000-2:2020, 8.9.7). @type {(content: Uint8Array) => string[]} */
function contentTokens(content) {
  return tokens(new TextDecoder("latin1").decode(content).replace(INLINE, "ID EI"));
}

/** The strings the operands of Tj, TJ, ' and " in `content` hold, joined in order (ISO 32000-2:2020, 9.4.3). @type {(content: Uint8Array) => Uint8Array} */
function shownText(content) {
  const joined = [];
  /** @type {string[]} */
  const strings = [];
  for (const word of contentTokens(content)) {
    if (isOperator(word)) {
      if (["Tj", "TJ", "'", '"'].includes(word)) {
        joined.push(...strings.flatMap((found) => [...stringBytes(found)]));
      }
      strings.length = 0;
    } else if (STRING.test(word)) {
      strings.push(word);
    }
  }
  return Uint8Array.from(joined);
}

/** The number `token` (ISO 32000-2:2020, 7.3.3). @type {(token: string) => number} */
function pdfNumber(token) {
  if (!NUMBER.test(token)) {
    throw new Error(`not a number: ${token}`);
  }
  return Number(token);
}

/** Whether `word` is an operator (ISO 32000-2:2020, 7.8.2). @type {(word: string) => boolean} */
function isOperator(word) {
  return /^[A-Za-z'"]/u.test(word);
}

/** The page object of kid `index` of the root page tree node. @type {(document: Document, index: number) => Promise<Obj>} */
async function kid(document, index) {
  const root = await objectAt(document, await document.catalog());
  const kids = await resolve(document, entry(await resolve(document, entry(root, "Pages")), "Kids"));
  return resolve(document, "array" in kids ? kids.array[index] : undefined);
}

/** The contents `value` names, decoded, each followed by a newline. @type {(api: Api, document: Document, value: Obj | undefined) => Promise<Uint8Array>} */
async function contents(api, document, value) {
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
async function named(document, resources, category, key) {
  if (resources === undefined) {
    return undefined;
  }
  const items = entry(await resolve(document, resources), category);
  return items === undefined ? undefined : entry(await resolve(document, items), key);
}

/** The last `count` of `operands` as numbers. @type {(operands: string[], count: number) => number[]} */
function numbers(operands, count) {
  if (operands.length < count) {
    throw new Error(`an operator takes ${count} numbers`);
  }
  return operands.slice(operands.length - count).map(pdfNumber);
}

/** The product of `first` and `second` (ISO 32000-2:2020, 8.3.4). @type {(first: number[], second: number[]) => number[]} */
function product(first, second) {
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

/** The coordinates of the path operator `word`, a corner each of `re`. @type {(word: string, operands: string[]) => number[]} */
function pathPoints(word, operands) {
  const taken = COORDINATES.get(word);
  if (taken !== undefined) {
    return numbers(operands, taken);
  }
  if (word === "re") {
    const [x = 0, y = 0, width = 0, height = 0] = numbers(operands, 4);
    return [x, y, x + width, y, x, y + height, x + width, y + height];
  }
  return [];
}

/** How many points of `coordinates`, mapped by `ctm`, lie inside `marks`. @type {(marks: Area[], ctm: number[], coordinates: number[]) => number} */
function count(marks, ctm, coordinates) {
  const [ma = 0, mb = 0, mc = 0, md = 0, me = 0, mf = 0] = ctm;
  let inside = 0;
  for (let at = 0; at + 1 < coordinates.length; at += 2) {
    const [x = 0, y = 0] = coordinates.slice(at, at + 2);
    if (marks.some((found) => holds(found, ma * x + mc * y + me, mb * x + md * y + mf))) {
      inside += 1;
    }
  }
  return inside;
}

/** The points of `content` inside the marks, through cm and forms (ISO 32000-2:2020, 8.4.4, 8.10.1). @type {(scene: Scene, content: Uint8Array, resources: Obj | undefined, ctm: number[], depth: number) => Promise<number>} */
async function walk(scene, content, resources, ctm, depth) {
  /** @type {number[][]} */
  const states = [];
  let current = ctm;
  /** @type {string[]} */
  const operands = [];
  let inside = 0;
  for (const word of contentTokens(content)) {
    if (word === "q") {
      states.push(current);
    } else if (word === "Q") {
      current = states.pop() ?? current;
    } else if (word === "cm") {
      current = product(numbers(operands, 6), current);
    } else if (word === "Do") {
      inside += await form(scene, (operands.at(-1) ?? "").replace(/^\//u, ""), resources, current, depth);
    } else {
      inside += count(scene.marks, current, pathPoints(word, operands));
    }
    if (isOperator(word)) {
      operands.length = 0;
    } else {
      operands.push(word);
    }
  }
  return inside;
}

/** The points inside the marks of the form `label` names, if it is one (ISO 32000-2:2020, 8.10.1). @type {(scene: Scene, label: string, resources: Obj | undefined, ctm: number[], depth: number) => Promise<number>} */
async function form(scene, label, resources, ctm, depth) {
  const found = await named(scene.document, resources, "XObject", label);
  if (found === undefined || !("ref" in found)) {
    throw new Error(`no XObject /${label}`);
  }
  const dictionary = await objectAt(scene.document, found.ref);
  const subtype = entry(dictionary, "Subtype");
  if (subtype === undefined || !("name" in subtype) || subtype.name !== "Form") {
    return 0;
  }
  if (depth >= DEPTH) {
    throw new Error("forms nest too deep");
  }
  const given = entry(dictionary, "Matrix");
  const matrix =
    given !== undefined && "array" in given ? given.array.map((item) => pdfNumber(text(item))) : [1, 0, 0, 1, 0, 0];
  if (matrix.length !== 6) {
    throw new Error("a Matrix not of 6 numbers");
  }
  const content = await decoded(scene.api, scene.document, found.ref);
  return walk(scene, content, entry(dictionary, "Resources") ?? resources, product(matrix, ctm), depth + 1);
}

/** The path points of page `index` strictly inside `marks` (ISO 32000-2:2020, 8.5.2.1). @type {(api: Api, document: Document, index: number, marks: Area[]) => Promise<string>} */
async function points(api, document, index, marks) {
  const shown = await document.page({ index });
  if ((await shown.rotation()) !== 0) {
    throw new Error("points needs an unrotated page");
  }
  const crop = await shown.boundary({ kind: "Crop" });
  const top = crop.y + crop.height;
  const scene = {
    api,
    document,
    marks: marks.map((found) => ({
      high: top - found.low,
      left: crop.x + found.left,
      low: top - found.high,
      right: crop.x + found.right,
    })),
  };
  const pageObject = await kid(document, index);
  const content = await contents(api, document, entry(pageObject, "Contents"));
  return String(await walk(scene, content, entry(pageObject, "Resources"), [1, 0, 0, 1, 0, 0], 0));
}

/** Each image a Do of page `index` paints, and its inline images (ISO 32000-2:2020, 8.8, 8.9.7). @type {(api: Api, document: Document, index: number) => Promise<[[ObjectId, Obj][], number]>} */
async function paintedImages(api, document, index) {
  const pageObject = await kid(document, index);
  const resources = entry(pageObject, "Resources");
  /** @type {string[]} */
  const operands = [];
  /** @type {[ObjectId, Obj][]} */
  const images = [];
  let inline = 0;
  for (const word of contentTokens(await contents(api, document, entry(pageObject, "Contents")))) {
    if (word === "BI") {
      inline += 1;
    }
    if (word === "Do") {
      const found = await named(document, resources, "XObject", (operands.at(-1) ?? "").replace(/^\//u, ""));
      if (found !== undefined && "ref" in found) {
        const image = await objectAt(document, found.ref);
        const subtype = entry(image, "Subtype");
        if (subtype !== undefined && "name" in subtype && subtype.name === "Image") {
          images.push([found.ref, image]);
        }
      }
    }
    if (isOperator(word)) {
      operands.length = 0;
    } else {
      operands.push(word);
    }
  }
  return [images, inline];
}

/** A stencil mask's samples, 1 for masked whatever its Decode (ISO 32000-2:2020, 8.9.6.2). @type {(dictionary: Obj, samples: Uint8Array) => Uint8Array} */
function stencil(dictionary, samples) {
  const ends = entry(dictionary, "Decode");
  if (
    ends === undefined ||
    !("array" in ends) ||
    ends.array.map((item) => decimal(pdfNumber(text(item)))).join(" ") !== "1 0"
  ) {
    return samples;
  }
  const width = pdfNumber(text(entry(dictionary, "Width")));
  if (!Number.isSafeInteger(width) || width < 0) {
    throw new Error("a mask without a whole Width");
  }
  const stride = Math.max(Math.ceil(width / 8), 1);
  const flipped = Uint8Array.from(samples);
  for (let start = 0; start < flipped.length; start += stride) {
    for (let column = 0; column < width; column += 1) {
      const at = start + (column >> 3);
      if (column >> 3 < stride && at < flipped.length) {
        flipped[at] = (flipped[at] ?? 0) ^ (0x80 >> (column & 7));
      }
    }
  }
  return flipped;
}

/** The samples of an image's soft (ISO 32000-2:2020, 11.6.5.3), explicit (8.9.6.3) or stencil mask, or its key (8.9.6.4). @type {(api: Api, document: Document, image: Obj, id: ObjectId) => Promise<string>} */
async function maskSamples(api, document, image, id) {
  const soft = entry(image, "SMask");
  if (soft !== undefined && "ref" in soft) {
    return hex(await decoded(api, document, soft.ref));
  }
  const explicit = entry(image, "Mask");
  if (explicit !== undefined && "ref" in explicit) {
    return hex(stencil(await objectAt(document, explicit.ref), await decoded(api, document, explicit.ref)));
  }
  if (explicit !== undefined && "array" in explicit) {
    return `key ${explicit.array.map((item) => decimal(pdfNumber(text(item)))).join(" ")}`;
  }
  const flag = entry(image, "ImageMask");
  if (flag !== undefined && "other" in flag && flag.other === "true") {
    return hex(stencil(image, await decoded(api, document, id)));
  }
  return "none";
}

/** What `read=` gives of the `do=`-th image page 0 paints. @type {(api: Api, document: Document, given: Map<string, string>) => Promise<string>} */
async function imageAfter(api, document, given) {
  const [images] = await paintedImages(api, document, 0);
  const at = integer(given.get("do"));
  const [id, image] = images[at] ?? [];
  if (id === undefined || image === undefined) {
    throw new Error(`no image ${at}`);
  }
  if (given.get("read") === "image_raw") {
    return sha256(await streamBytes(api, document, id, false));
  }
  if (given.get("read") === "image_samples") {
    return hex(await decoded(api, document, id));
  }
  return maskSamples(api, document, image, id);
}

/** Page `index` rendered at the defaults and read back. @type {(api: Api, document: Document, index: number) => Promise<import("./decode.mjs").Image>} */
async function renderedImage(api, document, index) {
  const sink = await api.Sink.inMemory();
  await (await document.page({ index })).render(sink);
  return decode(await sink.takeBytes());
}

/** Page `index` rendered at the defaults and read back; undefined without rendering, where the render fails `CapabilityMissing`. @type {(api: Api, document: Document, index: number) => Promise<import("./decode.mjs").Image | undefined>} */
async function shownImage(api, document, index) {
  try {
    return await renderedImage(api, document, index);
  } catch (error) {
    if (
      error instanceof api.PdfError &&
      error.code === "CapabilityMissing" &&
      !(await api.capabilities()).includes("Rendering")
    ) {
      return undefined;
    }
    throw error;
  }
}

/** `same` when the renders before and after agree outside `excluded`, else how many pixels differ; `expected` without rendering. @type {(api: Api, applied: Applied, index: number, excluded: Area[], expected: string) => Promise<string>} */
async function same(api, applied, index, excluded, expected) {
  const [earlier, later] = [applied.before, await shownImage(api, applied.document, index)];
  if (later === undefined) {
    return expected;
  }
  if (earlier === undefined || earlier.width !== later.width || earlier.height !== later.height) {
    throw new Error("no render before, or one of another size");
  }
  let differ = 0;
  for (let row = 0; row < later.height; row += 1) {
    for (let column = 0; column < later.width; column += 1) {
      if (excluded.some((found) => overlaps(found, column, row))) {
        continue;
      }
      const [one, two] = [pixel(earlier, column, row) ?? [], pixel(later, column, row) ?? []];
      if (one.length !== two.length || one.some((value, at) => value !== two[at])) {
        differ += 1;
      }
    }
  }
  return differ === 0 ? "same" : `${differ} differ`;
}

/** The bytes `document` saves to with `given` options. @type {(api: Api, document: Document, given?: Map<string, string>) => Promise<Uint8Array>} */
async function snapshot(api, document, given = new Map()) {
  const sink = await api.Sink.inMemory();
  await save(document, sink, given);
  return sink.takeBytes();
}

/** A redact case's keys, checked, and the progress calls `cancel=N` lets through. @type {(options: string[], expected: string) => [Map<string, string>, number]} */
function redactGiven(options, expected) {
  const counts = options.filter((arg) => arg.startsWith("cancel=")).map((arg) => arg.slice("cancel=".length));
  if (!counts.every((found) => /^[0-9]+$/u.test(found))) {
    throw new Error(`bad cancel '${counts.join(" ")}'`);
  }
  const named = options.map((arg) => (arg.startsWith("cancel=") ? "cancel" : arg));
  const given = parse(named, new Set([...OPEN, ...REDACT]), ["read"], [["read", oneOf([...REDACT_READS.keys()])]]);
  const read = given.get("read") ?? "";
  const indexed = REDACT_READS.get(read);
  const code = /^[A-Za-z]+$/u.test(expected);
  if (
    indexed === undefined ||
    (given.has("index") && !indexed) ||
    given.has("bytes") !== (read === "text") ||
    given.has("do") !== IMAGE_SAMPLES.has(read) ||
    (given.has("except") && read !== "pixels") ||
    (read === "render" && !code && !PIXELS.test(expected))
  ) {
    throw new Error(`keys that do not go together, or a bad expected value '${expected}'`);
  }
  return [given, counts.length === 0 ? 0 : integer(counts[0])];
}

/** What `read=` gives of the document redacted. @type {(api: Api, applied: Applied, given: Map<string, string>, expected: string) => Promise<string>} */
async function redactRead(api, applied, given, expected) {
  const { document } = applied;
  const index = given.has("index") ? integer(given.get("index")) : 0;
  switch (given.get("read")) {
    case "ok":
      return "ok";
    case "text":
      return foundText(applied.saved, stringBytes(`<${given.get("bytes") ?? ""}>`));
    case "annotations":
      return (await listing(document, index))[0];
    case "thumb":
      return entry(await kid(document, index), "Thumb") === undefined ? "none" : "kept";
    case "painted": {
      const [images, inline] = await paintedImages(api, document, index);
      return `images=${images.length} inline=${inline}`;
    }
    case "points":
      return points(api, document, index, applied.marks);
    case "pixels": {
      const except = given.get("except");
      const excluded = except === undefined ? [] : listOf(places, ";", false)(except).map(area);
      return same(api, applied, index, [...applied.marks, ...excluded], expected);
    }
    case "render": {
      const image = await shownImage(api, document, index);
      if (image === undefined) {
        return expected;
      }
      return [
        `${image.width}x${image.height}`,
        ...expected
          .split(" ")
          .slice(1)
          .map((token) => matched(image, token)),
      ].join(" ");
    }
    default:
      return imageAfter(api, document, given);
  }
}

/** Adds the marks, applies them, saves, reopens and reads; a failed apply gives its code; `closed` closes before applying. @type {(api: Api, environment: Environment, file: boolean, args: string[], expected: string) => Promise<string>} */
async function redact(api, environment, file, args, expected) {
  const [path, ...options] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const [given, allowed] = redactGiven(options, expected);
  const marks = given.has("marks") ? (given.get("marks") ?? "").split(";").map(mark) : [];
  const made = await sourceOf(api, environment, file, path);
  if (typeof made === "string") {
    return made;
  }
  const document = await open(api, made, given);
  for (const { colour, page: index, place } of marks) {
    const [x = 0, y = 0, width = 0, height = 0] = place;
    await (await document.page({ index })).addAnnotation(null, { color: colour, height, kind: "Redact", width, x, y });
  }
  const [listed, areas] = await survey(document);
  const index = given.has("index") ? integer(given.get("index")) : 0;
  const pages = given.has("pages") ? listOf(integer, ",", true)(given.get("pages") ?? "") : undefined;
  const marked = (pages ?? areas.map((_areas, at) => at)).some((at) => (areas[at] ?? []).length > 0);
  const rendering = (await api.capabilities()).includes("Rendering");
  // An encrypted source saves only decrypted.
  const plain = new Map(given.has("cipher") ? [["cipher", given.get("cipher") ?? ""]] : []);
  const before = await snapshot(api, document, plain);
  const shown = given.get("read") === "pixels" && rendering ? await renderedImage(api, document, index) : undefined;
  if (given.has("closed")) {
    await document.close();
    await document.applyRedactions(given.has("cancel") ? bounded(allowed) : null, pages === undefined ? {} : { pages });
    return "ok";
  }
  try {
    await document.applyRedactions(given.has("cancel") ? bounded(allowed) : null, pages === undefined ? {} : { pages });
  } catch (error) {
    if (!(error instanceof api.PdfError)) {
      throw error;
    }
    const after = await snapshot(api, document, plain);
    const kept =
      after.length === before.length &&
      after.every((byte, at) => byte === before[at]) &&
      (await survey(document))[0] === listed;
    if (!rendering && marked) {
      if (error.code === "CapabilityMissing" && kept) {
        return expected;
      }
      throw new Error(`${error.code} without rendering, not CapabilityMissing with the document unchanged`);
    }
    return kept ? error.code : `${error.code} changed`;
  }
  if (!rendering && marked) {
    throw new Error("marks applied without rendering");
  }
  const saving = ["cipher", "mode"].filter((key) => given.has(key));
  const saved = await twice(api, document, new Map(saving.map((key) => [key, given.get(key) ?? ""])));
  keptSecret(saved);
  /** @type {Applied} */
  const applied = { before: shown, document: await reopen(api, saved, given), marks: areas[index] ?? [], saved };
  return redactRead(api, applied, given, expected);
}

/** `error`'s code, then its known object number and offset if `expected` gives either. @type {(error: PdfError, expected: string) => string} */
function failed(error, expected) {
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
    name !== undefined && (FAMILIES.has(name) || ["annotate", "redact", "render", "save", "split"].includes(name));
  if (!known && !["create", "draw_image", "header_version", "insert_blank_page"].includes(operation)) {
    return `unknown operation '${operation}'`;
  }
  let actual;
  try {
    if (known && name === "render") {
      actual = await rendered(api, environment, kind === "file", args, expected);
    } else if (known && name === "redact") {
      actual = await redact(api, environment, kind === "file", args, expected);
    } else if (known && name === "annotate") {
      actual = await annotate(api, environment, kind === "file", args);
    } else if (known) {
      actual = await perform(api, environment, kind === "file", name, args, expected);
    } else if (operation === "insert_blank_page") {
      actual = await inserted(api, args);
    } else if (operation === "create") {
      actual = await created(api, args);
    } else if (operation === "draw_image") {
      actual = await drawn(api, environment, args);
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

/**
 * Runs every case of the named suites, or only the one at `only` (`file:line`), announcing each position first;
 * one line per bad case or disagreeing pair, by `file:line`.
 * @param {Api} api
 * @param {Environment} environment
 * @param {readonly (readonly [string, string])[]} suites
 * @param {string} [only]
 * @returns {Promise<string[]>}
 */
export async function run(api, environment, suites, only) {
  /** @type {string[]} */
  const failures = [];
  /** @type {Map<string, readonly [string, string]>} */
  const first = new Map();
  let found = false;
  for (const [name, text] of suites) {
    const lines = text.split("\n");
    if (lines.at(-1) === "") {
      lines.pop();
    }
    for (const [index, raw] of lines.entries()) {
      const line = raw.endsWith("\r") ? raw.slice(0, -1) : raw;
      const position = `${name}:${index + 1}`;
      if (line.startsWith("#") || (only !== undefined && only !== position)) {
        continue;
      }
      found = true;
      await environment.announce(position);
      const [operation, ...rest] = line.split("\t");
      const expected = rest.pop();
      if (operation === undefined || expected === undefined) {
        failures.push(`${position}: malformed line '${line}'`);
        continue;
      }
      const key = [operation.replace(/_(?:bytes|file)$/u, ""), ...rest].join("\t");
      const earlier = first.get(key);
      if (earlier === undefined) {
        first.set(key, [position, expected]);
      } else if (earlier[1] !== expected) {
        failures.push(`${position}: expects '${expected}', ${earlier[0]} expects '${earlier[1]}'`);
      }
      const failure = await check(api, environment, operation, rest, expected);
      if (failure !== undefined) {
        failures.push(`${position}: ${failure}`);
      }
    }
  }
  if (!found) {
    failures.push(only === undefined ? "no cases" : `no case matches ${only}`);
  }
  return failures;
}
