// Runs `text_*` cases: each span of a page as `TEXT [FONT] SIZE [COLOR] OPACITY X Y WIDTH HEIGHT`, `;`-separated, or
// `none`.
import { missing } from "./render.mjs";
import { OPEN, U32, integer, open, parse, rounded, sourceOf } from "../runner.mjs";

/**
 * @import { Environment } from "../runner.mjs"
 * @import { Api, Page, TextSpan } from "../api.mts"
 */

/**
 * `span` as `TEXT [FONT] SIZE [COLOR] OPACITY X Y WIDTH HEIGHT`: its code points as `U+XXXX` joined by `+`, font and
 * color in brackets, each number rounded to 4 fraction digits; a span with a layer fails.
 * @type {(span: TextSpan) => string}
 */
function shown(span) {
  if (span.layer !== null) {
    throw new Error("a span with a layer");
  }
  const text = Array.from(
    span.text,
    (character) => `U+${(character.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, "0")}`,
  ).join("+");
  const numbers = [span.x, span.y, span.width, span.height].map(rounded).join(" ");
  return `${text} [${span.font}] ${rounded(span.fontSize)} [${span.color}] ${rounded(span.opacity)} ${numbers}`;
}

/**
 * Each span of `page`, in reading order when `readingOrder`, `;`-separated, or `none`.
 * @type {(page: Page, readingOrder: boolean) => Promise<string>}
 */
export async function listed(page, readingOrder) {
  const found = [];
  for await (const span of page.text({ readingOrder })) {
    found.push(shown(span));
  }
  return found.join(";") || "none";
}

/**
 * The spans of page `index=` of the file first in `args`, with `reading_order` in reading order; without rendering a
 * case passes on `CapabilityMissing`, and fails on any error before the spans.
 * @param {Api} api
 * @param {Environment} environment
 * @param {boolean} file
 * @param {string[]} args
 * @param {string} expected
 * @returns {Promise<string>}
 */
export async function spans(api, environment, file, args, expected) {
  const [path, ...options] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const given = parse(options, new Set([...OPEN, "index", "reading_order"]), ["index"]);
  const readingOrder = given.has("reading_order");
  const needs = !(await api.capabilities()).includes("Rendering");
  /** @type {Page} */
  let page;
  try {
    const made = await sourceOf(api, environment, file, path);
    if (typeof made === "string") {
      if (needs) {
        throw new Error(`${made} before the spans`);
      }
      return made;
    }
    const document = await open(api, made, given);
    page = await document.page({ index: integer(given.get("index"), U32) });
  } catch (error) {
    if (needs && error instanceof api.PdfError) {
      throw new Error(`${error.code} before the spans`);
    }
    throw error;
  }
  return needs ? missing(api, listed(page, readingOrder), expected) : listed(page, readingOrder);
}
