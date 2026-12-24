// Finds the names of files in a line of the display, so that they are what gets shorter, not what it says of them.
import { desk } from "../desk/desk.svelte.ts";

interface Part {
  readonly name: boolean;
  readonly text: string;
}

/** What is saved, whose name no file on the page has. */
const SAVED = /(?<=^Saved |: )[^:]+?\.(?:jpg|pdf|png|zip)(?=,)/u;

/** Also of files that are gone, as a line may tell just that. */
const seen = new Set<string>();

function namesIn(text: string): string[] {
  for (const { name } of [...desk.files, ...desk.opening]) {
    seen.add(name);
  }
  const saved = SAVED.exec(text)?.[0];
  // The longest first, as a name may have another in it.
  return [...seen, ...(saved === undefined ? [] : [saved])].toSorted((one, other) => other.length - one.length);
}

/** `text`, in order. */
export function partsOf(text: string): Part[] {
  let parts: Part[] = [{ name: false, text }];
  for (const name of namesIn(text)) {
    parts = parts.flatMap((part) =>
      part.name
        ? [part]
        : part.text
            .split(name)
            .flatMap((words, index) => [
              ...(index > 0 ? [{ name: true, text: name }] : []),
              ...(words === "" ? [] : [{ name: false, text: words }]),
            ]),
    );
  }
  return parts;
}
