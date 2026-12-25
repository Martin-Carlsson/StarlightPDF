// Runs `draw_path` and `draw_text` cases, and reads what a page gives after a draw, saved and reopened strict.
import { listed } from "./blocks.mjs";
import { missing, shownAt } from "./render.mjs";
import { FAMILIES, U32, integer, listOf, oneOf, real, reopen, same, snapshot, twice } from "../runner.mjs";

/**
 * @import { Environment } from "../runner.mjs"
 * @import { Api, Document, DrawPathOptions, DrawTextOptions, InsertBlankPageOptions, Page } from "../api.mts"
 * @typedef {Map<string, (text: string) => unknown>} Grammar The value each key takes.
 */

/** The keys of the case rather than of a draw. @type {Grammar} */
const CASE = new Map(
  /** @type {[string, (text: string) => unknown][]} */ ([
    ["fit", (text) => integer(text, U32)],
    ["index", (text) => integer(text, U32)],
    ["page_height", real],
    ["page_width", real],
    ["read", oneOf(["blocks", "render"])],
  ]),
);
/** The options of each operation's draw. @type {Map<string, Grammar>} */
const DRAWS = new Map([
  [
    "draw_path",
    new Map(
      /** @type {[string, (text: string) => unknown][]} */ ([
        [
          "blend_mode",
          oneOf([
            "Color",
            "ColorBurn",
            "ColorDodge",
            "Darken",
            "Difference",
            "Exclusion",
            "HardLight",
            "Hue",
            "Lighten",
            "Luminosity",
            "Multiply",
            "Normal",
            "Overlay",
            "Saturation",
            "Screen",
            "SoftLight",
          ]),
        ],
        ["clip", String],
        ["dash", listOf(number, ",", false)],
        ["fill", String],
        ["fill_rule", oneOf(["EvenOdd", "NonZero"])],
        ["opacity", number],
        ["path", String],
        ["pattern", String],
        ["pattern_size", number],
        ["stroke", String],
        ["stroke_width", number],
      ]),
    ),
  ],
  [
    "draw_text",
    new Map(
      /** @type {[string, (text: string) => unknown][]} */ ([
        ["align", oneOf(["Center", "End", "Justify", "Start"])],
        ["color", String],
        ["direction", oneOf(["Auto", "LeftToRight", "RightToLeft", "Vertical"])],
        ["fallback", listOf(String, ",", false)],
        ["font", String],
        ["font_size", number],
        ["line_height", number],
        ["opacity", number],
        ["text", unescaped],
        ["width", number],
        ["x", number],
        ["y", number],
      ]),
    ),
  ],
]);

/** `real`, or `NaN`, `Infinity` or `-Infinity`. @type {(text: string) => number} */
export function number(text) {
  return ["-Infinity", "Infinity", "NaN"].includes(text) ? Number(text) : real(text);
}

/** `text` with `\\` as a backslash, `\n` as a line feed and `\uXXXX` as that code point. @type {(text: string) => string} */
export function unescaped(text) {
  return text.replace(/\\(?:u([0-9A-Fa-f]{4})|(.?))/gsu, (_match, digits, character) => {
    if (digits === undefined && character !== "n" && character !== "\\") {
      throw new Error(`bad escape '\\${character}'`);
    }
    const found =
      digits === undefined ? (character === "n" ? "\n" : character) : String.fromCharCode(Number.parseInt(digits, 16));
    if (!found.isWellFormed()) {
      throw new Error(`no code point ${digits}`);
    }
    return found;
  });
}

/**
 * The case's values and each draw's options, by the name the package gives them, of `args`, split at each `then`.
 * @type {(args: string[], options: Grammar) => { asked: Map<string, unknown>, draws: Map<string, unknown>[] }}
 */
function request(args, options) {
  const asked = new Map();
  let drawing = new Map();
  const draws = [drawing];
  for (const arg of args) {
    if (arg === "then") {
      drawing = new Map();
      draws.push(drawing);
      continue;
    }
    const equals = arg.indexOf("=");
    const key = arg.slice(0, Math.max(equals, 0));
    const name = key.replace(/_(\w)/gu, (_match, letter) => letter.toUpperCase());
    const [into, reads] = CASE.has(key) ? [asked, CASE.get(key)] : [drawing, options.get(key)];
    if (reads === undefined || into.has(name)) {
      throw new Error(`bad argument '${arg}'`);
    }
    try {
      into.set(name, reads(arg.slice(equals + 1)));
    } catch {
      throw new Error(`bad argument '${arg}'`);
    }
  }
  return { asked, draws };
}

/**
 * Runs `draw` on a page of `document`; where `expected` is an error code, one that fails must leave the document saving
 * as before.
 * @type {(api: Api, document: Document, expected: string, draw: () => Promise<void>) => Promise<void>}
 */
export async function attempt(api, document, expected, draw) {
  const saved = async () =>
    snapshot(api, document).catch((/** @type {unknown} */ error) => {
      if (error instanceof api.PdfError) {
        return null;
      }
      throw error;
    });
  const code = /^[A-Za-z]+$/u.test(expected);
  const before = code ? await saved() : null;
  try {
    await draw();
  } catch (error) {
    if (code && error instanceof api.PdfError) {
      const after = await saved();
      if (before === null || after === null ? before !== after : !same(before, after)) {
        throw new Error(`failing with ${error.code}, the draw changed the document`);
      }
    }
    throw error;
  }
}

/**
 * Draws as the options after the PDF first in `args`, or `-` for a new document of one page, say, saves, reopens strict
 * and reads; without rendering every `draw_text` case passes on `CapabilityMissing`.
 * @type {(api: Api, environment: Environment, operation: string, args: string[], expected: string) => Promise<string>}
 */
export async function draw(api, environment, operation, args, expected) {
  const [path, ...rest] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const { asked, draws } = request(rest, DRAWS.get(operation) ?? new Map());
  const blank = path === "-";
  if (
    (asked.has("fit") && asked.get("read") !== "render") ||
    (blank ? asked.has("index") : asked.has("pageHeight") || asked.has("pageWidth"))
  ) {
    throw new Error("bad arguments");
  }
  const index = /** @type {number} */ (asked.get("index") ?? 0);
  /** @type {Document} */
  let document;
  /** @type {Page} */
  let page;
  if (blank) {
    document = await api.Document.create();
    const size = [...asked].filter(([name]) => name.startsWith("page"));
    page = await document.insertBlankPage(
      /** @type {InsertBlankPageOptions} */ (
        Object.fromEntries(size.map(([name, value]) => [name.slice("page".length).toLowerCase(), value]))
      ),
    );
  } else {
    document = await api.Document.open(await api.Source.fromBytes(await environment.bytes(path)));
    page = await document.page({ index });
  }
  const capable = (await api.capabilities()).includes("Rendering");
  for (const drawing of draws) {
    const options = Object.fromEntries(drawing);
    const drawn = attempt(api, document, expected, async () =>
      operation === "draw_text"
        ? page.drawText(null, /** @type {DrawTextOptions} */ (options))
        : page.drawPath(null, /** @type {DrawPathOptions} */ (options)),
    );
    if (operation === "draw_text" && !capable) {
      return missing(api, drawn, expected);
    }
    await drawn;
  }
  return read(
    api,
    document,
    index,
    /** @type {string | undefined} */ (asked.get("read")),
    /** @type {number | undefined} */ (asked.get("fit")),
    expected,
  );
}

/**
 * Page `index` of `document`, saved twice alike and reopened strict, which must leave no warning, read as `way`:
 * `render`, its pixels as `shownAt` gives them; `blocks`, its characters; undefined, `ok`.
 * @type {(api: Api, document: Document, index: number, way: string | undefined, fit: number | undefined, expected: string) => Promise<string>}
 */
export async function read(api, document, index, way, fit, expected) {
  const strict = new Map([["strict", ""]]);
  const saved = await reopen(api, await twice(api, document, new Map(), strict), strict);
  let value = "ok";
  if (way === "render") {
    value = await shownAt(api, saved, index, fit, expected);
  } else if (way === "blocks") {
    value = await listed(await saved.page({ index }), "Character");
  }
  const found = await FAMILIES.get("warnings")?.read(api, saved, strict, async () => {});
  if (found !== "none") {
    throw new Error(`warnings: ${found}`);
  }
  return value;
}
