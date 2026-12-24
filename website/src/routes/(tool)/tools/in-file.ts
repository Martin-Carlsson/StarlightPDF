import { Cancelled } from "../job.svelte.ts";
import { failedWith, messageOf, plainly } from "../library.ts";

/** A file that something did not work on, and why, as text. */
export interface Failure {
  readonly name: string;
  readonly why: string;
}

export async function isCancelled(error: unknown): Promise<boolean> {
  return error instanceof Cancelled || (await failedWith(error, "Cancelled"));
}

/** What `task` on the file `name` gives; its error names the file. */
export async function inFile<T>(name: string, task: () => Promise<T>): Promise<T> {
  try {
    return await task();
  } catch (error) {
    if (await isCancelled(error)) {
      throw error;
    }
    throw new Error(`${name}: ${messageOf(error)}`, { cause: error });
  }
}

/** Does `task` with each of `files` in turn, also after one fails; gives those. `smaller` says how one too large may fit. */
export async function eachFile<T extends { readonly name: string }>(
  files: readonly T[],
  task: (file: T, index: number) => Promise<void>,
  smaller = "",
): Promise<Failure[]> {
  const failed: Failure[] = [];
  for (const [index, file] of files.entries()) {
    try {
      await task(file, index);
    } catch (error) {
      if (await isCancelled(error)) {
        throw error;
      }
      const tip = (await failedWith(error, "LimitExceeded")) ? smaller : "";
      failed.push({ name: file.name, why: `${plainly(error)}${tip && ` ${tip}`}` });
    }
  }
  return failed;
}
