// The library places marks in points from the top-left of the page as displayed, so its rotation and crop box are
// already in them, as they are in the page's image; see website/src/docs/concepts/coordinates.md.
import type { ResizeBox, ResizeHandle } from "@ui-sdk/core";
import type { Size } from "../../library.ts";

export interface Point {
  readonly x: number;
  readonly y: number;
}

/** The point of a page of `size`, shown to fill `frame`, that is at `at` in the window. */
export function pointOn(frame: DOMRectReadOnly, size: Size, at: Point): Point {
  return {
    x: ((at.x - frame.left) * size.width) / frame.width,
    y: ((at.y - frame.top) * size.height) / frame.height,
  };
}

/** The least width and height of a box, in points. */
const LEAST = 1;

function within(value: number, limit: number): number {
  return Math.max(0, Math.min(value, limit));
}

/** Where a side starts and its length, between its `fixed` end and the one pulled to `free`, on a page `limit` long. */
function sideOf(fixed: number, free: number, limit: number): [start: number, length: number] {
  const end = within(free, limit);
  return [Math.min(end, fixed, limit - LEAST), Math.max(Math.abs(end - fixed), LEAST)];
}

/** `box` on a page of `size` once its corner `handle`, or for `move` all of it, is `by` further. */
export function pulled(box: ResizeBox, handle: ResizeHandle, by: Point, size: Size): ResizeBox {
  if (handle === "move") {
    return {
      ...box,
      x: within(box.x + by.x, size.width - box.width),
      y: within(box.y + by.y, size.height - box.height),
    };
  }
  const [right, bottom] = [box.x + box.width, box.y + box.height];
  const [x, width] = handle.includes("w")
    ? sideOf(right, box.x + by.x, size.width)
    : sideOf(box.x, right + by.x, size.width);
  const [y, height] = handle.includes("n")
    ? sideOf(bottom, box.y + by.y, size.height)
    : sideOf(box.y, bottom + by.y, size.height);
  return { height, width, x, y };
}

/** Whether the way from `first` over `second` to `third` turns to the one side a hull does. */
function turns(first: Point | undefined, second: Point | undefined, third: Point): boolean {
  return (
    first !== undefined &&
    second !== undefined &&
    (second.x - first.x) * (third.y - first.y) > (second.y - first.y) * (third.x - first.x)
  );
}

/** The convex hull of `points`; fewer than three points if they are all on one line. */
export function hull(points: readonly Point[]): Point[] {
  const sorted = points.toSorted((one, other) => one.x - other.x || one.y - other.y);
  return [sorted, sorted.toReversed()].flatMap((way) => {
    const side: Point[] = [];
    for (const point of way) {
      while (side.length > 1 && !turns(side.at(-2), side.at(-1), point)) {
        side.pop();
      }
      side.push(point);
    }
    return side.slice(0, -1);
  });
}
