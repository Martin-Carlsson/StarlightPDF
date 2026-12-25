// Runs `draw_path`, `draw_text` and `stamp` cases, and reads what a page gives after a draw, saved and reopened strict.
import { listed } from "./blocks.mjs";
import { missing, shownAt } from "./render.mjs";
import {
  FAMILIES,
  U32,
  bounded,
  contents,
  entry,
  find,
  imageRead,
  integer,
  kid,
  listOf,
  oneOf,
  real,
  reopen,
  same,
  snapshot,
  tokens,
  twice,
} from "../runner.mjs";

/**
 * @import { Environment } from "../runner.mjs"
 * @import { Api, Document, DrawPathOptions, DrawTextOptions, InsertBlankPageOptions, Page, StampOptions } from "../api.mts"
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

/** The options of a stamp, its image and progress, and what its cases read. @type {Grammar} */
const STAMP = new Map(
  /** @type {[string, (text: string) => unknown][]} */ ([
    ["anchor", oneOf(["Bottom", "BottomLeft", "BottomRight", "Center", "Left", "Right", "Top", "TopLeft", "TopRight"])],
    ["bates_start", (text) => integer(text)],
    ["cancel", (text) => integer(text)],
    ["color", String],
    ["degrees", number],
    ["font", String],
    ["font_size", number],
    ["height", number],
    ["image", String],
    ["margin", number],
    ["opacity", number],
    ["pages", listOf((text) => integer(text, U32), ",", true)],
    ["read", oneOf(["artifact", "blocks", "copies", "matrix", "render"])],
    ["text", unescaped],
    ["width", number],
  ]),
);
/** What each key of a stamp without a value means. @type {Map<string, unknown>} */
const FLAGS = new Map(
  /** @type {[string, unknown][]} */ ([
    ["cancel", 0],
    ["under", true],
  ]),
);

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
 * The case's values and each draw's options, by the name the package gives them, of `args`, split at each `then`;
 * `flags` are the keys without a value.
 * @type {(args: string[], options: Grammar, flags?: Map<string, unknown>) => { asked: Map<string, unknown>, draws: Map<string, unknown>[] }}
 */
function request(args, options, flags = new Map()) {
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
    const flag = flags.has(arg);
    const key = flag ? arg : arg.slice(0, Math.max(equals, 0));
    const name = key.replace(/_(\w)/gu, (_match, letter) => letter.toUpperCase());
    const into = CASE.has(key) ? asked : drawing;
    const reads = flag ? () => flags.get(arg) : (options.get(key) ?? CASE.get(key));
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
 * The PDF at `path`, or for `-` a new document of one page, its page `index=` and that index, as `asked` says.
 * @type {(api: Api, environment: Environment, path: string, asked: Map<string, unknown>) => Promise<{ document: Document, index: number, page: Page }>}
 */
async function begun(api, environment, path, asked) {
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
  return { document, index, page };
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
  const { document, index, page } = await begun(api, environment, path, asked);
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
 * Stamps as the options after the PDF first in `args`, or `-`, say, saves, reopens strict and reads; without rendering a
 * case passes when its first stamp of text fails `CapabilityMissing`.
 * @type {(api: Api, environment: Environment, args: string[], expected: string) => Promise<string>}
 */
export async function stamp(api, environment, args, expected) {
  const [path, ...rest] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const { asked, draws } = request(rest, STAMP, FLAGS);
  const { document, index } = await begun(api, environment, path, asked);
  const capable = (await api.capabilities()).includes("Rendering");
  /** @type {Uint8Array | null} */
  let bytes = null;
  for (const drawing of draws) {
    const { cancel, image, ...options } = /** @type {StampOptions & { cancel?: number, image?: string }} */ (
      Object.fromEntries(drawing)
    );
    bytes = image === undefined ? null : await environment.bytes(image);
    const source = bytes === null ? null : await api.Source.fromBytes(bytes);
    const progress = cancel === undefined ? null : bounded(cancel);
    const stamped = attempt(api, document, expected, async () => document.stamp(source, progress, options));
    if (!capable && source === null && (options.text ?? "") !== "") {
      return missing(api, stamped, expected);
    }
    await stamped;
  }
  const way = /** @type {string | undefined} */ (asked.get("read"));
  if (way === "copies") {
    if (bytes === null) {
      throw new Error("read=copies needs image=");
    }
    return copies(await twice(api, document, new Map()), bytes);
  }
  return read(api, document, index, way, /** @type {number | undefined} */ (asked.get("fit")), expected);
}

/** How often `image` is, byte for byte, in `saved`. @type {(saved: Uint8Array, image: Uint8Array) => string} */
function copies(saved, image) {
  let count = 0;
  for (let at = find(saved, image, 0); at >= 0; at = find(saved, image, at + 1)) {
    count += 1;
  }
  return String(count);
}

/**
 * `artifact` when each operator showing text or painting an XObject on kid `index` of the root page tree node is in an
 * `Artifact` marked-content sequence, `content` when one is not, `none` without one (ISO 32000-2:2020, 14.6, 14.8.2.2.2).
 * @type {(api: Api, document: Document, index: number) => Promise<string>}
 */
async function artifact(api, document, index) {
  const content = await contents(api, document, entry(await kid(document, index), "Contents"));
  /** @type {boolean[]} */
  const open = [];
  /** @type {string[]} */
  const operands = [];
  let found = "none";
  for (const word of tokens(new TextDecoder("latin1").decode(content))) {
    if (!/^[A-Za-z'"]/u.test(word)) {
      operands.push(word);
      continue;
    }
    if (word === "BMC" || word === "BDC") {
      open.push(operands[0] === "/Artifact");
    } else if (word === "EMC") {
      if (open.pop() === undefined) {
        throw new Error("marked content does not balance");
      }
    } else if (["Tj", "TJ", "'", '"', "Do"].includes(word)) {
      found = open.includes(true) && found !== "content" ? "artifact" : "content";
    }
    operands.length = 0;
  }
  if (open.length > 0) {
    throw new Error("marked content does not balance");
  }
  return found;
}

/**
 * Page `index` of `document`, saved twice alike and reopened strict, which must leave no warning, read as `way`:
 * `render`, its pixels as `shownAt` gives them; `blocks`, its characters; `matrix`, the CTM at each `Do`; `artifact`,
 * as `artifact` gives; undefined, `ok`.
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
  } else if (way === "matrix") {
    value = await imageRead(api, saved, index, way);
  } else if (way === "artifact") {
    value = await artifact(api, saved, index);
  }
  const found = await FAMILIES.get("warnings")?.read(api, saved, strict, async () => {});
  if (found !== "none") {
    throw new Error(`warnings: ${found}`);
  }
  return value;
}
