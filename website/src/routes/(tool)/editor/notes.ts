// The annotations a PDF has, but for its redaction marks and the fields of its form.
import type { ResizeBox } from "@ui-sdk/core";
import type { Annotation, AnnotationInfo, AnnotationKind, Document, Page } from "starlightpdf";
import { counted } from "../desk/names.ts";
import { openSource, type PdfSource } from "../desk/source.ts";
import type { Job } from "../job.svelte.ts";
import { has, Objects } from "../objects.ts";
import { annotationName } from "../parts/annotations.ts";
import { removeAll, repliesOf, surelyAll, type Threaded, threadOf } from "../tools/comments/threads.ts";
import { type Written, writtenOn } from "../tools/comments/written.ts";

export interface SourceNote {
  /** Its number among those of its page, from 0. */
  readonly at: number;
  readonly author: string;
  readonly box: ResizeBox;
  /** Why its text cannot change; null if it can. */
  readonly fixed: string | null;
  /** The page's index. */
  readonly index: number;
  readonly kind: AnnotationKind;
  readonly name: string;
  /** The numbers of those that go with it: its replies and theirs. */
  readonly replies: readonly number[];
  /** Whether those are surely all. */
  readonly repliesAll: boolean;
  /** What it says, or for a link leads to. */
  readonly text: string;
}

/** What is on a page for another reason: part of another annotation, for `readMarks` or for `readFields`. */
const HIDDEN: ReadonlySet<AnnotationKind> = new Set(["Popup", "Redact", "Widget"]);

function subtypeOf(written: Written | null): string {
  const subtype = written?.dictionary.entries.get("Subtype");
  return subtype?.kind === "name" ? subtype.text : "";
}

/** Why the text of one cannot change; null if it can. */
function fixedBy(kind: AnnotationKind, written: Written | null): string | null {
  if (kind === "FreeText") {
    return "Its text is drawn on the page, and drawing it again is not implemented yet";
  }
  if (kind === "Link") {
    return null;
  }
  // Viewers may show that instead (ISO 32000-2:2020, 12.5.6.2, RC).
  return written
    ? has(written.dictionary, "RC")
      ? "Has formatted text, which cannot be edited here"
      : null
    : "Cannot tell whether it has formatted text";
}

export interface SourceNotes {
  readonly notes: readonly SourceNote[];
  /** Whether those are all, so that none cannot be read. */
  readonly whole: boolean;
}

/** `annotations`, all those of `page`, each as it is written, unless which is which is not known. */
async function threadedOn(objects: Objects, page: Page, annotations: readonly Annotation[]): Promise<Threaded[]> {
  const written = await writtenOn(objects, page, annotations.length);
  return annotations.map((annotation, at) => ({ annotation, written: written?.[at] ?? null }));
}

interface Note {
  /** Null if it cannot be read. */
  readonly info: AnnotationInfo | null;
  readonly replies: readonly number[];
  readonly written: Written | null;
}

interface PageNotes {
  readonly notes: readonly Note[];
  /** Null if it cannot be told. */
  readonly written: readonly Written[] | null;
}

/** The annotations of the page `index`. */
async function notesOn(objects: Objects, index: number): Promise<PageNotes> {
  const annotations: Annotation[] = [];
  let whole = true;
  const page = await objects.pdf.page({ index });
  try {
    for await (const annotation of page.annotations()) {
      annotations.push(annotation);
    }
  } catch {
    whole = false;
  }
  const written = whole ? await writtenOn(objects, page, annotations.length) : null;
  const all = annotations.map((annotation, at) => ({ annotation, written: written?.[at] ?? null }));
  const replies = repliesOf(all);
  const found: Note[] = [];
  for (const one of all) {
    const thread = [...threadOf([one], replies)].filter((other) => other !== one);
    found.push({
      info: await one.annotation.info().catch(() => null),
      replies: thread.map((other) => all.indexOf(other)),
      written: one.written,
    });
  }
  return { notes: whole ? found : [...found, { info: null, replies: [], written: null }], written };
}

/** The annotations of `source` that can be read. */
export async function readNotes(source: PdfSource): Promise<SourceNotes> {
  const pdf = await openSource(source);
  try {
    const notes: SourceNote[] = [];
    let whole = true;
    const count = await pdf.pageCount();
    const pages: PageNotes[] = [];
    const objects = new Objects(pdf);
    for (let index = 0; index < count; index += 1) {
      pages.push(await notesOn(objects, index));
    }
    const hasAll = surelyAll(pages.map(({ written }) => written));
    for (const [index, page] of pages.entries()) {
      for (const [at, { info, replies, written }] of page.notes.entries()) {
        whole &&= info !== null;
        if (info && !HIDDEN.has(info.kind)) {
          const { author, contents, height, kind, target, width, x, y } = info;
          const text = kind === "Link" ? target : contents;
          const fixed = fixedBy(kind, written);
          notes.push({
            at,
            author,
            box: { height, width, x, y },
            fixed,
            index,
            kind,
            name: annotationName(kind, subtypeOf(written)),
            replies,
            repliesAll: hasAll(written),
            text,
          });
        }
      }
    }
    return { notes, whole };
  } finally {
    await pdf.close();
  }
}

export interface NoteChange extends Pick<SourceNote, "at" | "index" | "kind"> {
  /** Its new text; null to delete it. */
  readonly change: string | null;
}

/**
 * Changes annotations of `pdf`, whose numbers are as it was opened, and deletes others with their replies. Gives
 * whether something in it may still keep the text of those, or be a reply to them.
 */
export async function amend(pdf: Document, changes: readonly NoteChange[], job: Job): Promise<boolean> {
  const objects = new Objects(pdf, job);
  let gone: ReadonlySet<Threaded> = new Set();
  for (const [index, its] of Map.groupBy(changes, (change) => change.index)) {
    const page = await pdf.page({ index });
    const all = await threadedOn(objects, page, await Array.fromAsync(page.annotations()));
    // First, as a deletion takes those that belong to it along.
    for (const { at, change, kind } of its) {
      if (change !== null) {
        const fixed = fixedBy(kind, all[at]?.written ?? null);
        if (fixed !== null) {
          throw new Error(fixed);
        }
        await all[at]?.annotation.setInfo(kind === "Link" ? { target: change } : { contents: change });
      }
    }
    gone = gone.union(
      threadOf(
        its.flatMap(({ at, change }) => (change === null ? (all[at] ?? []) : [])),
        repliesOf(all),
      ),
    );
  }
  if (gone.size === 0) {
    return false;
  }
  const { kept, traced } = await removeAll(pdf, gone, job);
  if (kept > 0) {
    throw new Error(`${counted(kept, "annotation")} cannot be deleted`);
  }
  return traced;
}
