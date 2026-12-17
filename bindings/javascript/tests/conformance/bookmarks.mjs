// Runs `bookmarks_*` cases: bookmarks added, pages inserted, saved and read back (ISO 32000-2:2020, 12.3.3; RFC 8118,
// 3).
import {
  U32,
  decimal,
  entry,
  integer,
  open,
  pdfNumber,
  policyOf,
  reopen,
  resolve,
  sourceOf,
  twice,
} from "../runner.mjs";

/**
 * @import { AddBookmarkOptions, Api, Bookmark, BookmarkInfo, Document } from "../api.mts"
 * @import { Environment, Obj } from "../runner.mjs"
 * @typedef {{ add: { options: AddBookmarkOptions, parent: number | undefined } } | { insert: { index: number, path: string } } | { saved: true }} Step
 */

/** The calls `closed=` names. */
const CALLS = new Set(["add", "bookmarks", "children", "info", "next"]);

/** Most bookmarks a case lists: past them the library missed a cycle. */
const MOST = 10_000;

/** The keys of an add step without a value. */
const FLAGS = new Set(["bold", "italic", "open"]);

/** The `add` step `step`, the `adds`-th; `parent=0` names the document's first bookmark. @type {(step: string, adds: number) => Step} */
function added(step, adds) {
  const [word, ...words] = step.split(" ");
  if (word !== "add") {
    throw new Error(`bad step '${step}'`);
  }
  /** @type {Record<string, string | number | boolean>} */
  const options = {};
  let parent;
  for (const item of words) {
    const at = item.indexOf("=");
    const [key, value] = at === -1 ? [item, ""] : [item.slice(0, at), item.slice(at + 1)];
    if (key in options || (key === "parent" && parent !== undefined) || FLAGS.has(key) === (at !== -1)) {
      throw new Error(`bad add '${item}'`);
    }
    if (FLAGS.has(key)) {
      options[key] = true;
    } else if (["title", "target", "color"].includes(key)) {
      options[key] = value;
    } else if (key === "index") {
      options[key] = integer(value, U32);
    } else if (key === "parent" && integer(value) >= 0 && integer(value) < adds) {
      parent = integer(value);
    } else {
      throw new Error(`bad add '${item}'`);
    }
  }
  return { add: { options: /** @type {AddBookmarkOptions} */ (options), parent } };
}

/**
 * Runs the steps after the path first in `args`, `-` a new document, and lists its bookmarks; a failed add must leave
 * `hasChanges` as it was. `parent=` may name a bookmark of the document before a save.
 * @param {Api} api
 * @param {Environment} environment
 * @param {boolean} file
 * @param {string[]} args
 * @returns {Promise<string>}
 */
export async function bookmarks(api, environment, file, args) {
  const [path, ...rest] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  /** @type {Step[]} */
  const steps = [];
  /** @type {Map<string, string>} */
  const given = new Map();
  /** @type {Set<string>} */
  const seen = new Set();
  /** @type {string | undefined} */
  let object;
  /** @type {string | undefined} */
  let closing;
  let adds = 0;
  for (const step of rest) {
    if (object !== undefined) {
      throw new Error("object= comes last");
    }
    if (step === "add" || step.startsWith("add ")) {
      adds += 1;
      steps.push(added(step, adds));
      continue;
    }
    const at = step.indexOf("=");
    const [key, value] = at === -1 ? [step, ""] : [step.slice(0, at), step.slice(at + 1)];
    if (seen.has(key) && key !== "insert" && key !== "saved") {
      throw new Error(`repeated ${key}`);
    }
    seen.add(key);
    const split = value.lastIndexOf("@");
    if (step === "saved") {
      steps.push({ saved: true });
    } else if (step === "strict") {
      given.set("strict", "");
    } else if (key === "depth_limit" && at !== -1) {
      given.set(key, String(integer(value)));
    } else if (key === "insert" && split > 0) {
      steps.push({ insert: { index: integer(value.slice(split + 1), U32), path: value.slice(0, split) } });
    } else if (key === "object" && value !== "") {
      object = value;
    } else if (key === "closed" && CALLS.has(value)) {
      closing = value;
    } else {
      throw new Error(`bad step '${step}'`);
    }
  }
  /** @type {Document} */
  let document;
  if (path === "-") {
    document = await api.Document.create(await policyOf(api, given));
  } else {
    const made = await sourceOf(api, environment, file, path);
    if (typeof made === "string") {
      return made;
    }
    document = await open(api, made, given);
  }
  /** @type {Bookmark[]} */
  const made = [];
  for (const step of steps) {
    if ("add" in step) {
      const { options, parent } = step.add;
      const under =
        parent === undefined
          ? null
          : parent === 0
            ? (await document.bookmarks()[Symbol.asyncIterator]().next()).value
            : made[parent - 1];
      if (under === undefined) {
        throw new Error("parent= names no bookmark");
      }
      if (closing === "add") {
        return shut(api, document, () => document.addBookmark(under, options));
      }
      const changed = await document.hasChanges();
      try {
        made.push(await document.addBookmark(under, options));
      } catch (error) {
        if (error instanceof api.PdfError && (await document.hasChanges()) !== changed) {
          throw new Error(`failing with ${error.code}, the add changed hasChanges`);
        }
        throw error;
      }
    } else if ("insert" in step) {
      const from = await sourceOf(api, environment, file, step.insert.path);
      if (typeof from === "string") {
        return from;
      }
      await document.insertPages(await open(api, from, new Map()), { index: step.insert.index });
    } else {
      document = await reopen(api, await twice(api, document, new Map()), given);
    }
  }
  return object === undefined ? listed(api, document, closing) : destination(document, object);
}

/** Closes `document`, then gives `ok` or the code `call` fails with. @type {(api: Api, document: Document, call: () => Promise<unknown>) => Promise<string>} */
async function shut(api, document, call) {
  await document.close();
  try {
    await call();
  } catch (error) {
    if (error instanceof api.PdfError) {
      return error.code;
    }
    throw error;
  }
  return "ok";
}

/** `<depth>:<title>:<target>`, then ` open`, ` bold`, ` italic` and ` color=<css>` when set. @type {(depth: number, info: BookmarkInfo) => string} */
function shown(depth, info) {
  const flags = /** @type {const} */ ([
    [info.open, " open"],
    [info.bold, " bold"],
    [info.italic, " italic"],
  ]);
  const line = `${depth}:${info.title}:${info.target}${flags.map(([set, word]) => (set ? word : "")).join("")}`;
  return info.color === "" ? line : `${line} color=${info.color}`;
}

/**
 * Each bookmark depth-first, ` | `-joined, `-` for none, then ` warnings=` and the clauses, if any; with `closing`, the
 * document closes right before that call, giving `shut`.
 * @type {(api: Api, document: Document, closing: string | undefined) => Promise<string>}
 */
async function listed(api, document, closing) {
  /** @type {string[]} */
  const found = [];
  if (closing === "bookmarks") {
    return shut(api, document, () => document.bookmarks()[Symbol.asyncIterator]().next());
  }
  const levels = [document.bookmarks()[Symbol.asyncIterator]()];
  for (let level = levels.at(-1); level !== undefined; level = levels.at(-1)) {
    if (closing === "next") {
      return shut(api, document, () => level.next());
    }
    const next = await level.next();
    if (next.done === true) {
      levels.pop();
      continue;
    }
    if (found.length >= MOST) {
      throw new Error(`more than ${MOST} bookmarks`);
    }
    const bookmark = next.value;
    if (closing === "info") {
      return shut(api, document, () => bookmark.info());
    }
    found.push(shown(levels.length - 1, await bookmark.info()));
    if (closing === "children") {
      return shut(api, document, () => bookmark.children()[Symbol.asyncIterator]().next());
    }
    levels.push(bookmark.children()[Symbol.asyncIterator]());
  }
  const clauses = [];
  for await (const deviation of document.warnings()) {
    clauses.push(deviation.clause);
  }
  const value = found.join(" | ") || "-";
  return clauses.length === 0 ? value : `${value} warnings=${clauses.join(";")}`;
}

/**
 * The array or number `path` reaches from the catalog, `null` past a missing last key (ISO 32000-2:2020, 7.3.9); a page in an
 * array as `page=N`, 1-based (12.3.2.2).
 * @type {(document: Document, path: string) => Promise<string>}
 */
async function destination(document, path) {
  /** @type {Map<string, number>} */
  const pages = new Map();
  for (let index = 0; index < (await document.pageCount()); index += 1) {
    const id = await (await document.page({ index })).id();
    pages.set(`${id.number} ${id.generation}`, index + 1);
  }
  /** @type {Obj | undefined} */
  let value = { ref: await document.catalog() };
  const steps = path.split("/");
  for (const [at, step] of steps.entries()) {
    const held = await resolve(document, value);
    value = "array" in held ? (/^\d+$/u.test(step) ? held.array[Number(step)] : undefined) : entry(held, step);
    if (value === undefined) {
      if (at < steps.length - 1) {
        throw new Error(`path ${path} misses ${step}`);
      }
      return "null";
    }
  }
  const items = await resolve(document, value);
  if ("other" in items) {
    return items.other === "null" ? "null" : decimal(pdfNumber(items.other));
  }
  if (!("array" in items)) {
    throw new Error(`path ${path} reaches no array or number`);
  }
  return `[${items.array
    .map((item) => {
      const page = "ref" in item ? pages.get(`${item.ref.number} ${item.ref.generation}`) : undefined;
      if (page !== undefined) {
        return `page=${page}`;
      }
      if ("name" in item) {
        return `/${item.name}`;
      }
      if ("other" in item) {
        return item.other === "null" ? "null" : decimal(pdfNumber(item.other));
      }
      throw new Error("a destination holds what the runner cannot show");
    })
    .join(" ")}]`;
}
