import { pages, param, slugOf } from "../../../../docs/navigation.ts";
import { docPage } from "../../content.server.ts";
import type { DocPage } from "../../types.ts";

export function entries(): { slug: string }[] {
  return pages.map(({ slug }) => ({ slug: param(slug) }));
}

// The route's matcher admits only the slugs of pages.
export async function load({ params }: { params: { slug: string } }): Promise<DocPage> {
  const found = await docPage(slugOf(params.slug));
  if (found === null) {
    throw new Error(`no page ${params.slug}`);
  }
  return found;
}
