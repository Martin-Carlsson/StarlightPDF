// Whether a signed file on the desk is only added to, after what was signed.
import { type DeskFile, pristine, untouched } from "./file.ts";

/** The sources, by id, whose signatures did not take it. */
let given: ReadonlySet<string> = $state.raw(new Set());

/** Whether notes, highlights and links can be added to `file`; not if it is not as it was saved: then a save writes it anew. */
export function isAddable(file: DeskFile): boolean {
  const source = pristine(file);
  return Boolean(source?.signed && source.addable && untouched(file) && !given.has(source.id));
}

/** From now on, any save breaks the signatures of `file`. */
export function giveUp(file: DeskFile): void {
  const source = pristine(file);
  if (source) {
    given = new Set([...given, source.id]);
  }
}
