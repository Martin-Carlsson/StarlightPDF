// The text a page has already, and what is typed in its place. Places are in points from the top-left of the page as its
// PDF displays it.
import type { ResizeBox } from "@ui-sdk/core";
import type { Block, Document, Page, TextSpan } from "starlightpdf";
import { openSource, type PdfSource } from "../desk/source.ts";
import { failedWith, loadLibrary, plainly, refuseUnread } from "../library.ts";
import { named } from "../tools/characters.ts";
import { type AddedFont, plainName, type RetypeContent } from "./edits.ts";

interface Paragraph {
  readonly box: ResizeBox;
  readonly text: string;
}

export interface PageText {
  /** In reading order. */
  readonly paragraphs: readonly Paragraph[];
  readonly spans: readonly TextSpan[];
  /** Why there is none; null if there is. */
  readonly why: string | null;
}

/** What is typed in place of a paragraph, and where that is. */
export type Retype = RetypeContent & { readonly box: ResizeBox };

/** Of a page without any. */
export const NO_TEXT: PageText = { paragraphs: [], spans: [], why: "The page has no text to edit" };

const SPACES = /\s+/gu;
const REFUSED = "This paragraph cannot be edited";
const COVERED = "Another edit now covers this paragraph";

/** What `act` gives for a copy of `source`. */
async function inCopy<Value>(source: PdfSource, act: (pdf: Document) => Promise<Value>): Promise<Value> {
  const pdf = await openSource(source);
  try {
    return await act(pdf);
  } finally {
    await pdf.close();
  }
}

export async function readText(source: PdfSource, index: number): Promise<PageText> {
  try {
    return await inCopy(source, async (pdf) => {
      const page = await pdf.page({ index });
      const paragraphs = (await Array.fromAsync(page.blocks())).map(({ height, text, width, x, y }) => ({
        box: { height, width, x, y },
        text,
      }));
      await refuseUnread(pdf, page);
      return paragraphs.length === 0
        ? NO_TEXT
        : { paragraphs, spans: await Array.fromAsync(page.text({ readingOrder: true })), why: null };
    });
  } catch (error) {
    return { ...NO_TEXT, why: `The text of the page cannot be read: ${plainly(error)}` };
  }
}

/** Whether the centre of `place` is in `box`. */
function isIn({ height, width, x, y }: ResizeBox, box: ResizeBox): boolean {
  const [across, down] = [x + width / 2 - box.x, y + height / 2 - box.y];
  return across >= 0 && across <= box.width && down >= 0 && down <= box.height;
}

/** How many code units of `text` are no spaces. */
function lettersIn(text: string): number {
  return text.replace(SPACES, "").length;
}

/** The spans of the paragraph `at` of a page. */
export function spansOf({ paragraphs, spans }: PageText, at: number): TextSpan[] {
  const box = paragraphs[at]?.box;
  return box ? spans.filter((span) => isIn(span, box)) : [];
}

/** The font whose look the library gives what is new in `text`: that of the first of `was` it replaces, else of the one before. */
export function fontAt(spans: readonly TextSpan[], was: string, text: string): string {
  let start = 0;
  while (start < was.length && was[start] === text[start]) {
    start += 1;
  }
  const inserts = start > 0 && text.length > was.length && text.endsWith(was.slice(start));
  let left = lettersIn(was.slice(0, start)) - (inserts ? 1 : 0);
  const found = spans.find((span) => {
    left -= lettersIn(span.text);
    return left < 0;
  });
  return plainName((found ?? spans.at(-1))?.font ?? "");
}

/** The font in `file`, which the library says it can add to a PDF. */
export async function readFont(file: File): Promise<AddedFont> {
  const library = await loadLibrary();
  const pdf = await library.Document.create();
  try {
    const { baseFont } = await (await pdf.addFont(await library.Source.fromBlob(file))).info();
    return { file: { blob: file, id: crypto.randomUUID() }, name: baseFont };
  } finally {
    await pdf.close();
  }
}

async function charactersOf(page: Page): Promise<Block[]> {
  return await Array.fromAsync(page.blocks({ unit: "Character" }));
}

/** What tells those of `blocks` whose centres are in `box` from all other. */
function keyIn(blocks: readonly Block[], box: ResizeBox): string {
  const found = blocks.filter((block) => isIn(block, box));
  return JSON.stringify(found.map(({ height, text, width, x, y }) => [text, x, y, width, height]));
}

/**
 * Has a paragraph of the page at `index` of `pdf`, which shows `characters`, say and look as `retype` does; gives whether
 * its fallback font is used.
 */
async function retypeOn(
  pdf: Document,
  index: number,
  { box, color, fallback, font, fontSize, text }: Retype,
  characters: readonly Block[],
): Promise<boolean> {
  // The library takes no place left of the page or above it.
  const area = {
    height: box.height + Math.min(box.y, 0),
    width: box.width + Math.min(box.x, 0),
    x: Math.max(box.x, 0),
    y: Math.max(box.y, 0),
  };
  if (keyIn(characters, area) !== keyIn(characters, box)) {
    throw new Error("Part of it is off the page");
  }
  if (font?.file) {
    const { Source } = await loadLibrary();
    await pdf.addFont(await Source.fromBlob(font.file.blob));
  }
  const page = await pdf.page({ index });
  const options = {
    ...area,
    text,
    ...(color !== undefined && { color }),
    ...(font !== undefined && { font: font.name }),
    ...(fontSize !== undefined && { fontSize }),
  };
  try {
    await page.editText(options);
    return false;
  } catch {
    // What fails for more than a character its font lacks fails again.
    await page.editText({ ...options, fallback: [fallback] });
    return true;
  }
}

/** What came of retyping paragraphs of a page, by their numbers. */
interface Retyped {
  /** Those with a character in their fallback font. */
  readonly fallen: ReadonlySet<number>;
  /** Why the others stay as they were. */
  readonly refused: ReadonlyMap<number, unknown>;
}

/**
 * As `retypeOn`, for all `retypes`, from the page's last paragraph up; refuses one that another has grown over, or into one
 * paragraph with, as the library then edits both.
 */
export async function retypeAll(pdf: Document, index: number, retypes: readonly Retype[]): Promise<Retyped> {
  const page = await pdf.page({ index });
  const characters = await charactersOf(page);
  const paragraphs = retypes.length > 1 ? await Array.fromAsync(page.blocks()) : [];
  const fallen = new Set<number>();
  const refused = new Map<number, unknown>();
  for (const [turn, retype] of retypes.toSorted((one, other) => other.at - one.at).entries()) {
    const { at, box } = retype;
    try {
      if (
        turn > 0 &&
        (keyIn(await Array.fromAsync(page.blocks()), box) !== keyIn(paragraphs, box) ||
          keyIn(await charactersOf(page), box) !== keyIn(characters, box))
      ) {
        throw new Error(COVERED);
      }
      if (await retypeOn(pdf, index, retype, characters)) {
        fallen.add(at);
      }
    } catch (error) {
      refused.set(at, error);
    }
  }
  return { fallen, refused };
}

/** What came of trying to retype a paragraph. */
export interface Tried {
  /** The fonts that characters went to from another. */
  readonly fonts: readonly string[];
  /** Why the library refuses it; null if it does not. */
  readonly problem: string | null;
}

/** Has the paragraph `at` of a page of `source` retyped in a copy; gives why it cannot be, null if it can. */
export async function whyFixed(
  source: PdfSource,
  index: number,
  { at, box, text }: Pick<Retype, "at" | "box" | "text">,
): Promise<string | null> {
  try {
    return await inCopy(source, async (pdf) => {
      const characters = await charactersOf(await pdf.page({ index }));
      const own = characters.filter((character) => isIn(character, box));
      if (lettersIn(own.map((character) => character.text).join("")) > lettersIn(text)) {
        return `${REFUSED}: other text overlaps it.`;
      }
      // The fallback has the letter if its own font does not.
      const retype = { at, box, fallback: "Helvetica", kind: "retype", text: `x${text}` } as const;
      await retypeOn(pdf, index, retype, characters);
      return null;
    });
  } catch (error) {
    return `${REFUSED}: ${plainly(error)}`;
  }
}

/** The first character of `retype` that no font has; undefined if the library refuses it for something else. */
async function lackedBy(
  source: PdfSource,
  index: number,
  { at, box, fallback, font, kind, text }: Retype,
): Promise<string | undefined> {
  const characters = [...text];
  async function fails(count: number): Promise<boolean> {
    const start = { at, box, fallback, kind, text: characters.slice(0, count).join(""), ...(font && { font }) };
    // One that succeeds changes the copy.
    return (await inCopy(source, async (pdf) => retypeAll(pdf, index, [start]))).refused.size > 0;
  }
  let [taken, refused] = [0, characters.length];
  if (!(await fails(refused))) {
    return;
  }
  while (refused - taken > 1) {
    const middle = Math.floor((taken + refused) / 2);
    if (await fails(middle)) {
      refused = middle;
    } else {
      taken = middle;
    }
  }
  return characters[taken];
}

/** Why the library refuses `retype` with `error`. */
async function problemWith(error: unknown, source: PdfSource, index: number, retype: Retype): Promise<string> {
  const lacked = (await failedWith(error, "Unsupported")) ? await lackedBy(source, index, retype) : undefined;
  return lacked === undefined
    ? plainly(error)
    : `The fonts do not have ${named([lacked])}: choose a font file that does`;
}

/** What comes of all `retypes` in a copy of a page of `source`, by the numbers of their paragraphs. */
export async function tryRetypes(
  source: PdfSource,
  index: number,
  retypes: readonly Retype[],
): Promise<ReadonlyMap<number, Tried>> {
  try {
    return await inCopy(source, async (pdf) => {
      const spans = await Array.fromAsync((await pdf.page({ index })).text());
      const { fallen, refused } = await retypeAll(pdf, index, retypes);
      const tried = new Map<number, Tried>();
      for (const retype of retypes) {
        const { at, box, fallback, font } = retype;
        if (refused.has(at)) {
          tried.set(at, { fonts: [], problem: await problemWith(refused.get(at), source, index, retype) });
        } else {
          const picked = font && spans.some((span) => isIn(span, box) && span.font !== font.name);
          const fonts = [...(picked ? [font.name] : []), ...(fallen.has(at) ? [fallback] : [])];
          tried.set(at, { fonts, problem: null });
        }
      }
      return tried;
    });
  } catch (error) {
    return new Map(retypes.map(({ at }) => [at, { fonts: [], problem: plainly(error) }]));
  }
}
