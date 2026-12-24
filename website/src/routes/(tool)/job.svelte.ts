/** Ends a job without an error, as the user asked. */
export class Cancelled extends Error {}

/** One run of a tool: its progress and its cancellation. */
export class Job {
  /** What it works on, as text, if that is not what the keys act on. */
  readonly about: string | undefined;
  /** What it does, like `Splitting`. */
  readonly label: string;
  /** The part under way, from 1, of how many. */
  part: { readonly done: number; readonly total: number } | null = $state.raw(null);
  /** 0 to 1, or null while unknown. */
  progress: number | null = $state(null);
  readonly #abort = new AbortController();
  #came = false;
  #done = 0;
  #total = 1;

  constructor(label: string, about?: string) {
    this.about = about;
    this.label = label;
  }

  /** Aborts once the user cancels. */
  get signal(): AbortSignal {
    return this.#abort.signal;
  }

  /** Whether something came of it. */
  get came(): boolean {
    return this.#came;
  }

  /** Tells that something came of it: something saved or changed. */
  made(): void {
    this.#came = true;
  }

  cancel(): void {
    this.#abort.abort();
  }

  /** Throws once cancelled. */
  goOn(): void {
    if (this.signal.aborted) {
      throw new Cancelled();
    }
  }

  /** Starts part `done`, from 0, of `total`; throws once cancelled. */
  step(done: number, total: number): void {
    this.goOn();
    this.#done = done;
    this.#total = total;
    this.part = { done: Math.min(done + 1, total), total };
    this.progress = done / total;
  }

  /** The library's `Progress`, within the current step. */
  readonly report = (done: number, total: number): boolean => {
    if (total > 0) {
      this.progress = (this.#done + done / total) / this.#total;
    }
    return !this.signal.aborted;
  };
}
