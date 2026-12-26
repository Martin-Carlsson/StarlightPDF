// Runs `blocks_*` cases: each block of a page as `TEXT X Y WIDTH HEIGHT`, `;`-separated, or `none`.
import { missing } from "./render.mjs";
import {
  IMPOSE,
  IMPOSING,
  OPEN,
  U32,
  combine,
  imposed,
  integer,
  oneOf,
  open,
  parse,
  rounded,
  sourceOf,
} from "../runner.mjs";

/**
 * @import { Environment } from "../runner.mjs"
 * @import { Api, Block, BlockUnit, Page } from "../api.mts"
 */

/** Each `unit=` value. */
export const UNITS = ["Character", "Column", "Line", "Paragraph", "Word"];

/**
 * `block` as `TEXT X Y WIDTH HEIGHT`: its code points as `U+XXXX` joined by `+`, each number rounded to 4 fraction
 * digits, then ` heading=N` unless its heading is 0.
 * @type {(block: Block) => string}
 */
function shown(block) {
  const text = Array.from(
    block.text,
    (character) => `U+${(character.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, "0")}`,
  ).join("+");
  const numbers = [block.x, block.y, block.width, block.height].map(rounded).join(" ");
  return `${text} ${numbers}${block.heading === 0 ? "" : ` heading=${block.heading}`}`;
}

/**
 * Each block of `page` in `unit`, or the default unit when it is undefined, `;`-separated, or `none`.
 * @type {(page: Page, unit: BlockUnit | undefined) => Promise<string>}
 */
export async function listed(page, unit) {
  const found = [];
  for await (const block of page.blocks(unit === undefined ? {} : { unit })) {
    found.push(shown(block));
  }
  return found.join(";") || "none";
}

/**
 * The blocks of page `index=` of the file first in `args` in `unit=`, or without it in the default unit, with `imposed`
 * of it imposed; without rendering a case passes on `CapabilityMissing`, and fails on any error before the blocks.
 * @param {Api} api
 * @param {Environment} environment
 * @param {boolean} file
 * @param {string[]} args
 * @param {string} expected
 * @returns {Promise<string>}
 */
export async function blocks(api, environment, file, args, expected) {
  const [path, ...options] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const given = parse(
    options,
    new Set([...OPEN, "index", "unit", "imposed", ...IMPOSE]),
    ["index"],
    [["unit", oneOf(UNITS)], ...IMPOSING],
  );
  combine(given);
  const unit = /** @type {BlockUnit | undefined} */ (given.get("unit"));
  const needs = !(await api.capabilities()).includes("Rendering");
  /** @type {Page} */
  let page;
  try {
    const made = await sourceOf(api, environment, file, path);
    if (typeof made === "string") {
      if (needs) {
        throw new Error(`${made} before the blocks`);
      }
      return made;
    }
    const opened = await open(api, made, given);
    const document = given.has("imposed") ? await imposed(api, opened, given) : opened;
    page = await document.page({ index: integer(given.get("index"), U32) });
  } catch (error) {
    if (needs && error instanceof api.PdfError) {
      throw new Error(`${error.code} before the blocks`);
    }
    throw error;
  }
  return needs ? missing(api, listed(page, unit), expected) : listed(page, unit);
}
