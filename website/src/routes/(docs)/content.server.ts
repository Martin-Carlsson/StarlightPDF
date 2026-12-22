import { href, type NavPage, navigation, pages } from "../../docs/navigation.ts";
import { render } from "./markdown.server.ts";
import type { DocPage, Link, Rendered, SearchEntry } from "./types.ts";
import { unmarked } from "./unmarked.server.ts";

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

const SPACES = /\s+/gu;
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

/** The path of the page's Markdown, by llmstxt.org: `/docs/index.md` for `index`, else its path plus `.md`. */
function markdownHref(slug: string): string {
  return `/docs/${slug}.md`;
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

/** The Markdown of the page at `slug`, as readers see it, or null when there is none. */
export function docMarkdown(slug: string): string | null {
  const source = sources.get(slug);
  if (source === undefined) {
    return null;
  }
  return unmarked(source);
}

/** The llms.txt of llmstxt.org: the introduction's description, then each group's pages, linking their Markdown. */
export async function llmsTxt(): Promise<string> {
  const descriptions = new Map(
    await Promise.all(
      pages.map(async (page) => {
        const { description } = await rendering(page);
        return [page.slug, description.replaceAll(SPACES, " ")] as const;
      }),
    ),
  );
  const sections = navigation.map((group) => {
    const items = group.pages.map(
      ({ slug, title }) => `- [${title}](${markdownHref(slug)}): ${descriptions.get(slug) ?? ""}`,
    );
    return `## ${group.title}\n\n${items.join("\n")}\n`;
  });
  return [`# StarlightPDF\n\n> ${descriptions.get("index") ?? ""}\n`, ...sections].join("\n");
}

/** Every page's Markdown, in the navigation's order. */
export function llmsFullTxt(): string {
  return pages.map(({ slug }) => docMarkdown(slug) ?? "").join("\n");
}
