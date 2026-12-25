// How a line reads that the library gives in the order it reads, but its brackets as they show.

const RIGHT_TO_LEFT = /[\p{Script=Arabic}\p{Script=Hebrew}]/u;
const SPACES = /\s+/gu;
const UNSEEN = /\p{Default_Ignorable_Code_Point}/gu;
const LEFT_LETTER = /[\p{L}&&[\p{Script=Arabic}\p{Script=Hebrew}]]/gv;
const RIGHT_LETTER = /[\p{L}--[\p{Script=Arabic}\p{Script=Hebrew}]]/gv;
/** Letters that read to the left, with what is between them. */
const TO_THE_LEFT =
  /[\p{Script=Arabic}\p{Script=Hebrew}](?:[[^\p{L}]\p{Script=Arabic}\p{Script=Hebrew}]*[\p{Script=Arabic}\p{Script=Hebrew}])?/gv;
/** Letters that do not, with what is between them and numbers; or else a bracket. */
const TO_THE_RIGHT =
  /[\p{L}--[\p{Script=Arabic}\p{Script=Hebrew}]](?:[^\p{Script=Arabic}\p{Script=Hebrew}]*[[\p{L}\p{Nd}]--[\p{Script=Arabic}\p{Script=Hebrew}]])?|\p{Bidi_Mirrored}/gv;
const MIRRORED: ReadonlyMap<string, string> = new Map([
  ["(", ")"],
  [")", "("],
  ["<", ">"],
  [">", "<"],
  ["[", "]"],
  ["]", "["],
  ["{", "}"],
  ["}", "{"],
  ["«", "»"],
  ["»", "«"],
]);

export function readsLeft(text: string): boolean {
  return RIGHT_TO_LEFT.test(text);
}

/** `text` with its ligatures as letters, any spaces as one, and without what does not show, such as a soft hyphen. */
export function plain(text: string): string {
  return text.normalize("NFKC").replace(UNSEEN, "").replace(SPACES, " ").trim();
}

/** `text`, which reads to the left, with its brackets as they are typed. */
function toTheLeft(text: string): string {
  return text.replace(TO_THE_RIGHT, (found) => MIRRORED.get(found) ?? found);
}

/** `line` with its brackets as they are typed, as long; it reads to the left if most of its letters do. */
export function asTyped(line: string): string {
  const [left = 0, right = 0] = [LEFT_LETTER, RIGHT_LETTER].map((letters) => line.match(letters)?.length);
  return left > right ? toTheLeft(line) : line.replace(TO_THE_LEFT, toTheLeft);
}
