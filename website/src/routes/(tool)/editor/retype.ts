// The text a page has already, and what is typed in its place. Places are in points from the top-left of the page as its
// PDF displays it.
import type { ResizeBox } from "@ui-sdk/core";
import type { Document, TextSpan } from "starlightpdf";
import { openSource, type PdfSource } from "../desk/source.ts";
import { loadLibrary, plainly } from "../library.ts";
import type { AddedFont, RetypeContent } from "./edits.ts";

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

export async function readText(source: PdfSource, index: number): Promise<PageText> {
  try {
    const pdf = await openSource(source);
    try {
      const page = await pdf.page({ index });
      const paragraphs = (await Array.fromAsync(page.blocks())).map(({ height, text, width, x, y }) => ({
        box: { height, width, x, y },
        text,
      }));
      return paragraphs.length === 0 ? NO_TEXT : { paragraphs, spans: await Array.fromAsync(page.text()), why: null };
    } finally {
      await pdf.close();
    }
  } catch (error) {
    return { ...NO_TEXT, why: `The text of the page cannot be read: ${plainly(error)}` };
  }
}

/** The spans of the paragraph `at` of a page. */
export function spansOf({ paragraphs, spans }: PageText, at: number): TextSpan[] {
  const box = paragraphs[at]?.box;
  return spans.filter(({ height, width, x, y }) => {
    const [across, down] = [x + width / 2 - (box?.x ?? 0), y + height / 2 - (box?.y ?? 0)];
    return box !== undefined && across >= 0 && across <= box.width && down >= 0 && down <= box.height;
  });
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
  const { box, color, font, fontSize, text } = retype;
  if (font?.file) {
    const { Source } = await loadLibrary();
    await pdf.addFont(await Source.fromBlob(font.file.blob));
  }
  await (await pdf.page({ index })).editText({
    ...box,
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

/** What `retypeAll` gives for a copy of a page of `source`. */
export async function tryRetypes(
  source: PdfSource,
  index: number,
  retypes: readonly Retype[],
): Promise<ReadonlyMap<number, unknown>> {
  try {
    const pdf = await openSource(source);
    try {
      return await retypeAll(pdf, index, retypes);
    } finally {
      await pdf.close();
    }
  } catch (error) {
    return new Map(retypes.map(({ at }) => [at, error]));
  }
}
