import { assemble, optimizationsOf, remade, saveKept } from "../../desk/build.ts";
import { type DeskFile, type PageRef, sizeOf } from "../../desk/file.ts";
import type { Job } from "../../job.svelte.ts";
import type { Size } from "../../library.ts";
import { type PaperName, paperSize } from "../../parts/papers.ts";
import { eachFile, type Failure } from "../in-file.ts";

/** Less than this is no change that shows: a tenth of a percent. */
const LEAST = 0.001;

/** By how much a page of `size` is scaled to fit inside `paper`, turned as it is. */
export function fitting({ height, width }: Size, paper: PaperName): number {
  const sheet = paperSize(paper, width > height);
  return Math.min(sheet.width / width, sheet.height / height);
}

/** Those of `pages` that change, with what `factorOf` gives for their size. */
export function scalesOf(pages: readonly PageRef[], factorOf: (size: Size) => number): Map<PageRef, number> {
  const scales = pages.map((page) => [page, factorOf(sizeOf(page))] as const);
  return new Map(scales.filter(([, scale]) => Math.abs(scale - 1) >= LEAST));
}

export function scaled({ height, width }: Size, scale: number): Size {
  return { height: height * scale, width: width * scale };
}

async function resized(job: Job, file: DeskFile, scales: ReadonlyMap<PageRef, number>): Promise<DeskFile> {
  const pdf = await assemble(file);
  try {
    for (const [index, page] of file.pages.entries()) {
      const scale = scales.get(page);
      if (scale !== undefined) {
        job.goOn();
        await (await pdf.page({ index })).scaleBy({ scale });
      }
    }
    const blob = await saveKept(pdf, job, {
      ...(file.unlocked && { cipher: "Unencrypted" as const }),
      optimizations: optimizationsOf(file),
    });
    // Its size in bytes is not what this is about.
    return await remade(file, blob, null);
  } finally {
    await pdf.close();
  }
}

/** What takes the place of each of `files`, with their pages scaled by `scales`. */
export async function resize(
  job: Job,
  files: readonly DeskFile[],
  scales: ReadonlyMap<PageRef, number>,
): Promise<{ readonly failed: readonly Failure[]; readonly made: ReadonlyMap<DeskFile, DeskFile> }> {
  const made = new Map<DeskFile, DeskFile>();
  const failed = await eachFile(files, async (file, index) => {
    job.step(index, files.length);
    made.set(file, await resized(job, file, scales));
  });
  return { failed, made };
}
