// What can be added to a file on the desk so that its signatures stay valid.
import { type DeskFile, pristine, untouched } from "./file.ts";
import type { Keeps } from "./source.ts";

/** The sources, by id, whose signatures did not stay valid. */
let given: ReadonlySet<string> = $state.raw(new Set());

/** `none` if it is not signed too, or is not as it was saved: then a save writes it anew. */
export function keepsOf(file: DeskFile): Keeps {
  const source = pristine(file);
  return source?.signed && untouched(file) && !given.has(source.id) ? source.keeps : "none";
}

/** From now on, any save breaks the signatures of `file`. */
export function giveUp(file: DeskFile): void {
  const source = pristine(file);
  if (source) {
    given = new Set([...given, source.id]);
  }
}
