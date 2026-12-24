// The library places marks in points from the top-left of the page as displayed, so its rotation and crop box are
// already in them, as they are in the page's image; see website/src/docs/concepts/coordinates.md.
import type { ResizeBox, ResizeHandle } from "@ui-sdk/core";
import type { Size } from "../library.ts";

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
/** The least shorter side of an image, in points. */
const LEAST_IMAGE = 4;
/** Around a page in its frame, in pixels. */
export const MARGIN = 12;

function within(value: number, limit: number): number {
  return Math.max(0, Math.min(value, limit));
}

/** Where a side starts and its length, drawn between `from` and `to` on a page `limit` long. */
function drawnSide(from: number, to: number, limit: number): [start: number, length: number] {
  const [start, end] = [from, within(to, limit)];
  return [Math.min(start, end, limit - LEAST), Math.max(Math.abs(end - start), LEAST)];
}

/** The box drawn from `from`, a point of a page of `size`, `by` further. */
export function drawn(from: Point, by: Point, size: Size): ResizeBox {
  const [x, width] = drawnSide(from.x, from.x + by.x, size.width);
  const [y, height] = drawnSide(from.y, from.y + by.y, size.height);
  return { height, width, x, y };
}

/** Where a side that starts at `start` starts and its length, once its start, or its `end`, is pulled `by` further; its ends never pass each other. */
function pulledSide(
  [start, length]: readonly [start: number, length: number],
  end: boolean,
  by: number,
  limit: number,
): [start: number, length: number] {
  if (end) {
    return [start, Math.max(LEAST, Math.min(length + by, limit - start))];
  }
  const moved = Math.max(0, Math.min(start + by, start + length - LEAST));
  return [moved, start + length - moved];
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
  const [x, width] = pulledSide([box.x, box.width], handle.includes("e"), by.x, size.width);
  const [y, height] = pulledSide([box.y, box.height], handle.includes("s"), by.y, size.height);
  return { height, width, x, y };
}

/** `box` on a page of `size` once its corner `handle` is `by` further along, its proportions kept. */
export function scaled(box: ResizeBox, handle: ResizeHandle, by: Point, size: Size): ResizeBox {
  const [west, north] = [handle.includes("w"), handle.includes("n")];
  const { height, width } = box;
  const wanted = Math.max((width + (west ? -by.x : by.x)) / width, (height + (north ? -by.y : by.y)) / height);
  // From the corner that stays to the sides of the page.
  const across = west ? box.x + width : size.width - box.x;
  const down = north ? box.y + height : size.height - box.y;
  const most = Math.min(across / width, down / height);
  const factor = Math.min(Math.max(wanted, LEAST_IMAGE / Math.min(width, height)), most);
  return {
    height: height * factor,
    width: width * factor,
    x: west ? box.x + width - width * factor : box.x,
    y: north ? box.y + height - height * factor : box.y,
  };
}

/** Where something `length` long starts in `room`: in its middle if it fits, else at `start` but never leaving a gap. */
function settled(start: number, length: number, room: number): number {
  return length + 2 * MARGIN <= room ? (room - length) / 2 : Math.max(room - length - MARGIN, Math.min(start, MARGIN));
}

/** Where a page of `size` pixels in a frame of `room` is when it should be at `at`. */
export function placed(at: Point, size: Size, room: Size): Point {
  return { x: settled(at.x, size.width, room.width), y: settled(at.y, size.height, room.height) };
}

const FULL_TURN = 4;

/** Where `point` of a page of `size` is once that is turned clockwise by `quarters`. */
export function turnedPoint({ x, y }: Point, { height, width }: Size, quarters: number): Point {
  let turned = { x, y };
  let across: Size = { height, width };
  for (let left = (quarters + FULL_TURN) % FULL_TURN; left > 0; left -= 1) {
    turned = { x: across.height - turned.y, y: turned.x };
    across = { height: across.width, width: across.height };
  }
  return turned;
}

/** Where `box` on a page of `size` is once that is turned clockwise by `quarters`. */
export function turnedBox(box: ResizeBox, size: Size, quarters: number): ResizeBox {
  const one = turnedPoint(box, size, quarters);
  const other = turnedPoint({ x: box.x + box.width, y: box.y + box.height }, size, quarters);
  const [x, y] = [Math.min(one.x, other.x), Math.min(one.y, other.y)];
  return { height: Math.max(one.y, other.y) - y, width: Math.max(one.x, other.x) - x, x, y };
}

/** `box` on a page of `size`, moved onto it if that is smaller, and made smaller, in proportion, if it still does not fit. */
export function fitted(box: ResizeBox, size: Size): ResizeBox {
  const scale = Math.min(1, size.width / box.width, size.height / box.height);
  const [height, width] = [box.height * scale, box.width * scale];
  return { height, width, x: within(box.x, size.width - width), y: within(box.y, size.height - height) };
}

/** What holds all of `points`. */
export function boundsOf(points: readonly Point[]): ResizeBox {
  const [across, down] = [points.map((point) => point.x), points.map((point) => point.y)];
  const [x, y] = [Math.min(...across), Math.min(...down)];
  return { height: Math.max(...down) - y, width: Math.max(...across) - x, x, y };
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
