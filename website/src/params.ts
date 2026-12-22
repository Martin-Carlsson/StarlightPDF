import { pages, param } from "./docs/navigation.ts";

const PARAMS: ReadonlySet<string> = new Set(pages.map(({ slug }) => param(slug)));

interface Result {
  readonly value?: string;
  readonly issues?: readonly { readonly message: string }[];
}

function validate(value: unknown): Result {
  if (typeof value === "string" && PARAMS.has(value)) {
    return { value };
  }
  return { issues: [{ message: "No such page" }] };
}

/** Route matchers, as Standard Schemas; `doc` matches the slug of a documentation page, so any other is a 404. */
export const params = {
  doc: { "~standard": { validate, vendor: "starlightpdf", version: 1 } },
} as const;
