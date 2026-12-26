import type { IconName } from "../parts/icons.ts";
import type { Mode } from "./session.svelte.ts";

interface Tool {
  readonly hint: string;
  readonly icon: IconName;
  readonly label: string;
  readonly legend: string;
  readonly mode: Mode;
}

export const TOOLS: readonly Tool[] = [
  { hint: "Move around the page", icon: "hand", label: "Hand", legend: "Hand", mode: "hand" },
  { hint: "Type on the page", icon: "text", label: "Text", legend: "Text", mode: "text" },
  { hint: "Change text the page has", icon: "edit-text", label: "Edit text", legend: "Edit text", mode: "retype" },
  { hint: "Draw a box, an ellipse, a line or by hand", icon: "draw", label: "Draw", legend: "Draw", mode: "draw" },
  {
    hint: "Highlight, underline or strike out text",
    icon: "highlight",
    label: "Highlight",
    legend: "Highlight",
    mode: "highlight",
  },
  { hint: "Put a note on the page", icon: "annotations", label: "Note", legend: "Note", mode: "note" },
  { hint: "Link to an address or a page", icon: "link", label: "Link", legend: "Link", mode: "link" },
  { hint: "Fill in the form of the file", icon: "fields", label: "Fill form", legend: "Form", mode: "forms" },
  { hint: "Draw boxes over what to remove", icon: "redact", label: "Redact", legend: "Redact", mode: "redact" },
  { hint: "Choose what of the page shows", icon: "crop", label: "Crop", legend: "Crop", mode: "crop" },
];

/** Tools of the editor that the library cannot do yet. */
export const LATER: readonly Omit<Tool, "hint" | "mode">[] = [
  { icon: "forms", label: "Sign digitally", legend: "Sign" },
];
