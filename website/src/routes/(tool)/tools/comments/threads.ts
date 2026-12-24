// Annotations and those that belong to them, which go together.
import type { Annotation, Document } from "starlightpdf";
import { loadLibrary } from "../../library.ts";
import { catalogOf, orElse, trailerOf, writtenAs } from "../../objects.ts";
import { type Dictionary, parsed, Unreadable, type Value, within } from "../../syntax.ts";
import { isTagged, repliedTo, type Written } from "./written.ts";

/** How many objects are searched for traces at most, and how long they are together. */
const [MOST, LONGEST] = [20_000, 16_777_216];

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

/** Whether something that `top` leads to refers to one of the objects `numbers`; throws `Unreadable` if it may. */
async function refersTo(pdf: Document, top: Dictionary, numbers: ReadonlySet<number>): Promise<boolean> {
  const found = new Set<number>();
  const left: Value[] = [top];
  let length = 0;
  for (let next = left.pop(); next; next = left.pop()) {
    let value = next;
    if (value.kind === "reference") {
      const text = await writtenAs(pdf, value);
      length += text.length;
      if (length > LONGEST) {
        throw new Unreadable();
      }
      value = parsed(text);
    }
    for (const part of within(value)) {
      if (part.kind === "dictionary") {
        // One that cannot be told may be a reply to what is gone.
        await repliedTo(pdf, part);
      } else if (part.kind === "reference" && !found.has(part.number)) {
        found.add(part.number);
        left.push(part);
        if (numbers.has(part.number)) {
          return true;
        }
      }
    }
    if (found.size > MOST) {
      throw new Unreadable();
    }
  }
  return false;
}

/** Whether what `pdf` is saved with may refer to one of the objects `numbers`, or be a reply to them. */
async function mayStay(pdf: Document, numbers: ReadonlySet<number>, isNew: boolean): Promise<boolean> {
  async function search(): Promise<boolean> {
    return await refersTo(pdf, await (isNew ? catalogOf(pdf) : trailerOf(pdf)), numbers);
  }
  return await orElse(search(), true);
}

/** Deletes `gone`, of any page of `pdf`; one that `isNew`, so not opened, has no trailer, but only text beside its catalog. */
export async function removeAll(pdf: Document, gone: ReadonlySet<Threaded>, isNew = false): Promise<Removed> {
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
  const traced = removed.includes(null) || (await mayStay(pdf, numbers, isNew));
  return { count: removed.length, kept, traced };
}
