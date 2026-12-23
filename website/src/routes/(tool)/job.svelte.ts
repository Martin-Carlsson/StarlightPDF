import { confirm } from "@ui-sdk/svelte/alert-dialog";

/** Ends a job without an error, as the user asked. */
export class Cancelled extends Error {}

/** A question a job asks before it goes on. */
export interface Question {
  readonly confirmLabel: string;
  readonly description: string;
  readonly title: string;
}

/** One run of a tool: its progress, its cancellation and what the user agreed to. */
export class Job {
  readonly label: string;
  /** 0 to 1, or null while unknown. */
  progress: number | null = $state(null);
  readonly #abort = new AbortController();
  readonly #agreed: string[] = [];
  #done = 0;
  #total = 1;

  constructor(label: string) {
    this.label = label;
  }

  /** Aborts once the user cancels. */
  get signal(): AbortSignal {
    return this.#abort.signal;
  }

  cancel(): void {
    this.#abort.abort();
  }

  /** Starts part `done`, from 0, of `total`; throws once cancelled. */
  step(done: number, total: number): void {
    if (this.signal.aborted) {
      throw new Cancelled();
    }
    this.#done = done;
    this.#total = total;
    this.progress = done / total;
  }

  /** The library's `Progress`, within the current step. */
  readonly report = (done: number, total: number): boolean => {
    if (total > 0) {
      this.progress = (this.#done + done / total) / this.#total;
    }
    return !this.signal.aborted;
  };

  /** Goes on once the user agrees, which counts for the whole job; throws `Cancelled` otherwise. */
  async agree(question: Question): Promise<void> {
    if (this.agreed(question)) {
      return;
    }
    if (!(await confirm(question))) {
      throw new Cancelled();
    }
    this.#agreed.push(question.title);
  }

  agreed(question: Question): boolean {
    return this.#agreed.includes(question.title);
  }
}
