import { href, type NavPage, pages } from "../../docs/navigation.ts";
import { render } from "./markdown.server.ts";
import type { DocPage, Link, Rendered, SearchEntry } from "./types.ts";

const FILE = /^\/src\/docs\/(?<slug>.+)\.md$/u;

const files = import.meta.glob<string>("/src/docs/**/*.md", { eager: true, import: "default", query: "?raw" });

const sources = new Map(
  Object.entries(files).map(([path, text]) => {
    const { slug = path } = FILE.exec(path)?.groups ?? {};
    return [slug, text] as const;
  }),
);
const unlisted = [...sources.keys()].filter((slug) => !pages.some((page) => page.slug === slug));
const missing = pages.filter(({ slug }) => !sources.has(slug)).map(({ slug }) => slug);
if (unlisted.length > 0 || missing.length > 0) {
  throw new Error(
    `src/docs/navigation.ts lists no page for ${JSON.stringify(unlisted)} and no file for ${JSON.stringify(missing)}`,
  );
}

const rendered = new Map<string, Promise<Rendered>>();

function rendering(page: NavPage): Promise<Rendered> {
  let found = rendered.get(page.slug);
  if (found === undefined) {
    const file = `src/docs/${page.slug}.md`;
    found = render(sources.get(page.slug) ?? "", file).then((result) => {
      if (result.title !== page.title) {
        throw new Error(`${file}: its # heading is "${result.title}", src/docs/navigation.ts has "${page.title}"`);
      }
      return result;
    });
    rendered.set(page.slug, found);
  }
  return found;
}

function link(page: NavPage | undefined): Link | null {
  if (page === undefined) {
    return null;
  }
  return { href: href(page.slug), title: page.title };
}

/** The page at `slug`, or null when there is none. */
export async function docPage(slug: string): Promise<DocPage | null> {
  const at = pages.findIndex((listed) => listed.slug === slug);
  const page = pages[at];
  if (page === undefined) {
    return null;
  }
  return { ...(await rendering(page)), next: link(pages[at + 1]), previous: link(pages[at - 1]) };
}

export function searchIndex(): Promise<SearchEntry[]> {
  return Promise.all(
    pages.map(async (page) => {
      const { headings } = await rendering(page);
      return {
        headings: headings.map(({ id, text }) => ({ id, text })),
        href: href(page.slug),
        title: page.title,
      };
    }),
  );
}
