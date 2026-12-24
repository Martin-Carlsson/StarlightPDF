// How an image lies on its page.
import type { Size } from "../library.ts";

/** Points per millimetre. */
const MM = 72 / 25.4;
/** The longest side of a page in points that common viewers take (ISO 32000-1:2008, Annex C.2). */
const LONGEST = 14_400;
/** Around an image on paper. */
const MARGIN = 10 * MM;
/** Upright, in points: ISO 216 A4 and US Letter. */
const SHEETS = { a4: { height: 297 * MM, width: 210 * MM }, letter: { height: 792, width: 612 } };

/** `fit`: as large as the image. */
export type Paper = keyof typeof SHEETS | "fit";

/** The page for an image of `size` pixels, and the box on it, from its top left, that the image fills; in points. */
export function placeImage(size: Size, paper: Paper): { box: Size & { x: number; y: number }; page: Size } {
  if (paper === "fit") {
    const scale = Math.min(1, LONGEST / Math.max(size.width, size.height));
    const page = { height: size.height * scale, width: size.width * scale };
    return { box: { ...page, x: 0, y: 0 }, page };
  }
  const { height: long, width: short } = SHEETS[paper];
  const page = size.width > size.height ? { height: short, width: long } : { height: long, width: short };
  const scale = Math.min((page.width - 2 * MARGIN) / size.width, (page.height - 2 * MARGIN) / size.height);
  const [height, width] = [size.height * scale, size.width * scale];
  return { box: { height, width, x: (page.width - width) / 2, y: (page.height - height) / 2 }, page };
}

/** The margin around an image on upright `paper`, of its width. */
export function marginOf(paper: Paper): number {
  return paper === "fit" ? 0 : MARGIN / SHEETS[paper].width;
}
