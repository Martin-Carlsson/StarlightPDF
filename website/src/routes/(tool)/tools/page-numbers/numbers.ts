import type { DeskFile, PageRef } from "../../desk/file.ts";

const NUMBER = "{n}";
const TOTAL = "{total}";
/** All digits of the standard fonts are as wide as this one. */
const DIGIT = /\d/gu;

export interface Counting {
  readonly format: string;
  /** Whether page 1 of each file, as a title page, gets none and is not counted. */
  readonly skip: boolean;
  readonly start: number;
}

export function hasNumber(format: string): boolean {
  return format.includes(NUMBER);
}

/** What stands on each of `pages`, counted from the start in each of `files`. */
export function textsOf(
  files: readonly DeskFile[],
  pages: ReadonlySet<PageRef>,
  { format, skip, start }: Counting,
): Map<PageRef, string> {
  return new Map(
    files.flatMap((file) => {
      const counted = file.pages.filter((page, index) => pages.has(page) && !(skip && index === 0));
      const total = String(start + counted.length - 1);
      return counted.map((page, index) => {
        const text = format.replaceAll(NUMBER, String(start + index)).replaceAll(TOTAL, total);
        return [page, text] as const;
      });
    }),
  );
}

/** One as wide as the widest of `texts`, which are of one format. */
export function widestOf(texts: Iterable<string>): string {
  let widest = "";
  for (const text of texts) {
    widest = text.length > widest.length ? text : widest;
  }
  return widest.replaceAll(DIGIT, "0");
}
