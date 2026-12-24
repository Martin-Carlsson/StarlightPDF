// How many pixels the image of a page has.
import { type PageRef, sizeOf } from "../../desk/file.ts";
import { placeImage } from "../../desk/place.ts";
import type { Size } from "../../library.ts";

/** Points per inch (ISO 32000-2:2020, 8.3.2.3). */
const POINTS = 72;
/** The most pixels a side of a JPEG has (ITU-T T.81, B.2.2). */
const SIDE = 65_535;
/** Somewhat fewer than what the library draws, whatever is on the page. */
const PIXELS = 600_000_000;

export interface Scale {
  /** Whether a page of an image gets the pixels of the image, at any resolution. */
  readonly original: boolean;
  /** Pixels per inch. */
  readonly resolution: number;
}

export function isImage({ source }: PageRef): boolean {
  return source.kind === "image";
}

/** The pixels of the longer side of `page`, whose image has as many as it had; null for one that is no image. */
export function ownSide(page: PageRef): number | null {
  const [image] = page.source.sizes;
  if (!(isImage(page) && image)) {
    return null;
  }
  const { box, page: sheet } = placeImage(image, page.paper);
  return Math.max(1, Math.round((Math.max(sheet.height, sheet.width) * image.width) / box.width));
}

export function pixelsOf(page: PageRef, { original, resolution }: Scale): Size {
  const { height, width } = sizeOf(page);
  const side = original ? ownSide(page) : null;
  const scale = side === null ? resolution / POINTS : side / Math.max(height, width);
  return { height: Math.max(1, Math.round(height * scale)), width: Math.max(1, Math.round(width * scale)) };
}

export function isTooLarge({ height, width }: Size): boolean {
  return Math.max(height, width) > SIDE || height * width > PIXELS;
}

/** `size` as text. */
export function sizeText({ height, width }: Size): string {
  return `${width} × ${height} pixels`;
}

/** The sizes of the images of `pages`, as text: from the smallest to the largest. */
export function sizesText(pages: readonly PageRef[], scale: Scale): string {
  const sizes = pages
    .map((page) => pixelsOf(page, scale))
    .sort((one, other) => one.height * one.width - other.height * other.width);
  const [first, last] = [sizes[0], sizes.at(-1)].map((size) => (size ? sizeText(size) : ""));
  return first === last ? (first ?? "") : `${first?.replace(" pixels", "")} to ${last}`;
}
