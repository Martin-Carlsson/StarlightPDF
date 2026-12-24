import type { PdfSource } from "../../desk/source.ts";

/** The PDFs that are sheets made here. */
const sheets = new WeakSet<PdfSource>();

export function noteSheets(source: PdfSource): void {
  sheets.add(source);
}

export function isSheets(source: PdfSource | null): boolean {
  return source !== null && sheets.has(source);
}
