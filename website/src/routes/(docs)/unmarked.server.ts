import { parse_markdown_svelte } from "@mdsvex/parse";

/** mdsvex's name for the node. */
const FENCE = "code_fence";
const SPACES = /\s+/u;

/** Words after a checked language that ci/docs.py reads and the reader never sees. */
export const MARKERS: ReadonlySet<string> = new Set(["alone", "no_run"]);

/** `markdown` without the markers in its fences' info strings. */
export function unmarked(markdown: string): string {
  const fences: (readonly [start: number, info: string])[] = [];
  const { source } = parse_markdown_svelte(markdown, {
    plugins: [
      {
        name: "markers",
        [FENCE]: {
          parse(node) {
            const { info = "", position } = node;
            if (position !== undefined) {
              fences.push([position.start.offset, info]);
            }
          },
        },
      },
    ],
  });
  return fences.reduceRight((text, [start, info]) => {
    const at = source.indexOf(info, start);
    const kept = info
      .split(SPACES)
      .filter((word) => !MARKERS.has(word))
      .join(" ");
    return `${text.slice(0, at)}${kept}${text.slice(at + info.length)}`;
  }, source);
}
