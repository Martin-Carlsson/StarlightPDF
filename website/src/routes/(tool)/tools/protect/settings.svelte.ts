import type { Permission } from "starlightpdf";
import { Run } from "../run.svelte.ts";
import type { Strength } from "./protect.ts";

/** What others may do, each by its permission. */
export const ALLOWED: readonly { readonly label: string; readonly value: Permission }[] = [
  { label: "Print", value: "Print" },
  { label: "Copy text and images", value: "Copy" },
  { label: "Edit", value: "Edit" },
  { label: "Comment", value: "Annotate" },
  { label: "Fill in forms", value: "FillForms" },
  { label: "Rearrange pages", value: "Assemble" },
];

/** What the panel is set to, kept while the page is open; never a password. */
export const settings: { allowed: readonly string[]; cipher: Strength } = $state({
  allowed: ALLOWED.map(({ value }) => value),
  cipher: "Aes256",
});

export const run = new Run();
