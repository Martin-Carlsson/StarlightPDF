import type { Document } from "starlightpdf";
import { assemble, optimizationsOf, remade, saveKept } from "../desk/build.ts";
import type { DeskFile } from "../desk/file.ts";
import type { Job } from "../job.svelte.ts";

/** `file` once `edit` has changed its PDF. */
export async function edited(job: Job, file: DeskFile, edit: (pdf: Document) => Promise<void>): Promise<DeskFile> {
  const pdf = await assemble(file);
  try {
    await edit(pdf);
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
