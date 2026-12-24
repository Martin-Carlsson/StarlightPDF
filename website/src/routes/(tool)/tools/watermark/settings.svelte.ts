import { Run } from "../run.svelte.ts";
import type { Place } from "../stamp/stamp.ts";

/** The standard fonts with letters (ISO 32000-2:2020, 9.6.2.2). */
export const FONTS = ["Helvetica", "Times", "Courier"].flatMap((family) => {
  const slanted = family === "Times" ? "Italic" : "Oblique";
  return [
    { label: family, value: family === "Times" ? "Times-Roman" : family },
    { label: `${family} bold`, value: `${family}-Bold` },
    { label: `${family} italic`, value: `${family}-${slanted}` },
    { label: `${family} bold italic`, value: `${family}-Bold${slanted}` },
  ];
});

/** What the panel is set to, kept while the page is open. */
export const settings: {
  /** As `#rrggbb`. */
  color: string;
  font: string;
  /** In percent. */
  opacity: number;
  place: Place;
  /** In points; null while its field is empty. */
  size: number | null;
  text: string;
} = $state({
  color: "#808080",
  font: "Helvetica-Bold",
  opacity: 30,
  place: { across: "Center", down: "middle" },
  size: 72,
  text: "",
});

export const run = new Run();
