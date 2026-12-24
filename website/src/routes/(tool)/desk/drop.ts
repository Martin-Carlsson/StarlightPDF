// Where something dragged over the desk would land, by the trays and pages on screen.
import type { Place } from "./desk.svelte.ts";

/** The share of a tray's height, at its top and its bottom, where another goes between and not into it. */
const RIM = 0.25;

export type Drop =
  /** Another tray's pages, at the end of `file`. */
  | { readonly file: string; readonly kind: "append" }
  /** Pages in a new file. */
  | { readonly kind: "new" }
  /** A tray before the file `before`, or at the end. */
  | { readonly before: string | null; readonly kind: "order" }
  /** Pages in a file; `end` if over the slot after its last, `after` the page they are beside if that ends a row. */
  | { readonly after: string | null; readonly end: boolean; readonly kind: "pages"; readonly place: Place };

export interface Point {
  readonly x: number;
  readonly y: number;
}

function trayAt({ x, y }: Point): HTMLElement | null {
  return document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-file]") ?? null;
}

function trays(): HTMLElement[] {
  return [...document.querySelectorAll<HTMLElement>("[data-file]")];
}

/** Whether the pages of `file` can neither go nor come. */
function isShut(file: string): boolean {
  return trays().some(({ dataset }) => dataset["file"] === file && dataset["shut"] !== undefined);
}

/** Whether files at `point` are over a file that cannot take any. */
export function shutAt(point: Point): string | null {
  const tray = trayAt(point);
  return (tray?.dataset["shut"] !== undefined && tray.dataset["file"]) || null;
}

/** Whether `point` is over the desk, below its last tray. */
function isBelow({ x, y }: Point): boolean {
  const over = document.elementFromPoint(x, y);
  return (
    over !== null &&
    over.closest(".console, .masthead") === null &&
    y > (trays().at(-1)?.getBoundingClientRect().bottom ?? 0)
  );
}

/**
 * The page of `tray` that something at `point` goes before: the first on its row whose middle is not passed, else the
 * first of the next row, and then the one that it goes `after`.
 */
function placeAt(tray: HTMLElement, { x, y }: Point): { after: string | null; before: string | null } {
  const pages = [...tray.querySelectorAll<HTMLElement>("[data-page]")];
  const boxes = pages.map((page) => page.getBoundingClientRect());
  const row = boxes.findLast(({ top }) => top <= y)?.top ?? boxes[0]?.top ?? 0;
  const index = boxes.findIndex(({ left, top, width }) => top > row || (top === row && x < left + width / 2));
  const ends = (boxes[index]?.top ?? row) > row;
  return {
    after: (ends && pages[index - 1]?.dataset["page"]) || null,
    before: pages[index]?.dataset["page"] ?? null,
  };
}

/** Where pages dropped at `point` go. */
export function pageDrop(point: Point): Drop | null {
  const tray = trayAt(point);
  const file = tray?.dataset["file"];
  if (tray === null || file === undefined) {
    return isBelow(point) ? { kind: "new" } : null;
  }
  if (isShut(file)) {
    return null;
  }
  const over = document.elementFromPoint(point.x, point.y);
  const end = Boolean(over?.closest("[data-end]"));
  const { after, before } = over?.closest("[data-pages]") ? placeAt(tray, point) : { after: null, before: null };
  return { after, end, kind: "pages", place: { before, file } };
}

/** Where the tray of the file `moving`, dropped at `point`, goes. */
export function trayDrop(point: Point, moving: string): Drop | null {
  const tray = trayAt(point);
  const file = tray?.dataset["file"];
  if (tray === null || file === undefined) {
    return isBelow(point) ? { before: null, kind: "order" } : null;
  }
  if (file === moving) {
    return null;
  }
  const { height, top } = tray.getBoundingClientRect();
  const at = (point.y - top) / height;
  const rim = isShut(file) || isShut(moving) ? 0.5 : RIM;
  if (at < rim) {
    return { before: file, kind: "order" };
  }
  const all = trays();
  return at >= 1 - rim
    ? { before: all[all.indexOf(tray) + 1]?.dataset["file"] ?? null, kind: "order" }
    : { file, kind: "append" };
}
