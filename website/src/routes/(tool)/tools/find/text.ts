// The text of a page, and what is found in it.
import type { Page } from "starlightpdf";
import type { Edit } from "../../editor/session.svelte.ts";
import { asRead, inOrder, type Piece, piecesOf, plain, readsLeft } from "./reading.ts";

type Box = Edit["box"];

/** A way the lines of a page may read. */
interface Reading {
  /** Where each character of `text` is in the page's `shown`; null if at the same place. */
  readonly at: readonly number[] | null;
  /** `text` as it is compared, as long; its lines are one if what is found may go on on the next. */
  readonly key: string;
  readonly text: string;
}

export interface PageText {
  /** What the library says of text that it leaves out; null if it does not. */
  readonly lost: string | null;
  /** Its lines, as they read. */
  readonly raw: string;
  /** Two where some of it reads to the left, as how a line reads that is mixed does not follow from how it shows. */
  readonly readings: readonly Reading[];
  /** Its words as they show, from left to right, with one character between two: a space, or a line break. */
  readonly shown: string;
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

/** Whether some of it reads to the left. */
export function isMixed({ readings }: PageText): boolean {
  return readings.length > 1;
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

function readingOf(text: string, at: readonly number[] | null = null, across = true): Reading {
  const key = keyOf(text);
  return { at, key: across ? key.replaceAll("\n", " ") : key, text };
}

/** Where each character of `pieces` is, of a line that starts at `start`. */
function placesOf(pieces: readonly Piece[], start: number): number[] {
  return pieces.flatMap(({ at, text }) => Array.from({ length: text.length }, (_, index) => start + at + index));
}

/** The pieces of `line`: of itself, so that its ligatures stay in order, if that comes to the same text. */
function plainPiecesOf(line: string): Piece[] {
  const whole = plain(line);
  const pieces = piecesOf(line, true);
  return pieces.map(({ text }) => text).join("") === whole ? pieces : piecesOf(whole, true);
}

/** How `lines` read, as is `likely` or not where some of one reads to the left; if not, none goes on on the next. */
function readAs(lines: readonly string[], likely: boolean): Reading {
  const at: number[][] = [];
  const texts: string[] = [];
  let start = 0;
  for (const line of lines) {
    const whole = plain(line);
    const pieces = readsLeft(whole) ? inOrder(plainPiecesOf(line), likely) : [{ at: 0, kind: "L", text: whole }];
    texts.push(pieces.map(({ text }) => text).join(""));
    // The last is the line break.
    at.push(placesOf(pieces, start), [start + whole.length]);
    start += whole.length + 1;
  }
  return readingOf(texts.join("\n"), at.flat(), likely);
}

/** The text of `page`; `lostOf` tells once it is read what the library left out. */
export async function textOf(page: Page, lostOf: () => Promise<string | null>): Promise<PageText> {
  const all = (await Array.fromAsync(page.blocks({ unit: "Line" }))).map(({ text }) => text);
  const lines = all.map((line) => line.trim()).filter((line) => plain(line) !== "");
  const shown = lines.map(plain).join("\n");
  return {
    lost: await lostOf(),
    raw: all.map(asRead).join("\n"),
    readings: readsLeft(shown) ? [readAs(lines, true), readAs(lines, false)] : [readingOf(shown)],
    shown,
  };
}

/** Where something starts and ends in a text's `shown`. */
interface Part {
  readonly end: number;
  readonly start: number;
}

/** What is found once. */
export interface Match {
  readonly end: number;
  /** Unique in its page; without spaces. */
  readonly id: string;
  /** Where it is in the text's `shown`, from its start on: more than one on several lines. */
  readonly parts: readonly Part[];
  /** In which it goes from `start` to `end`. */
  readonly reading: Reading;
  readonly start: number;
}

/** Where `reading` has what is from `start` to `end` in it, line breaks aside. */
function partsOf({ at, text }: Reading, start: number, end: number): Part[] {
  const places = Array.from({ length: end - start }, (_, index) => start + index)
    .filter((index) => text[index] !== "\n")
    .map((index) => at?.[index] ?? index)
    .toSorted((one, other) => one - other);
  const parts: { end: number; start: number }[] = [];
  for (const place of places) {
    const last = parts.at(-1);
    if (last?.end === place) {
      last.end += 1;
    } else {
      parts.push({ end: place + 1, start: place });
    }
  }
  return parts;
}

/** Where `wanted` is in a text, each clear of the one before; it may go on on the next lines. */
export function matchesOf({ readings }: PageText, wanted: string): Match[] {
  const found = new Map<string, Match>();
  for (const reading of readings) {
    for (let start = reading.key.indexOf(wanted); wanted !== "" && start !== -1; ) {
      const end = start + wanted.length;
      const parts = partsOf(reading, start, end);
      const id = parts.map((part) => `${part.start}-${part.end}`).join();
      if (!found.has(id)) {
        found.set(id, { end, id, parts, reading, start });
      }
      start = reading.key.indexOf(wanted, end);
    }
  }
  return [...found.values()].toSorted((one, other) => (one.parts[0]?.start ?? 0) - (other.parts[0]?.start ?? 0));
}

/** What is found, with what is around it on its lines. */
export interface Snippet {
  readonly after: string;
  readonly before: string;
  readonly found: string;
}

export function snippetOf({ end, reading: { text }, start }: Match): Snippet {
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
export interface Word extends Part {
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

/** Those of `words` that have something of any of `matches`. */
export function wordsAt(words: readonly Word[], matches: readonly Match[]): Word[] {
  const parts = matches.flatMap((match) => match.parts).toSorted((one, other) => one.start - other.start);
  const found: Word[] = [];
  let next = 0;
  for (const word of words) {
    while ((parts[next]?.end ?? Number.POSITIVE_INFINITY) <= word.start) {
      next += 1;
    }
    if ((parts[next]?.start ?? Number.POSITIVE_INFINITY) < word.end) {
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
