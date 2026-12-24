import type { Document } from "starlightpdf";
import type { DeskFile, PageRef } from "../../desk/file.ts";
import { openSource, type PdfSource } from "../../desk/source.ts";
import { turnedBox } from "../../editor/geometry.ts";
import { applied, type PageWork, readMarks } from "../../editor/pdf.ts";
import type { Edit } from "../../editor/session.svelte.ts";
import type { Job } from "../../job.svelte.ts";
import { eachFile, type Failure } from "../in-file.ts";
import type { Found } from "./finder.svelte.ts";
import { boxesOver, lettersIn, lettersOf, type Match, type Word, wordsAt, wordsOf } from "./text.ts";

/** In points: how far a letter may be from where it was to be the same. */
const NEAR = 0.1;

/** What to redact on a page, and where the letters are that are gone then, on the page as it shows. */
interface Removal extends PageWork {
  readonly gone: readonly Edit["box"][];
}

/** What removing what is found would do. */
export interface Plan {
  readonly failed: readonly Failure[];
  /** How many matches go. */
  readonly count: number;
  /** How many go from each file. */
  readonly matches: ReadonlyMap<DeskFile, number>;
  /** How many words that do not match lose letters. */
  readonly others: number;
  readonly pages: number;
  /** Whether every redaction mark there is can be read. */
  readonly whole: boolean;
  readonly work: ReadonlyMap<DeskFile, readonly Removal[]>;
}

/** What `task` gives with the PDF that the page is from. */
async function withPdf<T>({ source }: PageRef, task: (pdf: Document, source: PdfSource) => Promise<T>): Promise<T> {
  if (source.kind !== "pdf") {
    throw new Error("It has no text");
  }
  const pdf = await openSource(source);
  try {
    return await task(pdf, source);
  } finally {
    await pdf.close();
  }
}

async function readWords(pdf: Document, { page: { index }, text }: Found): Promise<Word[]> {
  return await wordsOf(await pdf.page({ index }), text);
}

function turnedAs(page: PageRef, boxes: readonly Edit["box"][]): Edit["box"][] {
  const size = page.source.sizes[page.index];
  return size ? boxes.map((box) => turnedBox(box, size, page.turns)) : [];
}

/** Where the words are that have something of `match`, in points from the top-left of the page as the desk turned it. */
export async function boxesAt(found: Found, match: Match): Promise<Edit["box"][]> {
  const words = await withPdf(found.page, async (pdf) => readWords(pdf, found));
  return turnedAs(
    found.page,
    wordsAt(words, [match]).map(({ box }) => box),
  );
}

interface Works {
  readonly others: number;
  readonly pages: readonly Removal[];
  readonly whole: boolean;
}

/** What to redact on the pages of `found`, which are of one source, and how many other words lose letters. */
async function worksOf(found: readonly Found[], step: () => void): Promise<Works> {
  const [first] = found;
  if (!first) {
    return { others: 0, pages: [], whole: true };
  }
  return await withPdf(first.page, async (pdf, source) => {
    const { marks, whole } = await readMarks(source);
    const pages: Removal[] = [];
    let others = 0;
    for (const one of found) {
      step();
      const words = await readWords(pdf, one);
      const letters = await lettersOf(await pdf.page({ index: one.page.index }));
      const over = boxesOver(words, wordsAt(words, one.matches), letters);
      const left = new Set(marks.filter((mark) => mark.index === one.page.index).map(({ number }) => number));
      const boxes = turnedAs(one.page, over.boxes).map((box) => ({ box }));
      pages.push({ boxes, gone: turnedAs(one.page, over.gone), index: one.index, left });
      others += over.others;
    }
    return { others, pages, whole };
  });
}

/** What to redact so that all of `found` goes. */
export async function plan(job: Job, found: readonly Found[]): Promise<Plan> {
  const work = new Map<DeskFile, Removal[]>();
  const matches = new Map<DeskFile, number>();
  let [done, count, others, pages] = [0, 0, 0, 0];
  let whole = true;
  function step(): void {
    job.step(done, found.length);
    done += 1;
  }
  const byFile = [...Map.groupBy(found, ({ file }) => file)].map(([file, its]) => ({ file, its, name: file.name }));
  const failed = await eachFile(byFile, async ({ file, its }) => {
    const redactions: Removal[] = [];
    let touched = 0;
    for (const ones of Map.groupBy(its, ({ page }) => page.source).values()) {
      const { others: more, pages: works, whole: all } = await worksOf(ones, step);
      whole &&= all;
      redactions.push(...works);
      touched += more;
    }
    work.set(file, redactions);
    const gone = its.reduce((sum, { matches: all }) => sum + all.length, 0);
    matches.set(file, gone);
    count += gone;
    others += touched;
    pages += its.length;
  });
  return { count, failed, matches, others, pages, whole, work };
}

export interface Redacted {
  readonly failed: readonly Failure[];
  readonly made: ReadonlyMap<DeskFile, DeskFile>;
}

/** Throws if a letter that `removals` are to take is still in `file`, made by them. */
async function verify({ pages }: DeskFile, removals: readonly Removal[]): Promise<void> {
  for (const { gone, index } of removals) {
    const page = pages[index];
    if (!page) {
      throw new Error(`Its page ${index + 1} is gone`);
    }
    const letters = await withPdf(page, async (pdf) => lettersOf(await pdf.page({ index: page.index })));
    const left = turnedAs(page, letters);
    const middles = gone.map(({ height, width, x, y }) => ({
      height: 2 * NEAR,
      width: 2 * NEAR,
      x: x + width / 2 - NEAR,
      y: y + height / 2 - NEAR,
    }));
    if (middles.some((middle) => lettersIn(middle, left).length > 0)) {
      throw new Error(`What was to go is still on page ${index + 1}, so the file is left as it was`);
    }
  }
}

/** Removes what `work` says from its files; one that has any of it left after that is `failed`. */
export async function redact(job: Job, work: Plan["work"]): Promise<Redacted> {
  const made = new Map<DeskFile, DeskFile>();
  const files = [...work].map(([file, redactions]) => ({ file, name: file.name, redactions }));
  const failed = await eachFile(files, async ({ file, redactions }, index) => {
    const without = await applied(job, file, { edits: [], redactions }, [2 * index, 2 * files.length]);
    await verify(without, redactions);
    made.set(file, without);
  });
  return { failed, made };
}
