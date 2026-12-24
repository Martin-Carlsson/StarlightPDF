import { desk } from "../desk/desk.svelte.ts";
import type { DeskFile } from "../desk/file.ts";
import type { Job } from "../job.svelte.ts";
import { plainly } from "../library.ts";
import { namesOf } from "../parts/text.ts";
import { type Failure, isCancelled } from "./in-file.ts";

/** What came of a run. */
export interface Told {
  /** What was made, a line each. */
  readonly done?: readonly string[];
  readonly failed?: readonly Failure[];
  /** What was left as it was, and why. */
  readonly left?: string;
}

interface Last {
  readonly files: readonly DeskFile[];
  /** The files it was about, by their ids. */
  readonly targets: string;
  readonly told: Told;
}

function idsOf(files: readonly DeskFile[]): string {
  return files.map(({ id }) => id).join();
}

/** Says which files a task did not work on, and why; `note` is for the display. */
export function refuseFailed(label: string, failed: readonly Failure[], note?: string): void {
  const [first] = failed;
  if (first) {
    const why =
      failed.length === 1
        ? first.why
        : failed
            .map((one) => `${one.name}: ${one.why}`)
            .slice(0, 3)
            .join(" ");
    desk.refuse(`${label} failed for ${namesOf(failed)}`, why, note);
  }
}

/** What a panel did last. It outlives the panel, which may be closed meanwhile. */
export class Run {
  #last: Last | null = $state.raw(null);
  /** What came of it, while the files are as it left them and the same are to be worked on; else null. */
  readonly told: Told | null = $derived(
    this.#last?.files === desk.files && this.#last.targets === idsOf(desk.targets) ? this.#last.told : null,
  );

  /**
   * As the job of the desk (`desk.run`), makes what `make` gives, then puts it on the page or saves it with `apply`:
   * never once cancelled. Nothing may wait in `apply` but `desk.save`, as Cancel would do nothing then.
   */
  async start<T>(
    label: string,
    make: (job: Job) => Promise<T>,
    apply: (made: T, job: Job) => Promise<Told> | Told,
  ): Promise<void> {
    if (desk.job !== null) {
      return;
    }
    const targets = idsOf(desk.targets);
    let told: Told = {};
    await desk.run(label, async (job) => {
      try {
        const made = await make(job);
        job.goOn();
        told = await apply(made, job);
      } catch (error) {
        told = (await isCancelled(error))
          ? { left: "Cancelled. Nothing was changed or saved." }
          : { left: plainly(error) };
        throw error;
      }
      const { failed = [] } = told;
      if (failed.length > 0) {
        refuseFailed(label, failed, job.came ? `${desk.note}, ${failed.length} failed` : `${label} failed`);
      }
    });
    this.#last = { files: desk.files, targets, told };
  }
}
