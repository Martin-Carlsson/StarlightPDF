// How a line reads that shows from left to right, as the library gives it (Unicode Standard Annex 9).

const RIGHT_TO_LEFT = /[\p{Script=Arabic}\p{Script=Hebrew}]/u;
const CHARACTERS = /\P{M}\p{M}*|\p{M}+/gu;
const SEEN = /\S/u;
const SPACES = /\s+/gu;
const UNSEEN = /\p{Default_Ignorable_Code_Point}/gu;
/** What does not change direction, by a letter each: the first that fits. The rest is `O`. */
const KINDS: readonly (readonly [kind: string, characters: RegExp])[] = [
  ["R", RIGHT_TO_LEFT],
  ["L", /\p{L}/u],
  ["N", /\p{Nd}/u],
  ["S", /^[+,./:-]$/u],
  ["T", /^[#%°\p{Sc}]$/u],
];
/** In a line that reads to the left: letters that do not, with what is between them, and numbers. */
const TO_THE_RIGHT = /L(?:[^R]*[LN])?T*|(?<!T)T*N(?:S?N)*T*/gu;
/** In a line that reads to the right. */
const TO_THE_LEFT = /R(?:[^L]*R)?/gu;
const MIRRORED: Readonly<Record<string, string>> = {
  "(": ")",
  ")": "(",
  "<": ">",
  ">": "<",
  "[": "]",
  "]": "[",
  "{": "}",
  "}": "{",
  "«": "»",
  "»": "«",
};

/** A character with its marks, as it reads. */
export interface Piece {
  /** Where it is in the line as it shows. */
  readonly at: number;
  readonly kind: string;
  readonly text: string;
}

export function readsLeft(text: string): boolean {
  return RIGHT_TO_LEFT.test(text);
}

/** `text` with its ligatures as letters, any spaces as one, and without what does not show, such as a soft hyphen. */
export function plain(text: string): string {
  return text.normalize("NFKC").replace(UNSEEN, "").replace(SPACES, " ").trim();
}

/** The characters of `line`, `plain` if so. */
export function piecesOf(line: string, plainly: boolean): Piece[] {
  let [at, last] = [0, " "];
  return (line.match(CHARACTERS) ?? []).flatMap((character) => {
    const text = plainly && SEEN.test(character) ? plain(character) : character.replace(SPACES, " ");
    if (text === "" || (plainly && text === " " && last === " ")) {
      return [];
    }
    const piece = { at, kind: KINDS.find(([, characters]) => characters.test(text))?.[0] ?? "O", text };
    at += text.length;
    last = text;
    return [piece];
  });
}

interface Run {
  readonly found: boolean;
  readonly run: readonly Piece[];
}

function oneByOne(pieces: readonly Piece[]): Run[] {
  return pieces.map((piece) => ({ found: false, run: [piece] }));
}

/** `pieces` in turns: those that `turns` finds, of their kinds, and one by one the others. */
function split(pieces: readonly Piece[], turns: RegExp): Run[] {
  const runs: Run[][] = [];
  let next = 0;
  for (const { 0: kinds, index } of pieces
    .map(({ kind }) => kind)
    .join("")
    .matchAll(turns)) {
    runs.push(oneByOne(pieces.slice(next, index)));
    next = index + kinds.length;
    runs.push([{ found: true, run: pieces.slice(index, next) }]);
  }
  return [...runs, oneByOne(pieces.slice(next))].flat();
}

/** `pieces` of a line that reads to the left. */
function toTheLeft(pieces: readonly Piece[]): Piece[] {
  return split(pieces, TO_THE_RIGHT)
    .toReversed()
    .flatMap(({ found, run }) =>
      found ? run : run.map((piece) => ({ ...piece, text: MIRRORED[piece.text] ?? piece.text })),
    );
}

/** `pieces` of a line that reads to the right but for some of it. */
function toTheRight(pieces: readonly Piece[]): Piece[] {
  return split(pieces, TO_THE_LEFT).flatMap(({ found, run }) => (found ? toTheLeft(run) : run));
}

/** `pieces` of a line as it reads: `likely`, to the left if at least as many of its letters do, or else the other way. */
export function inOrder(pieces: readonly Piece[], likely: boolean): Piece[] {
  const [left, right] = ["R", "L"].map((wanted) => pieces.filter(({ kind }) => kind === wanted).length);
  return (left ?? 0) >= (right ?? 0) === likely ? toTheLeft(pieces) : toTheRight(pieces);
}

/** `line` as it likely reads. */
export function asRead(line: string): string {
  return readsLeft(line)
    ? inOrder(piecesOf(line, false), true)
        .map(({ text }) => text)
        .join("")
    : line;
}
