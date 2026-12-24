// Where the words of a text go, which only the library knows.
import type { ResizeBox } from "@ui-sdk/core";
import { loadLibrary, plainly } from "../library.ts";
import { type Family, type TextLook, textOptions } from "./edits.ts";
import { boundsOf } from "./geometry.ts";

interface PlacedWord {
  readonly baseline: number;
  readonly text: string;
  readonly width: number;
  readonly x: number;
}

/** In points from the top-left of the text. */
export interface Layout {
  /** Around the words, which one too long for a line leaves it with. */
  readonly drawn: ResizeBox;
  readonly height: number;
  /** Why it cannot be drawn; null if it can. */
  readonly why: string | null;
  readonly words: readonly PlacedWord[];
}

/** How far the baseline of a line is below its top, in font sizes, as the library draws it. */
const BASELINES: Readonly<Record<Family, number>> = { Courier: 0.8, Helvetica: 0.945, Times: 0.875 };
/** More than a text is long, in points. */
const ROOM = 14_400;
const LINE_HEIGHT = 1.2;
const NOTHING: ResizeBox = { height: 0, width: 0, x: 0, y: 0 };
/** The codes of WinAnsiEncoding from the space on, as text (ISO 32000-2:2020, D.2); browsers have it under this name. */
const CODES = new TextDecoder("windows-1252").decode(Uint8Array.from({ length: 224 }, (_, index) => index + 32));
const SHOWN: ReadonlySet<string> = new Set(`\n${CODES.replace(/\p{Cc}/gu, "")}`);

/** The characters of `text`, each once, that the fonts do not have. */
export function lackingIn(text: string): string[] {
  return [...new Set(text)].filter((character) => !SHOWN.has(character));
}

/** Where the words of `look` go within `width`. */
export async function layOut(look: TextLook & { readonly text: string }, width: number): Promise<Layout> {
  const least = look.size * LINE_HEIGHT;
  const { Document } = await loadLibrary();
  const pdf = await Document.create();
  try {
    const page = await pdf.insertBlankPage({ height: ROOM, width: ROOM });
    await page.drawText(null, textOptions(look, { width, x: 0, y: 0 }));
    const words = await Array.fromAsync(page.blocks({ unit: "Word" }));
    return {
      drawn:
        words.length === 0
          ? NOTHING
          : boundsOf(words.flatMap((word) => [word, { x: word.x + word.width, y: word.y + word.height }])),
      height: Math.max(least, ...words.map((word) => word.y + least)),
      why: null,
      words: words.map(({ text, width: wide, x, y }) => ({
        baseline: y + BASELINES[look.family] * look.size,
        text,
        width: wide,
        x,
      })),
    };
  } catch (error) {
    return { drawn: NOTHING, height: least, why: plainly(error), words: [] };
  } finally {
    await pdf.close();
  }
}
