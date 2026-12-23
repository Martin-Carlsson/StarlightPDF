import type { Deviation, Document } from "starlightpdf";
import type { PdfInput } from "../../inputs.svelte.ts";
import type { Job } from "../../job.svelte.ts";
import { openInput, saveDocument } from "../../library.ts";

/** What is wrong with a file. */
export interface Report {
  /** Whether the whole file was read, as saving does. */
  readonly complete: boolean;
  /** How many more problems there are than `problems` holds. */
  readonly dropped: number;
  readonly problems: readonly Deviation[];
}

async function report(pdf: Document, complete: boolean): Promise<Report> {
  return { complete, dropped: await pdf.droppedWarnings(), problems: await Array.fromAsync(pdf.warnings()) };
}

/** The problems found on opening `input`. */
export async function check(input: PdfInput): Promise<Report> {
  const pdf = await openInput(input, { strict: false });
  try {
    return await report(pdf, false);
  } finally {
    await pdf.close();
  }
}

/** A clean copy of `input`, and the problems found in all of it. */
export async function repair(job: Job, input: PdfInput): Promise<{ readonly blob: Blob; readonly found: Report }> {
  const pdf = await openInput(input, { strict: false });
  try {
    const blob = await saveDocument(job, pdf);
    return { blob, found: await report(pdf, true) };
  } finally {
    await pdf.close();
  }
}

/** How many problems `report` has. */
export function summaryOf({ complete, dropped, problems }: Report): string {
  const count = problems.length + dropped;
  if (count > 0) {
    return `${count} ${count === 1 ? "problem" : "problems"} found`;
  }
  return complete ? "No problems found" : "No problems found on opening; saving a clean copy checks the rest";
}

/** Where `problem` is and the clause it breaks. */
export function placeOf({ clause, objectNumber, offset, page }: Deviation): string {
  return [
    page !== null && `Page ${page + 1}`,
    objectNumber !== null && `Object ${objectNumber}`,
    offset !== null && `Byte ${offset}`,
    clause,
  ]
    .filter((part) => part !== false)
    .join(" · ");
}
