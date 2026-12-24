// What the library does not tell of annotations, read from their objects.
import type { Page } from "starlightpdf";
import { type Answer, catalogOf, dictionaryOf, followed, has, itemsOf, type Objects, orElse } from "../../objects.ts";
import { type Dictionary, Unreadable } from "../../syntax.ts";

export interface Written {
  readonly dictionary: Dictionary;
  /** The number of its object; null if it stands in the list itself, so that nothing can refer to it. */
  readonly number: number | null;
  /** The number of the annotation it replies to (ISO 32000-2:2020, 12.5.6.2, IRT); null for none. */
  readonly to: number | "unknown" | null;
}

/** The number of what the annotation replies to; null for none, throws `Unreadable` if it cannot be told. */
export async function repliedTo(objects: Objects, { entries }: Dictionary): Promise<number | null> {
  const to = entries.get("IRT") ?? { kind: "null" };
  if (to.kind === "null") {
    return null;
  }
  const found = to.kind === "reference" ? await followed(objects, to) : null;
  if (found?.value.kind !== "dictionary") {
    throw new Unreadable();
  }
  return found.at.number;
}

async function read(objects: Objects, page: Page, count: number): Promise<Written[]> {
  const its = await dictionaryOf(objects, { ...(await page.id()), kind: "reference" });
  const all: Written[] = [];
  for (const item of await itemsOf(objects, its, "Annots")) {
    const { at, value } = item.kind === "reference" ? await followed(objects, item) : { at: null, value: item };
    // The library passes over anything else, as over streams, which it gives as dictionaries.
    if (value.kind === "dictionary") {
      const to = await orElse(repliedTo(objects, value), "unknown" as const);
      all.push({ dictionary: value, number: at?.number ?? null, to });
    }
  }
  if (all.length !== count) {
    throw new Unreadable();
  }
  return all;
}

/** The annotations on `page` as the library gives them, of which there are `count`; null if which is which is not sure. */
export async function writtenOn(objects: Objects, page: Page, count: number): Promise<readonly Written[] | null> {
  return await orElse(read(objects, page, count), null);
}

async function tags(objects: Objects): Promise<Answer> {
  return has(await catalogOf(objects), "StructTreeRoot") ? "yes" : "no";
}

/** Whether there are accessibility tags, which can refer to annotations (14.7.5.3). */
export async function isTagged(objects: Objects): Promise<Answer> {
  return await orElse(tags(objects), "unknown");
}
