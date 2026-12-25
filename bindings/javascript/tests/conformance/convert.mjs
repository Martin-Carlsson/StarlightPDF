// Runs `convert_to_*` cases: the output as escaped text, `none` for no byte, or the error's name.
import { unescaped } from "./draw.mjs";
import { missing } from "./render.mjs";
import { OPEN, U32, bounded, integer, listOf, oneOf, open, parse, sourceOf } from "../runner.mjs";

/**
 * @import { Environment } from "../runner.mjs"
 * @import { Api, OutputFormat } from "../api.mts"
 */

/** Each `format=` value. */
const OUTPUT_FORMATS = ["Docx", "Html", "Json", "Markdown", "Text", "Xlsx", "Xml"];
/** Codes that hold in every build, as they come before the capability. */
const EVERY_BUILD = ["InvalidArgument", "NotImplemented"];

/** `text` as cases write it: `none` when empty; else `\\`, `\n`, and `\uXXXX` outside U+0020 to U+007E. @type {(text: string) => string} */
function escaped(text) {
  const named = new Map([
    ["\\", "\\\\"],
    ["\n", "\\n"],
  ]);
  const shown = Array.from(text, (character) => {
    const point = character.codePointAt(0) ?? 0;
    const plain = point >= 0x20 && point <= 0x7e;
    return named.get(character) ?? (plain ? character : `\\u${point.toString(16).toUpperCase().padStart(4, "0")}`);
  });
  return shown.join("") || "none";
}

/**
 * The output of the file first in `args` in `format=`, of `pages=` when given, `cancel=N` progress calls let through;
 * without conversion a case expecting other than `EVERY_BUILD` passes on `CapabilityMissing`.
 * @param {Api} api
 * @param {Environment} environment
 * @param {boolean} file
 * @param {string[]} args
 * @param {string} expected
 * @returns {Promise<string>}
 */
export async function convertTo(api, environment, file, args, expected) {
  const [path, ...options] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  if (options.includes("cancel")) {
    throw new Error("bad argument 'cancel'");
  }
  const given = parse(
    options,
    new Set([...OPEN, "cancel", "format", "pages"]),
    ["format"],
    [["format", oneOf(OUTPUT_FORMATS)]],
  );
  const made = await sourceOf(api, environment, file, path);
  if (typeof made === "string") {
    return made;
  }
  const document = await open(api, made, given);
  const sink = await api.Sink.inMemory();
  const progress = given.has("cancel") ? bounded(integer(given.get("cancel"))) : null;
  const format = /** @type {OutputFormat} */ (given.get("format"));
  const pages = given.has("pages")
    ? listOf((item) => integer(item, U32), ",", true)(given.get("pages") ?? "")
    : undefined;
  const lacking = !(await api.capabilities()).includes("Conversion") && !EVERY_BUILD.includes(expected);
  const written = document
    .convertTo(sink, progress, pages === undefined ? { format } : { format, pages })
    .then(async () => sink.takeBytes());
  if (lacking) {
    return missing(api, written, expected);
  }
  const text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(await written);
  return text === unescaped(expected) || (text === "" && expected === "none") ? expected : escaped(text);
}
