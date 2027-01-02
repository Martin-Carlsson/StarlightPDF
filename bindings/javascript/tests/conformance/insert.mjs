// Runs `insert_pages_*` cases: pages of one document inserted into another (ISO 32000-2:2020, 7.7.3.2, 7.7.3.4, 12.3.2).
import {
  U32,
  decimal,
  entry,
  integer,
  listOf,
  objectAt,
  open,
  parse,
  policyOf,
  reopen,
  resolve,
  sourceOf,
  streamBytes,
  stringBytes,
  text,
  tokens,
  twice,
  white,
} from "../runner.mjs";

/**
 * @import { Api, Document, ObjectId } from "../api.mts"
 * @import { Environment, Obj } from "../runner.mjs"
 */

/** Most ancestors looked through for an inherited entry, and levels of a name tree. */
const DEPTH = 32;

/** The keys of an insert case. */
const KEYS = new Set(["allow_loss", "from", "index", "memory_budget", "pages", "password"]);

/**
 * Inserts the pages of `from=` into the file first in `args`, or `-` for a created one, opened or created under the
 * case's policy, and describes the result, saved twice and reopened without a password; a failed insert must leave
 * the target unchanged. `password=` opens the source, so the target too when that is itself, and the result.
 * @param {Api} api
 * @param {Environment} environment
 * @param {boolean} file
 * @param {string[]} args
 * @returns {Promise<string>}
 */
export async function insertPages(api, environment, file, args) {
  const [path, ...options] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const given = parse(options, KEYS, ["from"]);
  const made = path === "-" ? null : await sourceOf(api, environment, file, path);
  if (typeof made === "string") {
    return made;
  }
  const policy = await policyOf(api, given);
  const from = given.get("from") ?? "";
  const password = given.get("password");
  const opening = new Map(from === "itself" && password !== undefined ? [["password", password]] : []);
  const target =
    made === null
      ? await api.Document.create(policy)
      : await api.Document.open(made, policy, Object.fromEntries(opening));
  const other = from === "itself" ? target : await sourceOf(api, environment, file, from);
  if (typeof other === "string") {
    return other;
  }
  const opened = new Map(password === undefined ? [] : [["password", password]]);
  await add(api, target, from === "itself" ? target : await open(api, other, opened), given);
  const bytes = await twice(api, target, new Map(), opening);
  // An unencrypted result opens with any password, so without one it must fail (7.6.4.4).
  if (opening.size > 0) {
    const code = await reopen(api, bytes, new Map()).then(
      () => "none",
      (/** @type {unknown} */ error) => (error instanceof api.PdfError ? error.code : "none"),
    );
    if (code !== "InvalidPassword") {
      throw new Error("the result opens without its password");
    }
  }
  return described(api, await reopen(api, bytes, opening));
}

/**
 * Inserts the pages of `source` into `target` as `pages=`, `index=` and `allow_loss` of `given` say; a failed insert
 * must leave the target unchanged.
 * @type {(api: Api, target: Document, source: Document, given: Map<string, string>) => Promise<void>}
 */
export async function add(api, target, source, given) {
  const [changed, count] = [await target.hasChanges(), await target.pageCount()];
  const [index, pages] = [given.get("index"), given.get("pages")];
  const chosen = {
    ...(given.has("allow_loss") ? { allowLoss: true } : {}),
    ...(index === undefined ? {} : { index: integer(index, U32) }),
    ...(pages === undefined ? {} : { pages: listOf((item) => integer(item, U32), ",", true)(pages) }),
  };
  try {
    await target.insertPages(source, chosen);
  } catch (error) {
    if (
      error instanceof api.PdfError &&
      ((await target.hasChanges()) !== changed || (await target.pageCount()) !== count)
    ) {
      throw new Error(`failing with ${error.code}, the insert changed the target`);
    }
    throw error;
  }
}

/**
 * Each page: its crop box `WxH`, rotation, `tag` and, if it has links, the index of the page each leads to, `-` for
 * none, comma-separated; `;`-separated.
 * @type {(api: Api, document: Document) => Promise<string>}
 */
async function described(api, document) {
  const pages = [];
  /** @type {Map<string, number>} */
  const indices = new Map();
  for (let index = 0; index < (await document.pageCount()); index += 1) {
    const page = await document.page({ index });
    const id = await page.id();
    indices.set(`${id.number} ${id.generation}`, index);
    pages.push({ id, page });
  }
  const lines = [];
  for (const { id, page } of pages) {
    const crop = await page.boundary({ kind: "Crop" });
    const object = await objectAt(document, id);
    const line = `${decimal(crop.width)}x${decimal(crop.height)} ${await page.rotation()} ${await tag(api, document, object)}`;
    const links = await led(document, object, indices);
    lines.push(links.length === 0 ? line : `${line} ${links.join(",")}`);
  }
  return lines.join(";");
}

/** `data`, white-space runs as `_`, bytes outside `!` to `~` as `?`; `-` when empty. @type {(data: Uint8Array) => string} */
function collapsed(data) {
  /** @type {string[]} */
  const words = [];
  let word = "";
  for (const byte of data) {
    if (white(byte)) {
      if (word !== "") {
        words.push(word);
      }
      word = "";
    } else {
      word += byte >= 0x21 && byte <= 0x7e ? String.fromCharCode(byte) : "?";
    }
  }
  if (word !== "") {
    words.push(word);
  }
  return words.join("_") || "-";
}

/** A page's `Contents`, decoded, each stream followed by a newline. @type {(api: Api, document: Document, value: Obj | undefined) => Promise<Uint8Array>} */
async function contents(api, document, value) {
  if (value === undefined) {
    return new Uint8Array();
  }
  const held = "ref" in value ? await objectAt(document, value.ref) : value;
  const items = "array" in held ? held.array : [value];
  /** @type {number[]} */
  const bytes = [];
  for (const item of items) {
    if (!("ref" in item)) {
      throw new Error("Contents holds no stream");
    }
    // Byte by byte: spread, a long stream overflows a worker's stack.
    for (const byte of await streamBytes(api, document, item.ref, true)) {
      bytes.push(byte);
    }
    bytes.push(10);
  }
  return Uint8Array.from(bytes);
}

/** `key` of `page` or its nearest ancestor holding it (7.7.3.4). @type {(document: Document, page: Obj, key: string) => Promise<Obj | undefined>} */
async function inherited(document, page, key) {
  let node = page;
  for (let level = 0; level < DEPTH; level += 1) {
    const value = entry(node, key);
    if (value !== undefined) {
      return resolve(document, value);
    }
    const parent = entry(node, "Parent");
    if (parent === undefined) {
      return undefined;
    }
    node = await resolve(document, parent);
  }
  throw new Error(`${key} past ${DEPTH} ancestors`);
}

/**
 * The collapsed content of `page`, then for each `Do` `>` and the collapsed content of the form it names in the
 * resources `page` has or inherits (7.7.3.4, 8.10).
 * @type {(api: Api, document: Document, page: Obj) => Promise<string>}
 */
async function tag(api, document, page) {
  const content = await contents(api, document, entry(page, "Contents"));
  let found = collapsed(content);
  /** @type {string | undefined} */
  let operand;
  for (const word of tokens(Array.from(content, (byte) => String.fromCharCode(byte)).join(""))) {
    if (word === "Do") {
      if (operand === undefined || !operand.startsWith("/")) {
        throw new Error("Do takes a name");
      }
      const name = operand.slice(1);
      const resources = await inherited(document, page, "Resources");
      const forms = resources === undefined ? undefined : entry(resources, "XObject");
      const form = forms === undefined ? undefined : entry(await resolve(document, forms), name);
      if (form === undefined || !("ref" in form)) {
        throw new Error(`no XObject /${name} in the resources`);
      }
      found += `>${collapsed(await streamBytes(api, document, form.ref, true))}`;
    }
    operand = word;
  }
  return found;
}

/**
 * For each link of `page`, the index in `indices` of the page its `Dest` or `GoTo` action leads to, or `-`
 * (12.5.6.5, 12.6.4.2).
 * @type {(document: Document, page: Obj, indices: Map<string, number>) => Promise<string[]>}
 */
async function led(document, page, indices) {
  const annotations = entry(page, "Annots");
  if (annotations === undefined) {
    return [];
  }
  const items = await resolve(document, annotations);
  if (!("array" in items)) {
    throw new Error("Annots is no array");
  }
  const found = [];
  for (const item of items.array) {
    const annotation = await resolve(document, item);
    const subtype = entry(annotation, "Subtype");
    if (subtype === undefined || !("name" in subtype) || subtype.name !== "Link") {
      continue;
    }
    let goal = entry(annotation, "Dest");
    const action = entry(annotation, "A");
    if (goal === undefined && action !== undefined) {
      const resolved = await resolve(document, action);
      const kind = entry(resolved, "S");
      if (kind !== undefined && "name" in kind && kind.name === "GoTo") {
        goal = entry(resolved, "D");
      }
    }
    const target = goal === undefined ? undefined : await destination(document, goal);
    if (target === undefined) {
      found.push("-");
    } else {
      const at = indices.get(`${target.number} ${target.generation}`);
      if (at === undefined) {
        throw new Error("a link leads to no page");
      }
      found.push(String(at));
    }
  }
  return found;
}

/**
 * The page `value` leads to, through a name of the catalog's `Dests`, a string of its `Dests` name tree and a
 * dictionary's `D`; undefined for null (12.3.2).
 * @type {(document: Document, value: Obj) => Promise<ObjectId | undefined>}
 */
async function destination(document, value) {
  let found = value;
  for (let level = 0; level < DEPTH; level += 1) {
    if ("array" in found) {
      const first = found.array[0];
      if (first === undefined || !("ref" in first)) {
        throw new Error("a destination's page is no reference");
      }
      return first.ref;
    }
    if ("ref" in found) {
      found = await objectAt(document, found.ref);
    } else if ("dict" in found) {
      found = await resolve(document, entry(found, "D"));
    } else if ("other" in found && found.other === "null") {
      return undefined;
    } else {
      found = await resolve(document, await named(document, found));
    }
  }
  throw new Error("a destination too deep");
}

/** The destination the name or string `key` names (12.3.2.4). @type {(document: Document, key: Obj) => Promise<Obj | undefined>} */
async function named(document, key) {
  const root = await objectAt(document, await document.catalog());
  if ("name" in key) {
    return entry(await resolve(document, entry(root, "Dests")), key.name);
  }
  const names = await resolve(document, entry(root, "Names"));
  return leaf(document, await resolve(document, entry(names, "Dests")), stringBytes(text(key)), DEPTH);
}

/** The value `key` names in the name tree `node`, if any (7.9.6). @type {(document: Document, node: Obj, key: Uint8Array, depth: number) => Promise<Obj | undefined>} */
async function leaf(document, node, key, depth) {
  if (depth === 0) {
    throw new Error("a name tree too deep");
  }
  const names = entry(node, "Names");
  const pairs = names === undefined ? undefined : await resolve(document, names);
  if (pairs !== undefined && "array" in pairs) {
    for (let at = 0; at + 1 < pairs.array.length; at += 2) {
      const name = stringBytes(text(await resolve(document, pairs.array[at])));
      if (name.length === key.length && name.every((byte, offset) => byte === key[offset])) {
        return pairs.array[at + 1];
      }
    }
  }
  const kids = entry(node, "Kids");
  const held = kids === undefined ? undefined : await resolve(document, kids);
  for (const kid of held !== undefined && "array" in held ? held.array : []) {
    const found = await leaf(document, await resolve(document, kid), key, depth - 1);
    if (found !== undefined) {
      return found;
    }
  }
  return undefined;
}
