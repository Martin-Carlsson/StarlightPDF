import type { PdfInput } from "../../inputs.svelte.ts";
import type { Job } from "../../job.svelte.ts";
import { baseName, openInput, renderPage } from "../../library.ts";
import { parseRanges } from "../../ranges.ts";

const EXTENSIONS = { Jpeg: "jpg", Png: "png" };

export interface Settings {
  readonly format: keyof typeof EXTENSIONS;
  /** 1 to 100, for JPEG. */
  readonly quality: number;
  /** Every page if empty. */
  readonly ranges: string;
  /** Pixels per inch. */
  readonly resolution: number;
}

export type Chosen =
  | { readonly error: string; readonly pages: null }
  /** Page indexes, from 0, each once. */
  | { readonly error: null; readonly pages: readonly number[] };

/** The pages that `ranges` picks of a file of `count`. */
export function choose(ranges: string, count: number): Chosen {
  if (ranges.trim() === "") {
    return { error: null, pages: Array.from({ length: count }, (_, index) => index) };
  }
  const { error, parts } = parseRanges(ranges, count);
  return parts === null ? { error, pages: null } : { error: null, pages: [...new Set(parts.flat())] };
}

/** An image of each page chosen of `input`, with a name that ends in its page number. */
export async function toImages(
  job: Job,
  input: PdfInput,
  { format, quality, ranges, resolution }: Settings,
): Promise<{ blob: Blob; name: string }[]> {
  const pdf = await openInput(input);
  try {
    const { error, pages } = choose(ranges, await pdf.pageCount());
    if (pages === null) {
      throw new Error(error);
    }
    const made: { blob: Blob; name: string }[] = [];
    for (const [done, index] of pages.entries()) {
      job.step(done, pages.length);
      const blob = await renderPage(await pdf.page({ index }), { format, quality, resolution }, job);
      made.push({ blob, name: `${baseName(input.name)}-${index + 1}.${EXTENSIONS[format]}` });
    }
    return made;
  } finally {
    await pdf.close();
  }
}
