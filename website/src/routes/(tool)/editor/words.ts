// The words of a page, for marking them. Places are in points from the top-left of the page as its PDF displays it.
import type { ResizeBox } from "@ui-sdk/core";
import { openSource, type PdfSource } from "../desk/source.ts";
import { plainly, refuseUnread } from "../library.ts";
import { boundsOf, type Point, shared } from "./geometry.ts";

interface Word extends ResizeBox {
  readonly text: string;
  /** The clockwise quarter turns of the way it runs, 0 to 3. */
  readonly turns: number;
}

export interface PageWords {
  /** Why there are none; null if there are. */
  readonly why: string | null;
  /** In reading order. */
  readonly words: readonly Word[];
}

/** How much further away something above or below a word is than beside it. */
const ACROSS = 4;
/** How far beside a word a drag may be, in points. */
const REACH = 3;
/** Of a page without any. */
export const NO_WORDS: PageWords = { why: "The page has no text to mark", words: [] };

function middleOf({ height, width, x, y }: ResizeBox): Point {
  return { x: x + width / 2, y: y + height / 2 };
}

/** How far apart two boxes are. */
function gap(one: ResizeBox, other: ResizeBox): number {
  const across = Math.max(one.x - other.x - other.width, other.x - one.x - one.width, 0);
  return Math.hypot(across, Math.max(one.y - other.y - other.height, other.y - one.y - one.height, 0));
}

/** The turns of a word, by where its first and its last letter are; null if it has but one. */
function turnsBy(letters: readonly Point[]): number | null {
  const [first, last] = [letters[0], letters.at(-1)];
  if (!(first && last) || first === last) {
    return null;
  }
  const [across, down] = [last.x - first.x, last.y - first.y];
  return Math.abs(across) >= Math.abs(down) ? (across < 0 ? 2 : 0) : down > 0 ? 1 : 3;
}

/** `words` with their turns: of one of a single letter those of the nearest that has more. */
function turned(words: readonly Omit<Word, "turns">[], characters: readonly Omit<Word, "turns">[]): Word[] {
  const letters = characters.filter(({ text }) => text.trim() !== "").map(middleOf);
  const found = words.map((word) => ({
    turns: turnsBy(
      letters.filter(({ x, y }) => x >= word.x && x <= word.x + word.width && y >= word.y && y <= word.y + word.height),
    ),
    word,
  }));
  const known = found.flatMap(({ turns, word }) => (turns === null ? [] : [{ turns, word }]));
  return found.map(({ turns, word }) => {
    const { height, text, width, x, y } = word;
    const gaps = turns === null ? known.map((other) => gap(word, other.word)) : [];
    return { height, text, turns: turns ?? known[gaps.indexOf(Math.min(...gaps))]?.turns ?? 0, width, x, y };
  });
}

export async function readWords(source: PdfSource, index: number): Promise<PageWords> {
  try {
    const pdf = await openSource(source);
    try {
      const page = await pdf.page({ index });
      const words = await Array.fromAsync(page.blocks({ unit: "Word" }));
      await refuseUnread(pdf, page);
      return words.length === 0
        ? NO_WORDS
        : { why: null, words: turned(words, await Array.fromAsync(page.blocks({ unit: "Character" }))) };
    } finally {
      await pdf.close();
    }
  } catch (error) {
    return { why: `The text of the page cannot be read: ${plainly(error)}`, words: [] };
  }
}

/** Whether `word` runs up or down its page. */
function isUpright({ turns }: Word): boolean {
  return turns % 2 === 1;
}

function distance(word: Word, { x, y }: Point): number {
  const across = Math.max(word.x - x, x - word.x - word.width, 0);
  const down = Math.max(word.y - y, y - word.y - word.height, 0);
  return isUpright(word) ? Math.hypot(ACROSS * across, down) : Math.hypot(across, ACROSS * down);
}

/** The index of the word nearest to `point`. */
function nearest(words: readonly Word[], point: Point): number {
  const distances = words.map((word) => distance(word, point));
  return distances.indexOf(Math.min(...distances));
}

/** The first and last of the words from `from` to `to`; null if none is near what is between. */
export function rangeOf(words: readonly Word[], from: Point, to: Point): [first: number, last: number] | null {
  if (words.length === 0) {
    return null;
  }
  const [one, other] = [nearest(words, from), nearest(words, to)];
  const [first, last] = [Math.min(one, other), Math.max(one, other)];
  const { height, width, x, y } = boundsOf([from, to]);
  const area = { height: height + 2 * REACH, width: width + 2 * REACH, x: x - REACH, y: y - REACH };
  return words.slice(first, last + 1).some((word) => shared(word, area) !== null) ? [first, last] : null;
}

/** Whether `next` is on the line of `word`. */
function follows(word: Word, next: Word): boolean {
  if (word.turns !== next.turns) {
    return false;
  }
  if (isUpright(word)) {
    const over = Math.min(word.x + word.width, next.x + next.width) - Math.max(word.x, next.x);
    return 2 * over > Math.min(word.width, next.width);
  }
  const over = Math.min(word.y + word.height, next.y + next.height) - Math.max(word.y, next.y);
  return 2 * over > Math.min(word.height, next.height);
}

/** The corners of `line`, as its text runs: top left and right, then bottom left and right. */
function cornersOf(line: readonly Word[]): Point[] {
  const { height, width, x, y } = boundsOf(
    line.flatMap((word) => [word, { x: word.x + word.width, y: word.y + word.height }]),
  );
  // Clockwise from the top left.
  const corners = [
    { x, y },
    { x: x + width, y },
    { x: x + width, y: y + height },
    { x, y: y + height },
  ];
  const turns = line[0]?.turns ?? 0;
  return [0, 1, 3, 2].flatMap((corner) => corners[(corner + turns) % corners.length] ?? []);
}

/** What marks the words from `first` to `last`: the corners of each line, and their text. */
export function markedIn(
  words: readonly Word[],
  [first, last]: readonly [first: number, last: number],
): { readonly quads: readonly Point[][]; readonly quote: string } {
  const lines: Word[][] = [];
  const found = words.slice(first, last + 1);
  for (const word of found) {
    const line = lines.at(-1);
    const before = line?.at(-1);
    if (line && before && follows(before, word)) {
      line.push(word);
    } else {
      lines.push([word]);
    }
  }
  return { quads: lines.map(cornersOf), quote: found.map(({ text }) => text).join(" ") };
}
