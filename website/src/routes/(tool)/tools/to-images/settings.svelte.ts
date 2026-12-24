import { Run } from "../run.svelte.ts";
import type { Settings } from "./render.ts";

/** What the panel is set to, kept while the page is open. */
export const settings: {
  format: Settings["format"];
  /** Null until it is chosen: then only for images alone. */
  original: boolean | null;
  quality: number;
  /** Maybe one that `problemOf` refuses while typed. */
  resolution: number | null;
} = $state({ format: "Png", original: null, quality: 85, resolution: 150 });

export const run = new Run();
