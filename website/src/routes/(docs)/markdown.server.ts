import { heading_slug, type NodeView, type ParsePlugin, parse_markdown_svelte } from "@mdsvex/parse";
import { Cursor } from "@mdsvex/parse/cursor";
import {
  CursorHTMLRenderer,
  escape as escapeHtml,
  type HighlightedBlock,
  K_CODE_FENCE,
  K_HEADING,
  K_PARAGRAPH,
} from "@mdsvex/render/html-cursor";
import { type ShjLanguage, type ShjToken, tokenize } from "@speed-highlight/core";
import type { Block, Heading, Rendered } from "./types.ts";

/** Fence languages: their tab label and highlighter grammar. */
const LANGUAGES: ReadonlyMap<string, readonly [label: string, grammar: ShjLanguage]> = new Map([
  ["rust", ["Rust", "rs"]],
  ["ts", ["JavaScript", "ts"]],
  ["python", ["Python", "py"]],
  ["sh", ["Shell", "bash"]],
  ["toml", ["TOML", "toml"]],
  ["json", ["JSON", "json"]],
  ["text", ["Text", "plain"]],
]);

/** Words after a checked language that ci/docs.py reads and the reader never sees. */
const MARKERS = new Set(["alone", "ignore", "no_run"]);
const CHECKED = new Set(["python", "rust", "ts"]);
const SPACES = /\s+/u;

const SUBSECTION = 3;
/** Nodes whose text a heading or the description would lose: raw HTML and Svelte. */
const RAW = new Set(["html", "html_comment", "mustache", "svelte_tag", "svelte_block", "svelte_branch"]);
/** mdsvex's name for the field. */
const TEMPLATE = "code_template";

const COPY = `<button type="button" class="copy" data-copy aria-label="Copy code"><svg viewBox="0 0 16 16" aria-hidden="true"><rect x="5.5" y="5.5" width="8" height="8" rx="1.5"/><path d="M10.5 3.5v-1a1 1 0 0 0-1-1h-6a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h1"/></svg><svg viewBox="0 0 16 16" aria-hidden="true"><path d="m3 8.5 3 3 7-7"/></svg></button>`;

async function highlight(code: string, grammar: ShjLanguage): Promise<string> {
  const parts: string[] = [];
  await tokenize(code, grammar, (text: string, token?: ShjToken) => {
    if (token === undefined) {
      parts.push(escapeHtml(text));
    } else {
      parts.push(`<span class="tk-${token}">${escapeHtml(text)}</span>`);
    }
  });
  return parts.join("");
}

function block(body: string, code: string, lang: string): HighlightedBlock {
  return {
    before: `<div class="code" data-lang="${escapeHtml(lang)}">`,
    attributes: ' tabindex="0"',
    body: `<code>${body}</code>`,
    after: `${COPY}</div>`,
    props: "",
    code,
    [TEMPLATE]: null,
    live: null,
    dropped: null,
  };
}

function isRoot(node: NodeView): boolean {
  return node.parent?.type === "root";
}

/** Whether `node` holds raw HTML or a Svelte expression. */
function raw(node: NodeView): boolean {
  for (let child = node.first_child; child !== null; child = child.next) {
    if (RAW.has(child.type) || raw(child)) {
      return true;
    }
  }
  return false;
}

interface Collected {
  readonly problems: string[];
  readonly headings: Heading[];
  readonly titles: string[];
  description: string | undefined;
}

function section(
  node: NodeView,
  text: string,
  context: { readonly id: (base: string) => string },
  found: Collected,
): void {
  const { depth } = node;
  const slug = heading_slug(text);
  if ((depth !== 2 && depth !== SUBSECTION) || !isRoot(node)) {
    found.problems.push(`"${text}": only one # heading, then ## and ### at the top level`);
  } else if (slug === "") {
    found.problems.push(`"${text}": a heading needs a letter or digit for its id`);
  } else {
    const id = context.id(slug);
    Object.assign(node.attrs, { id });
    found.headings.push({ depth, id, text });
  }
}

/** Collects the headings and the first paragraph's text; checks the page's shape. */
function collect(found: Collected): ParsePlugin {
  return {
    name: "docs",
    heading: {
      parse(node, context) {
        return () => {
          const text = node.text_content.trim();
          if (raw(node)) {
            found.problems.push(`"${text}": a heading with HTML or braces`);
          } else if (node.depth === 1) {
            found.titles.push(text);
          } else {
            section(node, text, context, found);
          }
        };
      },
    },
    paragraph: {
      parse(node) {
        return () => {
          if (isRoot(node) && found.description === undefined) {
            found.description = node.text_content.trim();
            if (raw(node)) {
              found.problems.push("the description holds HTML or braces");
            }
          }
        };
      },
    },
  };
}

/** The tag, the id and the rest of a root `h2` or `h3`. */
const HEADING = /^<h(?<depth>[23]) id="(?<id>[^"]+)">(?<inner>.*)<\/h\k<depth>>$/su;
/** The language a root code block was highlighted in. */
const FENCE_LANG = /^<div class="code" data-lang="(?<lang>[^"]*)">/u;
const PARAGRAPH = /^<p>(?<inner>.*)<\/p>$/su;

/** A section heading followed by its link, which stays out of the heading's name. */
function anchored(html: string, headings: readonly Heading[]): string {
  const { depth, id, inner } = HEADING.exec(html)?.groups ?? {};
  const text = headings.find((heading) => heading.id === id)?.text;
  if (depth === undefined || id === undefined || inner === undefined || text === undefined) {
    return html;
  }
  const label = escapeHtml(`Link to section ${text}`);
  return `<div class="heading" data-depth="${depth}"><h${depth} id="${id}">${inner}</h${depth}><a class="anchor" href="#${id}" aria-label="${label}">#</a></div>`;
}

function scrollable(html: string): string {
  return html.replaceAll("<table>", '<div class="table-scroll"><table>').replaceAll("</table>", "</table></div>");
}

interface Root {
  readonly html: string;
  readonly idx: number;
  readonly kind: number;
  readonly start: number;
  readonly end: number;
  readonly lang: string;
}

/** One block of a run of fences: a tab group, or the fence alone. */
function tabs(fences: readonly Root[]): Block[] {
  const [first, ...others] = fences;
  if (first === undefined) {
    return [];
  }
  if (others.length === 0) {
    return [{ html: first.html, key: first.idx, kind: "html" }];
  }
  return [
    {
      fences: fences.map(({ html, lang }) => ({ html, label: LANGUAGES.get(lang)?.[0] ?? lang, lang })),
      key: first.idx,
      kind: "tabs",
    },
  ];
}

function group(roots: readonly Root[], source: string): Block[] {
  const blocks: Block[] = [];
  let fences: Root[] = [];
  for (const root of roots) {
    const last = fences.at(-1);
    const joins =
      root.kind === K_CODE_FENCE &&
      root.lang !== "" &&
      last !== undefined &&
      source.slice(last.end, root.start).trim() === "" &&
      !fences.some(({ lang }) => lang === root.lang);
    if (!joins) {
      blocks.push(...tabs(fences));
      fences = [];
    }
    if (root.kind === K_CODE_FENCE && root.lang !== "") {
      fences.push(root);
    } else {
      blocks.push({ key: root.idx, kind: "html", html: root.html });
    }
  }
  blocks.push(...tabs(fences));
  return blocks;
}

/** The HTML of each fence, by its language and code; records a language with no grammar. */
async function highlightAll(fences: readonly { code: string; lang: string }[], problems: string[]) {
  const pairs = await Promise.all(
    fences.map(async ({ code, lang }) => {
      const language = LANGUAGES.get(lang);
      if (language === undefined) {
        if (lang !== "") {
          problems.push(`a fence in "${lang}", not one of ${[...LANGUAGES.keys()].join(", ")}`);
        }
        return [`${lang}\n${code}`, escapeHtml(code)] as const;
      }
      return [`${lang}\n${code}`, await highlight(code, language[1])] as const;
    }),
  );
  return new Map(pairs);
}

/** Records a fence's info string words after its language unless they are markers of a checked language. */
function markers(lang: string, meta: string, problems: string[]): void {
  const words = meta.split(SPACES).filter((word) => word !== "");
  if (words.length > 0 && (!CHECKED.has(lang) || words.some((word) => !MARKERS.has(word)))) {
    problems.push(`a fence "${lang} ${meta}": only ${[...MARKERS].join(", ")}, after ${[...CHECKED].join(", ")}`);
  }
}

/** Renders the root blocks with highlighted fences. */
async function renderRoots(markdown: string, found: Collected): Promise<{ roots: Root[]; source: string }> {
  const { nodes, source } = parse_markdown_svelte(markdown, { plugins: [collect(found)] });
  const fences: { code: string; lang: string }[] = [];
  const checked: number[] = [];
  const renderer = new CursorHTMLRenderer();
  renderer.code_braces = false;
  renderer.highlight = {
    block(code, lang, meta, start) {
      markers(lang, meta, found.problems);
      if (CHECKED.has(lang)) {
        checked.push(start);
      }
      fences.push({ code, lang });
      return null;
    },
    inline: () => null,
    warn() {
      // Plain fences have no meta props to warn of.
    },
  };
  renderer.update(nodes, source);
  const highlighted = await highlightAll(fences, found.problems);
  renderer.highlight = {
    block: (code, lang) => block(highlighted.get(`${lang}\n${code}`) ?? escapeHtml(code), code, lang),
    inline: () => null,
    warn() {
      // As above.
    },
  };
  renderer.reset();
  renderer.update(nodes, source);

  const cursor = new Cursor(nodes, source);
  const roots = renderer.blocks.map(({ html, idx }) => {
    cursor.move_to(idx);
    const { lang = "" } = FENCE_LANG.exec(html)?.groups ?? {};
    const shown = scrollable(anchored(html, found.headings));
    return { end: cursor.end, html: shown, idx, kind: cursor.kind, lang, start: cursor.start };
  });
  const top = new Set(roots.filter(({ kind }) => kind === K_CODE_FENCE).map(({ start }) => start));
  if (checked.some((start) => !top.has(start))) {
    found.problems.push("a checked fence inside another block, where ci/docs.py does not read it");
  }
  return { roots, source };
}

/** Renders a documentation page; throws, naming `file`, on a page of the wrong shape. */
export async function render(markdown: string, file: string): Promise<Rendered> {
  const found: Collected = { description: undefined, headings: [], problems: [], titles: [] };
  const { roots, source } = await renderRoots(markdown, found);
  const [heading, lead, ...rest] = roots;
  const [title, ...others] = found.titles;
  const { description, headings, problems } = found;
  if (heading?.kind !== K_HEADING || title === undefined || others.length > 0) {
    problems.push("it must start with its one # heading");
  }
  if (lead?.kind !== K_PARAGRAPH || description === undefined) {
    problems.push("a paragraph, its description, must follow the # heading");
  }
  if (problems.length > 0 || title === undefined || description === undefined || lead === undefined) {
    throw new Error(`${file}: ${problems.join("; ")}`);
  }
  const { inner = lead.html } = PARAGRAPH.exec(lead.html)?.groups ?? {};
  return { blocks: group(rest, source), description, headings, lead: inner, title };
}
