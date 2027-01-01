// Runs `annotate_*` and `redact_*` cases and reads what a redaction left.
import { decode, pixel } from "./decode.mjs";
import { PIXELS, matched, missing } from "./render.mjs";
import { update } from "./optimize.mjs";
import {
  EDITS,
  OPEN,
  area,
  bounded,
  contents,
  decimal,
  decoded,
  entry,
  filters,
  find,
  hex,
  image,
  integer,
  kid,
  latin1,
  listOf,
  mark,
  named,
  numbers,
  objectAt,
  oneOf,
  open,
  parse,
  parseObject,
  pdfNumber,
  places,
  product,
  real,
  reopen,
  rounded,
  sha256,
  snapshot,
  sourceOf,
  streamBytes,
  stringBytes,
  text,
  tokens,
  turned,
  twice,
  unfiltered,
  white,
} from "../runner.mjs";

/**
 * @import { Area, Environment, Obj } from "../runner.mjs"
 * @import { Api, Document, ObjectId } from "../api.mts"
 */

/** The keys `annotate` takes besides those of open. */
const ANNOTATE = [
  "closed",
  "color",
  "delete",
  "height",
  "index",
  "kind",
  "mode",
  "quads",
  "read",
  "saved",
  "width",
  "x",
  "y",
];
/** The keys `redact` takes besides those of open. */
const REDACT = [
  "bytes",
  "cancel",
  "cipher",
  "closed",
  "do",
  "drawn",
  "except",
  "index",
  "marks",
  "mode",
  "pages",
  "read",
];
/** Each `read=` of `redact`, and whether it takes `index=`. */
const REDACT_READS = new Map([
  ["annotations", true],
  ["content", true],
  ["image_raw", false],
  ["image_samples", false],
  ["mask_samples", false],
  ["ok", false],
  ["painted", true],
  ["pixels", true],
  ["points", true],
  ["render", true],
  ["text", false],
  ["text_objects", true],
  ["thumb", true],
  ["words", true],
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
const NUMBER = /^[+-]?(?:\d+\.?\d*|\.\d+)$/u;
/** A whole string token: literal, or hexadecimal (ISO 32000-2:2020, 7.3.4). */
export const STRING = /^(?:\([^]*\)|<[0-9A-Fa-f\0\t\n\f\r ]*>)$/u;

/**
 * @typedef {{ api: Api, document: Document, marks: Area[] }} Scene A document and its marks in default user space.
 * @typedef {{ before: import("./decode.mjs").Image | undefined, document: Document, marks: Area[], saved: Uint8Array }} Applied
 */

/** Whether `x`, `y` is inside `area`, not on its edge. @type {(area: Area, x: number, y: number) => boolean} */
function holds(area, x, y) {
  return area.left < x && x < area.right && area.low < y && y < area.high;
}

/** Whether the unit square from `column`, `row` overlaps `area`. @type {(area: Area, column: number, row: number) => boolean} */
export function overlaps(area, column, row) {
  return column + 1 > area.left && column < area.right && row + 1 > area.low && row < area.high;
}

/** `values` rounded and comma-separated. @type {(values: readonly number[]) => string} */
export function joined(values) {
  return values.map(rounded).join(",");
}

/** Page `index`'s annotations as a case gives them, and its marks' areas (ISO 32000-2:2020, 12.5.6.23). @type {(document: Document, index: number) => Promise<[string, Area[]]>} */
export async function listing(document, index) {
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

/** Adds and deletes as `args` say; page `index=`'s annotations; with `saved` saves with its `mode=` first, and with `read=update` gives what the save appended to the source; `closed` closes after getting the page. @type {(api: Api, environment: Environment, file: boolean, args: string[]) => Promise<string>} */
export async function annotate(api, environment, file, args) {
  const [path, ...options] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const given = parse(options, new Set([...OPEN, ...ANNOTATE, ...EDITS]), ["index"], [["read", oneOf(["update"])]]);
  const adding = ["x", "y", "width", "height", "quads", "color"].some((key) => given.has(key));
  if ((adding && !given.has("kind")) || (given.get("kind") ?? "Redact") !== "Redact") {
    throw new Error("a mark needs kind=Redact");
  }
  if ((given.has("mode") || given.has("read")) && !given.has("saved")) {
    throw new Error("mode= or read= without saved");
  }
  const made = await sourceOf(api, environment, file, path);
  if (typeof made === "string") {
    return made;
  }
  let document = await open(api, made, given);
  await turned(api, document, given);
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
    const saving = new Map([...given].filter(([key]) => key === "mode"));
    const bytes = await twice(api, document, saving, given);
    if (given.has("read")) {
      return update(await environment.bytes(path), bytes);
    }
    document = await reopen(api, bytes, given);
  }
  return (await listing(document, index))[0];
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
export function foundText(saved, needle) {
  const lower = hex(needle);
  const forms = [needle, latin1(lower), latin1(lower.toUpperCase())];
  const placesFound = [saved, ...streams(saved).flatMap((stream) => [shownText(stream), stream])];
  return placesFound.some((place) => forms.some((form) => find(place, form, 0) >= 0)) ? "present" : "absent";
}

/** The tokens of `content`, a character each byte, inline images' data left out (ISO 32000-2:2020, 8.9.7). @type {(content: Uint8Array) => string[]} */
export function contentTokens(content) {
  // TextDecoder's latin1 is windows-1252, which maps 0x80 to 0x9F elsewhere.
  const characters = Array.from(content, (byte) => String.fromCharCode(byte)).join("");
  return tokens(characters.replace(INLINE, "ID EI"));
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

/** The tokens of page `index`'s content, or without `whole` of its text objects, strings as hexadecimal and numbers rounded, or `none` (ISO 32000-2:2020, 7.8.2, 9.4.1). @type {(api: Api, document: Document, index: number, whole: boolean) => Promise<string>} */
async function pageTokens(api, document, index, whole) {
  const found = [];
  let inside = false;
  for (const word of contentTokens(await contents(api, document, entry(await kid(document, index), "Contents")))) {
    inside ||= word === "BT";
    if (inside || whole) {
      inside &&= word !== "ET";
      found.push(STRING.test(word) ? `<${hex(stringBytes(word))}>` : NUMBER.test(word) ? rounded(Number(word)) : word);
    }
  }
  return found.join(" ") || "none";
}

/** Whether `word` is an operator (ISO 32000-2:2020, 7.8.2). @type {(word: string) => boolean} */
export function isOperator(word) {
  return /^[A-Za-z'"]/u.test(word);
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

/** The dictionary and content of the form `label` names in `resources`, if it is one, drawn `depth` forms deep (ISO 32000-2:2020, 8.10.1). @type {(api: Api, document: Document, label: string, resources: Obj | undefined, depth: number) => Promise<{ content: Uint8Array, dictionary: Obj } | undefined>} */
export async function formAt(api, document, label, resources, depth) {
  const found = await named(document, resources, "XObject", label);
  if (found === undefined || !("ref" in found)) {
    throw new Error(`no XObject /${label}`);
  }
  const dictionary = await objectAt(document, found.ref);
  const subtype = entry(dictionary, "Subtype");
  if (subtype === undefined || !("name" in subtype) || subtype.name !== "Form") {
    return undefined;
  }
  if (depth >= DEPTH) {
    throw new Error("forms nest too deep");
  }
  return { content: await decoded(api, document, found.ref), dictionary };
}

/** The points inside the marks of the form `label` names, if it is one (ISO 32000-2:2020, 8.10.1). @type {(scene: Scene, label: string, resources: Obj | undefined, ctm: number[], depth: number) => Promise<number>} */
async function form(scene, label, resources, ctm, depth) {
  const found = await formAt(scene.api, scene.document, label, resources, depth);
  if (found === undefined) {
    return 0;
  }
  const { content, dictionary } = found;
  const given = entry(dictionary, "Matrix");
  const matrix =
    given !== undefined && "array" in given ? given.array.map((item) => pdfNumber(text(item))) : [1, 0, 0, 1, 0, 0];
  if (matrix.length !== 6) {
    throw new Error("a Matrix not of 6 numbers");
  }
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
export async function renderedImage(api, document, index) {
  const sink = await api.Sink.inMemory();
  await (await document.page({ index })).render(sink);
  return decode(await sink.takeBytes());
}

/** Page `index` rendered at the defaults and read back; undefined without rendering, where the render fails `CapabilityMissing`. @type {(api: Api, document: Document, index: number) => Promise<import("./decode.mjs").Image | undefined>} */
export async function shownImage(api, document, index) {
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

/** `same` when `earlier` and the render of page `index` now agree outside `excluded`, else how many pixels differ; `expected` without rendering. @type {(api: Api, earlier: import("./decode.mjs").Image | undefined, document: Document, index: number, excluded: Area[], expected: string) => Promise<string>} */
export async function same(api, earlier, document, index, excluded, expected) {
  const later = await shownImage(api, document, index);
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

/** A redact case's keys, checked, and the progress calls `cancel=N` lets through. @type {(options: string[], expected: string) => [Map<string, string>, number]} */
function redactGiven(options, expected) {
  const counts = options.filter((arg) => arg.startsWith("cancel=")).map((arg) => arg.slice("cancel=".length));
  if (!counts.every((found) => /^[0-9]+$/u.test(found))) {
    throw new Error(`bad cancel '${counts.join(" ")}'`);
  }
  const named = options.map((arg) => (arg.startsWith("cancel=") ? "cancel" : arg));
  const given = parse(
    named,
    new Set([...OPEN, ...REDACT, ...EDITS]),
    ["read"],
    [["read", oneOf([...REDACT_READS.keys()])]],
  );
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
    case "content":
      return pageTokens(api, document, index, true);
    case "text_objects":
      return pageTokens(api, document, index, false);
    case "words": {
      const words = [];
      for await (const block of (await document.page({ index })).blocks({ unit: "Word" })) {
        words.push(block.text);
      }
      return words.join(";") || "none";
    }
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
      return same(api, applied.before, document, index, [...applied.marks, ...excluded], expected);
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
export async function redact(api, environment, file, args, expected) {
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
  await turned(api, document, given);
  const index = given.has("index") ? integer(given.get("index")) : 0;
  const drawn = given.get("drawn");
  if (drawn !== undefined) {
    const [x, y, ...rest] = drawn.split(",");
    const page = await document.page({ index });
    const drawing = page.drawText(null, { text: rest.join(","), x: real(x ?? ""), y: real(y ?? "") });
    if (!(await api.capabilities()).includes("Rendering")) {
      return missing(api, drawing, expected);
    }
    await drawing;
  }
  for (const { colour, page: marked, place } of marks) {
    const [x = 0, y = 0, width = 0, height = 0] = place;
    const page = await document.page({ index: marked });
    await page.addAnnotation(null, { color: colour, height, kind: "Redact", width, x, y });
  }
  const [listed, areas] = await survey(document);
  const pages = given.has("pages") ? listOf(integer, ",", true)(given.get("pages") ?? "") : undefined;
  const marked = (pages ?? areas.map((_areas, at) => at)).some((at) => (areas[at] ?? []).length > 0);
  const rendering = (await api.capabilities()).includes("Rendering");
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
