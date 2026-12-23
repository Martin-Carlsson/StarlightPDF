import type { AnnotationInfo } from "starlightpdf";
import type { PdfInput } from "../../inputs.svelte.ts";
import type { Job, Question } from "../../job.svelte.ts";
import { displayedSize, openInput, renderPage, type Size, saveDocument } from "../../library.ts";
import { hull, type Point } from "./geometry.ts";
import type { Mark, Placed } from "./redaction.svelte.ts";

/** The longer side of a page's image in pixels. */
const FIT = 1600;

const FOR_GOOD = {
  confirmLabel: "Redact",
  description:
    "What is under the boxes, and under any redaction marks the file already has, is removed from the new PDF. This cannot be undone. Bookmarks, metadata and attachments are not redacted.",
  title: "Redact for good?",
} satisfies Question;

/** A page as displayed. */
export interface Sheet {
  readonly image: Blob;
  /** In points. */
  readonly size: Size;
}

export async function readSheet(input: PdfInput, index: number): Promise<Sheet> {
  const pdf = await openInput(input);
  try {
    const page = await pdf.page({ index });
    return { image: await renderPage(page, { fit: FIT }), size: await displayedSize(pdf, page) };
  } finally {
    await pdf.close();
  }
}

/** What the mark covers: its quadrilaterals, else its rectangle (ISO 32000-2:2020, 12.5.6.23). */
function areasOf({ height, quads, width, x, y }: AnnotationInfo): readonly (readonly Point[])[] {
  const corners = Array.from({ length: quads.length / 2 }, (_, index) => ({
    x: quads[2 * index] ?? 0,
    y: quads[2 * index + 1] ?? 0,
  }));
  const areas = Array.from({ length: corners.length / 4 }, (_, index) =>
    hull(corners.slice(4 * index, 4 * index + 4)),
  ).filter((area) => area.length > 2);
  if (areas.length > 0) {
    return areas;
  }
  return [
    [
      { x, y },
      { x: x + width, y },
      { x: x + width, y: y + height },
      { x, y: y + height },
    ],
  ];
}

/** The redaction marks `input` already has; `whole` unless an annotation cannot be read. */
export async function readMarks(input: PdfInput): Promise<{ marks: Mark[]; whole: boolean }> {
  const pdf = await openInput(input);
  try {
    const marks: Mark[] = [];
    let whole = true;
    const count = await pdf.pageCount();
    for (let page = 0; page < count; page += 1) {
      let number = 0;
      for await (const annotation of (await pdf.page({ index: page })).annotations()) {
        const info = await annotation.info().catch(() => null);
        whole &&= info !== null;
        if (info?.kind === "Redact") {
          number += 1;
          marks.push({ areas: areasOf(info), box: info, id: `${page} ${number}`, number, page });
        }
      }
    }
    return { marks, whole };
  } finally {
    await pdf.close();
  }
}

/** `input` without what is under `boxes`, once the user agrees. */
export async function redact(job: Job, input: PdfInput, boxes: readonly Placed[]): Promise<Blob> {
  await job.agree(FOR_GOOD);
  const pdf = await openInput(input);
  try {
    for (const { box, page: index } of boxes) {
      const page = await pdf.page({ index });
      await page.addAnnotation(null, { ...box, color: "#000", kind: "Redact" });
    }
    job.step(0, 2);
    await pdf.applyRedactions(job.report);
    job.step(1, 2);
    return await saveDocument(job, pdf);
  } finally {
    await pdf.close();
  }
}
