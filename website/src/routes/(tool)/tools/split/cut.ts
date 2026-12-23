import type { PdfInput } from "../../inputs.svelte.ts";
import type { Job } from "../../job.svelte.ts";
import { insertPages, loadLibrary, openInput, saveDocument } from "../../library.ts";
import { parseRanges, type Ranges } from "../../ranges.ts";

export interface Cut {
  /** Pages per part, for `every`; null while the field is empty, and maybe not whole while typed. */
  readonly every: number | null;
  readonly mode: "every" | "ranges";
  readonly ranges: string;
}

/** The parts that `cut` makes of `pages` pages. */
export function partsOf({ every, mode, ranges }: Cut, pages: number): Ranges {
  if (mode === "ranges") {
    return parseRanges(ranges, pages);
  }
  if (every === null || !Number.isInteger(every)) {
    return { error: "Enter a whole number of pages", parts: null };
  }
  const parts = Array.from({ length: Math.ceil(pages / every) }, (_part, part) =>
    Array.from({ length: Math.min(every, pages - part * every) }, (_page, page) => part * every + page),
  );
  return { error: null, parts };
}

/** Which of `parts` start at each page. */
export function startsOf(parts: readonly (readonly number[])[]): ReadonlyMap<number, string> {
  const starts = Map.groupBy(parts.keys(), (part) => parts[part]?.[0] ?? 0);
  return new Map(
    [...starts].map(([page, found]) => [
      page,
      `${found.length === 1 ? "File" : "Files"} ${found.map((part) => part + 1).join(", ")}`,
    ]),
  );
}

/** A PDF of each part of `input`. */
export async function split(job: Job, input: PdfInput, cut: Cut): Promise<Blob[]> {
  const { Document } = await loadLibrary();
  const pdf = await openInput(input);
  try {
    const { error, parts } = partsOf(cut, await pdf.pageCount());
    if (parts === null) {
      throw new Error(error);
    }
    const info = await pdf.infoDictionary();
    const made: Blob[] = [];
    for (const [done, pages] of parts.entries()) {
      job.step(done, parts.length);
      const part = await Document.create();
      try {
        await insertPages(job, part, pdf, { pages });
        await part.setInfoDictionary(info);
        made.push(await saveDocument(job, part));
      } finally {
        await part.close();
      }
    }
    return made;
  } finally {
    await pdf.close();
  }
}
