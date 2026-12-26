// Runs `replace_text` cases: how many matches a replacement gives and what the document reads after it, saved both ways
// and reopened strict.
import { alike, prepared, saved, unescaped } from "./draw.mjs";
import { FLAGS, INCREMENTAL, begun, readSaved, requested, sure } from "./edit.mjs";
import { missing } from "./render.mjs";
import { U32, bounded, integer, listOf } from "../runner.mjs";

/**
 * @import { Grammar } from "./draw.mjs"
 * @import { Environment } from "../runner.mjs"
 * @import { Api, ReplaceTextOptions } from "../api.mts"
 */

/** The options of a replacement, its fonts and progress. @type {Grammar} */
const REPLACE = new Map(
  /** @type {[string, (text: string) => unknown][]} */ ([
    ["add", listOf(String, ",", false)],
    ["cancel", (text) => integer(text)],
    ["fallback", listOf(String, ",", false)],
    ["pages", listOf((text) => integer(text, U32), ",", true)],
    ["query", unescaped],
    ["replacement", unescaped],
  ]),
);
/** What each key without a value means. @type {Map<string, unknown>} */
const BARE = new Map(
  /** @type {[string, unknown][]} */ ([
    ...FLAGS,
    ["cancel", 0],
    ["case_sensitive", true],
    ["regex", true],
    ["whole_words", true],
  ]),
);

/**
 * Replaces as the options after the PDF first in `args`, or `-` for a new document, say, saves both ways, reopens strict
 * and reads: the count, then what `read=` gives. Only the failure of the replacement is a `PdfError`; one that fails or
 * finds no match must change nothing. Without rendering a case passes on `CapabilityMissing`, but one expecting
 * `InvalidArgument`, unless for a control character in `replacement=`, or with an empty `pages=`, which no page is read
 * for, gives its expected value.
 * @type {(api: Api, environment: Environment, args: string[], expected: string) => Promise<string>}
 */
export async function replaceText(api, environment, args, expected) {
  const [path, ...rest] = args;
  if (path === undefined) {
    throw new Error("takes a path");
  }
  const asking = requested(path, rest, "replace", REPLACE, BARE);
  const [replacement = new Map(), ...others] = asking.edits;
  if (others.length > 0 || !replacement.has("query") || asking.asked.get("read") === "pixels") {
    throw new Error("bad arguments");
  }
  const capable = (await api.capabilities()).includes("Rendering");
  const { document, given } = await sure(api, "before the replacement", async () => {
    const made = await begun(api, environment, path, asking);
    const { fonts, options } = await prepared(api, environment, made, await made.page({ index: 0 }), replacement);
    await (capable || !replacement.has("add") ? fonts() : missing(api, fonts(), ""));
    return { document: made, given: options };
  });
  const { cancel, ...options } = /** @type {ReplaceTextOptions & { cancel?: number }} */ (given);
  const state = async () => ({
    changes: await document.hasChanges(),
    rewritten: await saved(api, document, new Map()),
    updated: await saved(api, document, INCREMENTAL),
  });
  const before = await state();
  const replacing = async () => {
    /** @type {{ count: number, failure?: unknown }} */
    const { count, failure } = await document.replaceText(cancel === undefined ? null : bounded(cancel), options).then(
      (found) => ({ count: found }),
      (/** @type {unknown} */ error) => ({ count: 0, failure: error }),
    );
    if (count === 0) {
      const after = await state();
      if (
        after.changes !== before.changes ||
        !alike(after.rewritten, before.rewritten) ||
        !alike(after.updated, before.updated)
      ) {
        throw new Error("it failed or found no match, but the document changed", { cause: failure });
      }
    }
    if (failure !== undefined) {
      throw failure;
    }
    return count;
  };
  const refused = expected === "InvalidArgument" && !/[^\P{Cc}\n]/v.test(options.replacement ?? "");
  if (!capable && !refused && options.pages?.length !== 0) {
    return missing(api, replacing(), expected);
  }
  const count = await replacing();
  const wanted = expected.slice(expected.indexOf(" ") + 1);
  const read = await readSaved(api, document, asking, undefined, wanted);
  return asking.asked.has("read") ? `${count} ${read}` : String(count);
}
