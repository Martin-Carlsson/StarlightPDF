// The text of a page, and what is found in it.
import type { Page } from "starlightpdf";
import type { Edit } from "../../editor/session.svelte.ts";
import { asTyped, plain, readsLeft } from "./reading.ts";

type Box = Edit["box"];

export interface PageText {
  /** `text` as it is compared, as long; its lines are one, as what is found may go on on the next. */
  readonly key: string;
  /** What the library says of text that it leaves out; null if it does not. */
  readonly lost: string | null;
  /** Whether some of it reads to the left. */
  readonly mixed: boolean;
  /** Its lines, as they read. */
  readonly raw: string;
  /** `text`, as long, with its brackets as they show. */
  readonly shown: string;
  /** Its words as they read, with one character between two: a space, or a line break. */
  readonly text: string;
}

/** What the library gives for a character that the font does not tell. */
const UNKNOWN = "\uFFFD";

/** Whether it has characters that cannot be read. */
export function hasUnknown({ raw }: PageText): boolean {
  return raw.includes(UNKNOWN);
}

/** Whether some of its text cannot be read. */
export function hasGaps(text: PageText): boolean {
  return text.lost !== null || hasUnknown(text);
}

/** What typing does not tell apart. */
const ALIKE: readonly (readonly [RegExp, string])[] = [
  [/[‘’]/gu, "'"],
  [/[“”]/gu, '"'],
  [/[‐‑]/gu, "-"],
  [/ς/gu, "σ"],
];
/** In characters, before what is found. */
const BEFORE = 24;
const AFTER = 80;
/** How far, of its height, a letter of an upright word may be off it. */
const EVEN = 0.01;
/** What a box may lose at a side so that it leaves the line beside it alone: more would show what it is to cover. */
const TRIMMED = 0.25;
/** In points: boxes that touch meet, for the library. */
const CLEAR = 0.01;

/** `text`, which is `plain`, as it is compared; no other letter than İ is longer in lower case. */
function keyOf(text: string): string {
  return ALIKE.reduce((key, [letters, one]) => key.replace(letters, one), text.replaceAll("İ", "i").toLowerCase());
}

/** What `typed` looks for; empty for nothing. */
export function wantedBy(typed: string): string {
  return keyOf(plain(typed));
}

/** The text of `page`; `lostOf` tells once it is read what the library left out. */
export async function textOf(page: Page, lostOf: () => Promise<string | null>): Promise<PageText> {
  const all = (await Array.fromAsync(page.blocks({ unit: "Line" }))).map((line) => line.text);
  const lines = all.map(plain).filter((line) => line !== "");
  const shown = lines.join("\n");
  const text = lines.map(asTyped).join("\n");
  return {
    key: keyOf(text).replaceAll("\n", " "),
    lost: await lostOf(),
    mixed: readsLeft(shown),
    raw: all.map(asTyped).join("\n"),
    shown,
    text,
  };
}

/** Where something is in a page's `text`. */
export interface Match {
  readonly end: number;
  readonly start: number;
}

/** Where `wanted` is in a text, each clear of the one before; it may go on on the next lines. */
export function matchesOf({ key }: PageText, wanted: string): Match[] {
  const found: Match[] = [];
  for (let start = key.indexOf(wanted); wanted !== "" && start !== -1; ) {
    const end = start + wanted.length;
    found.push({ end, start });
    start = key.indexOf(wanted, end);
  }
  return found;
}

/** What is found, with what is around it on its lines. */
export interface Snippet {
  readonly after: string;
  readonly before: string;
  readonly found: string;
}

export function snippetOf({ text }: PageText, { end, start }: Match): Snippet {
  const line = text.lastIndexOf("\n", start) + 1;
  const past = text.indexOf("\n", end);
  // From the start of a word.
  const from = start - line <= BEFORE ? line : Math.min(text.indexOf(" ", start - BEFORE) + 1 || start, start);
  return {
    after: text.slice(end, past === -1 ? undefined : past).slice(0, AFTER),
    before: `${from > line ? "…" : ""}${text.slice(from, start)}`,
    found: text.slice(start, end).replaceAll("\n", " "),
  };
}

/** A word of a page, in points from the top-left of the page as its PDF displays it. */
export interface Word extends Match {
  readonly box: Box;
}

/** The words of `page`, whose text is `text`. */
export async function wordsOf(page: Page, { shown }: PageText): Promise<Word[]> {
  const words: Word[] = [];
  let start = 0;
  for await (const { height, text, width, x, y } of page.blocks({ unit: "Word" })) {
    const word = plain(text);
    if (word === "") {
      continue;
    }
    const end = start + word.length;
    if (!shown.startsWith(word, start)) {
      throw new Error("Its words cannot be placed");
    }
    words.push({ box: { height, width, x, y }, end, start });
    start = end + 1;
  }
  return words;
}

/** Those of `words` that have something of any of `matches`, which go up. */
export function wordsAt(words: readonly Word[], matches: readonly Match[]): Word[] {
  const found: Word[] = [];
  let next = 0;
  for (const word of words) {
    while ((matches[next]?.end ?? Number.POSITIVE_INFINITY) <= word.start) {
      next += 1;
    }
    if ((matches[next]?.start ?? Number.POSITIVE_INFINITY) < word.end) {
      found.push(word);
    }
  }
  return found;
}

/** How far `one` goes over `other` along a side of both; not over 0 if they are apart. */
function overlap(start: number, length: number, otherStart: number, otherLength: number): number {
  return Math.min(start + length, otherStart + otherLength) - Math.max(start, otherStart);
}

function meet(one: Box, other: Box): boolean {
  return overlap(one.x, one.width, other.x, other.width) > 0 && overlap(one.y, one.height, other.y, other.height) > 0;
}

/** `box`, once `whole`, without the edge at its top or bottom that `other` goes over, if that is a small part of it. */
function trimmed(box: Box, other: Box, whole: Box): Box {
  const over = overlap(box.y, box.height, other.y, other.height);
  if (!meet(box, other)) {
    return box;
  }
  const above = other.y + other.height / 2 < box.y + box.height / 2;
  const top = above ? box.y + over : box.y;
  const bottom = above ? box.y + box.height : box.y + box.height - over;
  return top - whole.y <= TRIMMED * whole.height && whole.y + whole.height - bottom <= TRIMMED * whole.height
    ? { ...box, height: bottom - top, y: top }
    : box;
}

/** The boxes of the letters of `page`. */
export async function lettersOf(page: Page): Promise<Box[]> {
  const characters = await Array.fromAsync(page.blocks({ unit: "Character" }));
  return characters
    .filter(({ text }) => text.trim() !== "")
    .map(({ height, width, x, y }) => ({ height, width, x, y }));
}

/** Those of `letters` whose middle is in `box`. */
export function lettersIn(box: Box, letters: readonly Box[]): Box[] {
  return letters.filter(({ height, width, x, y }) => {
    const [across, down] = [x + width / 2 - box.x, y + height / 2 - box.y];
    return across > 0 && across < box.width && down > 0 && down < box.height;
  });
}

/** Whether all `letters`, those in `box`, are as high as it: one alone does not tell, and slanted ones are not. */
function isUpright(box: Box, letters: readonly Box[]): boolean {
  const off = EVEN * box.height;
  return (
    letters.length > 1 &&
    letters.every(({ height, y }) => Math.abs(y - box.y) <= off && Math.abs(height - box.height) <= off)
  );
}

/**
 * What to redact so that `found` goes from a page with `words` of `letters`, those of its letters that go then for sure,
 * and how many of the other words it takes something of.
 */
export function boxesOver(
  words: readonly Word[],
  found: readonly Word[],
  letters: readonly Box[],
): { boxes: Box[]; gone: Box[]; others: number } {
  const going = new Set(found);
  const others = words.filter((word) => !going.has(word)).map(({ box }) => box);
  const gone: Box[][] = [];
  const boxes = found.map(({ box: whole }) => {
    const its = lettersIn(whole, letters);
    gone.push(its);
    // What is cut off another could be a letter.
    const { height, width, x, y } = isUpright(whole, its)
      ? others.reduce((box, other) => trimmed(box, other, whole), whole)
      : whole;
    return {
      height: Math.max(height - 2 * CLEAR, CLEAR),
      width: Math.max(width - 2 * CLEAR, CLEAR),
      x: x + CLEAR,
      y: y + CLEAR,
    };
  });
  return { boxes, gone: gone.flat(), others: others.filter((other) => boxes.some((box) => meet(box, other))).length };
}
