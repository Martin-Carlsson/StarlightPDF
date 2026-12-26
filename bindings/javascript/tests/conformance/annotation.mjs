// Runs `annotation_*` cases: annotations added, read and edited (ISO 32000-2:2020, 12.5).
import { pixel } from "./decode.mjs";
import { PIXELS, matched } from "./render.mjs";
import { joined, listing, overlaps, renderedImage, shownImage } from "./redact.mjs";
import {
  OPEN,
  area,
  integer,
  listOf,
  oneOf,
  open,
  parse,
  places,
  real,
  rounded,
  same,
  snapshot,
  sourceOf,
  twice,
} from "../runner.mjs";

/**
 * @import { Area, Environment } from "../runner.mjs"
 * @import { AddAnnotationOptions, Annotation, AnnotationInfo, Api, Document, Page, SetAnnotationInfoOptions } from "../api.mts"
 */

/** Each kind's name (ISO 32000-2:2020, 12.5.6.1). */
export const KINDS = [
  "Ellipse",
  "FileAttachment",
  "FreeText",
  "Highlight",
  "Ink",
  "Line",
  "Link",
  "Media",
  "Model3d",
  "Note",
  "Other",
  "Polygon",
  "Polyline",
  "Popup",
  "Rectangle",
  "Redact",
  "RubberStamp",
  "Squiggly",
  "Strikeout",
  "Underline",
  "Widget",
];
/** The add keys and how each reads its value. @type {[string, (text: string) => unknown][]} */
export const ADD = [
  ["add", oneOf(KINDS)],
  ["author", String],
  ["color", String],
  ["contents", String],
  ["height", real],
  ["icon", String],
  ["line_ending", oneOf(["ClosedArrow", "OpenArrow", "Plain"])],
  ["name", String],
  ["opacity", real],
  ["path", String],
  ["popup", () => true],
  ["quads", (text) => text.split(",").map(real)],
  ["target", String],
  ["width", real],
  ["x", real],
  ["y", real],
];
/** The `set_` keys and how each reads its value. @type {[string, (text: string) => unknown][]} */
const SET = [
  ["set_author", String],
  ["set_color", String],
  ["set_contents", String],
  ["set_height", real],
  ["set_opacity", real],
  ["set_target", String],
  ["set_width", real],
  ["set_x", real],
  ["set_y", real],
];
/** The keys of an annotation case besides those of open and the add and `set_` keys. */
const OTHERS = ["at", "except", "index", "read", "saved"];

/** `key` in camel case. @type {(key: string) => string} */
function camel(key) {
  return key.replace(/_(\w)/gu, (_match, letter) => letter.toUpperCase());
}

/** The options of `keys` that `given` holds, by camel-case name, `add` as `kind`. @type {(given: Map<string, string>, keys: [string, (text: string) => unknown][], prefix: string) => Record<string, unknown>} */
function optionsOf(given, keys, prefix) {
  return Object.fromEntries(
    keys.flatMap(([key, reads]) => {
      const value = given.get(key);
      return value === undefined ? [] : [[key === "add" ? "kind" : camel(key.slice(prefix.length)), reads(value)]];
    }),
  );
}

/** Every property of `info`: `Kind x,y,w,h`, then `|key=value` for each other property in name order. @type {(info: AnnotationInfo) => string} */
function described(info) {
  return [
    `${info.kind} ${joined([info.x, info.y, info.width, info.height])}`,
    `author=${info.author}`,
    `color=${info.color}`,
    `contents=${info.contents}`,
    `icon=${info.icon}`,
    `line_ending=${info.lineEnding}`,
    `modified=${info.modified}`,
    `name=${info.name}`,
    `opacity=${rounded(info.opacity)}`,
    `path=${info.path}`,
    `popup=${String(info.popup)}`,
    `quads=${joined(info.quads)}`,
    `target=${info.target}`,
  ].join("|");
}

/** The area of the rectangle `info` gives. @type {(info: AnnotationInfo) => Area} */
function rectangle(info) {
  return area([info.x, info.y, info.width, info.height]);
}

/** The annotations `page` lists. @type {(page: Page) => Promise<Annotation[]>} */
async function listed(page) {
  const found = [];
  for await (const annotation of page.annotations()) {
    found.push(annotation);
  }
  return found;
}

/** Every property of each annotation `page` lists, `;`-separated, or `none`. @type {(page: Page) => Promise<string>} */
export async function infos(page) {
  const found = [];
  for (const annotation of await listed(page)) {
    found.push(described(await annotation.info()));
  }
  return found.join(";") || "none";
}

/** The annotation `page` lists `at`. @type {(page: Page, at: number) => Promise<Annotation>} */
async function nth(page, at) {
  const found = (await listed(page))[at];
  if (found === undefined) {
    throw new Error(`no annotation ${at}`);
  }
  return found;
}

/** What `call` gives; when it fails, its failure if a save gives the same bytes after as before, else its code and ` changed`. @type {<T>(api: Api, document: Document, call: () => Promise<T>) => Promise<T | string>} */
async function kept(api, document, call) {
  const before = await snapshot(api, document);
  try {
    return await call();
  } catch (error) {
    if (error instanceof api.PdfError && !same(await snapshot(api, document), before)) {
      return `${error.code} changed`;
    }
    throw error;
  }
}

/** The clauses of `document`'s warnings after reading every annotation of page `index` and rendering it. @type {(api: Api, document: Document, index: number) => Promise<string>} */
async function warnings(api, document, index) {
  for (const annotation of await listed(await document.page({ index }))) {
    await annotation.info();
  }
  await shownImage(api, document, index);
  const clauses = [];
  for await (const deviation of document.warnings()) {
    clauses.push(deviation.clause);
  }
  return clauses.join(";") || "none";
}

/**
 * `inside=changed` or `inside=unchanged` as the render `before` and page `index`'s now differ on a pixel touching
 * `areas`, then ` outside=` and `same` or how many pixels differ outside them and `except`; `expected` without rendering.
 * @type {(api: Api, before: import("./decode.mjs").Image | undefined, document: Document, index: number, areas: Area[], except: Area[], expected: string) => Promise<string>}
 */
async function changes(api, before, document, index, areas, except, expected) {
  const after = await shownImage(api, document, index);
  if (after === undefined) {
    return expected;
  }
  if (before === undefined || before.width !== after.width || before.height !== after.height) {
    throw new Error("no render before, or one of another size");
  }
  let inside = false;
  let differ = 0;
  for (let row = 0; row < after.height; row += 1) {
    for (let column = 0; column < after.width; column += 1) {
      const [one, two] = [pixel(before, column, row) ?? [], pixel(after, column, row) ?? []];
      if (one.length === two.length && one.every((value, at) => value === two[at])) {
        continue;
      }
      if (areas.some((found) => overlaps(found, column, row))) {
        inside = true;
      } else if (!except.some((found) => overlaps(found, column, row))) {
        differ += 1;
      }
    }
  }
  return `inside=${inside ? "changed" : "unchanged"} outside=${differ === 0 ? "same" : `${differ} differ`}`;
}

/** Adds, picks and sets as `args` say on page `index=`, saving and reopening strictly when `saved`, and reads. @type {(api: Api, environment: Environment, file: boolean, args: string[], expected: string) => Promise<string>} */
export async function annotation(api, environment, file, args, expected) {
  const [path, ...options] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const given = parse(
    options,
    new Set([...OPEN, ...OTHERS, ...ADD.map(([key]) => key), ...SET.map(([key]) => key)]),
    ["read"],
    [...ADD, ...SET, ["at", integer], ["read", oneOf(["changes", "info", "list", "render", "warnings"])]],
  );
  const read = given.get("read");
  const targeted = given.has("add") || given.has("at");
  const setting = SET.some(([key]) => given.has(key));
  if (
    (ADD.some(([key]) => given.has(key)) && !given.has("add")) ||
    ((setting || read === "changes" || read === "info") && !targeted) ||
    (given.has("except") && read !== "changes") ||
    (read === "render" && !/^[A-Za-z]+$/u.test(expected) && !PIXELS.test(expected))
  ) {
    throw new Error(`keys that do not go together, or a bad expected value '${expected}'`);
  }
  const made = await sourceOf(api, environment, file, path);
  if (typeof made === "string") {
    return made;
  }
  const document = await open(api, made, given);
  const index = given.has("index") ? integer(given.get("index")) : 0;
  const page = await document.page({ index });
  const before =
    read === "changes" && (await api.capabilities()).includes("Rendering")
      ? await renderedImage(api, document, index)
      : undefined;
  /** @type {Annotation | undefined} */
  let target;
  if (given.has("add")) {
    const options = /** @type {AddAnnotationOptions} */ (optionsOf(given, ADD, ""));
    const added = await kept(api, document, async () => page.addAnnotation(null, options));
    if (typeof added === "string") {
      return added;
    }
    target = added;
  }
  if (given.has("at")) {
    target = await nth(page, integer(given.get("at")));
  }
  /** @type {Area[]} */
  const areas = [];
  if (setting) {
    const chosen = target;
    if (chosen === undefined) {
      throw new Error("nothing to set");
    }
    areas.push(rectangle(await chosen.info()));
    const options = /** @type {SetAnnotationInfoOptions} */ (optionsOf(given, SET, "set_"));
    const failed = await kept(api, document, async () => chosen.setInfo(options));
    if (typeof failed === "string") {
      return failed;
    }
  }
  let now = document;
  let picked = target;
  if (given.has("saved")) {
    const info = target === undefined ? undefined : await target.info();
    let at;
    if (info !== undefined) {
      const infos = [];
      for (const found of await listed(page)) {
        infos.push(await found.info());
      }
      at = infos.findIndex((found) => JSON.stringify(found) === JSON.stringify(info));
      if (at < 0) {
        throw new Error("the page lists no such annotation");
      }
    }
    const password = given.get("password");
    const opening = new Map(password === undefined ? [] : [["password", password]]);
    const bytes = await twice(api, document, new Map(), opening);
    now = await open(api, await api.Source.fromBytes(bytes), new Map([...opening, ["strict", ""]]));
    picked = at === undefined ? undefined : await nth(await now.page({ index }), at);
  }
  const pickedInfo = picked === undefined ? undefined : await picked.info();
  switch (read) {
    case "info":
      if (pickedInfo === undefined) {
        throw new Error("nothing to read");
      }
      return described(pickedInfo);
    case "list":
      return (await listing(now, index))[0];
    case "warnings":
      return warnings(api, now, index);
    case "render": {
      const image = await shownImage(api, now, index);
      if (image === undefined) {
        return expected;
      }
      if (!PIXELS.test(expected)) {
        throw new Error("bad pixels");
      }
      return [
        `${image.width}x${image.height}`,
        ...expected
          .split(" ")
          .slice(1)
          .map((token) => matched(image, token)),
      ].join(" ");
    }
    default: {
      const except = given.get("except");
      const excluded = except === undefined ? [] : listOf(places, ";", false)(except).map(area);
      return changes(
        api,
        before,
        now,
        index,
        [...areas, ...(pickedInfo === undefined ? [] : [rectangle(pickedInfo)])],
        excluded,
        expected,
      );
    }
  }
}
