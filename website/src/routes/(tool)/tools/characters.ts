const UNSEEN = /[\p{C}\p{M}\p{Z}]/u;
const HEX = 16;
const LISTED = 5;

/** `characters` as text, by their numbers those that do not show. */
export function named(characters: readonly string[]): string {
  const names = characters.map((character) =>
    UNSEEN.test(character)
      ? `U+${(character.codePointAt(0) ?? 0).toString(HEX).toUpperCase().padStart(4, "0")}`
      : `“${character}”`,
  );
  const more = names.length - LISTED;
  return more > 0 ? `${names.slice(0, LISTED).join(" ")} and ${more} more` : names.join(" ");
}

/** The characters of `text`, each once, that `takes` does not take. */
export async function refusedOf(text: string, takes: (character: string) => Promise<boolean>): Promise<string[]> {
  const refused: string[] = [];
  for (const character of new Set(text)) {
    if (!(await takes(character))) {
      refused.push(character);
    }
  }
  return refused;
}
