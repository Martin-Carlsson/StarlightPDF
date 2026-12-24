// The library places marks in points from the top-left of the page as displayed, so its rotation and crop box are
// already in them, as they are in the page's image; see website/src/docs/concepts/coordinates.md.
import type { ResizeBox, ResizeHandle } from "@ui-sdk/core";
import type { Size } from "../library.ts";
import { MM } from "../parts/papers.ts";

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

/** A side of a box, by compass. */
export type Side = "e" | "n" | "s" | "w";

/** In points: twice what a drop is rounded to, so far more than arithmetic is off by, and too little to see. */
const NEAR = 1 / 512;

/** Whether two lengths or places are the same: what went through a page's matrix or was rounded is not to the last bit. */
export function near(one: number, other: number): boolean {
  return Math.abs(one - other) < NEAR;
}

export function sameSize(one: Size, other: Size): boolean {
  return near(one.height, other.height) && near(one.width, other.width);
}

export function sameBox(one: ResizeBox, other: ResizeBox): boolean {
  return sameSize(one, other) && near(one.x, other.x) && near(one.y, other.y);
}

/** The least width and height of a box, in points. */
const LEAST = 1;
/** The same of a crop, a quarter inch: about a line of text, and more than a slip of the pointer. */
export const LEAST_CROP = 18;
/** The least shorter side of an image, in points. */
const LEAST_IMAGE = 4;
/** Around a page in its frame, in pixels. */
export const MARGIN = 12;

function within(value: number, limit: number): number {
  return Math.max(0, Math.min(value, limit));
}

/** What a box keeps to: the size of its page, and the least of its own sides, if the page has that. */
interface Limits {
  readonly least?: number | undefined;
  readonly size: Size;
}

/** Where a side starts and its length, drawn between `from` and `to` on a page `limit` long. */
function drawnSide(from: number, to: number, limit: number, wanted: number): [start: number, length: number] {
  const [end, least] = [within(to, limit), Math.min(wanted, limit)];
  return [Math.min(from, end, limit - least), Math.max(Math.abs(end - from), least)];
}

/** The box drawn from `from`, a point of a page, `by` further. */
export function drawn(from: Point, by: Point, { least = LEAST, size }: Limits): ResizeBox {
  const [x, width] = drawnSide(from.x, from.x + by.x, size.width, least);
  const [y, height] = drawnSide(from.y, from.y + by.y, size.height, least);
  return { height, width, x, y };
}

/** Where a side that starts at `start` starts and its length, once its start, or its `end`, is pulled `by` further; its ends stay `least` apart, or as they were if that is less. */
function pulledSide(
  [start, length]: readonly [start: number, length: number],
  end: boolean,
  by: number,
  [wanted, limit]: readonly [least: number, limit: number],
): [start: number, length: number] {
  const least = Math.min(wanted, length);
  if (end) {
    return [start, Math.max(least, Math.min(length + by, limit - start))];
  }
  const moved = Math.max(0, Math.min(start + by, start + length - least));
  return [moved, start + length - moved];
}

/** Which way `handle` takes a side: its end, its start, or not at all. */
function sideBy(handle: ResizeHandle, end: "e" | "s", start: "n" | "w"): boolean | null {
  return handle.includes(end) || (handle.includes(start) ? false : null);
}

/** `box` on a page once its corner or side `handle`, or for `move` all of it, is `by` further. */
export function pulled(box: ResizeBox, handle: ResizeHandle, by: Point, { least = LEAST, size }: Limits): ResizeBox {
  if (handle === "move") {
    return {
      ...box,
      x: within(box.x + by.x, size.width - box.width),
      y: within(box.y + by.y, size.height - box.height),
    };
  }
  const [across, down] = [sideBy(handle, "e", "w"), sideBy(handle, "s", "n")];
  const [x, width] =
    across === null ? [box.x, box.width] : pulledSide([box.x, box.width], across, by.x, [least, size.width]);
  const [y, height] =
    down === null ? [box.y, box.height] : pulledSide([box.y, box.height], down, by.y, [least, size.height]);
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

/** `box` on a page, with each side made `least` long if it is less. */
export function widened(box: ResizeBox, { least = LEAST, size }: Limits): ResizeBox {
  const height = Math.max(box.height, Math.min(least, size.height));
  const width = Math.max(box.width, Math.min(least, size.width));
  return { height, width, x: within(box.x, size.width - width), y: within(box.y, size.height - height) };
}

/** The line that is the side `side` of `box`. */
export function sideOf({ height, width, x, y }: ResizeBox, side: Side): ResizeBox {
  return side === "e" || side === "w"
    ? { height, width: 0, x: side === "e" ? x + width : x, y }
    : { height: 0, width, x, y: side === "s" ? y + height : y };
}

/** `points` in millimetres, to a tenth. */
export function millimetres(points: number): number {
  return Number((points / MM).toFixed(1));
}

export function shifted(box: ResizeBox, { x, y }: Point): ResizeBox {
  return { ...box, x: box.x + x, y: box.y + y };
}

/** What `one` and `other` share; null if nothing. */
export function shared(one: ResizeBox, other: ResizeBox): ResizeBox | null {
  const [x, y] = [Math.max(one.x, other.x), Math.max(one.y, other.y)];
  const width = Math.min(one.x + one.width, other.x + other.width) - x;
  const height = Math.min(one.y + one.height, other.y + other.height) - y;
  return width > NEAR && height > NEAR ? { height, width, x, y } : null;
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
