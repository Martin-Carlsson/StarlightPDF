import { plainly } from "../../library.ts";
import { named } from "../characters.ts";
import { undrawable, widthOf } from "./stamp.ts";

/** What is known of a line that is to be drawn: what is wrong with it, or how wide it is. */
export type Known = { readonly problem: string } | { readonly width: number };

/** What is known of the line that `read` gives, with its font; null until then. */
export function known(read: () => { readonly font: string; readonly text: string }): () => Known | null {
  let found: { readonly key: string; readonly known: Known } | null = $state.raw(null);
  $effect(() => {
    const { font, text } = read();
    const key = JSON.stringify([font, text]);
    let current = true;
    look(text, font)
      .catch((error: unknown) => ({ problem: plainly(error) }))
      .then((now) => {
        if (current) {
          found = { key, known: now };
        }
      })
      .catch(reportError);
    return () => {
      current = false;
    };
  });
  return () => {
    const { font, text } = read();
    return found?.key === JSON.stringify([font, text]) ? found.known : null;
  };
}

async function look(text: string, font: string): Promise<Known> {
  const refused = await undrawable(text);
  return refused.length > 0
    ? { problem: `The fonts do not have ${named(refused)}` }
    : { width: await widthOf(text, font) };
}
