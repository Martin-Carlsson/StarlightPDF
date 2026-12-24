// What was found wrong with the PDFs on the desk, for the panel and the trays; kept with them on the device.
import type { Deviation } from "starlightpdf";
import type { DeskFile, PageRef } from "../../desk/file.ts";
import type { PdfSource } from "../../desk/source.ts";

/** What is wrong with a PDF. */
export interface Report {
  /** Whether the whole file was read, as saving does. */
  readonly complete: boolean;
  /** How many more problems there are than `problems` holds. */
  readonly dropped: number;
  readonly problems: readonly Deviation[];
}

/** Of the PDFs read in full, by their ids. */
let reports: ReadonlyMap<string, Report> = $state.raw(new Map());

/** What was still wrong with a copy of each file that Repair tried and left as it was, by its pages: they may change. */
let unrepaired: ReadonlyMap<readonly PageRef[], Report> = $state.raw(new Map());

/** A new map each time a report is kept. */
export function keptReports(): ReadonlyMap<string, Report> {
  return reports;
}

export function keepReport({ id }: PdfSource, report: Report): void {
  reports = new Map([...reports, [id, report]]);
}

/** What was found in `source` so far; `repaired` if it was made of PDFs with problems. */
export function reportOf({ id, moreProblems, problems, repaired }: PdfSource): Report & { readonly repaired: boolean } {
  return { ...(reports.get(id) ?? { complete: false, dropped: moreProblems, problems }), repaired };
}

/** What Repair cannot repair in `file` as it is; null if it did not try, or could. */
export function unrepairedIn({ pages }: DeskFile): Report | null {
  return unrepaired.get(pages) ?? null;
}

export function keepUnrepaired({ pages }: DeskFile, report: Report): void {
  unrepaired = new Map([...unrepaired, [pages, report]]);
}
