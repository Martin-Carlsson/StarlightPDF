import { parse_markdown_svelte } from "@mdsvex/parse";
import { CursorHTMLRenderer } from "@mdsvex/render";
import markdown from "../../../docs/index.md?raw";

export function load(): { html: string } {
  const { nodes, source } = parse_markdown_svelte(markdown);
  const renderer = new CursorHTMLRenderer();
  renderer.update(nodes, source);
  return { html: renderer.html };
}
