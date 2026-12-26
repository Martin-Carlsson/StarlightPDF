// Runs `search_*` cases: each hit as `PAGE TEXT X Y WIDTH HEIGHT`, `;`-separated, or `none`; a failing call's code
// after the hits read before it.
import { unescaped } from "./draw.mjs";
import { missing } from "./render.mjs";
import { OPEN, U32, failed, integer, listOf, open, parse, rounded, sourceOf } from "../runner.mjs";

/**
 * @import { Environment } from "../runner.mjs"
 * @import { Api, Document, Hit } from "../api.mts"
 */

/**
 * `hit` as `PAGE TEXT X Y WIDTH HEIGHT`: its code points as `U+XXXX` joined by `+`, each number rounded to 4 fraction
 * digits.
 * @type {(hit: Hit) => string}
 */
function shown(hit) {
  const text = Array.from(
    hit.text,
    (character) => `U+${(character.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, "0")}`,
  ).join("+");
  return `${hit.page} ${text} ${[hit.x, hit.y, hit.width, hit.height].map(rounded).join(" ")}`;
}

/** The hits of `query` in `document`, each as `shown` gives it, `;`-separated, or `none`. @type {(document: Document, query: string) => Promise<string>} */
export async function listed(document, query) {
  const found = [];
  for await (const hit of document.search({ query })) {
    found.push(shown(hit));
  }
  return found.join(";") || "none";
}

/**
 * The hits of `query=` in the file first in `args`, limited by `pages=`, with `case_sensitive`, `regex` and
 * `whole_words`. Without rendering a case passes on `CapabilityMissing`, but one expecting `InvalidArgument` or with an
 * empty `pages=`, which no page is read for, gives its expected value; it fails on any error before the search or a
 * hit.
 * @param {Api} api
 * @param {Environment} environment
 * @param {boolean} file
 * @param {string[]} args
 * @param {string} expected
 * @returns {Promise<string>}
 */
export async function search(api, environment, file, args, expected) {
  const [path, ...options] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const given = parse(
    options,
    new Set([...OPEN, "case_sensitive", "pages", "query", "regex", "whole_words"]),
    ["query"],
    [["query", unescaped]],
  );
  const pages = given.get("pages");
  const listed = pages === undefined ? {} : { pages: listOf((text) => integer(text, U32), ",", true)(pages) };
  const needs = !(await api.capabilities()).includes("Rendering");
  /** @type {Document} */
  let document;
  try {
    const made = await sourceOf(api, environment, file, path);
    if (typeof made === "string") {
      if (needs) {
        throw new Error(`${made} before the search`);
      }
      return made;
    }
    document = await open(api, made, given);
  } catch (error) {
    if (needs && error instanceof api.PdfError) {
      throw new Error(`${error.code} before the search`);
    }
    throw error;
  }
  /** @type {string[]} */
  const found = [];
  const searching = (async () => {
    const hits = document.search({
      caseSensitive: given.has("case_sensitive"),
      ...listed,
      query: unescaped(given.get("query") ?? ""),
      regex: given.has("regex"),
      wholeWords: given.has("whole_words"),
    });
    for await (const hit of hits) {
      found.push(shown(hit));
    }
  })();
  if (needs && expected !== "InvalidArgument" && pages !== "") {
    await searching.catch(() => undefined);
    if (found.length > 0) {
      throw new Error("a hit without rendering");
    }
    return missing(api, searching, expected);
  }
  try {
    await searching;
  } catch (error) {
    if (!(error instanceof api.PdfError)) {
      throw error;
    }
    found.push(failed(error, expected));
  }
  return found.join(";") || "none";
}
