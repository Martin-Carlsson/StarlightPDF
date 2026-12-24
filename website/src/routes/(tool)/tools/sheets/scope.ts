import { desk } from "../../desk/desk.svelte.ts";
import type { DeskFile } from "../../desk/file.ts";
import { isSheets } from "./made.ts";

/** The files to make sheets of: with nothing selected not those that are sheets, unless all are. */
export function sheeted(): readonly DeskFile[] {
  const { chosen, targets } = desk;
  const others = targets.filter(({ origin }) => !isSheets(origin));
  return chosen.length > 0 || others.length === 0 || others.length === targets.length ? targets : others;
}
