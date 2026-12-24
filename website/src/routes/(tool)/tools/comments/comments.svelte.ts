// The comments on pages, read once a panel needs them.
import type { AnnotationInfo, AnnotationKind, Document, Page } from "starlightpdf";
import { type DeskFile, type PageRef, pristine } from "../../desk/file.ts";
import { openSource, type PdfSource } from "../../desk/source.ts";
import type { Job } from "../../job.svelte.ts";
import { plainly } from "../../library.ts";
import { edited } from "../edited.ts";
import { eachFile, type Failure } from "../in-file.ts";
import { type Removed, removeAll, repliesOf, surelyAll, type Threaded, threadOf } from "./threads.ts";
import { type Written, writtenOn } from "./written.ts";

/** What people add to pages, by name (ISO 32000-2:2020, Table 171). */
const KINDS: Partial<Record<AnnotationKind, string>> = {
  Ellipse: "Ellipse",
  FileAttachment: "Attached file",
  FreeText: "Text",
  Highlight: "Highlight",
  Ink: "Drawing",
  Line: "Line",
  Note: "Note",
  Polygon: "Polygon",
  Polyline: "Lines",
  Rectangle: "Rectangle",
  RubberStamp: "Stamp",
  Squiggly: "Squiggly line",
  Strikeout: "Strikethrough",
  Underline: "Underline",
};

/** Of those the library has no kind for, by subtype. */
const OTHERS: Readonly<Record<string, string>> = { Caret: "Inserted text", Projection: "Projection", Sound: "Sound" };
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
  /** How many more go with it: its replies, theirs, and what else belongs to it. */
  readonly attached: number;
  /** Whether those are surely all. */
  readonly attachedAll: boolean;
  readonly author: string;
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

/** What `info`, null if it cannot be read, and `subtype` make a comment, by name; undefined for no comment. */
function kindOf(info: AnnotationInfo | null, subtype: string): string | undefined {
  return (
    OTHERS[subtype] ??
    (info && KINDS[info.kind]) ??
    ((info === null || info.kind === "Other") && !PARTS.has(subtype) ? "Comment" : undefined)
  );
}

async function on(pdf: Document, page: Page): Promise<There> {
  const annotations = await Array.fromAsync(page.annotations());
  const written = await writtenOn(pdf, page, annotations.length);
  const all = annotations.map((annotation, index) => ({ annotation, written: written?.[index] ?? null }));
  const replies = repliesOf(all);
  const found: Found[] = [];
  for (const of of all) {
    const info = await of.annotation.info().catch(() => null);
    const subtype = of.written?.dictionary.entries.get("Subtype");
    const kind = kindOf(info, subtype?.kind === "name" ? subtype.text : "");
    if (kind !== undefined) {
      const attached = threadOf([of], replies).size - 1;
      const text = info && (info.contents || info.name);
      found.push({ comment: { attached, author: info?.author ?? "", kind, nth: found.length, text }, of });
    }
  }
  return { all, found, written };
}

async function read(source: PdfSource): Promise<Comment[][]> {
  const pdf = await openSource(source);
  try {
    const pages: There[] = [];
    for (const index of source.sizes.keys()) {
      pages.push(await on(pdf, await pdf.page({ index })));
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
async function goneFrom(pdf: Document, index: number, gone: readonly Comment[]): Promise<ReadonlySet<Threaded>> {
  const { all, found } = await on(pdf, await pdf.page({ index }));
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
      let thread: ReadonlySet<Threaded> = new Set();
      for (const [at, page] of file.pages.entries()) {
        const found = gone.get(page) ?? [];
        if (found.length > 0) {
          job.goOn();
          thread = thread.union(await goneFrom(pdf, at, found));
        }
      }
      const its = await removeAll(pdf, thread, pristine(file) === null);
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
