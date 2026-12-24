// Runs `render_*` cases and compares rendered pages.
import { decode, pixel } from "./decode.mjs";
import { needsRendering, withoutRendering } from "./optimize.mjs";
import {
  EDITS,
  FAMILIES,
  IMPOSE,
  IMPOSING,
  OPEN,
  SAVE,
  SPLIT,
  U8,
  digest,
  hex,
  image,
  imposed,
  integer,
  oneOf,
  open,
  parse,
  picked,
  reopen,
  save,
  sourceOf,
  stringBytes,
  turned,
  twice,
} from "../runner.mjs";

/**
 * @import { Environment } from "../runner.mjs"
 * @import { Api, Document, Page, RenderOptions } from "../api.mts"
 */

/** The expected value of a save whose warnings a render records too. */
const WITHIN = "within-render";
/** Each `format=` value of `render`. */
const RASTERS = ["Heif", "Jpeg", "Png", "Tiff"];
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
/** An expected render: its size, then each pixel named and its colour, or with `!` any colour but that. */
export const PIXELS = /^\d+x\d+(?: \d+,\d+=!?(?:[0-9a-f]{2}|[0-9a-f]{6})(?:~\d+)?)+$/u;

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
export async function withinRender(api, document, fresh, given, expected) {
  if (expected !== WITHIN) {
    throw new Error(`bad expected value '${expected}'`);
  }
  const sink = await api.Sink.inMemory();
  await save(document, sink, given);
  await digest(document, given, await sink.takeBytes());
  const saved = await recorded(document);
  await everyPage(api, fresh, {});
  const drawn = await recorded(fresh);
  const missing = saved
    .filter(([clause, message]) => !drawn.some((other) => other[0] === clause && other[1] === message))
    .map(([clause]) => clause);
  return missing.length > 0 ? `not in a render: ${missing.join(";")}` : WITHIN;
}

/** `token` where `image` has its colour within its tolerance, or with `!` one outside it, else the colour it has. @type {(image: import("./decode.mjs").Image, token: string) => string} */
export function matched(image, token) {
  const [place = "", given = ""] = token.split("=");
  const differs = given.startsWith("!");
  const [colour = "", allowed = "0"] = given.slice(differs ? 1 : 0).split("~");
  const [column, row] = place.split(",");
  const found = pixel(image, integer(column), integer(row));
  if (found === undefined) {
    return `${place}=none`;
  }
  const wanted = stringBytes(`<${colour}>`);
  const tolerance = integer(allowed, U8);
  const close =
    found.length === wanted.length && found.every((have, at) => Math.abs(have - (wanted[at] ?? Infinity)) <= tolerance);
  return close === differs ? `${place}=${hex(found)}` : token;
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
export async function rendered(api, environment, file, args, expected) {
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
  const given = parse(
    named,
    new Set([...OPEN, ...RENDER, "details", "part", ...SPLIT, "imposed", ...IMPOSE, ...EDITS]),
    [],
    [["format", oneOf(RASTERS)], ...IMPOSING],
  );
  const [part, imposing] = [given.has("part"), given.has("imposed")];
  /** @type {(keys: string[]) => boolean} */
  const lone = (keys) => keys.some((key) => key !== "allow_loss" && given.has(key));
  if (
    (part && imposing) ||
    (lone(SPLIT) && !part) ||
    (lone(IMPOSE) && !imposing) ||
    (given.has("allow_loss") && !part && !imposing)
  ) {
    throw new Error("split options need part=, impose options imposed, and not both");
  }
  const reads = given.get("read");
  if (reads !== undefined && reads !== "warnings") {
    throw new Error(`bad read '${reads}'`);
  }
  if (given.has("details") && reads === undefined) {
    throw new Error("details needs read=warnings");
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
    await turned(api, opened, given);
    if (part) {
      document = await picked(opened, given);
    } else {
      document = imposing ? await imposed(api, opened, given) : opened;
    }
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
  return seen(image, code ? "" : expected);
}

/** The size of `image` and, of the pixels `expected` names, each one's token or true colour. @type {(image: import("./decode.mjs").Image, expected: string) => string} */
function seen(image, expected) {
  const tokens = expected.split(" ").slice(1);
  return [`${image.width}x${image.height}`, ...tokens.map((token) => matched(image, token))].join(" ");
}

/**
 * Page `index` of `document` rendered, `fit` pixels on its longer side when given, as `seen` gives it; without rendering
 * passes on `CapabilityMissing`.
 * @type {(api: Api, document: Document, index: number, fit: number | undefined, expected: string) => Promise<string>}
 */
export async function shownAt(api, document, index, fit, expected) {
  if (!PIXELS.test(expected)) {
    throw new Error(`bad expected value '${expected}'`);
  }
  const capable = (await api.capabilities()).includes("Rendering");
  const sink = await api.Sink.inMemory();
  const page = await document.page({ index });
  const drawing = page.render(sink, null, fit === undefined ? {} : { fit });
  if (!capable) {
    return missing(api, drawing, expected);
  }
  await drawing;
  return seen(await decode(await sink.takeBytes()), expected);
}

/** `expected` when `attempt`, which needs rendering, fails `CapabilityMissing` in a module without it. @type {(api: Api, attempt: Promise<unknown>, expected: string) => Promise<string>} */
export async function missing(api, attempt, expected) {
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
    new Set([...OPEN, ...SAVE, "set_title", ...EDITS]),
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
  await turned(api, document, given);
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
