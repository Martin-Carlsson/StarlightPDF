import { Run } from "../run.svelte.ts";
import type { Settings } from "./grid.ts";

/** What the panel is set to, kept while the page is open. */
export const settings: Settings = $state({
  columns: 3,
  margin: 5,
  orientation: "auto",
  paper: "a4",
  preset: 2,
  rows: 2,
});

export const run = new Run();
