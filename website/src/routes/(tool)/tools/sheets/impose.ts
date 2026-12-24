import { assemble, optimizationsOf, saveKept } from "../../desk/build.ts";
import { type DeskFile, fileOf } from "../../desk/file.ts";
import { readPdf } from "../../desk/source.ts";
import type { Job } from "../../job.svelte.ts";
import { baseName, failedWith } from "../../library.ts";
import { eachFile, type Failure } from "../in-file.ts";
import type { Layout } from "./grid.ts";
import { noteSheets } from "./made.ts";

/** The pages of a file that go on sheets. */
export interface Part {
  /** The file they are from. */
  readonly file: DeskFile;
  readonly layout: Layout;
  /** What the sheets leave out, of which the user knows. */
  readonly lost: readonly string[];
  /** The file, or one of the pages selected in it. */
  readonly pages: DeskFile;
}

/** The PDF of the sheets of `part`, as a file. */
async function sheetsOf(job: Job, { file, layout, lost, pages }: Part): Promise<DeskFile> {
  const { columns, margin, rows, sheet } = layout;
  // The sheets draw the content of the pages, which is written anew.
  const optimizations = [...new Set([...optimizationsOf(pages), "CompressStreams" as const])];
  const pdf = await assemble(pages);
  try {
    // Most of the work is in the save.
    const sheets = await pdf.impose(() => !job.signal.aborted, {
      // A password that was removed is in the PDF until it is saved.
      allowLoss: lost.length > 0 || pages.unlocked,
      columns,
      margin,
      rows,
      sheetHeight: sheet.height,
      sheetWidth: sheet.width,
    });
    try {
      const name = `${baseName(file.name)} (${columns * rows} per sheet).pdf`;
      const source = await readPdf(name, await saveKept(sheets, job, { optimizations }));
      const made = { ...source, optimizations };
      noteSheets(made);
      return fileOf(made);
    } finally {
      await sheets.close();
    }
  } catch (error) {
    if (await failedWith(error, "LossRefused")) {
      throw new Error("It has something that sheets cannot keep", { cause: error });
    }
    throw error;
  } finally {
    await pdf.close();
  }
}

/** The sheets of each of `parts`, by the file they are from. */
export async function impose(
  job: Job,
  parts: readonly Part[],
): Promise<{ readonly failed: readonly Failure[]; readonly made: ReadonlyMap<DeskFile, DeskFile> }> {
  const made = new Map<DeskFile, DeskFile>();
  const named = parts.map((part) => ({ name: part.file.name, part }));
  const failed = await eachFile(named, async ({ part }, index) => {
    job.step(index, parts.length);
    made.set(part.file, await sheetsOf(job, part));
  });
  return { failed, made };
}
