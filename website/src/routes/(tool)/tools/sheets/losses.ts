// What sheets do not keep of the pages on them: they show each as a picture of its content.
import { type DeskFile, pdfsOf } from "../../desk/file.ts";
import { addedIn, outlineOf } from "../../desk/outline.ts";
import type { PdfSource } from "../../desk/source.ts";
import { listed } from "../../parts/text.ts";
import { reader } from "../inside.svelte.ts";

/** What protects a file. */
const PROTECTION: ReadonlySet<string> = new Set(["password", "restrictions"]);

/** The files that lose the same, and what: its protection, or the rest. */
export interface Loss {
  readonly files: readonly DeskFile[];
  readonly names: string;
}

/** Which of `parts` lose what: their protection if `protection`, else the rest. */
export function lossesIn(
  parts: readonly { readonly file: DeskFile; readonly lost: readonly string[] }[],
  protection: boolean,
): Loss[] {
  const named = parts.map(({ file, lost }) => ({
    file,
    names: listed(lost.filter((name) => PROTECTION.has(name) === protection)),
  }));
  const groups = Map.groupBy(
    named.filter(({ names }) => names !== ""),
    ({ names }) => names,
  );
  return [...groups].map(([names, found]) => ({ files: found.map(({ file }) => file), names }));
}

/** Whether the library makes no sheets of all of `source` without a loss that has no name. */
function losesOther(source: PdfSource): boolean {
  const found = reader.of(source);
  const named = source.encrypted || source.loses.length + source.outline.length > 0;
  return found?.refused === true && !named && found.pages.every(({ size }) => size === 0);
}

/** What sheets of `file` leave out, by name; `unread` are the PDFs still to read for that, `why` one of them cannot be. */
export function leftOutOf(file: DeskFile): {
  readonly lost: readonly string[];
  readonly unread: readonly PdfSource[];
  readonly why: string | null;
} {
  const sources = pdfsOf(file);
  const lost = new Set<string>();
  for (const { index, source } of file.pages) {
    for (const name of (source.kind === "pdf" && reader.of(source)?.pages[index]) || []) {
      lost.add(name);
    }
  }
  for (const name of sources.flatMap(({ loses }) => loses)) {
    lost.add(name);
  }
  if (outlineOf(file).length + addedIn(file).length > 0) {
    lost.add("bookmarks");
  }
  if (sources.some(({ signed }) => signed)) {
    lost.add("signatures");
  }
  const { origin, unlocked } = file;
  if (origin?.encrypted && !unlocked) {
    lost.add(origin.asks ? "password" : "restrictions");
  }
  if (sources.some((source) => reader.of(source)?.labelled)) {
    lost.add("page labels");
  }
  if (sources.some(losesOther)) {
    lost.add("document settings");
  }
  return {
    lost: [...lost],
    unread: sources.filter((source) => !(reader.of(source) || reader.failed.has(source))),
    why: sources.map((source) => reader.failed.get(source)).find((found) => found !== undefined) ?? null,
  };
}
