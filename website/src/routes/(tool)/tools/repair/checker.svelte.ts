import type { PdfSource } from "../../desk/source.ts";
import { Job } from "../../job.svelte.ts";
import { eachFile, type Failure, isCancelled } from "../in-file.ts";
import { Run } from "../run.svelte.ts";
import { checkAll } from "./report.ts";
import { keepReport } from "./reports.svelte.ts";

/** Reads PDFs in full, beside the desk: it does not keep other jobs waiting. */
class Checker {
  /** The check under way. */
  job: Job | null = $state.raw(null);
  /** Why each PDF that could not be read was not, by its id. */
  failed: ReadonlyMap<string, Failure> = $state.raw(new Map());
  /** The ids of those not read, as the user cancelled. */
  skipped: ReadonlySet<string> = $state.raw(new Set());
  #checking = Promise.resolve();

  /** Forgets what did not go through, to try it again. */
  reset(): void {
    this.failed = new Map();
    this.skipped = new Set();
  }

  /** Reads each of `sources`, called by the names of `namedBy`, and keeps their reports. */
  start(sources: readonly PdfSource[], namedBy: (source: PdfSource) => string): void {
    this.#checking = this.#check(sources, namedBy).catch(reportError);
  }

  /** Resolves once no PDF is being read. */
  async idle(): Promise<void> {
    await this.#checking;
  }

  async #check(sources: readonly PdfSource[], namedBy: (source: PdfSource) => string): Promise<void> {
    const job = new Job("Checking");
    const named = sources.map((source) => ({ name: namedBy(source), source }));
    this.job = job;
    try {
      await eachFile(named, async ({ name, source }, index) => {
        job.step(index, named.length);
        const [failure] = await eachFile([{ name }], async () => keepReport(source, await checkAll(job, source)));
        if (failure) {
          this.failed = new Map([...this.failed, [source.id, failure]]);
        }
      });
    } catch (error) {
      if (!(await isCancelled(error))) {
        throw error;
      }
      this.skipped = new Set([...this.skipped, ...sources.map(({ id }) => id)]);
    } finally {
      this.job = null;
    }
  }
}

export const checker = new Checker();
export const run = new Run();
