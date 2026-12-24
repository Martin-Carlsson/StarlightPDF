import { Run } from "../run.svelte.ts";
import type { Place } from "../stamp/stamp.ts";

export const FORMATS = [
  { label: "1", value: "{n}" },
  { label: "1 / 9", value: "{n} / {total}" },
  { label: "Page 1 of 9", value: "Page {n} of {total}" },
] as const;

/** What the panel is set to, kept while the page is open. */
export const settings: {
  custom: string;
  /** One of `FORMATS`; null for `custom`. */
  format: string | null;
  /** In millimetres; null while its field is empty, as the numbers that follow. */
  margin: number | null;
  place: Place;
  size: number | null;
  /** Whether page 1 of each file gets none. */
  skip: boolean;
  start: number | null;
} = $state({
  custom: "– {n} –",
  format: "{n}",
  margin: 10,
  place: { across: "Center", down: "bottom" },
  size: 11,
  skip: false,
  start: 1,
});

export const run = new Run();
