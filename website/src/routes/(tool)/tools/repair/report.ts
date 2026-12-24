import type { Deviation } from "starlightpdf";
import { openSource, type PdfSource } from "../../desk/source.ts";
import type { Job } from "../../job.svelte.ts";
import { saveDocument } from "../../library.ts";
import type { Report } from "./reports.svelte.ts";

const CLAUSE = /, (?<clause>\d[\d.]*)/u;
/** What is wrong, in plain words, by the start of the clause of ISO 32000-2:2020 that a problem breaks. */
const PLAIN: readonly (readonly [clause: string, text: string])[] = [
  ["7.3.8", "The length given for some content is wrong."],
  ["7.4", "Some compressed content is damaged."],
  ["7.5.2", "The start of the file is not as it should be."],
  ["7.5", "The index of where things are in the file is damaged."],
  ["7.6", "The protection of the file is not as it should be."],
  ["7.7", "The list of pages, or a page, is damaged."],
  ["7.8", "Some page content is damaged."],
  ["8", "A drawing, an image or a colour is damaged."],
  ["9", "A font or some text is damaged."],
  ["10", "A colour or an image is damaged."],
  ["11", "Something see-through is damaged."],
  ["12", "A bookmark, a link, a note or a form is damaged."],
  ["14", "The details of the file are damaged."],
];

/** The problems found in all of `source`: some show only when a save reads it. Throws once `job` is cancelled. */
export async function checkAll(job: Job, source: PdfSource): Promise<Report> {
  const pdf = await openSource(source);
  try {
    await saveDocument(pdf, job);
    const problems = await Array.fromAsync(pdf.warnings());
    const dropped = await pdf.droppedWarnings();
    job.goOn();
    return { complete: true, dropped, problems };
  } finally {
    await pdf.close();
  }
}

export function countOf({ dropped, problems }: Report): number {
  return problems.length + dropped;
}

/** What `problem` is, in plain words. */
export function plainOf({ clause: found }: Deviation): string {
  const { clause = "" } = CLAUSE.exec(found)?.groups ?? {};
  return (
    PLAIN.find(([start]) => clause === start || clause.startsWith(`${start}.`))?.[1] ??
    "Something in the file is not as it should be."
  );
}

/** What `problem` is to someone who knows PDF: what the library says, where it is and the clause it breaks. */
export function detailOf({ clause, message, objectNumber, offset, page }: Deviation): string {
  return [
    message,
    page !== null && `page ${page + 1}`,
    objectNumber !== null && `object ${objectNumber}`,
    offset !== null && `byte ${offset}`,
    clause,
  ]
    .filter((part) => part !== false)
    .join(" · ");
}
