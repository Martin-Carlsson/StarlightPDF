// Paper sizes, and sizes as text.
import type { Size } from "../library.ts";

/** Points per millimetre. */
export const MM = 72 / 25.4;
/** The longest side of a page in points that common viewers take (ISO 32000-1:2008, Annex C.2). */
export const LONGEST = 14_400;
/** Upright, in points: ISO 216 A4 and A3, and US Letter. */
export const PAPERS = {
  a3: { height: 420 * MM, width: 297 * MM },
  a4: { height: 297 * MM, width: 210 * MM },
  letter: { height: 792, width: 612 },
} satisfies Readonly<Record<string, Size>>;

export type PaperName = keyof typeof PAPERS;

/** The size of `paper`, on its side if `wide`. */
export function paperSize(paper: PaperName, wide: boolean): Size {
  const { height, width } = PAPERS[paper];
  return wide ? { height: width, width: height } : { height, width };
}

/** `size` in whole millimetres, or to a tenth if it is small. */
export function sizeText({ height, width }: Size): string {
  const digits = Math.min(height, width) < 10 * MM ? 1 : 0;
  const [across, down] = [width, height].map((side) => Number((side / MM).toFixed(digits)));
  return `${across} × ${down} mm`;
}
