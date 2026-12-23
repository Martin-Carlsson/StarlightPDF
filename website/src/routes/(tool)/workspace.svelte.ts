import { announce } from "@ui-sdk/core";
import { toast } from "@ui-sdk/svelte/toast";
import { ImageInput, type Input, PdfInput } from "./inputs.svelte.ts";
import { Cancelled, Job } from "./job.svelte.ts";
import { baseName, failedWith, loadLibrary, messageOf, openInput } from "./library.ts";
import { previews } from "./previews.ts";
import { type Made, Result } from "./result.svelte.ts";

const IMAGE = /\.(?:jpe?g|png)$/iu;

/** `name`, numbered if `taken` has it. */
function unique(name: string, taken: ReadonlySet<string>): string {
  const base = baseName(name);
  let found = name;
  for (let number = 2; taken.has(found); number += 1) {
    found = `${base} (${number})${name.slice(base.length)}`;
  }
  return found;
}

function showError(title: string, error: unknown): void {
  toast.error(title, {
    cancel: { label: "Dismiss" },
    description: messageOf(error),
    duration: Number.POSITIVE_INFINITY,
  });
}

/** Tells screen readers that `name` was added to a tray that now holds `count` of `noun`. */
function announceAdded(name: string, count: number, noun: string): void {
  announce(`${name} added, ${count} ${noun}${count === 1 ? "" : "s"}`);
}

/** What the tools share: the opened files, the results and the one job that may run. */
class Workspace {
  inputs: readonly Input[] = $state.raw([]);
  job: Job | null = $state.raw(null);
  /** The files still to open, in order. */
  opening: readonly { readonly name: string }[] = $state.raw([]);
  results: readonly Result[] = $state.raw([]);
  readonly images = $derived(this.inputs.filter((input) => input.kind === "image"));
  readonly pdfs = $derived(this.inputs.filter((input) => input.kind === "pdf"));
  #chosen: PdfInput | undefined = $state.raw();
  #queue = Promise.resolve();

  /** The PDF that tools working on one PDF take; parts/InputPicker.svelte sets it. */
  get current(): PdfInput | undefined {
    return this.pdfs.find((input) => input === this.#chosen) ?? this.pdfs[0];
  }

  set current(input: PdfInput | undefined) {
    this.#chosen = input;
  }

  /** Opens `files` one at a time, so they keep their order. */
  add(files: Iterable<File>): void {
    for (const file of files) {
      const waiting = { name: file.name };
      this.opening = [...this.opening, waiting];
      this.#queue = this.#queue.then(async () => {
        await this.#open(file);
        this.opening = this.opening.filter((other) => other !== waiting);
      });
    }
  }

  async #open(file: File): Promise<void> {
    if (IMAGE.test(file.name)) {
      this.#addInput(new ImageInput(file));
      return;
    }
    announce(`Opening ${file.name}`);
    try {
      const { Source } = await loadLibrary();
      const input = new PdfInput(file, await Source.fromBytes(new Uint8Array(await file.arrayBuffer())));
      await this.#read(input);
      this.#addInput(input);
    } catch (error) {
      showError(`Cannot open ${file.name}`, error);
    }
  }

  #addInput(input: Input): void {
    this.inputs = [...this.inputs, input];
    announceAdded(input.name, this.inputs.length, "input");
  }

  /** Reads what the tray shows; a file whose password is not given stays locked. */
  async #read(input: PdfInput): Promise<void> {
    try {
      const pdf = await openInput(input);
      await pdf.close();
    } catch (error) {
      if (!(error instanceof Cancelled)) {
        throw error;
      }
      input.encrypted = true;
    }
  }

  /** Asks again for the password of a locked `input`. */
  async unlock(input: PdfInput): Promise<void> {
    try {
      await this.#read(input);
    } catch (error) {
      showError(`Cannot open ${input.name}`, error);
    }
  }

  remove(input: Input): void {
    this.inputs = this.inputs.filter((other) => other !== input);
    previews.forget(input);
  }

  /** Runs `task`, one at a time; shows its progress and its error. */
  async run(label: string, task: (job: Job) => Promise<void>): Promise<void> {
    if (this.job !== null) {
      return;
    }
    const job = new Job(label);
    this.job = job;
    try {
      await task(job);
    } catch (error) {
      if (!(error instanceof Cancelled || (await failedWith(error, "Cancelled")))) {
        showError(`${label} failed`, error);
      }
    } finally {
      this.job = null;
    }
  }

  /** Puts a file in the output tray, which with `before` shows how much smaller it is and opens it with `password`. */
  addResult(name: string, blob: Blob, made: Made = {}): void {
    const taken = new Set(this.results.map((other) => other.name));
    const result = new Result(unique(name, taken), blob, made);
    this.results = [...this.results, result];
    announceAdded(result.name, this.results.length, "result");
  }

  removeResult(result: Result): void {
    this.results = this.results.filter((other) => other !== result);
    previews.forget(result);
  }
}

// One for the page: the site is prerendered, so no server shares it between requests.
export const workspace = new Workspace();
