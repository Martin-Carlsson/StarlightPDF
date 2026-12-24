import type { IconName } from "../parts/icons.ts";

/** Tools of the editor that the library cannot do yet. */
export const LATER: readonly { readonly icon: IconName; readonly label: string; readonly legend: string }[] = [
  { icon: "text", label: "Text", legend: "Text" },
  { icon: "draw", label: "Draw", legend: "Draw" },
  { icon: "highlight", label: "Highlight and notes", legend: "Highlight" },
  { icon: "forms", label: "Sign and fill forms", legend: "Sign" },
  { icon: "crop", label: "Crop", legend: "Crop" },
];
