import { pages } from "../../../../docs/navigation.ts";
import { docMarkdown } from "../../content.server.ts";

const MARKDOWN = /\.md$/u;

export const prerender = true;

export function entries(): { file: string }[] {
  return pages.map(({ slug }) => ({ file: `${slug}.md` }));
}

// The route's matcher admits only the Markdown of pages.
export function GET({ params }: { params: { file: string } }): Response {
  const found = docMarkdown(params.file.replace(MARKDOWN, ""));
  if (found === null) {
    throw new Error(`no page ${params.file}`);
  }
  return new Response(found, { headers: { "content-type": "text/markdown; charset=utf-8" } });
}
