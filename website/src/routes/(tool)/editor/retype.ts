// The text a page has already, and what is typed in its place. Places are in points from the top-left of the page as its
// PDF displays it.
import type { ResizeBox } from "@ui-sdk/core";
import type { Document, TextSpan } from "starlightpdf";
import { openSource, type PdfSource } from "../desk/source.ts";
import { failedWith, loadLibrary, plainly } from "../library.ts";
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

/** `retypes`, of one page, from its last paragraph up: one that grows, along its line or down, meets none still to be found. */
export function upwards<Its extends Pick<Retype, "at">>(retypes: readonly Its[]): Its[] {
  return retypes.toSorted((one, other) => other.at - one.at);
}

/** Has a paragraph of the page at `index` of `pdf` say and look as `retype` does. */
export async function retypeOn(pdf: Document, index: number, retype: Retype): Promise<void> {
  const { box, color, fallback, font, fontSize, text } = retype;
  if (font?.file) {
    const { Source } = await loadLibrary();
    await pdf.addFont(await Source.fromBlob(font.file.blob));
  }
  await (await pdf.page({ index })).editText({
    ...box,
    fallback: [fallback],
    text,
    ...(color !== undefined && { color }),
    ...(font !== undefined && { font: font.name }),
    ...(fontSize !== undefined && { fontSize }),
  });
}

/** As `retypeOn`, for all `retypes`; gives why the library refuses any, by the numbers of their paragraphs. */
export async function retypeAll(
  pdf: Document,
  index: number,
  retypes: readonly Retype[],
): Promise<ReadonlyMap<number, unknown>> {
  const refused = new Map<number, unknown>();
  for (const retype of upwards(retypes)) {
    try {
      await retypeOn(pdf, index, retype);
    } catch (error) {
      refused.set(retype.at, error);
    }
  }
  return refused;
}

/** What came of trying to retype a paragraph. */
export interface Tried {
  /** The fonts in it that were not. */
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
      let others = -lettersIn(text);
      for await (const character of (await pdf.page({ index })).blocks({ unit: "Character" })) {
        others += isIn(character, box) ? lettersIn(character.text) : 0;
      }
      if (others > 0) {
        return `${REFUSED}: other text overlaps it.`;
      }
      // The fallback has the letter if its own font does not.
      await retypeOn(pdf, index, { at, box, fallback: "Helvetica", kind: "retype", text: `x${text}` });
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
    return (await inCopy(source, async (pdf) => retypeAll(pdf, index, [start]))).size > 0;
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

/** The fonts, by name, that show more of `after` than of `before`, but nothing of `before` in `box`. */
function newFonts(before: readonly TextSpan[], after: readonly TextSpan[], box: ResizeBox): string[] {
  const more = new Map<string, number>();
  for (const [spans, sign] of [[before, -1] as const, [after, 1] as const]) {
    for (const { font, text } of spans) {
      more.set(font, (more.get(font) ?? 0) + sign * lettersIn(text));
    }
  }
  const own = new Set(before.filter((span) => isIn(span, box)).map(({ font }) => font));
  return [...more].filter(([font, count]) => count > 0 && !own.has(font)).map(([font]) => plainName(font));
}

/** What comes of all `retypes` in a copy of a page of `source`, by the numbers of their paragraphs. */
export async function tryRetypes(
  source: PdfSource,
  index: number,
  retypes: readonly Retype[],
): Promise<ReadonlyMap<number, Tried>> {
  try {
    return await inCopy(source, async (pdf) => {
      const page = await pdf.page({ index });
      const tried = new Map<number, Tried>();
      let before = await Array.fromAsync(page.text());
      for (const retype of upwards(retypes)) {
        const refused = await retypeAll(pdf, index, [retype]);
        const after = await Array.fromAsync(page.text());
        tried.set(retype.at, {
          fonts: newFonts(before, after, retype.box),
          problem: refused.size > 0 ? await problemWith(refused.get(retype.at), source, index, retype) : null,
        });
        before = after;
      }
      return tried;
    });
  } catch (error) {
    return new Map(retypes.map(({ at }) => [at, { fonts: [], problem: plainly(error) }]));
  }
}
