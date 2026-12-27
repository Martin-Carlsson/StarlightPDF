// Runs `edit_text` cases, and reads what a page gives after an edit, saved both ways and reopened strict.
import { ADD, infos } from "./annotation.mjs";
import { UNITS, listed as blocksOf } from "./blocks.mjs";
import { DRAWS, WHOLE, attempt, number, prepared, request, resaved, unescaped } from "./draw.mjs";
import { values } from "./fonts.mjs";
import { listed as hitsOf } from "./search.mjs";
import { STRING, contentTokens, formAt, isOperator, renderedImage, same } from "./redact.mjs";
import { missing, shownAt } from "./render.mjs";
import { listed as spansOf } from "./text.mjs";
import {
  OPEN,
  U32,
  area,
  contents,
  entry,
  failed,
  hex,
  integer,
  kid,
  listOf,
  named,
  objectAt,
  oneOf,
  open,
  parse,
  parseObject,
  places,
  policyOf,
  real,
  reopen,
  resolve,
  snapshot,
  stringBytes,
  text,
} from "../runner.mjs";

/**
 * @import { Image } from "./decode.mjs"
 * @import { Grammar } from "./draw.mjs"
 * @import { Area, Environment, Obj } from "../runner.mjs"
 * @import { AddAnnotationOptions, Api, BlockUnit, Document, DrawTextOptions, EditTextOptions, Page } from "../api.mts"
 * @typedef {{ codes: number[], properties: string, tag: string }} Sequence A marked-content sequence: the codes shown in it, its properties as ` KEY=value` each, and its tag.
 * @typedef {{ api: Api, document: Document, found: Sequence[], open: Sequence[] }} Marks The sequences begun so far and those not ended.
 * @typedef {{ annotations: AddAnnotationOptions[], asked: Map<string, unknown>, draws: Map<string, unknown>[], edits: Map<string, unknown>[], opening: Map<string, string> }} Request The annotations to add, the case's values, its draws and edits, and how the PDF is opened.
 */

/** The keys of the case rather than of a draw or edit. @type {Grammar} */
const CASE = new Map(
  /** @type {[string, (text: string) => unknown][]} */ ([
    ["at", String],
    ["except", listOf((item) => area(places(item)), ";", false)],
    ["find", unescaped],
    ["fit", (value) => integer(value, U32)],
    ["index", (value) => integer(value, U32)],
    ["page_count", (value) => integer(value, U32)],
    ["page_height", real],
    ["page_width", real],
    ["read", oneOf(["blocks", "info", "marked", "object", "pixels", "render", "search", "text"])],
    // These take no value.
    ["reading_order", oneOf([])],
    ["redacted", oneOf([])],
    ["unit", oneOf(UNITS)],
  ]),
);
/** The options of an edit. @type {Grammar} */
const EDIT = new Map(
  /** @type {[string, (text: string) => unknown][]} */ ([
    ["add", listOf(String, ",", false)],
    ["color", String],
    ["fallback", listOf(String, ",", false)],
    ["font", String],
    ["font_size", number],
    ["height", number],
    ["page", (value) => integer(value, U32)],
    ["text", unescaped],
    ["width", number],
    ["x", number],
    ["y", number],
  ]),
);
/** What each key without a value means. @type {Map<string, unknown>} */
export const FLAGS = new Map([...WHOLE, ["reading_order", true], ["redacted", true]]);
/** As `FLAGS`, of an annotation to add. @type {Map<string, unknown>} */
const ADD_FLAGS = new Map([
  ["popup", true],
  ["reading_order", true],
  ["redacted", true],
]);
/** What only a `read=` of the case takes, which `object`, `search` and `blocks` need. */
const NEEDS = /** @type {const} */ ([
  ["at", "object", true],
  ["except", "pixels", false],
  ["find", "search", true],
  ["fit", "render", false],
  ["readingOrder", "text", false],
  ["unit", "blocks", true],
]);
/** The entries of a property list that `read=marked` gives. */
const PROPERTIES = ["MCID", "ActualText", "E"];
/** The save options of an incremental save. */
export const INCREMENTAL = new Map([["mode", "Incremental"]]);

/**
 * What `args` ask of the PDF at `path`, or `-`: any draws, then after `word` the edits, of `options`, `flags` the keys
 * without a value.
 * @type {(path: string, args: string[], word?: string, options?: Grammar, flags?: Map<string, unknown>) => Request}
 */
export function requested(path, args, word = "edit", options = EDIT, flags = FLAGS) {
  /** @type {(arg: string) => boolean} */
  const opens = (arg) => OPEN.has(arg.split("=")[0] ?? "");
  const opening = parse(args.filter(opens), OPEN, []);
  const at = args.indexOf(word);
  /** @type {Map<string, unknown>} */
  const asked = new Map();
  /** @type {(given: string[], own: Grammar | undefined, bare: Map<string, unknown>) => Map<string, unknown>[]} */
  const parts = (given, own = new Map(), bare) =>
    request(
      given.filter((arg) => !opens(arg)),
      own,
      bare,
      CASE,
      asked,
    ).draws;
  const before = args.slice(0, Math.max(at, 0));
  const marked = before.indexOf("annotate");
  const drawing = marked < 0 ? before : before.slice(0, marked);
  const draws = drawing.length > 0 ? parts(drawing, DRAWS.get("draw_text"), FLAGS) : [];
  const adds = marked < 0 ? [] : parts(before.slice(marked + 1), new Map(ADD), ADD_FLAGS);
  const edits = parts(args.slice(at + 1), options, flags);
  if (
    at === 0 ||
    adds.some((given) => !given.has("add")) ||
    (asked.has("redacted") && !asked.has("read")) ||
    NEEDS.some(([key, way, needed]) => (asked.get("read") === way ? needed && !asked.has(key) : asked.has(key))) ||
    (path === "-"
      ? asked.has("index") && !asked.has("pageCount")
      : ["pageCount", "pageHeight", "pageWidth"].some((key) => asked.has(key)))
  ) {
    throw new Error("bad arguments");
  }
  const annotations = adds.map((given) => {
    const { add: kind, ...options } = Object.fromEntries(given);
    return /** @type {AddAnnotationOptions} */ ({ kind, ...options });
  });
  return { annotations, asked, draws, edits, opening };
}

/** What `step`, named `way`, gives; its failure as a plain error, so that no expected code matches it. @type {<T>(api: Api, way: string, step: () => Promise<T>) => Promise<T>} */
export async function sure(api, way, step) {
  try {
    return await step();
  } catch (error) {
    const why =
      error instanceof api.PdfError ? failed(error, "- object=") : error instanceof Error ? error.message : "";
    throw new Error(`${way}: ${why}`, { cause: error });
  }
}

/**
 * The PDF at `path`, or for `-` a new document of `page_count=` pages, with the draws made on its page and the
 * annotations added, for a new document or after either saved and opened again. Without rendering a draw must fail
 * `CapabilityMissing` and leaves the page as it was.
 * @type {(api: Api, environment: Environment, path: string, request: Request) => Promise<Document>}
 */
export async function begun(api, environment, path, { annotations, asked, draws, opening }) {
  const blank = path === "-";
  /** @type {Document} */
  let document;
  if (blank) {
    document = await api.Document.create(await policyOf(api, opening));
    for (let made = 0; made < Number(asked.get("pageCount") ?? 1); made += 1) {
      await document.insertBlankPage({
        ...(asked.has("pageHeight") ? { height: /** @type {number} */ (asked.get("pageHeight")) } : {}),
        ...(asked.has("pageWidth") ? { width: /** @type {number} */ (asked.get("pageWidth")) } : {}),
      });
    }
  } else {
    document = await open(api, await api.Source.fromBytes(await environment.bytes(path)), opening);
  }
  const page = await document.page({ index: indexOf(asked) });
  const capable = (await api.capabilities()).includes("Rendering");
  for (const drawing of draws) {
    const { fonts, on, options } = await prepared(api, environment, document, page, drawing);
    const drawn = fonts().then(async () => on.drawText(null, /** @type {DrawTextOptions} */ (options)));
    await (capable ? drawn : missing(api, drawn, ""));
  }
  for (const options of annotations) {
    await page.addAnnotation(null, options);
  }
  return blank || draws.length > 0 || annotations.length > 0
    ? reopen(api, await snapshot(api, document), opening)
    : document;
}

/** The page a case edits and reads. @type {(asked: Map<string, unknown>) => number} */
function indexOf(asked) {
  return /** @type {number} */ (asked.get("index") ?? 0);
}

/**
 * Makes `edit` on `page` of `document`, or a page of its own, once its fonts are added; where `expected` begins with an
 * error code, one that fails must leave the document saving as before, both ways.
 * @type {(api: Api, environment: Environment, document: Document, page: Page, edit: Map<string, unknown>, expected: string) => Promise<void>}
 */
async function edited(api, environment, document, page, edit, expected) {
  const { fonts, on, options } = await sure(api, "the edit's fonts or page", async () =>
    prepared(api, environment, document, page, edit),
  );
  const [code = ""] = expected.split(" ");
  const rewritten = async () =>
    attempt(api, document, code, async () => {
      await fonts();
      return on.editText(/** @type {EditTextOptions} */ (options));
    });
  return attempt(api, document, code, rewritten, INCREMENTAL);
}

/**
 * Edits as the options after the PDF first in `args`, or `-` for a new document of one page, say, saves both ways,
 * reopens strict and reads, alike of both; only the failure of an edit is a `PdfError`. Without rendering a case passes
 * when its first edit fails `CapabilityMissing`, the document unchanged.
 * @type {(api: Api, environment: Environment, args: string[], expected: string) => Promise<string>}
 */
export async function editText(api, environment, args, expected) {
  const [path, ...rest] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  // `query=` is `find=` by the name a draw gives it.
  const asking = requested(
    path,
    rest.map((arg) => arg.replace(/^query=/u, "find=")),
  );
  const { asked, edits } = asking;
  const index = indexOf(asked);
  const [document, page] = await sure(api, "before the edit", async () => {
    const made = await begun(api, environment, path, asking);
    return /** @type {const} */ ([made, await made.page({ index })]);
  });
  if (!(await api.capabilities()).includes("Rendering")) {
    const first = edited(api, environment, document, page, edits[0] ?? new Map(), "CapabilityMissing");
    return missing(api, first, expected);
  }
  const before =
    asked.get("read") === "pixels"
      ? await sure(api, "the render before the edit", async () => renderedImage(api, document, index))
      : undefined;
  for (const edit of edits) {
    await edited(api, environment, document, page, edit, expected);
  }
  return readSaved(api, document, asking, before, expected);
}

/**
 * What `read=` of the request gives of `document` saved, whose page rendered as `before` before the edits, alike after a
 * rewrite and an incremental save.
 * @type {(api: Api, document: Document, request: Request, before: Image | undefined, expected: string) => Promise<string>}
 */
export async function readSaved(api, document, { asked, opening }, before, expected) {
  const strict = new Map([...opening].filter(([key]) => ["cmaps", "password"].includes(key)));
  strict.set("strict", "");
  /** @type {(way: string, saving: Map<string, string>) => Promise<string>} */
  const read = async (way, saving) =>
    sure(api, way, async () =>
      resaved(api, document, saving, strict, async (saved) => shown(api, saved, asked, before, expected)),
    );
  const rewritten = await read("after a rewrite", new Map());
  const updated = await read("after an incremental save", INCREMENTAL);
  if (updated !== rewritten) {
    throw new Error(`'${rewritten}' of a rewrite, '${updated}' of an incremental save`);
  }
  return rewritten;
}

/**
 * What `read=` of `asked` gives of `saved`, whose page rendered as `before` before the edits, its redactions applied
 * first if `redacted`; none: `ok`.
 * @type {(api: Api, saved: Document, asked: Map<string, unknown>, before: Image | undefined, expected: string) => Promise<string>}
 */
async function shown(api, saved, asked, before, expected) {
  const index = indexOf(asked);
  if (asked.has("redacted")) {
    await saved.applyRedactions();
  }
  switch (asked.get("read")) {
    case "blocks":
      return blocksOf(await saved.page({ index }), /** @type {BlockUnit} */ (asked.get("unit")));
    case "info":
      return infos(await saved.page({ index }));
    case "marked":
      return marked(api, saved, index);
    case "object":
      return values(saved, await objectAt(saved, await saved.catalog()), /** @type {string} */ (asked.get("at")));
    case "pixels":
      return same(api, before, saved, index, /** @type {Area[]} */ (asked.get("except") ?? []), expected);
    case "render":
      return shownAt(api, saved, index, /** @type {number | undefined} */ (asked.get("fit")), expected);
    case "search":
      return hitsOf(saved.search({ query: /** @type {string} */ (asked.get("find")) }));
    case "text": {
      const spans = await spansOf(await saved.page({ index }), asked.has("readingOrder"));
      // A subset tag but the corpus files' own (ISO 32000-2:2020, 9.9.2).
      return spans.replace(/\[(?!ABCDEF)[A-Z]{6}\+/gu, "[TAG+");
    }
    default:
      return "ok";
  }
}

/**
 * Each marked-content sequence of the content of page `index` and of the forms it draws, in the order begun, as
 * `TAG [CODES]` and its properties, `;`-separated, or `none` (ISO 32000-2:2020, 14.6).
 * @type {(api: Api, document: Document, index: number) => Promise<string>}
 */
async function marked(api, document, index) {
  const page = await kid(document, index);
  /** @type {Marks} */
  const marks = { api, document, found: [], open: [] };
  await sequences(marks, await contents(api, document, entry(page, "Contents")), entry(page, "Resources"), 0);
  const items = marks.found.map(({ codes, properties, tag }) => `${tag} [${hex(Uint8Array.from(codes))}]${properties}`);
  return items.join(";") || "none";
}

/** Reads the sequences of `content`, drawn with `resources`, following forms, `depth` deep. @type {(marks: Marks, content: Uint8Array, resources: Obj | undefined, depth: number) => Promise<void>} */
async function sequences(marks, content, resources, depth) {
  const outside = marks.open.length;
  /** @type {string[]} */
  const operands = [];
  for (const word of contentTokens(content)) {
    if (!isOperator(word)) {
      operands.push(word);
      continue;
    }
    if (word === "BMC" || word === "BDC") {
      const sequence = await begins(marks.document, operands, resources);
      marks.found.push(sequence);
      marks.open.push(sequence);
    } else if (word === "EMC") {
      if (marks.open.length <= outside) {
        throw new Error("marked content does not balance");
      }
      marks.open.pop();
    } else if (["Tj", "TJ", "'", '"'].includes(word)) {
      const codes = operands.filter((operand) => STRING.test(operand)).flatMap((found) => [...stringBytes(found)]);
      for (const sequence of marks.open) {
        sequence.codes = sequence.codes.concat(codes);
      }
    } else if (word === "Do") {
      const label = (operands.at(-1) ?? "").replace(/^\//u, "");
      const form = await formAt(marks.api, marks.document, label, resources, depth);
      if (form !== undefined) {
        await sequences(marks, form.content, entry(form.dictionary, "Resources") ?? resources, depth + 1);
      }
    }
    operands.length = 0;
  }
  if (marks.open.length !== outside) {
    throw new Error("marked content does not balance");
  }
}

/** The sequence `operands` begin: a tag and, of `BDC`, a property list, direct or named in `resources`. @type {(document: Document, operands: string[], resources: Obj | undefined) => Promise<Sequence>} */
async function begins(document, [tag = "", ...list], resources) {
  if (!tag.startsWith("/")) {
    throw new Error(`cannot read the marked content ${tag}`);
  }
  /** @type {Obj | undefined} */
  let given;
  if (list.length > 0) {
    [given] = parseObject(list, 0);
    if ("name" in given) {
      given = await resolve(document, await named(document, resources, "Properties", given.name));
    }
  }
  let properties = "";
  for (const key of PROPERTIES) {
    const value = given === undefined ? undefined : entry(given, key);
    if (value !== undefined) {
      const token = text(await resolve(document, value));
      properties += ` ${key}=${STRING.test(token) ? `<${hex(stringBytes(token))}>` : token}`;
    }
  }
  return { codes: [], properties, tag: tag.slice(1) };
}
