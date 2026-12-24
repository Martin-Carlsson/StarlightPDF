// Annotations and those that belong to them, which go together.
import type { Annotation, Document } from "starlightpdf";
import { loadLibrary } from "../../library.ts";
import { type Answer, orElse, writtenAs } from "../../objects.ts";
import { referencesIn } from "../../syntax.ts";
import { isTagged, type Written } from "./written.ts";

/** How many objects are searched for traces at most. */
const MOST = 20_000;

export interface Threaded {
  readonly annotation: Annotation;
  /** Null if which it is is not known. */
  readonly written: Written | null;
}

/** What came of removing annotations. */
export interface Removed {
  /** How many went, with those that belong to them. */
  readonly count: number;
  /** How many could not be removed. */
  readonly kept: number;
  /** Whether something in the file may still refer to them, and so keep their text, or may be a reply to them. */
  readonly traced: boolean;
}

type Own = Pick<Threaded, "written">;

/** `found`, by the number of what they reply to. */
export function repliesOf<T extends Own>(found: readonly T[]): ReadonlyMap<number | string | null, readonly T[]> {
  return Map.groupBy(found, ({ written }) => written?.to ?? null);
}

/** `gone` and all on their page that belong to them, directly or not. */
export function threadOf<T extends Own>(
  gone: readonly T[],
  replies: ReadonlyMap<number | string | null, readonly T[]>,
): Set<T> {
  const thread = new Set(gone);
  // It grows meanwhile.
  for (const { written } of thread) {
    for (const reply of written === null || written.number === null ? [] : (replies.get(written.number) ?? [])) {
      thread.add(reply);
    }
  }
  return thread;
}

/** Tells of an annotation whether its replies on its page are surely all, by what each of all `pages` has. */
export function surelyAll(pages: readonly (readonly Written[] | null)[]): (one: Written | null) => boolean {
  const all = pages.flatMap((page) => page ?? []);
  if (pages.includes(null) || all.some(({ to }) => to === "unknown")) {
    return () => false;
  }
  const across: ReadonlySet<number> = new Set(
    pages.flatMap((page) => {
      const here = new Set(page?.map(({ number }) => number));
      return (page ?? []).flatMap(({ to }) => (typeof to === "number" && !here.has(to) ? [to] : []));
    }),
  );
  return (one) => one !== null && (one.number === null || !across.has(one.number));
}

async function search(pdf: Document, numbers: ReadonlySet<number>): Promise<Answer> {
  const catalog = await pdf.catalog();
  const found = new Set([catalog.number]);
  const left = [catalog];
  for (let id = left.pop(); id; id = left.pop()) {
    for (const reference of referencesIn(await writtenAs(pdf, id))) {
      if (numbers.has(reference.number)) {
        return "yes";
      }
      if (!found.has(reference.number)) {
        found.add(reference.number);
        left.push(reference);
      }
    }
    if (found.size > MOST) {
      return "unknown";
    }
  }
  return "no";
}

/** Whether anything that `pdf` is saved with refers to one of the objects `numbers`. */
async function refersTo(pdf: Document, numbers: ReadonlySet<number>): Promise<Answer> {
  return numbers.size === 0 ? "no" : await orElse(search(pdf, numbers), "unknown");
}

/** Deletes `gone`, of any page of `pdf`. */
export async function removeAll(pdf: Document, gone: ReadonlySet<Threaded>): Promise<Removed> {
  const isPlain = (await isTagged(pdf)) === "no";
  let kept = 0;
  const removed: (Written | null)[] = [];
  for (const { annotation, written } of gone) {
    try {
      if (!isPlain) {
        // The tags may keep it: then without its text, if the library can.
        await annotation.setInfo({ author: "", contents: "" }).catch(() => undefined);
      }
      await annotation.delete();
      removed.push(written);
    } catch (error) {
      if (!(error instanceof (await loadLibrary()).PdfError)) {
        throw error;
      }
      kept += 1;
    }
  }
  const numbers = new Set(removed.flatMap((written) => written?.number ?? []));
  const traced = removed.includes(null) || (await refersTo(pdf, numbers)) !== "no";
  return { count: removed.length, kept, traced };
}
