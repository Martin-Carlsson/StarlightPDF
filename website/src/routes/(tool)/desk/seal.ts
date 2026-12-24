// What was typed into files of a PDF that takes a password, as it is kept on the device: a bookmark in a copy of that
// PDF, so that its own encryption protects it. No password, nor anything made of one, is written anew.
import type { Optimization } from "starlightpdf";
import { saveDocument } from "../library.ts";
import { openSource, type PdfSource } from "./source.ts";

const SMALL: readonly Optimization[] = ["CompressStreams", "ObjectStreams"];

/** `text` in a copy of `source`, which must be open. */
export async function sealed(source: PdfSource, text: string): Promise<Blob> {
  const pdf = await openSource(source);
  try {
    await pdf.addBookmark(null, { title: text });
    return await saveDocument(pdf, null, { optimizations: SMALL });
  } finally {
    await pdf.close();
  }
}

/** The text that `sealed` put in the copy `blob` of `source`, whose password is known. */
export async function unsealed(source: PdfSource, blob: Blob): Promise<string> {
  const pdf = await openSource({ ...source, blob });
  try {
    const last = (await Array.fromAsync(pdf.bookmarks())).at(-1);
    return last ? (await last.info()).title : "";
  } finally {
    await pdf.close();
  }
}
