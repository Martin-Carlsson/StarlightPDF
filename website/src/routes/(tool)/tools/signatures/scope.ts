import { desk } from "../../desk/desk.svelte.ts";
import { type DeskFile, pdfsOf } from "../../desk/file.ts";
import type { PdfSource } from "../../desk/source.ts";

/** The PDFs in `file` with signatures, also those that a change here broke. */
export function signedIn(file: DeskFile): PdfSource[] {
  return pdfsOf(file).filter(({ broken, signed }) => broken || signed);
}

/** Why there are no signatures to show, as text; null if there are. */
export function whyNot(): string | null {
  if (desk.targets.some((file) => signedIn(file).length > 0)) {
    return null;
  }
  return desk.selected.length > 0 ? "The files selected have no signature" : "No file has a signature";
}
