// Which files the Details panel is about, kept while the page is open.
import { desk } from "../../desk/desk.svelte.ts";
import type { DeskFile } from "../../desk/file.ts";

export const scope: {
  /** Whether each field is that of every target. */
  all: boolean;
  /** The id of the file picked, for one. */
  picked: string | null;
} = $state({ all: false, picked: null });

/** Those of the targets that it is about. */
export function detailed(): readonly DeskFile[] {
  const { targets } = desk;
  const one = targets.find(({ id }) => id === scope.picked) ?? targets[0];
  return scope.all || !one ? targets : [one];
}
