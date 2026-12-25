// The comments on pages, read once a panel needs them.
import type { ResizeBox } from "@ui-sdk/core";
import type { AnnotationKind, Page } from "starlightpdf";
import { type DeskFile, type PageRef, pristine } from "../../desk/file.ts";
import { openSource, type PdfSource } from "../../desk/source.ts";
import type { Job } from "../../job.svelte.ts";
import { plainly } from "../../library.ts";
import { Objects } from "../../objects.ts";
import { annotationName } from "../../parts/annotations.ts";
import { edited } from "../edited.ts";
import { eachFile, type Failure } from "../in-file.ts";
import { type Removed, removeAll, repliesOf, surelyAll, type Threaded, threadOf } from "./threads.ts";
import { type Written, writtenOn } from "./written.ts";

/** What people add to pages (ISO 32000-2:2020, Table 171). */
const KINDS: ReadonlySet<AnnotationKind> = new Set([
  "Ellipse",
  "FileAttachment",
  "FreeText",
  "Highlight",
  "Ink",
  "Line",
  "Note",
  "Polygon",
  "Polyline",
  "Rectangle",
  "RubberStamp",
  "Squiggly",
  "Strikeout",
  "Underline",
] as const);

/** Part of the document, of a form or of a comment. */
const PARTS: ReadonlySet<string> = new Set([
  "3D",
  "Link",
  "Movie",
  "Popup",
  "PrinterMark",
  "Redact",
  "RichMedia",
  "Screen",
  "TrapNet",
  "Watermark",
  "Widget",
]);

export interface Comment {
  /** Its number among the annotations of its page, from 0. */
  readonly at: number;
  /** How many more go with it: its replies, theirs, and what else belongs to it. */
  readonly attached: number;
  /** Whether those are surely all. */
  readonly attachedAll: boolean;
  readonly author: string;
  /** Where it is, in points from the top-left of its page as the file shows that; null if it cannot be read. */
  readonly box: ResizeBox | null;
  readonly kind: string;
  /** Which of those of its page it is, from 0. */
  readonly nth: number;
  /** Null if it cannot be read. */
  readonly text: string | null;
}

interface Found {
  readonly comment: Omit<Comment, "attachedAll">;
  readonly of: Threaded;
}

/** What is on a page. */
interface There {
  readonly all: readonly Threaded[];
  /** The comments among those, in the order of the page. */
  readonly found: readonly Found[];
  /** Null if it cannot be told. */
  readonly written: readonly Written[] | null;
}

/** Whether an annotation of `kind`, null if it cannot be read, and `subtype` is a comment. */
function isComment(kind: AnnotationKind | null, subtype: string): boolean {
  return (
    (kind !== null && KINDS.has(kind)) ||
    subtype === "Sound" ||
    ((kind === null || kind === "Other") && !PARTS.has(subtype))
  );
}

async function on(objects: Objects, page: Page): Promise<There> {
  const annotations = await Array.fromAsync(page.annotations());
  const written = await writtenOn(objects, page, annotations.length);
  const all = annotations.map((annotation, index) => ({ annotation, written: written?.[index] ?? null }));
  const replies = repliesOf(all);
  const found: Found[] = [];
  for (const [at, of] of all.entries()) {
    const info = await of.annotation.info().catch(() => null);
    const named = of.written?.dictionary.entries.get("Subtype");
    const subtype = named?.kind === "name" ? named.text : "";
    if (isComment(info?.kind ?? null, subtype)) {
      const kind = annotationName(info?.kind ?? null, subtype);
      const attached = threadOf([of], replies).size - 1;
      const text = info && (info.contents || info.name);
      const box = info && { height: info.height, width: info.width, x: info.x, y: info.y };
      found.push({ comment: { at, attached, author: info?.author ?? "", box, kind, nth: found.length, text }, of });
    }
  }
  return { all, found, written };
}

async function read(source: PdfSource): Promise<Comment[][]> {
  const pdf = await openSource(source);
  try {
    const pages: There[] = [];
    const objects = new Objects(pdf);
    for (const index of source.sizes.keys()) {
      pages.push(await on(objects, await pdf.page({ index })));
    }
    const hasAll = surelyAll(pages.map(({ written }) => written));
    return pages.map(({ found }) => found.map(({ comment, of }) => ({ ...comment, attachedAll: hasAll(of.written) })));
  } finally {
    await pdf.close();
  }
}

class Comments {
  /** Why each PDF that could not be read was not. */
  failed: ReadonlyMap<PdfSource, string> = $state.raw(new Map());
  readonly #found = new WeakMap<PdfSource, readonly (readonly Comment[])[]>();
  readonly #reading = new WeakMap<PdfSource, Promise<void>>();
  /** Counts the changes of `#found`, which is not reactive. */
  #reads = $state(0);

  /** Those of each page of `source`; undefined until it is read. */
  of(source: PdfSource): readonly (readonly Comment[])[] | undefined {
    return this.#reads >= 0 ? this.#found.get(source) : undefined;
  }

  /** Reads `source`, unless it was. */
  async read(source: PdfSource): Promise<void> {
    if (!this.#found.has(source)) {
      const reading = this.#reading.get(source) ?? this.#read(source);
      this.#reading.set(source, reading);
      await reading;
    }
  }

  /** Forgets what did not go through, to try it again. */
  reset(): void {
    this.failed = new Map();
  }

  async #read(source: PdfSource): Promise<void> {
    try {
      this.#found.set(source, await read(source));
      this.#reads += 1;
    } catch (error) {
      this.failed = new Map([...this.failed, [source, plainly(error)]]);
    } finally {
      this.#reading.delete(source);
    }
  }
}

export const comments = new Comments();

/** Those on `page`; none until its source is read. */
export function commentsOn({ index, source }: PageRef): readonly Comment[] {
  return source.kind === "pdf" ? (comments.of(source)?.[index] ?? []) : [];
}

/** `gone`, on the page `index` of `pdf`, and what belongs to them. */
async function goneFrom(objects: Objects, index: number, gone: readonly Comment[]): Promise<ReadonlySet<Threaded>> {
  const { all, found } = await on(objects, await objects.pdf.page({ index }));
  return threadOf(
    gone.flatMap(({ nth }) => found[nth]?.of ?? []),
    repliesOf(all),
  );
}

/** What takes the place of each of `files`, without what `gone` gives for their pages. */
export async function remove(
  job: Job,
  files: readonly DeskFile[],
  gone: ReadonlyMap<PageRef, readonly Comment[]>,
): Promise<{
  readonly failed: readonly Failure[];
  readonly made: ReadonlyMap<DeskFile, DeskFile>;
  readonly removed: ReadonlyMap<DeskFile, Removed>;
}> {
  const made = new Map<DeskFile, DeskFile>();
  const removed = new Map<DeskFile, Removed>();
  const failed = await eachFile(files, async (file, index) => {
    job.step(index, files.length);
    const one = await edited(job, file, async (pdf) => {
      const objects = new Objects(pdf, job);
      let thread: ReadonlySet<Threaded> = new Set();
      for (const [at, page] of file.pages.entries()) {
        const found = gone.get(page) ?? [];
        if (found.length > 0) {
          job.goOn();
          thread = thread.union(await goneFrom(objects, at, found));
        }
      }
      const its = await removeAll(pdf, thread, job, pristine(file) === null);
      if (its.count === 0) {
        throw new Error("Its comments cannot be removed");
      }
      removed.set(file, its);
    });
    if (one.origin) {
      // So that the list does not go and come back.
      await comments.read(one.origin);
    }
    made.set(file, one);
  });
  return { failed, made, removed };
}
