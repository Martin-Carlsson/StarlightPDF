import type { DeskFile } from "../desk/file.ts";
import { lostOf } from "../desk/outline.ts";

const LIST = new Intl.ListFormat("en");
const NAMED = 3;

/** The names of `files`: the first three, then how many more. */
export function namesOf(files: readonly { readonly name: string }[]): string {
  const names = files.slice(0, NAMED).map(({ name }) => name);
  return LIST.format(files.length > NAMED ? [...names, `${files.length - NAMED} more`] : names);
}

/** `names`, each once. */
export function listed(names: readonly string[]): string {
  return LIST.format(new Set(names));
}

/** `note` on what was made without what `lost` names. */
export function without(note: string, lost: readonly string[]): string {
  return lost.length === 0 ? note : `${note}, without ${listed(lost)}`;
}

/** `note` on what remade `files`, with what they lost by it. */
export function noted(note: string, files: readonly DeskFile[]): string {
  return without(note, files.flatMap(lostOf));
}
