import { pages, param } from "./docs/navigation.ts";

const PARAMS: ReadonlySet<string> = new Set(pages.map(({ slug }) => param(slug)));
const FILES: ReadonlySet<string> = new Set(pages.map(({ slug }) => `${slug}.md`));

interface Result {
  readonly value?: string;
  readonly issues?: readonly { readonly message: string }[];
}

/** A matcher admitting the strings of `admitted`. */
function matcher(admitted: ReadonlySet<string>) {
  return {
    "~standard": {
      validate(value: unknown): Result {
        if (typeof value === "string" && admitted.has(value)) {
          return { value };
        }
        return { issues: [{ message: "No such page" }] };
      },
      vendor: "starlightpdf",
      version: 1,
    },
  } as const;
}

/**
 * Route matchers, as Standard Schemas; `doc` matches the slug of a documentation page and `markdown` the name of its
 * Markdown, so any other is a 404.
 */
export const params = { doc: matcher(PARAMS), markdown: matcher(FILES) } as const;
