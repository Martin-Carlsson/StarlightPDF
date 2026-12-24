import { Run } from "../run.svelte.ts";
import { OPTIMIZATIONS, type Settings } from "./options.ts";

/** What the panel is set to, kept while the page is open. */
export const settings: Settings = $state({
  chosen: OPTIMIZATIONS.map(({ value }) => value),
  downsample: false,
  grayscale: false,
  preset: "balanced",
  quality: 75,
  recompress: true,
  resolution: 150,
});

export const run = new Run();
