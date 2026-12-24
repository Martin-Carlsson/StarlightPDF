// Text drawn over pages, on one line each.
import type { Align, Document, DrawTextOptions, Page } from "starlightpdf";
import { type DeskFile, type PageRef, sizeOf } from "../../desk/file.ts";
import type { Job } from "../../job.svelte.ts";
import { failedWith, loadLibrary, type Size } from "../../library.ts";
import { refusedOf } from "../characters.ts";
import { edited } from "../edited.ts";
import { eachFile, type Failure } from "../in-file.ts";

/** What the library puts between the tops of two lines, by their size. */
const LINE = 1.2;
/** The most of a side that a margin takes. */
const QUARTER = 0.25;
/** In points: a page that takes any line, and a size that is measured to enough digits. */
const [ROOM, MEASURED] = [14_400, 10];
/** Drawn beside a text, whose spaces at its ends count then. */
const BAR = "|";

export type Across = Exclude<Align, "Justify">;
export type Down = "bottom" | "middle" | "top";

export interface Place {
  readonly across: Across;
  readonly down: Down;
}

export interface Look {
  readonly color?: string;
  readonly font: string;
  /** In points, as the size. */
  readonly margin: number;
  /** 0 to 1. */
  readonly opacity?: number;
  readonly place: Place;
  readonly size: number;
}

export interface Fit {
  /** Whether the size or the margin is less than asked for, as the page has no room. */
  readonly less: boolean;
  readonly margin: number;
  readonly size: number;
}

/** What a line that is `width` wide at a size of 1 gets on `page`. */
export function fitOn(page: Size, width: number, { margin, size }: Pick<Look, "margin" | "size">): Fit {
  const own = Math.min(margin, page.height * QUARTER, page.width * QUARTER);
  const most = Math.min((page.width - own - own) / width, (page.height - own - own) / LINE);
  return { less: own < margin || most < size, margin: own, size: Math.min(most, size) };
}

function topOf(down: Down, height: number, { margin, size }: Fit): number {
  const free = height - size * LINE;
  return { bottom: free - margin, middle: free / 2, top: margin }[down];
}

/** How to draw `text`, `width` wide at a size of 1, on a page of the size `page`. */
export function drawn(page: Size, text: string, width: number, look: Look): DrawTextOptions {
  const { color = "", font, opacity = 1, place } = look;
  const fitted = fitOn(page, width, look);
  // As long as it fits on one line, whatever is lost in rounding, the line is not broken.
  const slack = page.width;
  const room = page.width - fitted.margin - fitted.margin + slack;
  const x = { Center: fitted.margin - slack / 2, End: fitted.margin - slack, Start: fitted.margin }[place.across];
  return {
    align: place.across,
    color,
    font,
    fontSize: fitted.size,
    opacity,
    text,
    width: room,
    x,
    y: topOf(place.down, page.height, fitted),
  };
}

async function onScratch<T>(use: (page: Page) => Promise<T>): Promise<T> {
  const library = await loadLibrary();
  const pdf = await library.Document.create();
  try {
    return await use(await pdf.insertBlankPage({ height: ROOM, width: ROOM }));
  } finally {
    await pdf.close();
  }
}

async function widthOn(page: Page, text: string, font: string): Promise<number> {
  await page.drawText(null, { font, fontSize: MEASURED, text });
  let [from, to] = [Number.POSITIVE_INFINITY, 0];
  for await (const { width, x } of page.blocks({ unit: "Character" })) {
    from = Math.min(from, x);
    to = Math.max(to, x + width);
  }
  return to - from;
}

/** The width of `text` at a size of 1, more than 0. */
export async function widthOf(text: string, font: string): Promise<number> {
  const [whole, bars] = await Promise.all([
    onScratch(async (page) => widthOn(page, BAR + text + BAR, font)),
    onScratch(async (page) => widthOn(page, BAR + BAR, font)),
  ]);
  return Math.max((whole - bars) / MEASURED, Number.EPSILON);
}

/** The characters of `text` that the fonts do not have, or that cannot be drawn. */
export async function undrawable(text: string): Promise<string[]> {
  return await onScratch(async (page) =>
    refusedOf(text, async (character) => {
      try {
        await page.drawText(null, { text: character });
        return true;
      } catch (error) {
        if ((await failedWith(error, "Unsupported")) || (await failedWith(error, "NotImplemented"))) {
          return false;
        }
        throw error;
      }
    }),
  );
}

/** What to draw on `page`; null for nothing. */
export type TextOf = (page: PageRef) => DrawTextOptions | null;

/** Draws what `textOf` gives for each of `pages`, those of `pdf`. */
export async function stampAll(
  pdf: Document,
  pages: readonly PageRef[],
  textOf: TextOf,
  job: Job | null = null,
): Promise<void> {
  for (const [index, page] of pages.entries()) {
    const text = textOf(page);
    if (text !== null) {
      job?.goOn();
      await (await pdf.page({ index })).drawText(null, text);
    }
  }
}

/** What takes the place of each of `files`, with what `textOf` gives on their pages. */
export async function stamp(
  job: Job,
  files: readonly DeskFile[],
  textOf: TextOf,
): Promise<{ readonly failed: readonly Failure[]; readonly made: ReadonlyMap<DeskFile, DeskFile> }> {
  const made = new Map<DeskFile, DeskFile>();
  const failed = await eachFile(files, async (file, index) => {
    job.step(index, files.length);
    made.set(file, await edited(job, file, async (pdf) => stampAll(pdf, file.pages, textOf, job)));
  });
  return { failed, made };
}

/** Those of `pages` where a line `width` wide at a size of 1 is smaller, or nearer to the edge, than asked for. */
export function crowded(pages: readonly PageRef[], width: number, look: Look): PageRef[] {
  return pages.filter((page) => fitOn(sizeOf(page), width, look).less);
}
