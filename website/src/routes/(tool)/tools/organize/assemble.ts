import type { PdfInput } from "../../inputs.svelte.ts";
import type { Job } from "../../job.svelte.ts";
import { insertPages, loadLibrary, openInput, saveDocument } from "../../library.ts";
import type { Sheet } from "./sheets.svelte.ts";

const QUARTER = 90;

interface Staged {
  readonly index: number;
  readonly input: PdfInput;
}

/** One PDF of `sheets`. */
export async function assemble(job: Job, sheets: readonly Sheet[]): Promise<Blob> {
  const { Document } = await loadLibrary();
  const pages = sheets.filter((sheet): sheet is Sheet & Staged => sheet.input !== null);
  const files = Map.groupBy(pages, ({ input }) => input);
  const staged: Staged[] = [];
  // One insertion per file copies what its pages share once and keeps their links to each other.
  const staging = await Document.create();
  const made = await Document.create();
  try {
    for (const [input, used] of files) {
      job.step(staged.length, pages.length * 2);
      const indexes = [...new Set(used.map(({ index }) => index))];
      const pdf = await openInput(input);
      try {
        await insertPages(job, staging, pdf, { pages: indexes });
      } finally {
        await pdf.close();
      }
      staged.push(...indexes.map((index) => ({ index, input })));
    }
    if (pages.length > 0) {
      const order = pages.map((page) =>
        staged.findIndex(({ index, input }) => index === page.index && input === page.input),
      );
      await insertPages(job, made, staging, { pages: order });
    }
    for (const [index, { height, input, turns, width }] of sheets.entries()) {
      const page = input === null ? await made.insertBlankPage({ height, index, width }) : await made.page({ index });
      if (turns > 0) {
        await page.rotateBy({ degrees: turns * QUARTER });
      }
    }
    job.step(1, 2);
    return await saveDocument(job, made);
  } finally {
    await staging.close();
    await made.close();
  }
}
