import type { PdfInput } from "../../inputs.svelte.ts";
import type { Job } from "../../job.svelte.ts";
import { failedWith, loadLibrary, openInput, saveDocument } from "../../library.ts";

/** Whether `password` opens `input`, which then keeps it. */
export async function tryPassword(input: PdfInput, password: string): Promise<boolean> {
  const { Document } = await loadLibrary();
  try {
    const pdf = await Document.open(input.source, null, { password, strict: false });
    await pdf.close();
  } catch (error) {
    if (await failedWith(error, "InvalidPassword")) {
      return false;
    }
    throw error;
  }
  input.password = password;
  return true;
}

/** `input` without encryption. */
export async function decrypt(job: Job, input: PdfInput): Promise<Blob> {
  const pdf = await openInput(input);
  try {
    return await saveDocument(job, pdf, { cipher: "Unencrypted" });
  } finally {
    await pdf.close();
  }
}
