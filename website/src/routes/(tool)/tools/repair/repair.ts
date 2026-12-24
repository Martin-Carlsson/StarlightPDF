import { build, optimizationsOf, remade } from "../../desk/build.ts";
import { type DeskFile, pdfsOf } from "../../desk/file.ts";
import type { Job } from "../../job.svelte.ts";
import { eachFile, type Failure } from "../in-file.ts";
import { checkAll, countOf } from "./report.ts";
import { keepReport, type Report, reportOf, unrepairedIn } from "./reports.svelte.ts";

interface Repaired {
  readonly failed: readonly Failure[];
  /** The clean copy of each file that had problems. */
  readonly made: ReadonlyMap<DeskFile, DeskFile>;
  /** What is still wrong with the copy of each file that a save does not repair. */
  readonly stuck: ReadonlyMap<DeskFile, Report>;
}

/** Makes clean copies of those of `files` that have problems, reading first what was not, and each copy after. */
export async function repair(job: Job, files: readonly DeskFile[]): Promise<Repaired> {
  const made = new Map<DeskFile, DeskFile>();
  const stuck = new Map<DeskFile, Report>();
  const failed = await eachFile(files, async (file, index) => {
    job.step(index, files.length);
    if (unrepairedIn(file)) {
      return;
    }
    for (const source of pdfsOf(file)) {
      if (!reportOf(source).complete) {
        keepReport(source, await checkAll(job, source));
      }
    }
    if (pdfsOf(file).some((source) => countOf(reportOf(source)) > 0)) {
      // With options it is saved, also one that downloads as it was.
      const blob = await build(file, job, { optimizations: optimizationsOf(file) });
      const copy = await remade(file, blob);
      for (const source of pdfsOf(copy)) {
        const report = await checkAll(job, source);
        keepReport(source, report);
        if (countOf(report) > 0) {
          stuck.set(file, report);
          return;
        }
      }
      made.set(file, copy);
    }
  });
  return { failed, made, stuck };
}
