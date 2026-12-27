// What can be put on a page, and how it looks.
import type { ResizeBox } from "@ui-sdk/core";
import type { DrawTextOptions } from "starlightpdf";
import type { ImageSource } from "../desk/source.ts";
import { boundsOf, type Point, turnedPoint, widened } from "./geometry.ts";

export type Family = "Courier" | "Helvetica" | "Times";
export type Markup = "Highlight" | "Strikeout" | "Underline";
export type Shape = "ellipse" | "line" | "pen" | "rectangle";

export interface TextLook {
  readonly align: "Center" | "End" | "Start";
  readonly bold: boolean;
  readonly color: string;
  readonly family: Family;
  readonly italic: boolean;
  /** In points. */
  readonly size: number;
}

export interface ShapeLook {
  readonly color: string;
  /** Null for none; a line has none. */
  readonly fill: string | null;
  readonly shape: Shape;
  /** Of its line, in points. */
  readonly width: number;
}

export interface MarkingLook {
  readonly color: string;
  readonly markup: Markup;
}

interface BoxContent {
  readonly kind: "box";
}

/** A page has at most one, with the same `id` always. */
interface CropContent {
  readonly kind: "crop";
}

interface ImageContent {
  readonly image: ImageSource;
  readonly kind: "image";
}

interface TextContent extends TextLook {
  readonly kind: "text";
  readonly text: string;
}

/** A font for text the page has. */
export interface AddedFont {
  /** The file it is in; null for a standard one. */
  readonly file: { readonly blob: Blob; readonly id: string } | null;
  /** The library's name of it. */
  readonly name: string;
}

/** In place of a paragraph the page has, with the same `id` always; what it does not say of its look stays. */
export interface RetypeContent {
  /** The paragraph's number on its page, from 0. */
  readonly at: number;
  readonly color?: string;
  /** The library's name of the font for typed characters that its own lacks. */
  readonly fallback: string;
  readonly font?: AddedFont;
  /** In points. */
  readonly fontSize?: number;
  readonly kind: "retype";
  readonly text: string;
}

interface ShapeContent extends ShapeLook {
  readonly kind: "shape";
  /** Of a line or a pen, in fractions of its box. */
  readonly points: readonly Point[];
}

/** On words of the page. */
interface MarkingContent extends MarkingLook {
  readonly kind: "marking";
  /** The corners of each line it is on, in fractions of its box: as its text runs, top left and right, then bottom. */
  readonly quads: readonly (readonly Point[])[];
  /** The words it is on. */
  readonly quote: string;
  /** Which words those are of the page's, the first and the last. */
  readonly range: readonly [first: number, last: number];
  readonly text: string;
}

interface NoteContent {
  readonly color: string;
  readonly kind: "note";
  readonly text: string;
}

interface LinkContent {
  /** As typed. */
  readonly address: string;
  readonly kind: "link";
  /** The `id` of the page it leads to; null for one to `address`. */
  readonly leads: string | null;
}

export type Content =
  | BoxContent
  | CropContent
  | ImageContent
  | LinkContent
  | MarkingContent
  | NoteContent
  | RetypeContent
  | ShapeContent
  | TextContent;
export type Kind = Content["kind"];

/** Where an edit is. */
interface Place {
  /** In points from the top-left of the page as displayed; a crop may start before it does, where it has one already. */
  readonly box: Pick<ResizeBox, "height" | "width" | "x" | "y">;
  readonly id: string;
  /** The `id` of its page. */
  readonly page: string;
  /** The clockwise quarter turns of what it shows, 0 to 3. */
  readonly turns: number;
}

export type Edit = Content & Place;
export type EditOf<K extends Kind> = Extract<Content, { readonly kind: K }> & Place;

/** The sides of a note, in points, which the library gives it (ISO 32000-2:2020, 12.5.6.4). */
export const NOTE = 20;
const LINE_HEIGHT = 1.2;
const CENTS = 100;
/** How far apart the points of a pen are at least, in points. */
const PEN_STEP = 1;
/** What becomes part of the page, not an annotation on it. */
const DRAWN: ReadonlySet<Kind> = new Set(["image", "shape", "text"]);
const ANNOTATIONS: ReadonlySet<Kind> = new Set(["link", "marking", "note"]);
const BOLD = /bold|black|heavy/iu;
const FIXED = /courier|mono(?!type)|consol|typewriter|fixed/iu;
const SERIF = /(?<!sans[-_ ]?)serif|times|georgia|garamond|palatino|cambria|baskerville|bodoni|schoolbook/iu;
const ITALIC = /italic|oblique/iu;
/** What the name of a font of a subset starts with (ISO 32000-2:2020, 9.9.2). */
const TAG = /^[A-Z]{6}\+/u;
const NAMES = {
  box: "Box",
  crop: "Crop",
  ellipse: "Ellipse",
  Highlight: "Highlight",
  image: "Image",
  line: "Line",
  link: "Link",
  note: "Note",
  pen: "Pen line",
  rectangle: "Rectangle",
  retype: "Text edit",
  Strikeout: "Strike out",
  text: "Text",
  Underline: "Underline",
} as const;

export function isDrawn({ kind }: { readonly kind: Kind }): boolean {
  return DRAWN.has(kind);
}

export function isAnnotation({ kind }: { readonly kind: Kind }): boolean {
  return ANNOTATIONS.has(kind);
}

/** Whether it stays where it is, on text of its page. */
export function isOnText({ kind }: { readonly kind: Kind }): boolean {
  return kind === "marking" || kind === "retype";
}

/** What `content` is called. */
export function nounOf(content: Content): string {
  return NAMES[content.kind === "shape" ? content.shape : content.kind === "marking" ? content.markup : content.kind];
}

/** What is put there by `edit`, without its place. */
export function contentOf({ box: _box, id: _id, page: _page, turns: _turns, ...content }: Edit): Content {
  return content;
}

/** Whether two copies are of the same. */
export function sameContent(one: Content, other: Content): boolean {
  const [ones, others] = [one, other].map((content) => new Map(Object.entries(content)));
  return ones?.size === others?.size && ones?.entries().every(([key, value]) => others?.get(key) === value) === true;
}

/** `points`, on a page, as fractions of a box around them, which is at least a point wide and high. */
export function boxed(points: readonly Point[], size: Pick<ResizeBox, "height" | "width">) {
  const box = widened(boundsOf(points), { size });
  return { box, fractions: points.map(({ x, y }) => ({ x: (x - box.x) / box.width, y: (y - box.y) / box.height })) };
}

/** Where fractions of `box` are on its page, once turned by `turns`. */
export function unboxed(fractions: readonly Point[], box: ResizeBox, turns: number): Point[] {
  return fractions.map((fraction) => {
    const { x, y } = turnedPoint(fraction, { height: 1, width: 1 }, turns);
    return { x: box.x + x * box.width, y: box.y + y * box.height };
  });
}

/** The points of a pen's way that matter. */
export function thinned(points: readonly Point[]): Point[] {
  const [first] = points;
  const last = points.at(-1);
  const kept = first ? [first] : [];
  for (const point of points) {
    const { x, y } = kept.at(-1) ?? point;
    if (Math.hypot(point.x - x, point.y - y) >= PEN_STEP) {
      kept.push(point);
    }
  }
  return last && kept.at(-1) !== last ? [...kept, last] : kept;
}

function written({ x, y }: Point): string {
  return `${Math.round(x * CENTS) / CENTS} ${Math.round(y * CENTS) / CENTS}`;
}

/** A smooth way through the middles between `points`. */
function smooth(points: readonly Point[]): string {
  const [first = { x: 0, y: 0 }, ...others] = points;
  const last = others.at(-1) ?? first;
  const curves = others.slice(0, -1).map((point, index) => {
    const next = others[index + 1] ?? point;
    return `Q${written(point)} ${written({ x: (point.x + next.x) / 2, y: (point.y + next.y) / 2 })}`;
  });
  return `M${written(first)}${curves.join("")}L${written(last)}`;
}

/** The way of a shape in `box`, as SVG path data. */
export function pathOf(
  { points, shape }: Pick<ShapeContent, "points" | "shape">,
  box: ResizeBox,
  turns: number,
): string {
  const { height, width, x, y } = box;
  if (shape === "rectangle") {
    const corners = [
      { x, y },
      { x: x + width, y },
      { x: x + width, y: y + height },
      { x, y: y + height },
    ];
    return `M${corners.map(written).join("L")}Z`;
  }
  if (shape === "ellipse") {
    const [west, east] = [
      { x, y: y + height / 2 },
      { x: x + width, y: y + height / 2 },
    ].map(written);
    const arc = `A${written({ x: width / 2, y: height / 2 })} 0 0 1 `;
    return `M${west}${arc}${east}${arc}${west}Z`;
  }
  return smooth(unboxed(points, box, turns));
}

/** The library's name of the font (ISO 32000-1:2008, 9.6.2.2). */
function fontOf({ bold, family, italic }: Pick<TextLook, "bold" | "family" | "italic">): string {
  const style = `${bold ? "Bold" : ""}${italic ? (family === "Times" ? "Italic" : "Oblique") : ""}`;
  return style === "" ? (family === "Times" ? "Times-Roman" : family) : `${family}-${style}`;
}

/** The standard font of `family` that is bold and italic as `name`, a font's, says. */
export function fontLike(name: string, family: Family): string {
  return fontOf({ bold: BOLD.test(name), family, italic: ITALIC.test(name) });
}

/** The name of a font of the file, without the tag of a subset. */
export function plainName(font: string): string {
  return font.replace(TAG, "");
}

/** The standard font nearest to that of the plain name `name`. */
export function nearestTo(name: string): string {
  return fontLike(name, FIXED.test(name) ? "Courier" : SERIF.test(name) ? "Times" : "Helvetica");
}

/** How the library draws the text `look`, from the top-left of `box`, wrapped in its width. */
export function textOptions(
  look: TextLook & { readonly text: string },
  { width, x, y }: Pick<ResizeBox, "width" | "x" | "y">,
): DrawTextOptions {
  const { align, color, size, text } = look;
  return { align, color, font: fontOf(look), fontSize: size, lineHeight: size * LINE_HEIGHT, text, width, x, y };
}
