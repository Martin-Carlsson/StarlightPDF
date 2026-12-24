import type { PaperName } from "../../parts/papers.ts";
import { Run } from "../run.svelte.ts";

/** What the panel is set to, kept while the page is open. */
export const settings: {
  mode: "paper" | "percent";
  paper: PaperName;
  /** Null while its field is empty. */
  percent: number | null;
} = $state({ mode: "paper", paper: "a4", percent: 50 });

export const run = new Run();
