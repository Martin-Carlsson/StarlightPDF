const RANGE = /^(?<first>\d+)(?:\s*[-\u2013]\s*(?<last>\d+))?$/u;

export type Ranges =
  | { readonly error: string; readonly parts: null }
  /** The page indexes, from 0, of each range. */
  | { readonly error: null; readonly parts: readonly (readonly number[])[] };

/** The ranges in `text`, like `1-3, 7-9`, of a file of `pages` pages; `9-7` counts down. An error says `of` after them. */
export function parseRanges(text: string, pages: number, of = ""): Ranges {
  const parts: number[][] = [];
  for (const part of text.split(",").map((found) => found.trim())) {
    const { first, last = first } = RANGE.exec(part)?.groups ?? {};
    if (first === undefined) {
      return { error: part === "" ? "Enter pages like 1-3, 7-9" : `"${part}" is not a page or a range`, parts: null };
    }
    const from = Number(first);
    const to = Number(last);
    if (Math.min(from, to) < 1 || Math.max(from, to) > pages) {
      return { error: `"${part}" is outside pages 1 to ${pages}${of}`, parts: null };
    }
    const step = Math.sign(to - from);
    parts.push(Array.from({ length: Math.abs(to - from) + 1 }, (_, index) => from + index * step - 1));
  }
  return { error: null, parts };
}
