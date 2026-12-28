// Runs `draw_path`, `draw_text` and `stamp` cases, and reads what a page gives after a draw, saved and reopened strict.
import { UNITS, listed } from "./blocks.mjs";
import { entries, finds, held, program } from "./fonts.mjs";
import { missing, shownAt } from "./render.mjs";
import { listed as hitsOf } from "./search.mjs";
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
 * @import { Api, BlockUnit, Document, DrawPathOptions, DrawTextOptions, InsertBlankPageOptions, Page, Source, StampOptions } from "../api.mts"
 * @typedef {Map<string, (text: string) => unknown>} Grammar The value each key takes.
 */

/** The keys of the case rather than of a draw. @type {Grammar} */
const CASE = new Map(
  /** @type {[string, (text: string) => unknown][]} */ ([
    ["at", String],
    ["find", String],
    ["fit", (text) => integer(text, U32)],
    ["index", (text) => integer(text, U32)],
    ["page_height", real],
    ["page_width", real],
    ["read", oneOf(["blocks", "font", "fonts", "program", "render", "search"])],
    ["unit", oneOf(UNITS)],
  ]),
);
/** The options of each operation's draw. @type {Map<string, Grammar>} */
export const DRAWS = new Map([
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
        ["add", listOf(String, ",", false)],
        ["align", oneOf(["Center", "End", "Justify", "Start"])],
        ["color", String],
        ["direction", oneOf(["Auto", "LeftToRight", "RightToLeft", "Vertical"])],
        ["fallback", listOf(String, ",", false)],
        ["font", String],
        ["font_size", number],
        ["line_height", number],
        ["opacity", number],
        ["page", (text) => integer(text, U32)],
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
    ["add", listOf(String, ",", false)],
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
/** What `whole`, the key of a text draw without a value, means. @type {Map<string, unknown>} */
export const WHOLE = new Map([["whole", true]]);
/** What each key of a stamp without a value means. @type {Map<string, unknown>} */
const FLAGS = new Map(
  /** @type {[string, unknown][]} */ ([
    ["cancel", 0],
    ["under", true],
  ]),
);

/** What only a `read=` of the case takes, which `font`, `program` and `search` need. */
const NEEDS = /** @type {[string, string[], boolean][]} */ ([
  ["at", ["font"], true],
  ["find", ["program", "search"], true],
  ["fit", ["render"], false],
  ["unit", ["blocks"], false],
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
 * The case's values, of `keys` and added to `asked`, and each draw's options, by the name the package gives them, of
 * `args`, split at each `then`; `flags` are the keys without a value.
 * @type {(args: string[], options: Grammar, flags?: Map<string, unknown>, keys?: Grammar, asked?: Map<string, unknown>) => { asked: Map<string, unknown>, draws: Map<string, unknown>[] }}
 */
export function request(args, options, flags = new Map(), keys = CASE, asked = new Map()) {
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
    const into = keys.has(key) ? asked : drawing;
    const reads = flag ? () => flags.get(arg) : (options.get(key) ?? keys.get(key));
    if (reads === undefined || into.has(name)) {
      throw new Error(`bad argument '${arg}'`);
    }
    try {
      into.set(name, reads(arg.slice(equals + 1)));
    } catch {
      throw new Error(`bad argument '${arg}'`);
    }
  }
  if (draws.some((given) => given.has("whole") && !given.has("add"))) {
    throw new Error("whole needs add=");
  }
  return { asked, draws };
}

/** What `document` saves with the save options `saving`; null when that fails. @type {(api: Api, document: Document, saving: Map<string, string>) => Promise<Uint8Array | null>} */
export async function saved(api, document, saving) {
  try {
    return await snapshot(api, document, saving);
  } catch (error) {
    if (error instanceof api.PdfError) {
      return null;
    }
    throw error;
  }
}

/** Whether two saves, null for one that failed, are alike. @type {(one: Uint8Array | null, other: Uint8Array | null) => boolean} */
export function alike(one, other) {
  return one === null || other === null ? one === other : same(one, other);
}

/**
 * Runs `draw` on a page of `document`; where `expected` is an error code, one that fails must leave the document saving
 * as before with the save options `saving`.
 * @type {(api: Api, document: Document, expected: string, draw: () => Promise<void>, saving?: Map<string, string>) => Promise<void>}
 */
export async function attempt(api, document, expected, draw, saving = new Map()) {
  const code = /^[A-Za-z]+$/u.test(expected);
  const before = code ? await saved(api, document, saving) : null;
  try {
    await draw();
  } catch (error) {
    if (code && error instanceof api.PdfError) {
      if (!alike(before, await saved(api, document, saving))) {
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
    NEEDS.some(([key, ways, needed]) =>
      ways.includes(String(asked.get("read"))) ? needed && !asked.has(key) : asked.has(key),
    ) ||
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

/** Sources of the font files at `paths`, if any. @type {(api: Api, environment: Environment, paths: unknown) => Promise<Source[]>} */
async function fontsOf(api, environment, paths) {
  const sources = [];
  for (const path of /** @type {string[]} */ (paths ?? [])) {
    sources.push(await api.Source.fromBytes(await environment.bytes(path)));
  }
  return sources;
}

/**
 * The page `drawing` is made on, `page` or its own, its options, and a function adding its fonts first.
 * @type {(api: Api, environment: Environment, document: Document, page: Page, drawing: Map<string, unknown>) => Promise<{ fonts: () => Promise<void>, on: Page, options: object }>}
 */
export async function prepared(api, environment, document, page, drawing) {
  const { add, page: own, whole, ...options } = Object.fromEntries(drawing);
  const sources = await fontsOf(api, environment, add);
  const on = own === undefined ? page : await document.page({ index: /** @type {number} */ (own) });
  const fonts = async () => {
    for (const source of sources) {
      await document.addFont(source, { whole: whole === true });
    }
  };
  return { fonts, on, options };
}

/**
 * Draws as the options after the PDF first in `args`, or `-` for a new document of one page, say, saves, reopens strict
 * and reads; where a draw adds fonts, a new document is saved and opened first, and an incremental save must read as a
 * rewrite. Without rendering every `draw_text` case passes on `CapabilityMissing`.
 * @type {(api: Api, environment: Environment, operation: string, args: string[], expected: string) => Promise<string>}
 */
export async function draw(api, environment, operation, args, expected) {
  const [path, ...rest] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const writes = operation === "draw_text";
  const { asked, draws } = request(rest, DRAWS.get(operation) ?? new Map(), writes ? WHOLE : undefined);
  if (!writes && ["font", "fonts", "program", "search"].includes(String(asked.get("read")))) {
    throw new Error("bad arguments");
  }
  const sought = asked.get("find");
  if (typeof sought === "string") {
    asked.set("find", asked.get("read") === "program" ? finds(sought) : unescaped(sought));
  }
  const adds = draws.some((drawing) => drawing.has("add"));
  let { document, index, page } = await begun(api, environment, path, asked);
  if (adds && path === "-") {
    document = await reopen(api, await snapshot(api, document), new Map());
    page = await document.page({ index });
  }
  const capable = (await api.capabilities()).includes("Rendering");
  for (const drawing of draws) {
    const { fonts, on, options } = await prepared(api, environment, document, page, drawing);
    const drawn = attempt(api, document, expected, async () => {
      await fonts();
      return writes
        ? on.drawText(null, /** @type {DrawTextOptions} */ (options))
        : on.drawPath(null, /** @type {DrawPathOptions} */ (options));
    });
    if (writes && !capable) {
      return missing(api, drawn, expected);
    }
    await drawn;
  }
  const value = await read(api, document, index, asked, expected);
  if (adds) {
    const updated = await read(api, document, index, asked, expected, new Map([["mode", "Incremental"]]));
    if (updated !== value) {
      throw new Error(`'${value}' of a rewrite, '${updated}' of an incremental save`);
    }
  }
  return value;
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
    const { add, cancel, image, ...options } =
      /** @type {StampOptions & { add?: string[], cancel?: number, image?: string }} */ (Object.fromEntries(drawing));
    const fonts = await fontsOf(api, environment, add);
    bytes = image === undefined ? null : await environment.bytes(image);
    const source = bytes === null ? null : await api.Source.fromBytes(bytes);
    const progress = cancel === undefined ? null : bounded(cancel);
    const stamped = attempt(api, document, expected, async () => {
      for (const font of fonts) {
        await document.addFont(font);
      }
      return document.stamp(source, progress, options);
    });
    if (!capable && source === null && (options.text ?? "") !== "") {
      return missing(api, stamped, expected);
    }
    await stamped;
  }
  if (asked.get("read") === "copies") {
    if (bytes === null) {
      throw new Error("read=copies needs image=");
    }
    return copies(await twice(api, document, new Map()), bytes);
  }
  return read(api, document, index, asked, expected);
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
 * What `seen` gives of `document`, saved twice alike with the save options `saving` and reopened with the open options
 * `strict`, which must leave no warning.
 * @type {(api: Api, document: Document, saving: Map<string, string>, strict: Map<string, string>, seen: (saved: Document) => Promise<string>) => Promise<string>}
 */
export async function resaved(api, document, saving, strict, seen) {
  const saved = await reopen(api, await twice(api, document, saving, strict), strict);
  const value = await seen(saved);
  const found = await FAMILIES.get("warnings")?.read(api, saved, strict, async () => {});
  if (found !== "none") {
    throw new Error(`warnings: ${found}`);
  }
  return value;
}

/**
 * Page `index` of `document`, `resaved` strict with the save options `saving`, read as `read=` of `asked` says: `render`,
 * its pixels as `shownAt` gives them, with `fit=`; `blocks`, its blocks in `unit=`, by default characters; `matrix`, the
 * CTM at each `Do`; `artifact`, as `artifact` gives; `font` with `at=`, `fonts` and `program` with `find=`, as
 * `entries`, `held` and `program` do; `search`, the hits of `find=`; none, `ok`.
 * @type {(api: Api, document: Document, index: number, asked: Map<string, unknown>, expected: string, saving?: Map<string, string>) => Promise<string>}
 */
export async function read(api, document, index, asked, expected, saving = new Map()) {
  return resaved(api, document, saving, new Map([["strict", ""]]), async (saved) => {
    switch (asked.get("read")) {
      case "render":
        return shownAt(api, saved, index, /** @type {number | undefined} */ (asked.get("fit")), expected);
      case "blocks":
        return listed(await saved.page({ index }), /** @type {BlockUnit} */ (asked.get("unit") ?? "Character"));
      case "matrix":
        return imageRead(api, saved, index, "matrix");
      case "artifact":
        return artifact(api, saved, index);
      case "font":
        return entries(saved, index, /** @type {string} */ (asked.get("at")));
      case "fonts":
        return held(api, saved);
      case "program":
        return program(api, saved, index, /** @type {Uint8Array[]} */ (asked.get("find")));
      case "search":
        return hitsOf(saved.search({ query: /** @type {string} */ (asked.get("find")) }));
      default:
        return "ok";
    }
  });
}
